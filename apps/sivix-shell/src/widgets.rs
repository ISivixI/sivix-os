//! The desktop widgets: a single click-through window over the primary monitor's
//! wallpaper (below every app window) that is only "there" where a widget is, so the
//! rest of the desktop keeps working. Drawing is shared with setup's previews, see
//! `widgets_paint`.
//!
//! Data: clock, calendar, PC stats and the note are read on the UI thread once a
//! second (cheap). Weather and now-playing are fetched on worker threads that poke the
//! shell with `WM_WIDGETS` when they have something new.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sivix_compositor::{Gpu, Layer};
use sivix_core::calendar;
use sivix_core::config::Config;
use sivix_core::widgets::{
    self as w, NowPlaying, Placed, WidgetKind, WidgetStyle, WidgetsCfg,
};
use sivix_platform::monitors::MonitorInfo;
use sivix_platform::pcinfo::{self, CpuSampler, MediaKey};
use sivix_platform::{locale, sys as sys_open};
use sivix_theme::metrics as m;
use sivix_theme::motion::Animated;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::ui::child;
use crate::widgets_paint::{self as paint, Data, WState, PAD};
use crate::win::{Kind, Surface, WM_WIDGETS};

/// Room kept free at the bottom for the dock.
const DOCK_ROOM: f32 = 104.0;

struct Item {
    placed: Placed,
    layer: Layer,
    key: String,
}

#[derive(Default)]
struct Shared {
    weather: Mutex<Option<WState>>,
    media: Mutex<NowPlaying>,
    /// Set to fetch the weather again right away.
    refetch: AtomicBool,
    /// Set to re-read the media session right away.
    repoll: AtomicBool,
    stop: AtomicBool,
}

pub enum Click {
    None,
    /// The weather has no city yet: ask to find it.
    FindCity,
    /// A widget was dragged somewhere new: (kind id, top-left in logical px). Save it.
    Moved(&'static str, [f32; 2]),
}

/// A press on a widget that may turn into a drag.
struct Drag {
    idx: usize,
    /// Where inside the widget it was grabbed (logical px).
    grab: (f32, f32),
    /// Where the pointer went down (physical px), to tell a click from a drag.
    down: (i32, i32),
    moved: bool,
}

/// Pointer travel (physical px) before a press becomes a drag.
const DRAG_SLOP: i32 = 5;

pub struct Widgets {
    pub surf: Surface,
    items: Vec<Item>,
    cfg: WidgetsCfg,
    scale: f32,
    data: Data,
    cpu: CpuSampler,
    shared: Arc<Shared>,
    ticks: u32,
    drag: Option<Drag>,
    /// 0 -> 1 while a widget is held: it grows a little and turns slightly see-through,
    /// then settles back when dropped. `lift_idx` is the widget it applies to.
    lift: Animated,
    lift_idx: Option<usize>,
    /// Logical size of the monitor the widgets sit on.
    screen: (f32, f32),
}

impl Widgets {
    pub fn new(
        gpu: &Gpu,
        full: &Config,
        mon: &MonitorInfo,
        notify: HWND,
    ) -> windows::core::Result<Self> {
        let cfg = full.widgets.clone();
        let s = mon.scale;
        let mut surf = Surface::create(gpu, "Sivix OS Widgets", Kind::Desktop, mon.rect, s)?;
        surf.scale = s;
        let (mw, mh) = (
            (mon.rect[2] - mon.rect[0]) as f32 / s,
            (mon.rect[3] - mon.rect[1]) as f32 / s,
        );
        let placed = w::layout(&cfg, mw, mh, m::PANEL_HEIGHT, DOCK_ROOM);
        let mut items = Vec::new();
        for pl in placed {
            let layer = child(gpu, &surf.target.root);
            let mut layer = layer;
            layer.set_offset((pl.x - PAD) * s, (pl.y - PAD) * s);
            items.push(Item {
                placed: pl,
                layer,
                key: String::new(),
            });
        }
        let fahrenheit = cfg.fahrenheit.unwrap_or_else(pcinfo::uses_us_units);
        let shared = Arc::new(Shared::default());
        if cfg.has(WidgetKind::Weather) {
            *shared.weather.lock().unwrap() = Some(WState::Loading);
            spawn_weather(shared.clone(), notify, cfg.city.clone(), fahrenheit);
        }
        if cfg.has(WidgetKind::Media) {
            spawn_media(shared.clone(), notify);
        }
        let mut me = Self {
            surf,
            items,
            cfg,
            scale: s,
            data: Data::sample(),
            cpu: CpuSampler::default(),
            shared,
            ticks: 0,
            drag: None,
            lift: Animated::spring(0.0, 260.0),
            lift_idx: None,
            screen: (mw, mh),
        };
        me.set_region();
        me.read_all();
        me.draw(gpu, true);
        me.surf.show(false);
        Ok(me)
    }

    fn read_all(&mut self) {
        let n = locale::now();
        let d = &mut self.data;
        d.time = locale::time_text(false);
        d.date = format!(
            "{}, {}",
            locale::long_weekday(n.year, n.month, n.day),
            locale::long_date(n.year, n.month, n.day)
        );
        d.h24 = !{
            let t = d.time.to_lowercase();
            t.contains("am") || t.contains("pm")
        };
        d.year = n.year;
        d.month = n.month;
        d.today = n.day;
        d.month_title = locale::month_title(n.year, n.month);
        d.first_wd = locale::first_weekday();
        for i in 0..7 {
            d.weekday_letters[i] = locale::weekday_letter((d.first_wd + i as u32) % 7);
        }
        let _ = calendar::days_in_month(n.year, n.month);
        if self.cfg.system {
            let (mu, mt) = pcinfo::memory();
            let (du, dt) = pcinfo::disk("C:\\");
            d.pc = w::PcStats {
                cpu: self.cpu.sample(),
                mem_used: mu,
                mem_total: mt,
                disk_used: du,
                disk_total: dt,
            };
        }
        if self.cfg.note {
            let text = std::fs::read_to_string(w::note_path()).unwrap_or_default();
            d.note = w::note_lines(&text, 4, 30);
        }
        if let Some(wx) = self.shared.weather.lock().unwrap().clone() {
            d.weather = wx;
        } else if self.cfg.weather {
            d.weather = WState::Loading;
        }
        d.media = self.shared.media.lock().unwrap().clone();
    }

    fn key(&self, k: WidgetKind) -> String {
        let d = &self.data;
        match k {
            WidgetKind::Clock => format!("{}|{}", d.time, d.date),
            WidgetKind::Weather => format!("{:?}|{}", d.weather, d.h24),
            WidgetKind::Media => format!("{:?}", d.media),
            WidgetKind::Calendar => format!("{}|{}|{}", d.month_title, d.today, d.first_wd),
            WidgetKind::System => format!(
                "{}|{}|{}",
                (d.pc.cpu * 100.0) as u32,
                (d.pc.mem_frac() * 100.0) as u32,
                (d.pc.disk_frac() * 100.0) as u32
            ),
            WidgetKind::Note => d.note.join("\n"),
        }
    }

    fn draw(&mut self, gpu: &Gpu, force: bool) {
        let style: WidgetStyle = self.cfg.style;
        let s = self.scale;
        for i in 0..self.items.len() {
            let kind = self.items[i].placed.kind;
            let key = self.key(kind);
            if !force && self.items[i].key == key {
                continue;
            }
            self.items[i].key = key;
            let (wd, h) = kind.size();
            let (pw, ph) = (
                ((wd + PAD * 2.0) * s).ceil() as u32,
                ((h + PAD * 2.0) * s).ceil() as u32,
            );
            let data = &self.data;
            let _ = self.items[i].layer.draw(gpu, pw, ph, s, |p| {
                paint::paint_widget(p, kind, style, PAD, PAD, data);
            });
        }
    }

    /// Once a second.
    pub fn tick(&mut self, gpu: &Gpu) {
        self.ticks = self.ticks.wrapping_add(1);
        // The PC numbers move every second but nobody can read a bar that fast.
        let heavy = self.ticks.is_multiple_of(2);
        if heavy || !self.cfg.system {
            self.read_all();
        } else {
            let d = &mut self.data;
            let n = locale::now();
            d.time = locale::time_text(false);
            d.today = n.day;
        }
        self.draw(gpu, false);
        self.surf.restack();
    }

    /// A worker thread has new data.
    pub fn on_worker(&mut self, gpu: &Gpu) {
        self.read_all();
        self.draw(gpu, false);
    }

    pub fn restack(&self) {
        self.surf.restack();
    }

    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        let (lx, ly) = (x as f32 / self.scale, y as f32 / self.scale);
        self.items.iter().position(|it| {
            let p = &it.placed;
            lx >= p.x && lx < p.x + p.w && ly >= p.y && ly < p.y + p.h
        })
    }

    /// Only the widgets (and a little room for their shadows) are drawn and clickable.
    fn set_region(&self) {
        // While one is lifted it is bigger, so its shadow needs more room.
        let lifted = self.lift_idx.map_or(0.0, |_| self.lift.value().max(0.0));
        let (s, g) = (self.scale, 8.0 + 26.0 * lifted);
        let region: Vec<[i32; 4]> = self
            .items
            .iter()
            .map(|it| {
                let p = &it.placed;
                [
                    ((p.x - g) * s).max(0.0) as i32,
                    ((p.y - g) * s).max(0.0) as i32,
                    ((p.x + p.w + g) * s).ceil() as i32,
                    ((p.y + p.h + g) * s).ceil() as i32,
                ]
            })
            .collect();
        self.surf.set_hit_region(&region);
    }

    /// Advances the pick-up and drop animation by `dt` seconds. True while it moves.
    pub fn step(&mut self, dt: f32) -> bool {
        let Some(idx) = self.lift_idx else {
            return false;
        };
        let moving = self.lift.step(dt);
        let v = self.lift.value();
        let s = self.scale;
        let p = self.items[idx].placed;
        let k = 1.0 + 0.05 * v;
        let (cx, cy) = ((p.w + PAD * 2.0) * s / 2.0, (p.h + PAD * 2.0) * s / 2.0);
        let it = &mut self.items[idx];
        it.layer.set_scale(k, k, cx, cy);
        it.layer.set_opacity((1.0 - 0.12 * v).clamp(0.0, 1.0));
        self.set_region();
        if !moving && self.lift.target() == 0.0 {
            self.lift_idx = None;
            self.set_region();
        }
        moving
    }

    /// True while a widget is being dragged.
    pub fn dragging(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.moved)
    }

    pub fn on_down(&mut self, x: i32, y: i32) {
        self.drag = self.hit(x, y).map(|idx| {
            let p = &self.items[idx].placed;
            let (lx, ly) = (x as f32 / self.scale, y as f32 / self.scale);
            Drag {
                idx,
                grab: (lx - p.x, ly - p.y),
                down: (x, y),
                moved: false,
            }
        });
        if self.drag.is_some() {
            // Keep getting mouse moves when the pointer runs ahead of the widget.
            unsafe {
                windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(self.surf.hwnd);
            }
        }
    }

    /// The pointer moved with the button down: drag the widget. Returns true if
    /// something on screen changed (so the caller commits).
    pub fn on_move(&mut self, x: i32, y: i32) -> bool {
        let Some(d) = self.drag.as_mut() else {
            return false;
        };
        if !d.moved {
            if (x - d.down.0).abs().max((y - d.down.1).abs()) < DRAG_SLOP {
                return false;
            }
            d.moved = true;
            // Lift it a little so it is clear what is being held.
            self.lift_idx = Some(d.idx);
            self.lift.set_target(1.0);
        }
        let (gx, gy) = d.grab;
        let idx = d.idx;
        let s = self.scale;
        let p = self.items[idx].placed;
        let (nx, ny) = w::clamp_pos(
            x as f32 / s - gx,
            y as f32 / s - gy,
            p.w,
            p.h,
            self.screen.0,
            self.screen.1,
            m::PANEL_HEIGHT,
        );
        if (nx, ny) == (p.x, p.y) {
            return false;
        }
        let it = &mut self.items[idx];
        it.placed.x = nx;
        it.placed.y = ny;
        it.layer.set_offset((nx - PAD) * s, (ny - PAD) * s);
        self.set_region();
        true
    }

    /// The button came up. Ends a drag, or counts as a click if it never moved.
    pub fn on_up(&mut self, x: i32, y: i32) -> Click {
        let drag = self.drag.take();
        if drag.is_some() {
            unsafe {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
            }
        }
        if let Some(d) = &drag {
            if d.moved {
                // Put it down: it settles back to its normal size.
                self.lift.set_target(0.0);
                let p = self.items[d.idx].placed;
                self.cfg.positions.insert(p.kind.id().to_string(), [p.x, p.y]);
                return Click::Moved(p.kind.id(), [p.x, p.y]);
            }
        }
        let down = drag.map(|d| d.idx);
        let Some(i) = self.hit(x, y) else {
            return Click::None;
        };
        if down != Some(i) {
            return Click::None;
        }
        let p = self.items[i].placed;
        match p.kind {
            WidgetKind::Clock => {
                sys_open::shell_open("ms-clock:", None);
            }
            WidgetKind::Weather => {
                if matches!(self.data.weather, WState::NeedCity) {
                    return Click::FindCity;
                }
                self.shared.refetch.store(true, Ordering::Relaxed);
            }
            WidgetKind::Media => {
                let (lx, ly) = (x as f32 / self.scale - p.x, y as f32 / self.scale - p.y);
                for (n, (cx, cy, r)) in paint::media_buttons().into_iter().enumerate() {
                    if (lx - cx).hypot(ly - cy) <= r + 6.0 {
                        pcinfo::media_key(match n {
                            0 => MediaKey::Previous,
                            1 => MediaKey::PlayPause,
                            _ => MediaKey::Next,
                        });
                        self.shared.repoll.store(true, Ordering::Relaxed);
                    }
                }
            }
            WidgetKind::System => {
                sys_open::shell_open("taskmgr.exe", None);
            }
            WidgetKind::Note => {
                let path = w::note_path();
                if !path.exists() {
                    if let Some(dir) = path.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let _ = std::fs::write(&path, "");
                }
                sys_open::shell_open("notepad.exe", Some(&format!("\"{}\"", path.display())));
            }
            WidgetKind::Calendar => {}
        }
        Click::None
    }
}

impl Drop for Widgets {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

fn poke(notify: isize) {
    unsafe {
        let _ = PostMessageW(
            Some(HWND(notify as *mut _)),
            WM_WIDGETS,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

/// Sleep `secs` in one-second slices, waking early to stop or on request.
fn nap(shared: &Shared, secs: u64) {
    for _ in 0..secs {
        if shared.stop.load(Ordering::Relaxed) || shared.refetch.swap(false, Ordering::Relaxed) {
            return;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn fetch_weather(city: &str, fahrenheit: bool) -> Option<w::Weather> {
    let g = pcinfo::http_get(&w::geocode_url(city))?;
    let (lat, lon, name) = w::parse_geocode(&g)?;
    let f = pcinfo::http_get(&w::forecast_url(lat, lon, fahrenheit))?;
    w::parse_forecast(&f, &name)
}

fn spawn_weather(shared: Arc<Shared>, notify: HWND, city: String, fahrenheit: bool) {
    let target = notify.0 as isize;
    let _ = std::thread::Builder::new()
        .name("sivix-weather".into())
        .spawn(move || {
            if city.trim().is_empty() {
                *shared.weather.lock().unwrap() = Some(WState::NeedCity);
                poke(target);
                return;
            }
            while !shared.stop.load(Ordering::Relaxed) {
                let (state, wait) = match fetch_weather(&city, fahrenheit) {
                    Some(wx) => (WState::Ready(wx), 20 * 60),
                    None => {
                        // Keep an old reading on screen if we have one.
                        let have = matches!(
                            *shared.weather.lock().unwrap(),
                            Some(WState::Ready(_))
                        );
                        if have {
                            nap(&shared, 90);
                            continue;
                        }
                        (WState::Failed, 90)
                    }
                };
                *shared.weather.lock().unwrap() = Some(state);
                poke(target);
                nap(&shared, wait);
            }
        });
}

fn spawn_media(shared: Arc<Shared>, notify: HWND) {
    let target = notify.0 as isize;
    let _ = std::thread::Builder::new()
        .name("sivix-media".into())
        .spawn(move || {
            pcinfo::init_com_for_thread();
            while !shared.stop.load(Ordering::Relaxed) {
                let now = pcinfo::now_playing();
                {
                    let mut cur = shared.media.lock().unwrap();
                    if *cur != now {
                        *cur = now;
                        drop(cur);
                        poke(target);
                    }
                }
                for _ in 0..4 {
                    std::thread::sleep(Duration::from_millis(500));
                    if shared.stop.load(Ordering::Relaxed) {
                        return;
                    }
                    if shared.repoll.swap(false, Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(300));
                        break;
                    }
                }
            }
        });
}

/// Ask the user, then look their city up from their IP address and save it. Runs the
/// request on a thread and restarts the shell when it has a city.
pub fn find_city_flow(notify: HWND) {
    let ok = sys_open::confirm(
        "Find my city",
        "Sivix OS can look up your city from your internet address, using ipapi.co.\n\n\
         That service will see your IP address. Nothing else is sent.\n\nContinue?",
    );
    if !ok {
        return;
    }
    let target = notify.0 as isize;
    let _ = std::thread::Builder::new()
        .name("sivix-locate".into())
        .spawn(move || {
            let city = pcinfo::http_get("https://ipapi.co/json/")
                .and_then(|j| w::parse_ip_city(&j));
            match city {
                Some(c) => {
                    let mut cfg = Config::load();
                    cfg.widgets.city = c;
                    cfg.save();
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(target as *mut _)),
                            crate::win::WM_RESTART_SHELL,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
                None => sys_open::message(
                    "Find my city",
                    "Couldn't work out your city. Check your internet connection and try again.",
                ),
            }
        });
}
