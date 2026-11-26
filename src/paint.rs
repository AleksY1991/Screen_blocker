//! GDI drawing shared by the live windows and the `--preview` PNG export, so a
//! preview image is produced by exactly the code that paints the real window.

use std::path::Path;
use std::ptr::null_mut;

use sb_core::icon::{icon_pixels, Rgb};
use windows_sys::Win32::Foundation::{COLORREF, RECT};
use windows_sys::Win32::Graphics::Gdi::*;

pub const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

pub const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT { left, top, right, bottom }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

const BG_BADGE: COLORREF = rgb(0x16, 0x18, 0x1c);
const BG_COVER: COLORREF = rgb(0x0b, 0x0d, 0x10);
const LINE: COLORREF = rgb(0x30, 0x34, 0x3b);
const WHITE: COLORREF = rgb(0xf3, 0xf4, 0xf6);
const SOFT: COLORREF = rgb(0xd1, 0xd5, 0xdb);
const GREY: COLORREF = rgb(0x9a, 0xa3, 0xaf);
const DIM: COLORREF = rgb(0x6b, 0x72, 0x80);
const FAINT: COLORREF = rgb(0x4b, 0x55, 0x63);
const AMBER: COLORREF = rgb(0xf5, 0x9e, 0x0b);
const RED: COLORREF = rgb(0xef, 0x44, 0x44);
const GO: COLORREF = rgb(0x16, 0xa3, 0x4a);

/// Off-screen 32-bit surface.
pub struct Canvas {
    pub dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    pub w: i32,
    pub h: i32,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Canvas {
        let (w, h) = (w.max(1), h.max(1));
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w;
            info.bmiHeader.biHeight = -h; // top-down rows
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = 0; // BI_RGB
            let mut bits: *mut core::ffi::c_void = null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let old = SelectObject(dc, bmp);
            Canvas { dc, bmp, old, bits: bits as *mut u32, w, h }
        }
    }

    pub fn pixels(&self) -> &[u32] {
        if self.bits.is_null() {
            return &[];
        }
        unsafe { std::slice::from_raw_parts(self.bits, (self.w * self.h) as usize) }
    }

    pub fn pixels_mut(&mut self) -> &mut [u32] {
        if self.bits.is_null() {
            return &mut [];
        }
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) }
    }

    pub fn save_png(&self, path: &Path) -> std::io::Result<()> {
        let to_io = |e: png::EncodingError| std::io::Error::other(e.to_string());
        let file = std::io::BufWriter::new(std::fs::File::create(path)?);
        let mut encoder = png::Encoder::new(file, self.w as u32, self.h as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(to_io)?;
        let mut data = Vec::with_capacity(self.pixels().len() * 4);
        for &p in self.pixels() {
            data.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]);
        }
        writer.write_image_data(&data).map_err(to_io)
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

/// Copies a rectangle of the live screen, layered windows included. Used by
/// `--demo` to prove what was on screen.
pub fn grab_screen(area: &RECT) -> Canvas {
    let canvas = Canvas::new(area.right - area.left, area.bottom - area.top);
    unsafe {
        let screen = GetDC(null_mut());
        BitBlt(canvas.dc, 0, 0, canvas.w, canvas.h, screen, area.left, area.top, SRCCOPY | CAPTUREBLT);
        ReleaseDC(null_mut(), screen);
    }
    canvas
}

pub struct Font(HFONT);

impl Font {
    pub fn new(px: i32, weight: i32) -> Font {
        let face = wide("Segoe UI");
        // charset 1 = default, quality 4 = antialiased
        let handle = unsafe { CreateFontW(-px.max(1), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 4, 0, face.as_ptr()) };
        Font(handle)
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.0);
        }
    }
}

pub fn fill(dc: HDC, rc: &RECT, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(dc, rc, brush);
        DeleteObject(brush);
    }
}

fn round_rect(dc: HDC, rc: &RECT, radius: i32, fill: COLORREF, border: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(fill);
        let pen = CreatePen(0, 1, border); // PS_SOLID
        let old_brush = SelectObject(dc, brush);
        let old_pen = SelectObject(dc, pen);
        RoundRect(dc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        DeleteObject(brush);
        DeleteObject(pen);
    }
}

/// Draws `s` inside `rc`. Returns the height the text takes.
fn text(dc: HDC, s: &str, rc: &RECT, font: &Font, color: COLORREF, format: u32) -> i32 {
    let w = wide(s);
    let mut r = *rc;
    unsafe {
        let old = SelectObject(dc, font.0);
        SetBkMode(dc, 1); // TRANSPARENT
        SetTextColor(dc, color);
        let height = DrawTextW(dc, w.as_ptr(), -1, &mut r, format | DT_NOPREFIX);
        SelectObject(dc, old);
        height
    }
}

/// Height `s` needs when wrapped to `width`.
fn measure(dc: HDC, s: &str, width: i32, font: &Font) -> i32 {
    let rc = rect(0, 0, width, 0);
    text(dc, s, &rc, font, 0, DT_CALCRECT | DT_WORDBREAK | DT_CENTER)
}

const ONE_LINE: u32 = DT_SINGLELINE | DT_VCENTER;

// ---------------------------------------------------------------- badge ----

pub const BADGE_W: i32 = 300;
pub const BADGE_H: i32 = 84;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BadgeView {
    pub title: String,
    pub big: String,
    pub urgent: bool,
    pub button: Option<String>,
}

/// Paints the badge over the whole `w` x `h` surface. Returns the button
/// rectangle when the view has a button.
pub fn draw_badge(dc: HDC, w: i32, h: i32, v: &BadgeView) -> Option<RECT> {
    let s = |n: i32| n * h / BADGE_H;
    fill(dc, &rect(0, 0, w, h), BG_BADGE);
    round_rect(dc, &rect(0, 0, w, h), s(14), BG_BADGE, LINE);
    fill(dc, &rect(0, 0, s(6), h), if v.urgent { RED } else { AMBER });

    let button = v.button.as_ref().map(|label| {
        let rc = rect(w - s(98), h / 2 - s(17), w - s(14), h / 2 + s(17));
        round_rect(dc, &rc, s(10), rgb(0x23, 0x26, 0x2c), rgb(0x3b, 0x40, 0x48));
        text(dc, label, &rc, &Font::new(s(14), 600), SOFT, ONE_LINE | DT_CENTER);
        rc
    });

    let right = if button.is_some() { w - s(106) } else { w - s(12) };
    text(dc, &v.title, &rect(s(20), s(10), right, s(32)), &Font::new(s(14), 400), GREY, ONE_LINE | DT_END_ELLIPSIS);
    let big_color = if v.urgent { rgb(0xfc, 0xa5, 0xa5) } else { WHITE };
    text(dc, &v.big, &rect(s(20), s(30), right, s(76)), &Font::new(s(34), 600), big_color, ONE_LINE);
    button
}

// ---------------------------------------------------------------- cover ----

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CoverView {
    /// Time left, e.g. "9:41".
    pub time: String,
    /// One line under the clock, e.g. "back at 14:32".
    pub sub: String,
    /// Daily-load line, shown in amber when not empty.
    pub note: String,
    /// What to do during the break.
    pub protocol: String,
    /// Evidence card: finding, numbers, source.
    pub claim: String,
    pub detail: String,
    pub source: String,
    /// Bottom line: emergency exit instructions.
    pub exit: String,
    /// Label of the Start button, once the break has run its length. The
    /// button takes the place of the protocol line.
    pub button: Option<String>,
}

/// Where the Start button sits on a `w` x `h` primary cover.
pub fn cover_button(w: i32, h: i32) -> RECT {
    let u = |n: i32| n * h / 1000;
    rect(w / 2 - u(190), u(516), w / 2 + u(190), u(604))
}

pub fn draw_cover(dc: HDC, w: i32, h: i32, v: &CoverView, primary: bool) {
    fill(dc, &rect(0, 0, w, h), BG_COVER);
    let u = |n: i32| n * h / 1000;

    if !primary {
        text(dc, &v.time, &rect(0, 0, w, h), &Font::new(u(140), 300), FAINT, ONE_LINE | DT_CENTER);
        return;
    }

    text(dc, &v.time, &rect(0, u(140), w, u(420)), &Font::new(u(230), 300), WHITE, ONE_LINE | DT_CENTER);
    text(dc, &v.sub, &rect(0, u(425), w, u(470)), &Font::new(u(26), 400), GREY, ONE_LINE | DT_CENTER);
    if !v.note.is_empty() {
        text(dc, &v.note, &rect(0, u(474), w, u(512)), &Font::new(u(22), 400), AMBER, ONE_LINE | DT_CENTER);
    }
    match &v.button {
        Some(label) => {
            let rc = cover_button(w, h);
            round_rect(dc, &rc, u(28), GO, GO);
            text(dc, label, &rc, &Font::new(u(36), 600), WHITE, ONE_LINE | DT_CENTER);
        }
        None => {
            text(dc, &v.protocol, &rect(0, u(530), w, u(590)), &Font::new(u(36), 600), WHITE, ONE_LINE | DT_CENTER);
        }
    }

    // Evidence card, centred, at most 62 % of the width.
    let card_w = (w * 62 / 100).min(u(1500)).max(1);
    let x = (w - card_w) / 2;
    let mut y = u(640);
    let wrap = DT_WORDBREAK | DT_CENTER;
    for (s, px, weight, color, gap) in [
        (&v.claim, u(27), 600, SOFT, u(12)),
        (&v.detail, u(23), 400, GREY, u(12)),
        (&v.source, u(19), 400, DIM, 0),
    ] {
        if s.is_empty() {
            continue;
        }
        let font = Font::new(px, weight);
        let height = measure(dc, s, card_w, &font);
        text(dc, s, &rect(x, y, x + card_w, y + height), &font, color, wrap);
        y += height + gap;
    }

    text(dc, &v.exit, &rect(0, u(925), w, u(965)), &Font::new(u(19), 400), FAINT, ONE_LINE | DT_CENTER);
}

// ------------------------------------------------------------ tray icon ----

/// Enlarged copy of several tray icons side by side, for `--preview`.
pub fn icon_sheet(icons: &[(i32, &str, Rgb)], zoom: i32) -> Canvas {
    let pad = 12;
    let width: i32 = icons.iter().map(|(size, _, _)| size * zoom + pad).sum::<i32>() + pad;
    let height = icons.iter().map(|(size, _, _)| size * zoom).max().unwrap_or(1) + 2 * pad;
    let mut canvas = Canvas::new(width, height);
    let (cw, ch) = (canvas.w, canvas.h);
    let out = canvas.pixels_mut();
    out.fill(0x0020_2020); // taskbar grey
    let mut x0 = pad;
    for (size, label, color) in icons {
        let px = icon_pixels(*size, label, *color);
        for y in 0..*size {
            for x in 0..*size {
                let p = px[(y * size + x) as usize];
                if p >> 24 == 0 {
                    continue;
                }
                for zy in 0..zoom {
                    for zx in 0..zoom {
                        let (ox, oy) = (x0 + x * zoom + zx, pad + y * zoom + zy);
                        if ox < cw && oy < ch {
                            out[(oy * cw + ox) as usize] = p & 0x00ff_ffff;
                        }
                    }
                }
            }
        }
        x0 += size * zoom + pad;
    }
    canvas
}
