//! What was changed, so it can be put back.
//!
//! Written before each step runs, not after, so an install that dies half way still leaves
//! enough behind to restore the boot order and keep Windows bootable.

use serde::{Deserialize, Serialize};

use crate::plan::{Op, Plan, Step};

/// The state one step replaced.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Before {
    Hibernate { on: bool },
    FastStartup { on: bool },
    BootOrder { order: Vec<u16> },
    BootNext { entry: Option<u16> },
    BootEntry { entry: u16, bytes: Vec<u8> },
    BitlockerProtected { drive: String },
    /// A partition was created; undoing means deleting it again.
    PartitionCreated { start_bytes: u64 },
    /// Nothing to put back (a download, a hibernate, a reboot).
    Nothing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Unix seconds, for the log.
    pub at: u64,
    pub op: Op,
    pub before: Before,
    /// Set once the step actually finished.
    pub done: bool,
    /// What went wrong, when something did.
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journal {
    /// What the whole run was for, e.g. "install ubuntu" or "switch to linux".
    pub what: String,
    pub entries: Vec<Entry>,
}

impl Journal {
    pub fn new(what: &str) -> Journal {
        Journal { what: what.into(), entries: Vec::new() }
    }

    pub fn record(&mut self, at: u64, op: Op, before: Before) {
        self.entries.push(Entry { at, op, before, done: false, error: None });
    }

    /// Corrects what the last step replaced, for a step that can only know it afterwards —
    /// a created firmware entry has no number until it exists.
    pub fn note_before(&mut self, before: Before) {
        if let Some(e) = self.entries.last_mut() {
            e.before = before;
        }
    }

    pub fn finished(&mut self) {
        if let Some(e) = self.entries.last_mut() {
            e.done = true;
        }
    }

    pub fn failed(&mut self, why: &str) {
        if let Some(e) = self.entries.last_mut() {
            e.error = Some(why.into());
        }
    }

    pub fn ok(&self) -> bool {
        self.entries.iter().all(|e| e.error.is_none())
    }

    /// The steps that put the machine back, newest change first. Only steps that actually
    /// ran are undone, and only the ones that can be.
    pub fn undo(&self) -> Plan {
        let mut steps = Vec::new();
        for e in self.entries.iter().rev().filter(|e| e.done) {
            let op = match &e.before {
                Before::Hibernate { on } => {
                    Some(if *on { Op::EnableHibernate } else { Op::DisableHibernate })
                }
                Before::FastStartup { on } => Some(Op::SetFastStartup { on: *on }),
                Before::BootOrder { order } => Some(Op::SetBootOrder { order: order.clone() }),
                Before::BootNext { entry } => Some(match entry {
                    Some(e) => Op::SetBootNext { entry: *e },
                    None => Op::ClearBootNext,
                }),
                // Putting an entry's bytes back is the elevated helper's job; the plan
                // carries the removal of whatever replaced it.
                Before::BootEntry { entry, .. } => Some(Op::DeleteBootEntry { entry: *entry }),
                Before::BitlockerProtected { drive } => {
                    Some(Op::ResumeBitlocker { drive: drive.clone() })
                }
                Before::PartitionCreated { start_bytes } => {
                    Some(Op::DeletePartition { start_bytes: *start_bytes })
                }
                Before::Nothing => None,
            };
            if let Some(op) = op {
                steps.push(Step {
                    reason: format!("Putting back what \"{}\" changed.", self.what),
                    op,
                });
            }
        }
        Plan { steps }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
    pub fn from_json(s: &str) -> Option<Journal> {
        serde_json::from_str(s).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run() -> Journal {
        let mut j = Journal::new("switch to linux");
        j.record(1, Op::EnableHibernate, Before::Hibernate { on: false });
        j.finished();
        j.record(
            2,
            Op::SetBootNext { entry: 3 },
            Before::BootNext { entry: None },
        );
        j.finished();
        j
    }

    #[test]
    fn undo_runs_backwards() {
        let p = run().undo();
        assert_eq!(
            p.steps.iter().map(|s| s.op.clone()).collect::<Vec<_>>(),
            vec![Op::ClearBootNext, Op::DisableHibernate]
        );
    }

    #[test]
    fn a_step_that_never_ran_is_not_undone() {
        let mut j = run();
        j.record(3, Op::Reboot, Before::Nothing);
        j.failed("the firmware refused");
        assert!(!j.ok());
        // The failed step contributes nothing, the two finished ones still do.
        assert_eq!(j.undo().steps.len(), 2);
    }

    #[test]
    fn a_half_done_install_still_restores_the_boot_order() {
        let mut j = Journal::new("install ubuntu");
        j.record(1, Op::SetBootOrder { order: vec![9] }, Before::BootOrder { order: vec![1, 2] });
        j.finished();
        j.record(2, Op::CreatePartition { bytes: 1, fs: crate::plan::Fs::Fat32, label: "SIVIX".into() }, Before::PartitionCreated { start_bytes: 500 });
        j.finished();
        let undo = j.undo();
        assert_eq!(undo.steps[0].op, Op::DeletePartition { start_bytes: 500 });
        assert_eq!(undo.steps[1].op, Op::SetBootOrder { order: vec![1, 2] });
    }

    #[test]
    fn it_survives_being_written_to_disk() {
        let j = run();
        assert_eq!(Journal::from_json(&j.to_json()), Some(j));
    }
}
