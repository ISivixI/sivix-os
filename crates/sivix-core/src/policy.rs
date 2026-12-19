//! The rules for who touches the Windows taskbar and what the watchdog does when the
//! shell exits. Kept as pure functions so every combination is unit-tested: getting
//! this wrong is how a user ends up with no taskbar and no shell.

use crate::config::Config;
use crate::{EXIT_ALREADY_RUNNING, EXIT_CLEAN, EXIT_RESTART};

// Mirage is the only taskbar. It hides and restores the Windows taskbar itself, and its
// dock is the Dash, so Sivix OS only adds the top bar and never touches the taskbar.

/// How to put the taskbar back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restore {
    /// Run `mirage.exe --restore-taskbar` (Mirage stored the original state itself).
    ByMirage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WatchdogDecision {
    pub restore: Option<Restore>,
    pub restart_shell: bool,
}

/// Bounded restart: at most `MAX_CRASHES` crashes inside `WINDOW_SECS`, then give up and
/// leave the user on the plain Windows taskbar.
pub const MAX_CRASHES: usize = 3;
pub const WINDOW_SECS: u64 = 60;

#[derive(Default, Debug)]
pub struct CrashHistory {
    times: Vec<u64>,
}

impl CrashHistory {
    pub fn record(&mut self, now_secs: u64) {
        self.times
            .retain(|t| now_secs.saturating_sub(*t) < WINDOW_SECS);
        self.times.push(now_secs);
    }
    pub fn allows_restart(&self) -> bool {
        self.times.len() < MAX_CRASHES
    }
}

/// What the watchdog does after the shell process ends.
///
/// * `exit_code`: the shell's exit code (`None` if it couldn't be read).
/// * `mirage_running`: Mirage's single-instance mutex exists right now.
pub fn on_shell_exit(
    exit_code: Option<i32>,
    mirage_running: bool,
    history: &mut CrashHistory,
    now_secs: u64,
) -> WatchdogDecision {
    // While Mirage runs, its dock *is* the taskbar: hands off. If it's gone (crashed,
    // killed) the Windows taskbar may still be hidden: have Mirage put it back.
    let restore_needed = || (!mirage_running).then_some(Restore::ByMirage);
    match exit_code {
        // A second shell found the first one running: it touched nothing.
        Some(EXIT_ALREADY_RUNNING) => WatchdogDecision {
            restore: None,
            restart_shell: false,
        },
        Some(EXIT_RESTART) => WatchdogDecision {
            restore: None,
            restart_shell: true,
        },
        Some(EXIT_CLEAN) => WatchdogDecision {
            restore: restore_needed(),
            restart_shell: false,
        },
        _ => {
            history.record(now_secs);
            WatchdogDecision {
                restore: restore_needed(),
                restart_shell: history.allows_restart(),
            }
        }
    }
}

/// At shell start: a leftover `original_autohide` means the previous run never restored
/// the taskbar (killed, power loss). Undo that before doing anything else — also when
/// the user has since switched the provider to Mirage.
pub fn needs_startup_recovery(cfg: &Config) -> bool {
    cfg.taskbar.original_autohide.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_with_mirage_running_leaves_taskbar_alone() {
        let mut h = CrashHistory::default();
        let d = on_shell_exit(Some(-1073741819), true, &mut h, 100);
        assert_eq!(d.restore, None);
        assert!(d.restart_shell);
    }

    #[test]
    fn crash_with_mirage_gone_restores_through_mirage() {
        let d = on_shell_exit(None, false, &mut CrashHistory::default(), 0);
        assert_eq!(d.restore, Some(Restore::ByMirage));
    }

    #[test]
    fn crash_restart_is_bounded() {
        let mut h = CrashHistory::default();
        let a = on_shell_exit(Some(101), false, &mut h, 10);
        let b = on_shell_exit(Some(101), false, &mut h, 20);
        let d = on_shell_exit(Some(101), false, &mut h, 30);
        assert_eq!(a.restore, Some(Restore::ByMirage));
        assert!(a.restart_shell && b.restart_shell);
        assert!(
            !d.restart_shell,
            "third crash within a minute stops restarting"
        );
        // Crashes age out of the window.
        let e = on_shell_exit(Some(101), false, &mut h, 200);
        assert!(e.restart_shell);
    }

    #[test]
    fn clean_exit_and_restart_codes() {
        let mut h = CrashHistory::default();
        // Quitting Sivix OS leaves a running Mirage alone; with Mirage gone it restores.
        let q = on_shell_exit(Some(EXIT_CLEAN), true, &mut h, 0);
        assert_eq!(
            q,
            WatchdogDecision {
                restore: None,
                restart_shell: false
            }
        );
        let g = on_shell_exit(Some(EXIT_CLEAN), false, &mut h, 0);
        assert_eq!(g.restore, Some(Restore::ByMirage));
        let r = on_shell_exit(Some(EXIT_RESTART), false, &mut h, 0);
        assert_eq!(
            r,
            WatchdogDecision {
                restore: None,
                restart_shell: true
            }
        );
    }

    #[test]
    fn duplicate_shell_exit_touches_nothing() {
        let d = on_shell_exit(
            Some(crate::EXIT_ALREADY_RUNNING),
            false,
            &mut CrashHistory::default(),
            0,
        );
        assert_eq!(
            d,
            WatchdogDecision {
                restore: None,
                restart_shell: false
            }
        );
    }

    #[test]
    fn leftover_state_triggers_recovery() {
        let mut c = Config::default();
        assert!(!needs_startup_recovery(&c));
        c.taskbar.original_autohide = Some(false);
        assert!(needs_startup_recovery(&c));
    }
}
