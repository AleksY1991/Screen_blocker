//! Readings from Windows: clock, idle time, live calls, video, presentation mode.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::Power::CallNtPowerInformation;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
};
use windows_sys::Win32::System::SystemInformation::{
    GetLocalTime, GetSystemTimeAsFileTime, GetTickCount, GetTickCount64,
};
use windows_sys::Win32::System::Time::{
    FileTimeToSystemTime, GetTimeZoneInformation, SystemTimeToTzSpecificLocalTime, TIME_ZONE_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::Shell::SHQueryUserNotificationState;

use crate::paint::wide;

/// 100 ns ticks between 1601-01-01 and 1970-01-01.
const EPOCH_GAP: u64 = 116_444_736_000_000_000;

pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn local_now() -> SYSTEMTIME {
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut st) };
    st
}

/// A number that changes at local midnight.
pub fn local_day() -> u32 {
    let st = local_now();
    st.wYear as u32 * 372 + st.wMonth as u32 * 31 + st.wDay as u32
}

/// "2026-11-12 14:32:07" in local time.
pub fn local_stamp() -> String {
    let st = local_now();
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}

/// Local "14:32" for a unix time.
pub fn local_hm(unix: u64) -> String {
    let ticks = unix * 10_000_000 + EPOCH_GAP;
    let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc) == 0 || SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) == 0 {
            return String::from("--:--");
        }
    }
    format!("{:02}:{:02}", local.wHour, local.wMinute)
}

/// Seconds the local clock is ahead of UTC right now.
pub fn utc_offset_secs() -> i32 {
    const DAYLIGHT: u32 = 2;
    let mut zone: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    let id = unsafe { GetTimeZoneInformation(&mut zone) };
    let extra = if id == DAYLIGHT { zone.DaylightBias } else { zone.StandardBias };
    -(zone.Bias + extra) * 60
}

/// Seconds since the last keyboard or mouse input in this session.
pub fn idle_secs() -> u32 {
    let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        if GetLastInputInfo(&mut info) == 0 {
            return 0;
        }
        GetTickCount().wrapping_sub(info.dwTime) / 1000
    }
}

/// True while any program asks Windows to keep the display on, which is what
/// video players and video calls do.
pub fn video_playing() -> bool {
    const SYSTEM_EXECUTION_STATE: i32 = 16;
    const ES_DISPLAY_REQUIRED: u32 = 0x2;
    let mut state: u32 = 0;
    let status = unsafe {
        CallNtPowerInformation(SYSTEM_EXECUTION_STATE, null(), 0, &mut state as *mut u32 as *mut _, 4)
    };
    status == 0 && state & ES_DISPLAY_REQUIRED != 0
}

/// True while Windows reports presentation mode (screen sharing, a projector).
pub fn presenting() -> bool {
    const QUNS_PRESENTATION_MODE: i32 = 4;
    let mut state = 0;
    let hr = unsafe { SHQueryUserNotificationState(&mut state) };
    hr == 0 && state == QUNS_PRESENTATION_MODE
}

// ------------------------------------------------------------ live call ----

struct Key(HKEY);

impl Key {
    fn open(path: &str) -> Option<Key> {
        let w = wide(path);
        let mut key: HKEY = null_mut();
        let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, w.as_ptr(), 0, KEY_READ, &mut key) };
        (rc == 0).then_some(Key(key))
    }

    fn subkeys(&self) -> Vec<String> {
        let mut names = Vec::new();
        for index in 0.. {
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            let rc = unsafe {
                RegEnumKeyExW(self.0, index, buf.as_mut_ptr(), &mut len, null(), null_mut(), null_mut(), null_mut())
            };
            if rc != 0 {
                break;
            }
            names.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        names
    }

    fn qword(&self, name: &str) -> Option<u64> {
        let w = wide(name);
        let mut value: u64 = 0;
        let mut size = 8u32;
        let rc = unsafe {
            RegQueryValueExW(self.0, w.as_ptr(), null(), null_mut(), &mut value as *mut u64 as *mut u8, &mut size)
        };
        (rc == 0 && size == 8).then_some(value)
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

/// FILETIME of the last boot, minus a minute of slack.
fn boot_filetime() -> u64 {
    let mut ft = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    unsafe { GetSystemTimeAsFileTime(&mut ft) };
    let now = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
    let up = unsafe { GetTickCount64() } * 10_000;
    now.saturating_sub(up).saturating_sub(600_000_000)
}

/// "C:#Program Files#Zoom#bin#Zoom.exe" -> "Zoom.exe"; "Vendor.App_abc123" -> "Vendor.App".
fn app_name(key: &str) -> String {
    if key.contains('#') {
        key.rsplit('#').next().unwrap_or(key).to_string()
    } else {
        key.split('_').next().unwrap_or(key).to_string()
    }
}

/// Windows records, per program, when it last started and stopped using the
/// microphone or camera. A stop time of zero means "still in use".
fn scan(path: &str, boot: u64, ignore: &[String]) -> Option<String> {
    let key = Key::open(path)?;
    for name in key.subkeys() {
        if name.eq_ignore_ascii_case("NonPackaged") {
            continue;
        }
        let Some(sub) = Key::open(&format!("{path}\\{name}")) else { continue };
        let (Some(0), Some(start)) = (sub.qword("LastUsedTimeStop"), sub.qword("LastUsedTimeStart")) else { continue };
        // A record from before the last boot belongs to a program that crashed.
        if start < boot {
            continue;
        }
        let app = app_name(&name);
        let lower = app.to_lowercase();
        if ignore.iter().any(|i| !i.trim().is_empty() && lower.contains(&i.trim().to_lowercase())) {
            continue;
        }
        return Some(app);
    }
    None
}

/// The program holding the microphone or camera right now, if any.
pub fn capture_in_use(ignore: &[String]) -> Option<String> {
    let boot = boot_filetime();
    for (capability, label) in [("microphone", "mic"), ("webcam", "camera")] {
        let base = format!(
            "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\{capability}"
        );
        for path in [format!("{base}\\NonPackaged"), base] {
            if let Some(app) = scan(&path, boot, ignore) {
                return Some(format!("{label} in use by {app}"));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_names_are_shortened() {
        assert_eq!(app_name("C:#Program Files#Zoom#bin#Zoom.exe"), "Zoom.exe");
        assert_eq!(app_name("Microsoft.WindowsCamera_8wekyb3d8bbwe"), "Microsoft.WindowsCamera");
    }

    #[test]
    fn readings_do_not_crash_and_are_plausible() {
        assert!(unix_now() > 1_700_000_000);
        assert!(local_day() > 2024 * 372);
        assert_eq!(local_stamp().len(), 19);
        assert_eq!(local_hm(unix_now()).len(), 5);
        let _ = idle_secs();
        let _ = video_playing();
        let _ = presenting();
        let _ = capture_in_use(&[]);
    }
}
