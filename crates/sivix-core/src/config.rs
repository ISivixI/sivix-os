//! %APPDATA%\SivixOS\config.json. Every field has a default so old files keep loading,
//! and saves are atomic (write to a temp file, then rename) so a crash mid-save can't
//! leave a half-written config behind.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const CONFIG_VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum StyleMode {
    /// Light/dark follows Windows' "app mode" setting (GNOME's default behaviour).
    #[default]
    FollowSystem,
    Light,
    Dark,
}

/// libadwaita's accent colours (GNOME 47+), by name so the palette can evolve.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Accent {
    #[default]
    Blue,
    Teal,
    Green,
    Yellow,
    Orange,
    Red,
    Pink,
    Purple,
    Slate,
    /// Use the Windows accent colour.
    System,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Appearance {
    pub style: StyleMode,
    pub accent: Accent,
    /// Extra UI scale on top of the monitor's DPI scale.
    pub ui_scale: f32,
    pub clock_show_weekday: bool,
    pub clock_show_seconds: bool,
    /// Sivix OS wallpaper in use (design id), if one was chosen in setup.
    pub wallpaper: Option<String>,
    /// What each monitor showed before Sivix OS set its wallpaper: (monitor id, file).
    /// Restored by `--restore` / Undo.
    pub previous_wallpapers: Vec<(String, String)>,
    /// JPEGImportQuality before Sivix OS raised it (inner None = the value didn't exist).
    pub previous_jpeg_quality: Option<Option<u32>>,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            style: StyleMode::FollowSystem,
            accent: Accent::Blue,
            ui_scale: 1.0,
            clock_show_weekday: false,
            clock_show_seconds: false,
            wallpaper: None,
            previous_wallpapers: Vec::new(),
            previous_jpeg_quality: None,
        }
    }
}

/// When the Dash is on screen.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum DashMode {
    /// Like GNOME's Dash-to-Dock "intellihide": shown unless a window overlaps it,
    /// revealed by pushing the pointer against the bottom edge. Default until M2 ships
    /// the Activities Overview (stock GNOME only shows the Dash there).
    #[default]
    Intellihide,
    /// Always shown.
    Always,
    /// Stock GNOME: only inside the Activities Overview (M2).
    OverviewOnly,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct DashCfg {
    pub mode: DashMode,
    /// Logical px (GNOME's dash uses 48–64 depending on screen size).
    pub icon_size: f32,
    /// App ids in Mirage's scheme: "app:<AppsFolder parsing name>" or "path:<file>".
    pub favorites: Vec<String>,
    /// Favourites have been seeded (from Mirage or defaults) once.
    pub favorites_seeded: bool,
}

impl Default for DashCfg {
    fn default() -> Self {
        Self {
            mode: DashMode::Intellihide,
            icon_size: 48.0,
            favorites: Vec::new(),
            favorites_seeded: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct TaskbarCfg {
    /// Taskbar auto-hide state from the early preview builds, which hid the taskbar
    /// themselves. Mirage is the taskbar now, but a leftover value is still honoured so
    /// the next start can put that taskbar back. `None` = nothing to undo.
    pub original_autohide: Option<bool>,
}

/// Which pieces of Windows Sivix OS replaces (the setup's "Layout" page).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct LayoutCfg {
    pub top_bar: bool,
    pub dash: bool,
    /// M2: Activities Overview, Super-tap, hot corner.
    pub overview: bool,
    pub hot_corner: bool,
    /// Hide the top bar for maximized apps, not only for full-screen ones.
    pub hide_for_maximized: bool,
    /// Mirage's dock shows only while the Activities overview is open, like GNOME's dash.
    pub dock_in_overview_only: bool,
}

impl Default for LayoutCfg {
    fn default() -> Self {
        Self {
            top_bar: true,
            dash: true,
            overview: true,
            hot_corner: true,
            hide_for_maximized: true,
            dock_in_overview_only: true,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct DebugCfg {
    /// Frame-time overlay (also toggled with Ctrl+Alt+Shift+F12).
    pub frame_overlay: bool,
}

/// Things that rely on undocumented Windows internals. All off by default.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Experimental {
    /// Toggle Night Light by editing its undocumented CloudStore registry blob.
    /// Off = the Night Light pill opens ms-settings:nightlight instead.
    pub night_light_registry_toggle: bool,
    /// Use powrprof's undocumented PowerSetActiveOverlayScheme for Power Mode (what the
    /// Windows 11 Settings slider uses). Off = classic, documented power plans.
    pub power_overlay_scheme: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub setup_done: bool,
    pub appearance: Appearance,
    pub layout: LayoutCfg,
    pub taskbar: TaskbarCfg,
    pub dash: DashCfg,
    pub debug: DebugCfg,
    pub experimental: Experimental,
    pub widgets: crate::widgets::WidgetsCfg,
    /// What is drawn around an app window while it is dragged (setup / Settings).
    pub drag_fx: crate::drag_fx::DragFx,
    /// Mirage's "hide the dock" options have been switched off once for this install.
    pub dock_visible_applied: bool,
    /// Sivix OS turned off Mirage's reserved screen space because the dock is hidden.
    pub dock_space_released: bool,
    /// Linux (WSL2) is paused from the top bar's Linux menu: nothing starts it until asked.
    pub linux_paused: bool,
    /// Run the Linux desktop nested in WSLg (GPU-composited) instead of Remote Desktop.
    pub linux_wslg: bool,
    /// Use the Linux that runs inside Windows (WSL2) for the top bar's Linux menu. Off by
    /// default: Linux on its own partition, switched to by hibernating Windows, is the
    /// normal way. Set when the WSL2 install finishes, or chosen in Settings → Linux.
    pub linux_wsl: bool,
    /// The distro picked in setup (`ubuntu`, `mint`…), until the install has been offered.
    /// Empty when there is nothing to offer.
    pub linux_distro: String,
    /// Native Linux writes nothing to the firmware or the disks: every step is logged as
    /// if it had run. On until the feature is finished.
    pub dualboot_dry_run: bool,
    /// The last elevated check found a first-boot receipt and matching EFI entry.
    /// This cached UI status is never sufficient authorization to switch.
    pub linux_installed: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            setup_done: false,
            appearance: Appearance::default(),
            layout: LayoutCfg::default(),
            taskbar: TaskbarCfg::default(),
            dash: DashCfg::default(),
            debug: DebugCfg::default(),
            widgets: crate::widgets::WidgetsCfg::default(),
            drag_fx: crate::drag_fx::DragFx::default(),
            dock_visible_applied: false,
            dock_space_released: false,
            linux_paused: false,
            linux_wslg: false,
            linux_wsl: false,
            linux_distro: String::new(),
            dualboot_dry_run: true,
            linux_installed: false,
            experimental: Experimental {
                night_light_registry_toggle: false,
                power_overlay_scheme: true,
            },
        }
    }
}

pub fn config_path() -> PathBuf {
    crate::config_dir().join("config.json")
}

impl Config {
    /// Takes over the drag animation chosen in Settings while this copy was in memory, so a
    /// later save from the running shell doesn't put the old one back.
    pub fn adopt_settings(&mut self) {
        let on_disk = Self::load();
        self.drag_fx = on_disk.drag_fx;
    }

    pub fn load() -> Self {
        let path = config_path();
        // One-time move from the "Adwin" preview builds. This matters: that config may
        // hold the taskbar's original auto-hide state, which is needed to restore it.
        let legacy = crate::legacy_config_dir().join("config.json");
        if !path.exists() && legacy.exists() {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if std::fs::copy(&legacy, &path).is_ok() {
                let _ = std::fs::rename(&legacy, legacy.with_extension("json.migrated"));
            }
        }
        Self::load_from(&path)
    }

    pub fn load_from(path: &std::path::Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                crate::log::line(&format!("config.json unreadable ({e}); using defaults"));
                // Keep the broken file for inspection instead of overwriting it silently.
                let _ = std::fs::copy(path, path.with_extension("json.bad"));
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) {
        let _ = self.save_to(&config_path());
    }

    pub fn save_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_or_partial_files_load_with_defaults() {
        // Older files carried a taskbar "provider"; it is ignored now (Mirage is the only one).
        let c: Config = serde_json::from_str(r#"{"taskbar":{"provider":"adwin"}}"#).unwrap();
        assert_eq!(c.taskbar.original_autohide, None);
        assert_eq!(c.dash.icon_size, 48.0);
        assert!(c.layout.top_bar);
    }

    #[test]
    fn save_is_atomic_and_round_trips() {
        let dir = std::env::temp_dir().join(format!("sivix-cfg-{}", std::process::id()));
        let path = dir.join("config.json");
        let mut c = Config::default();
        c.taskbar.original_autohide = Some(true);
        c.dash
            .favorites
            .push("app:Microsoft.Windows.Explorer".into());
        c.save_to(&path).unwrap();
        assert!(!path.with_extension("json.tmp").exists());
        assert_eq!(Config::load_from(&path), c);
        let _ = std::fs::remove_dir_all(dir);
    }
}
