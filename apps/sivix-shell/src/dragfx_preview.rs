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

fn rings(p: &Painter, x: f32, y: f32, w: f32, h: f32, c: Color, n: usize, peak: f32) {
    for i in (0..n).rev() {
        let o = 2.0 + i as f32 * 1.7;
        let a = peak * (1.0 - i as f32 / n as f32).powi(2);
        p.stroke_rrect(x - o, y - o, w + 2.0 * o, h + 2.0 * o, 7.0 + o, c.with_alpha(a), 1.8);
    }
}

pub fn paint(p: &Painter, fx: DragFx, w: f32, h: f32, accent: Color) {
    // A dark, slightly purple desktop with a hint of the accent in the corner.
    p.fill_rrect_vgradient(0.0, 0.0, w, h, 0.0, Color::hex(0x2a1633), Color::hex(0x14101c));
    p.fill_glow(w * 0.85, h * 1.0, w * 0.7, accent.with_alpha(0.30));
    let (ww, wh) = (w * 0.50, h * 0.50);
    let (x, y) = (w * 0.36, h * 0.26);
    match fx {
        DragFx::Lift => {
            for i in (0..10).rev() {
                let o = 1.0 + i as f32 * 1.6;
                let a = 0.30 * (1.0 - i as f32 / 10.0).powi(2);
                p.stroke_rrect(x - o, y - o, ww + 2.0 * o, wh + 2.0 * o + o * 0.3, 7.0 + o, Color::BLACK.with_alpha(a), 1.8);
            }
            rings(p, x, y, ww, wh, accent, 8, 0.5);
            p.stroke_rrect(x - 1.5, y - 1.5, ww + 3.0, wh + 3.0, 8.5, accent.with_alpha(0.55), 1.5);
            window(p, x, y, ww, wh);
        }
        DragFx::Ghost => {
            for (k, a) in [(3.0, 0.35), (2.0, 0.62), (1.0, 1.0)] {
                let (gx, gy) = (x - k * 15.0, y + k * 6.0);
                p.fill_rrect(gx, gy, ww, wh, 7.0, accent.with_alpha(0.14 * a));
                p.stroke_rrect(gx + 0.75, gy + 0.75, ww - 1.5, wh - 1.5, 7.0, accent.with_alpha(0.9 * a), 1.5);
            }
            window(p, x, y, ww, wh);
        }
        DragFx::Jelly => {
            // The outline has been left behind and is stretching back.
            let (ox, oy) = (x - 12.0, y + 6.0);
            rings(p, ox, oy, ww + 8.0, wh + 3.0, accent, 6, 0.35);
            p.stroke_rrect(ox - 1.5, oy - 1.5, ww + 11.0, wh + 6.0, 8.5, accent.with_alpha(0.9), 2.0);
            window(p, x, y, ww, wh);
        }
        DragFx::Pulse => {
            p.stroke_rrect(x - 12.0, y - 12.0, ww + 24.0, wh + 24.0, 18.0, accent.with_alpha(0.42), 2.0);
            p.stroke_rrect(x - 1.5, y - 1.5, ww + 3.0, wh + 3.0, 8.5, accent.with_alpha(0.9), 2.0);
            let fw = ww * 0.86;
            for i in 0..10 {
                let t = i as f32 / 10.0;
                let hh = 22.0 - t * 19.0;
                let inset = t * fw * 0.30;
                p.fill_rrect(x + (ww - fw) / 2.0 + inset, y + wh - 1.0, fw - 2.0 * inset, hh, hh / 2.0, accent.with_alpha(0.09));
            }
            window(p, x, y, ww, wh);
        }
        DragFx::Off => window(p, x, y, ww, wh),
    }
    // The pointer holding the title bar.
    let (cx, cy) = (x + ww * 0.55, y + 8.0);
    p.fill_circle(cx, cy, 3.0, white(0.9));
}
