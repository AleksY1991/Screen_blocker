//! Tray icon: a number drawn at run time, a tooltip and the right-click menu.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_READ, KEY_SET_VALUE, REG_SZ,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIcon, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos, GetSystemMetrics,
    PostMessageW, SetForegroundWindow, TrackPopupMenu, HICON, MF_CHECKED, MF_SEPARATOR, MF_STRING, SM_CXSMICON,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_NULL,
};

use sb_core::config::pause_label;
use sb_core::icon::{self, Rgb};

use crate::paint::wide;

/// Sent to the main window when the icon is clicked; `lparam` is the mouse message.
pub const WM_TRAY: u32 = WM_APP + 1;

pub const CMD_BREAK_NOW: usize = 1;
pub const CMD_RESUME: usize = 4;
pub const CMD_SETTINGS: usize = 5;
pub const CMD_EVIDENCE: usize = 6;
pub const CMD_LOG: usize = 7;
pub const CMD_AUTOSTART: usize = 8;
pub const CMD_QUIT: usize = 9;
/// A pause item is this plus its length in minutes, so the command carries
/// the length even if the settings change while the menu is open.
pub const CMD_PAUSE: usize = 1000;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "ScreenBlocker";

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    key: String,
    tip: String,
    added: bool,
}

fn make_icon(label: &str, color: Rgb) -> HICON {
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    let pixels = icon::icon_pixels(size, label, color);
    let mut bgra = Vec::with_capacity(pixels.len() * 4);
    for p in &pixels {
        bgra.extend_from_slice(&[*p as u8, (*p >> 8) as u8, (*p >> 16) as u8, (*p >> 24) as u8]);
    }
    // 1-bit mask rows are padded to 16 bits. All zero: the alpha channel decides.
    let mask = vec![0u8; (((size + 15) / 16) * 2 * size) as usize];
    unsafe { CreateIcon(null_mut(), size, size, 1, 32, mask.as_ptr(), bgra.as_ptr()) }
}

impl Tray {
    pub fn new(hwnd: HWND) -> Tray {
        Tray { hwnd, icon: make_icon("-", icon::GREY), key: String::new(), tip: String::from("Screen Blocker"), added: false }
    }

    fn data(&self, flags: u32) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = 1;
        nid.uFlags = flags;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = self.icon;
        let tip: Vec<u16> = self.tip.encode_utf16().take(nid.szTip.len() - 1).collect();
        nid.szTip[..tip.len()].copy_from_slice(&tip);
        nid
    }

    /// Adds the icon. Also called when Explorer restarts and forgets it.
    pub fn add(&mut self) {
        let nid = self.data(NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP);
        self.added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) } != 0;
    }

    pub fn set(&mut self, label: &str, color: Rgb, tip: &str) {
        let key = format!("{label}/{}/{}/{}", color.0, color.1, color.2);
        let mut flags = 0;
        if key != self.key {
            let old = self.icon;
            self.icon = make_icon(label, color);
            self.key = key;
            flags |= NIF_ICON;
            unsafe { DestroyIcon(old) };
        }
        if tip != self.tip {
            self.tip = tip.to_string();
            flags |= NIF_TIP | NIF_SHOWTIP;
        }
        if flags == 0 {
            return;
        }
        if !self.added {
            return self.add();
        }
        let nid = self.data(flags);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
    }

    pub fn remove(&mut self) {
        if self.added {
            let nid = self.data(0);
            unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
            self.added = false;
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
        unsafe { DestroyIcon(self.icon) };
    }
}

/// Shows the right-click menu at the cursor and returns the chosen command, or 0.
/// Runs its own message loop: the caller must not hold the app borrowed.
/// `pauses` are the pause lengths to offer, in minutes.
pub fn popup(hwnd: HWND, paused: bool, pauses: &[u32], autostart: bool) -> usize {
    unsafe {
        let menu = CreatePopupMenu();
        let add = |id: usize, label: &str, flags: u32| {
            let w = wide(label);
            AppendMenuW(menu, MF_STRING | flags, id, w.as_ptr());
        };
        add(CMD_BREAK_NOW, "Break now", 0);
        if paused {
            add(CMD_RESUME, "Resume", 0);
        } else {
            for minutes in pauses {
                add(CMD_PAUSE + *minutes as usize, &format!("Pause {}", pause_label(*minutes)), 0);
            }
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        add(CMD_SETTINGS, "Settings (config.toml)", 0);
        add(CMD_EVIDENCE, "Evidence behind the rules", 0);
        add(CMD_LOG, "Log", 0);
        add(CMD_AUTOSTART, "Start with Windows", if autostart { MF_CHECKED } else { 0 });
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        add(CMD_QUIT, "Quit", 0);

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, null());
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        cmd as usize
    }
}

fn open_run_key(access: u32) -> Option<HKEY> {
    let path = wide(RUN_KEY);
    let mut key: HKEY = null_mut();
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, access, &mut key) };
    (rc == 0).then_some(key)
}

pub fn autostart_enabled() -> bool {
    let Some(key) = open_run_key(KEY_READ) else { return false };
    let name = wide(RUN_VALUE);
    let mut size = 0u32;
    let rc = unsafe { RegQueryValueExW(key, name.as_ptr(), null(), null_mut(), null_mut(), &mut size) };
    unsafe { RegCloseKey(key) };
    rc == 0 && size > 2
}

/// Writes or removes this exe in the per-user Run key. Only ever called from
/// the menu item the user clicks.
pub fn set_autostart(on: bool) {
    let Some(key) = open_run_key(KEY_SET_VALUE) else { return };
    let name = wide(RUN_VALUE);
    unsafe {
        if on {
            if let Ok(exe) = std::env::current_exe() {
                let value = wide(&format!("\"{}\"", exe.display()));
                RegSetValueExW(key, name.as_ptr(), 0, REG_SZ, value.as_ptr() as *const u8, (value.len() * 2) as u32);
            }
        } else {
            RegDeleteValueW(key, name.as_ptr());
        }
        RegCloseKey(key);
    }
}
