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

// --- Windows style --------------------------------------------------------------------

pub const WIN_SIDE_W: f32 = 232.0;
pub const WIN_TABS_H: f32 = 42.0;
pub const WIN_NAV_H: f32 = 52.0;
pub const WIN_CMD_H: f32 = 46.0;
pub const WIN_COLS_H: f32 = 32.0;
pub const WIN_STATUS_H: f32 = 34.0;
pub const WIN_TOP_H: f32 = WIN_TABS_H + WIN_NAV_H + WIN_CMD_H;

pub fn win_tabs_bg() -> Color {
    Color::hex(0x151518)
}
pub fn win_bar_bg() -> Color {
    Color::hex(0x202024)
}
pub fn win_side_bg() -> Color {
    Color::hex(0x1a1a1e)
}
pub fn win_content_bg() -> Color {
    Color::hex(0x202024)
}
pub fn win_field_bg() -> Color {
    Color::hex(0x161619)
}

// --- Glass ----------------------------------------------------------------------------

pub const GL_MARGIN: f32 = 18.0;
pub const GL_SIDE_W: f32 = 196.0;
pub const GL_HEADER_H: f32 = 52.0;
pub const GL_STATUS_H: f32 = 52.0;
pub const GL_CONTENT_X: f32 = GL_MARGIN * 2.0 + GL_SIDE_W;

pub fn glass_fill() -> Color {
    Color::WHITE.with_alpha(0.075)
}
pub fn glass_fill_strong() -> Color {
    Color::WHITE.with_alpha(0.11)
}
pub fn glass_edge() -> Color {
    Color::WHITE.with_alpha(0.15)
}
