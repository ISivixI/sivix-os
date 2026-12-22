//! Shows Mirage's dock only while the Activities overview is open, like GNOME's dash.
//!
//! Mirage doesn't take orders from outside, so its dock window is moved past the screen edge
//! and back (see `sivix_core::dock_hide`). Launchpad and the dock's own menus live in that
//! same window, so it also stays while one of those is up.

use sivix_core::config::Config;
use sivix_core::dock_hide::{bottom_height, dock_edge, offset, with_reserved_space, Edge};
use sivix_core::{log, mirage_config_path, mirage_exe_path};
use sivix_platform::mirage;
use sivix_platform::monitors::MonitorInfo;

/// Seconds the dock takes to slide in or out.
const SLIDE_TIME: f32 = 0.2;

#[derive(Default)]
pub struct DockHide {
    shown: f32,
    target: bool,
    edge: Edge,
}

impl DockHide {
    /// Decides whether the dock belongs on screen. Returns true if it has to move there.
    pub fn update(&mut self, overview: bool) -> bool {
        let using = mirage::dock_window().is_some_and(mirage::dock_in_use);
        let target = overview || using;
        if target != self.target {
            self.target = target;
            self.edge = dock_edge(&std::fs::read_to_string(mirage_config_path()).unwrap_or_default());
        }
        if using {
            // Launchpad fills the screen: no sliding in underneath it.
            self.shown = 1.0;
        }
        self.moving()
    }

    pub fn moving(&self) -> bool {
        self.shown != if self.target { 1.0 } else { 0.0 }
    }

    pub fn is_shown(&self) -> bool {
        self.target
    }

    pub fn step(&mut self, dt: f32) -> bool {
        let d = dt / SLIDE_TIME;
        self.shown = if self.target { (self.shown + d).min(1.0) } else { (self.shown - d).max(0.0) };
        self.moving()
    }

    /// Puts the window where it belongs. Does nothing if it is there already, so it also
    /// catches a Mirage that has just started or has moved its window back.
    pub fn place(&self, monitors: &[MonitorInfo]) {
        let Some(home) = monitors.iter().find(|m| m.primary) else { return };
        let all: Vec<[i32; 4]> = monitors.iter().map(|m| m.rect).collect();
        mirage::move_dock(home.rect, offset(self.edge, home.rect, &all, home.scale, self.shown));
    }
}

/// Unscaled pixels the overview keeps free at the bottom for the dock.
pub fn height_in_overview() -> f32 {
    if mirage::dock_window().is_none() {
        return 0.0;
    }
    bottom_height(&std::fs::read_to_string(mirage_config_path()).unwrap_or_default())
}

/// The dock only shows in the overview, so it needs an overview to show in.
pub fn wanted(cfg: &Config) -> bool {
    cfg.layout.overview && cfg.layout.dock_in_overview_only
}

/// A hidden dock mustn't keep an empty strip free under maximized apps. Mirage only reads its
/// settings as it starts, so it is closed first; the normal launch follows. What Sivix OS
/// turned off is turned back on when the dock is always shown again.
pub fn apply_reserved_space(cfg: &mut Config, hide: bool) {
    if hide == cfg.dock_space_released {
        return;
    }
    let path = mirage_config_path();
    let read = || std::fs::read_to_string(&path).unwrap_or_else(|_| "{}".into());
    if with_reserved_space(&read(), !hide).is_some() {
        if mirage::is_running() && !mirage::close_and_restore(&mirage_exe_path()) {
            log::line("dock: Mirage wouldn't close; its reserved space stays as it is for now");
            return;
        }
        // Mirage may have saved on its way out.
        if let Some(text) = with_reserved_space(&read(), !hide) {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let tmp = path.with_extension("json.tmp");
            if let Err(e) = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &path)) {
                let _ = std::fs::remove_file(&tmp);
                log::line(&format!("dock: couldn't change Mirage's reserved space: {e}"));
                return;
            }
        }
    } else if hide {
        // Already off by the user's own choice: nothing of ours to undo later.
        return;
    }
    cfg.dock_space_released = hide;
    cfg.save();
    log::line(if hide {
        "dock: only shown in the Activities overview; its screen space is free for apps"
    } else {
        "dock: always shown; its screen space is reserved again"
    });
}
