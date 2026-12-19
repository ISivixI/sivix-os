//! The A2 look: gradient, colour-coded folders and file-type tiles, drawn from primitives.

use sivix_compositor::{Align, Color, Painter, Weight};
use sivix_files_core::{folder_style, tile, Entry, Kind};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;

pub fn lighten(c: Color, t: f32) -> Color {
    c.mix(Color::WHITE, t)
}

pub fn darken(c: Color, t: f32) -> Color {
    c.mix(Color::BLACK, t)
}

/// Dark text on light tiles (yellow ZIPs), white on the rest.
fn on_color(c: Color) -> Color {
    let l = 0.299 * c.r + 0.587 * c.g + 0.114 * c.b;
    if l > 0.6 {
        Color::hex(0x2e2e33)
    } else {
        Color::WHITE
    }
}

/// Shortens `text` with "…" so it fits `max_w`.
pub fn fit(p: &Painter, text: &str, size: f32, weight: Weight, max_w: f32) -> String {
    if p.measure(text, size, weight).0 <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let s: String = chars[..mid].iter().collect::<String>() + "…";
        if p.measure(&s, size, weight).0 <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>() + "…"
}

/// A folder in a `s`×`s` box at (x, y).
pub fn folder(p: &Painter, x: f32, y: f32, s: f32, name: &str) {
    let (base, glyph) = match folder_style(name) {
        Some((c, g)) => (Color::hex(c), Some(g)),
        None => (Color::hex(0x62a0ea), None),
    };
    folder_colored(p, x, y, s, base, glyph);
}

pub fn folder_colored(p: &Painter, x: f32, y: f32, s: f32, base: Color, glyph: Option<&str>) {
    let r = s * 0.09;
    if s >= 48.0 {
        p.soft_shadow(
            x + s * 0.03,
            y + s * 0.34,
            s * 0.94,
            s * 0.58,
            r,
            Color::BLACK.with_alpha(0.28),
            s * 0.07,
        );
    }
    p.fill_rrect(x + s * 0.05, y + s * 0.12, s * 0.42, s * 0.26, r, darken(base, 0.16));
    p.fill_rrect_vgradient(
        x,
        y + s * 0.24,
        s,
        s * 0.64,
        r,
        lighten(base, 0.30),
        base,
    );
    if let Some(g) = glyph {
        let gs = s * 0.34;
        p.icon(
            g,
            x + (s - gs) / 2.0,
            y + s * 0.24 + (s * 0.64 - gs) / 2.0,
            gs,
            Color::WHITE,
        );
    }
}

/// A decoded thumbnail ready to draw.
pub struct Pic<'a> {
    pub bmp: &'a ID2D1Bitmap1,
    pub w: u32,
    pub h: u32,
}

/// A file in a `s`×`s` box at (x, y): a thumbnail when there is one, else a tile.
pub fn file(p: &Painter, x: f32, y: f32, s: f32, e: &Entry, pic: Option<Pic>) {
    if let Some(pic) = pic {
        let k = (s / pic.w.max(1) as f32).min(s / pic.h.max(1) as f32);
        let (dw, dh) = (pic.w as f32 * k, pic.h as f32 * k);
        let (ix, iy) = (x + (s - dw) / 2.0, y + (s - dh) / 2.0);
        if e.kind == Kind::Executable {
            // A real app icon: no frame, no shadow.
            p.image(pic.bmp, ix, iy, dw, dh, 1.0);
            return;
        }
        let r = s * 0.07;
        p.soft_shadow(ix, iy + s * 0.03, dw, dh, r, Color::BLACK.with_alpha(0.4), s * 0.06);
        p.image_rounded(pic.bmp, pic.w, pic.h, ix, iy, dw, dh, r);
        p.stroke_rrect(ix, iy, dw, dh, r, Color::WHITE.with_alpha(0.12), 1.0);
        if e.kind == Kind::Video {
            let d = s * 0.30;
            p.fill_circle(ix + dw / 2.0, iy + dh / 2.0, d / 2.0, Color::BLACK.with_alpha(0.55));
            p.icon(
                "media-playback-start",
                ix + dw / 2.0 - d * 0.26,
                iy + dh / 2.0 - d * 0.26,
                d * 0.52,
                Color::WHITE,
            );
        }
        return;
    }

    let (label, col) = tile(e.kind, &e.ext);
    let base = Color::hex(col);
    match e.kind {
        // Badges: the whole tile is the type colour.
        Kind::Archive | Kind::Executable | Kind::Image | Kind::Video | Kind::Audio => {
            let b = s * 0.86;
            let (bx, by) = (x + (s - b) / 2.0, y + (s - b) / 2.0);
            let r = b * 0.2;
            p.soft_shadow(bx, by + b * 0.05, b, b, r, Color::BLACK.with_alpha(0.35), b * 0.08);
            p.fill_rrect_vgradient(bx, by, b, b, r, lighten(base, 0.22), darken(base, 0.08));
            let fg = on_color(base);
            let glyph = match e.kind {
                Kind::Image => Some("image-x-generic"),
                Kind::Video => Some("media-playback-start"),
                _ => None,
            };
            if let Some(g) = glyph {
                let gs = b * 0.42;
                p.icon(g, bx + (b - gs) / 2.0, by + b * 0.16, gs, fg);
                p.text(&label, bx, by + b * 0.62, b, b * 0.24, b * 0.17, Weight::Bold, Align::Center, fg);
            } else {
                p.text(&label, bx, by, b, b, b * 0.26, Weight::Bold, Align::Center, fg);
            }
        }
        // Everything else: a page with a coloured label.
        _ => {
            let (pw, ph) = (s * 0.70, s * 0.88);
            let (px, py) = (x + (s - pw) / 2.0, y + (s - ph) / 2.0);
            let r = s * 0.08;
            p.soft_shadow(px, py + s * 0.03, pw, ph, r, Color::BLACK.with_alpha(0.35), s * 0.07);
            p.fill_rrect_vgradient(px, py, pw, ph, r, Color::hex(0xffffff), Color::hex(0xe4e4ea));
            let line = Color::hex(0xc9c9d2);
            for (i, f) in [0.78, 0.6].iter().enumerate() {
                p.fill_rrect(
                    px + pw * 0.14,
                    py + ph * (0.13 + 0.09 * i as f32),
                    pw * f * 0.9,
                    s * 0.035,
                    s * 0.018,
                    line,
                );
            }
            let (lx, ly, lw, lh) = (px + pw * 0.1, py + ph * 0.48, pw * 0.8, ph * 0.26);
            p.fill_rrect(lx, ly, lw, lh, s * 0.05, base);
            p.text(&label, lx, ly, lw, lh, s * 0.17, Weight::Bold, Align::Center, on_color(base));
        }
    }
}
