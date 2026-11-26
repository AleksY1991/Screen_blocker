//! Tray icon pixels: a rounded square with one or two glyphs.

pub type Rgb = (u8, u8, u8);

pub const GREEN: Rgb = (0x16, 0xa3, 0x4a);
pub const AMBER: Rgb = (0xd9, 0x77, 0x06);
pub const RED: Rgb = (0xdc, 0x26, 0x26);
pub const BLUE: Rgb = (0x25, 0x63, 0xeb);
pub const GREY: Rgb = (0x6b, 0x72, 0x80);

/// 5 x 7 glyphs, one byte per row, bit 4 is the left column.
const BIG: [(char, [u8; 7]); 14] = [
    ('0', [0x0e, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0e]),
    ('1', [0x04, 0x0c, 0x04, 0x04, 0x04, 0x04, 0x0e]),
    ('2', [0x0e, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1f]),
    ('3', [0x1e, 0x01, 0x01, 0x0e, 0x01, 0x01, 0x1e]),
    ('4', [0x02, 0x06, 0x0a, 0x12, 0x1f, 0x02, 0x02]),
    ('5', [0x1f, 0x10, 0x1e, 0x01, 0x01, 0x11, 0x0e]),
    ('6', [0x06, 0x08, 0x10, 0x1e, 0x11, 0x11, 0x0e]),
    ('7', [0x1f, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08]),
    ('8', [0x0e, 0x11, 0x11, 0x0e, 0x11, 0x11, 0x0e]),
    ('9', [0x0e, 0x11, 0x11, 0x0f, 0x01, 0x02, 0x0c]),
    ('C', [0x0e, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0e]),
    ('P', [0x1e, 0x11, 0x11, 0x1e, 0x10, 0x10, 0x10]),
    ('|', [0x1b, 0x1b, 0x1b, 0x1b, 0x1b, 0x1b, 0x1b]),
    ('-', [0x00, 0x00, 0x00, 0x1f, 0x00, 0x00, 0x00]),
];

/// 3 x 5 digits, bit 2 is the left column. Two of them, doubled, fill a
/// 16-pixel icon far better than two 5 x 7 digits can.
const SMALL: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 1, 1, 1],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
];

struct Glyphs {
    cell_w: i32,
    cell_h: i32,
    scale: i32,
    rows: Vec<Vec<u8>>,
}

fn fit(size: i32, cell_w: i32, cell_h: i32, rows: Vec<Vec<u8>>) -> Glyphs {
    let n = rows.len() as i32;
    let cells = cell_w * n + (n - 1);
    let scale = ((size - 2) / cells).min((size - 2) / cell_h).max(1);
    Glyphs { cell_w, cell_h, scale, rows }
}

/// Picks the glyph set that draws `label` tallest inside `size` pixels.
fn layout(size: i32, label: &str) -> Option<Glyphs> {
    let chars: Vec<char> = label.chars().take(2).collect();
    if chars.is_empty() {
        return None;
    }
    let big: Option<Vec<Vec<u8>>> =
        chars.iter().map(|c| BIG.iter().find(|(g, _)| g == c).map(|(_, r)| r.to_vec())).collect();
    let small: Option<Vec<Vec<u8>>> =
        chars.iter().map(|c| c.to_digit(10).map(|d| SMALL[d as usize].to_vec())).collect();
    let big = big.map(|rows| fit(size, 5, 7, rows));
    let small = small.map(|rows| fit(size, 3, 5, rows));
    match (big, small) {
        (Some(b), Some(s)) => Some(if s.cell_h * s.scale > b.cell_h * b.scale { s } else { b }),
        (b, s) => b.or(s),
    }
}

/// `size` x `size` pixels, 0xAARRGGBB, top row first.
pub fn icon_pixels(size: i32, label: &str, color: Rgb) -> Vec<u32> {
    let size = size.max(8);
    let bg = 0xff00_0000 | ((color.0 as u32) << 16) | ((color.1 as u32) << 8) | color.2 as u32;
    let mut px = vec![0u32; (size * size) as usize];

    let radius = (size / 5).max(2);
    for y in 0..size {
        for x in 0..size {
            let cx = x.clamp(radius, size - radius - 1);
            let cy = y.clamp(radius, size - radius - 1);
            let (dx, dy) = (x - cx, y - cy);
            if dx * dx + dy * dy <= radius * radius {
                px[(y * size + x) as usize] = bg;
            }
        }
    }

    let Some(g) = layout(size, label) else { return px };
    let n = g.rows.len() as i32;
    let width = (g.cell_w * n + (n - 1)) * g.scale;
    let x0 = (size - width) / 2;
    let y0 = (size - g.cell_h * g.scale) / 2;
    for (i, rows) in g.rows.iter().enumerate() {
        let gx = x0 + i as i32 * (g.cell_w + 1) * g.scale;
        for (row, bits) in rows.iter().enumerate() {
            for col in 0..g.cell_w {
                if bits & (1 << (g.cell_w - 1 - col)) == 0 {
                    continue;
                }
                for sy in 0..g.scale {
                    for sx in 0..g.scale {
                        let (x, y) = (gx + col * g.scale + sx, y0 + row as i32 * g.scale + sy);
                        if (0..size).contains(&x) && (0..size).contains(&y) {
                            px[(y * size + x) as usize] = 0xffff_ffff;
                        }
                    }
                }
            }
        }
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: u32 = 0xffff_ffff;

    fn glyph_box(px: &[u32], size: i32) -> (i32, i32, i32, i32) {
        let (mut l, mut t, mut r, mut b) = (size, size, -1, -1);
        for y in 0..size {
            for x in 0..size {
                if px[(y * size + x) as usize] == WHITE {
                    l = l.min(x);
                    t = t.min(y);
                    r = r.max(x);
                    b = b.max(y);
                }
            }
        }
        (l, t, r, b)
    }

    #[test]
    fn icon_has_background_glyph_and_transparent_corners() {
        for size in [16, 20, 24, 32] {
            let px = icon_pixels(size, "37", GREEN);
            assert_eq!(px.len(), (size * size) as usize);
            assert!(px.contains(&WHITE), "no glyph at {size}");
            assert!(px.contains(&0xff16_a34a), "no background at {size}");
            assert_eq!(px[0], 0, "corner must be transparent at {size}");
        }
    }

    #[test]
    fn two_digits_fill_a_16_pixel_icon_with_a_margin() {
        let px = icon_pixels(16, "88", RED);
        let (l, t, r, b) = glyph_box(&px, 16);
        assert_eq!((l, r), (1, 14), "14 pixels wide, 1 pixel margin");
        assert_eq!(b - t + 1, 10, "10 pixels tall");
    }

    #[test]
    fn one_glyph_uses_the_large_font() {
        let px = icon_pixels(16, "C", BLUE);
        let (l, t, r, b) = glyph_box(&px, 16);
        assert_eq!((r - l + 1, b - t + 1), (10, 14));
    }

    #[test]
    fn unknown_glyphs_leave_a_plain_square() {
        let px = icon_pixels(16, "?", GREY);
        assert!(!px.contains(&WHITE));
    }
}
