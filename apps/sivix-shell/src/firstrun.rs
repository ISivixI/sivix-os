//! First run: Mirage's own welcome opens alone, maximized. When it's finished, Sivix OS
//! carries on with its own setup.
use std::time::{Duration, Instant};

use sivix_core::log;
use sivix_platform::mirage;
use windows::core::w;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsWindowVisible, ShowWindow, SW_MAXIMIZE,
};

fn mirage_setup_done() -> bool {
    let Ok(appdata) = std::env::var("APPDATA") else {
        return true;
    };
    let path = std::path::Path::new(&appdata).join("Mirage").join("config.json");
    std::fs::read_to_string(path)
        .map(|s| {
            let t: String = s.split_whitespace().collect();
            t.contains("\"setup_done\":true")
        })
        .unwrap_or(false)
}

/// Returns once Mirage's setup is done, or Mirage has gone away.
pub fn run_mirage_setup(sha: Option<&str>, accent: String, theme: &str) {
    if mirage_setup_done() {
        return;
    }
    let args = mirage::MirageArgs { managed_by: "sivix-os", skip_setup: false, accent, theme };
    match mirage::launch(&sivix_core::mirage_exe_path(), sha, &args) {
        Ok(r) => log::line(&format!("first run: mirage setup {r:?}")),
        Err(e) => {
            log::line(&format!("first run: mirage unavailable: {}", e.friendly()));
            return;
        }
    }
    let start = Instant::now();
    let mut maximized = false;
    let mut seen_window = false;
    loop {
        std::thread::sleep(Duration::from_millis(250));
        let hwnd = unsafe { FindWindowW(None, w!("Welcome to Mirage")) };
        if let Ok(h) = hwnd {
            if !h.0.is_null() && unsafe { IsWindowVisible(h) }.as_bool() {
                seen_window = true;
                if !maximized {
                    unsafe {
                        let _ = ShowWindow(h, SW_MAXIMIZE);
                    }
                    maximized = true;
                }
            }
        }
        if mirage_setup_done() {
            break;
        }
        // Closed without finishing, or never appeared: don't hold Sivix OS up.
        if !mirage::is_running() || (!seen_window && start.elapsed() > Duration::from_secs(20)) {
            break;
        }
        if seen_window && !hwnd.map(|h| !h.0.is_null()).unwrap_or(false) {
            break;
        }
    }
    log::line("first run: mirage setup finished; continuing with Sivix OS setup");
}

fn reg(args: &[&str]) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("reg.exe")
        .args(args)
        .creation_flags(0x0800_0000)
        .status();
}

/// Start with Windows at sign-in, with no startup delay, so Sivix OS and the dock come up
/// before other startup apps. Cheap and idempotent: safe to run on every start.
pub fn start_at_sign_in() {
    let Ok(exe) = std::env::current_exe() else { return };
    let cmd = format!("\"{}\"", exe.display());
    reg(&["add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "SivixOS", "/t", "REG_SZ", "/d", &cmd, "/f"]);
    reg(&["add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize", "/v", "StartupDelayInMSec", "/t", "REG_DWORD", "/d", "0", "/f"]);
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentProcess, SetPriorityClass, ABOVE_NORMAL_PRIORITY_CLASS};
        let _ = SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
    }
}
