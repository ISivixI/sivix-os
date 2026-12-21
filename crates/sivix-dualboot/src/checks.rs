//! What has to be true before Sivix touches a disk or hibernates the machine.
//!
//! The checks are data, and so are their results, so the UI, the logs and the tests all
//! read the same list. Probing the actual machine lives in `exec`.

use serde::{Deserialize, Serialize};

/// What a check guards.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Gate {
    /// Changing partitions or installing.
    Disk,
    /// Switching between the two systems.
    Switch,
    Both,
}

impl Gate {
    pub fn covers(&self, g: Gate) -> bool {
        *self == Gate::Both || *self == g
    }
}

/// How much a failed check matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Severity {
    /// Worth saying, changes nothing.
    Info,
    /// The user is told and can carry on.
    Warning,
    /// Nothing proceeds.
    Blocker,
}

#[derive(Clone, Copy, Debug)]
pub struct Check {
    pub id: &'static str,
    /// Shown as the row's label.
    pub title: &'static str,
    /// Shown underneath when it fails: why it matters, in plain words.
    pub why: &'static str,
    pub gate: Gate,
    pub severity: Severity,
    /// Whether Sivix can put this right itself, with permission.
    pub fixable: bool,
}

pub const CHECKS: &[Check] = &[
    Check {
        id: "uefi",
        title: "The PC starts in UEFI mode",
        why: "Switching works by setting a UEFI boot variable. A PC started in legacy BIOS mode has no such variable, so Sivix can't do this here.",
        gate: Gate::Both,
        severity: Severity::Blocker,
        fixable: false,
    },
    Check {
        id: "gpt",
        title: "The selected drive uses GPT",
        why: "An MBR drive holds at most four partitions and can't carry an EFI system partition, so Linux has nowhere to boot from.",
        gate: Gate::Disk,
        severity: Severity::Blocker,
        fixable: false,
    },
    Check {
        id: "hibernate",
        title: "Hibernation is turned on in Windows",
        why: "Switching hibernates Windows so it comes back with everything still open. Without it, switching would close your apps.",
        gate: Gate::Switch,
        severity: Severity::Blocker,
        fixable: true,
    },
    Check {
        id: "space",
        title: "The selected partition has shrinkable space",
        why: "Linux needs its own partition, and Windows can only give back space it isn't using.",
        gate: Gate::Disk,
        severity: Severity::Blocker,
        fixable: false,
    },
    Check {
        id: "healthy",
        title: "The selected partition passed its filesystem check",
        why: "Shrinking a partition with filesystem errors on it can lose data. Windows' own check has to pass first.",
        gate: Gate::Disk,
        severity: Severity::Blocker,
        fixable: false,
    },
    Check {
        id: "linux-entry",
        title: "A Linux boot entry exists",
        why: "There is nothing to switch to until a Linux install has added its own entry to the firmware.",
        gate: Gate::Switch,
        severity: Severity::Blocker,
        fixable: false,
    },
    Check {
        id: "bitlocker",
        title: "BitLocker's state is known",
        why: "Changing the boot target on an encrypted drive asks for the recovery key unless protection is suspended for that one reboot. Sivix suspends it for you.",
        gate: Gate::Both,
        severity: Severity::Warning,
        fixable: true,
    },
    Check {
        id: "fast-startup",
        title: "Fast Startup is off",
        why: "Fast Startup leaves the Windows disk in a half-shut-down state that Linux must not write to. Sivix mounts Windows read-only either way, but with it on, Windows itself can come back out of step.",
        gate: Gate::Both,
        severity: Severity::Warning,
        fixable: true,
    },
    Check {
        id: "power",
        title: "The laptop is plugged in",
        why: "An install or a partition change that loses power part way is the one case Sivix can't undo for you.",
        gate: Gate::Disk,
        severity: Severity::Warning,
        fixable: false,
    },
    Check {
        id: "secure-boot",
        title: "Secure Boot state",
        why: "With Secure Boot on, only a distro that ships a signed loader will start, and some distros refuse to hibernate at all.",
        gate: Gate::Both,
        severity: Severity::Info,
        fixable: false,
    },
];

pub fn check(id: &str) -> Option<&'static Check> {
    CHECKS.iter().find(|c| c.id == id)
}

/// What probing one check found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub id: String,
    pub ok: bool,
    /// The measured answer, e.g. "412 GB free" or "on, suspended for 1 reboot".
    pub detail: String,
}

impl Finding {
    pub fn ok(id: &str, detail: impl Into<String>) -> Finding {
        Finding { id: id.into(), ok: true, detail: detail.into() }
    }
    pub fn bad(id: &str, detail: impl Into<String>) -> Finding {
        Finding { id: id.into(), ok: false, detail: detail.into() }
    }
    pub fn severity(&self) -> Severity {
        check(&self.id).map(|c| c.severity).unwrap_or(Severity::Info)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub findings: Vec<Finding>,
}

impl Report {
    /// Failed checks that stop `gate`, worst first.
    pub fn blockers(&self, gate: Gate) -> Vec<&Finding> {
        let mut v: Vec<&Finding> = self
            .findings
            .iter()
            .filter(|f| !f.ok && f.severity() == Severity::Blocker)
            .filter(|f| check(&f.id).is_some_and(|c| c.gate.covers(gate)))
            .collect();
        v.sort_by_key(|f| f.id.clone());
        v
    }

    pub fn warnings(&self, gate: Gate) -> Vec<&Finding> {
        self.findings
            .iter()
            .filter(|f| !f.ok && f.severity() == Severity::Warning)
            .filter(|f| check(&f.id).is_some_and(|c| c.gate.covers(gate)))
            .collect()
    }

    /// A check Sivix hasn't run counts as not passed, so a missing probe can never let a
    /// disk change through.
    pub fn allows(&self, gate: Gate) -> bool {
        let required = CHECKS
            .iter()
            .filter(|c| c.severity == Severity::Blocker && c.gate.covers(gate));
        required.into_iter().all(|c| {
            self.findings
                .iter()
                .any(|f| f.id == c.id && f.ok)
        })
    }

    pub fn get(&self, id: &str) -> Option<&Finding> {
        self.findings.iter().find(|f| f.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn checks_are_unique_and_explain_themselves() {
        let mut seen = HashSet::new();
        for c in CHECKS {
            assert!(seen.insert(c.id), "duplicate check {}", c.id);
            assert!(c.why.len() > 40, "{} doesn't explain itself", c.id);
            assert!(!c.title.is_empty());
        }
    }

    fn all_passing() -> Report {
        Report {
            findings: CHECKS.iter().map(|c| Finding::ok(c.id, "fine")).collect(),
        }
    }

    #[test]
    fn a_full_pass_allows_both_gates() {
        let r = all_passing();
        assert!(r.allows(Gate::Disk));
        assert!(r.allows(Gate::Switch));
        assert!(r.blockers(Gate::Disk).is_empty());
    }

    #[test]
    fn an_empty_report_allows_nothing() {
        let r = Report::default();
        assert!(!r.allows(Gate::Disk));
        assert!(!r.allows(Gate::Switch));
    }

    #[test]
    fn a_blocker_stops_only_the_gate_it_guards() {
        let mut r = all_passing();
        *r.findings.iter_mut().find(|f| f.id == "gpt").unwrap() =
            Finding::bad("gpt", "MBR");
        assert!(!r.allows(Gate::Disk));
        // Switching doesn't repartition anything, so GPT isn't its business.
        assert!(r.allows(Gate::Switch));
        assert_eq!(r.blockers(Gate::Disk).len(), 1);
    }

    #[test]
    fn uefi_stops_everything() {
        let mut r = all_passing();
        *r.findings.iter_mut().find(|f| f.id == "uefi").unwrap() =
            Finding::bad("uefi", "legacy BIOS");
        assert!(!r.allows(Gate::Disk));
        assert!(!r.allows(Gate::Switch));
    }

    #[test]
    fn warnings_do_not_block() {
        let mut r = all_passing();
        *r.findings.iter_mut().find(|f| f.id == "fast-startup").unwrap() =
            Finding::bad("fast-startup", "on");
        assert!(r.allows(Gate::Switch));
        assert_eq!(r.warnings(Gate::Switch).len(), 1);
    }
}
