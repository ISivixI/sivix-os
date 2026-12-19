//! The "Make it fast and clean" page: the three preset cards, and the two overlays on
//! top of it — the "What does this change?" drawer and the "Compare all three" table.
//!
//! Everything is drawn once into layers (like the rest of setup); opening, closing,
//! tab changes and scrolling are property changes on the compositor clock.

use sivix_compositor::{Align, Gpu, Layer, Painter, Weight};
use sivix_debloat::{counts, items_in, Item, Kind, Preset, ALWAYS_LEFT_ALONE, ITEMS};
use sivix_theme::motion::{Animated, Curve, Spring};
use sivix_theme::Color;

use crate::ui::{child, Rect};

const FG: Color = Color::WHITE;
const DIM: Color = Color::rgba8(255, 255, 255, 150);
const CARD: Color = Color::rgba8(255, 255, 255, 13);
const CARD_BORDER: Color = Color::rgba8(255, 255, 255, 18);
const GREEN: Color = Color::hex(0x2ec27e);

// --- the preset cards ------------------------------------------------------------------

pub struct Look {
    pub icon: &'static str,
    pub color: Color,
    pub tagline: &'static str,
    pub bullets: [&'static str; 4],
    pub risk: &'static str,
    /// Light and Balanced only change things that can be put back.
    pub gentle: bool,
}

pub fn look(p: Preset) -> Look {
    match p {
        Preset::Light => Look {
            icon: "power-profile-power-saver",
            color: GREEN,
            tagline: "Just the junk. Nothing you'd miss.",
            bullets: [
                "Removes filler apps like News",
                "Stops tips and lock screen ads",
                "Turns off Bing in Start search",
                "No services or tasks touched",
            ],
            risk: "Safe: settings can be undone",
            gentle: true,
        },
        Preset::Balanced => Look {
            icon: "power-profile-balanced",
            color: Color::hex(0xe01b24),
            tagline: "The sweet spot for most PCs.",
            bullets: [
                "Everything in Light",
                "Removes Teams, Copilot, Widgets",
                "Required diagnostics only",
                "Faster startup and shutdown",
            ],
            risk: "Safe: settings can be undone",
            gentle: true,
        },
        Preset::Maximum => Look {
            icon: "power-profile-performance",
            color: Color::hex(0xff7800),
            tagline: "For people who like control.",
            bullets: [
                "Everything in Balanced",
                "Removes Xbox, OneDrive, Weather",
                "Telemetry and services off",
                "Recall and Cortana off",
            ],
            risk: "Moderate: turns off some features",
            gentle: false,
        },
    }
}

pub fn draw_card(p: &Painter, r: Rect, preset: Preset, selected: bool, acc: Color) {
    let l = look(preset);
    p.fill_rrect(0.0, 0.0, r.w, r.h, 18.0, CARD);
    if selected {
        p.fill_rrect(0.0, 0.0, r.w, r.h, 18.0, acc.with_alpha(0.07));
    }
    p.stroke_rrect(0.0, 0.0, r.w, r.h, 18.0, CARD_BORDER, 1.0);
    if selected {
        p.stroke_rrect(0.0, 0.0, r.w, r.h, 18.0, acc, 2.5);
        p.fill_circle(r.w - 26.0, 66.0, 11.0, acc);
        p.icon("object-select", r.w - 33.0, 59.0, 14.0, Color::WHITE);
    }
    p.fill_circle(36.0, 38.0, 20.0, l.color.with_alpha(0.22));
    p.icon(l.icon, 26.0, 28.0, 20.0, l.color.mix(Color::WHITE, 0.35));
    p.text(preset.name(), 68.0, 22.0, r.w - 90.0, 32.0, 19.0, Weight::Bold, Align::Leading, FG);
    if preset == Preset::Balanced {
        let (bw, _) = p.measure("Recommended", 11.5, Weight::Semibold);
        p.fill_rrect(r.w - bw - 34.0, 20.0, bw + 18.0, 24.0, 12.0, acc.with_alpha(0.30));
        p.text("Recommended", r.w - bw - 34.0, 20.0, bw + 18.0, 24.0, 11.5, Weight::Semibold, Align::Center, FG);
    }
    p.text(l.tagline, 20.0, 68.0, r.w - 40.0, 24.0, 13.5, Weight::Regular, Align::Leading, DIM);
    let (apps, tweaks) = counts(preset);
    p.text(&format!("{apps} apps · {tweaks} tweaks"), 20.0, 94.0, r.w - 40.0, 24.0, 14.5, Weight::Semibold, Align::Leading, FG);
    for (i, b) in l.bullets.iter().enumerate() {
        let y = 128.0 + i as f32 * 22.0;
        p.icon("object-select", 20.0, y + 4.0, 14.0, l.color.mix(Color::WHITE, 0.2));
        p.text(b, 42.0, y, r.w - 56.0, 22.0, 12.5, Weight::Regular, Align::Leading, DIM);
    }
    let dot = if l.gentle { GREEN } else { Color::hex(0xf6a623) };
    p.fill_circle(26.0, 229.0, 4.0, dot);
    p.text(l.risk, 38.0, 219.0, r.w - 52.0, 20.0, 12.0, Weight::Semibold, Align::Leading, DIM);
}

pub fn draw_info_button(p: &Painter, r: Rect) {
    p.stroke_rrect(0.5, 0.5, r.w - 1.0, r.h - 1.0, r.h / 2.0, Color::WHITE.with_alpha(0.24), 1.2);
    p.text("What does this change?", 0.0, 0.0, r.w, r.h, 13.0, Weight::Semibold, Align::Center, FG);
}

pub fn draw_note(p: &Painter, r: Rect) {
    p.fill_rrect(0.0, 0.0, r.w, r.h, 14.0, GREEN.with_alpha(0.10));
    p.stroke_rrect(0.0, 0.0, r.w, r.h, 14.0, GREEN.with_alpha(0.28), 1.0);
    p.icon("security-high", 16.0, r.h / 2.0 - 10.0, 20.0, GREEN);
    p.text_wrapped(
        "A restore point is made first and every change is logged. Settings → Sivix desktop → Undo changes puts settings back; removed apps can be reinstalled from the Store.",
        48.0,
        6.0,
        r.w - 64.0,
        r.h - 8.0,
        12.5,
        Weight::Regular,
        Align::Leading,
        Color::WHITE.with_alpha(0.78),
    );
}

pub fn draw_compare_button(p: &Painter, r: Rect) {
    p.stroke_rrect(0.5, 0.5, r.w - 1.0, r.h - 1.0, r.h / 2.0, Color::WHITE.with_alpha(0.24), 1.2);
    p.icon("view-list", 18.0, r.h / 2.0 - 8.0, 16.0, FG);
    p.text("Compare all three", 24.0, 0.0, r.w - 24.0, r.h, 13.5, Weight::Semibold, Align::Center, FG);
}

// --- overlays --------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OvHit {
    /// The ✕, or a click on the dimmed area outside the panel.
    Close,
    /// "Back to presets" / "Close".
    Back,
    Tab(Preset),
    Choose(Preset),
    /// "See every change in …": open the drawer from the compare table.
    SeeAll(Preset),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Drawer(Preset),
    Compare,
}

const DRAWER_W: f32 = 600.0;
const HEADER_H: f32 = 144.0;
const FOOTER_H: f32 = 132.0;
const CMP_W: f32 = 720.0;
const CMP_H: f32 = 480.0;

pub struct Overlay {
    pub mode: Mode,
    scrim: Layer,
    panel: Layer,
    bg: Layer,
    viewport: Layer,
    scroll: Layer,
    fixed: Layer,
    /// Panel rectangle in setup-frame coordinates.
    rect: Rect,
    s: f32,
    fx: f32,
    fy: f32,
    acc: Color,
    selected: Option<Preset>,
    open: Animated,
    closing: bool,
    scroll_y: f32,
    max_scroll: f32,
    hits: Vec<(Rect, OvHit)>,
    hover: Option<OvHit>,
}

enum Cmd {
    Heading { y: f32, text: &'static str, count: usize },
    Sub { y: f32, text: String },
    Chip { x: f32, y: f32, w: f32, text: &'static str, new: bool },
    Entry { y: f32, item: &'static Item, new: bool },
}

struct Layout {
    cmds: Vec<Cmd>,
    height: f32,
}

const CONTENT_W: f32 = DRAWER_W - 56.0;

fn layout(gpu: &Gpu, preset: Preset) -> Layout {
    let mut cmds = Vec::new();
    let mut y = 84.0;
    let items = items_in(preset);
    let new = |i: &Item| i.level == preset.level();

    let apps: Vec<&Item> = items.iter().copied().filter(|i| i.kind == Kind::App).collect();
    cmds.push(Cmd::Heading { y, text: "Apps removed", count: apps.len() });
    y += 30.0;
    if preset != Preset::Light {
        cmds.push(Cmd::Sub {
            y,
            text: format!(
                "Highlighted apps are new in {}. The rest come from the lighter presets.",
                preset.name()
            ),
        });
        y += 40.0;
    }
    let (mut x, mut row_y) = (0.0_f32, y);
    for a in &apps {
        let (tw, _) = gpu.fonts.measure(a.name, 13.0, Weight::Semibold);
        let w = tw + 26.0;
        if x + w > CONTENT_W {
            x = 0.0;
            row_y += 38.0;
        }
        cmds.push(Cmd::Chip { x, y: row_y, w, text: a.name, new: new(a) });
        x += w + 8.0;
    }
    y = row_y + 30.0 + 26.0;

    for (kind, title) in [
        (Kind::Privacy, "Privacy and ads"),
        (Kind::Speed, "Speed"),
        (Kind::Service, "Background services"),
    ] {
        let list: Vec<&'static Item> = ITEMS
            .iter()
            .filter(|i| i.kind == kind && i.level <= preset.level())
            .collect();
        if list.is_empty() {
            continue;
        }
        cmds.push(Cmd::Heading { y, text: title, count: list.len() });
        y += 32.0;
        for i in list {
            cmds.push(Cmd::Entry { y, item: i, new: new(i) });
            y += 48.0;
        }
        y += 18.0;
    }
    Layout { cmds, height: y + 12.0 }
}

fn pill_button(p: &Painter, r: Rect, label: &str, fill: Option<Color>, hovered: bool) {
    match fill {
        Some(c) => {
            p.fill_rrect(r.x, r.y, r.w, r.h, r.h / 2.0, c);
            if hovered {
                p.fill_rrect(r.x, r.y, r.w, r.h, r.h / 2.0, Color::WHITE.with_alpha(0.14));
            }
        }
        None => {
            if hovered {
                p.fill_rrect(r.x, r.y, r.w, r.h, r.h / 2.0, Color::WHITE.with_alpha(0.09));
            }
            p.stroke_rrect(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0, r.h / 2.0, Color::WHITE.with_alpha(0.24), 1.2);
        }
    }
    p.text(label, r.x, r.y, r.w, r.h, 14.0, Weight::Semibold, Align::Center, FG);
}

fn close_button(p: &Painter, r: Rect, hovered: bool) {
    if hovered {
        p.fill_circle(r.cx(), r.y + r.h / 2.0, r.w / 2.0, Color::WHITE.with_alpha(0.12));
    }
    p.icon("window-close", r.x + r.w / 2.0 - 9.0, r.y + r.h / 2.0 - 9.0, 18.0, DIM);
}

fn risk_label(p: Preset) -> &'static str {
    if look(p).gentle {
        "Safe"
    } else {
        "Moderate"
    }
}

impl Overlay {
    /// Opens an overlay. `win` is the window size in logical px; `fx`/`fy` the frame origin.
    pub fn open(
        gpu: &Gpu,
        root: &Layer,
        s: f32,
        (fx, fy): (f32, f32),
        frame_w: f32,
        win: (f32, f32),
        mode: Mode,
        selected: Option<Preset>,
        acc: Color,
    ) -> Self {
        let rect = match mode {
            Mode::Drawer(_) => Rect::new(frame_w - DRAWER_W, -fy, DRAWER_W, win.1),
            Mode::Compare => Rect::new(120.0, 50.0, CMP_W, CMP_H),
        };
        let mut scrim = child(gpu, root);
        let panel = child(gpu, root);
        let bg = child(gpu, &panel);
        let viewport = child(gpu, &panel);
        let scroll = child(gpu, &viewport);
        let fixed = child(gpu, &panel);
        // The dimmed area: one pixel scaled up, like setup's own dim layer.
        let (bw, bh) = ((win.0 * s).ceil(), (win.1 * s).ceil());
        let _ = scrim.draw(gpu, 8, 8, 1.0, |p| {
            p.fill_rect(0.0, 0.0, 8.0, 8.0, Color::BLACK.with_alpha(0.58))
        });
        scrim.set_scale(bw / 8.0, bh / 8.0, 0.0, 0.0);
        scrim.set_offset(0.0, 0.0);
        scrim.set_opacity(0.0);
        let mut me = Self {
            mode,
            scrim,
            panel,
            bg,
            viewport,
            scroll,
            fixed,
            rect,
            s,
            fx,
            fy,
            acc,
            selected,
            open: Animated::new(0.0, Curve::Spring(Spring::smooth(380.0))),
            closing: false,
            scroll_y: 0.0,
            max_scroll: 0.0,
            hits: Vec::new(),
            hover: None,
        };
        me.draw_all(gpu);
        me.open.set_target(1.0);
        me.apply();
        me
    }

    fn draw_all(&mut self, gpu: &Gpu) {
        let (s, r) = (self.s, self.rect);
        let (pw, ph) = ((r.w * s).ceil() as u32, (r.h * s).ceil() as u32);
        let drawer = matches!(self.mode, Mode::Drawer(_));
        let _ = self.bg.draw(gpu, pw, ph, s, |p| {
            let c = Color::rgba8(27, 27, 33, 246);
            if drawer {
                // Rounded on the left only: the right edge sits off the layer.
                p.fill_rrect(0.0, 0.0, r.w + 40.0, r.h, 24.0, c);
                p.stroke_rrect(0.5, 0.5, r.w + 40.0, r.h - 1.0, 24.0, Color::WHITE.with_alpha(0.12), 1.0);
            } else {
                p.soft_shadow(0.0, 10.0, r.w, r.h, 22.0, Color::BLACK.with_alpha(0.4), 24.0);
                p.fill_rrect(0.0, 0.0, r.w, r.h, 22.0, c);
                p.stroke_rrect(0.5, 0.5, r.w - 1.0, r.h - 1.0, 22.0, Color::WHITE.with_alpha(0.12), 1.0);
            }
        });
        if let Mode::Drawer(preset) = self.mode {
            // Only the band between header and footer shows the scrolling content.
            self.viewport
                .set_clip(gpu, [0.0, HEADER_H * s, r.w * s, (r.h - FOOTER_H) * s], 0.0);
            self.draw_content(gpu, preset);
        }
        self.draw_fixed(gpu);
    }

    /// The scrolling part of the drawer for one preset.
    fn draw_content(&mut self, gpu: &Gpu, preset: Preset) {
        let s = self.s;
        let lay = layout(gpu, preset);
        let acc = self.acc;
        let (apps, tweaks) = counts(preset);
        let _ = self.scroll.draw(
            gpu,
            (CONTENT_W * s).ceil() as u32,
            (lay.height * s).ceil() as u32,
            s,
            |p| {
                // Three headline numbers.
                let bw = (CONTENT_W - 16.0) / 3.0;
                for (i, (big, small)) in [
                    (apps.to_string(), "apps removed"),
                    (tweaks.to_string(), "tweaks"),
                    (risk_label(preset).to_string(), "risk"),
                ]
                .iter()
                .enumerate()
                {
                    let x = i as f32 * (bw + 8.0);
                    p.fill_rrect(x, 0.0, bw, 64.0, 14.0, CARD);
                    p.stroke_rrect(x, 0.0, bw, 64.0, 14.0, CARD_BORDER, 1.0);
                    p.text(big, x, 8.0, bw, 30.0, 22.0, Weight::Bold, Align::Center, FG);
                    p.text(small, x, 36.0, bw, 20.0, 12.0, Weight::Regular, Align::Center, DIM);
                }
                for c in &lay.cmds {
                    match c {
                        Cmd::Heading { y, text, count } => {
                            p.text(text, 0.0, *y, CONTENT_W - 60.0, 26.0, 16.0, Weight::Bold, Align::Leading, FG);
                            p.text(&count.to_string(), CONTENT_W - 60.0, *y, 60.0, 26.0, 13.0, Weight::Semibold, Align::Trailing, DIM);
                        }
                        Cmd::Sub { y, text } => {
                            p.text_wrapped(text, 0.0, *y - 4.0, CONTENT_W, 36.0, 12.5, Weight::Regular, Align::Leading, DIM);
                        }
                        Cmd::Chip { x, y, w, text, new } => {
                            let (bg, fg) = if *new {
                                (acc.with_alpha(0.26), FG)
                            } else {
                                (Color::WHITE.with_alpha(0.07), Color::WHITE.with_alpha(0.7))
                            };
                            p.fill_rrect(*x, *y, *w, 30.0, 15.0, bg);
                            if *new {
                                p.stroke_rrect(*x + 0.5, *y + 0.5, *w - 1.0, 29.0, 15.0, acc.with_alpha(0.6), 1.0);
                            }
                            p.text(text, *x, *y, *w, 30.0, 13.0, Weight::Semibold, Align::Center, fg);
                        }
                        Cmd::Entry { y, item, new } => {
                            if *new {
                                p.fill_circle(9.0, *y + 14.0, 9.0, acc.with_alpha(0.28));
                                p.icon("object-select", 2.0, *y + 7.0, 14.0, FG);
                            } else {
                                p.fill_circle(9.0, *y + 14.0, 3.5, Color::WHITE.with_alpha(0.3));
                            }
                            let nc = if *new { FG } else { Color::WHITE.with_alpha(0.82) };
                            p.text(item.name, 28.0, *y, CONTENT_W - 28.0, 22.0, 14.0, Weight::Semibold, Align::Leading, nc);
                            p.text(item.desc, 28.0, *y + 21.0, CONTENT_W - 28.0, 20.0, 12.5, Weight::Regular, Align::Leading, DIM);
                        }
                    }
                }
            },
        );
        self.scroll_y = 0.0;
        self.max_scroll = (lay.height - (self.rect.h - HEADER_H - FOOTER_H)).max(0.0);
    }

    /// Header, tabs, footer (drawer) or the whole table (compare): redrawn on hover.
    fn draw_fixed(&mut self, gpu: &Gpu) {
        let (s, r, acc, hover, selected) = (self.s, self.rect, self.acc, self.hover, self.selected);
        let mut hits: Vec<(Rect, OvHit)> = Vec::new();
        let (pw, ph) = ((r.w * s).ceil() as u32, (r.h * s).ceil() as u32);
        let mode = self.mode;
        let _ = self.fixed.draw(gpu, pw, ph, s, |p| match mode {
            Mode::Drawer(preset) => {
                let l = look(preset);
                p.text(preset.name(), 28.0, 24.0, 300.0, 36.0, 26.0, Weight::Bold, Align::Leading, FG);
                p.text(l.tagline, 28.0, 58.0, 400.0, 24.0, 14.0, Weight::Regular, Align::Leading, DIM);
                let x = Rect::new(r.w - 64.0, 22.0, 40.0, 40.0);
                close_button(p, x, hover == Some(OvHit::Close));
                hits.push((x, OvHit::Close));
                for (i, pr) in Preset::ALL.iter().enumerate() {
                    let t = Rect::new(28.0 + i as f32 * 136.0, 92.0, 128.0, 36.0);
                    let on = *pr == preset;
                    let hv = hover == Some(OvHit::Tab(*pr));
                    if on {
                        p.fill_rrect(t.x, t.y, t.w, t.h, 18.0, acc);
                    } else {
                        p.fill_rrect(t.x, t.y, t.w, t.h, 18.0, Color::WHITE.with_alpha(if hv { 0.14 } else { 0.07 }));
                    }
                    p.text(pr.name(), t.x, t.y, t.w, t.h, 14.0, Weight::Semibold, Align::Center, if on { Color::WHITE } else { DIM });
                    hits.push((t, OvHit::Tab(*pr)));
                }
                p.fill_rect(0.0, HEADER_H - 2.0, r.w, 1.0, Color::WHITE.with_alpha(0.08));
                let fy = r.h - FOOTER_H;
                p.fill_rect(0.0, fy, r.w, 1.0, Color::WHITE.with_alpha(0.08));
                p.text_wrapped(
                    &format!("Always left alone: {ALWAYS_LEFT_ALONE}."),
                    28.0,
                    fy + 14.0,
                    r.w - 56.0,
                    40.0,
                    12.5,
                    Weight::Regular,
                    Align::Leading,
                    DIM,
                );
                p.text("Nothing changes until you press Start Sivix OS at the end.", 28.0, fy + 56.0, r.w - 56.0, 20.0, 12.5, Weight::Semibold, Align::Leading, Color::WHITE.with_alpha(0.72));
                let back = Rect::new(28.0, r.h - 52.0, 160.0, 40.0);
                pill_button(p, back, "Back to presets", None, hover == Some(OvHit::Back));
                hits.push((back, OvHit::Back));
                let pick = Rect::new(r.w - 28.0 - 200.0, r.h - 52.0, 200.0, 40.0);
                let label = if selected == Some(preset) {
                    format!("Keep {}", preset.name())
                } else {
                    format!("Choose {}", preset.name())
                };
                pill_button(p, pick, &label, Some(acc), hover == Some(OvHit::Choose(preset)));
                hits.push((pick, OvHit::Choose(preset)));
            }
            Mode::Compare => {
                p.text("What each preset does", 28.0, 22.0, 500.0, 34.0, 22.0, Weight::Bold, Align::Leading, FG);
                p.text("Each preset includes everything in the one before it.", 28.0, 54.0, 560.0, 22.0, 13.5, Weight::Regular, Align::Leading, DIM);
                let x = Rect::new(r.w - 64.0, 18.0, 40.0, 40.0);
                close_button(p, x, hover == Some(OvHit::Close));
                hits.push((x, OvHit::Close));

                let label_w = 190.0;
                let col_w = (r.w - 56.0 - label_w) / 3.0;
                let top = 96.0;
                let col_x = |i: usize| 28.0 + label_w + i as f32 * col_w;
                // Highlight the chosen preset's column.
                if let Some(sel) = selected {
                    let i = Preset::ALL.iter().position(|q| *q == sel).unwrap_or(0);
                    p.fill_rrect(col_x(i) + 4.0, top - 6.0, col_w - 8.0, 6.0 * 46.0 + 56.0 + 12.0, 14.0, acc.with_alpha(0.09));
                }
                for (i, pr) in Preset::ALL.iter().enumerate() {
                    let l = look(*pr);
                    p.fill_circle(col_x(i) + 22.0, top + 18.0, 10.0, l.color.with_alpha(0.28));
                    p.icon(l.icon, col_x(i) + 15.0, top + 11.0, 14.0, l.color.mix(Color::WHITE, 0.35));
                    p.text(pr.name(), col_x(i) + 38.0, top, col_w - 40.0, 36.0, 15.0, Weight::Bold, Align::Leading, FG);
                }
                let num = |pr: Preset, k: Kind| items_in(pr).iter().filter(|i| i.kind == k).count();
                let word = |n: usize| if n == 0 { "None".to_string() } else { n.to_string() };
                let rows: [(&str, [String; 3]); 5] = [
                    ("Apps removed", Preset::ALL.map(|pr| word(num(pr, Kind::App)))),
                    ("Privacy and ads", Preset::ALL.map(|pr| word(num(pr, Kind::Privacy)))),
                    ("Speed tweaks", Preset::ALL.map(|pr| word(num(pr, Kind::Speed)))),
                    ("Background services", Preset::ALL.map(|pr| word(num(pr, Kind::Service)))),
                    (
                        "Features that stop working",
                        ["None".into(), "None".into(), "A few: Xbox, Maps downloads, Insider".into()],
                    ),
                ];
                for (ri, (name, vals)) in rows.iter().enumerate() {
                    let y = top + 46.0 + ri as f32 * 46.0;
                    p.fill_rect(28.0, y - 1.0, r.w - 56.0, 1.0, Color::WHITE.with_alpha(0.07));
                    p.text(name, 28.0, y, label_w - 10.0, 46.0, 13.5, Weight::Semibold, Align::Leading, Color::WHITE.with_alpha(0.85));
                    for (ci, v) in vals.iter().enumerate() {
                        if v.len() > 8 {
                            p.text_wrapped(v, col_x(ci) + 12.0, y + 6.0, col_w - 20.0, 40.0, 12.0, Weight::Regular, Align::Leading, DIM);
                        } else {
                            let c = if v == "None" { DIM } else { FG };
                            p.text(v, col_x(ci) + 12.0, y, col_w - 20.0, 46.0, 17.0, if v == "None" { Weight::Regular } else { Weight::Bold }, Align::Leading, c);
                        }
                    }
                }
                let by = top + 46.0 + 5.0 * 46.0 + 12.0;
                for (ci, pr) in Preset::ALL.iter().enumerate() {
                    let b = Rect::new(col_x(ci) + 12.0, by, col_w - 24.0, 34.0);
                    let sel = selected == Some(*pr);
                    let hv = hover == Some(OvHit::Choose(*pr));
                    pill_button(p, b, if sel { "Selected" } else { "Choose" }, if sel { Some(acc) } else { None }, hv);
                    hits.push((b, OvHit::Choose(*pr)));
                }
                let see = selected.unwrap_or(Preset::Balanced);
                let sr = Rect::new(28.0, r.h - 52.0, 300.0, 40.0);
                pill_button(p, sr, &format!("See every change in {}", see.name()), None, hover == Some(OvHit::SeeAll(see)));
                hits.push((sr, OvHit::SeeAll(see)));
                let cr = Rect::new(r.w - 28.0 - 120.0, r.h - 52.0, 120.0, 40.0);
                pill_button(p, cr, "Close", None, hover == Some(OvHit::Back));
                hits.push((cr, OvHit::Back));
            }
        });
        self.hits = hits;
    }

    // --- interaction -------------------------------------------------------------------

    /// What is under the pointer (setup-frame coordinates). A click outside the panel
    /// counts as Close; a click on the panel but not on a control as nothing.
    pub fn hit(&self, lx: f32, ly: f32) -> Option<OvHit> {
        if self.closing {
            return None;
        }
        if !self.rect.contains(lx, ly) {
            return Some(OvHit::Close);
        }
        let (px, py) = (lx - self.rect.x, ly - self.rect.y);
        self.hits.iter().rev().find(|(r, _)| r.contains(px, py)).map(|(_, h)| *h)
    }

    pub fn set_hover(&mut self, gpu: &Gpu, h: Option<OvHit>) {
        if h != self.hover {
            self.hover = h;
            self.draw_fixed(gpu);
        }
    }

    /// Wheel: positive `dy` scrolls the content up (towards its end).
    pub fn scroll_by(&mut self, dy: f32) {
        self.scroll_y = (self.scroll_y + dy).clamp(0.0, self.max_scroll);
        self.apply();
    }

    pub fn switch_tab(&mut self, gpu: &Gpu, preset: Preset) {
        if let Mode::Drawer(cur) = self.mode {
            if cur != preset {
                self.mode = Mode::Drawer(preset);
                self.draw_content(gpu, preset);
                self.draw_fixed(gpu);
                self.apply();
            }
        }
    }

    pub fn begin_close(&mut self) {
        self.closing = true;
        self.open.set_target(0.0);
    }

    pub fn is_gone(&self) -> bool {
        self.closing && !self.open.is_moving() && self.open.value() < 0.02
    }

    pub fn detach(&self, root: &Layer) {
        let _ = root.remove(&self.scrim);
        let _ = root.remove(&self.panel);
    }

    /// Advances the open/close animation. Returns whether anything is still moving.
    pub fn step(&mut self, dt: f32) -> bool {
        let moving = self.open.step(dt);
        self.apply();
        moving
    }

    fn apply(&mut self) {
        let (s, fx, fy, r) = (self.s, self.fx, self.fy, self.rect);
        let o = self.open.value();
        self.scrim.set_opacity(o);
        self.panel.set_opacity(o);
        match self.mode {
            Mode::Drawer(_) => {
                self.panel.set_offset_f((fx + r.x + (1.0 - o) * 70.0) * s, (fy + r.y) * s);
            }
            Mode::Compare => {
                self.panel.set_offset_f((fx + r.x) * s, (fy + r.y + (1.0 - o) * 14.0) * s);
                let k = 0.96 + 0.04 * o;
                self.panel.set_scale(k, k, r.w * s / 2.0, r.h * s / 2.0);
            }
        }
        let (px, py) = (28.0 * s, (HEADER_H - self.scroll_y) * s);
        self.scroll.set_offset_f(px, py);
    }
}
