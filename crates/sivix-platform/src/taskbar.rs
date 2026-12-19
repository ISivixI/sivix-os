//! Hiding and restoring the Windows taskbar on every monitor, and reserving screen
//! space for the top bar (AppBar API, so Explorer keeps maximized windows clear of it).
//!
//! Ownership rules live in `sivix_core::policy`; this module only does what it is told.
//! The order is always: save the original state to config.json → touch the taskbar.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use sivix_core::config::Config;
use windows::core::w;
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW;

use crate::sys::{self, hwnd, Hwnd};

/// Message the shell broadcasts when Explorer (re)starts; we must re-hide then.
pub fn taskbar_created_message() -> u32 {
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

/// Hide every taskbar (Shell_TrayWnd + each Shell_SecondaryTrayWnd).
/// Persists the original auto-hide state *first*, so a crash at any point is undoable.
pub fn take(cfg: &mut Config) {
    if cfg.taskbar.original_autohide.is_none() {
        cfg.taskbar.original_autohide = Some(sys::taskbar_autohide());
        cfg.save();
    }
    rehide();
}

/// Re-apply after Explorer restarts ("TaskbarCreated") or a display change, which can
/// re-show the secondary taskbars.
pub fn rehide() {
    sys::set_taskbar_autohide(true);
    sys::set_taskbar_visible(false);
}

/// Put everything back. Safe to call any number of times, including when Sivix OS never
/// hid anything (then it only makes sure the taskbar is visible).
pub fn restore(cfg: &mut Config) {
    release_all();
    if let Some(orig) = cfg.taskbar.original_autohide.take() {
        sys::set_taskbar_autohide(orig);
        cfg.save();
    }
    sys::set_taskbar_visible(true);
    sys::reset_work_area();
}

/// Crash-path restore that touches no config (used from the panic hook, where taking
/// locks or doing I/O is risky). `orig` is the cached original auto-hide state.
pub fn restore_minimal(orig: Option<bool>) {
    if let Some(o) = orig {
        sys::set_taskbar_autohide(o);
    }
    sys::set_taskbar_visible(true);
    sys::reset_work_area();
}

// ---------------------------------------------------------------------------
// AppBars on any monitor (Mirage's version only handled the primary).
// ---------------------------------------------------------------------------

pub const EDGE_TOP: u32 = 1;
pub const EDGE_BOTTOM: u32 = 3;

fn registered() -> &'static Mutex<HashSet<Hwnd>> {
    static SET: OnceLock<Mutex<HashSet<Hwnd>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

fn data(h: Hwnd, callback: u32) -> APPBARDATA {
    APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd(h),
        uCallbackMessage: callback,
        ..Default::default()
    }
}

/// Reserve `thickness` physical px along `edge` of `monitor` for window `h`.
/// `callback` receives ABN_* notifications (ABN_FULLSCREENAPP is the useful one).
pub fn appbar_reserve(h: Hwnd, callback: u32, monitor: [i32; 4], edge: u32, thickness: i32) {
    let mut abd = data(h, callback);
    unsafe {
        if registered().lock().unwrap().insert(h) {
            SHAppBarMessage(ABM_NEW, &mut abd);
        }
        abd.uEdge = edge;
        let set = |abd: &mut APPBARDATA| {
            abd.rc = RECT {
                left: monitor[0],
                top: monitor[1],
                right: monitor[2],
                bottom: monitor[3],
            };
            if edge == EDGE_TOP {
                abd.rc.bottom = abd.rc.top + thickness;
            } else {
                abd.rc.top = abd.rc.bottom - thickness;
            }
        };
        set(&mut abd);
        SHAppBarMessage(ABM_QUERYPOS, &mut abd);
        // Explorer may push us past another bar; keep our thickness at our edge.
        set(&mut abd);
        SHAppBarMessage(ABM_SETPOS, &mut abd);
    }
}

pub fn appbar_remove(h: Hwnd) {
    if registered().lock().unwrap().remove(&h) {
        let mut abd = data(h, 0);
        unsafe {
            SHAppBarMessage(ABM_REMOVE, &mut abd);
        }
    }
}

pub fn release_all() {
    let all: Vec<Hwnd> = registered().lock().unwrap().iter().copied().collect();
    for h in all {
        appbar_remove(h);
    }
}
