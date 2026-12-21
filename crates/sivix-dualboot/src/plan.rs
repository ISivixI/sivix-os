//! Every change Sivix makes to the firmware or the disk, as data.
//!
//! Nothing here runs anything. A [`Plan`] is what the confirmation screen reads out, what
//! dry-run mode writes to the log, and what `exec` carries out one step at a time.

use serde::{Deserialize, Serialize};

use crate::boot;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fs {
    /// The shared partition both systems read and write.
    ExFat,
    /// The installer's own small boot partition.
    Fat32,
    /// Left unformatted for the distro's installer to deal with.
    Unformatted,
}

impl Fs {
    pub fn label(&self) -> &'static str {
        match self {
            Fs::ExFat => "exFAT",
            Fs::Fat32 => "FAT32",
            Fs::Unformatted => "unformatted",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    /// `powercfg /h on`.
    EnableHibernate,
    /// `powercfg /h off` — only ever used to put back what was found.
    DisableHibernate,
    /// Turn Fast Startup off (`HiberbootEnabled`), so the Windows disk is never left half
    /// shut down.
    SetFastStartup { on: bool },
    /// Suspend BitLocker for a fixed number of reboots, so changing the boot target
    /// doesn't ask for the recovery key.
    SuspendBitlocker { drive: String, reboots: u32 },
    ResumeBitlocker { drive: String },
    /// The one-shot UEFI variable: boot this entry next time, then forget it.
    SetBootNext { entry: u16 },
    ClearBootNext,
    SetBootOrder { order: Vec<u16> },
    /// Add a firmware entry pointing at a loader on an EFI system partition.
    CreateBootEntry {
        description: String,
        /// GPT GUID of the partition holding the loader.
        partition_guid: String,
        loader: String,
    },
    DeleteBootEntry { entry: u16 },
    /// Boot the entry `CreateBootEntry` just made, next time only. Its number isn't known
    /// until it exists, so the plan refers to it this way.
    BootNextCreated,
    /// Hand the machine over: Windows goes to sleep on disk, with everything still open.
    HibernateWindows,
    Reboot,
    /// Give `bytes` back from a Windows volume, through the Windows Storage Management API.
    ShrinkVolume { drive: String, bytes: u64 },
    /// Take free space back into a Windows volume.
    ExtendVolume { drive: String, bytes: u64 },
    CreatePartition { bytes: u64, fs: Fs, label: String },
    /// Identified by where it starts, because drive letters move around.
    DeletePartition { start_bytes: u64 },
    /// Fetch and verify a distro image.
    DownloadIso { distro: String },
    /// Unpack the installer and its answer file onto the installer partition.
    StageInstaller { distro: String },
}

impl Op {
    /// Whether this needs the elevated helper rather than the signed-in user.
    pub fn needs_admin(&self) -> bool {
        !matches!(self, Op::DownloadIso { .. })
    }

    /// Whether the journal can put things back exactly as they were.
    pub fn reversible(&self) -> bool {
        !matches!(
            self,
            Op::ShrinkVolume { .. }
                | Op::DeletePartition { .. }
                | Op::HibernateWindows
                | Op::Reboot
        )
    }

    /// Whether this writes to a disk, as opposed to the firmware or a Windows setting.
    pub fn touches_disk(&self) -> bool {
        matches!(
            self,
            Op::ShrinkVolume { .. }
                | Op::ExtendVolume { .. }
                | Op::CreatePartition { .. }
                | Op::DeletePartition { .. }
                | Op::StageInstaller { .. }
        )
    }

    /// One line in the user's words, for the confirmation screen and the log.
    pub fn describe(&self) -> String {
        let gb = |b: u64| format!("{:.0} GB", b as f64 / 1_000_000_000.0);
        match self {
            Op::EnableHibernate => "Turn hibernation on in Windows".into(),
            Op::DisableHibernate => "Turn hibernation back off".into(),
            Op::SetFastStartup { on } => {
                format!("Turn Fast Startup {}", if *on { "on" } else { "off" })
            }
            Op::SuspendBitlocker { drive, reboots } => format!(
                "Pause BitLocker on {drive} for {reboots} restart{}",
                if *reboots == 1 { "" } else { "s" }
            ),
            Op::ResumeBitlocker { drive } => format!("Turn BitLocker protection back on for {drive}"),
            Op::SetBootNext { entry } => {
                format!("Start {} next time, this once", boot::var_name(*entry))
            }
            Op::ClearBootNext => "Forget the one-off boot choice".into(),
            Op::SetBootOrder { order } => format!(
                "Set the boot order to {}",
                order.iter().map(|e| boot::var_name(*e)).collect::<Vec<_>>().join(", ")
            ),
            Op::CreateBootEntry { description, loader, .. } => {
                format!("Add the firmware entry \"{description}\" for {loader}")
            }
            Op::DeleteBootEntry { entry } => {
                format!("Remove the firmware entry {}", boot::var_name(*entry))
            }
            Op::BootNextCreated => "Start the entry just added, next time, this once".into(),
            Op::HibernateWindows => "Hibernate Windows, with everything still open".into(),
            Op::Reboot => "Restart the PC".into(),
            Op::ShrinkVolume { drive, bytes } => {
                format!("Shrink {drive} by {} to make room", gb(*bytes))
            }
            Op::ExtendVolume { drive, bytes } => format!("Give {} back to {drive}", gb(*bytes)),
            Op::CreatePartition { bytes, fs, label } => {
                format!("Create a {} {} partition called {label}", gb(*bytes), fs.label())
            }
            Op::DeletePartition { start_bytes } => {
                format!("Delete the partition starting at {}", gb(*start_bytes))
            }
            Op::DownloadIso { distro } => format!("Download the {distro} image and check it"),
            Op::StageInstaller { distro } => {
                format!("Write the {distro} installer and its answers to the boot partition")
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub op: Op,
    /// Why this step is in the plan, shown when the user asks.
    pub reason: String,
}

fn step(op: Op, reason: &str) -> Step {
    Step { op, reason: reason.into() }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub steps: Vec<Step>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
    /// Whether anything here writes to a disk, i.e. whether the backup warning is shown.
    pub fn touches_disk(&self) -> bool {
        self.steps.iter().any(|s| s.op.touches_disk())
    }
    /// Steps the journal could not put back.
    pub fn one_way(&self) -> Vec<&Step> {
        self.steps.iter().filter(|s| !s.op.reversible()).collect()
    }
    pub fn describe(&self) -> Vec<String> {
        self.steps.iter().map(|s| s.op.describe()).collect()
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
    pub fn from_json(s: &str) -> Option<Plan> {
        serde_json::from_str(s).ok()
    }
}

/// What the machine looked like when the plan was built, so the plan only carries the
/// steps that are actually needed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub hibernate_on: bool,
    pub fast_startup_on: bool,
    /// `Some(drive)` when BitLocker protects the system drive.
    pub bitlocker: Option<String>,
}

/// Windows → Linux. `entry` is the firmware entry Linux boots from.
pub fn switch_to_linux(entry: u16, state: &State, hibernate: bool) -> Plan {
    let mut steps = Vec::new();
    if hibernate && !state.hibernate_on {
        steps.push(step(
            Op::EnableHibernate,
            "Windows has to be able to hibernate for your apps to still be there afterwards.",
        ));
    }
    if let Some(drive) = &state.bitlocker {
        steps.push(step(
            Op::SuspendBitlocker { drive: drive.clone(), reboots: 1 },
            "Changing which system starts counts as a boot change, which would otherwise ask for your BitLocker recovery key.",
        ));
    }
    steps.push(step(
        Op::SetBootNext { entry },
        "The firmware starts Linux once, without changing which system starts by default.",
    ));
    steps.push(if hibernate {
        step(
            Op::HibernateWindows,
            "Windows sleeps on disk, so it comes back exactly as you left it. Wi-Fi is off until then, so Linux can use the card.",
        )
    } else {
        step(
            Op::Reboot,
            "Hibernation isn't available, so Windows restarts instead and your apps close.",
        )
    });
    Plan { steps }
}

/// Puts Linux back as the thing that boots by default, or Windows.
pub fn set_default(entry: u16, order: &[u16]) -> Plan {
    let mut new: Vec<u16> = vec![entry];
    new.extend(order.iter().copied().filter(|e| *e != entry));
    Plan {
        steps: vec![step(
            Op::SetBootOrder { order: new },
            "This is the system that starts when you just turn the PC on.",
        )],
    }
}

/// Removing an installed distro.
pub fn remove(entry: u16, partition_start: u64, give_back: Option<(String, u64)>) -> Plan {
    let mut steps = vec![
        step(
            Op::DeleteBootEntry { entry },
            "So the firmware stops offering a system that isn't there any more.",
        ),
        step(
            Op::DeletePartition { start_bytes: partition_start },
            "This erases the Linux install and everything in it.",
        ),
    ];
    if let Some((drive, bytes)) = give_back {
        steps.push(step(
            Op::ExtendVolume { drive, bytes },
            "The freed space goes back to Windows.",
        ));
    }
    Plan { steps }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain() -> State {
        State { hibernate_on: true, fast_startup_on: false, bitlocker: None }
    }

    #[test]
    fn the_simplest_switch_is_two_steps() {
        let p = switch_to_linux(3, &plain(), true);
        assert_eq!(
            p.steps.iter().map(|s| s.op.clone()).collect::<Vec<_>>(),
            vec![Op::SetBootNext { entry: 3 }, Op::HibernateWindows]
        );
        assert!(!p.touches_disk());
    }

    #[test]
    fn hibernation_is_turned_on_first_when_it_is_off() {
        let state = State { hibernate_on: false, ..plain() };
        let p = switch_to_linux(3, &state, true);
        assert_eq!(p.steps[0].op, Op::EnableHibernate);
    }

    #[test]
    fn bitlocker_is_paused_before_the_boot_target_changes() {
        let state = State { bitlocker: Some("C:".into()), ..plain() };
        let p = switch_to_linux(3, &state, true);
        let at = |op: &Op| p.steps.iter().position(|s| s.op == *op).expect("step");
        assert!(
            at(&Op::SuspendBitlocker { drive: "C:".into(), reboots: 1 })
                < at(&Op::SetBootNext { entry: 3 }),
            "the key prompt would appear"
        );
    }

    #[test]
    fn without_hibernation_it_restarts_and_says_so() {
        let p = switch_to_linux(3, &plain(), false);
        assert_eq!(p.steps.last().unwrap().op, Op::Reboot);
        assert!(p.steps.last().unwrap().reason.contains("close"));
    }

    #[test]
    fn a_switch_never_writes_to_a_disk() {
        for hibernate in [true, false] {
            let state = State { hibernate_on: false, fast_startup_on: true, bitlocker: Some("C:".into()) };
            assert!(!switch_to_linux(1, &state, hibernate).touches_disk());
        }
    }

    #[test]
    fn setting_a_default_keeps_the_other_entries() {
        let p = set_default(5, &[1, 5, 9]);
        assert_eq!(p.steps[0].op, Op::SetBootOrder { order: vec![5, 1, 9] });
    }

    #[test]
    fn removing_a_distro_is_flagged_as_one_way() {
        let p = remove(4, 300_000_000_000, Some(("C:".into(), 120_000_000_000)));
        assert!(p.touches_disk());
        let one_way = p.one_way();
        assert_eq!(one_way.len(), 1);
        assert!(one_way[0].op.describe().starts_with("Delete the partition"));
    }

    #[test]
    fn every_op_describes_itself_in_words() {
        let ops = [
            Op::EnableHibernate,
            Op::DisableHibernate,
            Op::SetFastStartup { on: false },
            Op::SuspendBitlocker { drive: "C:".into(), reboots: 1 },
            Op::ResumeBitlocker { drive: "C:".into() },
            Op::SetBootNext { entry: 1 },
            Op::ClearBootNext,
            Op::SetBootOrder { order: vec![1, 2] },
            Op::CreateBootEntry {
                description: "Linux (Sivix OS)".into(),
                partition_guid: "A".into(),
                loader: "\\EFI\\ubuntu\\shimx64.efi".into(),
            },
            Op::DeleteBootEntry { entry: 2 },
            Op::BootNextCreated,
            Op::HibernateWindows,
            Op::Reboot,
            Op::ShrinkVolume { drive: "C:".into(), bytes: 1 },
            Op::ExtendVolume { drive: "C:".into(), bytes: 1 },
            Op::CreatePartition { bytes: 1, fs: Fs::ExFat, label: "Shared".into() },
            Op::DeletePartition { start_bytes: 1 },
            Op::DownloadIso { distro: "Ubuntu".into() },
            Op::StageInstaller { distro: "Ubuntu".into() },
        ];
        for op in ops {
            let d = op.describe();
            assert!(d.len() > 8 && !d.contains("{"), "{op:?} describes itself as {d:?}");
        }
    }

    #[test]
    fn a_plan_survives_the_trip_to_the_elevated_helper() {
        let p = switch_to_linux(3, &State { bitlocker: Some("C:".into()), ..plain() }, true);
        assert_eq!(Plan::from_json(&p.to_json()), Some(p));
    }
}
