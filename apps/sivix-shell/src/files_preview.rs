//! Miniature Sivix Files windows for the setup page that asks how Files should look.
//! Drawn once with plain shapes, so they cost nothing and always match the real looks.

use sivix_compositor::Painter;
use sivix_core::files_look::FilesLook;
use sivix_theme::Color;

const FOLDERS: [u32; 8] = [
    0x62a0ea, 0xe5a50a, 0x33d17a, 0xff7800, 0xc061cb, 0xe01b24, 0x62a0ea, 0x9141ac,
];

fn white(a: f32) -> Color {
    Color::WHITE.with_alpha(a)
}

/// A folder glyph: body plus a tab.
fn folder(p: &Painter, x: f32, y: f32, w: f32, h: f32, c: Color) {
    p.fill_rrect(x, y - h * 0.16, w * 0.46, h * 0.3, h * 0.12, c.mix(Color::WHITE, 0.2));
    p.fill_rrect(x, y, w, h, h * 0.16, c);
}

pub fn paint(p: &Painter, look: FilesLook, w: f32, h: f32) {
    let red = Color::hex(0xe01b24);
    match look {
        FilesLook::Classic => {
            p.fill_rect(0.0, 0.0, w, h, Color::hex(0x242428));
            p.fill_rect(0.0, 0.0, 62.0, h, Color::hex(0x1c1c20));
            p.fill_rrect(10.0, 9.0, 14.0, 14.0, 4.0, red);
            for i in 0..6 {
                let y = 34.0 + i as f32 * 20.0;
                if i == 2 {
                    p.fill_rrect(6.0, y - 3.0, 50.0, 16.0, 6.0, red.with_alpha(0.25));
                }
                p.fill_circle(15.0, y + 5.0, 3.5, Color::hex(FOLDERS[i % FOLDERS.len()]));
                p.fill_rrect(24.0, y + 2.0, 26.0, 6.0, 3.0, white(0.22));
            }
            p.fill_rect(62.0, 0.0, w - 62.0, 28.0, Color::hex(0x2c2c31));
            p.fill_rrect(106.0, 7.0, w - 190.0, 14.0, 7.0, Color::BLACK.with_alpha(0.25));
            for i in 0..3 {
                p.fill_circle(74.0 + i as f32 * 10.0, 14.0, 3.0, white(0.35));
            }
            p.fill_circle(w - 20.0, 14.0, 4.0, white(0.35));
            p.fill_circle(w - 34.0, 14.0, 4.0, white(0.35));
            for (i, c) in FOLDERS.iter().enumerate() {
                let (cx, cy) = ((i % 4) as f32, (i / 4) as f32);
                let (x, y) = (74.0 + cx * 50.0, 44.0 + cy * 58.0);
                if i == 5 {
                    p.fill_rrect(x - 6.0, y - 8.0, 46.0, 52.0, 9.0, red.with_alpha(0.2));
                    p.stroke_rrect(x - 6.0, y - 8.0, 46.0, 52.0, 9.0, red, 1.5);
                }
                folder(p, x, y, 34.0, 26.0, Color::hex(*c));
                p.fill_rrect(x + 3.0, y + 33.0, 28.0, 4.0, 2.0, white(0.28));
            }
            p.fill_rect(62.0, h - 14.0, w - 62.0, 14.0, Color::hex(0x2c2c31));
        }
        FilesLook::Windows => {
            p.fill_rect(0.0, 0.0, w, h, Color::hex(0x202024));
            p.fill_rect(0.0, 0.0, w, 20.0, Color::hex(0x151518));
            p.fill_rrect(6.0, 5.0, 64.0, 20.0, 5.0, Color::hex(0x202024));
            p.fill_rrect(14.0, 12.0, 8.0, 7.0, 2.0, Color::hex(0xe5a50a));
            p.fill_rrect(28.0, 13.0, 34.0, 5.0, 2.5, white(0.3));
            p.fill_rect(w - 36.0, 9.0, 8.0, 2.0, white(0.3));
            p.fill_rect(w - 22.0, 7.0, 6.0, 6.0, white(0.0));
            p.stroke_rrect(w - 24.0, 7.0, 6.0, 6.0, 1.0, white(0.3), 1.0);
            // Nav row.
            for i in 0..3 {
                p.fill_circle(14.0 + i as f32 * 14.0, 33.0, 4.0, white(0.3));
            }
            p.fill_rrect(56.0, 26.0, w - 150.0, 14.0, 4.0, Color::hex(0x161619));
            p.fill_rrect(w - 86.0, 26.0, 78.0, 14.0, 4.0, Color::hex(0x161619));
            // Command bar.
            p.fill_rrect(8.0, 46.0, 34.0, 14.0, 4.0, red);
            for i in 0..5 {
                p.fill_circle(56.0 + i as f32 * 14.0, 53.0, 3.5, white(0.32));
            }
            p.fill_rrect(w - 90.0, 49.0, 30.0, 8.0, 4.0, white(0.18));
            p.fill_rrect(w - 52.0, 49.0, 30.0, 8.0, 4.0, white(0.18));
            p.fill_rect(0.0, 66.0, w, 1.0, white(0.07));
            // Nav pane.
            p.fill_rect(0.0, 67.0, 66.0, h - 67.0, Color::hex(0x1a1a1e));
            for i in 0..7 {
                let y = 74.0 + i as f32 * 14.0;
                if i == 2 {
                    p.fill_rrect(4.0, y - 3.0, 58.0, 12.0, 4.0, red.with_alpha(0.2));
                    p.fill_rrect(5.0, y - 1.0, 2.0, 8.0, 1.0, red);
                }
                p.fill_rrect(10.0, y, 7.0, 6.0, 2.0, Color::hex(FOLDERS[i % 8]));
                p.fill_rrect(22.0, y + 0.5, 30.0, 5.0, 2.5, white(0.22));
            }
            // Details list.
            for (i, x) in [74.0, w - 150.0, w - 96.0, w - 46.0].into_iter().enumerate() {
                p.fill_rrect(x, 72.0, if i == 0 { 30.0 } else { 26.0 }, 4.0, 2.0, white(0.26));
            }
            p.fill_rect(66.0, 82.0, w - 66.0, 1.0, white(0.07));
            for i in 0..6 {
                let y = 87.0 + i as f32 * 12.5;
                if i == 1 {
                    p.fill_rrect(70.0, y - 2.0, w - 76.0, 11.0, 3.0, red.with_alpha(0.18));
                }
                p.fill_rrect(76.0, y, 7.0, 6.0, 2.0, Color::hex(FOLDERS[i % 8]));
                p.fill_rrect(90.0, y + 0.5, 40.0 + (i * 7 % 20) as f32, 5.0, 2.5, white(0.3));
                p.fill_rrect(w - 150.0, y + 0.5, 34.0, 4.0, 2.0, white(0.16));
                p.fill_rrect(w - 96.0, y + 0.5, 26.0, 4.0, 2.0, white(0.16));
                p.fill_rrect(w - 46.0, y + 0.5, 16.0, 4.0, 2.0, white(0.16));
            }
            p.fill_rect(0.0, h - 11.0, w, 11.0, Color::hex(0x151518));
        }
        FilesLook::Glass => {
            p.fill_rrect_vgradient(0.0, 0.0, w, h, 0.0, Color::hex(0x2c0d16), Color::hex(0x0d0407));
            p.fill_glow(w * 0.3, 0.0, h * 0.9, red.with_alpha(0.32));
            p.fill_glow(w, h, h, Color::hex(0xb0124a).with_alpha(0.34));
            // Floating sidebar.
            p.fill_rrect(8.0, 8.0, 62.0, h - 16.0, 12.0, white(0.1));
            p.stroke_rrect(8.5, 8.5, 61.0, h - 17.0, 12.0, white(0.16), 1.0);
            p.fill_rrect(16.0, 16.0, 12.0, 12.0, 4.0, red);
            for i in 0..5 {
                let y = 38.0 + i as f32 * 19.0;
                if i == 1 {
                    p.fill_rrect(13.0, y - 3.0, 48.0, 15.0, 7.0, red.with_alpha(0.3));
                }
                p.fill_circle(21.0, y + 4.5, 3.5, Color::hex(FOLDERS[i % FOLDERS.len()]));
                p.fill_rrect(29.0, y + 2.0, 26.0, 5.0, 2.5, white(0.28));
            }
            // Header pill.
            p.fill_rrect(82.0, 9.0, w - 92.0, 16.0, 8.0, white(0.1));
            p.stroke_rrect(82.5, 9.5, w - 93.0, 15.0, 8.0, white(0.16), 1.0);
            p.fill_rrect(112.0, 14.0, 60.0, 6.0, 3.0, white(0.3));
            // Tiles.
            for i in 0..6 {
                let (cx, cy) = ((i % 3) as f32, (i / 3) as f32);
                let tw = (w - 92.0 - 16.0) / 3.0;
                let (x, y) = (82.0 + cx * (tw + 8.0), 34.0 + cy * 56.0);
                p.fill_rrect(x, y, tw, 50.0, 12.0, white(0.08));
                if i == 1 {
                    p.fill_rrect(x, y, tw, 50.0, 12.0, red.with_alpha(0.22));
                    p.stroke_rrect(x + 0.75, y + 0.75, tw - 1.5, 48.5, 12.0, red, 1.5);
                } else {
                    p.stroke_rrect(x + 0.5, y + 0.5, tw - 1.0, 49.0, 12.0, white(0.14), 1.0);
                }
                folder(p, x + tw / 2.0 - 13.0, y + 11.0, 26.0, 20.0, Color::hex(FOLDERS[i % FOLDERS.len()]));
                p.fill_rrect(x + tw / 2.0 - 12.0, y + 38.0, 24.0, 4.0, 2.0, white(0.3));
            }
            // Dock.
            let dw = 110.0;
            p.fill_rrect(82.0 + (w - 92.0 - dw) / 2.0, h - 28.0, dw, 20.0, 10.0, white(0.14));
            p.stroke_rrect(82.5 + (w - 92.0 - dw) / 2.0, h - 27.5, dw - 1.0, 19.0, 10.0, white(0.18), 1.0);
            p.fill_rrect(86.0 + (w - 92.0 - dw) / 2.0, h - 25.0, 30.0, 14.0, 7.0, red);
            for i in 0..3 {
                p.fill_circle(
                    82.0 + (w - 92.0 - dw) / 2.0 + 50.0 + i as f32 * 20.0,
                    h - 18.0,
                    3.5,
                    white(0.4),
                );
            }
        }
    }
}
