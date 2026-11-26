//! Fetches the calendar feed in the background and keeps the list of
//! scheduled calls. The address is a secret: it is never logged.

use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use sb_core::calendar::{self, Call};
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts, URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_INTERNET_SCHEME_HTTPS, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

use crate::paint::wide;
use crate::{signals, store};

const REFRESH_SECS: u64 = 300;
const LOOK_BACK_SECS: u64 = 3600;
const LOOK_AHEAD_SECS: u64 = 36 * 3600;
const MAX_BYTES: usize = 32 * 1024 * 1024;

pub struct Feed {
    calls: Arc<Mutex<Vec<Call>>>,
    stop: Arc<AtomicBool>,
}

impl Feed {
    /// Starts the background refresh. `None` when no address is configured.
    pub fn start(url: &str, all_events: bool) -> Option<Feed> {
        let url = url.trim().to_string();
        if url.is_empty() {
            return None;
        }
        let calls = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, stopping) = (calls.clone(), stop.clone());
        thread::spawn(move || {
            let mut last_note = String::new();
            while !stopping.load(Ordering::Relaxed) {
                let now = signals::unix_now();
                let note = match get(&url) {
                    Ok(body) => {
                        let text = String::from_utf8_lossy(&body);
                        let from = now.saturating_sub(LOOK_BACK_SECS);
                        let list = calendar::calls(&text, from, now + LOOK_AHEAD_SECS, all_events, signals::utc_offset_secs());
                        let note = format!("calendar: {} calls in the next 36 h", list.len());
                        if let Ok(mut guard) = shared.lock() {
                            *guard = list;
                        }
                        note
                    }
                    // The last good list stays in use.
                    Err(e) => format!("calendar: fetch failed: {e}"),
                };
                if note != last_note {
                    store::log(&note);
                    last_note = note;
                }
                for _ in 0..REFRESH_SECS {
                    if stopping.load(Ordering::Relaxed) {
                        return;
                    }
                    thread::sleep(Duration::from_secs(1));
                }
            }
        });
        Some(Feed { calls, stop })
    }

    /// The call running now, or else the next one: start, end, title.
    pub fn next(&self, now: u64) -> Option<(u64, u64, String)> {
        let calls = self.calls.lock().ok()?;
        calendar::next_call(&calls, now).map(|c| (c.start, c.end, c.title.clone()))
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct Handle(*mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

/// HTTP GET through WinHTTP: Windows' own TLS and proxy settings.
fn get(url: &str) -> Result<Vec<u8>, String> {
    // Calendar apps hand out https feeds as webcal://.
    let url = match url.strip_prefix("webcal://") {
        Some(rest) => format!("https://{rest}"),
        None => url.to_string(),
    };
    let wide_url = wide(&url);
    let mut host = [0u16; 256];
    let mut path = vec![0u16; 8192];
    let mut extra = vec![0u16; 8192];
    unsafe {
        let mut parts: URL_COMPONENTS = std::mem::zeroed();
        parts.dwStructSize = std::mem::size_of::<URL_COMPONENTS>() as u32;
        parts.lpszHostName = host.as_mut_ptr();
        parts.dwHostNameLength = host.len() as u32;
        parts.lpszUrlPath = path.as_mut_ptr();
        parts.dwUrlPathLength = path.len() as u32;
        parts.lpszExtraInfo = extra.as_mut_ptr();
        parts.dwExtraInfoLength = extra.len() as u32;
        if WinHttpCrackUrl(wide_url.as_ptr(), 0, 0, &mut parts) == 0 {
            return Err(String::from("the address is not a valid URL"));
        }
        let mut object: Vec<u16> = path[..parts.dwUrlPathLength as usize].to_vec();
        object.extend_from_slice(&extra[..parts.dwExtraInfoLength as usize]);
        object.push(0);
        let flags = if parts.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS { WINHTTP_FLAG_SECURE } else { 0 };

        let agent = wide("ScreenBlocker");
        let session = Handle(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0));
        if session.0.is_null() {
            return Err(String::from("no network session"));
        }
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000);
        let connection = Handle(WinHttpConnect(session.0, host.as_ptr(), parts.nPort, 0));
        if connection.0.is_null() {
            return Err(String::from("cannot connect"));
        }
        let verb = wide("GET");
        let request =
            Handle(WinHttpOpenRequest(connection.0, verb.as_ptr(), object.as_ptr(), null(), null(), null(), flags));
        if request.0.is_null() {
            return Err(String::from("cannot open the request"));
        }
        if WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return Err(format!("no response (Windows error {})", GetLastError()));
        }
        let mut status = 0u32;
        let mut size = 4u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            &mut status as *mut u32 as *mut _,
            &mut size,
            null_mut(),
        );
        if status != 200 {
            return Err(format!("HTTP {status}"));
        }

        let mut body = Vec::new();
        loop {
            let mut available = 0u32;
            if WinHttpQueryDataAvailable(request.0, &mut available) == 0 {
                return Err(String::from("read failed"));
            }
            if available == 0 {
                break;
            }
            let start = body.len();
            body.resize(start + available as usize, 0);
            let mut read = 0u32;
            if WinHttpReadData(request.0, body[start..].as_mut_ptr() as *mut _, available, &mut read) == 0 {
                return Err(String::from("read failed"));
            }
            body.truncate(start + read as usize);
            if body.len() > MAX_BYTES {
                return Err(String::from("the feed is larger than 32 MB"));
            }
        }
        Ok(body)
    }
}
