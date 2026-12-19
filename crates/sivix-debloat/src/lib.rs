//! Sivix OS speed and cleanup.
//!
//! * [`catalog`] — the items each preset (Light, Balanced, Maximum) includes
//! * [`plan`]    — what each item does to Windows, as data (testable on any OS)
//! * [`journal`] — what was replaced, so Undo can put it back
//! * `exec`      — Windows only: applies and undoes plans, asks for administrator rights
//!
//! Safety rules, enforced by tests: presets only grow (Light ⊂ Balanced ⊂ Maximum), and
//! nothing on the "always left alone" list can appear in a plan.

pub mod catalog;
pub mod journal;
pub mod plan;

#[cfg(windows)]
pub mod exec;

pub use catalog::{Item, Kind, Preset, ALWAYS_LEFT_ALONE, ITEMS};
pub use journal::{Entry, Journal, Report, Undo};
pub use plan::{build, counts, items_in, ops_for, Hive, Op, Plan, PlannedOp, Value};

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn card_numbers_match_the_design() {
        assert_eq!(counts(Preset::Light), (8, 12));
        assert_eq!(counts(Preset::Balanced), (16, 26));
        assert_eq!(counts(Preset::Maximum), (24, 41));
    }

    #[test]
    fn presets_only_grow() {
        let ids = |p| -> HashSet<&str> { items_in(p).iter().map(|i| i.id).collect() };
        assert!(ids(Preset::Light).is_subset(&ids(Preset::Balanced)));
        assert!(ids(Preset::Balanced).is_subset(&ids(Preset::Maximum)));
    }

    #[test]
    fn ids_are_unique_and_every_item_does_something() {
        let mut seen = HashSet::new();
        for i in ITEMS {
            assert!(seen.insert(i.id), "duplicate id {}", i.id);
            assert!(
                !ops_for(i.id, true).is_empty(),
                "{} has no operations",
                i.id
            );
        }
    }

    #[test]
    fn ssd_only_items_do_nothing_on_a_hard_drive() {
        assert!(ops_for("speed-turn-off-sysmain-on-ssds", false).is_empty());
        assert!(ops_for("speed-turn-off-search-indexing-on-ssds", false).is_empty());
        assert!(!build(Preset::Maximum, true).ops.is_empty());
        let hdd = build(Preset::Maximum, false);
        assert!(!hdd
            .ops
            .iter()
            .any(|o| matches!(&o.op, Op::DisableService { name } if name == "SysMain" || name == "WSearch")));
    }

    #[test]
    fn nothing_protected_is_ever_touched() {
        // Services and packages that must never appear in any plan.
        let services = ["wuauserv", "WinDefend", "Sense", "BITS", "UsoSvc", "WdNisSvc", "Winmgmt"];
        let packages = [
            "Microsoft.WindowsStore",
            "Microsoft.Windows.Photos",
            "Microsoft.WindowsCalculator",
            "Microsoft.WindowsNotepad",
            "Microsoft.StorePurchaseApp",
            "Microsoft.DesktopAppInstaller",
            "Microsoft.MicrosoftEdge",
            "Microsoft.WindowsTerminal",
        ];
        for p in Preset::ALL {
            for o in build(p, true).ops {
                match o.op {
                    Op::DisableService { name } => assert!(!services.contains(&name.as_str())),
                    Op::RemoveApp { package } | Op::RemoveProvisioned { package } => {
                        assert!(!packages.contains(&package.as_str()), "{package}")
                    }
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn no_plan_touches_windows_update_or_defender_policies() {
        for p in Preset::ALL {
            for o in build(p, true).ops {
                if let Op::Reg { key, .. } = o.op {
                    let k = key.to_lowercase();
                    assert!(!k.contains("windowsupdate"), "{k}");
                    assert!(!k.contains("defender"), "{k}");
                }
            }
        }
    }

    #[test]
    fn admin_split_is_a_partition() {
        let plan = build(Preset::Maximum, true);
        let (u, a) = (plan.user_part(), plan.admin_part());
        assert_eq!(u.ops.len() + a.ops.len(), plan.ops.len());
        assert!(u.ops.iter().all(|o| !o.op.needs_admin()));
        assert!(a.ops.iter().all(|o| o.op.needs_admin()));
        // Light's administrator part is only removing apps from the Windows image and the
        // Edge first-run policy: no services, tasks or telemetry settings.
        let light = build(Preset::Light, true).admin_part();
        assert!(light.ops.iter().all(|o| matches!(
            o.op,
            Op::RemoveProvisioned { .. } | Op::Reg { hive: Hive::Machine, .. }
        )));
    }

    #[test]
    fn plan_and_journal_round_trip() {
        let plan = build(Preset::Balanced, true);
        assert_eq!(Plan::from_json(&plan.to_json()), Some(plan));
        let mut j = Journal::new("Balanced", 42);
        j.entries.push(Entry {
            item: "x".into(),
            undo: Undo::Reg {
                hive: Hive::User,
                key: "K".into(),
                name: "N".into(),
                before: Some(Value::Dword(1)),
            },
        });
        j.entries.push(Entry {
            item: "y".into(),
            undo: Undo::Irreversible { what: "temp".into() },
        });
        assert_eq!(Journal::from_json(&j.to_json()), Some(j.clone()));
        assert_eq!(j.counts(), (1, 1));
        assert_eq!(j.undo_order()[0].item, "y");
    }

    #[test]
    fn running_twice_keeps_the_original_before_value() {
        let reg = |v| Entry {
            item: "x".into(),
            undo: Undo::Reg {
                hive: Hive::User,
                key: "K".into(),
                name: "N".into(),
                before: v,
            },
        };
        let mut j = Journal::new("Light", 1);
        assert!(j.push_new(reg(Some(Value::Dword(1)))));
        assert!(!j.push_new(reg(Some(Value::Dword(0)))));
        assert_eq!(j.entries.len(), 1);
        assert_eq!(
            j.entries[0].undo,
            Undo::Reg {
                hive: Hive::User,
                key: "K".into(),
                name: "N".into(),
                before: Some(Value::Dword(1))
            }
        );
    }

    #[test]
    fn summary_is_honest() {
        let r = Report { changed: 5, restore_point: "failed".into(), declined_admin: true, ..Default::default() };
        let s = r.summary(false);
        assert!(s.contains("5 things were changed"));
        assert!(s.contains("couldn't make a restore point"));
        assert!(s.contains("said no"));
        assert_eq!(Report::default().summary(true), "Nothing needed putting back.");
    }

    #[test]
    fn garbage_json_is_rejected() {
        assert!(Plan::from_json("not json").is_none());
        assert!(Journal::from_json("{").is_none());
    }

    #[test]
    fn preset_names() {
        assert_eq!(Preset::from_name("balanced"), Some(Preset::Balanced));
        assert_eq!(Preset::from_name("x"), None);
    }
}
