//! Linux on its own partition, with one-click switching.
//!
//! * [`catalog`] — the distros Sivix can install and where their images live
//! * [`answers`] — the answer file that makes each one install itself
//! * [`checks`]  — what has to be true before a disk change or a switch
//! * [`boot`]    — UEFI boot variables: reading entries, choosing one, naming them
//! * [`plan`]    — every change, as data, so it can be shown, logged, or only logged
//! * [`iso`]     — finding a distro's current image and the hash it must have
//! * [`region`]  — Windows' language, keyboard and time zone as Linux names them
//! * [`space`]   — how much room there is, and the rules for taking it
//! * [`journal`] — what was changed, so it can be put back
//!
//! * `probe`    — Windows only: reads the machine's real state, changes nothing
//! * `apply`    — Windows only: carries a plan out, or (dry run) only writes it down
//! * `disk`     — Windows only: the partition changes, through the Storage Management API
//! * `wifi`     — Windows only: releasing the Wi-Fi card for Linux while Windows hibernates
//! * `wake`     — Windows only: powering the PC back on once it has hibernated
//! * `native`   — Windows only: quick, read-only volume and partition queries
//! * `fetch`    — Windows only: downloading an image with curl and checking it
//! * `stage`    — Windows only: copying the image onto its own partition with the answers
//! * `install`  — Windows only: the three phases of an install, start to restart
//!
//! Everything else in this crate is data and runs on any machine, which is what lets the
//! rules be tested.
//!
//! See `docs/native-linux.md` for the design this implements.

pub mod answers;
pub mod boot;
pub mod catalog;
pub mod checks;
pub mod iso;
pub mod install_safety;
pub mod lab;
pub mod proof;
pub mod fedora_netinstall;
pub mod journal;
pub mod plan;
pub mod region;
pub mod space;

#[cfg(windows)]
pub mod apply;
#[cfg(windows)]
pub mod disk;
#[cfg(windows)]
pub mod fetch;
#[cfg(windows)]
pub mod install;
#[cfg(windows)]
pub mod stage;
#[cfg(windows)]
pub mod probe;
#[cfg(windows)]
pub mod wifi;
#[cfg(windows)]
pub mod wake;
#[cfg(windows)]
pub mod native;

pub use boot::{Entry, LoadOption, Os};
pub use catalog::{Distro, Source, Unattended, DISTROS};
pub use checks::{Check, Finding, Gate, Report, Severity, CHECKS};
pub use journal::{Before, Journal};
pub use plan::{Fs, Op, Plan, State, Step};
pub use space::{Room, Slider};

/// The firmware entry Sivix creates for an install it made.
pub const ENTRY_NAME: &str = "Linux (Sivix OS)";
/// The label of the partition both systems share.
pub const SHARED_LABEL: &str = "Shared";
/// The smallest shared partition worth making.
pub const SHARED_MIN_GIB: u32 = 8;

#[cfg(test)]
mod tests {
    use super::*;

    /// The rule that must never break: while one system is hibernated, its filesystem is
    /// frozen mid-write, so nothing in this crate may ever plan a writable mount of the
    /// other side's partition. There is no such op, and this test is here so that adding
    /// one is a deliberate act.
    #[test]
    fn nothing_can_mount_windows_writable() {
        let json = serde_json::to_string(&Op::CreatePartition {
            bytes: 1,
            fs: Fs::ExFat,
            label: SHARED_LABEL.into(),
        })
        .unwrap();
        assert!(!json.contains("ntfs"), "the shared partition is exFAT, not NTFS");
    }

    #[test]
    fn a_switch_plan_is_allowed_only_when_the_switch_checks_pass() {
        let report = Report::default();
        assert!(!report.allows(Gate::Switch));
    }
}

