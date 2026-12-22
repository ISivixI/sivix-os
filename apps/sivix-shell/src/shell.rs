//! The shell process: owns every surface, reacts to Windows events, and runs the frame
//! loop only while something animates.

use sivix_compositor::{is_device_lost, now_seconds, FrameClock, Gpu};
use sivix_core::cover::Cover;
use sivix_core::config::{Accent, Config, DashMode, StyleMode};
use sivix_core::frame_stats::FrameStats;
use sivix_core::{log, EXIT_CLEAN, EXIT_RESTART};
use sivix_platform::monitors::{self, MonitorInfo};
use sivix_platform::quick;
use sivix_platform::sys::{self, MenuItem};
use sivix_platform::winevents::{self, Hooks};
use sivix_platform::{locale, taskbar};
use sivix_theme::{accent_by_name, Color, Palette};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, VK_ESCAPE, VK_F12,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::activities::{Act, Activities, AppTile, WinCard};
use crate::apps::{self, Catalog, Loader, APPS_CATALOG, APPS_ICON, APPS_THUMB};
use crate::calendar::{self, CalendarPop};
use crate::dash::{Click, Dash, SHOW_APPS};
use crate::grab::Grabber;
use crate::kbhook;
use crate::linuxmenu::{self, LinuxPop};
use crate::overlay::Overlay;
use crate::quicksettings::{self, HeaderBtn, QuickSettings, SliderKind, ToggleKind};
use crate::services::{Req, Services, SystemState, What};
use crate::topbar::{self, Part, TopBar};
use crate::widgets::{self, Widgets};
use crate::win::{self, *};

const HOTKEY_OVERLAY: i32 = 0x4144; // "AD"
const ABN_POSCHANGED: usize = 1;
const ABN_FULLSCREENAPP: usize = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pop {
    Quick,
    Calendar,
    Linux,
}

pub struct Shell {
    gpu: Gpu,
    pub cfg: Config,
    pal: Palette,
    msg: HWND,
    monitors: Vec<MonitorInfo>,
    bars: Vec<TopBar>,
    qs: QuickSettings,
    cal: CalendarPop,
    linux_menu: LinuxPop,
    open_pop: Option<(Pop, usize)>,
    qs_dirty: bool,
    dash: Option<Dash>,
    activities: Option<Activities>,
    widgets: Option<Widgets>,
    super_hook: Option<kbhook::Hook>,
    corner_latched: bool,
    overlay: Option<Overlay>,
    services: Services,
    loader: Loader,
    grabber: Grabber,
    catalog: Catalog,
    hooks: Hooks,
    clock: FrameClock,
    stats: FrameStats,
    last_frame: Option<f64>,
    state: SystemState,
    owns_taskbar: bool,
    taskbar_created: u32,
    /// Monitors an app has taken over, and how. The top bar stays off those.
    covers: Vec<(isize, Cover)>,
    /// Linux is full screen: it's the whole computer. Bars, Dash, hot corner and the
    /// Windows-key hook are out of the way, and other monitors are blacked out.
    linux_mode: bool,
    linux_mode_applied: bool,
    linux_cover: Option<crate::linux::Cover>,
    dragfx: Option<crate::dragfx::DragFxCtl>,
    status_key: Vec<&'static str>,
    /// Floating "Switch to Windows" button over the Linux desktop.
    linux_pill: Option<crate::linux::Pill>,
    /// Keeps Mirage's dock to the overview. `None`: the dock is always shown.
    dock_hide: Option<crate::dockhide::DockHide>,
    /// The dock is restarting with changed pins; its window taking the focus as it opens
    /// doesn't close the overview.
    dock_restarting: bool,
}

fn palette_for(cfg: &Config, system_dark: bool) -> Palette {
    let dark = match cfg.appearance.style {
        StyleMode::FollowSystem => system_dark,
        StyleMode::Dark => true,
        StyleMode::Light => false,
    };
    let accent = match cfg.appearance.accent {
        Accent::System => quick::system_accent()
            .map(Color::hex)
            .unwrap_or(accent_by_name("blue")),
        a => accent_by_name(&format!("{a:?}").to_lowercase()),
    };
    Palette::new(dark, accent)
}

impl Shell {
    /// `owns_taskbar` / `dash_on` come from `sivix_core::policy`, evaluated by the caller
    /// (which may fall back from Mirage to Sivix OS for this session without saving it).
    pub fn new(cfg: Config, owns_taskbar: bool, dash_on: bool) -> windows::core::Result<Self> {
        let t0 = now_seconds();
        let gpu = Gpu::new()?;
        let msg = win::create_message_window()?;
        let monitors = monitors::all();
        let system_dark = quick::dark_style();
        let pal = palette_for(&cfg, system_dark);
        sys::set_menu_theme(pal.dark);

        let mut bars = Vec::new();
        if cfg.layout.top_bar {
            for m in &monitors {
                bars.push(TopBar::new(&gpu, m.clone())?);
            }
        }
        let qs = QuickSettings::new(&gpu)?;
        let cal = CalendarPop::new(&gpu)?;
        let linux_menu = LinuxPop::new(&gpu)?;
        let dash = if dash_on {
            monitors
                .first()
                .and_then(|m| Dash::new(&gpu, &pal, m.clone(), cfg.dash.icon_size).ok())
        } else {
            None
        };
        let services = Services::start(msg, WM_SERVICES, cfg.experimental.power_overlay_scheme);
        let loader = Loader::start(msg, WM_APPS);
        let grabber = Grabber::start(msg, WM_APPS, APPS_THUMB);
        let super_hook = if cfg.layout.overview {
            kbhook::Hook::install(msg, WM_SUPER)
        } else {
            None
        };
        let hooks = Hooks::install(sys::raw(msg), WM_WINEVENT);
        let clock = FrameClock::start(msg, WM_FRAME);
        let stats = FrameStats::new(monitors::max_refresh_hz(&monitors));
        let mut shell = Self {
            gpu,
            cfg,
            pal,
            msg,
            monitors,
            bars,
            qs,
            cal,
            linux_menu,
            open_pop: None,
            qs_dirty: true,
            dash,
            activities: None,
            widgets: None,
            super_hook,
            corner_latched: false,
            overlay: None,
            services,
            loader,
            grabber,
            catalog: Catalog::default(),
            hooks,
            clock,
            stats,
            last_frame: None,
            state: SystemState {
                dark: system_dark,
                ..Default::default()
            },
            owns_taskbar,
            taskbar_created: taskbar::taskbar_created_message(),
            covers: Vec::new(),
            linux_mode: false,
            linux_mode_applied: false,
            linux_cover: None,
            dragfx: None,
            status_key: Vec::new(),
            linux_pill: None,
            dock_hide: None,
            dock_restarting: false,
        };
        shell.dock_hide = crate::dockhide::wanted(&shell.cfg).then(Default::default);
        shell.register_notifications();
        shell.show_bars();
        if let Some(d) = &mut shell.dash {
            d.set_items(&shell.gpu, &shell.pal, Vec::new());
            d.first_layout();
            d.surf.show(false);
        }
        shell.refresh_dash_items();
        shell.update_dash_visibility();
        shell.schedule_clock();
        shell.start_widgets();
        if shell.cfg.debug.frame_overlay {
            shell.toggle_overlay();
        }
        crate::linux::set_wslg(shell.cfg.linux_wslg);
        shell.linux_menu.native = !shell.cfg.linux_wsl;
        shell.ensure_linux_pill();
        if shell.cfg.linux_wsl && shell.cfg.linux_paused {
            shell.linux_menu.status = linuxmenu::Status::Paused;
        }
        // Setup recorded which Linux was wanted: offer to install it, once. The answer
        // clears it either way, so it never asks twice.
        if !shell.cfg.linux_wsl && !shell.cfg.linux_distro.is_empty() && !shell.cfg.linux_installed {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe)
                    .args(["--dualboot-offer", &shell.cfg.linux_distro])
                    .spawn();
            }
        }
        // The Linux inside Windows opens by itself once per sign-in, so it's there on
        // arrival (unless it's paused: then nothing starts WSL until asked). The Linux on
        // its own partition is a restart away and never starts anything here.
        if shell.cfg.linux_wsl && crate::linux::installed() && !shell.cfg.linux_paused && crate::linux::first_open_this_session() {
            log::line("linux: opening the Linux desktop for this sign-in");
            shell.open_linux();
        }
        let _ = shell.gpu.commit();
        log::line(&format!(
            "shell up in {:.0} ms: {} monitor(s), font {}, Win-key hook {}, taskbar {}",
            (now_seconds() - t0) * 1000.0,
            shell.monitors.len(),
            shell.gpu.fonts.family(),
            if shell.super_hook.is_some() { "on" } else { "off" },
            if owns_taskbar {
                "replaced by Sivix OS"
            } else {
                "left alone"
            }
        ));
        Ok(shell)
    }

    fn register_notifications(&mut self) {
        use windows::Win32::System::Power::RegisterPowerSettingNotification;
        use windows::Win32::System::SystemServices::{
            GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING,
        };
        unsafe {
            let h = windows::Win32::Foundation::HANDLE(self.msg.0);
            for g in [GUID_BATTERY_PERCENTAGE_REMAINING, GUID_ACDC_POWER_SOURCE] {
                let _ = RegisterPowerSettingNotification(h, &g, DEVICE_NOTIFY_WINDOW_HANDLE);
            }
            let _ = RegisterHotKey(
                Some(self.msg),
                HOTKEY_OVERLAY,
                MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
                VK_F12.0 as u32,
            );
        }
    }

    fn bar_bottom(&self, i: usize) -> i32 {
        self.bars.get(i).map(|b| b.surf.rect[3]).unwrap_or_else(|| {
            let m = &self.monitors[i.min(self.monitors.len() - 1)];
            m.rect[1] + topbar::height_px(m.scale)
        })
    }

    fn show_bars(&mut self) {
        win::set_timer(self.msg, TIMER_FULLSCREEN, 700);
        // A rebuild (display change, settings) must not bring the bar back over a fullscreen app.
        self.covers = self.find_covers().0;
        let hidden: Vec<bool> = self.bars.iter().map(|b| self.bar_hidden(b)).collect();
        let clock = locale::panel_clock(
            self.cfg.appearance.clock_show_weekday,
            self.cfg.appearance.clock_show_seconds,
        );
        for (b, hide) in self.bars.iter_mut().zip(hidden) {
            b.draw_all(&self.gpu, &self.pal, &self.state, &clock);
            b.fullscreen_hidden = hide;
            if !b.fullscreen_hidden {
                b.surf.show(false);
            }
            if self.owns_taskbar {
                taskbar::appbar_reserve(
                    sys::raw(b.surf.hwnd),
                    WM_APPBAR,
                    b.monitor.rect,
                    taskbar::EDGE_TOP,
                    b.surf.h(),
                );
            }
        }
        self.watch_top_edge();
    }

    // ------------------------------------------------------------------------------
    // Frame loop
    // ------------------------------------------------------------------------------

    fn kick(&mut self) {
        if !self.clock.is_active() {
            self.last_frame = None;
            self.clock.request();
        }
    }

    fn kick_if(&mut self, started: bool) {
        if started {
            self.kick();
        }
    }

    fn commit(&mut self) {
        if let Err(e) = self.gpu.commit() {
            if is_device_lost(&e) {
                log::line("GPU device lost; restarting the shell");
                self.quit(EXIT_RESTART);
            }
        }
    }

    fn on_frame(&mut self) {
        self.clock.ack();
        let now = now_seconds();
        let fallback = 1.0 / monitors::max_refresh_hz(&self.monitors) as f32;
        let dt = self
            .last_frame
            .map(|t| (now - t) as f32)
            .unwrap_or(fallback);
        let mut moving = false;
        for b in &mut self.bars {
            moving |= b.step(dt);
        }
        moving |= self.qs.step(&self.gpu, dt);
        moving |= self.cal.step(dt);
        moving |= self.linux_menu.step(&self.gpu, &self.pal, dt);
        if let Some(d) = &mut self.dash {
            moving |= d.step(dt);
        }
        if let Some(a) = &mut self.activities {
            moving |= a.step(&self.gpu, dt);
        }
        if let Some(w) = &mut self.widgets {
            moving |= w.step(dt);
        }
        if let Some(d) = &mut self.dock_hide {
            if d.moving() {
                moving |= d.step(dt);
                d.place(&self.monitors);
            }
        }
        // Opening the overview, or clicking it, puts it in front of the dock.
        if let Some(a) = self.activities.as_ref().filter(|a| a.is_open()) {
            sivix_platform::mirage::raise_dock_over(a.surf.hwnd);
        }
        if let Some(d) = &mut self.dragfx {
            moving |= d.tick(&self.gpu);
        }
        self.commit();
        let work = ((now_seconds() - now) * 1000.0) as f32;
        self.stats
            .push(self.last_frame.map(|t| ((now - t) * 1000.0) as f32), work);
        if moving {
            self.last_frame = Some(now);
        } else {
            self.clock.idle();
            self.last_frame = None;
        }
    }

    // ------------------------------------------------------------------------------
    // Message dispatch
    // ------------------------------------------------------------------------------

    pub fn handle(&mut self, h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if h == self.msg {
            return self.handle_msg_window(msg, wp, lp);
        }
        if msg == WM_DPICHANGED && self.dragfx.as_ref().is_some_and(|d| d.owns(h)) {
            // It covers every monitor and works in physical pixels: nothing to rebuild.
            return Some(LRESULT(0));
        }
        if msg == WM_DPICHANGED {
            // A monitor's scale changed: rebuild once things settle.
            win::set_timer(self.msg, TIMER_DISPLAY, 400);
            return Some(LRESULT(0));
        }
        if msg == WM_APPBAR {
            match wp.0 {
                ABN_FULLSCREENAPP => self.update_fullscreen(),
                ABN_POSCHANGED if self.owns_taskbar => {
                    if let Some(b) = self.bars.iter().find(|b| b.surf.hwnd == h) {
                        taskbar::appbar_reserve(
                            sys::raw(h),
                            WM_APPBAR,
                            b.monitor.rect,
                            taskbar::EDGE_TOP,
                            b.surf.h(),
                        );
                    }
                }
                _ => {}
            }
            return Some(LRESULT(0));
        }
        let act_hwnd = self.activities.as_ref().map(|a| a.surf.hwnd);
        if msg == WM_MOUSEACTIVATE
            && h != self.qs.pop.surf.hwnd
            && h != self.cal.pop.surf.hwnd
            && h != self.linux_menu.pop.surf.hwnd
            && Some(h) != act_hwnd
        {
            return Some(LRESULT(MA_NOACTIVATE as isize));
        }
        if Some(h) == act_hwnd {
            return self.handle_activities(msg, wp, lp);
        }
        if self.widgets.as_ref().is_some_and(|w| w.surf.hwnd == h) {
            return self.handle_widgets(msg, wp, lp);
        }
        if self.linux_pill.as_ref().is_some_and(|p| p.surf.hwnd == h) {
            return self.handle_linux_pill(msg);
        }
        if let Some(i) = self.bars.iter().position(|b| b.surf.hwnd == h) {
            return self.handle_bar(i, msg, wp, lp);
        }
        if h == self.qs.pop.surf.hwnd {
            return self.handle_qs(msg, wp, lp);
        }
        if h == self.cal.pop.surf.hwnd {
            return self.handle_cal(msg, wp, lp);
        }
        if h == self.linux_menu.pop.surf.hwnd {
            return self.handle_linux_menu(msg, wp, lp);
        }
        if let Some(d) = &self.dash {
            if h == d.surf.hwnd {
                return self.handle_dash(msg, lp);
            }
            if h == d.edge.hwnd && msg == WM_MOUSEMOVE {
                if let Some(d) = &mut self.dash {
                    d.revealed_by_edge = true;
                }
                self.update_dash_visibility();
                return Some(LRESULT(0));
            }
        }
        if msg == WM_NCHITTEST {
            if let Some(o) = &self.overlay {
                if o.surf.hwnd == h {
                    return Some(LRESULT(HTTRANSPARENT as isize));
                }
            }
        }
        None
    }

    fn handle_msg_window(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_FRAME => self.on_frame(),
            WM_SERVICES => self.on_services(),
            WM_APPS => self.on_apps(wp.0),
            WM_WINEVENT => self.on_winevent(wp.0, lp.0),
            WM_TIMER => self.on_timer(wp.0),
            WM_HOTKEY if wp.0 as i32 == HOTKEY_OVERLAY => self.toggle_overlay(),
            WM_SUPER => self.toggle_activities(),
            WM_DOCK_PINS => {
                self.dock_restarting = false;
                self.update_dock();
                if let Some(a) = self.activities.as_ref().filter(|a| a.is_open()) {
                    sys::activate(sys::raw(a.surf.hwnd));
                }
            }
            WM_LINUX => self.on_linux_result(wp.0 != 0),
            WM_LINUX_POWER => self.on_linux_power(wp.0),
            WM_OPEN_LINUX => self.open_linux(),
            WM_WIDGETS => {
                if let Some(w) = &mut self.widgets {
                    w.on_worker(&self.gpu);
                }
                self.commit();
            }
            WM_SETTINGCHANGE => {
                let what = if lp.0 != 0 {
                    unsafe {
                        windows::core::PCWSTR(lp.0 as *const u16)
                            .to_string()
                            .unwrap_or_default()
                    }
                } else {
                    String::new()
                };
                if what == "ImmersiveColorSet" {
                    self.services.send(Req::Refresh(What::Theme));
                } else if wp.0 as u32 == SPI_SETWORKAREA.0 {
                    // Another app bar moved; nothing to do (Explorer handles maximized windows).
                }
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => win::set_timer(self.msg, TIMER_DISPLAY, 400),
            WM_POWERBROADCAST => self.services.send(Req::Refresh(What::Battery)),
            WM_TIMECHANGE => self.tick_clock(),
            WM_QUERYENDSESSION => return Some(LRESULT(1)),
            WM_ENDSESSION if wp.0 != 0 => {
                // Signing out / shutting down: put the persistent auto-hide setting back so
                // the taskbar is right even if Sivix OS doesn't start next time.
                if self.owns_taskbar {
                    taskbar::restore(&mut self.cfg);
                }
            }
            WM_QUIT_SHELL => self.quit(EXIT_CLEAN),
            WM_RESTART_SHELL => self.quit(EXIT_RESTART),
            WM_REBUILD => self.rebuild_surfaces(),
            WM_CLOSE => self.quit(EXIT_CLEAN),
            m if m == self.taskbar_created && self.taskbar_created != 0 => {
                // Explorer restarted: it re-shows the taskbar and forgets app bars.
                if self.owns_taskbar {
                    taskbar::rehide();
                    for b in &self.bars {
                        taskbar::appbar_reserve(
                            sys::raw(b.surf.hwnd),
                            WM_APPBAR,
                            b.monitor.rect,
                            taskbar::EDGE_TOP,
                            b.surf.h(),
                        );
                    }
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    // ------------------------------------------------------------------------------
    // Top bar
    // ------------------------------------------------------------------------------

    fn handle_bar(&mut self, i: usize, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let (x, y) = win::mouse_xy(lp);
        match msg {
            WM_MOUSEMOVE => {
                self.watch_hot_corner(i, x, y);
                let s = self.bars[i].on_move(x, y);
                self.kick_if(s);
            }
            WM_MOUSELEAVE => {
                self.corner_latched = false;
                win::kill_timer(self.msg, TIMER_CORNER);
                let s = self.bars[i].on_leave();
                self.kick_if(s);
            }
            WM_LBUTTONDOWN => {
                let s = self.bars[i].on_down(x, y);
                self.kick_if(s);
            }
            WM_LBUTTONUP => {
                if let Some(p) = self.bars[i].on_up(x, y) {
                    self.on_bar_click(i, p);
                }
                self.kick();
            }
            WM_MOUSEWHEEL => {
                // Scroll over the status area changes the volume, like GNOME.
                let (sx, sy) = win::mouse_xy(lp); // wheel coordinates are screen coordinates
                if self.bars[i].part_at_screen(sx, sy) == Some(Part::Status) {
                    let delta = ((wp.0 >> 16) & 0xffff) as u16 as i16 as f32 / 120.0;
                    if let Some(v) = self.state.volume {
                        let nv = (v + delta * 0.05).clamp(0.0, 1.0);
                        self.state.volume = Some(nv);
                        self.services.send(Req::SetVolume(nv));
                    }
                }
            }
            _ => return None,
        }
        self.commit();
        Some(LRESULT(0))
    }

    fn on_bar_click(&mut self, i: usize, p: Part) {
        match p {
            Part::Activities => self.toggle_activities(),
            Part::Clock => self.toggle_pop(Pop::Calendar, i),
            Part::Status => self.toggle_pop(Pop::Quick, i),
            Part::Linux => self.toggle_pop(Pop::Linux, i),
        }
    }

    // ------------------------------------------------------------------------------
    // Linux desktop
    // ------------------------------------------------------------------------------

    fn ensure_linux_pill(&mut self) {
        if self.linux_pill.is_some() || !crate::linux::installed() {
            return;
        }
        let mon = self.monitors.iter().find(|m| m.primary).or(self.monitors.first()).cloned();
        if let Some(m) = mon {
            self.linux_pill = crate::linux::Pill::new(&self.gpu, &m).ok();
        }
    }

    /// Bring up Linux (starting it if needed); the pill says "Starting Linux…" meanwhile.
    fn open_linux(&mut self) {
        self.close_popovers();
        self.launch_linux();
    }

    /// Opening Linux always un-pauses it. The Linux menu shows its spinner while it boots.
    fn launch_linux(&mut self) {
        if self.cfg.linux_paused {
            self.cfg.linux_paused = false;
            self.cfg.save();
        }
        self.ensure_linux_pill();
        let msg = self.msg.0 as isize;
        let starting = crate::linux::open(move |ok| unsafe {
            let _ = PostMessageW(Some(HWND(msg as *mut _)), WM_LINUX, WPARAM(ok as usize), LPARAM(0));
        });
        if starting {
            self.linux_set(linuxmenu::Status::Starting, "");
            if let Some(p) = &mut self.linux_pill {
                p.set(&self.gpu, crate::linux::PillMode::Starting, now_seconds());
            }
        }
        self.commit();
    }

    fn on_linux_result(&mut self, ok: bool) {
        if ok {
            self.linux_set(linuxmenu::Status::Running, "");
            if self.open_pop.is_some_and(|(p, _)| p == Pop::Linux) {
                self.close_popovers();
            }
        } else {
            let e = crate::linux::take_error();
            let note = if e.is_empty() { "Linux didn't start." } else { &e };
            self.linux_set(linuxmenu::Status::Paused, note);
            if let Some(p) = &mut self.linux_pill {
                p.set(&self.gpu, crate::linux::PillMode::Hidden, now_seconds());
            }
        }
        self.update_linux_pill();
    }

    fn linux_set(&mut self, st: linuxmenu::Status, note: &str) {
        self.linux_menu.set(&self.gpu, &self.pal, st, note);
        self.kick_if(true);
    }

    /// Runs `f` on a worker thread and posts its answer back as WM_LINUX_POWER.
    fn linux_worker(&self, f: impl FnOnce() -> usize + Send + 'static) {
        let msg = self.msg.0 as isize;
        let _ = std::thread::Builder::new().name("sivix-linux-power".into()).spawn(move || {
            let k = f();
            unsafe {
                let _ = PostMessageW(Some(HWND(msg as *mut _)), WM_LINUX_POWER, WPARAM(k), LPARAM(0));
            }
        });
    }

    /// When the menu opens: ask WSL whether Linux is running (`wsl --list --running` only
    /// reads state, it never wakes the VM). Skipped while paused or busy.
    fn refresh_linux_status(&mut self) {
        use linuxmenu::Status;
        if !self.cfg.linux_wsl {
            // Reading the firmware needs an elevated token, which the shell hasn't got, so
            // the dot goes by what "Check what this PC can do" found last.
            let status = if self.cfg.linux_installed { Status::Running } else { Status::Paused };
            if self.linux_menu.status != status {
                let note = if self.cfg.linux_installed {
                    String::new()
                } else {
                    "No Linux is installed yet. Settings → Linux.".to_string()
                };
                self.linux_set(status, &note);
            }
            return;
        }
        if self.cfg.linux_paused || matches!(self.linux_menu.status, Status::Starting | Status::Stopping) {
            return;
        }
        self.linux_worker(|| match crate::linux::is_running() {
            Some(true) => 5,
            Some(false) => 4,
            None => 6,
        });
    }

    fn on_linux_power(&mut self, k: usize) {
        use linuxmenu::Status::*;
        let err = |fallback: &str| {
            let e = crate::linux::take_error();
            if e.is_empty() { fallback.to_string() } else { e }
        };
        log::line(&format!("linux menu: worker result {k}"));
        match k {
            0 => self.linux_set(Paused, &err("Linux didn't start.")),
            1 => self.linux_set(Running, ""),
            2 => {
                self.cfg.linux_paused = true;
                self.cfg.save();
                self.linux_set(Paused, "");
                self.update_linux_pill();
            }
            3 => self.linux_set(Running, &err("Linux couldn't be paused.")),
            4 | 5 if !matches!(self.linux_menu.status, Starting | Stopping) => {
                self.linux_set(if k == 5 { Running } else { Paused }, "")
            }
            6 => {
                let st = self.linux_menu.status;
                self.linux_set(st, &err("WSL isn't available."))
            }
            _ => {}
        }
    }

    fn handle_linux_menu(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        use linuxmenu::{Action, Status};
        let (x, y) = win::mouse_xy(lp);
        match msg {
            WM_ACTIVATE | WM_REACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => {
                self.close_pop(Pop::Linux)
            }
            WM_KEYDOWN if wp.0 as u16 == VK_ESCAPE.0 => self.close_pop(Pop::Linux),
            WM_MOUSEMOVE => {
                let s = self.linux_menu.on_move(x, y);
                self.kick_if(s);
            }
            WM_MOUSELEAVE => {
                let s = self.linux_menu.on_leave();
                self.kick_if(s);
            }
            WM_LBUTTONDOWN => {
                if self.linux_menu.outside(x, y) {
                    self.close_popovers();
                } else {
                    self.linux_menu.on_down(x, y);
                }
            }
            WM_LBUTTONUP => match self.linux_menu.on_up(x, y) {
                // Linux on its own partition: both rows hand the machine over, one by
                // hibernating Windows and one by restarting it.
                Some(a) if !self.cfg.linux_wsl => {
                    self.close_pop(Pop::Linux);
                    self.native_switch(a == Action::Switch);
                }
                // Running: switch right away. Paused: boot it, spinner in the item, switch when ready.
                Some(Action::Switch) if self.linux_menu.status == Status::Running => self.open_linux(),
                Some(Action::Switch) => self.launch_linux(),
                Some(Action::Toggle) if self.linux_menu.status == Status::Running => {
                    self.linux_set(Status::Stopping, "");
                    self.linux_worker(|| match crate::linux::pause() {
                        Ok(()) => 2,
                        Err(e) => {
                            crate::linux::set_error(&e);
                            3
                        }
                    });
                }
                Some(Action::Toggle) => {
                    self.cfg.linux_paused = false;
                    self.cfg.save();
                    self.linux_set(Status::Starting, "");
                    self.linux_worker(|| match crate::linux::resume() {
                        Ok(()) => 1,
                        Err(e) => {
                            crate::linux::set_error(&e);
                            0
                        }
                    });
                }
                None => {}
            },
            _ => return None,
        }
        self.commit();
        Some(LRESULT(0))
    }

    /// Hands the machine to the Linux installed on its own partition. The work is done by
    /// a second copy of the shell, because it needs administrator rights and this one
    /// hasn't got them; it asks for them itself.
    fn native_switch(&mut self, hibernate: bool) {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--dualboot-switch").arg("--for-real");
        if !hibernate {
            cmd.arg("--restart");
        }
        match cmd.spawn() {
            Ok(_) => log::line(&format!(
                "linux menu: switching to the installed Linux ({})",
                if hibernate { "hibernate" } else { "restart" }
            )),
            Err(e) => {
                self.linux_set(linuxmenu::Status::Running, "Sivix couldn't start the switch.");
                log::line(&format!("linux menu: couldn't start the switch: {e}"));
            }
        }
    }

    /// Runs on the foreground poll: the pill shows over Linux and hides over Windows.
    fn update_linux_pill(&mut self) {
        use crate::linux::PillMode;
        if self.linux_pill.is_none() {
            return;
        }
        let now = now_seconds();
        let on_linux = crate::linux::is_linux_window(sys::foreground());
        if on_linux != self.linux_mode {
            self.set_linux_mode(on_linux);
        }
        let Some(p) = &mut self.linux_pill else { return };
        let mode = if on_linux {
            PillMode::ToWindows
        } else if p.mode == PillMode::Starting && now - p.since < 90.0 {
            PillMode::Starting
        } else {
            PillMode::Hidden
        };
        if mode != p.mode {
            log::line(&format!("linux pill: {}", match mode {
                PillMode::Hidden => "hidden",
                PillMode::Starting => "starting",
                PillMode::ToWindows => "switch to windows",
            }));
        }
        p.set(&self.gpu, mode, now);
    }

    /// Linux in front: nothing of Windows' look or shortcuts stays. Everything comes back
    /// the moment Linux isn't the foreground window (the Switch to Windows pill).
    fn set_linux_mode(&mut self, on: bool) {
        self.linux_mode = on;
        log::line(if on { "linux: full screen, Windows features off" } else { "linux: left, Windows features back" });
        kbhook::suspend(on);
        let renice = !self.cfg.linux_paused && self.linux_menu.status != linuxmenu::Status::Stopping;
        crate::linux::boost(on, renice);
        if on {
            self.close_popovers();
            self.close_activities(false);
            let skip = crate::linux::monitor();
            self.linux_cover = Some(crate::linux::Cover::new(&self.gpu, &self.monitors, skip));
            crate::linux::hide_connection_bar();
            win::set_timer(self.msg, TIMER_LINUXBAR, 150);
        } else {
            self.linux_cover = None;
            win::kill_timer(self.msg, TIMER_LINUXBAR);
        }
        self.update_fullscreen();
        self.commit();
    }

    fn handle_linux_pill(&mut self, msg: u32) -> Option<LRESULT> {
        use crate::linux::PillMode;
        let p = self.linux_pill.as_mut()?;
        match msg {
            WM_MOUSEMOVE => p.set_hover(&self.gpu, true),
            WM_MOUSELEAVE => p.set_hover(&self.gpu, false),
            WM_LBUTTONUP if p.mode == PillMode::ToWindows => {
                crate::linux::hide();
                p.set(&self.gpu, PillMode::Hidden, now_seconds());
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP => {}
            _ => return None,
        }
        self.commit();
        Some(LRESULT(0))
    }

    /// Quick Settings' right edge lines up with the status area's right edge (GNOME).
    fn qs_anchor(&self, bar: usize) -> i32 {
        let b = &self.bars[bar];
        let right = b.part_rect_screen(Part::Status)[2];
        right - (sivix_theme::metrics::QS_WIDTH * b.monitor.scale / 2.0) as i32
    }

    fn toggle_pop(&mut self, which: Pop, bar: usize) {
        if self.open_pop == Some((which, bar)) {
            self.close_popovers();
            return;
        }
        let fg = sys::foreground();
        let own = |h: isize| sys::window_pid(h) == sys::own_pid();
        let prev = if own(fg) { 0 } else { fg };
        self.close_activities(false);
        self.close_popovers();
        if self.bars.is_empty() {
            return;
        }
        let mon = self.bars[bar].monitor.clone();
        let bottom = self.bar_bottom(bar);
        let started = match which {
            Pop::Quick => {
                let anchor = self.qs_anchor(bar);
                self.services.send(Req::Refresh(What::Radios));
                self.services.send(Req::Refresh(What::Brightness));
                self.qs
                    .layout(&self.gpu, &self.pal, &self.state, &mon, bottom, anchor);
                self.qs_dirty = false;
                self.qs.pop.bar = bar;
                self.qs.pop.open(prev)
            }
            Pop::Calendar => {
                let (ax, _) = self.bars[bar].anchor(Part::Clock);
                self.cal.layout(&self.gpu, &self.pal, &mon, bottom, ax);
                self.cal.pop.bar = bar;
                self.cal.pop.open(prev)
            }
            Pop::Linux => {
                let (ax, _) = self.bars[bar].anchor(Part::Linux);
                self.linux_menu.layout(&self.gpu, &self.pal, &mon, bottom, ax);
                self.linux_menu.pop.bar = bar;
                self.refresh_linux_status();
                self.linux_menu.pop.open(prev)
            }
        };
        let part = match which {
            Pop::Quick => Part::Status,
            Pop::Calendar => Part::Clock,
            Pop::Linux => Part::Linux,
        };
        let s = self.bars[bar].set_active(Some(part));
        self.open_pop = Some((which, bar));
        self.kick_if(started || s);
        self.commit();
    }

    /// Close one popover (e.g. it lost focus) without touching one that just opened.
    fn close_pop(&mut self, which: Pop) {
        let s = match which {
            Pop::Quick => self.qs.pop.close(),
            Pop::Calendar => self.cal.pop.close(),
            Pop::Linux => self.linux_menu.pop.close(),
        };
        let mut started = s;
        if self.open_pop.map(|(p, _)| p) == Some(which) {
            self.open_pop = None;
            for b in &mut self.bars {
                started |= b.set_active(None);
            }
        }
        self.kick_if(started);
    }

    fn close_popovers(&mut self) {
        let mut s = self.qs.pop.close();
        s |= self.cal.pop.close();
        s |= self.linux_menu.pop.close();
        for b in &mut self.bars {
            s |= b.set_active(None);
        }
        self.open_pop = None;
        self.kick_if(s);
    }

    // ------------------------------------------------------------------------------
    // Quick Settings
    // ------------------------------------------------------------------------------

    fn handle_qs(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let (x, y) = win::mouse_xy(lp);
        match msg {
            WM_ACTIVATE | WM_REACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => {
                self.close_pop(Pop::Quick)
            }
            WM_KEYDOWN if wp.0 as u16 == VK_ESCAPE.0 => self.close_pop(Pop::Quick),
            WM_MOUSEMOVE => {
                let (s, a) = self.qs.on_move(&self.gpu, x, y);
                if let Some(a) = a {
                    self.qs_action(a);
                }
                self.kick_if(s);
            }
            WM_MOUSELEAVE => {
                let s = self.qs.on_leave();
                self.kick_if(s);
            }
            WM_LBUTTONDOWN => {
                if self.qs.outside(x, y) {
                    self.close_popovers();
                } else {
                    let (s, a) = self.qs.on_down(&self.gpu, x, y);
                    if let Some(a) = a {
                        self.qs_action(a);
                    }
                    self.kick_if(s);
                }
            }
            WM_LBUTTONUP => {
                if let Some(a) = self.qs.on_up(x, y) {
                    self.qs_action(a);
                }
            }
            _ => return None,
        }
        self.commit();
        Some(LRESULT(0))
    }

    fn qs_action(&mut self, a: quicksettings::Action) {
        use quicksettings::Action as A;
        let st = &mut self.state;
        match a {
            A::Header(HeaderBtn::Screenshot) => {
                self.close_popovers();
                sys::shell_open("ms-screenclip:", None);
            }
            A::Header(HeaderBtn::Settings) => {
                self.close_popovers();
                // M4 replaces this with Sivix OS's own Settings app.
                sys::shell_open("ms-settings:", None);
            }
            A::Header(HeaderBtn::Lock) => {
                self.close_popovers();
                sys::lock();
            }
            A::Header(HeaderBtn::Power) => {
                let owner = sys::raw(self.qs.pop.surf.hwnd);
                let (x, y) = sys::cursor_pos();
                win::after(move || {
                    let items = [
                        MenuItem::item(1, "Suspend"),
                        MenuItem::item(2, "Restart…"),
                        MenuItem::item(3, "Power Off…"),
                        MenuItem::item(4, "Log Out"),
                        MenuItem::Separator,
                        MenuItem::item(8, "Run Setup Again…"),
                        MenuItem::item(9, "Quit Sivix OS (restore the Windows taskbar)"),
                    ];
                    let choice = sys::popup_menu(owner, &items, x, y, false);
                    win::with_shell(|s| s.close_popovers());
                    match choice {
                        Some(1) => sys::sleep(),
                        Some(2) if sys::confirm("Restart", "Restart the computer now?") => {
                            sys::restart()
                        }
                        Some(3) if sys::confirm("Power Off", "Shut down the computer now?") => {
                            sys::shut_down()
                        }
                        Some(4) => sys::sign_out(),
                        Some(8) => {
                            if let Ok(exe) = std::env::current_exe() {
                                let _ = std::process::Command::new(exe).arg("--setup").spawn();
                            }
                        }
                        Some(9) => {
                            win::with_shell(|s| s.quit(EXIT_CLEAN));
                        }
                        _ => {}
                    }
                });
            }
            A::Toggle(k) => {
                // Flip the local state at once (GNOME toggles feel instant); the services
                // thread confirms with the real state a moment later.
                match k {
                    ToggleKind::Wifi => {
                        let on = st.wifi_radio != Some(true);
                        st.wifi_radio = Some(on);
                        self.services.send(Req::SetWifi(on));
                    }
                    ToggleKind::Bluetooth => {
                        let on = st.bt_radio != Some(true);
                        st.bt_radio = Some(on);
                        self.services.send(Req::SetBluetooth(on));
                    }
                    ToggleKind::PowerMode => {
                        let next = st.power_mode.unwrap_or(quick::PowerMode::Balanced).next();
                        st.power_mode = Some(next);
                        self.services.send(Req::SetPowerMode(next));
                    }
                    ToggleKind::NightLight => {
                        self.close_popovers();
                        quick::open_settings_page("ms-settings:nightlight");
                    }
                    ToggleKind::DarkStyle => {
                        st.dark = !st.dark;
                        self.services.send(Req::SetDark(st.dark));
                    }
                    ToggleKind::Airplane => {
                        st.airplane = !st.airplane;
                        self.services.send(Req::SetAirplane(st.airplane));
                    }
                }
                let s = self.qs.update(&self.gpu, &self.pal, &self.state, false);
                self.kick_if(s);
            }
            A::SliderIcon(SliderKind::Volume) => self.services.send(Req::ToggleMute),
            A::SliderIcon(SliderKind::Brightness) => {}
            A::Slider(SliderKind::Volume, v) => self.services.send(Req::SetVolume(v)),
            A::Slider(SliderKind::Brightness, v) => self.services.send(Req::SetBrightness(v)),
        }
    }

    fn handle_cal(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let (x, y) = win::mouse_xy(lp);
        match msg {
            WM_ACTIVATE | WM_REACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => {
                self.close_pop(Pop::Calendar)
            }
            WM_KEYDOWN if wp.0 as u16 == VK_ESCAPE.0 => self.close_pop(Pop::Calendar),
            WM_MOUSEMOVE => {
                let s = self.cal.on_move(x, y);
                self.kick_if(s);
            }
            WM_MOUSELEAVE => {
                let s = self.cal.on_leave();
                self.kick_if(s);
            }
            WM_LBUTTONDOWN => {
                if self.cal.outside(x, y) {
                    self.close_popovers();
                } else {
                    self.cal.on_down(x, y);
                }
            }
            WM_LBUTTONUP => {
                if let Some(calendar::Action::OpenNotifications) =
                    self.cal.on_up(&self.gpu, &self.pal, x, y)
                {
                    self.close_popovers();
                    sys::send_chord(&[sys::VK_WIN, b'N' as u16]);
                }
            }
            _ => return None,
        }
        self.commit();
        Some(LRESULT(0))
    }

    // ------------------------------------------------------------------------------
    // Activities overview and App Grid
    // ------------------------------------------------------------------------------

    fn watch_hot_corner(&mut self, bar: usize, x: i32, y: i32) {
        let on = self.cfg.layout.overview && self.cfg.layout.hot_corner && !self.linux_mode;
        if on && x <= 1 && y <= 1 && self.bars[bar].monitor.primary {
            if !self.corner_latched {
                // A short pause, so brushing past the corner doesn't open it.
                self.corner_latched = true;
                win::set_timer(self.msg, TIMER_CORNER, 180);
            }
        } else if x > 8 || y > 8 {
            self.corner_latched = false;
            win::kill_timer(self.msg, TIMER_CORNER);
        }
    }

    fn toggle_activities(&mut self) {
        if self.activities.as_ref().is_some_and(|a| a.is_open()) {
            self.close_activities(true);
        } else {
            self.open_activities();
        }
    }

    fn open_activities(&mut self) {
        if !self.cfg.layout.overview {
            return;
        }
        self.close_popovers();
        let Some(mi) = self
            .monitors
            .iter()
            .position(|m| m.primary)
            .or(if self.monitors.is_empty() { None } else { Some(0) })
        else {
            return;
        };
        let mon = self.monitors[mi].clone();
        let bar_bottom = self.bar_bottom(mi);
        if self.activities.is_none() {
            match Activities::new(&self.gpu, &self.pal) {
                Ok(a) => self.activities = Some(a),
                Err(e) => {
                    log::line(&format!("Activities: could not create its window: {e}"));
                    return;
                }
            }
        }
        let fg = sys::foreground();
        let prev = if sys::window_pid(fg) == sys::own_pid() { 0 } else { fg };
        // Top-most window first, like Alt+Tab.
        let wins: Vec<WinCard> = sys::list_app_windows()
            .into_iter()
            .map(|w| {
                let (id, app) = self.catalog.identify(&w);
                WinCard {
                    hwnd: w.hwnd,
                    title: w.title,
                    app,
                    id,
                    minimized: w.minimized,
                }
            })
            .collect();
        let loaded = self.catalog.is_loaded();
        let tiles = self.app_tiles();
        let Some(a) = &mut self.activities else { return };
        a.open(&self.gpu, &self.pal, &mon, bar_bottom, crate::dockhide::height_in_overview(), wins, tiles, loaded, prev);
        for b in &mut self.bars {
            b.set_active(None);
        }
        if let Some(b) = self.bars.get_mut(mi) {
            b.set_active(Some(Part::Activities));
        }
        self.place_bars();
        self.update_dock();
        self.request_activity_assets();
        self.kick();
    }

    fn app_tiles(&self) -> Vec<AppTile> {
        let mut apps: Vec<AppTile> = self
            .catalog
            .apps
            .iter()
            .map(|a| AppTile {
                id: format!("app:{}", a.parsing),
                name: a.name.clone(),
            })
            .collect();
        apps.sort_by_key(|a| a.name.to_lowercase());
        apps
    }

    /// Asks for the icons and window snapshots the open overview still lacks.
    fn request_activity_assets(&mut self) {
        let Some(a) = &mut self.activities else { return };
        let px = a.icon_px();
        for id in a.icons_to_request() {
            self.loader.request_icon(&id, px);
        }
        for (hwnd, w, h) in a.thumb_wants() {
            self.grabber.request(hwnd, w, h);
        }
    }

    fn refresh_activities_apps(&mut self) {
        if !self.activities.as_ref().is_some_and(|a| a.is_open()) {
            return;
        }
        let tiles = self.app_tiles();
        if let Some(a) = &mut self.activities {
            a.set_apps(&self.gpu, tiles);
        }
        self.request_activity_assets();
    }

    /// The menu of an app in the overview.
    fn app_menu(&mut self, id: String, name: String) {
        let Some(a) = &self.activities else { return };
        let owner = sys::raw(a.surf.hwnd);
        let (x, y) = sys::cursor_pos();
        let pinned = sivix_core::mirage_import::pinned_ids_from_disk().contains(&id);
        let busy = self.dock_restarting;
        win::after(move || {
            let mut items = vec![MenuItem::item(1, "Open")];
            if !busy {
                items.push(MenuItem::item(2, if pinned { "Unpin from Dock" } else { "Pin to Dock" }));
            }
            let choice = sys::popup_menu(owner, &items, x, y, false);
            win::with_shell(|s| match choice {
                Some(1) => {
                    s.close_activities(false);
                    apps::launch(&id);
                }
                Some(2) => {
                    s.dock_restarting = true;
                    let (cfg, msg) = (s.cfg.clone(), sys::raw(s.msg));
                    std::thread::spawn(move || {
                        crate::pin::set_pinned(&cfg, &id, &name, !pinned);
                        win::post(sys::hwnd(msg), WM_DOCK_PINS);
                    });
                }
                _ => {}
            });
        });
    }

    /// Mirage's dock comes and goes with the overview.
    fn update_dock(&mut self) {
        let overview = self.activities.as_ref().is_some_and(|a| a.is_open());
        let Some(d) = &mut self.dock_hide else { return };
        let moving = d.update(overview);
        if !moving {
            d.place(&self.monitors);
        }
        if d.is_shown() && !overview {
            win::set_timer(self.msg, TIMER_DOCK, 100);
        } else {
            win::kill_timer(self.msg, TIMER_DOCK);
        }
        self.kick_if(moving);
    }

    fn close_activities(&mut self, restore_focus: bool) {
        let Some(a) = &mut self.activities else { return };
        if !a.is_open() {
            return;
        }
        let s = a.close(restore_focus);
        for b in &mut self.bars {
            b.set_active(None);
        }
        self.place_bars();
        self.update_dock();
        self.kick_if(s);
        self.kick();
    }

    fn handle_activities(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let (x, y) = win::mouse_xy(lp);
        let mut act = Act::None;
        let mut deactivated = false;
        {
            let a = self.activities.as_mut()?;
            match msg {
                WM_MOUSEACTIVATE => return Some(LRESULT(MA_ACTIVATE as isize)),
                WM_ACTIVATE | WM_REACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => {
                    deactivated = true
                }
                WM_MOUSEMOVE => {
                    a.on_move(&self.gpu, x, y);
                    a.surf.track_leave();
                }
                WM_MOUSELEAVE => a.on_leave(&self.gpu),
                WM_LBUTTONDOWN => a.on_down(x, y),
                WM_LBUTTONUP => act = a.on_up(&self.gpu, x, y),
                WM_RBUTTONUP => act = a.on_right_up(x, y),
                WM_MOUSEWHEEL => {
                    let notches = ((wp.0 >> 16) & 0xffff) as u16 as i16 as f32 / 120.0;
                    a.on_wheel(notches);
                }
                WM_CHAR => a.on_char(&self.gpu, wp.0 as u16),
                WM_KEYDOWN => act = a.on_key(&self.gpu, wp.0 as u16),
                // Alt+F4 must close the overview, not destroy its window.
                WM_CLOSE => act = Act::Close,
                _ => return None,
            }
        }
        match act {
            Act::None => {}
            Act::Close => self.close_activities(true),
            Act::Activate(h) => {
                self.close_activities(false);
                sys::activate(h);
            }
            Act::CloseWindow(h) => {
                sys::close_window(h);
                if let Some(a) = &mut self.activities {
                    a.remove_window(h);
                    a.flush(&self.gpu);
                }
            }
            Act::Launch(id) => {
                self.close_activities(false);
                apps::launch(&id);
            }
            Act::AppMenu(id, name) => self.app_menu(id, name),
        }
        if deactivated && !self.dock_restarting {
            self.close_activities(false);
        }
        self.kick();
        self.commit();
        Some(LRESULT(0))
    }

    // ------------------------------------------------------------------------------
    // Desktop widgets
    // ------------------------------------------------------------------------------

    fn start_widgets(&mut self) {
        win::kill_timer(self.msg, TIMER_WIDGETS);
        self.widgets = None;
        if !self.cfg.widgets.enabled || !self.cfg.widgets.any_on() {
            return;
        }
        let Some(mon) = self
            .monitors
            .iter()
            .find(|m| m.primary)
            .or(self.monitors.first())
            .cloned()
        else {
            return;
        };
        match Widgets::new(&self.gpu, &self.cfg, &mon, self.msg) {
            Ok(w) => {
                self.widgets = Some(w);
                win::set_timer(self.msg, TIMER_WIDGETS, 1000);
                log::line("desktop widgets up");
            }
            Err(e) => log::line(&format!("desktop widgets failed: {e}")),
        }
    }

    fn handle_widgets(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let (x, y) = win::mouse_xy(lp);
        let w = self.widgets.as_mut()?;
        let mut moved = None;
        match msg {
            WM_LBUTTONDOWN => w.on_down(x, y),
            WM_MOUSEMOVE => {
                const MK_LBUTTON: usize = 1;
                // Lost the button (focus stolen mid-drag)? Let go of the widget.
                if wp.0 & MK_LBUTTON == 0 && w.dragging() {
                    moved = Some(w.on_up(x, y));
                } else if w.on_move(x, y) {
                    self.commit();
                }
            }
            WM_LBUTTONUP => moved = Some(w.on_up(x, y)),
            _ => return None,
        }
        // Pick-up and drop are animated: wake the frame clock.
        self.kick();
        match moved {
            Some(widgets::Click::FindCity) => {
                let notify = self.msg;
                win::after(move || widgets::find_city_flow(notify));
            }
            Some(widgets::Click::Moved(id, pos)) => {
                self.cfg.widgets.positions.insert(id.to_string(), pos);
                self.cfg.adopt_settings();
                self.cfg.save();
                self.commit();
            }
            _ => {}
        }
        Some(LRESULT(0))
    }

    // ------------------------------------------------------------------------------
    // Dash
    // ------------------------------------------------------------------------------

    fn handle_dash(&mut self, msg: u32, lp: LPARAM) -> Option<LRESULT> {
        let (x, y) = win::mouse_xy(lp);
        let click = match msg {
            WM_LBUTTONDOWN | WM_LBUTTONUP => Some(Click::Primary),
            WM_MBUTTONDOWN | WM_MBUTTONUP => Some(Click::Middle),
            WM_RBUTTONDOWN | WM_RBUTTONUP => Some(Click::Secondary),
            _ => None,
        };
        let d = self.dash.as_mut()?;
        match msg {
            WM_MOUSEMOVE => {
                let s = d.on_move(&self.gpu, &self.pal, x, y);
                win::kill_timer(self.msg, TIMER_DASH);
                self.kick_if(s);
            }
            WM_MOUSELEAVE => {
                let s = d.on_leave(&self.gpu, &self.pal);
                win::set_timer(self.msg, TIMER_DASH, 400);
                self.kick_if(s);
            }
            WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_RBUTTONDOWN => d.on_down(x, y, click.unwrap()),
            WM_LBUTTONUP | WM_MBUTTONUP | WM_RBUTTONUP => {
                if let Some((i, c)) = d.on_up(x, y, click.unwrap()) {
                    self.dash_click(i, c);
                }
            }
            _ => return None,
        }
        self.commit();
        Some(LRESULT(0))
    }

    fn dash_click(&mut self, i: usize, c: Click) {
        let Some(d) = self.dash.as_mut() else { return };
        let it = &d.items[i];
        let id = it.id.clone();
        if id == SHOW_APPS {
            // M2: App Grid. Until then, the Start menu lists every app.
            sys::send_chord(&[sys::VK_WIN]);
            return;
        }
        let windows = it.windows.clone();
        let favorite = it.favorite;
        match c {
            Click::Primary if !windows.is_empty() => {
                let fg = sys::foreground();
                if windows.iter().any(|w| w.hwnd == fg && !w.minimized) {
                    sys::minimize(fg);
                } else {
                    let w = windows.iter().find(|w| !w.minimized).unwrap_or(&windows[0]);
                    sys::activate(w.hwnd);
                }
            }
            Click::Primary | Click::Middle => {
                apps::launch(&id);
                let s = d.pulse(i);
                self.kick_if(s);
            }
            Click::Secondary => {
                let owner = sys::raw(d.surf.hwnd);
                let (x, y) = d.item_anchor(i);
                let running = !windows.is_empty();
                win::after(move || {
                    let mut items = vec![MenuItem::item(1, "New Window")];
                    items.push(MenuItem::item(
                        2,
                        if favorite {
                            "Remove from Favorites"
                        } else {
                            "Pin to Dash"
                        },
                    ));
                    if running {
                        items.push(MenuItem::Separator);
                        items.push(MenuItem::item(
                            3,
                            if windows.len() > 1 {
                                "Quit All Windows"
                            } else {
                                "Quit"
                            },
                        ));
                    }
                    let choice = sys::popup_menu(owner, &items, x, y, true);
                    win::with_shell(|s| match choice {
                        Some(1) => {
                            apps::launch(&id);
                            if let Some(d) = s.dash.as_mut() {
                                if let Some(i) = d.items.iter().position(|it| it.id == id) {
                                    let st = d.pulse(i);
                                    s.kick_if(st);
                                }
                            }
                        }
                        Some(2) => s.toggle_favorite(&id),
                        Some(3) => windows.iter().for_each(|w| sys::close_window(w.hwnd)),
                        _ => {}
                    });
                });
            }
        }
    }

    fn toggle_favorite(&mut self, id: &str) {
        let favs = &mut self.cfg.dash.favorites;
        if let Some(p) = favs.iter().position(|f| f == id) {
            favs.remove(p);
        } else {
            favs.push(id.to_string());
        }
        self.cfg.adopt_settings();
        self.cfg.save();
        self.refresh_dash_items();
        self.commit();
    }

    fn refresh_dash_items(&mut self) {
        // Until Start's app list is loaded (a fraction of a second after start) windows
        // can't be matched to apps, so the Dash would churn; wait for it.
        if self.dash.is_none() || !self.catalog.is_loaded() {
            return;
        }
        let running = apps::running(&self.catalog);
        let mut used = vec![false; running.len()];
        let mut list = Vec::new();
        for fav in &self.cfg.dash.favorites {
            let exe = self.catalog.exe_for(fav);
            let mut wins = Vec::new();
            for (k, (rid, _, ws)) in running.iter().enumerate() {
                let exe_match = exe
                    .as_deref()
                    .is_some_and(|e| ws.iter().any(|w| w.exe == e));
                if rid == fav || exe_match {
                    wins.extend(ws.iter().cloned());
                    used[k] = true;
                }
            }
            list.push((fav.clone(), self.catalog.name_for(fav), true, wins));
        }
        for (k, (rid, name, ws)) in running.into_iter().enumerate() {
            if !used[k] {
                list.push((rid, name, false, ws));
            }
        }
        let d = self.dash.as_mut().unwrap();
        let s = d.set_items(&self.gpu, &self.pal, list);
        let px = d.icon_px();
        for it in &mut d.items {
            if !it.icon_requested && it.id != SHOW_APPS {
                it.icon_requested = true;
                self.loader.request_icon(&it.id, px);
            }
        }
        self.kick_if(s);
        self.update_dash_visibility();
    }

    fn foreground_overlaps(&self, r: [i32; 4]) -> bool {
        let fg = sys::foreground();
        if fg == 0 || sys::window_pid(fg) == sys::own_pid() || sys::is_desktop_or_minimized(fg) {
            return false;
        }
        let mut wr = RECT::default();
        let ok = unsafe {
            DwmGetWindowAttribute(
                sys::hwnd(fg),
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut wr as *mut RECT as *mut _,
                std::mem::size_of::<RECT>() as u32,
            )
        }
        .is_ok();
        if !ok {
            return false;
        }
        wr.left < r[2] && wr.right > r[0] && wr.top < r[3] && wr.bottom > r[1]
    }

    fn update_dash_visibility(&mut self) {
        let Some(d) = self.dash.as_ref() else { return };
        let fs = self.covers.contains(&(d.monitor.handle, Cover::Fullscreen));
        let want = !fs
            && !self.linux_mode
            && match self.cfg.dash.mode {
                DashMode::Always => true,
                DashMode::OverviewOnly => false,
                DashMode::Intellihide => {
                    d.pointer_inside
                        || d.revealed_by_edge
                        || !self.foreground_overlaps(d.target_rect_screen())
                }
            };
        let s = self.dash.as_mut().unwrap().set_shown(want);
        self.kick_if(s);
    }

    // ------------------------------------------------------------------------------
    // Events from other threads / Windows
    // ------------------------------------------------------------------------------

    fn on_services(&mut self) {
        let new = self.services.snapshot();
        let theme_changed = new.dark != self.state.dark;
        self.state = new;
        if theme_changed && self.cfg.appearance.style == StyleMode::FollowSystem {
            self.restyle();
        }
        let key = topbar::status_icons(&self.state);
        if key != self.status_key {
            self.status_key = key;
            for b in &mut self.bars {
                b.draw_status(&self.gpu, &self.pal, &self.state);
            }
        }
        if self.qs.pop.is_open() {
            if self.qs.needs_relayout(&self.state) {
                if let Some((Pop::Quick, bar)) = self.open_pop {
                    let mon = self.bars[bar].monitor.clone();
                    let bottom = self.bar_bottom(bar);
                    let anchor = self.qs_anchor(bar);
                    self.qs
                        .layout(&self.gpu, &self.pal, &self.state, &mon, bottom, anchor);
                }
            } else {
                let s = self.qs.update(&self.gpu, &self.pal, &self.state, false);
                self.qs.redraw_battery(&self.gpu, &self.pal, &self.state);
                self.kick_if(s);
            }
        } else {
            self.qs_dirty = true;
        }
        self.commit();
    }

    fn on_apps(&mut self, kind: usize) {
        match kind {
            APPS_CATALOG => {
                let apps = self
                    .loader
                    .catalog
                    .lock()
                    .unwrap()
                    .take()
                    .unwrap_or_default();
                self.catalog = Catalog::new(apps);
                self.seed_favorites();
                self.refresh_dash_items();
                self.refresh_activities_apps();
            }
            APPS_ICON => {
                let icons: Vec<_> = std::mem::take(&mut *self.loader.icons.lock().unwrap());
                if let Some(d) = &mut self.dash {
                    for px in &icons {
                        d.set_icon(&self.gpu, &self.pal, px);
                    }
                }
                if let Some(a) = &mut self.activities {
                    for px in &icons {
                        a.set_icon(px);
                    }
                    a.flush(&self.gpu);
                }
            }
            APPS_THUMB => {
                let thumbs = std::mem::take(&mut *self.grabber.done.lock().unwrap());
                if let Some(a) = &mut self.activities {
                    for t in thumbs {
                        a.set_thumb(t);
                    }
                    a.flush(&self.gpu);
                }
            }
            _ => {}
        }
        self.commit();
    }

    fn seed_favorites(&mut self) {
        if self.cfg.dash.favorites_seeded || !self.catalog.is_loaded() {
            return;
        }
        let mut favs = sivix_core::mirage_import::pinned_ids_from_disk();
        if favs.is_empty() {
            for name in [
                "File Explorer",
                "Microsoft Edge",
                "Firefox",
                "Google Chrome",
                "Terminal",
                "Settings",
                "Microsoft Store",
            ] {
                if let Some(id) = self.catalog.find_by_name(name) {
                    favs.push(id);
                }
            }
        }
        self.cfg.dash.favorites = favs;
        self.cfg.dash.favorites_seeded = true;
        self.cfg.adopt_settings();
        self.cfg.save();
    }

    fn on_winevent(&mut self, kind: usize, hwnd: isize) {
        match kind {
            winevents::KIND_WINDOWS => win::set_timer(self.msg, TIMER_WINDOWS, 60),
            winevents::KIND_FOREGROUND => {
                self.hooks.watch_location_of(hwnd);
                if let Some(w) = &self.widgets {
                    w.restack();
                }
                self.update_fullscreen();
                self.update_dock();
                self.update_dash_visibility();
                win::set_timer(self.msg, TIMER_WINDOWS, 60);
            }
            winevents::KIND_GEOMETRY => {
                if let Some(d) = self.dragfx.as_mut().filter(|d| d.active()) {
                    // Mid-drag: just follow the window; the rest waits for the drop.
                    if d.moved(hwnd) {
                        self.commit();
                    }
                    return;
                }
                self.update_fullscreen();
                self.update_dash_visibility();
            }
            winevents::KIND_MOVE_START => self.start_drag_fx(hwnd),
            winevents::KIND_MOVE_END => {
                if let Some(d) = &mut self.dragfx {
                    d.end();
                }
                self.update_fullscreen();
                self.update_dash_visibility();
            }
            _ => {}
        }
        self.commit();
    }

    /// An app window is being dragged: start the animation chosen in setup. The choice
    /// is read from disk each time so a change made in Settings applies at once.
    fn start_drag_fx(&mut self, hwnd: isize) {
        let fx = Config::load().drag_fx;
        if fx == sivix_core::drag_fx::DragFx::Off {
            return;
        }
        let color = self.pal.accent;
        let ctl = self.dragfx.get_or_insert_with(crate::dragfx::DragFxCtl::new);
        if ctl.begin(&self.gpu, hwnd, fx, color, &self.monitors) {
            // Animated on the frame clock, at the monitor's refresh rate.
            self.kick();
        }
    }

    /// The monitors apps have taken over, and those windows for the log.
    fn find_covers(&self) -> (Vec<(isize, Cover)>, Vec<isize>) {
        let mut all = sys::covering_windows();
        all.retain(|c| c.1 == Cover::Fullscreen || self.cfg.layout.hide_for_maximized);
        all.sort_unstable_by_key(|c| c.0);
        (all.iter().map(|c| (c.0, c.1)).collect(), all.iter().map(|c| c.2).collect())
    }

    fn update_fullscreen(&mut self) {
        let (covers, windows) = self.find_covers();
        if covers == self.covers && self.linux_mode == self.linux_mode_applied {
            return;
        }
        if covers.is_empty() {
            log::line("no fullscreen app, top bar back");
        }
        for (c, h) in covers.iter().zip(windows).filter(|(c, _)| !self.covers.contains(c)) {
            log::line(&format!("{:?} app, hiding top bar: {}", c.1, sys::describe_window(h)));
        }
        self.covers = covers;
        self.linux_mode_applied = self.linux_mode;
        self.watch_top_edge();
        self.place_bars();
        self.update_dash_visibility();
    }

    fn cover_on(&self, monitor: isize) -> Option<Cover> {
        self.covers.iter().find(|c| c.0 == monitor).map(|c| c.1)
    }

    fn bar_hidden(&self, b: &TopBar) -> bool {
        // The overview is drawn to have the bar above it.
        let overview = self.activities.as_ref().is_some_and(|a| a.is_open());
        self.linux_mode || (self.cover_on(b.monitor.handle).is_some() && !b.revealed && !overview)
    }

    /// Shows or hides each bar, where that changed.
    fn place_bars(&mut self) {
        for i in 0..self.bars.len() {
            let hide = self.bar_hidden(&self.bars[i]);
            let b = &mut self.bars[i];
            if hide != b.fullscreen_hidden {
                b.fullscreen_hidden = hide;
                if hide {
                    b.surf.hide();
                } else {
                    b.surf.show(false);
                }
            }
        }
    }

    /// The pointer only calls the bar back over a maximized app, never over a game or a video.
    fn watch_top_edge(&mut self) {
        for i in 0..self.bars.len() {
            if self.cover_on(self.bars[i].monitor.handle) != Some(Cover::Maximized) {
                self.bars[i].reveal = Default::default();
                self.bars[i].revealed = false;
            }
        }
        if !self.linux_mode && self.covers.iter().any(|c| c.1 == Cover::Maximized) {
            win::set_timer(self.msg, TIMER_EDGE, 100);
        } else {
            win::kill_timer(self.msg, TIMER_EDGE);
        }
    }

    fn check_top_edge(&mut self) {
        let (now, (x, y), pressed) = (now_seconds(), sys::cursor_pos(), sys::mouse_pressed());
        for i in 0..self.bars.len() {
            if self.cover_on(self.bars[i].monitor.handle) != Some(Cover::Maximized) {
                continue;
            }
            let menu = self.open_pop.is_some_and(|(_, bar)| bar == i);
            let b = &mut self.bars[i];
            let m = b.monitor.rect;
            let inside = x >= m[0] && x < m[2] && y >= m[1];
            b.revealed = b.reveal.update(now, inside && y <= m[1], inside && y < m[1] + b.surf.h() + 4, menu, pressed);
        }
        self.place_bars();
    }

    fn on_timer(&mut self, id: usize) {
        match id {
            TIMER_CLOCK => self.tick_clock(),
            TIMER_FULLSCREEN => {
                self.update_fullscreen();
                self.update_dock();
                self.update_linux_pill();
            }
            TIMER_EDGE => self.check_top_edge(),
            TIMER_DOCK => self.update_dock(),
            TIMER_LINUXBAR => crate::linux::hide_connection_bar(),
            TIMER_DRAGFX => {
                let live = self.dragfx.as_mut().is_some_and(|d| d.tick(&self.gpu));
                if !live {
                    win::kill_timer(self.msg, TIMER_DRAGFX);
                }
                self.commit();
            }
            TIMER_WINDOWS => {
                win::kill_timer(self.msg, TIMER_WINDOWS);
                self.refresh_dash_items();
                self.update_dock();
            }
            TIMER_DISPLAY => {
                win::kill_timer(self.msg, TIMER_DISPLAY);
                self.rebuild_surfaces();
            }
            TIMER_CORNER => {
                win::kill_timer(self.msg, TIMER_CORNER);
                // Only if the pointer is still pushed into the corner after the pause.
                let (cx, cy) = sys::cursor_pos();
                let in_corner = self
                    .monitors
                    .iter()
                    .any(|m| m.primary && cx <= m.rect[0] + 2 && cy <= m.rect[1] + 2);
                if in_corner && self.activities.as_ref().is_none_or(|a| !a.is_open()) {
                    self.open_activities();
                }
            }
            TIMER_WIDGETS => {
                if let Some(w) = &mut self.widgets {
                    w.tick(&self.gpu);
                }
            }
            TIMER_DASH => {
                win::kill_timer(self.msg, TIMER_DASH);
                if let Some(d) = &mut self.dash {
                    if !d.pointer_inside {
                        d.revealed_by_edge = false;
                    }
                }
                self.update_dash_visibility();
            }
            TIMER_OVERLAY => {
                let animating = self.clock.is_active();
                if let Some(o) = &mut self.overlay {
                    o.draw(&self.gpu, &self.stats, &self.monitors, animating);
                }
            }
            _ => {}
        }
        self.commit();
    }

    fn schedule_clock(&mut self) {
        let secs = self.cfg.appearance.clock_show_seconds;
        win::set_timer(self.msg, TIMER_CLOCK, locale::ms_until_next(secs) + 20);
    }

    fn tick_clock(&mut self) {
        let text = locale::panel_clock(
            self.cfg.appearance.clock_show_weekday,
            self.cfg.appearance.clock_show_seconds,
        );
        for b in &mut self.bars {
            if b.clock_text() != text {
                b.draw_clock(&self.gpu, &self.pal, &text);
            }
        }
        self.schedule_clock();
    }

    fn toggle_overlay(&mut self) {
        if self.overlay.take().is_some() {
            win::kill_timer(self.msg, TIMER_OVERLAY);
        } else if let Some(m) = self.monitors.first() {
            let bar_h = topbar::height_px(m.scale);
            if let Ok(mut o) = Overlay::new(&self.gpu, m, bar_h) {
                o.draw(&self.gpu, &self.stats, &self.monitors, false);
                self.overlay = Some(o);
                self.stats.reset();
                win::set_timer(self.msg, TIMER_OVERLAY, 250);
            }
        }
        self.commit();
    }

    fn restyle(&mut self) {
        self.pal = palette_for(&self.cfg, self.state.dark);
        sys::set_menu_theme(self.pal.dark);
        let clock = locale::panel_clock(
            self.cfg.appearance.clock_show_weekday,
            self.cfg.appearance.clock_show_seconds,
        );
        for b in &mut self.bars {
            b.draw_all(&self.gpu, &self.pal, &self.state, &clock);
        }
        if let Some(d) = &mut self.dash {
            d.draw_chrome(&self.gpu, &self.pal);
        }
        self.close_popovers();
        self.qs_dirty = true;
    }

    /// Monitors were added/removed/rearranged or DPI changed: rebuild bars and Dash.
    fn rebuild_surfaces(&mut self) {
        self.close_popovers();
        // Its window is sized for the old display layout; it is made again when needed.
        self.activities = None;
        self.widgets = None;
        for b in self.bars.drain(..) {
            taskbar::appbar_remove(sys::raw(b.surf.hwnd));
        }
        self.monitors = monitors::all();
        self.stats
            .set_refresh(monitors::max_refresh_hz(&self.monitors));
        if self.cfg.layout.top_bar {
            for m in &self.monitors {
                if let Ok(b) = TopBar::new(&self.gpu, m.clone()) {
                    self.bars.push(b);
                }
            }
        }
        if self.owns_taskbar {
            taskbar::rehide();
        }
        self.show_bars();
        if self.dash.is_some() {
            self.dash = self.monitors.first().and_then(|m| {
                Dash::new(&self.gpu, &self.pal, m.clone(), self.cfg.dash.icon_size).ok()
            });
            if let Some(d) = &mut self.dash {
                d.set_items(&self.gpu, &self.pal, Vec::new());
                d.first_layout();
                d.surf.show(false);
            }
            self.refresh_dash_items();
        }
        self.start_widgets();
        self.update_dock();
        self.linux_pill = None;
        self.ensure_linux_pill();
        if self.overlay.is_some() {
            self.overlay = None;
            self.toggle_overlay();
        }
        self.commit();
        log::line(&format!(
            "display change: rebuilt for {} monitor(s)",
            self.monitors.len()
        ));
    }

    pub fn quit(&mut self, code: i32) {
        if self.owns_taskbar && code == EXIT_CLEAN {
            taskbar::restore(&mut self.cfg);
        }
        if self.dock_hide.take().is_some() && code == EXIT_CLEAN {
            sivix_platform::mirage::show_dock();
        }
        self.close_popovers();
        self.activities = None;
        self.widgets = None;
        self.super_hook = None;
        self.overlay = None;
        unsafe { PostQuitMessage(code) };
    }
}
