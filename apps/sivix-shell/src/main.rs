//! SivixOS.exe
//!
//! * no arguments  — start the watchdog, which runs and supervises `--shell`
//! * `--shell`      — the shell itself (top bars, Quick Settings, calendar, Dash)
//! * `--no-watchdog`— the shell without supervision (debugging)
//! * `--restore`    — stop the shell, put the Windows taskbar back, stop Mirage and
//!   have it restore too (used by the uninstaller and "Undo everything")
//! * `--quit`       — ask a running shell to quit cleanly
//! * `--setup`      — show the setup again (restarts a running shell with the result)
//! * `--widgets <what>`, `--widgets-city` — change the desktop widgets (used by Settings)
//! * `--debloat-undo` — put back what the speed-and-cleanup step changed (asks first)
//! * `--debloat-apply-admin <preset> <ssd>`, `--debloat-undo-admin` — the elevated halves,
//!   started by the code above through a UAC prompt; not meant to be run by hand

#![windows_subsystem = "windows"]
#![allow(clippy::too_many_arguments)]

mod activities;
mod apps;
mod bundled;
mod calendar;
mod carousel;
mod dash;
mod grab;
mod kbhook;
mod overlay;
mod pin;
mod popover;
mod quicksettings;
mod services;
mod setup;
mod speed;
mod shell;
mod topbar;
mod ui;
mod watchdog;
mod widgets;
mod widgets_paint;
mod win;

use sivix_core::config::Config;
use sivix_core::{log, policy, EXIT_ALREADY_RUNNING, EXIT_CLEAN};
use sivix_platform::{mirage, process, shell as winshell, sys, taskbar};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, TranslateMessage, MSG,
};

/// SHA-256 of the mirage.exe shipped with this build (from dist/mirage.sha256).
pub const MIRAGE_SHA256: Option<&str> = option_env!("ADWIN_MIRAGE_SHA256");

/// Sivix Settings runs `SivixOS.exe --setup` / `--restore`; it finds us through this file.
fn remember_own_path() {
    if let Ok(exe) = std::env::current_exe() {
        let file = sivix_core::shell_exe_file();
        if let Some(d) = file.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(file, exe.to_string_lossy().as_bytes());
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    let after = |flag: &str| {
        args.iter()
            .position(|x| x == flag)
            .map(|i| args[i + 1..].to_vec())
            .unwrap_or_default()
    };
    let code = if has("--debloat-apply-admin") {
        let a = after("--debloat-apply-admin");
        match a.first().and_then(|p| sivix_debloat::Preset::from_name(p)) {
            Some(p) => sivix_debloat::exec::run_admin_apply(p, a.get(1).map(|s| s == "1").unwrap_or(false)),
            None => 2,
        }
    } else if has("--debloat-undo-admin") {
        sivix_debloat::exec::run_admin_undo()
    } else if has("--debloat-undo") {
        debloat_undo();
        EXIT_CLEAN
    } else if has("--restore") {
        restore_everything();
        EXIT_CLEAN
    } else if has("--widgets-city") {
        widgets_city();
        EXIT_CLEAN
    } else if has("--widgets") {
        widgets_cli(after("--widgets").first().map(String::as_str).unwrap_or(""));
        EXIT_CLEAN
    } else if has("--setup") {
        rerun_setup();
        EXIT_CLEAN
    } else if has("--quit") {
        ask_shell_to_quit();
        EXIT_CLEAN
    } else if has("--shell") || has("--no-watchdog") {
        run_shell()
    } else {
        watchdog::run();
        EXIT_CLEAN
    };
    std::process::exit(code);
}

/// `--debloat-undo`: ask, put the speed-and-cleanup changes back, say what happened.
fn debloat_undo() {
    if !sivix_debloat::exec::has_changes() {
        sys::message("Sivix OS", "There's nothing to undo: Sivix OS hasn't changed any speed or cleanup settings on this PC.");
        return;
    }
    let removed = sivix_debloat::exec::removed_things();
    let mut ask = String::from(
        "Put back the settings, services and scheduled tasks that Sivix OS changed?\n\nWindows will ask for administrator permission once.",
    );
    if !removed.is_empty() {
        ask.push_str(&format!(
            "\n\n{} removed app(s) or cleanups can't come back this way: reinstall apps from the Microsoft Store.",
            removed.len()
        ));
    }
    if !sys::confirm("Undo speed and cleanup changes?", &ask) {
        return;
    }
    let report = sivix_debloat::exec::undo();
    sys::message("Undo finished", &report.summary(true));
}

fn shell_message_window() -> Option<windows::Win32::Foundation::HWND> {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    unsafe {
        FindWindowW(
            &HSTRING::from("SivixShellSurface"),
            &HSTRING::from(sivix_core::SHELL_MSG_WINDOW),
        )
        .ok()
        .filter(|h| !h.is_invalid())
    }
}

pub(crate) fn ask_shell_to_quit() -> bool {
    stop_legacy_preview();
    let Some(h) = shell_message_window() else {
        return true;
    };
    win::post(h, win::WM_QUIT_SHELL);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while process::mutex_exists(sivix_core::SHELL_MUTEX) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    !process::mutex_exists(sivix_core::SHELL_MUTEX)
}

/// "Give me my Windows back": used by the uninstaller and Undo. Safe to run any time.
fn restore_everything() {
    stop_legacy_preview();
    ask_shell_to_quit();
    let mut cfg = Config::load();
    taskbar::restore(&mut cfg);
    mirage::close_and_restore(&sivix_core::mirage_exe_path());
    // Put the user's own wallpaper back if setup replaced it.
    if cfg.appearance.wallpaper.is_some() {
        winshell::com_init();
        sivix_platform::wallpaper::restore(&cfg.appearance.previous_wallpapers);
        if let Some(q) = cfg.appearance.previous_jpeg_quality.take() {
            sivix_platform::wallpaper::set_jpeg_import_quality(q);
        }
        cfg.appearance.wallpaper = None;
        cfg.appearance.previous_wallpapers.clear();
        cfg.save();
        log::line("restore: wallpaper restored");
    }
    log::line("restore: taskbar restored");
}

/// The first preview builds were called "Adwin" and used other window/mutex names, so
/// they wouldn't see this build as "already running". Ask such a copy to quit (it
/// restores the taskbar as it goes) before taking over.
fn stop_legacy_preview() {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    let legacy = unsafe {
        FindWindowW(
            &HSTRING::from("AdwinShellSurface"),
            &HSTRING::from("AdwinShellMessageWindow"),
        )
        .ok()
        .filter(|h| !h.is_invalid())
    };
    if let Some(h) = legacy {
        log::line("startup: closing the old Adwin preview build");
        win::post(h, win::WM_QUIT_SHELL);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while process::mutex_exists("Local\\AdwinShell") && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

/// `--widgets <on|off|glass|solid|light|minimal|toggle-clock|toggle-weather|...>`:
/// change the desktop widgets from Settings, then restart a running shell so it shows.
fn widgets_cli(arg: &str) {
    use sivix_core::widgets::{WidgetKind, WidgetStyle};
    let mut cfg = Config::load();
    let kind = |name: &str| WidgetKind::ALL.into_iter().find(|k| format!("{k:?}").eq_ignore_ascii_case(name));
    match arg {
        "on" => cfg.widgets.enabled = true,
        "off" => cfg.widgets.enabled = false,
        a if WidgetStyle::from_id(a).is_some() => {
            cfg.widgets.style = WidgetStyle::from_id(a).unwrap_or_default();
            cfg.widgets.enabled = true;
        }
        a if a.starts_with("toggle-") => match kind(&a["toggle-".len()..]) {
            Some(k) => {
                let now = cfg.widgets.has(k);
                cfg.widgets.set(k, !now);
                cfg.widgets.enabled = true;
            }
            None => return,
        },
        _ => return,
    }
    cfg.save();
    if let Some(h) = shell_message_window() {
        win::post(h, win::WM_RESTART_SHELL);
    }
}

/// `--widgets-city`: ask, look the city up from the IP address, save it for the weather.
fn widgets_city() {
    use sivix_platform::pcinfo;
    let ok = sys::confirm(
        "Find my city",
        "Sivix OS can look up your city from your internet address, using ipapi.co.\n\nThat service will see your IP address. Nothing else is sent.\n\nContinue?",
    );
    if !ok {
        return;
    }
    let city = pcinfo::http_get("https://ipapi.co/json/").and_then(|j| sivix_core::widgets::parse_ip_city(&j));
    match city {
        Some(c) => {
            let mut cfg = Config::load();
            cfg.widgets.city = c.clone();
            cfg.widgets.enabled = true;
            cfg.widgets.weather = true;
            cfg.save();
            if let Some(h) = shell_message_window() {
                win::post(h, win::WM_RESTART_SHELL);
            }
            sys::message("Find my city", &format!("Weather will use {c}."));
        }
        None => sys::message("Find my city", "Couldn't work out your city. Check your internet connection and try again."),
    }
}

/// `--setup`: show setup on its own. If the shell is running it restarts with the new
/// choices; if not, Sivix OS is started (under its watchdog).
fn rerun_setup() {
    shell_com_init();
    let cfg = Config::load();
    if let setup::Outcome::Finished(_) = setup::run(&cfg, MIRAGE_SHA256) {
        match shell_message_window() {
            Some(h) => win::post(h, win::WM_RESTART_SHELL),
            None => {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).spawn();
                }
            }
        }
    }
}

fn shell_com_init() {
    winshell::com_init();
}

fn run_shell() -> i32 {
    if !process::acquire_mutex(sivix_core::SHELL_MUTEX) {
        return EXIT_ALREADY_RUNNING;
    }
    stop_legacy_preview();
    winshell::com_init();
    let mut cfg = Config::load();

    // A crash/power loss last time may have left the taskbar hidden: undo that first.
    if policy::needs_startup_recovery(&cfg) {
        log::line("startup: previous run didn't restore the taskbar; restoring");
        taskbar::restore(&mut cfg);
    }

    // First run: introduce Sivix OS and ask the few questions that matter. Nothing has
    // been changed yet, so closing setup simply leaves Windows as it is.
    if !cfg.setup_done {
        match setup::run(&cfg, MIRAGE_SHA256) {
            setup::Outcome::Finished(c) => cfg = *c,
            setup::Outcome::Cancelled => {
                log::line("setup closed; Sivix OS not started");
                return EXIT_CLEAN;
            }
        }
    }

    // Mirage is the taskbar: it hides the Windows taskbar and owns it. Sivix OS only adds
    // the top bar, so it never hides or restores the taskbar itself. If Mirage can't start
    // (file missing or not the pinned build) the Windows taskbar simply stays as it is.
    bundled::ensure_installed(MIRAGE_SHA256);
    // Sivix Files and Sivix Settings take File Explorer's and Windows Settings' places in
    // the dock (once, while Mirage is stopped).
    remember_own_path();
    let files_ok = bundled::ensure_files_installed();
    let settings_ok = bundled::ensure_settings_installed();
    if files_ok || settings_ok {
        pin::pin_apps_once();
    }
    let accent =
        sivix_theme::accent_by_name(&format!("{:?}", cfg.appearance.accent).to_lowercase())
            .to_hex();
    let theme = match cfg.appearance.style {
        sivix_core::config::StyleMode::FollowSystem => "auto",
        sivix_core::config::StyleMode::Light => "light",
        sivix_core::config::StyleMode::Dark => "dark",
    };
    let args = mirage::MirageArgs {
        managed_by: "sivix-os",
        skip_setup: true,
        accent,
        theme,
    };
    match mirage::launch(&sivix_core::mirage_exe_path(), MIRAGE_SHA256, &args) {
        Ok(r) => log::line(&format!("mirage: {r:?}")),
        Err(e) => log::line(&format!("mirage unavailable ({e:?}): {}", e.friendly())),
    }

    win::register_class();
    match shell::Shell::new(cfg.clone(), false, false) {
        Ok(s) => win::SHELL.with(|c| *c.borrow_mut() = Some(s)),
        Err(e) => {
            log::line(&format!("shell failed to start: {e}"));
            sys::message("Sivix OS couldn't start", &format!("{e}"));
            return 1;
        }
    }

    let mut msg = MSG::default();
    let code = loop {
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 == 0 {
            break msg.wParam.0 as i32;
        }
        if r.0 == -1 {
            break 1;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    };
    win::SHELL.with(|c| c.borrow_mut().take());
    code
}
