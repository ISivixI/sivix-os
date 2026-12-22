//! Shared, platform-independent pieces of Sivix OS: the product name, where files live,
//! the config file, a tiny log, and the decision logic for taskbar ownership and the
//! watchdog. Nothing here calls Windows, so all of it is unit-tested on any host.

pub mod overview;
pub mod calendar;
pub mod config;
pub mod cover;
pub mod dock_hide;
pub mod frame_stats;
pub mod log;
pub mod drag_fx;
pub mod drag_shape;
pub mod update;
pub mod files_pin;
pub mod settings_pin;
pub mod mirage_import;
pub mod policy;
pub mod widgets;

use std::path::PathBuf;

/// The working name. Renaming the product is this constant plus the crate prefixes.
pub const APP_NAME: &str = "Sivix OS";
/// Folder name under %APPDATA% / %LOCALAPPDATA% (no space, for scripts and paths).
pub const DIR_NAME: &str = "SivixOS";
/// Folder used by the earlier "Adwin" preview builds; its config is migrated once.
pub const LEGACY_DIR_NAME: &str = "Adwin";

/// Window class / mutex prefix, so other processes (Mirage, the uninstaller) can find us.
pub const SHELL_MUTEX: &str = "Local\\SivixOSShell";
pub const SHELL_MSG_WINDOW: &str = "SivixShellMessageWindow";

/// Exit code the shell uses for "quit on purpose": the watchdog must not restart it.
pub const EXIT_CLEAN: i32 = 0;
/// Exit code for "another shell is already running": nothing to restore or restart.
pub const EXIT_ALREADY_RUNNING: i32 = 3;
/// Exit code for "restart me" (e.g. after the user changed the taskbar provider).
pub const EXIT_RESTART: i32 = 75;

fn env_dir(var: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

/// %APPDATA%\SivixOS — config.json and the debloat journal (roams with the profile).
pub fn config_dir() -> PathBuf {
    env_dir("APPDATA").join(DIR_NAME)
}

/// %APPDATA%\Adwin — where the preview builds kept config.json.
pub fn legacy_config_dir() -> PathBuf {
    env_dir("APPDATA").join(LEGACY_DIR_NAME)
}

/// %LOCALAPPDATA%\SivixOS — caches, log, and the bundled Mirage copy.
pub fn local_dir() -> PathBuf {
    env_dir("LOCALAPPDATA").join(DIR_NAME)
}

/// Where the installer puts the optional Mirage taskbar customizer.
pub fn mirage_exe_path() -> PathBuf {
    local_dir().join("mirage").join("mirage.exe")
}

/// Where the bundled Sivix Files app is unpacked.
pub fn files_exe_path() -> PathBuf {
    local_dir().join("SivixFiles.exe")
}

/// Where the bundled Sivix Storage app is unpacked.
pub fn storage_exe_path() -> PathBuf {
    local_dir().join("SivixStorage.exe")
}

/// Written once Sivix Files is in Mirage's dock, so a user who later changes the dock isn't
/// overruled on every start. (The second one: the new Sivix Files of 1.0 is pinned again.)
pub fn files_pin_marker() -> PathBuf {
    local_dir().join("files-pinned-2")
}

/// Mirage's own config (read to import dock favourites; edited once, while Mirage isn't
/// running, to swap File Explorer for Sivix Files).
pub fn mirage_config_path() -> PathBuf {
    env_dir("APPDATA").join("Mirage").join("config.json")
}

/// Where the Sivix OS shell writes its own path at start-up, so apps launched separately
/// (Sivix Settings) can run `SivixOS.exe --setup` or `--restore`.
pub fn shell_exe_file() -> PathBuf {
    local_dir().join("shell-exe")
}

/// Where the bundled Sivix Settings app is unpacked.
pub fn settings_exe_path() -> PathBuf {
    local_dir().join("SivixSettings.exe")
}

/// Written once Sivix Settings has taken Windows Settings' place in Mirage's dock.
pub fn settings_pin_marker() -> PathBuf {
    local_dir().join("settings-pinned")
}
