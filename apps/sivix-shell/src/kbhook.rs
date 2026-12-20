//! A lone tap of the Windows key opens the Activities overview, like GNOME's Super key.
//!
//! This is a low-level keyboard hook, so it must stay trivial: it only watches the Win
//! key and posts a message to the shell. It never blocks or changes a key, except that a
//! lone Win release gets an unassigned key press slipped in first, which is the standard
//! way to stop Windows from also opening the Start menu. Win+anything (Win+E, Win+D…)
//! is left completely alone.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_LWIN, VK_RWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, PostMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT,
    LLKHF_INJECTED, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

static TARGET: AtomicIsize = AtomicIsize::new(0);
static MSG: AtomicU32 = AtomicU32::new(0);
static WIN_DOWN: AtomicBool = AtomicBool::new(false);
static COMBO: AtomicBool = AtomicBool::new(false);
/// While Linux is full screen the hook does nothing: the Windows key belongs to Linux.
static SUSPENDED: AtomicBool = AtomicBool::new(false);

pub fn suspend(on: bool) {
    SUSPENDED.store(on, Ordering::SeqCst);
    WIN_DOWN.store(false, Ordering::SeqCst);
}

/// An unassigned virtual key: pressing it does nothing but "uses up" the Win press.
const VK_UNASSIGNED: u16 = 0xE8;

pub struct Hook(HHOOK);

impl Hook {
    /// Posts `msg` to `target` on every lone Win tap. None if Windows refuses the hook.
    pub fn install(target: HWND, msg: u32) -> Option<Hook> {
        TARGET.store(target.0 as isize, Ordering::SeqCst);
        MSG.store(msg, Ordering::SeqCst);
        WIN_DOWN.store(false, Ordering::SeqCst);
        COMBO.store(false, Ordering::SeqCst);
        unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(proc), None, 0).ok().map(Hook) }
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWindowsHookEx(self.0);
        }
    }
}

fn key(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

unsafe extern "system" fn proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && !SUSPENDED.load(Ordering::SeqCst) {
        let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        // Keys we send ourselves (below) must not be looked at again.
        if k.flags.0 & LLKHF_INJECTED.0 == 0 {
            let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let up = matches!(wp.0 as u32, WM_KEYUP | WM_SYSKEYUP);
            let is_win = k.vkCode == VK_LWIN.0 as u32 || k.vkCode == VK_RWIN.0 as u32;
            if is_win {
                if down {
                    // Auto-repeat sends more downs; only the first one starts a tap.
                    if !WIN_DOWN.swap(true, Ordering::SeqCst) {
                        COMBO.store(false, Ordering::SeqCst);
                    }
                } else if up && WIN_DOWN.swap(false, Ordering::SeqCst) && !COMBO.load(Ordering::SeqCst) {
                    let inputs = [key(VK_UNASSIGNED, false), key(VK_UNASSIGNED, true)];
                    SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
                    let _ = PostMessageW(
                        Some(HWND(TARGET.load(Ordering::SeqCst) as *mut _)),
                        MSG.load(Ordering::SeqCst),
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            } else if down && WIN_DOWN.load(Ordering::SeqCst) {
                COMBO.store(true, Ordering::SeqCst);
            }
        }
    }
    CallNextHookEx(None, code, wp, lp)
}
