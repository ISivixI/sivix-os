//! The Adwaita look in numbers: colours, accents, sizes and motion. Shared by the
//! Direct2D shell and the egui apps (Settings, Setup) so they can never drift apart.

pub mod motion;

/// Linear-blend friendly colour, straight (non-premultiplied) alpha, 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: a as f32 / 255.0,
        }
    }
    pub const fn hex(rgb: u32) -> Self {
        Self::rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255)
    }
    pub const fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }
    pub const WHITE: Color = Color::hex(0xffffff);
    pub const BLACK: Color = Color::hex(0x000000);
    pub const TRANSPARENT: Color = Color::rgba8(0, 0, 0, 0);

    /// "#rrggbb", used to recolour symbolic SVG icons.
    pub fn to_hex(self) -> String {
        let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("#{:02x}{:02x}{:02x}", c(self.r), c(self.g), c(self.b))
    }

    pub fn mix(self, other: Color, t: f32) -> Color {
        let l = |a: f32, b: f32| a + (b - a) * t;
        Color {
            r: l(self.r, other.r),
            g: l(self.g, other.g),
            b: l(self.b, other.b),
            a: l(self.a, other.a),
        }
    }

    /// Packed key for caches (e.g. one recoloured SVG per colour).
    pub fn key(self) -> u32 {
        let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        c(self.r) << 24 | c(self.g) << 16 | c(self.b) << 8 | c(self.a)
    }
}

/// libadwaita accent colours (GNOME 47+). Values are the "accent_bg" swatches.
pub const ACCENTS: [(&str, u32); 9] = [
    ("blue", 0x3584e4),
    ("teal", 0x2190a4),
    ("green", 0x3a944a),
    ("yellow", 0xc88800),
    ("orange", 0xed5b00),
    ("red", 0xe62d42),
    ("pink", 0xd56199),
    ("purple", 0x9141ac),
    ("slate", 0x6f8396),
];

pub fn accent_by_name(name: &str) -> Color {
    ACCENTS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, c)| Color::hex(*c))
        .unwrap_or(Color::hex(0x3584e4))
}

/// Every colour the shell draws with, for one light/dark mode and accent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub accent: Color,
    pub on_accent: Color,
    /// GNOME's top bar is black in both modes.
    pub panel_bg: Color,
    pub panel_fg: Color,
    /// Hover / pressed highlight on the panel buttons.
    pub panel_hover: Color,
    pub panel_active: Color,
    /// Quick Settings / calendar popover.
    pub popover_bg: Color,
    pub popover_border: Color,
    pub fg: Color,
    pub dim_fg: Color,
    /// Quick-settings toggle pill when off, and its hover.
    pub toggle_off: Color,
    pub toggle_off_hover: Color,
    /// Rounded "cards" inside popovers (calendar day cells hover, notification list).
    pub card: Color,
    pub slider_trough: Color,
    pub dash_bg: Color,
    pub dash_hover: Color,
    pub running_dot: Color,
    pub tooltip_bg: Color,
    pub tooltip_fg: Color,
    pub shadow: Color,
    pub destructive: Color,
}

impl Palette {
    pub fn new(dark: bool, accent: Color) -> Self {
        let white = Color::WHITE;
        let ink = Color::rgba8(0, 0, 6, 255);
        if dark {
            Self {
                dark,
                accent,
                on_accent: white,
                panel_bg: Color::BLACK,
                panel_fg: Color::hex(0xf6f5f4),
                panel_hover: white.with_alpha(0.14),
                panel_active: white.with_alpha(0.22),
                popover_bg: Color::hex(0x222226),
                popover_border: white.with_alpha(0.07),
                fg: white,
                dim_fg: white.with_alpha(0.55),
                toggle_off: white.with_alpha(0.10),
                toggle_off_hover: white.with_alpha(0.15),
                card: white.with_alpha(0.06),
                slider_trough: white.with_alpha(0.15),
                dash_bg: Color::hex(0x2e2e32).with_alpha(0.94),
                dash_hover: white.with_alpha(0.12),
                running_dot: white.with_alpha(0.85),
                tooltip_bg: Color::hex(0x2e2e32).with_alpha(0.96),
                tooltip_fg: white,
                shadow: Color::BLACK.with_alpha(0.32),
                destructive: Color::hex(0xe01b24),
            }
        } else {
            Self {
                dark,
                accent,
                on_accent: white,
                panel_bg: Color::BLACK,
                panel_fg: Color::hex(0xf6f5f4),
                panel_hover: white.with_alpha(0.14),
                panel_active: white.with_alpha(0.22),
                popover_bg: Color::hex(0xfafafb),
                popover_border: ink.with_alpha(0.10),
                fg: ink.with_alpha(0.80),
                dim_fg: ink.with_alpha(0.55),
                toggle_off: ink.with_alpha(0.07),
                toggle_off_hover: ink.with_alpha(0.11),
                card: ink.with_alpha(0.04),
                slider_trough: ink.with_alpha(0.12),
                dash_bg: Color::hex(0xfafafb).with_alpha(0.94),
                dash_hover: ink.with_alpha(0.08),
                running_dot: ink.with_alpha(0.75),
                tooltip_bg: Color::hex(0x2e2e32).with_alpha(0.96),
                tooltip_fg: white,
                shadow: Color::BLACK.with_alpha(0.18),
                destructive: Color::hex(0xe01b24),
            }
        }
    }
}

/// Sizes in logical pixels (multiply by the monitor's DPI scale).
pub mod metrics {
    pub const PANEL_HEIGHT: f32 = 32.0;
    pub const PANEL_FONT_PX: f32 = 14.5;
    pub const PANEL_BUTTON_PAD_X: f32 = 12.0;
    pub const PANEL_BUTTON_RADIUS: f32 = 99.0;
    pub const PANEL_BUTTON_INSET_Y: f32 = 3.0;
    pub const PANEL_ICON: f32 = 16.0;
    pub const PANEL_ICON_GAP: f32 = 8.0;
    /// The workspace-indicator pill (GNOME 45+): active dot is a wider pill.
    pub const WS_DOT: f32 = 7.0;
    pub const WS_PILL_W: f32 = 30.0;

    pub const POPOVER_RADIUS: f32 = 22.0;
    pub const POPOVER_PAD: f32 = 12.0;
    pub const POPOVER_GAP_BELOW_PANEL: f32 = 6.0;
    pub const SHADOW_MARGIN: f32 = 18.0;

    pub const QS_WIDTH: f32 = 372.0;
    pub const QS_TOGGLE_H: f32 = 52.0;
    pub const QS_SPACING: f32 = 10.0;
    pub const QS_SLIDER_H: f32 = 40.0;
    pub const QS_HEADER_BUTTON: f32 = 40.0;

    pub const CAL_WIDTH: f32 = 330.0;
    pub const CAL_CELL: f32 = 40.0;

    pub const DASH_PAD: f32 = 6.0;
    pub const DASH_ITEM_PAD: f32 = 6.0;
    pub const DASH_RADIUS: f32 = 22.0;
    pub const DASH_BOTTOM_MARGIN: f32 = 8.0;
    pub const DASH_DOT: f32 = 5.0;
    pub const DASH_LABEL_BAND: f32 = 48.0;
    pub const DASH_SEPARATOR_W: f32 = 1.0;
}

/// Preferred UI font, then fallbacks that ship with Windows 11.
pub const FONT_FAMILIES: [&str; 3] = ["Adwaita Sans", "Cantarell", "Segoe UI Variable Text"];
