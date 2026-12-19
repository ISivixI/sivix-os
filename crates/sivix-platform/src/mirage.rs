//! Controlling the optional Mirage taskbar customizer: is it running, launch it (after
//! checking its SHA-256 against the hash baked into Sivix OS at build time), close it and
//! have it restore the taskbar.
//!
//! Mirage is single-instance via the named mutex `Local\MirageDesktopShell` and its
//! dock window is titled "Mirage Dock" (see Mirage's sys.rs / app.rs).

use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub const MUTEX: &str = "Local\\MirageDesktopShell";
pub const DOCK_TITLE: &str = "Mirage Dock";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MirageError {
    Missing,
    /// No hash was baked in at build time (dev build without dist/mirage.sha256).
    NoPinnedHash,
    HashMismatch {
        expected: String,
        actual: String,
    },
    LaunchFailed(isize),
}

impl MirageError {
    /// Short, friendly text for the setup page / a notification.
    pub fn friendly(&self) -> String {
        match self {
            Self::Missing => "Mirage wasn't found, so the Windows taskbar stays as it is.".into(),
            Self::NoPinnedHash => "This build of Sivix OS can't verify Mirage, so it won't start it. The Windows taskbar stays as it is.".into(),
            Self::HashMismatch { .. } => "Mirage's file doesn't match the version Sivix OS shipped with, so it wasn't started. The Windows taskbar stays as it is.".into(),
            Self::LaunchFailed(code) => format!("Mirage couldn't be started (error {code}). The Windows taskbar stays as it is."),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launched {
    Started,
    AlreadyRunning,
}

/// Settings passed to Mirage so both apps look the same and only one setup runs.
/// Requires Mirage ≥ the version with `--managed-by` support (M3 patch); older Mirage
/// builds ignore unknown flags, so this is safe either way.
pub struct MirageArgs<'a> {
    pub managed_by: &'a str,
    pub skip_setup: bool,
    /// "#rrggbb"
    pub accent: String,
    /// "auto" | "light" | "dark"
    pub theme: &'a str,
}

impl MirageArgs<'_> {
    pub fn to_command_line(&self) -> String {
        let mut s = format!("--managed-by={}", self.managed_by);
        if self.skip_setup {
            s.push_str(" --skip-setup");
        }
        s.push_str(&format!(" --accent={} --theme={}", self.accent, self.theme));
        s
    }
}

/// The file the running Mirage was started from, if it can be found.
pub fn running_exe() -> Option<String> {
    crate::sys::exe_of_window_titled(DOCK_TITLE)
}

/// True when a Mirage is running that is not the copy at `exe` (an old install, or one
/// the user set up separately). Sivix OS replaces it with the one that ships with it.
pub fn running_other_than(exe: &Path) -> bool {
    if !is_running() {
        return false;
    }
    match running_exe() {
        Some(p) => !p.eq_ignore_ascii_case(&exe.to_string_lossy()),
        None => false,
    }
}

pub fn is_running() -> bool {
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &HSTRING::from(MUTEX)) {
            Ok(h) => {
                let _ = CloseHandle(h);
                true
            }
            Err(_) => false,
        }
    }
}

/// Starts Mirage unless it's already running. The file is held open with writes denied
/// from hashing until ShellExecute has started it, so it can't be swapped in between.
pub fn launch(
    exe: &Path,
    pinned_sha256: Option<&str>,
    args: &MirageArgs,
) -> Result<Launched, MirageError> {
    if is_running() {
        return Ok(Launched::AlreadyRunning);
    }
    let expected = pinned_sha256
        .map(str::trim)
        .filter(|h| h.len() == 64)
        .ok_or(MirageError::NoPinnedHash)?;
    const FILE_SHARE_READ: u32 = 0x1;
    let guard = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(exe)
        .map_err(|_| MirageError::Missing)?;
    let bytes = std::fs::read(exe).map_err(|_| MirageError::Missing)?;
    let actual = crate::hash::sha256_hex(&bytes).unwrap_or_default();
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(MirageError::HashMismatch {
            expected: expected.to_string(),
            actual,
        });
    }
    let dir = exe
        .parent()
        .map(|d| HSTRING::from(d.as_os_str()))
        .unwrap_or_default();
    let r = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(exe.as_os_str()),
            &HSTRING::from(args.to_command_line()),
            PCWSTR(dir.as_ptr()),
            SW_SHOWNORMAL,
        )
    };
    drop(guard);
    let code = r.0 as isize;
    if code > 32 {
        Ok(Launched::Started)
    } else {
        Err(MirageError::LaunchFailed(code))
    }
}

/// Asks Mirage to quit (it restores the taskbar and saves as it closes), waits for it,
/// then runs `mirage.exe --restore-taskbar` as a belt-and-braces restore.
/// Returns true if Mirage is no longer running.
pub fn close_and_restore(exe: &Path) -> bool {
    if is_running() {
        crate::sys::close_other_instance(DOCK_TITLE);
        let deadline = Instant::now() + Duration::from_secs(8);
        while is_running() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let stopped = !is_running();
    if stopped && exe.exists() {
        let _ = std::process::Command::new(exe)
            .arg("--restore-taskbar")
            .status();
    }
    stopped
}

/// Restore the taskbar through Mirage when Mirage owned it (watchdog path: Mirage died).
pub fn restore_taskbar(exe: &Path) -> bool {
    exe.exists()
        && std::process::Command::new(exe)
            .arg("--restore-taskbar")
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
}
