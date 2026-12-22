//! Win32 window plumbing: one window class for every shell surface, the message IDs,
//! and the dispatcher that routes messages into the single `Shell` on the UI thread.
//!
//! Re-entrancy: Win32 calls made while handling a message (ShowWindow, SetWindowPos,
//! menus…) can synchronously send *other* messages to our windows. While the shell is
//! borrowed those get default handling, except the few we must not lose, which are
//! re-posted. Anything that runs a modal loop (native menus) is queued with
//! [`after`] and runs once the borrow has ended.

use std::cell::RefCell;

use sivix_compositor::WindowTarget;
use sivix_platform::sys;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::shell::Shell;

/// Not exported by `WindowsAndMessaging` in windows 0.101 (it lives with the Controls
/// bindings); without this a `WM_MOUSELEAVE =>` match arm would silently bind a variable.
pub const WM_MOUSELEAVE: u32 = 0x02A3;

pub const WM_FRAME: u32 = WM_APP + 1;
pub const WM_SERVICES: u32 = WM_APP + 2;
pub const WM_WINEVENT: u32 = WM_APP + 3;
pub const WM_APPBAR: u32 = WM_APP + 4;
pub const WM_APPS: u32 = WM_APP + 5;
pub const WM_REACTIVATE: u32 = WM_APP + 6;
pub const WM_REBUILD: u32 = WM_APP + 7;
pub const WM_QUIT_SHELL: u32 = WM_APP + 8;
/// Restart with the current config (e.g. after setup was run again).
pub const WM_RESTART_SHELL: u32 = WM_APP + 9;
/// A lone tap of the Windows key (from the keyboard hook): toggle the overview.
pub const WM_SUPER: u32 = WM_APP + 10;
/// A widgets worker thread (weather, media) has something new.
pub const WM_WIDGETS: u32 = WM_APP + 11;
/// The Linux desktop finished starting (wparam 1) or failed (0).
pub const WM_LINUX: u32 = WM_APP + 12;
/// `SivixOS.exe --linux` (the Linux Desktop shortcut): open the Linux desktop.
pub const WM_OPEN_LINUX: u32 = WM_APP + 13;
/// Linux menu worker finished: wParam 0/1 = start failed/ok, 2/3 = pause ok/failed, 4/5 = not running/running.
pub const WM_LINUX_POWER: u32 = WM_APP + 14;

pub const TIMER_CLOCK: usize = 1;
pub const TIMER_WINDOWS: usize = 2;
pub const TIMER_DISPLAY: usize = 3;
pub const TIMER_OVERLAY: usize = 4;
pub const TIMER_DASH: usize = 5;
pub const TIMER_CORNER: usize = 6;
pub const TIMER_WIDGETS: usize = 7;
/// Re-checks whether an app is fullscreen, in case a window event was missed.
pub const TIMER_FULLSCREEN: usize = 8;
/// Drives the glow/trail drawn around a dragged app window.
pub const TIMER_DRAGFX: usize = 9;
/// While Linux is full screen: keeps Remote Desktop's own connection bar hidden.
pub const TIMER_LINUXBAR: usize = 10;
/// While a maximized app hides the bar: is the pointer resting against the top edge?
pub const TIMER_EDGE: usize = 11;

const CLASS: PCWSTR = w!("SivixShellSurface");

thread_local! {
    pub static SHELL: RefCell<Option<Shell>> = const { RefCell::new(None) };
    static AFTER: RefCell<Vec<Box<dyn FnOnce()>>> = const { RefCell::new(Vec::new()) };
}

/// Run `f` after the current message has been handled (outside the shell borrow).
pub fn after(f: impl FnOnce() + 'static) {
    AFTER.with(|a| a.borrow_mut().push(Box::new(f)));
}

/// Borrow the shell from inside an [`after`] closure.
pub fn with_shell<R>(f: impl FnOnce(&mut Shell) -> R) -> Option<R> {
    SHELL.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let setup = crate::setup::dispatch(h, msg, wp, lp);
    let handled = if let Some(r) = setup {
        r
    } else {
        SHELL.with(|s| match s.try_borrow_mut() {
            Ok(mut g) => g.as_mut().and_then(|shell| shell.handle(h, msg, wp, lp)),
            Err(_) => {
                // Busy (we were called from inside the shell). Don't lose these:
                match msg {
                    WM_ACTIVATE => {
                        let _ = PostMessageW(Some(h), WM_REACTIVATE, wp, lp);
                    }
                    WM_FRAME | WM_SERVICES | WM_APPS | WM_WINEVENT | WM_SUPER => {
                        let _ = PostMessageW(Some(h), msg, wp, lp);
                    }
                    _ => {}
                }
                None
            }
        })
    };
    // Drain deferred work now that no borrow is held.
    loop {
        let next = AFTER.with(|a| {
            let mut a = a.borrow_mut();
            (!a.is_empty()).then(|| a.remove(0))
        });
        match next {
            Some(f) => f(),
            None => break,
        }
    }
    match handled {
        Some(r) => r,
        None => DefWindowProcW(h, msg, wp, lp),
    }
}

pub fn register_class() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let mut first = false;
    ONCE.call_once(|| first = true);
    if !first {
        return;
    }
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Bars, Dash, labels: clicking never takes focus from the user's app.
    NoActivate,
    /// Popovers: take focus (keyboard, click-outside-to-close), like GNOME's menus.
    Activating,
    /// Desktop widgets: not topmost, never takes focus; sits just above the wallpaper
    /// and below every app window.
    Desktop,
    /// Effects drawn over other apps: topmost, never takes focus, and the mouse passes
    /// straight through to whatever is underneath.
    ClickThrough,
}

/// The window the wallpaper and desktop icons live in. A widget placed right above it
/// is over the wallpaper and under everything else.
fn desktop_anchor() -> HWND {
    unsafe {
        FindWindowW(w!("Progman"), PCWSTR::null()).unwrap_or(HWND_BOTTOM)
    }
}

/// A borderless, DComp-only, topmost tool window at physical rect `r`.
pub struct Surface {
    pub hwnd: HWND,
    pub target: WindowTarget,
    /// Physical pixels, screen coordinates.
    pub rect: [i32; 4],
    pub scale: f32,
    desktop: bool,
}

impl Surface {
    pub fn create(
        gpu: &sivix_compositor::Gpu,
        title: &str,
        kind: Kind,
        r: [i32; 4],
        scale: f32,
    ) -> windows::core::Result<Self> {
        unsafe {
            let mut ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW;
            if kind != Kind::Desktop {
                ex |= WS_EX_TOPMOST;
            }
            if kind != Kind::Activating {
                ex |= WS_EX_NOACTIVATE;
            }
            if kind == Kind::ClickThrough {
                // Must be set when the window is created: DirectComposition ties the
                // window's content to its styles from the start.
                ex |= WS_EX_LAYERED | WS_EX_TRANSPARENT;
            }
            let hwnd = CreateWindowExW(
                ex,
                CLASS,
                &windows::core::HSTRING::from(title),
                WS_POPUP,
                r[0],
                r[1],
                r[2] - r[0],
                r[3] - r[1],
                None,
                None,
                GetModuleHandleW(None).ok().map(|m| m.into()),
                None,
            )?;
            if kind == Kind::ClickThrough {
                let _ = SetLayeredWindowAttributes(
                    hwnd,
                    windows::Win32::Foundation::COLORREF(0),
                    255,
                    LWA_ALPHA,
                );
            }
            sys::style_overlay_window(sys::raw(hwnd), kind != Kind::Activating);
            // DWM's own show/hide window animations would fight ours.
            let on: i32 = 1;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                &on as *const i32 as *const _,
                4,
            );
            let target = WindowTarget::new(gpu, hwnd)?;
            Ok(Self {
                hwnd,
                target,
                rect: r,
                scale,
                desktop: kind == Kind::Desktop,
            })
        }
    }

    pub fn w(&self) -> i32 {
        self.rect[2] - self.rect[0]
    }
    pub fn h(&self) -> i32 {
        self.rect[3] - self.rect[1]
    }

    fn z(&self) -> HWND {
        if self.desktop {
            desktop_anchor()
        } else {
            HWND_TOPMOST
        }
    }

    /// Put a desktop surface back just above the wallpaper (clicking the desktop
    /// raises it over us).
    pub fn restack(&self) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(self.z()),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn place(&mut self, r: [i32; 4]) {
        self.rect = r;
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(self.z()),
                r[0],
                r[1],
                r[2] - r[0],
                r[3] - r[1],
                SWP_NOACTIVATE,
            );
        }
    }

    /// Moves without resizing or restacking: the cheap call, for every frame.
    pub fn move_to(&mut self, x: i32, y: i32) {
        let (w, h) = (self.w(), self.h());
        self.rect = [x, y, x + w, y + h];
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW);
        }
    }

    pub fn show(&self, activate: bool) {
        unsafe {
            let _ = ShowWindow(
                self.hwnd,
                if activate { SW_SHOW } else { SW_SHOWNOACTIVATE },
            );
            let _ = SetWindowPos(
                self.hwnd,
                Some(self.z()),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            if activate {
                let _ = SetForegroundWindow(self.hwnd);
            }
        }
    }

    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }

    /// Only these rectangles (window-relative, physical px) are drawn and clickable;
    /// clicks elsewhere go to whatever is underneath, in any process.
    pub fn set_hit_region(&self, rects: &[[i32; 4]]) {
        sys::set_window_region(sys::raw(self.hwnd), rects);
    }

    /// Ask for one WM_MOUSELEAVE when the pointer leaves.
    pub fn track_leave(&self) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
        };
        let mut t = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.hwnd,
            dwHoverTime: 0,
        };
        unsafe {
            let _ = TrackMouseEvent(&mut t);
        }
    }
}

/// A topmost, click-through window with no content of its own, for DWM live window
/// copies (thumbnails). It draws nothing itself, so everything outside the copies is
/// see-through, and the mouse passes through it to whatever is underneath.
pub struct CopyHost {
    pub hwnd: HWND,
    pub rect: [i32; 4],
}

impl CopyHost {
    pub fn create(title: &str) -> windows::core::Result<Self> {
        unsafe {
            let ex = WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_TOOLWINDOW
                | WS_EX_TOPMOST
                | WS_EX_NOACTIVATE
                | WS_EX_LAYERED
                | WS_EX_TRANSPARENT;
            let r = [0, 0, 64, 64];
            let hwnd = CreateWindowExW(
                ex,
                CLASS,
                &windows::core::HSTRING::from(title),
                WS_POPUP,
                r[0],
                r[1],
                r[2] - r[0],
                r[3] - r[1],
                None,
                None,
                GetModuleHandleW(None).ok().map(|m| m.into()),
                None,
            )?;
            let _ = SetLayeredWindowAttributes(hwnd, windows::Win32::Foundation::COLORREF(0), 255, LWA_ALPHA);
            sys::style_overlay_window(sys::raw(hwnd), true);
            let on: i32 = 1;
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, &on as *const i32 as *const _, 4);
            Ok(Self { hwnd, rect: r })
        }
    }

    /// Moves without resizing or restacking: the cheap call, for every frame.
    pub fn move_to(&mut self, x: i32, y: i32) {
        let (w, h) = (self.rect[2] - self.rect[0], self.rect[3] - self.rect[1]);
        self.rect = [x, y, x + w, y + h];
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW);
        }
    }

    /// Moves, sizes and puts the window on top (or just under `above`).
    pub fn place(&mut self, r: [i32; 4], above: Option<HWND>) {
        self.rect = r;
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(above.unwrap_or(HWND_TOPMOST)),
                r[0],
                r[1],
                r[2] - r[0],
                r[3] - r[1],
                SWP_NOACTIVATE,
            );
        }
    }

    pub fn show(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }
}

impl Drop for CopyHost {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// The invisible message-only-style window that owns timers, hooks and broadcasts.
/// (A real top-level window, because WM_SETTINGCHANGE / TaskbarCreated / power
/// broadcasts don't reach message-only windows.)
pub fn create_message_window() -> windows::core::Result<HWND> {
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS,
            &windows::core::HSTRING::from(sivix_core::SHELL_MSG_WINDOW),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            GetModuleHandleW(None).ok().map(|m| m.into()),
            None,
        )
    }
}

/// Client-area mouse position (physical px) from a mouse message's lParam.
pub fn mouse_xy(lp: LPARAM) -> (i32, i32) {
    let x = (lp.0 & 0xffff) as u16 as i16 as i32;
    let y = ((lp.0 >> 16) & 0xffff) as u16 as i16 as i32;
    (x, y)
}

pub fn set_timer(h: HWND, id: usize, ms: u32) {
    unsafe {
        SetTimer(Some(h), id, ms.max(1), None);
    }
}

pub fn kill_timer(h: HWND, id: usize) {
    unsafe {
        let _ = KillTimer(Some(h), id);
    }
}

pub fn post(h: HWND, msg: u32) {
    unsafe {
        let _ = PostMessageW(Some(h), msg, WPARAM(0), LPARAM(0));
    }
}
