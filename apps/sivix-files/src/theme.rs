//! Colours of the "A2" design (dark, GNOME-style, red accent).

use sivix_compositor::Color;

pub const SIDE_W: f32 = 250.0;
pub const HEADER_H: f32 = 64.0;
pub const STATUS_H: f32 = 44.0;

pub fn side_bg() -> Color {
    Color::hex(0x1c1c20)
}
pub fn header_bg() -> Color {
    Color::hex(0x2c2c31)
}
pub fn content_bg() -> Color {
    Color::hex(0x242428)
}
pub fn accent() -> Color {
    Color::hex(0xe01b24)
}
pub fn text() -> Color {
    Color::WHITE.with_alpha(0.92)
}
pub fn dim() -> Color {
    Color::WHITE.with_alpha(0.56)
}
pub fn faint() -> Color {
    Color::WHITE.with_alpha(0.36)
}
pub fn hover() -> Color {
    Color::WHITE.with_alpha(0.06)
}
pub fn pressed() -> Color {
    Color::WHITE.with_alpha(0.11)
}
pub fn selected() -> Color {
    accent().with_alpha(0.2)
}
pub fn separator() -> Color {
    Color::WHITE.with_alpha(0.07)
}
/// Icons ignore alpha, so these are solid mixes.
pub fn icon() -> Color {
    Color::hex(0xdadae0)
}
pub fn icon_dim() -> Color {
    Color::hex(0x6f6f78)
}
