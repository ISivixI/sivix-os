//! Desktop widgets, the platform-independent half: the four looks, which widgets are
//! on, where they sit, and the small bits of arithmetic and parsing behind them
//! (weather JSON, units, hour labels). Drawing and Windows calls live in the shell.

use serde::{Deserialize, Serialize};

/// How widgets are dressed. The names match what setup shows.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum WidgetStyle {
    /// Frosted, see-through cards with a bright edge.
    #[default]
    Glass,
    /// Flat dark cards, like the rest of Sivix OS.
    Solid,
    /// Pale, soft cards with dark text.
    Light,
    /// No cards: just text on the wallpaper.
    Minimal,
}

impl WidgetStyle {
    pub const ALL: [WidgetStyle; 4] = [
        WidgetStyle::Glass,
        WidgetStyle::Solid,
        WidgetStyle::Light,
        WidgetStyle::Minimal,
    ];

    pub fn name(self) -> &'static str {
        match self {
            WidgetStyle::Glass => "Liquid glass",
            WidgetStyle::Solid => "Solid",
            WidgetStyle::Light => "Light frosted",
            WidgetStyle::Minimal => "Minimal",
        }
    }

    pub fn blurb(self) -> &'static str {
        match self {
            WidgetStyle::Glass => "Frosted, see-through cards",
            WidgetStyle::Solid => "Flat cards that match Sivix OS",
            WidgetStyle::Light => "Pale and soft, for bright wallpapers",
            WidgetStyle::Minimal => "Just text on your wallpaper",
        }
    }

    /// The word used on the command line and in settings, e.g. `--widgets glass`.
    pub fn id(self) -> &'static str {
        match self {
            WidgetStyle::Glass => "glass",
            WidgetStyle::Solid => "solid",
            WidgetStyle::Light => "light",
            WidgetStyle::Minimal => "minimal",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id().eq_ignore_ascii_case(s))
    }

    /// Dark text on a light card (true) or white text (false).
    pub fn dark_text(self) -> bool {
        self == WidgetStyle::Light
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct WidgetsCfg {
    pub enabled: bool,
    pub style: WidgetStyle,
    pub clock: bool,
    pub weather: bool,
    pub calendar: bool,
    pub system: bool,
    pub media: bool,
    pub note: bool,
    /// None = follow the PC's region (Fahrenheit for the US).
    pub fahrenheit: Option<bool>,
    /// City for the weather widget, e.g. "Chicago". Empty = ask Windows where we are.
    pub city: String,
    /// Widgets the user has dragged somewhere: kind id -> top-left corner (logical px).
    /// A widget that is not here sits in its column.
    pub positions: std::collections::BTreeMap<String, [f32; 2]>,
}

impl Default for WidgetsCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            style: WidgetStyle::Glass,
            clock: true,
            weather: true,
            calendar: true,
            system: true,
            media: true,
            note: true,
            fahrenheit: None,
            city: String::new(),
            positions: Default::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WidgetKind {
    Clock,
    Weather,
    Calendar,
    System,
    Media,
    Note,
}

impl WidgetKind {
    pub const ALL: [WidgetKind; 6] = [
        WidgetKind::Clock,
        WidgetKind::Weather,
        WidgetKind::Media,
        WidgetKind::Calendar,
        WidgetKind::System,
        WidgetKind::Note,
    ];

    /// Logical px. The clock has no card in some styles but keeps the same footprint.
    pub fn size(self) -> (f32, f32) {
        match self {
            WidgetKind::Clock => (420.0, 132.0),
            WidgetKind::Weather => (320.0, 190.0),
            WidgetKind::Media => (320.0, 92.0),
            WidgetKind::Calendar => (260.0, 246.0),
            WidgetKind::System => (260.0, 190.0),
            WidgetKind::Note => (260.0, 126.0),
        }
    }

    /// The word used to remember where the user put this widget.
    pub fn id(self) -> &'static str {
        match self {
            WidgetKind::Clock => "clock",
            WidgetKind::Weather => "weather",
            WidgetKind::Calendar => "calendar",
            WidgetKind::System => "system",
            WidgetKind::Media => "media",
            WidgetKind::Note => "note",
        }
    }

    /// Left column or right column of the desktop.
    pub fn on_left(self) -> bool {
        matches!(
            self,
            WidgetKind::Clock | WidgetKind::Weather | WidgetKind::Media
        )
    }
}

impl WidgetsCfg {
    pub fn has(&self, k: WidgetKind) -> bool {
        match k {
            WidgetKind::Clock => self.clock,
            WidgetKind::Weather => self.weather,
            WidgetKind::Calendar => self.calendar,
            WidgetKind::System => self.system,
            WidgetKind::Media => self.media,
            WidgetKind::Note => self.note,
        }
    }

    pub fn set(&mut self, k: WidgetKind, on: bool) {
        match k {
            WidgetKind::Clock => self.clock = on,
            WidgetKind::Weather => self.weather = on,
            WidgetKind::Calendar => self.calendar = on,
            WidgetKind::System => self.system = on,
            WidgetKind::Media => self.media = on,
            WidgetKind::Note => self.note = on,
        }
    }

    pub fn any_on(&self) -> bool {
        WidgetKind::ALL.into_iter().any(|k| self.has(k))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub kind: WidgetKind,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub const MARGIN: f32 = 48.0;
pub const GAP: f32 = 16.0;

/// Keep a widget's top-left corner so the whole widget stays on screen and below the bar.
pub fn clamp_pos(x: f32, y: f32, w: f32, h: f32, screen_w: f32, screen_h: f32, top: f32) -> (f32, f32) {
    let max_x = (screen_w - w).max(0.0);
    let max_y = (screen_h - h).max(top);
    (x.clamp(0.0, max_x), y.clamp(top, max_y))
}

/// Places the enabled widgets in two columns, top to bottom, inside the usable part of
/// a screen (logical px): `top` is the bottom edge of the top bar, `bottom` the space
/// kept free for the dock. A widget that doesn't fit is left out rather than overlapping
/// the next one.
pub fn layout(cfg: &WidgetsCfg, screen_w: f32, screen_h: f32, top: f32, bottom: f32) -> Vec<Placed> {
    let mut out = Vec::new();
    for left in [true, false] {
        let mut y = top + 34.0;
        for k in WidgetKind::ALL {
            if k.on_left() != left || !cfg.has(k) {
                continue;
            }
            let (w, h) = k.size();
            if let Some(pos) = cfg.positions.get(k.id()) {
                // Put there by the user: keep it on screen, and leave the column alone.
                let (x, y) = clamp_pos(pos[0], pos[1], w, h, screen_w, screen_h, top);
                out.push(Placed { kind: k, x, y, w, h });
                continue;
            }
            if y + h > screen_h - bottom {
                continue;
            }
            let x = if left { MARGIN } else { screen_w - MARGIN - w };
            // A column never reaches into the other one on a narrow screen.
            if left && x + w > screen_w / 2.0 || !left && x < screen_w / 2.0 {
                continue;
            }
            out.push(Placed { kind: k, x, y, w, h });
            y += h + GAP;
        }
    }
    out
}

// ---- Weather -------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    pub place: String,
    pub temp: f32,
    pub code: u32,
    pub high: f32,
    pub low: f32,
    /// The current hour and the next four: (hour 0-23, temperature).
    pub hours: Vec<(u32, f32)>,
}

pub fn url_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.trim().bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

pub fn geocode_url(city: &str) -> String {
    format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&language=en&format=json",
        url_encode(city)
    )
}

pub fn forecast_url(lat: f64, lon: f64, fahrenheit: bool) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}\
         &current=temperature_2m,weather_code&hourly=temperature_2m\
         &daily=temperature_2m_max,temperature_2m_min&forecast_days=2&timezone=auto{}",
        if fahrenheit { "&temperature_unit=fahrenheit" } else { "" }
    )
}

/// (latitude, longitude, display name) of the first match.
pub fn parse_geocode(json: &str) -> Option<(f64, f64, String)> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let r = v.get("results")?.get(0)?;
    Some((
        r.get("latitude")?.as_f64()?,
        r.get("longitude")?.as_f64()?,
        r.get("name")?.as_str()?.to_string(),
    ))
}

/// The city out of an IP-location reply (ipapi.co's `{"city": ...}`).
pub fn parse_ip_city(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let c = v.get("city")?.as_str()?.trim();
    (!c.is_empty()).then(|| c.to_string())
}

pub fn parse_forecast(json: &str, place: &str) -> Option<Weather> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let cur = v.get("current")?;
    let temp = cur.get("temperature_2m")?.as_f64()? as f32;
    let code = cur.get("weather_code")?.as_u64()? as u32;
    let now = cur.get("time")?.as_str()?;
    let hour_prefix = format!("{}:00", now.get(..13)?);
    let times = v.get("hourly")?.get("time")?.as_array()?;
    let temps = v.get("hourly")?.get("temperature_2m")?.as_array()?;
    let start = times
        .iter()
        .position(|t| t.as_str().is_some_and(|t| t >= hour_prefix.as_str()))?;
    let mut hours = Vec::new();
    for i in start..(start + 5).min(times.len()).min(temps.len()) {
        let t = times[i].as_str()?;
        let h: u32 = t.get(11..13)?.parse().ok()?;
        hours.push((h, temps[i].as_f64()? as f32));
    }
    let daily = v.get("daily")?;
    let high = daily.get("temperature_2m_max")?.get(0)?.as_f64()? as f32;
    let low = daily.get("temperature_2m_min")?.get(0)?.as_f64()? as f32;
    Some(Weather {
        place: place.to_string(),
        temp,
        code,
        high,
        low,
        hours,
    })
}

/// WMO weather codes, as Open-Meteo reports them.
pub fn weather_text(code: u32) -> &'static str {
    match code {
        0 => "Clear",
        1 => "Mostly clear",
        2 => "Partly cloudy",
        3 => "Cloudy",
        45 | 48 => "Fog",
        51..=57 => "Drizzle",
        61..=65 | 80..=82 => "Rain",
        66 | 67 => "Freezing rain",
        71..=77 | 85 | 86 => "Snow",
        95..=99 => "Thunderstorm",
        _ => "Unknown",
    }
}

/// "Now" for the first entry, then "1 PM" or "13:00" depending on the clock style.
pub fn hour_label(i: usize, hour: u32, h24: bool) -> String {
    if i == 0 {
        return "Now".into();
    }
    if h24 {
        format!("{hour:02}:00")
    } else {
        let h = if hour.is_multiple_of(12) { 12 } else { hour % 12 };
        format!("{h} {}", if hour < 12 { "AM" } else { "PM" })
    }
}

pub fn degrees(t: f32) -> String {
    format!("{}\u{b0}", t.round() as i32)
}

// ---- This PC ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PcStats {
    /// 0.0 to 1.0
    pub cpu: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub disk_used: u64,
    pub disk_total: u64,
}

pub fn gigabytes(bytes: u64) -> String {
    let g = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if g >= 100.0 {
        format!("{g:.0}")
    } else {
        format!("{g:.1}")
    }
}

pub fn percent(frac: f32) -> String {
    format!("{}%", (frac.clamp(0.0, 1.0) * 100.0).round() as i32)
}

impl PcStats {
    pub fn mem_frac(&self) -> f32 {
        frac(self.mem_used, self.mem_total)
    }
    pub fn disk_frac(&self) -> f32 {
        frac(self.disk_used, self.disk_total)
    }
}

fn frac(a: u64, b: u64) -> f32 {
    if b == 0 {
        0.0
    } else {
        (a as f64 / b as f64).clamp(0.0, 1.0) as f32
    }
}

// ---- Media and notes ----------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

/// Up to `max` non-empty lines of the note, each cut to `width` characters.
pub fn note_lines(text: &str, max: usize, width: usize) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(max)
        .map(|l| {
            if l.chars().count() > width {
                let cut: String = l.chars().take(width.saturating_sub(1)).collect();
                format!("{}\u{2026}", cut.trim_end())
            } else {
                l.to_string()
            }
        })
        .collect()
}

pub fn note_path() -> std::path::PathBuf {
    crate::config_dir().join("note.txt")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_widgets_keep_their_place_and_stay_on_screen() {
        let mut cfg = WidgetsCfg::default();
        cfg.positions.insert("clock".into(), [500.0, 300.0]);
        cfg.positions.insert("note".into(), [9000.0, -50.0]);
        let l = layout(&cfg, 1920.0, 1080.0, 32.0, 100.0);
        let clock = l.iter().find(|p| p.kind == WidgetKind::Clock).unwrap();
        assert_eq!((clock.x, clock.y), (500.0, 300.0));
        let note = l.iter().find(|p| p.kind == WidgetKind::Note).unwrap();
        assert_eq!(note.x, 1920.0 - note.w);
        assert_eq!(note.y, 32.0);
        // The weather was under the clock; with the clock moved it takes the top slot.
        let weather = l.iter().find(|p| p.kind == WidgetKind::Weather).unwrap();
        assert_eq!(weather.x, MARGIN);
        assert_eq!(weather.y, 32.0 + 34.0);
    }

    #[test]
    fn defaults_and_old_configs() {
        let c: crate::config::Config = serde_json::from_str(r#"{"setup_done":true}"#).unwrap();
        assert!(!c.widgets.enabled);
        assert_eq!(c.widgets.style, WidgetStyle::Glass);
        assert!(c.widgets.has(WidgetKind::Weather));
        let c: crate::config::Config =
            serde_json::from_str(r#"{"widgets":{"enabled":true,"style":"minimal","note":false}}"#).unwrap();
        assert!(c.widgets.enabled && !c.widgets.note);
        assert_eq!(c.widgets.style, WidgetStyle::Minimal);
    }

    #[test]
    fn ip_city() {
        assert_eq!(parse_ip_city(r#"{"city":"Leeds","region":"England"}"#).as_deref(), Some("Leeds"));
        assert_eq!(parse_ip_city(r#"{"city":""}"#), None);
        assert_eq!(parse_ip_city(r#"{"error":true}"#), None);
        assert_eq!(parse_ip_city("not json"), None);
    }

    #[test]
    fn style_ids_round_trip() {
        for s in WidgetStyle::ALL {
            assert_eq!(WidgetStyle::from_id(s.id()), Some(s));
        }
        assert_eq!(WidgetStyle::from_id("GLASS"), Some(WidgetStyle::Glass));
        assert_eq!(WidgetStyle::from_id("nope"), None);
    }

    #[test]
    fn layout_uses_two_columns_and_never_overlaps() {
        let cfg = WidgetsCfg::default();
        let p = layout(&cfg, 1920.0, 1080.0, 30.0, 100.0);
        assert_eq!(p.len(), 6);
        for a in &p {
            assert!(a.y >= 64.0 && a.y + a.h <= 980.0);
            for b in &p {
                if a.kind != b.kind {
                    let apart = a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                    assert!(apart, "{:?} overlaps {:?}", a.kind, b.kind);
                }
            }
        }
        let clock = p.iter().find(|w| w.kind == WidgetKind::Clock).unwrap();
        let cal = p.iter().find(|w| w.kind == WidgetKind::Calendar).unwrap();
        assert_eq!(clock.x, MARGIN);
        assert_eq!(cal.x + cal.w, 1920.0 - MARGIN);
    }

    #[test]
    fn disabled_widgets_close_the_gap() {
        let mut cfg = WidgetsCfg::default();
        cfg.set(WidgetKind::Weather, false);
        let p = layout(&cfg, 1920.0, 1080.0, 30.0, 100.0);
        let clock = p.iter().find(|w| w.kind == WidgetKind::Clock).unwrap();
        let media = p.iter().find(|w| w.kind == WidgetKind::Media).unwrap();
        assert_eq!(media.y, clock.y + clock.h + GAP);
        assert!(!p.iter().any(|w| w.kind == WidgetKind::Weather));
    }

    #[test]
    fn what_does_not_fit_is_left_out() {
        let cfg = WidgetsCfg::default();
        let p = layout(&cfg, 1366.0, 520.0, 30.0, 90.0);
        for w in &p {
            assert!(w.y + w.h <= 520.0 - 90.0);
        }
        assert!(p.len() < 6);
        // A very narrow screen would put the columns on top of each other.
        assert!(layout(&cfg, 600.0, 900.0, 30.0, 90.0).iter().all(|w| w.x + w.w <= 600.0));
    }

    #[test]
    fn nothing_on_means_nothing_placed() {
        let mut cfg = WidgetsCfg::default();
        for k in WidgetKind::ALL {
            cfg.set(k, false);
        }
        assert!(!cfg.any_on());
        assert!(layout(&cfg, 1920.0, 1080.0, 30.0, 100.0).is_empty());
    }

    #[test]
    fn urls() {
        assert_eq!(url_encode("New York"), "New%20York");
        assert_eq!(url_encode("São Paulo"), "S%C3%A3o%20Paulo");
        assert!(geocode_url("Chicago").contains("name=Chicago"));
        let u = forecast_url(41.85, -87.65, true);
        assert!(u.contains("latitude=41.8500") && u.contains("temperature_unit=fahrenheit"));
        assert!(!forecast_url(1.0, 2.0, false).contains("fahrenheit"));
    }

    const FORECAST: &str = r#"{
      "current":{"time":"2026-12-19T11:30","temperature_2m":42.4,"weather_code":3},
      "hourly":{"time":["2026-12-19T10:00","2026-12-19T11:00","2026-12-19T12:00","2026-12-19T13:00","2026-12-19T14:00","2026-12-19T15:00","2026-12-19T16:00"],
                "temperature_2m":[40.0,42.0,44.0,46.0,45.0,43.0,41.0]},
      "daily":{"temperature_2m_max":[47.2,40.0],"temperature_2m_min":[36.1,30.0]}}"#;

    #[test]
    fn forecast_is_read() {
        let w = parse_forecast(FORECAST, "New York").unwrap();
        assert_eq!(w.place, "New York");
        assert_eq!(degrees(w.temp), "42\u{b0}");
        assert_eq!(w.code, 3);
        assert_eq!(degrees(w.high), "47\u{b0}");
        assert_eq!(degrees(w.low), "36\u{b0}");
        // Starts at the hour we are in (11:00), five entries.
        assert_eq!(w.hours.iter().map(|h| h.0).collect::<Vec<_>>(), vec![11, 12, 13, 14, 15]);
        assert_eq!(weather_text(w.code), "Cloudy");
    }

    #[test]
    fn broken_forecasts_are_none() {
        assert!(parse_forecast("not json", "x").is_none());
        assert!(parse_forecast(r#"{"current":{}}"#, "x").is_none());
        assert!(parse_geocode(r#"{"results":[]}"#).is_none());
        assert!(parse_geocode(r#"{}"#).is_none());
    }

    #[test]
    fn geocode_is_read() {
        let g = parse_geocode(r#"{"results":[{"name":"Chicago","latitude":41.85,"longitude":-87.65,"country":"US"}]}"#).unwrap();
        assert_eq!(g.2, "Chicago");
        assert!((g.0 - 41.85).abs() < 1e-9 && (g.1 + 87.65).abs() < 1e-9);
    }

    #[test]
    fn hour_labels() {
        assert_eq!(hour_label(0, 11, false), "Now");
        assert_eq!(hour_label(1, 13, false), "1 PM");
        assert_eq!(hour_label(1, 0, false), "12 AM");
        assert_eq!(hour_label(2, 12, false), "12 PM");
        assert_eq!(hour_label(1, 13, true), "13:00");
    }

    #[test]
    fn pc_numbers() {
        let s = PcStats {
            cpu: 0.234,
            mem_used: 8_700_000_000,
            mem_total: 17_179_869_184,
            disk_used: 300,
            disk_total: 0,
        };
        assert_eq!(percent(s.cpu), "23%");
        assert_eq!(gigabytes(s.mem_total), "16.0");
        assert_eq!(gigabytes(250 * 1024 * 1024 * 1024), "250");
        assert_eq!(s.disk_frac(), 0.0);
        assert!(s.mem_frac() > 0.5 && s.mem_frac() < 0.51);
        assert_eq!(percent(2.0), "100%");
    }

    #[test]
    fn note_text_is_trimmed_and_cut() {
        let l = note_lines("  one \n\n two\nthree\nfour\nfive\nsix", 5, 40);
        assert_eq!(l, vec!["one", "two", "three", "four", "five"]);
        let long = note_lines("abcdefghijklmnopqrstuvwxyz", 3, 10);
        assert_eq!(long[0].chars().count(), 10);
        assert!(long[0].ends_with('\u{2026}'));
    }
}
