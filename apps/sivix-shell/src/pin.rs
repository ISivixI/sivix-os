//! Puts Sivix Files and Sivix Settings in Mirage's dock where File Explorer and Windows
//! Settings were.
//!
//! Mirage rewrites its config whenever it changes something, so the edit only happens
//! while Mirage is stopped. On the very first run Mirage is already open (setup started
//! it) and has just pinned its defaults, so it is closed for a moment, edited once for
//! both apps, and started again by the normal launch that follows. Each app is handled
//! once: a marker file afterwards stops us overruling someone who pins File Explorer or
//! Windows Settings again on purpose.

use std::path::PathBuf;

use sivix_core::config::Config;
use sivix_core::files_pin::{first_run_done, pin_files, Swap};
use sivix_core::mirage_import::with_pin;
use sivix_core::settings_pin::pin_settings;
use sivix_core::{
    files_exe_path, files_pin_marker, log, mirage_config_path, mirage_exe_path, settings_exe_path,
    settings_pin_marker,
};
use sivix_platform::mirage;

/// Pins an app to the dock, or unpins it. Mirage only reads its pins as it starts and rewrites
/// them as it runs, so it is closed, its file changed, and started again. Takes a second or
/// two: not for the UI thread.
pub fn set_pinned(cfg: &Config, id: &str, name: &str, pin: bool) {
    let path = mirage_config_path();
    let read = || std::fs::read_to_string(&path).unwrap_or_default();
    if with_pin(&read(), id, name, pin).is_none() {
        return;
    }
    if !mirage::close() {
        log::line("dock: Mirage wouldn't close; its pins stay as they are");
        return;
    }
    // Mirage may have saved on its way out: change what is on disk now.
    if let Some(text) = with_pin(&read(), id, name, pin) {
        let tmp = path.with_extension("json.tmp");
        match std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &path)) {
            Ok(()) => log::line(&format!("dock: {name} {}", if pin { "pinned" } else { "unpinned" })),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                log::line(&format!("dock: couldn't save the pins: {e}"));
            }
        }
    }
    if !crate::start_dock(cfg) {
        // No dock: at least give the Windows taskbar back.
        mirage::restore_taskbar(&mirage_exe_path());
        return;
    }
    // Its window appears a moment later, and takes the focus as it does.
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if mirage::dock_window().is_some() {
            std::thread::sleep(std::time::Duration::from_millis(400));
            break;
        }
    }
}

struct Job {
    name: &'static str,
    marker: PathBuf,
    apply: Box<dyn Fn(&str) -> Swap>,
}

fn jobs() -> Vec<Job> {
    let mut v = Vec::new();
    let files = files_exe_path();
    if files.exists() && !files_pin_marker().exists() {
        let exe = files.to_string_lossy().to_string();
        v.push(Job {
            name: "Sivix Files",
            marker: files_pin_marker(),
            apply: Box::new(move |t| pin_files(t, &exe)),
        });
    }
    let settings = settings_exe_path();
    if settings.exists() && !settings_pin_marker().exists() {
        let exe = settings.to_string_lossy().to_string();
        let after = format!("path:{}", files_exe_path().to_string_lossy());
        v.push(Job {
            name: "Sivix Settings",
            marker: settings_pin_marker(),
            apply: Box::new(move |t| pin_settings(t, &exe, Some(&after))),
        });
    }
    v
}

fn mark_done(marker: &PathBuf) {
    if let Some(d) = marker.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(marker, "done");
}

/// The config text with every job applied, the jobs that changed it, and those that
/// found nothing to do (final: they are marked done). `None` if Mirage isn't ready.
fn plan(jobs: &[Job]) -> Option<(String, Vec<usize>, Vec<usize>)> {
    let text = std::fs::read_to_string(mirage_config_path()).ok()?;
    // Mirage hasn't pinned its defaults yet: wait for a later start.
    if !first_run_done(&text) {
        return None;
    }
    let (mut cur, mut changed, mut nothing) = (text, Vec::new(), Vec::new());
    for (i, j) in jobs.iter().enumerate() {
        match (j.apply)(&cur) {
            Swap::Replaced(t) => {
                cur = t;
                changed.push(i);
            }
            Swap::NothingToReplace => nothing.push(i),
            Swap::Unreadable => {}
        }
    }
    Some((cur, changed, nothing))
}

pub fn pin_apps_once() {
    let jobs = jobs();
    if jobs.is_empty() {
        return;
    }
    let Some((_, changed, nothing)) = plan(&jobs) else {
        return;
    };
    for &i in &nothing {
        mark_done(&jobs[i].marker);
    }
    if changed.is_empty() {
        return;
    }
    if mirage::is_running() && !mirage::close_and_restore(&mirage_exe_path()) {
        log::line("dock: Mirage wouldn't close; leaving the dock as it is for now");
        return;
    }
    // Mirage may have saved on its way out: decide again from what is on disk now.
    let Some((new_text, changed, nothing)) = plan(&jobs) else {
        return;
    };
    for &i in &nothing {
        mark_done(&jobs[i].marker);
    }
    if changed.is_empty() {
        return;
    }
    let cfg = mirage_config_path();
    let backup = cfg.with_file_name("config.json.before-sivixos");
    if !backup.exists() {
        let _ = std::fs::copy(&cfg, &backup);
    }
    let tmp = cfg.with_extension("json.tmp");
    match std::fs::write(&tmp, new_text).and_then(|_| std::fs::rename(&tmp, &cfg)) {
        Ok(()) => {
            for &i in &changed {
                log::line(&format!("dock: {} is pinned now", jobs[i].name));
                mark_done(&jobs[i].marker);
            }
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            log::line(&format!("dock: couldn't update Mirage's pins: {e}"));
        }
    }
}
