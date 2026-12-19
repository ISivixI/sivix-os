//! GNOME's Dash, grown from Mirage's dock: favourites, then running apps, a separator
//! and "Show Apps". No magnification (GNOME has none); hover shows a highlight and a
//! name label, running apps get a dot, launching plays GNOME's zoom-and-fade pulse.
//!
//! Everything that moves is a property animation: items slide to new slots when apps
//! open/close, the background is three pieces (left cap, stretched middle, right cap)
//! so its width animates without redrawing, and hide/show is a slide + fade.
//!
//! The window spans the monitor's width; a window region limits drawing and clicks
//! to the Dash itself (plus the label band only while a label or pulse is visible),
//! so the transparent area never blocks clicks to windows underneath.

use sivix_compositor::{Align, Gpu, Layer, Weight};
use sivix_platform::monitors::MonitorInfo;
use sivix_platform::sys::WinInfo;
use sivix_theme::metrics as m;
use sivix_theme::motion::{durations, Animated, Curve, Spring};
use sivix_theme::Palette;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;

use crate::apps::IconPixels;
use crate::ui::{child, Fade, Rect};
use crate::win::{Kind, Surface};

pub const SHOW_APPS: &str = "sivix:show-apps";
const MID_PX: f32 = 8.0;

pub struct Item {
    pub id: String,
    pub name: String,
    pub favorite: bool,
    pub windows: Vec<WinInfo>,
    icon: Layer,
    pulse: Layer,
    hl: Fade,
    dot: Fade,
    x: Animated,
    appear: Animated,
    pulse_t: Animated,
    bmp: Option<ID2D1Bitmap1>,
    pub icon_requested: bool,
    removing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    Primary,
    Middle,
    Secondary,
}

pub struct Dash {
    pub surf: Surface,
    pub edge: Surface,
    pub monitor: MonitorInfo,
    root: Layer,
    cap_l: Layer,
    mid: Layer,
    cap_r: Layer,
    sep: Layer,
    label: Layer,
    label_fade: Fade,
    label_x: f32,
    pub items: Vec<Item>,
    left: Animated,
    width: Animated,
    sep_x: Animated,
    shown: Animated,
    hover: Option<usize>,
    pressed: Option<(usize, Click)>,
    pub pointer_inside: bool,
    pub revealed_by_edge: bool,
    icon_size: f32,
    scale: f32,
    region_band: bool,
}

fn slot(icon: f32) -> f32 {
    icon + m::DASH_ITEM_PAD * 2.0
}

impl Dash {
    pub fn new(
        gpu: &Gpu,
        pal: &Palette,
        monitor: MonitorInfo,
        icon_size: f32,
    ) -> windows::core::Result<Self> {
        let s = monitor.scale;
        let dash_h = slot(icon_size) + m::DASH_PAD * 2.0;
        let win_h = m::DASH_LABEL_BAND + dash_h + m::DASH_BOTTOM_MARGIN;
        let r = monitor.rect;
        let rect = [r[0], r[3] - (win_h * s).ceil() as i32, r[2], r[3]];
        let surf = Surface::create(gpu, "Sivix OS Dash", Kind::NoActivate, rect, s)?;
        let edge_h = 1;
        let edge = Surface::create(
            gpu,
            "Sivix OS Dash Edge",
            Kind::NoActivate,
            [r[0], r[3] - edge_h, r[2], r[3]],
            s,
        )?;
        let root = child(gpu, &surf.target.root);
        let cap_l = child(gpu, &root);
        let mid = child(gpu, &root);
        mid.set_nearest();
        let cap_r = child(gpu, &root);
        let sep = child(gpu, &root);
        let label = child(gpu, &surf.target.root);
        let label_fade_parent = &surf.target.root;
        let mut label_fade = Fade::new(gpu, label_fade_parent, durations::DASH_LABEL);
        // The label's pixels live in `label`; the Fade's own layer is unused.
        label_fade.layer.release_content();
        let mut d = Self {
            surf,
            edge,
            monitor,
            root,
            cap_l,
            mid,
            cap_r,
            sep,
            label,
            label_fade,
            label_x: 0.0,
            items: Vec::new(),
            left: Animated::new(0.0, Curve::Spring(Spring::smooth(durations::DASH_SLIDE))),
            width: Animated::new(0.0, Curve::Spring(Spring::smooth(durations::DASH_SLIDE))),
            sep_x: Animated::new(0.0, Curve::Spring(Spring::smooth(durations::DASH_SLIDE))),
            shown: Animated::new(1.0, Curve::Spring(Spring::smooth(durations::DASH_SLIDE))),
            hover: None,
            pressed: None,
            pointer_inside: false,
            revealed_by_edge: false,
            icon_size,
            scale: s,
            region_band: false,
        };
        d.label.set_opacity(0.0);
        d.draw_chrome(gpu, pal);
        Ok(d)
    }

    fn dash_h(&self) -> f32 {
        slot(self.icon_size) + m::DASH_PAD * 2.0
    }
    fn win_w(&self) -> f32 {
        self.surf.w() as f32 / self.scale
    }
    fn top(&self) -> f32 {
        m::DASH_LABEL_BAND
    }

    /// Background caps/middle and separator (theme changes only).
    pub fn draw_chrome(&mut self, gpu: &Gpu, pal: &Palette) {
        let s = self.scale;
        let h = self.dash_h();
        let r = m::DASH_RADIUS;
        let bg = pal.dash_bg.with_alpha(1.0);
        let px = |v: f32| (v * s).ceil() as u32;
        let _ = self.cap_l.draw(gpu, px(r), px(h), s, |p| {
            p.fill_rrect(0.0, 0.0, r * 2.0, h, r, bg)
        });
        let _ = self.cap_r.draw(gpu, px(r), px(h), s, |p| {
            p.fill_rrect(-r, 0.0, r * 2.0, h, r, bg)
        });
        let _ = self.mid.draw(gpu, px(MID_PX), px(h), s, |p| {
            p.fill_rect(0.0, 0.0, MID_PX, h, bg)
        });
        let sep_c = pal.fg.with_alpha(0.18);
        let sh = self.icon_size * 0.75;
        let _ = self.sep.draw(gpu, px(1.0).max(1), px(sh), s, |p| {
            p.fill_rect(0.0, 0.0, 1.0, sh, sep_c)
        });
        for it in &mut self.items {
            it.icon_requested = it.bmp.is_some(); // redraw from the cached bitmap below
        }
        let ids: Vec<usize> = (0..self.items.len()).collect();
        for i in ids {
            self.draw_item(gpu, pal, i);
        }
    }

    fn new_item(
        &self,
        gpu: &Gpu,
        id: String,
        name: String,
        favorite: bool,
        windows: Vec<WinInfo>,
    ) -> Item {
        let hl = Fade::hover(gpu, &self.root);
        let icon = child(gpu, &self.root);
        let dot = Fade::new(gpu, &self.root, durations::HOVER);
        let mut pulse = child(gpu, &self.surf.target.root);
        pulse.set_opacity(0.0);
        Item {
            id,
            name,
            favorite,
            windows,
            icon,
            pulse,
            hl,
            dot,
            x: Animated::new(0.0, Curve::Spring(Spring::smooth(durations::DASH_SLIDE))),
            appear: Animated::ease(0.0, durations::DASH_SLIDE),
            pulse_t: Animated::ease(0.0, durations::LAUNCH_PULSE),
            bmp: None,
            icon_requested: false,
            removing: false,
        }
    }

    fn draw_item(&mut self, gpu: &Gpu, pal: &Palette, i: usize) {
        let s = self.scale;
        let size = self.icon_size;
        let sl = slot(size);
        let fg = pal.fg;
        let hover_c = pal.dash_hover;
        let dot_c = pal.running_dot;
        let it = &mut self.items[i];
        let px = (size * s).ceil() as u32;
        let bmp = it.bmp.clone();
        let is_show_apps = it.id == SHOW_APPS;
        let _ = it.icon.draw(gpu, px, px, s, |p| {
            if is_show_apps {
                let g = size * 0.6;
                p.icon("view-app-grid", (size - g) / 2.0, (size - g) / 2.0, g, fg);
            } else if let Some(b) = &bmp {
                p.image(b, 0.0, 0.0, size, size, 1.0);
            }
        });
        if let Some(b) = &bmp {
            let _ = it
                .pulse
                .draw(gpu, px, px, s, |p| p.image(b, 0.0, 0.0, size, size, 1.0));
        }
        it.hl.draw_rrect(
            gpu,
            Rect::new(0.0, 0.0, sl - 2.0, sl - 2.0),
            12.0,
            hover_c,
            s,
        );
        let d = m::DASH_DOT;
        let _ = it
            .dot
            .layer
            .draw(gpu, (d * s).ceil() as u32, (d * s).ceil() as u32, s, |p| {
                p.fill_circle(d / 2.0, d / 2.0, d / 2.0, dot_c)
            });
    }

    /// Takes the new list of (id, name, favourite, windows) and animates to it.
    pub fn set_items(
        &mut self,
        gpu: &Gpu,
        pal: &Palette,
        list: Vec<(String, String, bool, Vec<WinInfo>)>,
    ) -> bool {
        let mut next: Vec<Item> = Vec::new();
        let mut old: Vec<Item> = std::mem::take(&mut self.items);
        let mut list = list;
        list.push((SHOW_APPS.into(), "Show Apps".into(), false, vec![]));
        for (id, name, fav, wins) in list {
            if let Some(pos) = old.iter().position(|o| o.id == id && !o.removing) {
                let mut it = old.remove(pos);
                it.name = name;
                it.favorite = fav;
                it.windows = wins;
                it.appear.set_target(1.0);
                next.push(it);
            } else {
                let it = self.new_item(gpu, id, name, fav, wins);
                next.push(it);
            }
        }
        // Items that disappeared fade out in place, then are dropped in step().
        for mut o in old {
            o.removing = true;
            o.appear.set_target(0.0);
            o.hl.set(0.0);
            o.dot.set(0.0);
            next.push(o);
        }
        self.items = next;
        for i in 0..self.items.len() {
            if self.items[i].x.target() == 0.0 && !self.items[i].removing {
                self.draw_item(gpu, pal, i);
            }
        }
        self.hover = None;
        self.relayout(false)
    }

    /// Recompute slot targets. `snap` = no animation (first layout).
    fn relayout(&mut self, snap: bool) -> bool {
        let sl = slot(self.icon_size);
        let live: Vec<usize> = (0..self.items.len())
            .filter(|&i| !self.items[i].removing)
            .collect();
        let n_apps = live.len().saturating_sub(1);
        let sep_w = if n_apps > 0 {
            m::DASH_ITEM_PAD * 2.0 + m::DASH_SEPARATOR_W
        } else {
            0.0
        };
        let width = m::DASH_PAD * 2.0 + live.len() as f32 * sl + sep_w;
        let left = ((self.win_w() - width) / 2.0).round();
        let mut started = false;
        let mut x = left + m::DASH_PAD;
        for (k, &i) in live.iter().enumerate() {
            if k == n_apps && n_apps > 0 {
                let sx = x + m::DASH_ITEM_PAD;
                if snap {
                    self.sep_x.snap(sx)
                } else {
                    started |= self.sep_x.set_target(sx)
                };
                x += sep_w;
            }
            let it = &mut self.items[i];
            let fresh = it.x.target() == 0.0 && it.x.value() == 0.0;
            if snap || fresh {
                it.x.snap(x);
                if snap {
                    it.appear.snap(1.0);
                } else {
                    started |= it.appear.set_target(1.0);
                }
            } else {
                started |= it.x.set_target(x);
            }
            let running = !it.windows.is_empty();
            started |= it.dot.set(if running { 1.0 } else { 0.0 });
            x += sl;
        }
        if snap {
            self.left.snap(left);
            self.width.snap(width);
        } else {
            started |= self.left.set_target(left);
            started |= self.width.set_target(width);
        }
        self.update_region();
        self.apply();
        started
    }

    pub fn first_layout(&mut self) {
        self.relayout(true);
    }

    fn apply(&mut self) {
        let s = self.scale;
        let top = self.top();
        let h = self.dash_h();
        let r = m::DASH_RADIUS;
        let (left, width) = (self.left.value(), self.width.value().max(2.0 * r));
        self.cap_l.set_offset_f(left * s, top * s);
        self.mid.set_offset_f((left + r - 0.5) * s, top * s);
        self.mid
            .set_scale(((width - 2.0 * r + 1.0) / MID_PX).max(0.0), 1.0, 0.0, 0.0);
        self.cap_r.set_offset_f((left + width - r) * s, top * s);
        let sep_h = self.icon_size * 0.75;
        self.sep
            .set_offset_f(self.sep_x.value() * s, (top + (h - sep_h) / 2.0) * s);
        let sep_visible = self.items.iter().filter(|i| !i.removing).count() > 1;
        self.sep.set_opacity(if sep_visible { 1.0 } else { 0.0 });

        let size = self.icon_size;
        let sl = slot(size);
        let y = top + m::DASH_PAD;
        for it in &mut self.items {
            let a = it.appear.value();
            let x = it.x.value();
            let icon_x = x + m::DASH_ITEM_PAD;
            let icon_y = y + m::DASH_ITEM_PAD;
            it.icon.set_offset_f(icon_x * s, icon_y * s);
            it.icon.set_opacity(a);
            let sc = 0.6 + 0.4 * a;
            it.icon.set_scale(sc, sc, size * s / 2.0, size * s / 2.0);
            it.hl.layer.set_offset_f((x + 1.0) * s, (y + 1.0) * s);
            let d = m::DASH_DOT;
            it.dot
                .layer
                .set_offset_f((x + (sl - d) / 2.0) * s, (top + h - d - 3.0) * s);
            it.dot.layer.set_opacity(it.dot.anim.value() * a);
            let t = it.pulse_t.value();
            it.pulse.set_offset_f(icon_x * s, icon_y * s);
            it.pulse.set_opacity(if it.pulse_t.is_moving() {
                (1.0 - t) * 0.85
            } else {
                0.0
            });
            let ps = 1.0 + t;
            it.pulse.set_scale(ps, ps, size * s / 2.0, size * s / 2.0);
        }
        let shown = self.shown.value();
        let drop = (1.0 - shown) * (h + m::DASH_BOTTOM_MARGIN);
        self.root.set_offset_f(0.0, drop * s);
        self.root.set_opacity(shown);
        self.label.set_opacity(self.label_fade.anim.value() * shown);
    }

    /// Screen rect of the Dash as it will be once animations settle.
    pub fn target_rect_screen(&self) -> [i32; 4] {
        let s = self.scale;
        let (x0, y0) = (self.surf.rect[0], self.surf.rect[1]);
        let l = self.left.target();
        let w = self.width.target();
        [
            x0 + (l * s) as i32,
            y0 + (self.top() * s) as i32,
            x0 + ((l + w) * s) as i32,
            y0 + ((self.top() + self.dash_h()) * s) as i32,
        ]
    }

    fn update_region(&mut self) {
        let s = self.scale;
        let l = self.left.value().min(self.left.target()) - 2.0;
        let r = (self.left.value() + self.width.value())
            .max(self.left.target() + self.width.target())
            + 2.0;
        let pulsing = self.items.iter().any(|i| i.pulse_t.is_moving());
        let band =
            self.label_fade.anim.target() > 0.0 || self.label_fade.anim.is_moving() || pulsing;
        let top = if band { 0.0 } else { self.top() };
        let rect = [
            (l * s).floor() as i32,
            (top * s).floor() as i32,
            (r * s).ceil() as i32,
            self.surf.h(),
        ];
        self.region_band = band;
        self.surf.set_hit_region(&[rect]);
        // The edge trigger sits under the Dash's footprint only.
        let (x0, w) = (self.surf.rect[0], ((r - l) * s) as i32);
        let ex = x0 + (l * s) as i32;
        let mr = self.monitor.rect;
        self.edge.place([ex, mr[3] - 1, ex + w, mr[3]]);
    }

    // --- Icons ---------------------------------------------------------------------

    pub fn icon_px(&self) -> u32 {
        (self.icon_size * self.scale).ceil() as u32
    }

    pub fn set_icon(&mut self, gpu: &Gpu, pal: &Palette, px: &IconPixels) {
        let Some(i) = self.items.iter().position(|it| it.id == px.id) else {
            return;
        };
        let size = self.icon_size;
        let s = self.scale;
        let n = (size * s).ceil() as u32;
        let mut made = None;
        let _ = self.items[i].icon.draw(gpu, n, n, s, |p| {
            if let Some(b) = p.create_bitmap(px.w, px.h, &px.bgra) {
                p.image(&b, 0.0, 0.0, size, size, 1.0);
                made = Some(b);
            }
        });
        self.items[i].bmp = made;
        self.draw_item(gpu, pal, i);
    }

    // --- Input ---------------------------------------------------------------------

    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        let s = self.scale;
        let (lx, ly) = (x as f32 / s, y as f32 / s);
        let top = self.top() + m::DASH_PAD;
        let sl = slot(self.icon_size);
        if ly < top || ly > top + sl {
            return None;
        }
        self.items
            .iter()
            .position(|it| !it.removing && lx >= it.x.target() && lx < it.x.target() + sl)
    }

    fn set_hover(&mut self, gpu: &Gpu, pal: &Palette, h: Option<usize>) -> bool {
        if h == self.hover {
            return false;
        }
        self.hover = h;
        let mut started = false;
        for (i, it) in self.items.iter_mut().enumerate() {
            started |= it.hl.set(if Some(i) == h { 1.0 } else { 0.0 });
        }
        if let Some(i) = h {
            // Draw the name label above the item.
            let s = self.scale;
            let name = self.items[i].name.clone();
            let (tw, th) = gpu.fonts.measure(&name, 13.0, Weight::Semibold);
            let (w, hgt) = (tw + 24.0, th + 12.0);
            let (bg, fg) = (pal.tooltip_bg, pal.tooltip_fg);
            let _ = self.label.draw(
                gpu,
                (w * s).ceil() as u32,
                (hgt * s).ceil() as u32,
                s,
                |p| {
                    p.fill_rrect(0.0, 0.0, w, hgt, hgt / 2.0, bg);
                    p.text(
                        &name,
                        0.0,
                        0.0,
                        w,
                        hgt,
                        13.0,
                        Weight::Semibold,
                        Align::Center,
                        fg,
                    );
                },
            );
            let cx = self.items[i].x.target() + slot(self.icon_size) / 2.0;
            self.label_x = (cx - w / 2.0).clamp(4.0, self.win_w() - w - 4.0);
            self.label
                .set_offset(self.label_x * s, (self.top() - hgt - 6.0) * s);
            started |= self.label_fade.set(1.0);
        } else {
            started |= self.label_fade.set(0.0);
        }
        self.update_region();
        started
    }

    pub fn on_move(&mut self, gpu: &Gpu, pal: &Palette, x: i32, y: i32) -> bool {
        if !self.pointer_inside {
            self.pointer_inside = true;
            self.surf.track_leave();
        }
        let h = self.hit(x, y);
        self.set_hover(gpu, pal, h)
    }

    pub fn on_leave(&mut self, gpu: &Gpu, pal: &Palette) -> bool {
        self.pointer_inside = false;
        self.pressed = None;
        self.set_hover(gpu, pal, None)
    }

    pub fn on_down(&mut self, x: i32, y: i32, c: Click) {
        self.pressed = self.hit(x, y).map(|i| (i, c));
    }

    /// Returns the item index clicked and how.
    pub fn on_up(&mut self, x: i32, y: i32, c: Click) -> Option<(usize, Click)> {
        let h = self.hit(x, y);
        let p = self.pressed.take()?;
        (h == Some(p.0) && p.1 == c).then_some(p)
    }

    /// Screen point just above item `i` (for its menu).
    pub fn item_anchor(&self, i: usize) -> (i32, i32) {
        let s = self.scale;
        let it = &self.items[i];
        (
            self.surf.rect[0] + ((it.x.target() + slot(self.icon_size) / 2.0) * s) as i32,
            self.surf.rect[1] + (self.top() * s) as i32,
        )
    }

    pub fn pulse(&mut self, i: usize) -> bool {
        let it = &mut self.items[i];
        it.pulse_t.snap(0.0);
        let started = it.pulse_t.set_target(1.0);
        self.update_region();
        started
    }

    // --- Visibility ----------------------------------------------------------------

    pub fn is_shown(&self) -> bool {
        self.shown.target() > 0.5
    }

    pub fn set_shown(&mut self, show: bool) -> bool {
        if show == self.is_shown() {
            return false;
        }
        if show {
            self.surf.show(false);
            self.edge.hide();
        }
        self.shown.set_target(if show { 1.0 } else { 0.0 })
    }

    /// Advance animations; drops faded-out items and hides the window after hiding.
    pub fn step(&mut self, dt: f32) -> bool {
        let mut moving = false;
        moving |= self.left.step(dt);
        moving |= self.width.step(dt);
        moving |= self.sep_x.step(dt);
        moving |= self.shown.step(dt);
        moving |= self.label_fade.anim.step(dt);
        for it in &mut self.items {
            moving |= it.x.step(dt);
            moving |= it.appear.step(dt);
            moving |= it.pulse_t.step(dt);
            moving |= it.hl.step(dt);
            moving |= it.dot.anim.step(dt);
        }
        self.apply();
        let before = self.items.len();
        let root = &self.root;
        let top = &self.surf.target.root;
        self.items.retain(|it| {
            let keep = !(it.removing && !it.appear.is_moving());
            if !keep {
                let _ = root.remove(&it.icon);
                let _ = root.remove(&it.hl.layer);
                let _ = root.remove(&it.dot.layer);
                let _ = top.remove(&it.pulse);
            }
            keep
        });
        if !moving {
            if self.items.len() != before || self.region_band {
                self.update_region();
            }
            if !self.is_shown() && self.surf.visible() {
                self.surf.hide();
                self.edge.show(false);
            }
        }
        moving
    }
}
