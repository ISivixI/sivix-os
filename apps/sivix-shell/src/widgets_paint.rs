//! Drawing for the desktop widgets, in all four looks. Used twice: by the real widgets
//! on the desktop, and by setup, which paints a whole sample desktop per look so the
//! previews can never drift from what you actually get.
//!
//! Every function draws one widget with its top-left corner at (x, y) in logical px.
//! Nothing here touches Windows except through the `Painter`.

use sivix_compositor::{Align, Painter, Weight};
use sivix_core::calendar::month_grid;
use sivix_core::widgets::{
    self as w, NowPlaying, PcStats, WidgetKind, WidgetStyle, Weather,
};
use sivix_theme::Color;

/// Room around each widget layer for its shadow.
pub const PAD: f32 = 28.0;

#[derive(Clone, Debug, PartialEq)]
pub enum WState {
    Loading,
    /// No city set and Windows wouldn't say where we are.
    NeedCity,
    Failed,
    Ready(Weather),
}

#[derive(Clone, Debug)]
pub struct Data {
    pub time: String,
    pub date: String,
    pub weather: WState,
    pub h24: bool,
    pub year: i32,
    pub month: u32,
    pub today: u32,
    pub month_title: String,
    /// 0 = Monday.
    pub first_wd: u32,
    pub weekday_letters: [String; 7],
    pub pc: PcStats,
    pub media: NowPlaying,
    pub note: Vec<String>,
}

impl Data {
    /// Made-up but plausible numbers, for setup's previews.
    pub fn sample() -> Self {
        Self {
            time: "11:36".into(),
            date: "Saturday, December 19".into(),
            weather: WState::Ready(Weather {
                place: "New York".into(),
                temp: 42.0,
                code: 3,
                high: 47.0,
                low: 36.0,
                hours: vec![(11, 42.0), (12, 44.0), (13, 46.0), (14, 45.0), (15, 43.0)],
            }),
            h24: false,
            year: 2026,
            month: 12,
            today: 19,
            month_title: "December 2026".into(),
            first_wd: 6,
            weekday_letters: ["M", "T", "W", "T", "F", "S", "S"].map(String::from),
            pc: PcStats {
                cpu: 0.23,
                mem_used: 8_700_000_000,
                mem_total: 17_179_869_184,
                disk_used: 61,
                disk_total: 100,
            },
            media: NowPlaying {
                title: "Slow Morning".into(),
                artist: "Artist name".into(),
                playing: false,
            },
            note: vec![
                "Email the draft".into(),
                "Pick up parcel at 3".into(),
                "Renew library books".into(),
            ],
        }
    }
}

struct Look {
    text: Color,
    sub: Color,
    lab: Color,
    track: Color,
    bars: [Color; 3],
    today_bg: Color,
    today_fg: Color,
    btn: Color,
    radius: f32,
}

fn look(st: WidgetStyle) -> Look {
    let h = Color::hex;
    match st {
        WidgetStyle::Glass => Look {
            text: Color::WHITE,
            sub: Color::WHITE.with_alpha(0.92),
            lab: Color::WHITE.with_alpha(0.9),
            track: Color::WHITE.with_alpha(0.28),
            bars: [h(0xa8cdff), h(0xa6f5c6), h(0xffe38f)],
            today_bg: Color::WHITE,
            today_fg: h(0x14163a),
            btn: Color::WHITE.with_alpha(0.22),
            radius: 26.0,
        },
        WidgetStyle::Solid => Look {
            text: Color::WHITE,
            sub: h(0xcfcfd8),
            lab: h(0xb4b4c0),
            track: Color::WHITE.with_alpha(0.14),
            bars: [h(0x62a0ea), h(0x8ff0a4), h(0xf9c440)],
            today_bg: h(0x3584e4),
            today_fg: Color::WHITE,
            btn: h(0x3d3d46),
            radius: 16.0,
        },
        WidgetStyle::Light => Look {
            text: h(0x1c1c22),
            sub: h(0x44444f),
            lab: h(0x555563),
            track: Color::BLACK.with_alpha(0.12),
            bars: [h(0x3584e4), h(0x26a269), h(0xe5a50a)],
            today_bg: h(0x3584e4),
            today_fg: Color::WHITE,
            btn: Color::BLACK.with_alpha(0.08),
            radius: 22.0,
        },
        WidgetStyle::Minimal => Look {
            text: Color::WHITE,
            sub: h(0xe4e4ee),
            lab: h(0xd6d6e2),
            track: Color::WHITE.with_alpha(0.3),
            bars: [Color::WHITE; 3],
            today_bg: Color::WHITE,
            today_fg: h(0x14142a),
            btn: Color::TRANSPARENT,
            radius: 0.0,
        },
    }
}

/// Text, with a faint dark copy underneath when there is no card to read it against.
fn txt(
    p: &Painter,
    shadow: bool,
    s: &str,
    x: f32,
    y: f32,
    wd: f32,
    h: f32,
    size: f32,
    wt: Weight,
    al: Align,
    c: Color,
) {
    if shadow {
        p.text(s, x + 1.0, y + 1.5, wd, h, size, wt, al, Color::BLACK.with_alpha(0.4));
    }
    p.text(s, x, y, wd, h, size, wt, al, c);
}

/// The card behind a widget. Minimal has none.
fn card(p: &Painter, st: WidgetStyle, x: f32, y: f32, wd: f32, h: f32, tint: Option<Color>) {
    let l = look(st);
    let r = l.radius;
    match st {
        WidgetStyle::Glass => {
            p.soft_shadow(x, y, wd, h, r, Color::rgba8(8, 10, 40, 110), 22.0);
            p.fill_rrect(x, y, wd, h, r, Color::WHITE.with_alpha(0.10));
            if let Some(t) = tint {
                p.fill_rrect(x, y, wd, h, r, t);
            }
            p.fill_rrect_vgradient(x, y, wd, h, r, Color::WHITE.with_alpha(0.20), Color::WHITE.with_alpha(0.05));
            // The sheen along the top edge.
            p.fill_rrect_vgradient(
                x + 6.0,
                y + 3.0,
                wd - 12.0,
                h * 0.42,
                (r - 4.0).max(2.0),
                Color::WHITE.with_alpha(0.22),
                Color::WHITE.with_alpha(0.0),
            );
            p.stroke_rrect(x, y, wd, h, r, Color::WHITE.with_alpha(0.42), 1.2);
            p.stroke_rrect(x + 1.5, y + 1.5, wd - 3.0, h - 3.0, r - 1.5, Color::WHITE.with_alpha(0.12), 1.0);
        }
        WidgetStyle::Solid => {
            p.soft_shadow(x, y, wd, h, r, Color::BLACK.with_alpha(0.28), 10.0);
            p.fill_rrect(x, y, wd, h, r, tint.unwrap_or(Color::hex(0x2b2b31)));
            p.stroke_rrect(x, y, wd, h, r, Color::WHITE.with_alpha(0.07), 1.0);
        }
        WidgetStyle::Light => {
            p.soft_shadow(x, y, wd, h, r, Color::rgba8(90, 60, 120, 70), 20.0);
            p.fill_rrect(x, y, wd, h, r, Color::WHITE.with_alpha(0.66));
            if let Some(t) = tint {
                p.fill_rrect(x, y, wd, h, r, t);
            }
            p.stroke_rrect(x, y, wd, h, r, Color::WHITE.with_alpha(0.85), 1.5);
        }
        WidgetStyle::Minimal => {}
    }
}

fn upper(s: &str) -> String {
    s.to_uppercase()
}

// ---- The six widgets ---------------------------------------------------------------

pub fn paint_widget(p: &Painter, kind: WidgetKind, st: WidgetStyle, x: f32, y: f32, d: &Data) {
    let (wd, h) = kind.size();
    match kind {
        WidgetKind::Clock => clock(p, st, x, y, wd, h, d),
        WidgetKind::Weather => weather(p, st, x, y, wd, h, d),
        WidgetKind::Media => media(p, st, x, y, wd, h, d),
        WidgetKind::Calendar => calendar(p, st, x, y, wd, h, d),
        WidgetKind::System => system(p, st, x, y, wd, h, d),
        WidgetKind::Note => note(p, st, x, y, wd, h, d),
    }
}

fn clock(p: &Painter, st: WidgetStyle, x: f32, y: f32, wd: f32, _h: f32, d: &Data) {
    let l = look(st);
    let sh = st != WidgetStyle::Light;
    let big = if st == WidgetStyle::Minimal { Weight::Regular } else { Weight::Semibold };
    // Shrink the time to fit rather than let "PM" run off the edge.
    let mut size = 92.0;
    let (tw, _) = p.measure(&d.time, size, big);
    if tw > wd - 8.0 {
        size = (size * (wd - 8.0) / tw).floor();
    }
    txt(p, sh, &d.time, x, y, wd, 100.0, size, big, Align::Leading, l.text);
    txt(p, sh, &d.date, x + 2.0, y + 98.0, wd, 30.0, 18.0, Weight::Medium, Align::Leading, l.text);
}

fn weather(p: &Painter, st: WidgetStyle, x: f32, y: f32, wd: f32, h: f32, d: &Data) {
    let l = look(st);
    let flat = st == WidgetStyle::Minimal;
    card(p, st, x, y, wd, h, None);
    let (ix, iw) = if flat { (x, wd) } else { (x + 16.0, wd - 32.0) };
    let place = match &d.weather {
        WState::Ready(wx) if !wx.place.is_empty() => format!(" \u{b7} {}", upper(&wx.place)),
        _ => String::new(),
    };
    txt(p, flat, &format!("WEATHER{place}"), ix, y + 14.0, iw, 18.0, 12.0, Weight::Semibold, Align::Leading, l.lab);
    match &d.weather {
        WState::Ready(wx) => {
            let size = if flat { 60.0 } else { 54.0 };
            let tw = if flat { Weight::Regular } else { Weight::Semibold };
            txt(p, flat, &w::degrees(wx.temp), ix, y + 42.0, 150.0, 66.0, size, tw, Align::Leading, l.text);
            txt(p, flat, w::weather_text(wx.code), ix + iw - 150.0, y + 54.0, 150.0, 22.0, 15.0, Weight::Semibold, Align::Trailing, l.text);
            txt(
                p,
                flat,
                &format!("H {}  L {}", w::degrees(wx.high), w::degrees(wx.low)),
                ix + iw - 150.0,
                y + 78.0,
                150.0,
                20.0,
                13.0,
                Weight::Regular,
                Align::Trailing,
                l.sub,
            );
            if flat {
                p.fill_rect(ix, y + h - 62.0, iw, 1.0, Color::WHITE.with_alpha(0.3));
            }
            let n = wx.hours.len().clamp(1, 5);
            let cw = iw / 5.0;
            for (i, (hr, t)) in wx.hours.iter().take(n).enumerate() {
                let cx = ix + cw * i as f32;
                txt(p, flat, &w::hour_label(i, *hr, d.h24), cx, y + h - 54.0, cw, 16.0, 11.0, Weight::Regular, Align::Center, l.lab);
                txt(p, flat, &w::degrees(*t), cx, y + h - 36.0, cw, 20.0, 14.0, Weight::Semibold, Align::Center, l.text);
            }
        }
        other => {
            let msg = match other {
                WState::Loading => "Getting the weather\u{2026}",
                WState::NeedCity => "Add your city: Settings, Sivix desktop, Weather city.",
                _ => "Couldn't reach the weather service. Trying again soon.",
            };
            p.text_wrapped(msg, ix, y + 70.0, iw, 60.0, 14.0, Weight::Regular, Align::Center, l.sub);
        }
    }
}

/// Hit boxes of the three media buttons, relative to the widget's top-left corner.
pub fn media_buttons() -> [(f32, f32, f32); 3] {
    let (wd, h) = WidgetKind::Media.size();
    let bx = wd - 14.0 - 104.0;
    let cy = h / 2.0;
    [(bx + 14.0, cy, 15.0), (bx + 52.0, cy, 19.0), (bx + 90.0, cy, 15.0)]
}

fn media(p: &Painter, st: WidgetStyle, x: f32, y: f32, wd: f32, h: f32, d: &Data) {
    let l = look(st);
    let flat = st == WidgetStyle::Minimal;
    card(p, st, x, y, wd, h, None);
    let ax = if flat { x } else { x + 14.0 };
    let ay = y + (h - 56.0) / 2.0;
    p.fill_rrect_vgradient(ax, ay, 56.0, 56.0, if flat { 8.0 } else { 10.0 }, Color::hex(0x7a3fa0), Color::hex(0x1c71d8));
    let (title, artist) = if d.media.title.is_empty() {
        ("Nothing playing".to_string(), "Play something to see it here".to_string())
    } else {
        (d.media.title.clone(), d.media.artist.clone())
    };
    let tx = ax + 68.0;
    let tw = x + wd - 118.0 - tx;
    p.push_clip(tx, y, tw.max(10.0), h);
    txt(p, flat, &title, tx, ay + 4.0, 400.0, 22.0, 14.0, Weight::Semibold, Align::Leading, l.text);
    txt(p, flat, &artist, tx, ay + 28.0, 400.0, 20.0, 13.0, Weight::Regular, Align::Leading, l.sub);
    p.pop_clip();
    for (i, (cx, cy, r)) in media_buttons().into_iter().enumerate() {
        let (cx, cy) = (x + cx, y + cy);
        if i == 1 {
            if flat {
                p.stroke_rrect(cx - r, cy - r, r * 2.0, r * 2.0, r, Color::WHITE.with_alpha(0.8), 1.4);
            } else {
                p.fill_circle(cx, cy, r, l.btn);
            }
            if d.media.playing {
                let c = l.text;
                p.fill_rrect(cx - 6.0, cy - 7.0, 4.5, 14.0, 1.5, c);
                p.fill_rrect(cx + 1.5, cy - 7.0, 4.5, 14.0, 1.5, c);
            } else {
                p.icon("media-playback-start", cx - 8.0, cy - 8.0, 16.0, l.text);
            }
        } else {
            let name = if i == 0 { "go-previous" } else { "go-next" };
            p.icon(name, cx - 8.0, cy - 8.0, 16.0, l.text);
        }
    }
}

fn calendar(p: &Painter, st: WidgetStyle, x: f32, y: f32, wd: f32, h: f32, d: &Data) {
    let l = look(st);
    let flat = st == WidgetStyle::Minimal;
    card(p, st, x, y, wd, h, None);
    let ix = if flat { x } else { x + 12.0 };
    let iw = if flat { wd } else { wd - 24.0 };
    txt(p, flat, &d.month_title, ix + 4.0, y + 12.0, iw, 24.0, 15.0, Weight::Semibold, Align::Leading, l.text);
    let cw = iw / 7.0;
    for (i, letter) in d.weekday_letters.iter().enumerate() {
        txt(p, flat, letter, ix + cw * i as f32, y + 40.0, cw, 16.0, 11.0, Weight::Semibold, Align::Center, l.lab);
    }
    for (i, c) in month_grid(d.year, d.month, d.first_wd).iter().enumerate() {
        let (col, row) = ((i % 7) as f32, (i / 7) as f32);
        let cx = ix + cw * col + cw / 2.0;
        let cy = y + 72.0 + row * 28.0;
        let today = c.in_month && c.day == d.today;
        if today {
            p.fill_circle(cx, cy, 13.0, l.today_bg);
        }
        let color = if today {
            l.today_fg
        } else if c.in_month {
            l.text
        } else {
            l.text.with_alpha(0.5)
        };
        txt(p, flat && !today, &c.day.to_string(), cx - 15.0, cy - 11.0, 30.0, 22.0, 13.0, Weight::Medium, Align::Center, color);
    }
}

fn system(p: &Painter, st: WidgetStyle, x: f32, y: f32, wd: f32, h: f32, d: &Data) {
    let l = look(st);
    let flat = st == WidgetStyle::Minimal;
    card(p, st, x, y, wd, h, None);
    let ix = if flat { x } else { x + 16.0 };
    let iw = if flat { wd } else { wd - 32.0 };
    txt(p, flat, "THIS PC", ix, y + 14.0, iw, 18.0, 12.0, Weight::Semibold, Align::Leading, l.lab);
    let rows = [
        ("Processor", w::percent(d.pc.cpu), d.pc.cpu),
        (
            "Memory",
            format!("{} of {} GB", w::gigabytes(d.pc.mem_used), w::gigabytes(d.pc.mem_total)),
            d.pc.mem_frac(),
        ),
        ("Disk C:", format!("{} used", w::percent(d.pc.disk_frac())), d.pc.disk_frac()),
    ];
    let bh = if flat { 3.0 } else { 6.0 };
    for (i, (name, val, f)) in rows.iter().enumerate() {
        let ry = y + 42.0 + i as f32 * 48.0;
        txt(p, flat, name, ix, ry, iw, 18.0, 13.0, Weight::Regular, Align::Leading, l.text);
        txt(p, flat, val, ix, ry, iw, 18.0, 13.0, Weight::Regular, Align::Trailing, l.sub);
        p.fill_rrect(ix, ry + 26.0, iw, bh, bh / 2.0, l.track);
        let fw = (iw * f).max(bh);
        p.fill_rrect(ix, ry + 26.0, fw, bh, bh / 2.0, l.bars[i]);
    }
}

fn note(p: &Painter, st: WidgetStyle, x: f32, y: f32, wd: f32, h: f32, d: &Data) {
    let flat = st == WidgetStyle::Minimal;
    let yellow = Color::hex(0xf6d32d);
    let (tint, text, lab) = match st {
        WidgetStyle::Glass => (Some(Color::rgba8(255, 200, 70, 92)), Color::WHITE, Color::hex(0xfff3c2)),
        WidgetStyle::Solid => (Some(yellow), Color::hex(0x241f00), Color::hex(0x4a3d00)),
        WidgetStyle::Light => (Some(Color::rgba8(255, 236, 140, 200)), Color::hex(0x2a2400), Color::hex(0x5a4a00)),
        WidgetStyle::Minimal => (None, Color::WHITE, Color::hex(0xf2e27a)),
    };
    card(p, st, x, y, wd, h, tint);
    let ix = x + 16.0;
    if flat {
        p.fill_rect(x, y + 6.0, 4.0, h - 12.0, yellow);
    }
    txt(p, flat, "NOTE", ix, y + 14.0, wd - 32.0, 18.0, 12.0, Weight::Bold, Align::Leading, lab);
    if d.note.is_empty() {
        txt(p, flat, "Click to write a note", ix, y + 40.0, wd - 32.0, 20.0, 14.0, Weight::Regular, Align::Leading, text.with_alpha(0.7));
    }
    for (i, line) in d.note.iter().take(4).enumerate() {
        txt(p, flat, line, ix, y + 38.0 + i as f32 * 20.0, wd - 32.0, 20.0, 14.0, Weight::Regular, Align::Leading, text);
    }
}

// ---- Setup preview: a whole sample desktop -----------------------------------------

/// The wallpaper that suits a look, over (0, 0, w, h).
pub fn paint_wallpaper(p: &Painter, st: WidgetStyle, wd: f32, h: f32) {
    let c = Color::hex;
    p.push_clip(0.0, 0.0, wd, h);
    match st {
        WidgetStyle::Glass => {
            p.fill_rect(0.0, 0.0, wd, h, c(0x12143a));
            p.fill_glow(wd * 0.18, h * 0.22, wd * 0.5, Color::rgba8(255, 95, 162, 190));
            p.fill_glow(wd * 0.82, h * 0.18, wd * 0.5, Color::rgba8(91, 140, 255, 215));
            p.fill_glow(wd * 0.72, h * 0.9, wd * 0.5, Color::rgba8(45, 226, 197, 150));
            p.fill_glow(wd * 0.14, h * 0.95, wd * 0.42, Color::rgba8(255, 184, 107, 150));
        }
        WidgetStyle::Solid => {
            p.fill_rrect_vgradient(0.0, 0.0, wd, h, 0.0, c(0x1f1b38), c(0x573a78));
        }
        WidgetStyle::Light => {
            p.fill_rrect_vgradient(0.0, 0.0, wd, h, 0.0, c(0xffd9c0), c(0xa9b9f5));
            p.fill_glow(wd * 0.3, h * 0.4, wd * 0.45, Color::rgba8(243, 150, 190, 150));
        }
        WidgetStyle::Minimal => {
            p.fill_rrect_vgradient(0.0, 0.0, wd, h * 0.48, 0.0, c(0x0e1330), c(0x2a2250));
            p.fill_rrect_vgradient(0.0, h * 0.48 - 1.0, wd, h * 0.34 + 1.0, 0.0, c(0x2a2250), c(0x6b3d62));
            p.fill_rrect_vgradient(0.0, h * 0.82 - 1.0, wd, h * 0.18 + 1.0, 0.0, c(0x6b3d62), c(0xb95f58));
        }
    }
    p.pop_clip();
}

pub fn paint_dock(p: &Painter, st: WidgetStyle, x: f32, y: f32, wd: f32, h: f32) {
    let r = 22.0;
    match st {
        WidgetStyle::Glass => {
            p.fill_rrect(x, y, wd, h, r, Color::WHITE.with_alpha(0.12));
            p.fill_rrect_vgradient(x, y, wd, h, r, Color::WHITE.with_alpha(0.22), Color::WHITE.with_alpha(0.05));
            p.stroke_rrect(x, y, wd, h, r, Color::WHITE.with_alpha(0.4), 1.2);
        }
        WidgetStyle::Solid => {
            p.fill_rrect(x, y, wd, h, r, Color::hex(0x1f1f24));
            p.stroke_rrect(x, y, wd, h, r, Color::WHITE.with_alpha(0.08), 1.0);
        }
        WidgetStyle::Light => {
            p.fill_rrect(x, y, wd, h, r, Color::WHITE.with_alpha(0.58));
            p.stroke_rrect(x, y, wd, h, r, Color::WHITE.with_alpha(0.85), 1.2);
        }
        WidgetStyle::Minimal => {
            p.fill_rrect(x, y, wd, h, r, Color::BLACK.with_alpha(0.35));
            p.stroke_rrect(x, y, wd, h, r, Color::WHITE.with_alpha(0.12), 1.0);
        }
    }
    let colors = [0xe66100_u32, 0x1c71d8, 0x26a269, 0x9141ac, 0xc01c28, 0x5e5c64];
    let total = colors.len() as f32 * 46.0 + (colors.len() as f32 - 1.0) * 14.0;
    let mut ix = x + (wd - total) / 2.0;
    for col in colors {
        p.fill_rrect(ix, y + (h - 46.0) / 2.0, 46.0, 46.0, 13.0, Color::hex(col));
        ix += 60.0;
    }
}

/// A whole sample desktop, 1280 x 800 logical px, in one look.
pub fn paint_desktop(p: &Painter, st: WidgetStyle) {
    let (sw, sh) = (1280.0, 800.0);
    let d = Data::sample();
    paint_wallpaper(p, st, sw, sh);
    p.fill_rect(0.0, 0.0, sw, 30.0, Color::BLACK);
    p.text("Activities", 14.0, 0.0, 120.0, 30.0, 13.0, Weight::Semibold, Align::Leading, Color::WHITE);
    p.text("Sat Dec 19  11:36 AM", 0.0, 0.0, sw, 30.0, 13.0, Weight::Semibold, Align::Center, Color::WHITE);
    p.text("82%", sw - 60.0, 0.0, 46.0, 30.0, 13.0, Weight::Semibold, Align::Trailing, Color::WHITE);
    let cfg = sivix_core::widgets::WidgetsCfg::default();
    for pl in w::layout(&cfg, sw, sh, 30.0, 100.0) {
        paint_widget(p, pl.kind, st, pl.x, pl.y, &d);
    }
    paint_dock(p, st, 420.0, sh - 14.0 - 68.0, 440.0, 68.0);
}
