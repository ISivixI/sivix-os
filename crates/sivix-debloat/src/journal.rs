//! The undo journal: what each change replaced, so Undo can put it back.

use serde::{Deserialize, Serialize};

use crate::plan::{Hive, Value};

/// How to reverse one change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Undo {
    /// Put a registry value back (`before: None` = it didn't exist, so delete it).
    Reg {
        hive: Hive,
        key: String,
        name: String,
        before: Option<Value>,
    },
    /// Put a service's start type back. `start` is Windows' number: 2 auto, 3 manual, 4 disabled.
    Service {
        name: String,
        start: u32,
        delayed: bool,
    },
    /// Enable a scheduled task that was enabled before.
    Task { path: String },
    /// Make this power plan active again.
    PowerPlan { guid: String },
    /// Something Undo can't bring back. Kept so the report can say so honestly.
    Irreversible { what: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub item: String,
    pub undo: Undo,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journal {
    pub version: u32,
    /// Seconds since 1970 when the run started.
    pub created: u64,
    pub preset: String,
    pub entries: Vec<Entry>,
}

impl Journal {
    pub fn new(preset: &str, created: u64) -> Self {
        Self {
            version: 1,
            created,
            preset: preset.to_string(),
            entries: Vec::new(),
        }
    }
    /// Adds an entry unless the same thing is already journaled. The *oldest* "before" is
    /// the one worth keeping, so running a preset twice can't overwrite the original.
    /// Returns whether it was added.
    pub fn push_new(&mut self, e: Entry) -> bool {
        let same = |a: &Undo, b: &Undo| match (a, b) {
            (
                Undo::Reg { hive: h1, key: k1, name: n1, .. },
                Undo::Reg { hive: h2, key: k2, name: n2, .. },
            ) => h1 == h2 && k1.eq_ignore_ascii_case(k2) && n1.eq_ignore_ascii_case(n2),
            (Undo::Service { name: a, .. }, Undo::Service { name: b, .. }) => a.eq_ignore_ascii_case(b),
            (Undo::Task { path: a }, Undo::Task { path: b }) => a.eq_ignore_ascii_case(b),
            (Undo::PowerPlan { .. }, Undo::PowerPlan { .. }) => true,
            (Undo::Irreversible { what: a }, Undo::Irreversible { what: b }) => a == b,
            _ => false,
        };
        if self.entries.iter().any(|x| same(&x.undo, &e.undo)) {
            return false;
        }
        self.entries.push(e);
        true
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
    pub fn from_json(s: &str) -> Option<Journal> {
        serde_json::from_str(s).ok()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    /// What Undo will restore, and what it can't.
    pub fn counts(&self) -> (usize, usize) {
        let irreversible = self
            .entries
            .iter()
            .filter(|e| matches!(e.undo, Undo::Irreversible { .. }))
            .count();
        (self.entries.len() - irreversible, irreversible)
    }
    /// Undo order: newest change first, so a value changed twice ends up as it began.
    pub fn undo_order(&self) -> Vec<&Entry> {
        self.entries.iter().rev().collect()
    }
}

/// The result of applying or undoing a plan, for the "what happened" line.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub changed: u32,
    /// Not on this PC (an app that isn't installed, a service that doesn't exist).
    pub skipped: u32,
    /// Plain-English problems.
    pub problems: Vec<String>,
    /// "created", "failed" or "not attempted".
    pub restore_point: String,
    /// Admin changes were asked for but the person declined the prompt.
    pub declined_admin: bool,
}

impl Report {
    /// A few plain sentences for the person: what happened and anything that didn't.
    pub fn summary(&self, undoing: bool) -> String {
        let mut out = String::new();
        let verb = if undoing { "put back" } else { "changed" };
        out.push_str(&match self.changed {
            0 if undoing => "Nothing needed putting back.".to_string(),
            0 => "Nothing needed changing.".to_string(),
            1 => format!("1 thing was {verb}."),
            n => format!("{n} things were {verb}."),
        });
        if !undoing {
            match self.restore_point.as_str() {
                "created" => out.push_str(" A restore point was made first."),
                "failed" => out.push_str(
                    " Windows couldn't make a restore point (System Protection may be off), so Undo in Settings is your way back.",
                ),
                _ => {}
            }
        }
        if self.declined_admin {
            out.push_str(
                " You said no to the administrator prompt, so the changes that need it were left out.",
            );
        }
        if !self.problems.is_empty() {
            out.push_str(&format!(" {} didn't work:", self.problems.len()));
            for p in self.problems.iter().take(4) {
                out.push_str(&format!("\n• {p}"));
            }
            if self.problems.len() > 4 {
                out.push_str(&format!("\n• and {} more", self.problems.len() - 4));
            }
        }
        out
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
    pub fn from_json(s: &str) -> Option<Report> {
        serde_json::from_str(s).ok()
    }
    pub fn merge(&mut self, other: Report) {
        self.changed += other.changed;
        self.skipped += other.skipped;
        self.problems.extend(other.problems);
        if self.restore_point.is_empty() || other.restore_point == "created" {
            self.restore_point = other.restore_point;
        }
        self.declined_admin |= other.declined_admin;
    }
}
