//! Out-of-context WinEvent hooks, so the shell *reacts* to windows opening, closing,
//! moving and gaining focus instead of polling. Callbacks run on the thread that set
//! the hook (our UI thread, inside its message loop), so they only post a message.

use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, PostMessageW, CHILDID_SELF, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_DESTROY,
    EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_UNCLOAKED,
    EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART,
    EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART, GA_ROOT, OBJID_WINDOW, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS,
};

use crate::sys::{raw, Hwnd};

/// What changed, as posted to the shell's message window (wParam).
pub const KIND_WINDOWS: usize = 1; // a top-level window appeared/disappeared/cloaked
pub const KIND_FOREGROUND: usize = 2;
pub const KIND_GEOMETRY: usize = 3; // foreground window moved/resized/minimized/restored
pub const KIND_MOVE_START: usize = 4; // the user started dragging/resizing a window
pub const KIND_MOVE_END: usize = 5; // ...and let go

static TARGET: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicU32 = AtomicU32::new(0);
/// Window whose LOCATIONCHANGE events we care about (the foreground one).
static WATCHED: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 || hwnd.is_invalid() {
        return;
    }
    let kind = match event {
        EVENT_SYSTEM_FOREGROUND => KIND_FOREGROUND,
        EVENT_SYSTEM_MOVESIZESTART => KIND_MOVE_START,
        EVENT_SYSTEM_MOVESIZEEND => KIND_MOVE_END,
        EVENT_SYSTEM_MINIMIZESTART | EVENT_SYSTEM_MINIMIZEEND => KIND_GEOMETRY,
        EVENT_OBJECT_LOCATIONCHANGE => {
            if raw(hwnd) != WATCHED.load(Ordering::Relaxed) {
                return;
            }
            KIND_GEOMETRY
        }
        _ => {
            // Only top-level windows matter for the Dash; child controls showing and
            // hiding are the bulk of these events.
            if GetAncestor(hwnd, GA_ROOT) != hwnd {
                return;
            }
            KIND_WINDOWS
        }
    };
    let target = TARGET.load(Ordering::Relaxed);
    let _ = PostMessageW(
        Some(crate::sys::hwnd(target)),
        MESSAGE.load(Ordering::Relaxed),
        windows::Win32::Foundation::WPARAM(kind),
        windows::Win32::Foundation::LPARAM(raw(hwnd)),
    );
}

pub struct Hooks {
    global: Vec<HWINEVENTHOOK>,
    location: Option<HWINEVENTHOOK>,
}

impl Hooks {
    /// Starts listening; events arrive as `message` on `target` (wParam = KIND_*, lParam = hwnd).
    pub fn install(target: Hwnd, message: u32) -> Self {
        TARGET.store(target, Ordering::Relaxed);
        MESSAGE.store(message, Ordering::Relaxed);
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND), // adjacent: start, end
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE), // DESTROY, SHOW, HIDE are adjacent
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ];
        let global = ranges
            .iter()
            .map(|&(a, b)| unsafe { SetWinEventHook(a, b, None, Some(on_event), 0, 0, flags) })
            .filter(|h| !h.is_invalid())
            .collect();
        Self {
            global,
            location: None,
        }
    }

    /// LOCATIONCHANGE is very chatty system-wide, so it's only hooked for the process
    /// that owns the foreground window, and filtered to that one window.
    pub fn watch_location_of(&mut self, window: Hwnd) {
        if let Some(h) = self.location.take() {
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
        WATCHED.store(window, Ordering::Relaxed);
        if window == 0 {
            return;
        }
        let pid = crate::sys::window_pid(window);
        if pid == 0 || pid == crate::sys::own_pid() {
            return;
        }
        let h = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(on_event),
                pid,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if !h.is_invalid() {
            self.location = Some(h);
        }
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        unsafe {
            for h in self.global.drain(..).chain(self.location.take()) {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}
