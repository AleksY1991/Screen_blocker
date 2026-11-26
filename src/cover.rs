//! The break itself: one topmost window per monitor, and a keyboard hook that
//! swallows key presses while they are up.

use std::cell::RefCell;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, EndPaint, EnumDisplayMonitors, GetMonitorInfoW, InvalidateRect, HDC, HMONITOR,
    MONITORINFO, PAINTSTRUCT, SRCCOPY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, LoadCursorW, PostMessageW,
    RegisterClassExW, SetForegroundWindow, SetWindowPos, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK,
    HWND_TOPMOST, IDC_ARROW, KBDLLHOOKSTRUCT, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WH_KEYBOARD_LL, WM_APP,
    WM_CLOSE, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONUP, WM_PAINT, WM_SYSKEYDOWN, WNDCLASSEXW, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use crate::paint::{self, wide, Canvas, CoverView};

/// Sent to the main window when the emergency code was typed in full.
pub const WM_COVER_EXIT: u32 = WM_APP + 3;
/// Sent to the main window when Esc is pressed during a demo.
pub const WM_COVER_ESC: u32 = WM_APP + 4;
/// Sent to the main window when Start is clicked, or Enter or Space pressed,
/// on a cover that waits for the user.
pub const WM_COVER_START: u32 = WM_APP + 5;

const MONITORINFOF_PRIMARY: u32 = 1;
const VK_ESCAPE: u32 = 0x1b;
const VK_RETURN: u32 = 0x0d;
const VK_SPACE: u32 = 0x20;

struct State {
    windows: Vec<(HWND, bool)>,
    view: CoverView,
    hook: HHOOK,
    main: HWND,
    /// Emergency code as virtual-key codes; empty when no exit is on offer.
    code: Vec<u32>,
    typed: usize,
    demo: bool,
    class_ready: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        windows: Vec::new(),
        view: CoverView::default(),
        hook: null_mut(),
        main: null_mut(),
        code: Vec::new(),
        typed: 0,
        demo: false,
        class_ready: false,
    });
}

unsafe extern "system" fn monitor_proc(monitor: HMONITOR, _dc: HDC, _rc: *mut RECT, data: LPARAM) -> BOOL {
    let list = &mut *(data as *mut Vec<(RECT, bool)>);
    let mut info: MONITORINFO = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor, &mut info) != 0 {
        list.push((info.rcMonitor, info.dwFlags & MONITORINFOF_PRIMARY != 0));
    }
    1
}

/// Every monitor as (rectangle, is primary).
pub fn monitors() -> Vec<(RECT, bool)> {
    let mut list: Vec<(RECT, bool)> = Vec::new();
    unsafe {
        EnumDisplayMonitors(null_mut(), null(), Some(monitor_proc), &mut list as *mut Vec<(RECT, bool)> as LPARAM);
    }
    if list.is_empty() {
        list.push((RECT { left: 0, top: 0, right: 1920, bottom: 1080 }, true));
    }
    list
}

fn create_windows() -> Vec<(HWND, bool)> {
    let class = wide("ScreenBlockerCover");
    let ready = STATE.with(|s| std::mem::replace(&mut s.borrow_mut().class_ready, true));
    let mut windows = Vec::new();
    unsafe {
        let instance = GetModuleHandleW(null());
        if !ready {
            let mut wc: WNDCLASSEXW = std::mem::zeroed();
            wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
            wc.lpfnWndProc = Some(cover_proc);
            wc.hInstance = instance;
            wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
            wc.lpszClassName = class.as_ptr();
            RegisterClassExW(&wc);
        }
        for (rc, primary) in monitors() {
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP | WS_VISIBLE,
                rc.left,
                rc.top,
                rc.right - rc.left,
                rc.bottom - rc.top,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if !hwnd.is_null() {
                windows.push((hwnd, primary));
            }
        }
    }
    windows
}

fn destroy_windows(windows: Vec<(HWND, bool)>) {
    for (hwnd, _) in windows {
        unsafe { DestroyWindow(hwnd) };
    }
}

/// Covers every monitor. `code` is the emergency exit code, or empty when no
/// exits are left.
pub fn show(main: HWND, view: CoverView, code: &str, demo: bool) {
    hide();
    let windows = create_windows();
    let primary = windows.iter().find(|(_, p)| *p).or(windows.first()).map(|(h, _)| *h);
    let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), GetModuleHandleW(null()), 0) };
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.windows = windows;
        s.view = view;
        s.hook = hook;
        s.main = main;
        s.code = code.chars().map(|c| c.to_ascii_uppercase() as u32).collect();
        s.typed = 0;
        s.demo = demo;
    });
    if let Some(hwnd) = primary {
        unsafe { SetForegroundWindow(hwnd) };
    }
}

pub fn shown() -> bool {
    STATE.with(|s| !s.borrow().windows.is_empty())
}

fn invalidate() {
    let windows: Vec<HWND> = STATE.with(|s| s.borrow().windows.iter().map(|(h, _)| *h).collect());
    for hwnd in windows {
        unsafe { InvalidateRect(hwnd, null(), 0) };
    }
}

pub fn update(view: CoverView) {
    let changed = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let changed = s.view != view;
        s.view = view;
        changed
    });
    if changed {
        invalidate();
    }
}

/// The break has run its length: the cover stays, shows `view` with its Start
/// button, and no longer takes the emergency code.
pub fn ready(view: CoverView) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.view = view;
        s.code.clear();
        s.typed = 0;
    });
    invalidate();
}

/// Other topmost windows can open above the cover; push it back up.
pub fn stay_on_top() {
    let windows: Vec<HWND> = STATE.with(|s| s.borrow().windows.iter().map(|(h, _)| *h).collect());
    for hwnd in windows {
        unsafe { SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
}

/// A monitor was plugged in or removed during a break.
pub fn rebuild() {
    if !shown() {
        return;
    }
    let old = STATE.with(|s| std::mem::take(&mut s.borrow_mut().windows));
    let windows = create_windows();
    STATE.with(|s| s.borrow_mut().windows = windows);
    destroy_windows(old);
}

pub fn hide() {
    let (windows, hook) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.code.clear();
        s.typed = 0;
        (std::mem::take(&mut s.windows), std::mem::replace(&mut s.hook, null_mut()))
    });
    if !hook.is_null() {
        unsafe { UnhookWindowsHookEx(hook) };
    }
    destroy_windows(windows);
}

unsafe extern "system" fn cover_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetClientRect(hwnd, &mut rc);
            let (mut view, primary, progress) = STATE.with(|s| {
                let s = s.borrow();
                let primary = s.windows.iter().any(|(h, p)| *h == hwnd && *p) || s.windows.len() <= 1;
                // "K 7 _ _ _ _": the part of the emergency code typed so far.
                let progress: String = s
                    .code
                    .iter()
                    .enumerate()
                    .map(|(i, &c)| if i < s.typed { char::from_u32(c).unwrap_or('?') } else { '_' })
                    .flat_map(|c| [c, ' '])
                    .collect();
                (s.view.clone(), primary, progress)
            });
            if !progress.is_empty() {
                view.exit = format!("{}      {}", view.exit, progress.trim_end());
            }
            let canvas = Canvas::new(rc.right, rc.bottom);
            paint::draw_cover(canvas.dc, rc.right, rc.bottom, &view, primary);
            BitBlt(dc, 0, 0, rc.right, rc.bottom, canvas.dc, 0, 0, SRCCOPY);
            EndPaint(hwnd, &ps);
            0
        }
        WM_LBUTTONUP => {
            let x = (lp & 0xffff) as i16 as i32;
            let y = ((lp >> 16) & 0xffff) as i16 as i32;
            // The Start button is drawn on the primary cover only.
            let main = STATE.with(|s| {
                let s = s.borrow();
                let primary = s.windows.iter().any(|(h, p)| *h == hwnd && *p) || s.windows.len() <= 1;
                (primary && s.view.button.is_some()).then_some(s.main)
            });
            if let Some(main) = main {
                let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                GetClientRect(hwnd, &mut rc);
                let b = paint::cover_button(rc.right, rc.bottom);
                if x >= b.left && x < b.right && y >= b.top && y < b.bottom {
                    PostMessageW(main, WM_COVER_START, 0, 0);
                }
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_CLOSE => 0,
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Feeds one key press to the emergency-code matcher. Returns the message to
/// post to the main window, if the key completed something.
fn on_key(vk: u32) -> Option<(HWND, u32)> {
    STATE.with(|s| {
        let mut s = s.try_borrow_mut().ok()?;
        if s.demo && vk == VK_ESCAPE {
            return Some((s.main, WM_COVER_ESC));
        }
        if s.view.button.is_some() {
            return (vk == VK_RETURN || vk == VK_SPACE).then_some((s.main, WM_COVER_START));
        }
        if s.code.is_empty() {
            return None;
        }
        // Number pad digits count as digits.
        let key = if (0x60..=0x69).contains(&vk) { vk - 0x30 } else { vk };
        s.typed = if s.code.get(s.typed) == Some(&key) {
            s.typed + 1
        } else if s.code.first() == Some(&key) {
            1
        } else {
            0
        };
        if s.typed == s.code.len() {
            s.typed = 0;
            return Some((s.main, WM_COVER_EXIT));
        }
        None
    })
}

unsafe extern "system" fn keyboard_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == 0 {
        let key = &*(lp as *const KBDLLHOOKSTRUCT);
        // Volume and media keys keep working. Key releases pass through, so a
        // modifier held when the cover appeared does not stay stuck.
        let media = (0xad..=0xb3).contains(&key.vkCode);
        let down = wp as u32 == WM_KEYDOWN || wp as u32 == WM_SYSKEYDOWN;
        if down && !media {
            if let Some((main, msg)) = on_key(key.vkCode) {
                PostMessageW(main, msg, 0, 0);
            }
            invalidate();
            return 1;
        }
    }
    CallNextHookEx(null_mut(), code, wp, lp)
}
