//! Miniature "window being dragged" pictures for the setup page that asks which drag
//! animation to use. Drawn once with plain shapes; each shows the effect mid-drag.

use sivix_compositor::Painter;
use sivix_core::drag_fx::DragFx;
use sivix_theme::Color;

fn white(a: f32) -> Color {
    Color::WHITE.with_alpha(a)
}

/// The little Files window used in every picture. `(x, y)` is its top-left corner.
fn window(p: &Painter, x: f32, y: f32, w: f32, h: f32) {
    p.fill_rrect(x, y, w, h, 7.0, Color::hex(0x242428));
    p.fill_rrect(x, y, w, 15.0, 7.0, Color::hex(0x2c2c31));
    p.fill_rect(x, y + 9.0, w, 7.0, Color::hex(0x2c2c31));
    for i in 0..3 {
        p.fill_circle(x + 9.0 + i as f32 * 8.0, y + 7.5, 2.4, white(0.4));
    }
    p.fill_rect(x, y + 15.0, 34.0, h - 15.0, Color::hex(0x1c1c20));
    let cols = [0xe01b24u32, 0x62a0ea, 0x33d17a, 0xff7800, 0xc061cb, 0xe5a50a];
    for (i, c) in cols.iter().enumerate() {
        let (cx, cy) = ((i % 3) as f32, (i / 3) as f32);
        p.fill_rrect(
            x + 42.0 + cx * 24.0,
            y + 24.0 + cy * 22.0,
            17.0,
            13.0,
            3.0,
            Color::hex(*c),
        );
    }
}

/// The same window bent sideways: `bend` gives the offset at a height from 0 to 1.
fn bent(p: &Painter, x: f32, y: f32, w: f32, h: f32, bend: impl Fn(f32) -> f32) {
    let n = (h / 2.0).ceil() as usize;
    let row = h / n as f32;
    for i in 0..n {
        let top = y + i as f32 * row;
        p.push_clip(0.0, top, x + w * 2.0, row + 0.3);
        window(p, x + bend((i as f32 + 0.5) / n as f32), y, w, h);
        p.pop_clip();
    }
}

pub fn paint(p: &Painter, fx: DragFx, w: f32, h: f32, accent: Color) {
    // A dark, slightly purple desktop with a hint of the accent in the corner.
    p.fill_rrect_vgradient(0.0, 0.0, w, h, 0.0, Color::hex(0x2a1633), Color::hex(0x14101c));
    p.fill_glow(w * 0.85, h * 1.0, w * 0.7, accent.with_alpha(0.30));
    let (ww, wh) = (w * 0.50, h * 0.50);
    let (x, y) = (w * 0.36, h * 0.26);
    match fx {
        DragFx::Wobble => bent(p, x, y, ww, wh, |f| -20.0 * f * f + 5.0 * (f * 7.0).sin() * f),
        DragFx::Lean => bent(p, x, y, ww, wh, |f| 26.0 * (0.5 - f)),
        DragFx::Comet => {
            for i in 0..12 {
                let t = (i + 1) as f32 / 12.0;
                let inset = (1.0 - t) * wh * 0.34;
                let (dx, dy) = ((1.0 - t) * -58.0, (1.0 - t) * 22.0);
                p.fill_rrect(x + dx + inset, y + dy + inset, ww - 2.0 * inset, wh - 2.0 * inset, 9.0, accent.with_alpha(0.22 * t * t + 0.02));
            }
            window(p, x, y, ww, wh);
        }
        DragFx::Off => window(p, x, y, ww, wh),
    }
    // The pointer holding the title bar.
    let (cx, cy) = (x + ww * 0.55, y + 8.0);
    p.fill_circle(cx, cy, 3.0, white(0.9));
}
