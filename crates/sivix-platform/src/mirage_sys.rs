// Taken from Mirage (github.com/ISivixI/mirage, MIT), src/platform/sys.rs.
// Keep edits minimal so fixes can flow both ways; Sivix OS-only code lives in sibling modules.

//! Win32 helpers: taskbar, work area, monitors, top-level windows, activation,
//! launching, native menus, power actions, registry and global hotkeys.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Arc, Mutex, OnceLock};

use sivix_core::cover::{classify, Cover};
use windows::core::{w, BOOL, HSTRING, PCSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CLOAKED,
    DWMWA_EXTENDED_FRAME_BOUNDS,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Power::{GetSystemPowerStatus, SetSuspendState, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_DWORD,
    RRF_RT_REG_SZ,
};
use windows::Win32::System::Shutdown::{
    ExitWindowsEx, LockWorkStation, EWX_LOGOFF, SHTDN_REASON_MINOR_OTHER,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, GetAsyncKeyState, RegisterHotKey, SendInput, UnregisterHotKey, HOT_KEY_MODIFIERS,
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MOD_ALT,
    MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VIRTUAL_KEY, VK_LBUTTON, VK_MENU, VK_RBUTTON,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, SHQueryUserNotificationState, ShellExecuteW, APPBARDATA,
    QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Window handles cross thread boundaries as plain integers.
pub type Hwnd = isize;

pub fn hwnd(h: Hwnd) -> HWND {
    HWND(h as *mut c_void)
}
pub fn raw(h: HWND) -> Hwnd {
    h.0 as isize
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

pub fn own_pid() -> u32 {
    unsafe { GetCurrentProcessId() }
}

// ---------------------------------------------------------------------------
// Monitors
// ---------------------------------------------------------------------------

/// Primary monitor geometry in physical pixels plus its scale factor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub scale: f32,
}

pub fn primary_monitor() -> Monitor {
    unsafe {
        let hm = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(hm, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(hm, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let r = mi.rcMonitor;
        Monitor {
            x: r.left,
            y: r.top,
            w: (r.right - r.left).max(640),
            h: (r.bottom - r.top).max(480),
            scale: (dx as f32 / 96.0).max(0.5),
        }
    }
}

/// Whether the left or right mouse button is currently held, anywhere on screen.
pub fn mouse_down() -> bool {
    unsafe {
        GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 || GetAsyncKeyState(VK_RBUTTON.0 as i32) < 0
    }
}

pub fn cursor_pos() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

// ---------------------------------------------------------------------------
// Windows taskbar
// ---------------------------------------------------------------------------

const ABM_SETSTATE: u32 = 10;
const ABS_AUTOHIDE: isize = 1;
const ABS_ALWAYSONTOP: isize = 2;

fn taskbar_hwnds() -> Vec<HWND> {
    let mut out = Vec::new();
    unsafe {
        if let Ok(h) = FindWindowW(w!("Shell_TrayWnd"), None) {
            if !h.is_invalid() {
                out.push(h);
            }
        }
        // Secondary monitors each get their own taskbar window.
        let mut after: Option<HWND> = None;
        while let Ok(h) = FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), None) {
            if h.is_invalid() {
                break;
            }
            out.push(h);
            after = Some(h);
        }
    }
    out
}

pub fn taskbar_visible() -> bool {
    taskbar_hwnds()
        .iter()
        .any(|h| unsafe { IsWindowVisible(*h).as_bool() })
}

pub fn set_taskbar_visible(visible: bool) {
    for h in taskbar_hwnds() {
        unsafe {
            let _ = ShowWindow(h, if visible { SW_SHOWNA } else { SW_HIDE });
        }
    }
}

pub fn taskbar_autohide() -> bool {
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    let state = unsafe { SHAppBarMessage(windows::Win32::UI::Shell::ABM_GETSTATE, &mut abd) };
    (state as isize & ABS_AUTOHIDE) != 0
}

pub fn set_taskbar_autohide(on: bool) {
    let Some(tray) = taskbar_hwnds().first().copied() else {
        return;
    };
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: tray,
        lParam: LPARAM(if on { ABS_AUTOHIDE } else { ABS_ALWAYSONTOP }),
        ..Default::default()
    };
    unsafe {
        SHAppBarMessage(ABM_SETSTATE, &mut abd);
    }
}

// ---------------------------------------------------------------------------
// Work area (the part of the screen maximized windows may use)
// ---------------------------------------------------------------------------

pub fn work_area() -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut r as *mut RECT as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    r
}

// ---------------------------------------------------------------------------
// Top-level application windows
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct WinInfo {
    pub hwnd: Hwnd,
    pub title: String,
    /// Lower-cased full path of the owning executable.
    pub exe: String,
    /// Explicit AppUserModelID if the window has one (UWP / packaged apps, some desktop apps).
    pub aumid: Option<String>,
    pub minimized: bool,
}

fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn window_title(h: Hwnd) -> String {
    let h = hwnd(h);
    unsafe {
        let len = GetWindowTextLengthW(h);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let n = GetWindowTextW(h, &mut buf);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }
}

fn is_cloaked(h: HWND) -> bool {
    let mut v: u32 = 0;
    unsafe {
        DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut v as *mut u32 as *mut c_void, 4).is_ok()
            && v != 0
    }
}

fn exe_cache() -> &'static Mutex<HashMap<u32, String>> {
    static CACHE: OnceLock<Mutex<HashMap<u32, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn process_exe(pid: u32) -> String {
    if let Some(s) = exe_cache().lock().unwrap().get(&pid) {
        return s.clone();
    }
    let mut out = String::new();
    unsafe {
        if let Ok(hp) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut buf = [0u16; 1024];
            let mut size = buf.len() as u32;
            if QueryFullProcessImageNameW(
                hp,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut size,
            )
            .is_ok()
            {
                out = String::from_utf16_lossy(&buf[..size as usize]).to_lowercase();
            }
            let _ = CloseHandle(hp);
        }
    }
    let mut cache = exe_cache().lock().unwrap();
    if cache.len() > 512 {
        cache.clear();
    }
    cache.insert(pid, out.clone());
    out
}

/// The visible frame of a window in physical screen pixels, without the invisible
/// resize borders and shadow that `GetWindowRect` includes on Windows 10/11.
pub fn window_frame_rect(h: Hwnd) -> Option<[i32; 4]> {
    let mut r = RECT::default();
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd(h),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok()
    };
    if ok && r.right > r.left && r.bottom > r.top {
        return Some([r.left, r.top, r.right, r.bottom]);
    }
    unsafe {
        GetWindowRect(hwnd(h), &mut r).ok()?;
    }
    (r.right > r.left && r.bottom > r.top).then_some([r.left, r.top, r.right, r.bottom])
}

/// Makes a window ignore the mouse completely: clicks go to whatever is underneath,
/// in any process. Needed for effects drawn on top of other apps.
pub fn make_click_through(h: Hwnd) {
    use windows::Win32::UI::WindowsAndMessaging::{SetLayeredWindowAttributes, LWA_ALPHA};
    let wh = hwnd(h);
    unsafe {
        let cur = GetWindowLongPtrW(wh, GWL_EXSTYLE) as u32;
        let want = cur | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0;
        if want != cur {
            SetWindowLongPtrW(wh, GWL_EXSTYLE, want as isize);
        }
        let _ = SetLayeredWindowAttributes(wh, Default::default(), 255, LWA_ALPHA);
    }
}

/// True while the left mouse button is held down.
pub fn left_button_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 }
}

pub fn window_pid(h: Hwnd) -> u32 {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd(h), Some(&mut pid));
    }
    pid
}

struct EnumCtx {
    own_pid: u32,
    out: Vec<HWND>,
}

unsafe extern "system" fn enum_cb(h: HWND, lp: LPARAM) -> BOOL {
    let ctx = &mut *(lp.0 as *mut EnumCtx);
    ctx.out.push(h);
    let _ = ctx.own_pid;
    BOOL(1)
}

fn all_top_level() -> Vec<HWND> {
    let mut ctx = EnumCtx {
        own_pid: 0,
        out: Vec::with_capacity(256),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut EnumCtx as isize));
    }
    ctx.out
}

/// The same filter Alt+Tab uses: visible, unowned, not a tool window, not cloaked.
fn is_app_window(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() {
            return false;
        }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let tool = ex & WS_EX_TOOLWINDOW.0 != 0;
        let appwin = ex & WS_EX_APPWINDOW.0 != 0;
        let owned = GetWindow(h, GW_OWNER)
            .map(|o| !o.is_invalid())
            .unwrap_or(false);
        if (tool || owned) && !appwin {
            return false;
        }
        if ex & WS_EX_NOACTIVATE.0 != 0 && !appwin {
            return false;
        }
        if GetWindowTextLengthW(h) == 0 {
            return false;
        }
        if is_cloaked(h) {
            return false;
        }
        let class = class_name(h);
        !matches!(
            class.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Windows.UI.Core.CoreWindow"
        )
    }
}

/// All user-facing windows, excluding Mirage's own.
pub fn list_app_windows() -> Vec<WinInfo> {
    let me = own_pid();
    let mut out = Vec::new();
    for h in all_top_level() {
        if !is_app_window(h) {
            continue;
        }
        let pid = window_pid(raw(h));
        if pid == me {
            continue;
        }
        let exe = process_exe(pid);
        let aumid = super::shell::window_aumid(raw(h));
        out.push(WinInfo {
            hwnd: raw(h),
            title: window_title(raw(h)),
            exe,
            aumid,
            minimized: unsafe { IsIconic(h).as_bool() },
        });
    }
    out
}

pub fn foreground() -> Hwnd {
    raw(unsafe { GetForegroundWindow() })
}

pub fn is_window(h: Hwnd) -> bool {
    unsafe { IsWindow(Some(hwnd(h))).as_bool() }
}

/// Windows' own answer to "is an exclusive-fullscreen game or a presentation
/// running?". (Its broader "busy" answer is ignored: Windows can report it while the
/// desktop has focus, e.g. right after minimizing a window.)
pub fn fullscreen_app_running() -> bool {
    unsafe {
        match SHQueryUserNotificationState() {
            Ok(s) => s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE,
            Err(_) => false,
        }
    }
}

/// Windows' broader "a full-screen app is in front" answer. Only trusted together with a
/// window that covers its monitor (it can say "busy" for other reasons).
pub fn user_busy() -> bool {
    unsafe { SHQueryUserNotificationState().is_ok_and(|s| s == QUNS_BUSY) }
}

/// A normal app window (the kind Alt+Tab shows), not an overlay or tool window.
pub fn is_real_app_window(h: Hwnd) -> bool {
    h != 0 && is_app_window(hwnd(h))
}

/// One line describing a window, for the log: exe, class, title and rectangle.
pub fn describe_window(h: Hwnd) -> String {
    let wh = hwnd(h);
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(wh, &mut r);
    }
    format!(
        "exe={:?} class={:?} title={:?} rect=[{}, {}, {}, {}]",
        process_exe(window_pid(h)),
        class_name(wh),
        window_title(h),
        r.left,
        r.top,
        r.right,
        r.bottom
    )
}

/// The desktop, a taskbar, or a minimized window: never "fullscreen" or "maximized".
pub fn is_desktop_or_minimized(h: Hwnd) -> bool {
    if h == 0 {
        return true;
    }
    let wh = hwnd(h);
    matches!(
        class_name(wh).as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    ) || unsafe { IsIconic(wh).as_bool() || !IsWindowVisible(wh).as_bool() }
}

/// The monitor a window is on, [left, top, right, bottom].
pub fn window_monitor(h: Hwnd) -> Option<[i32; 4]> {
    unsafe {
        let hm = MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hm, &mut mi).as_bool() {
            return None;
        }
        let r = mi.rcMonitor;
        Some([r.left, r.top, r.right, r.bottom])
    }
}

/// A visible, maximized window (the ☐ button), not the desktop or a taskbar.
pub fn is_maximized(h: Hwnd) -> bool {
    if h == 0 {
        return false;
    }
    let wh = hwnd(h);
    if matches!(
        class_name(wh).as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    ) {
        return false;
    }
    unsafe { IsZoomed(wh).as_bool() && IsWindowVisible(wh).as_bool() && !IsIconic(wh).as_bool() }
}

/// How `h` takes over its monitor, and which monitor that is.
fn cover_of(h: Hwnd) -> Option<(isize, Cover)> {
    let wh = hwnd(h);
    unsafe {
        let zoomed = IsZoomed(wh).as_bool();
        let mut r = RECT::default();
        GetWindowRect(wh, &mut r).ok()?;
        let hm = MonitorFromWindow(wh, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hm, &mut mi).as_bool() {
            return None;
        }
        let m = mi.rcMonitor;
        let title_bar = GetWindowLongPtrW(wh, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        // Asked only when it matters; it is about the app in front, so only for that one.
        let busy = zoomed && title_bar && h == foreground() && user_busy();
        classify([r.left, r.top, r.right, r.bottom], [m.left, m.top, m.right, m.bottom], zoomed, title_bar, busy)
            .map(|c| (hm.0 as isize, c))
    }
}

/// Windows that take over a monitor, whichever window has the focus: a game on one screen stays
/// full screen while you use the other. At most one per monitor; full screen wins.
pub fn covering_windows() -> Vec<(isize, Cover, Hwnd)> {
    let mut found: Vec<(isize, Cover, Hwnd)> = Vec::new();
    let mut add = |h: Hwnd| {
        let Some((monitor, cover)) = cover_of(h) else { return };
        match found.iter_mut().find(|f| f.0 == monitor) {
            Some(f) if f.1 < cover => *f = (monitor, cover, h),
            Some(_) => {}
            None => found.push((monitor, cover, h)),
        }
    };
    // The app in front may not look like an app window at all (games, the lock screen).
    let fg = foreground();
    // Windows' own Alt+Tab and Task View span the screen for a moment.
    let passing = matches!(class_name(hwnd(fg)).as_str(), "#32769" | "XamlExplorerHostIslandWindow" | "MultitaskingViewFrame");
    if !passing && !is_desktop_or_minimized(fg) && window_pid(fg) != own_pid() && !is_dock_overlay(fg) && cover_of(fg).is_some() {
        add(fg);
    }
    for wh in all_top_level() {
        let h = raw(wh);
        // Cheap questions first: this runs whenever a window moves.
        if h == fg || is_desktop_or_minimized(h) || cover_of(h).is_none() || !is_app_window(wh) || window_pid(h) == own_pid() || is_dock_overlay(h) {
            continue;
        }
        // See-through overlays (recording, chat) span the screen without covering it.
        let ex = unsafe { GetWindowLongPtrW(wh, GWL_EXSTYLE) } as u32;
        if ex & WS_EX_TRANSPARENT.0 == 0 {
            add(h);
        }
    }
    found
}

/// Mirage's dock is a see-through window as large as the screen. It is known by its title: its
/// tool-window style comes and goes for a moment whenever Mirage changes the window.
fn is_dock_overlay(h: Hwnd) -> bool {
    window_title(h) == crate::mirage::DOCK_TITLE && process_exe(window_pid(h)).to_lowercase().ends_with("\\mirage.exe")
}

/// A mouse button is held down.
pub fn mouse_pressed() -> bool {
    [VK_LBUTTON, VK_RBUTTON].iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0)
}

/// Find one of Mirage's own windows by its exact title.
pub fn find_own_window(title: &str) -> Option<Hwnd> {
    let me = own_pid();
    all_top_level()
        .into_iter()
        .map(raw)
        .find(|&h| window_pid(h) == me && window_title(h) == title)
}

/// Drop the Windows 11 border / rounded corners that would otherwise frame a transparent window.
pub fn style_overlay_window(h: Hwnd, no_activate: bool) {
    let wh = hwnd(h);
    unsafe {
        let pref = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(
            wh,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const c_void,
            4,
        );
        let none: u32 = 0xFFFF_FFFE; // DWMWA_COLOR_NONE
        let _ = DwmSetWindowAttribute(
            wh,
            DWMWA_BORDER_COLOR,
            &none as *const u32 as *const c_void,
            4,
        );
    }
    ensure_overlay_style(h, no_activate);
}

/// Keeps a Mirage surface out of Alt+Tab and controls whether clicking it takes focus.
/// winit rewrites the extended style whenever it changes a flag, so this is re-checked
/// every frame; it only writes when a bit is wrong.
pub fn ensure_overlay_style(h: Hwnd, no_activate: bool) {
    let wh = hwnd(h);
    unsafe {
        let cur = GetWindowLongPtrW(wh, GWL_EXSTYLE) as u32;
        let mut want = (cur | WS_EX_TOOLWINDOW.0) & !WS_EX_APPWINDOW.0;
        if no_activate {
            want |= WS_EX_NOACTIVATE.0;
        } else {
            want &= !WS_EX_NOACTIVATE.0;
        }
        if want != cur {
            SetWindowLongPtrW(wh, GWL_EXSTYLE, want as isize);
        }
    }
}

/// Move/resize one of our windows in physical pixels.
pub fn place_window(h: Hwnd, x: i32, y: i32, w: i32, hgt: i32, topmost: bool) {
    unsafe {
        let after = if topmost { Some(HWND_TOPMOST) } else { None };
        let mut flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        if !topmost {
            flags |= SWP_NOZORDER;
        }
        let _ = SetWindowPos(hwnd(h), after, x, y, w, hgt, flags);
    }
}

/// The top-level window that holds the desktop icons (Progman, or a WorkerW).
fn desktop_window() -> Option<HWND> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), None).ok();
        if let Some(p) = progman {
            if FindWindowExW(Some(p), None, w!("SHELLDLL_DefView"), None).is_ok() {
                return Some(p);
            }
        }
        let mut after: Option<HWND> = None;
        while let Ok(wk) = FindWindowExW(None, after, w!("WorkerW"), None) {
            if FindWindowExW(Some(wk), None, w!("SHELLDLL_DefView"), None).is_ok() {
                return Some(wk);
            }
            after = Some(wk);
        }
        progman
    }
}

/// Puts a window directly above the desktop icons and under every other window, so
/// it looks like part of the wallpaper. Cheap to call often: it only moves the window
/// when something has slipped in between, or when the position changed.
pub fn place_on_desktop(h: Hwnd, x: i32, y: i32, w: i32, hgt: i32, moved: bool) {
    let wh = hwnd(h);
    unsafe {
        let Some(desk) = desktop_window() else { return };
        let prev = GetWindow(desk, GW_HWNDPREV).ok();
        let flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        if prev == Some(wh) {
            if moved {
                let _ = SetWindowPos(wh, None, x, y, w, hgt, flags | SWP_NOZORDER);
            }
            return;
        }
        // Inserting after `prev` puts us between it and the desktop. If the desktop is
        // on top (Show Desktop), go on top of it.
        let after = prev.unwrap_or(HWND_TOP);
        let mut f = flags;
        if !moved {
            f |= SWP_NOMOVE | SWP_NOSIZE;
        }
        let _ = SetWindowPos(wh, Some(after), x, y, w, hgt, f);
    }
}

// ---------------------------------------------------------------------------
// Activation
// ---------------------------------------------------------------------------

pub fn force_foreground(h: Hwnd) {
    let wh = hwnd(h);
    unsafe {
        if !SetForegroundWindow(wh).as_bool() {
            // Windows only lets the process that received the last input steal focus.
            // A synthetic Alt press satisfies that rule.
            keybd_event(VK_MENU.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
            keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
            let _ = SetForegroundWindow(wh);
        }
        let _ = BringWindowToTop(wh);
    }
}

pub fn activate(h: Hwnd) {
    unsafe {
        if IsIconic(hwnd(h)).as_bool() {
            let _ = ShowWindow(hwnd(h), SW_RESTORE);
        }
    }
    force_foreground(h);
}

pub fn minimize(h: Hwnd) {
    unsafe {
        let _ = ShowWindow(hwnd(h), SW_MINIMIZE);
    }
}

pub fn close_window(h: Hwnd) {
    unsafe {
        let _ = PostMessageW(Some(hwnd(h)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

// ---------------------------------------------------------------------------
// Launching
// ---------------------------------------------------------------------------

pub fn shell_open(target: &str, args: Option<&str>) -> bool {
    let file = HSTRING::from(target);
    let params = HSTRING::from(args.unwrap_or(""));
    let r = unsafe { ShellExecuteW(None, w!("open"), &file, &params, None, SW_SHOWNORMAL) };
    r.0 as isize > 32
}

fn shell_run_hidden(exe: &str, args: &str) -> bool {
    let file = HSTRING::from(exe);
    let params = HSTRING::from(args);
    let r = unsafe { ShellExecuteW(None, w!("open"), &file, &params, None, SW_HIDE) };
    r.0 as isize > 32
}

/// Launch anything listed in Start's "All apps" (desktop or Store app).
pub fn launch_appsfolder(parsing_name: &str) -> bool {
    shell_open(&format!("shell:AppsFolder\\{parsing_name}"), None)
        || shell_open(
            "explorer.exe",
            Some(&format!("shell:AppsFolder\\{parsing_name}")),
        )
}

pub fn reveal_in_explorer(path: &str) {
    shell_open("explorer.exe", Some(&format!("/select,\"{path}\"")));
}

pub fn open_recycle_bin() {
    shell_open("shell:RecycleBinFolder", None);
}

pub fn empty_recycle_bin() {
    use windows::Win32::UI::Shell::{SHEmptyRecycleBinW, SHERB_NOSOUND};
    unsafe {
        let _ = SHEmptyRecycleBinW(None, None, SHERB_NOSOUND);
    }
}

// ---------------------------------------------------------------------------
// Synthetic key presses (Win+A quick settings, Win+N notifications, etc.)
// ---------------------------------------------------------------------------

pub fn send_chord(keys: &[u16]) {
    let mk = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let mut inputs: Vec<INPUT> = keys.iter().map(|&k| mk(k, false)).collect();
    inputs.extend(keys.iter().rev().map(|&k| mk(k, true)));
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

pub const VK_WIN: u16 = 0x5B;
pub fn open_notification_center() {
    send_chord(&[VK_WIN, b'N' as u16]);
}

// ---------------------------------------------------------------------------
// Native popup menus (they can extend outside our small windows)
// ---------------------------------------------------------------------------

pub enum MenuItem {
    Item {
        id: u32,
        label: String,
        enabled: bool,
        checked: bool,
    },
    Separator,
    Sub {
        label: String,
        items: Vec<MenuItem>,
    },
}

impl MenuItem {
    pub fn item(id: u32, label: impl Into<String>) -> Self {
        MenuItem::Item {
            id,
            label: label.into(),
            enabled: true,
            checked: false,
        }
    }
    pub fn check(id: u32, label: impl Into<String>, checked: bool) -> Self {
        MenuItem::Item {
            id,
            label: label.into(),
            enabled: true,
            checked,
        }
    }
    pub fn disabled(label: impl Into<String>) -> Self {
        MenuItem::Item {
            id: 0,
            label: label.into(),
            enabled: false,
            checked: false,
        }
    }
}

fn build_menu(items: &[MenuItem]) -> HMENU {
    unsafe {
        let menu = CreatePopupMenu().unwrap_or_default();
        for it in items {
            match it {
                MenuItem::Separator => {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
                }
                MenuItem::Item {
                    id,
                    label,
                    enabled,
                    checked,
                } => {
                    let mut flags = MF_STRING;
                    if !enabled {
                        flags |= MF_GRAYED;
                    }
                    if *checked {
                        flags |= MF_CHECKED;
                    }
                    let text = HSTRING::from(label.replace('&', "&&").as_str());
                    let _ = AppendMenuW(menu, flags, *id as usize, &text);
                }
                MenuItem::Sub { label, items } => {
                    let sub = build_menu(items);
                    let text = HSTRING::from(label.as_str());
                    let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, &text);
                }
            }
        }
        menu
    }
}

/// Shows a menu at physical screen coordinates and returns the chosen id.
pub fn popup_menu(
    owner: Hwnd,
    items: &[MenuItem],
    x: i32,
    y: i32,
    open_upwards: bool,
) -> Option<u32> {
    unsafe {
        let menu = build_menu(items);
        let owner_h = hwnd(owner);
        let _ = SetForegroundWindow(owner_h);
        let mut flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_LEFTALIGN;
        flags |= if open_upwards {
            TPM_BOTTOMALIGN
        } else {
            TPM_TOPALIGN
        };
        let cmd = TrackPopupMenuEx(menu, flags.0, x, y, owner_h, None);
        let _ = PostMessageW(Some(owner_h), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        let id = cmd.0 as u32;
        (id != 0).then_some(id)
    }
}

/// Opts native menus into dark mode (undocumented uxtheme ordinals 135/136, harmless if missing).
pub fn set_menu_theme(dark: bool) {
    unsafe {
        let Ok(lib) = LoadLibraryW(w!("uxtheme.dll")) else {
            return;
        };
        if let Some(f) = GetProcAddress(lib, PCSTR(135 as *const u8)) {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set_mode(if dark { 2 } else { 3 });
        }
        if let Some(f) = GetProcAddress(lib, PCSTR(136 as *const u8)) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(f);
            flush();
        }
    }
}

// ---------------------------------------------------------------------------
// Dialogs
// ---------------------------------------------------------------------------

/// Deletes `path` a few seconds after this process exits (used to remove mirage.exe).
pub fn delete_after_exit(path: &std::path::Path) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = std::process::Command::new("cmd.exe");
        cmd.arg("/C").raw_arg(format!(
            "ping -n 4 127.0.0.1 >nul & del /f /q \"{}\"",
            path.display()
        ));
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
        let _ = cmd.spawn();
    }
    #[cfg(not(target_os = "windows"))]
    let _ = path;
}

pub fn confirm(title: &str, text: &str) -> bool {
    let t = HSTRING::from(title);
    let m = HSTRING::from(text);
    unsafe {
        MessageBoxW(
            None,
            &m,
            &t,
            MB_OKCANCEL | MB_ICONQUESTION | MB_TOPMOST | MB_SETFOREGROUND,
        ) == IDOK
    }
}

pub fn message(title: &str, text: &str) {
    let t = HSTRING::from(title);
    let m = HSTRING::from(text);
    unsafe {
        MessageBoxW(
            None,
            &m,
            &t,
            MB_OK | MB_ICONINFORMATION | MB_TOPMOST | MB_SETFOREGROUND,
        );
    }
}

// ---------------------------------------------------------------------------
// Power & session
// ---------------------------------------------------------------------------

pub fn lock() {
    unsafe {
        let _ = LockWorkStation();
    }
}
pub fn sleep() {
    unsafe {
        SetSuspendState(0, 0, 0);
    }
}
pub fn restart() {
    shell_run_hidden("shutdown.exe", "/r /t 0");
}
pub fn shut_down() {
    shell_run_hidden("shutdown.exe", "/s /t 0");
}
pub fn sign_out() {
    unsafe {
        let _ = ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_MINOR_OTHER);
    }
}

/// (percent, charging). None on desktops without a battery.
pub fn battery() -> Option<(u8, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe {
        GetSystemPowerStatus(&mut s).ok()?;
    }
    if s.BatteryFlag & 128 != 0 || s.BatteryLifePercent == 255 {
        return None;
    }
    Some((s.BatteryLifePercent, s.ACLineStatus == 1))
}

// ---------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

pub fn exe_path() -> String {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(None, &mut buf) };
    String::from_utf16_lossy(&buf[..n as usize])
}

pub fn set_start_with_windows(on: bool) {
    let key = HSTRING::from(RUN_KEY);
    unsafe {
        if on {
            let value = wide(&format!("\"{}\"", exe_path()));
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &key,
                w!("Mirage"),
                REG_SZ.0,
                Some(value.as_ptr() as *const c_void),
                (value.len() * 2) as u32,
            );
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, w!("Mirage"));
        }
    }
}

pub fn starts_with_windows() -> bool {
    let key = HSTRING::from(RUN_KEY);
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            w!("Mirage"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
    };
    r.is_ok()
        && from_wide(&buf)
            .to_lowercase()
            .contains(&exe_path().to_lowercase())
}

/// Whether Windows is set to dark mode for apps.
pub fn system_dark_mode() -> bool {
    let mut v: u32 = 1;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    r.is_ok() && v == 0
}

// ---------------------------------------------------------------------------
// Global hotkey
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HotkeySpec {
    pub mods: u32,
    pub vk: u32,
}

pub fn hotkey_mods(ctrl: bool, alt: bool, shift: bool, win: bool) -> u32 {
    let mut m = HOT_KEY_MODIFIERS(0);
    if ctrl {
        m |= MOD_CONTROL;
    }
    if alt {
        m |= MOD_ALT;
    }
    if shift {
        m |= MOD_SHIFT;
    }
    if win {
        m |= MOD_WIN;
    }
    m.0
}

pub fn key_to_vk(name: &str) -> Option<u32> {
    let n = name.trim().to_ascii_uppercase();
    match n.as_str() {
        "SPACE" => Some(0x20),
        "TAB" => Some(0x09),
        "`" | "BACKTICK" => Some(0xC0),
        _ if n.len() == 1 && n.chars().all(|c| c.is_ascii_alphanumeric()) => {
            Some(n.as_bytes()[0] as u32)
        }
        _ if n.starts_with('F') => n[1..]
            .parse::<u32>()
            .ok()
            .filter(|f| (1..=24).contains(f))
            .map(|f| 0x6F + f),
        _ => None,
    }
}

const WM_REBIND: u32 = WM_APP + 1;
const HOTKEY_ID: i32 = 0x4D49; // "MI"

/// Runs a message loop on its own thread. Returns the thread id so the hotkey can be rebound.
pub fn spawn_hotkey_thread(
    spec: Arc<Mutex<Option<HotkeySpec>>>,
    on_fire: impl Fn() + Send + 'static,
) -> u32 {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("mirage-hotkey".into())
        .spawn(move || unsafe {
            let mut msg = MSG::default();
            // Force creation of this thread's message queue before publishing its id.
            let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
            let _ = tx.send(GetCurrentThreadId());
            let register = |spec: &Option<HotkeySpec>| {
                let _ = UnregisterHotKey(None, HOTKEY_ID);
                if let Some(s) = spec {
                    let _ = RegisterHotKey(
                        None,
                        HOTKEY_ID,
                        HOT_KEY_MODIFIERS(s.mods) | MOD_NOREPEAT,
                        s.vk,
                    );
                }
            };
            register(&spec.lock().unwrap());
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                match msg.message {
                    WM_HOTKEY => on_fire(),
                    WM_REBIND => register(&spec.lock().unwrap()),
                    _ => {}
                }
            }
        })
        .expect("spawn hotkey thread");
    rx.recv().unwrap_or(0)
}

pub fn rebind_hotkey(thread_id: u32) {
    unsafe {
        let _ = PostThreadMessageW(thread_id, WM_REBIND, WPARAM(0), LPARAM(0));
    }
}

// ---------------------------------------------------------------------------
// Single instance
// ---------------------------------------------------------------------------

/// Returns false if another Mirage is already running.
pub fn acquire_single_instance() -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;
    unsafe {
        let Ok(h) = CreateMutexW(None, true, w!("Local\\MirageDesktopShell")) else {
            return false;
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Not ours: let go so a later retry sees it vanish when the owner exits.
            let _ = CloseHandle(h);
            return false;
        }
        // Keep the handle on purpose: it must live as long as the process.
        true
    }
}

/// Asks another running Mirage to close (it restores the taskbar and saves first).
/// Path of the program that owns the (other process's) top-level window titled `title`.
pub fn exe_of_window_titled(title: &str) -> Option<String> {
    let me = own_pid();
    all_top_level().into_iter().map(raw).find_map(|h| {
        (window_pid(h) != me && window_title(h) == title)
            .then(|| process_exe(window_pid(h)))
            .filter(|e| !e.is_empty())
    })
}

pub fn close_other_instance(dock_title: &str) {
    let me = own_pid();
    for h in all_top_level() {
        let r = raw(h);
        if window_pid(r) != me && window_title(r) == dock_title {
            unsafe {
                let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// Gives the screen back to the Windows taskbar (used on exit / crash recovery).
pub fn reset_work_area() {
    let m = primary_monitor();
    let mut r = RECT {
        left: m.x,
        top: m.y,
        right: m.x + m.w,
        bottom: m.y + m.h,
    };
    if taskbar_visible() && !taskbar_autohide() {
        if let Some(t) = taskbar_hwnds().first() {
            let mut tr = RECT::default();
            if unsafe { GetWindowRect(*t, &mut tr) }.is_ok() {
                if tr.right - tr.left >= tr.bottom - tr.top {
                    if tr.top <= m.y {
                        r.top = tr.bottom;
                    } else {
                        r.bottom = tr.top;
                    }
                } else if tr.left <= m.x {
                    r.left = tr.right;
                } else {
                    r.right = tr.left;
                }
            }
        }
    }
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_SETWORKAREA,
            0,
            Some(&mut r as *mut RECT as *mut c_void),
            SPIF_SENDCHANGE,
        );
    }
}

// ---------------------------------------------------------------------------
// AppBar registration: Explorer then keeps maximized windows clear of us itself,
// instead of Mirage overwriting the work area (which broadcasts to every app).
// ---------------------------------------------------------------------------

pub const EDGE_LEFT: u32 = 0;
pub const EDGE_TOP: u32 = 1;
pub const EDGE_RIGHT: u32 = 2;
pub const EDGE_BOTTOM: u32 = 3;

fn appbars() -> &'static Mutex<std::collections::HashSet<Hwnd>> {
    static SET: OnceLock<Mutex<std::collections::HashSet<Hwnd>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

fn appbar_data(h: Hwnd) -> APPBARDATA {
    APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd(h),
        uCallbackMessage: WM_APP + 0x40,
        ..Default::default()
    }
}

/// Reserves `thickness` physical pixels along `edge` of the primary monitor for window `h`.
pub fn appbar_reserve(h: Hwnd, edge: u32, thickness: i32) {
    use windows::Win32::UI::Shell::{ABM_NEW, ABM_QUERYPOS, ABM_SETPOS};
    let m = primary_monitor();
    let mut abd = appbar_data(h);
    unsafe {
        if appbars().lock().unwrap().insert(h) {
            SHAppBarMessage(ABM_NEW, &mut abd);
        }
        abd.uEdge = edge;
        abd.rc = RECT {
            left: m.x,
            top: m.y,
            right: m.x + m.w,
            bottom: m.y + m.h,
        };
        match edge {
            EDGE_TOP => abd.rc.bottom = abd.rc.top + thickness,
            EDGE_BOTTOM => abd.rc.top = abd.rc.bottom - thickness,
            EDGE_LEFT => abd.rc.right = abd.rc.left + thickness,
            _ => abd.rc.left = abd.rc.right - thickness,
        }
        SHAppBarMessage(ABM_QUERYPOS, &mut abd);
        // Explorer may have nudged the rect past other bars; keep our thickness.
        match edge {
            EDGE_TOP => abd.rc.bottom = abd.rc.top + thickness,
            EDGE_BOTTOM => abd.rc.top = abd.rc.bottom - thickness,
            EDGE_LEFT => abd.rc.right = abd.rc.left + thickness,
            _ => abd.rc.left = abd.rc.right - thickness,
        }
        SHAppBarMessage(ABM_SETPOS, &mut abd);
    }
}

pub fn appbar_release(h: Hwnd) {
    use windows::Win32::UI::Shell::ABM_REMOVE;
    if appbars().lock().unwrap().remove(&h) {
        let mut abd = appbar_data(h);
        unsafe {
            SHAppBarMessage(ABM_REMOVE, &mut abd);
        }
    }
}

pub fn appbar_release_all() {
    let all: Vec<Hwnd> = appbars().lock().unwrap().iter().copied().collect();
    for h in all {
        appbar_release(h);
    }
}

/// Restricts where a window draws and receives clicks to the union of `rects`
/// (physical px, window-relative). Everything outside is click-through without making
/// the window "layered", which would force OpenGL drawing onto a slow path.
pub fn set_window_region(h: Hwnd, rects: &[[i32; 4]]) {
    use windows::Win32::Graphics::Gdi::{
        CombineRgn, CreateRectRgn, DeleteObject, SetWindowRgn, HGDIOBJ, RGN_OR,
    };
    unsafe {
        let total = CreateRectRgn(0, 0, 0, 0);
        for r in rects {
            let part = CreateRectRgn(r[0], r[1], r[2], r[3]);
            CombineRgn(Some(total), Some(total), Some(part), RGN_OR);
            let _ = DeleteObject(HGDIOBJ(part.0));
        }
        SetWindowRgn(hwnd(h), Some(total), true);
    }
}

/// Primary display refresh rate in Hz.
pub fn refresh_rate() -> u32 {
    use windows::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS};
    let mut dm = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let ok = unsafe { EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut dm).as_bool() };
    if ok && dm.dmDisplayFrequency > 1 {
        dm.dmDisplayFrequency.clamp(30, 500)
    } else {
        60
    }
}

/// A downscaled RGBA copy of part of the screen (physical px), for a blurred backdrop.
pub fn capture_screen(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    out_w: i32,
    out_h: i32,
) -> Option<(Vec<u8>, usize, usize)> {
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
        ReleaseDC, SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, DIB_RGB_COLORS, HALFTONE, HGDIOBJ, SRCCOPY,
    };
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, out_w, out_h);
        let old = SelectObject(mem, HGDIOBJ(bmp.0));
        SetStretchBltMode(mem, HALFTONE);
        let ok = StretchBlt(mem, 0, 0, out_w, out_h, Some(screen), x, y, w, h, SRCCOPY).as_bool();
        SelectObject(mem, old);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: out_w,
                biHeight: -out_h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (out_w * out_h * 4) as usize];
        let lines = GetDIBits(
            mem,
            bmp,
            0,
            out_h as u32,
            Some(px.as_mut_ptr() as *mut c_void),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        if !ok || lines == 0 {
            return None;
        }
        for p in px.chunks_exact_mut(4) {
            p.swap(0, 2);
            p[3] = 255;
        }
        Some((px, out_w as usize, out_h as usize))
    }
}

// ---------------------------------------------------------------------------
// Registry reading (used to find installed programs and Steam)
// ---------------------------------------------------------------------------

pub enum Hive {
    CurrentUser,
    LocalMachine,
}

fn open_key(
    hive: &Hive,
    path: &str,
    wow64_32: bool,
) -> Option<windows::Win32::System::Registry::HKEY> {
    use windows::Win32::System::Registry::{
        RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
    };
    let root = match hive {
        Hive::CurrentUser => HKEY_CURRENT_USER,
        Hive::LocalMachine => HKEY_LOCAL_MACHINE,
    };
    let mut key = HKEY::default();
    let flags = KEY_READ
        | if wow64_32 {
            KEY_WOW64_32KEY
        } else {
            KEY_WOW64_64KEY
        };
    let r = unsafe { RegOpenKeyExW(root, &HSTRING::from(path), Some(0), flags, &mut key) };
    r.is_ok().then_some(key)
}

/// Names of the subkeys of `path`.
pub fn reg_subkeys(hive: Hive, path: &str, wow64_32: bool) -> Vec<String> {
    use windows::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW};
    let mut out = Vec::new();
    let Some(key) = open_key(&hive, path, wow64_32) else {
        return out;
    };
    unsafe {
        for i in 0.. {
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            if RegEnumKeyExW(
                key,
                i,
                Some(PWSTR(buf.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        let _ = RegCloseKey(key);
    }
    out
}

/// A string value (REG_SZ / REG_EXPAND_SZ, expanded).
pub fn reg_string(hive: Hive, path: &str, value: &str, wow64_32: bool) -> Option<String> {
    use windows::Win32::System::Registry::{RegCloseKey, RRF_RT_REG_EXPAND_SZ};
    let key = open_key(&hive, path, wow64_32)?;
    let mut buf = vec![0u16; 2048];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            key,
            None,
            &HSTRING::from(value),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
    };
    unsafe {
        let _ = RegCloseKey(key);
    }
    r.is_ok().then(|| from_wide(&buf)).filter(|s| !s.is_empty())
}

pub fn reg_dword(hive: Hive, path: &str, value: &str, wow64_32: bool) -> Option<u32> {
    use windows::Win32::System::Registry::RegCloseKey;
    let key = open_key(&hive, path, wow64_32)?;
    let mut v: u32 = 0;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(
            key,
            None,
            &HSTRING::from(value),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    unsafe {
        let _ = RegCloseKey(key);
    }
    r.is_ok().then_some(v)
}

/// Downloads a URL to a file using Windows' own networking (proxy and TLS settings).
pub fn download(url: &str, dest: &std::path::Path) -> bool {
    use windows::Win32::System::Com::Urlmon::URLDownloadToFileW;
    if let Some(dir) = dest.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = dest.with_extension("part");
    let ok = unsafe {
        URLDownloadToFileW(
            None,
            &HSTRING::from(url),
            &HSTRING::from(tmp.to_string_lossy().as_ref()),
            0,
            None,
        )
        .is_ok()
    };
    if ok
        && std::fs::metadata(&tmp)
            .map(|m| m.len() > 0)
            .unwrap_or(false)
    {
        std::fs::rename(&tmp, dest).is_ok()
    } else {
        let _ = std::fs::remove_file(&tmp);
        false
    }
}
