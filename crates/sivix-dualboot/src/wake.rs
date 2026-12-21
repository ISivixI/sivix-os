//! Powering the PC back on after it hibernates.
//!
//! Windows only. Hibernation ends with the PC switched off, and Linux would not start
//! until someone touched the keyboard. A wake timer makes the firmware's clock switch it on
//! again, and `BootNext` sends that start to Linux. Whether it works depends on the
//! firmware; where it doesn't, the keyboard still does.

use std::time::Duration;

use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::System::Power::{
    PowerGetActiveScheme, PowerReadACValueIndex, PowerSetActiveScheme, PowerWriteACValueIndex,
};
use windows::Win32::System::Threading::{CreateWaitableTimerW, SetWaitableTimer};

use sivix_core::log;

const SUB_SLEEP: GUID = GUID::from_u128(0x238c9fa8_0aad_41ed_83f4_97be242c8f20);
const ALLOW_WAKE_TIMERS: GUID = GUID::from_u128(0xbd3b718a_0680_4d9d_8ab2_e1d2b4ac806d);

/// An armed wake timer. Dropping it, after resume, cancels it and puts the power setting back.
pub struct Alarm {
    timer: Option<HANDLE>,
    previous: Option<(GUID, u32)>,
}

fn set_wake_timers(scheme: &GUID, value: u32) -> bool {
    unsafe {
        PowerWriteACValueIndex(None, scheme, Some(&SUB_SLEEP), Some(&ALLOW_WAKE_TIMERS), value).0 == 0
            && PowerSetActiveScheme(None, Some(scheme)).0 == 0
    }
}

/// Lets timers wake the PC, if the power plan doesn't already. Returns what to put back.
fn allow_wake_timers() -> Option<(GUID, u32)> {
    unsafe {
        let mut active: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut active).0 != 0 || active.is_null() {
            return None;
        }
        let scheme = *active;
        let _ = LocalFree(Some(HLOCAL(active as *mut _)));
        let mut value = 0u32;
        let read = PowerReadACValueIndex(
            None,
            Some(&scheme),
            Some(&SUB_SLEEP),
            Some(&ALLOW_WAKE_TIMERS),
            &mut value,
        );
        // 1 is "enabled"; "important timers only" would not include this one.
        if read.0 != 0 || value == 1 || !set_wake_timers(&scheme, 1) {
            return None;
        }
        Some((scheme, value))
    }
}

/// How long after asking to hibernate the PC is switched back on. An alarm that passes
/// before the PC is off is simply lost, and how long that takes depends on the PC, so
/// `wake-seconds.txt` in the local data folder can tune it without a new build.
pub fn delay() -> Duration {
    let chosen = std::fs::read_to_string(sivix_core::local_dir().join("wake-seconds.txt"))
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|s| (10..=600).contains(s));
    Duration::from_secs(chosen.unwrap_or(60))
}

/// Arms a timer that switches the PC back on `delay` from now. The delay has to outlast
/// writing the hibernation file, or the alarm passes before the PC is off.
pub fn after(delay: Duration) -> Alarm {
    let previous = allow_wake_timers();
    // Negative means "from now", in units of 100 ns.
    let due = -((delay.as_nanos() / 100) as i64);
    let timer = unsafe { CreateWaitableTimerW(None, true, PCWSTR::null()) }.ok();
    match timer {
        Some(t) => match unsafe { SetWaitableTimer(t, &due, 0, None, None, true) } {
            Ok(()) => log::line(&format!("dualboot: wake alarm set for {} s", delay.as_secs())),
            Err(e) => log::line(&format!("dualboot: no wake alarm: {}", e.message())),
        },
        None => log::line("dualboot: no wake alarm: the timer couldn't be created"),
    }
    Alarm { timer, previous }
}

impl Drop for Alarm {
    fn drop(&mut self) {
        if let Some(t) = self.timer.take() {
            unsafe {
                let _ = CloseHandle(t);
            }
        }
        if let Some((scheme, value)) = self.previous.take() {
            set_wake_timers(&scheme, value);
        }
    }
}
