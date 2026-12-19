//! Colours of the Settings design (option B): dark, GNOME-style, red accent.

use sivix_compositor::Color;

pub const HEADER_H: f32 = 56.0;

pub fn header_bg() -> Color {
    Color::hex(0x2c2c31)
}
pub fn content_bg() -> Color {
    Color::hex(0x242428)
}
pub fn surface() -> Color {
    Color::hex(0x2e2e33)
}
pub fn field() -> Color {
    Color::hex(0x2c2c31)
}
pub fn accent() -> Color {
    Color::hex(0xe01b24)
}
pub fn accent_soft() -> Color {
    accent().with_alpha(0.2)
}
pub fn text() -> Color {
    Color::WHITE.with_alpha(0.92)
}
pub fn dim() -> Color {
    Color::WHITE.with_alpha(0.58)
}
pub fn faint() -> Color {
    Color::WHITE.with_alpha(0.38)
}
pub fn hover() -> Color {
    Color::WHITE.with_alpha(0.06)
}
pub fn pressed() -> Color {
    Color::WHITE.with_alpha(0.11)
}
pub fn separator() -> Color {
    Color::WHITE.with_alpha(0.07)
}
pub fn track() -> Color {
    Color::hex(0x4a4a52)
}
/// Icons ignore alpha, so these are solid mixes.
pub fn icon() -> Color {
    Color::hex(0xdadae0)
}
