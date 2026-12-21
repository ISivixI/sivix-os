//! Letting go of the Wi-Fi card while Linux has the PC.
//!
//! Windows only. A Wi-Fi card that was in use when Windows hibernated can be missing
//! altogether in Linux, so it is disabled just before and enabled again afterwards. A
//! scheduled task does the enabling, registered before anything is disabled, so a PC that
//! never resumes normally still gets its Wi-Fi back at the next start or sign-in.

use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::Duration;

use sivix_core::log;

const NO_WINDOW: u32 = 0x0800_0000;
const PARK: &str = include_str!("wifi-park.ps1");
const RESTORE: &str =
    "Start-ScheduledTask -TaskName 'Sivix Wi-Fi restore' -ErrorAction SilentlyContinue";

fn powershell(script: &str) {
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::null())
        .creation_flags(NO_WINDOW)
        .output();
    match out {
        Ok(out) => {
            let said = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            if !said.trim().is_empty() {
                log::line(&format!("dualboot wifi: {}", said.trim()));
            }
        }
        Err(e) => log::line(&format!("dualboot wifi: PowerShell wouldn't start: {e}")),
    }
}

fn token_path() -> std::path::PathBuf {
    sivix_core::local_dir().join("wifi-park.token")
}

/// Disables the Wi-Fi card. A failure is logged and does not stop the switch. The returned
/// token names this switch, for [`restore_after_resume`].
pub fn park() -> String {
    let token = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
        .to_string();
    let _ = std::fs::write(token_path(), &token);
    powershell(PARK);
    token
}

/// Enables the card again, if it was parked.
pub fn restore_now() {
    powershell(RESTORE);
}

/// A backup for the resume trigger. Sleep does not count time spent hibernating, so this
/// fires well after Windows is back. Skipped if another switch has parked the card since.
pub fn restore_after_resume(token: &str) {
    std::thread::sleep(Duration::from_secs(90));
    if std::fs::read_to_string(token_path()).is_ok_and(|current| current == token) {
        restore_now();
    }
}
