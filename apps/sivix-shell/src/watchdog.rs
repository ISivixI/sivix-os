//! The watchdog: a tiny supervisor process that starts `SivixOS.exe --shell`,
//! waits for it to end, and decides (via `sivix_core::policy`) whether to put the
//! Windows taskbar back and whether to restart the shell. Whatever happens to the
//! shell, the user is never left without a usable desktop.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sivix_core::config::Config;
use sivix_core::log;
use sivix_core::policy::{self, CrashHistory, Restore};
use sivix_platform::{mirage, process, taskbar};

pub(crate) const WATCHDOG_MUTEX: &str = "Local\\SivixOSWatchdog";

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn run() {
    // One id per sign-in (the watchdog starts once per sign-in and restarts the shell
    // under it), so the Linux desktop opens on arrival but not after every shell restart.
    if std::env::var_os(crate::linux::SESSION_ENV).is_none() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        std::env::set_var(crate::linux::SESSION_ENV, now.to_string());
    }
    if !process::acquire_mutex(WATCHDOG_MUTEX) {
        // Another copy (often an older build) is running. The one just opened takes
        // over: ask the running shell to quit cleanly (its watchdog then exits), wait,
        // and continue as the new watchdog.
        crate::ask_shell_to_quit();
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        let mut got = false;
        while std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
            if process::acquire_mutex(WATCHDOG_MUTEX) {
                got = true;
                break;
            }
        }
        if !got {
            log::line("watchdog: another Sivix OS is running and wouldn't hand over");
            return;
        }
        log::line("watchdog: took over from a previously running copy");
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut history = CrashHistory::default();
    loop {
        let child = std::process::Command::new(&exe).arg("--shell").spawn();
        let Ok(mut child) = child else {
            log::line("watchdog: couldn't start the shell");
            let mut cfg = Config::load();
            taskbar::restore(&mut cfg);
            return;
        };
        process::trim_working_set();
        let code = child.wait().ok().and_then(|s| s.code());
        let cfg = Config::load();
        let d = policy::on_shell_exit(code, mirage::is_running(), &mut history, now_secs());
        log::line(&format!("watchdog: shell exited with {code:?} -> {d:?}"));
        if d.restore == Some(Restore::ByMirage) {
            let by_mirage = mirage::restore_taskbar(&sivix_core::mirage_exe_path());
            // A leftover state from the early preview builds (which hid the taskbar
            // themselves), or Mirage unavailable: put the taskbar back directly.
            if cfg.taskbar.original_autohide.is_some() || !by_mirage {
                let mut c = cfg;
                taskbar::restore(&mut c);
            }
        }
        if !d.restart_shell {
            mirage::show_dock();
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}
