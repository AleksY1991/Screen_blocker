//! The small badge in the screen corner: minute warnings and the seconds
//! countdown. It never takes keyboard focus.

use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateRoundRectRgn, EndPaint, InvalidateRect, SetWindowRgn, PAINTSTRUCT, SRCCOPY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetClientRect, GetWindowRect, LoadCursorW, PostMessageW, RegisterClassExW,
    SetLayeredWindowAttributes, SetWindowPos, ShowWindow, SystemParametersInfoW, HWND_TOPMOST, IDC_ARROW,
    LWA_ALPHA, MA_NOACTIVATE, SPI_GETWORKAREA, SWP_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE, WM_APP,
    WM_ERASEBKGND, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_PAINT, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::paint::{self, wide, BadgeView, Canvas, BADGE_H, BADGE_W};

/// Sent to the main window when the badge button is clicked.
pub const WM_BADGE_BUTTON: u32 = WM_APP + 2;

thread_local! {
    static VIEW: RefCell<BadgeView> = RefCell::new(BadgeView::default());
    static BUTTON: Cell<Option<RECT>> = const { Cell::new(None) };
    static MAIN: Cell<HWND> = const { Cell::new(null_mut()) };
}

pub struct Badge {
    hwnd: HWND,
    visible: bool,
    hide_at: Option<u64>,
    corner: String,
}

impl Badge {
    pub fn create(main: HWND, corner: &str) -> Badge {
        MAIN.with(|m| m.set(main));
        let class = wide("ScreenBlockerBadge");
        let hwnd = unsafe {
            let instance = GetModuleHandleW(null());
            let mut wc: WNDCLASSEXW = std::mem::zeroed();
            wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
            wc.lpfnWndProc = Some(badge_proc);
            wc.hInstance = instance;
            wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
            wc.lpszClassName = class.as_ptr();
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP,
                0,
                0,
                BADGE_W,
                BADGE_H,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            SetLayeredWindowAttributes(hwnd, 0, 246, LWA_ALPHA);
            hwnd
        };
        Badge { hwnd, visible: false, hide_at: None, corner: corner.to_string() }
    }

    pub fn set_corner(&mut self, corner: &str) {
        if self.corner != corner {
            self.corner = corner.to_string();
            self.place();
        }
    }

    /// Sizes the badge for the current DPI and puts it in its corner of the
    /// primary monitor's work area, clear of the taskbar.
    pub fn place(&self) {
        unsafe {
            let dpi = GetDpiForSystem().max(96) as i32;
            let (w, h) = (BADGE_W * dpi / 96, BADGE_H * dpi / 96);
            let margin = 16 * dpi / 96;
            let mut area = RECT { left: 0, top: 0, right: 1280, bottom: 720 };
            SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut area as *mut RECT as *mut _, 0);
            let left = self.corner.contains("left");
            let top = self.corner.contains("top");
            let x = if left { area.left + margin } else { area.right - w - margin };
            let y = if top { area.top + margin } else { area.bottom - h - margin };
            SetWindowPos(self.hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
            let radius = 14 * dpi / 96;
            SetWindowRgn(self.hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, radius, radius), 1);
        }
    }

    /// Shows `view`. With `hide_at` the badge goes away by itself at that time.
    pub fn show(&mut self, view: BadgeView, hide_at: Option<u64>) {
        self.hide_at = hide_at;
        let changed = VIEW.with(|v| {
            let mut v = v.borrow_mut();
            let changed = *v != view;
            *v = view;
            changed
        });
        unsafe {
            if !self.visible {
                self.place();
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                self.visible = true;
            }
            if changed {
                InvalidateRect(self.hwnd, null(), 0);
            }
        }
    }

    /// Where the badge is on screen.
    pub fn rect(&self) -> RECT {
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { GetWindowRect(self.hwnd, &mut rc) };
        rc
    }

    pub fn hide(&mut self) {
        self.hide_at = None;
        if self.visible {
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            self.visible = false;
        }
    }

    pub fn tick(&mut self, now: u64) {
        if matches!(self.hide_at, Some(t) if now >= t) {
            self.hide();
        }
    }
}

unsafe extern "system" fn badge_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetClientRect(hwnd, &mut rc);
            let canvas = Canvas::new(rc.right, rc.bottom);
            let view = VIEW.with(|v| v.borrow().clone());
            let button = paint::draw_badge(canvas.dc, rc.right, rc.bottom, &view);
            BUTTON.with(|b| b.set(button));
            BitBlt(dc, 0, 0, rc.right, rc.bottom, canvas.dc, 0, 0, SRCCOPY);
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_LBUTTONUP => {
            let x = (lp & 0xffff) as i16 as i32;
            let y = ((lp >> 16) & 0xffff) as i16 as i32;
            let hit = BUTTON.with(|b| b.get()).is_some_and(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom);
            if hit {
                PostMessageW(MAIN.with(|m| m.get()), WM_BADGE_BUTTON, 0, 0);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
