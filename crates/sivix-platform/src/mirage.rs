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
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongPtrW, GetWindowRect,
    GetWindow, GetWindowThreadProcessId, SetWindowPos, GUITHREADINFO, GUI_INMENUMODE, GUI_POPUPMENUMODE,
    GWL_EXSTYLE, GW_HWNDPREV, HWND_TOPMOST, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER,
    SW_SHOWNORMAL, WS_EX_NOACTIVATE,
};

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

/// Mirage's dock window. It is as large as the primary monitor and also hosts Launchpad.
pub fn dock_window() -> Option<HWND> {
    unsafe { FindWindowW(PCWSTR::null(), &HSTRING::from(DOCK_TITLE)).ok() }
}

/// Launchpad or one of the dock's menus is open.
pub fn dock_in_use(h: HWND) -> bool {
    unsafe {
        // Mirage lets this window take the focus only while Launchpad is up.
        let launchpad = GetForegroundWindow() == h
            && GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE.0 == 0;
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let thread = GetWindowThreadProcessId(h, None);
        let menu = thread != 0
            && GetGUIThreadInfo(thread, &mut info).is_ok()
            && (info.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE)).0 != 0;
        launchpad || menu
    }
}

/// Moves the dock's window `offset` pixels from its place on the monitor `home`
/// ([left, top, right, bottom]), if it isn't there. Never waits for Mirage.
pub fn move_dock(home: [i32; 4], offset: (i32, i32)) {
    let Some(h) = dock_window() else { return };
    // Mirage starts its window one pixel down, so it never counts as a full-screen app.
    let (x, y) = (home[0] + offset.0, home[1] + 1 + offset.1);
    unsafe {
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_ok() && (r.left, r.top) != (x, y) {
            let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
            let _ = SetWindowPos(h, None, x, y, 0, 0, flags);
        }
    }
}

/// Keeps the dock in front of `cover` (the overview), which would otherwise dim it. Only acts
/// when `cover` has come out on top, and never waits for Mirage.
pub fn raise_dock_over(cover: HWND) {
    let Some(dock) = dock_window() else { return };
    unsafe {
        let mut h = dock;
        // The windows in front of the dock; the limit is in case they change meanwhile.
        for _ in 0..500 {
            match GetWindow(h, GW_HWNDPREV) {
                Ok(p) if p == cover => {
                    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
                    let _ = SetWindowPos(dock, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
                    return;
                }
                Ok(p) if !p.is_invalid() => h = p,
                _ => return,
            }
        }
    }
}

/// Puts the dock back on screen. Without Sivix OS running, nothing else would.
pub fn show_dock() {
    if let Some(m) = crate::monitors::all().iter().find(|m| m.primary) {
        move_dock(m.rect, (0, 0));
    }
}

/// Asks Mirage to quit (it restores the taskbar and saves as it closes), waits for it,
/// then runs `mirage.exe --restore-taskbar` as a belt-and-braces restore.
/// Returns true if Mirage is no longer running.
pub fn close_and_restore(exe: &Path) -> bool {
    let stopped = close();
    if stopped && exe.exists() {
        let _ = std::process::Command::new(exe)
            .arg("--restore-taskbar")
            .status();
    }
    stopped
}

/// Asks Mirage to quit and waits for it. Returns true if it is no longer running.
pub fn close() -> bool {
    if is_running() {
        crate::sys::close_other_instance(DOCK_TITLE);
        let deadline = Instant::now() + Duration::from_secs(8);
        while is_running() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    !is_running()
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
