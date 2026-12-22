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
//! * `--apply-update <installed SivixOS.exe>` — run by Sivix Settings from a downloaded
//!   release: stop the running copy, replace the installed file with this one, start it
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
mod dockhide;
mod dragfx;
mod dragfx_preview;
mod dualboot;
mod firstrun;
mod grab;
mod kbhook;
mod linux;
mod linuxmenu;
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
/// Mirage can slide the dock away while a maximized window is in use, and can auto-hide
/// it. Neither is what Sivix OS wants by default, so both are switched off once; turning
/// them back on in Mirage's own settings sticks.
fn keep_dock_visible() {
    let Some(base) = std::env::var_os("APPDATA") else {
        return;
    };
    let path = std::path::Path::new(&base).join("Mirage").join("config.json");
    let mut v: serde_json::Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    let Some(obj) = v.as_object_mut() else {
        return;
    };
    let dock = obj
        .entry("dock")
        .or_insert_with(|| serde_json::json!({}));
    if let Some(d) = dock.as_object_mut() {
        d.insert("autohide".into(), false.into());
        d.insert("hide_when_maximized".into(), false.into());
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(&v) {
        let _ = std::fs::write(&path, text);
        log::line("mirage: dock set to stay visible (auto-hide and hide-when-maximized off)");
    }
}

/// Starts the packaged Mirage in the user's colours. False if it couldn't be started.
pub(crate) fn start_dock(cfg: &Config) -> bool {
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
        Ok(r) => {
            log::line(&format!("mirage: {r:?}"));
            true
        }
        Err(e) => {
            log::line(&format!("mirage unavailable ({e:?}): {}", e.friendly()));
            false
        }
    }
}

/// `--apply-update <target>`: this process is the NEW SivixOS.exe, downloaded by Sivix
/// Settings. It stops the running Sivix OS, puts itself where the old one lived and starts
/// that copy, which then unpacks its own Files, Settings and Mirage.
fn apply_update(target: &str) {
    let target = std::path::PathBuf::from(target);
    log::line(&format!("update: applying {} over {}", sivix_core::update::CURRENT, target.display()));
    let Ok(me) = std::env::current_exe() else {
        return;
    };
    if target.as_os_str().is_empty() || me == target {
        log::line("update: nothing to replace");
        return;
    }
    ask_shell_to_quit();
    // The old watchdog is the same file as the target: wait until it has let go.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while process::mutex_exists(watchdog::WATCHDOG_MUTEX) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let staged = target.with_extension("exe.new");
    let old = target.with_extension("exe.old");
    let mut replaced = false;
    for attempt in 0..40 {
        if std::fs::copy(&me, &staged).is_ok() {
            // A running exe can be renamed but not overwritten.
            let _ = std::fs::remove_file(&old);
            if target.exists() {
                let _ = std::fs::rename(&target, &old);
            }
            if std::fs::rename(&staged, &target).is_ok() {
                replaced = true;
                break;
            }
            // Put the old file back if the new name couldn't be taken.
            if !target.exists() && old.exists() {
                let _ = std::fs::rename(&old, &target);
            }
        }
        if attempt == 39 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    if !replaced {
        let _ = std::fs::remove_file(&staged);
        log::line("update: couldn't replace the installed file");
        sys::message(
            "Sivix OS update",
            &format!(
                "The new version was downloaded but couldn't be put in place of:\n{}\n\nIf that folder is protected, move Sivix OS somewhere you own (like Documents) and try again. The new version is saved at:\n{}",
                target.display(),
                me.display()
            ),
        );
        let _ = std::process::Command::new(&target).spawn();
        return;
    }
    log::line("update: installed file replaced; starting it");
    if std::process::Command::new(&target).spawn().is_err() {
        log::line("update: couldn't start the new copy");
    }
}

/// Leftovers of an update, removed once the new copy is running (best effort).
fn clean_update_leftovers() {
    let _ = std::fs::remove_dir_all(sivix_core::local_dir().join("update"));
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("exe.old"));
        let _ = std::fs::remove_file(exe.with_extension("exe.new"));
    }
}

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
    #[cfg(feature = "native-vm-lab")]
    {
        // The lab binary must not even start on a physical host. The elevated
        // install helper independently checks the virtual disks before writes.
        if let Err(why) = sivix_dualboot::lab::verify_guest() {
            sys::message("Fedora installer lab — Hyper-V only", &why);
            return;
        }
        let mut cfg = Config::load();
        if cfg.dualboot_dry_run {
            cfg.dualboot_dry_run = false;
            cfg.save();
        }
    }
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
    } else if has("--apply-update") {
        apply_update(after("--apply-update").first().map(String::as_str).unwrap_or(""));
        EXIT_CLEAN
    } else if has("--dualboot-offer") {
        dualboot::offer_cli(&after("--dualboot-offer"));
        EXIT_CLEAN
    } else if has("--dualboot-mode") {
        switch_native_mode(after("--dualboot-mode").first().map(String::as_str).unwrap_or(""));
        EXIT_CLEAN
    } else if has("--dualboot-check") {
        dualboot::check_cli();
        EXIT_CLEAN
    } else if has("--dualboot-apply-admin") {
        dualboot::apply_admin(&after("--dualboot-apply-admin"))
    } else if has("--dualboot-make-room-admin") {
        let a = after("--dualboot-make-room-admin");
        let gib = |i: usize| a.get(i).and_then(|s: &String| s.parse::<u64>().ok()).unwrap_or(0);
        sivix_dualboot::apply::run_make_room_admin(gib(0), gib(1), a.iter().any(|x| x == "--dry-run"))
    } else if has("--dualboot-make-room") {
        dualboot::make_room_cli(&after("--dualboot-make-room"), has("--for-real"));
        EXIT_CLEAN
    } else if has("--dualboot-install-admin") {
        let a = after("--dualboot-install-admin");
        let gib = |i: usize| a.get(i).and_then(|s: &String| s.parse::<u64>().ok()).unwrap_or(0);
        let iso = a.get(3).cloned().unwrap_or_default();
        sivix_dualboot::install::run_install_admin(
            a.first().map(String::as_str).unwrap_or(""),
            gib(1),
            gib(2),
            std::path::Path::new(&iso),
            a.iter().any(|x| x == "--dry-run"),
            a.iter().position(|x| x == "--drive").and_then(|i| a.get(i + 1)).map(String::as_str).unwrap_or("C"),
        )
    } else if has("--dualboot-install") {
        dualboot::install_cli(&after("--dualboot-install"), has("--for-real"));
        EXIT_CLEAN
    } else if has("--dualboot-answers") {
        dualboot::answers_cli(&after("--dualboot-answers"));
        EXIT_CLEAN
    } else if has("--dualboot-iso") {
        dualboot::iso_cli(&after("--dualboot-iso"));
        EXIT_CLEAN
    } else if has("--dualboot-switch") {
        dualboot::switch_cli(has("--for-real"), !has("--restart"));
        EXIT_CLEAN
    } else if has("--dualboot-undo") {
        dualboot::undo_cli();
        EXIT_CLEAN
    } else if has("--linux-setup") {
        setup::linux_setup_cli(after("--linux-setup").first().map(String::as_str).unwrap_or("full"));
        EXIT_CLEAN
    } else if has("--linux-mode") {
        switch_linux_mode(after("--linux-mode").first().map(String::as_str).unwrap_or(""));
        EXIT_CLEAN
    } else if has("--linux") {
        open_linux_cli();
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
    dockhide::apply_reserved_space(&mut cfg, false);
    if let Some(link) = bundled::storage_shortcut() {
        let _ = std::fs::remove_file(link);
    }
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
        "reset-positions" => cfg.widgets.positions.clear(),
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

/// `--linux` (the Linux Desktop shortcut): the running shell opens it, so its
/// "Starting Linux…" and "Switch to Windows" buttons work; without a shell, open it here.
fn open_linux_cli() {
    linux::set_wslg(Config::load().linux_wslg);
    match shell_message_window() {
        Some(h) => win::post(h, win::WM_OPEN_LINUX),
        None => {
            let (tx, rx) = std::sync::mpsc::channel();
            linux::open(move |ok| {
                let _ = tx.send(ok);
            });
            let _ = rx.recv();
        }
    }
}

/// `--linux-mode wslg|rdp`: swap how the Linux desktop is shown. Whatever is running is
/// stopped first, the shell restarts with the new choice, and Linux opens again.
fn switch_linux_mode(mode: &str) {
    let want = match mode {
        "wslg" => true,
        "rdp" | "remote" => false,
        _ => {
            sys::message("Linux", "Use --linux-mode wslg or --linux-mode rdp.");
            return;
        }
    };
    let mut cfg = Config::load();
    linux::set_wslg(cfg.linux_wslg);
    let _ = linux::pause();
    cfg.linux_wslg = want;
    cfg.linux_paused = false;
    cfg.save();
    linux::set_wslg(want);
    linux::open_next();
    match shell_message_window() {
        Some(h) => win::post(h, win::WM_RESTART_SHELL),
        None => open_linux_cli(),
    }
}

/// `--dualboot-mode native|wsl`: which Linux the top bar's Linux menu drives — the one
/// installed on its own partition, or the one that runs inside Windows. The shell restarts
/// so the menu picks it up.
fn switch_native_mode(mode: &str) {
    let want = match mode {
        "native" | "partition" => true,
        "wsl" | "wsl2" | "window" => false,
        _ => {
            sys::message("Linux", "Use --dualboot-mode native or --dualboot-mode wsl.");
            return;
        }
    };
    let mut cfg = Config::load();
    if want && cfg.linux_wsl {
        // The Linux inside Windows is told to stop, so it isn't holding memory while the
        // other one is in use.
        linux::set_wslg(cfg.linux_wslg);
        let _ = linux::pause();
    }
    cfg.linux_wsl = !want;
    cfg.save();
    if let Some(h) = shell_message_window() {
        win::post(h, win::WM_RESTART_SHELL);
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
    clean_update_leftovers();
    let mut cfg = Config::load();

    // A crash/power loss last time may have left the taskbar hidden: undo that first.
    if policy::needs_startup_recovery(&cfg) {
        log::line("startup: previous run didn't restore the taskbar; restoring");
        taskbar::restore(&mut cfg);
    }

    // First run: introduce Sivix OS and ask the few questions that matter. Nothing has
    // been changed yet, so closing setup simply leaves Windows as it is.
    if !cfg.setup_done {
        // Mirage goes first, alone and maximized; Sivix OS setup follows when it's done.
        bundled::ensure_installed(MIRAGE_SHA256);
        let accent = sivix_theme::accent_by_name(&format!("{:?}", cfg.appearance.accent).to_lowercase()).to_hex();
        firstrun::run_mirage_setup(MIRAGE_SHA256, accent, "auto");
        match setup::run(&cfg, MIRAGE_SHA256) {
            setup::Outcome::Finished(c) => cfg = *c,
            setup::Outcome::Cancelled => {
                log::line("setup closed; Sivix OS not started");
                return EXIT_CLEAN;
            }
        }
    }

    firstrun::start_at_sign_in();
    // Linux was waiting on a restart: finish it on its own setup screen first.
    setup::resume_linux(&cfg);

    // Mirage is the taskbar: it hides the Windows taskbar and owns it. Sivix OS only adds
    // the top bar, so it never hides or restores the taskbar itself. If Mirage can't start
    // (file missing or not the pinned build) the Windows taskbar simply stays as it is.
    // A Mirage that isn't the one shipped inside this exe (an old copy, or one installed
    // separately) is closed first, so the dock you see is always the packaged one.
    let packaged = sivix_core::mirage_exe_path();
    if mirage::running_other_than(&packaged) {
        log::line(&format!(
            "mirage: closing a different Mirage ({:?}) so the packaged one runs",
            mirage::running_exe()
        ));
        mirage::close_and_restore(&packaged);
    }
    bundled::ensure_installed(MIRAGE_SHA256);
    if !cfg.dock_visible_applied && !mirage::is_running() {
        keep_dock_visible();
        cfg.dock_visible_applied = true;
        cfg.save();
    }
    let hide_dock = dockhide::wanted(&cfg);
    dockhide::apply_reserved_space(&mut cfg, hide_dock);
    // Sivix Files and Sivix Settings take File Explorer's and Windows Settings' places in
    // the dock (once, while Mirage is stopped).
    remember_own_path();
    let files_ok = bundled::ensure_files_installed();
    let settings_ok = bundled::ensure_settings_installed();
    bundled::ensure_storage_installed();
    if bundled::icons_changed() && mirage::is_running() {
        log::line("dock: restarting so replaced apps show their new icons");
        mirage::close_and_restore(&packaged);
    }
    if files_ok || settings_ok {
        pin::pin_apps_once();
    }
    start_dock(&cfg);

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
