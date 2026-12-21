//! The arithmetic of making room, and the rules that stop it going wrong.
//!
//! Separate from the code that resizes anything, so the rules can be tested: everything
//! here is numbers in, numbers out.

use serde::{Deserialize, Serialize};

use crate::plan::{Fs, Op, Plan, Step};

/// How much room Windows is left with beyond the smallest size it says it can take. At its
/// absolute floor Windows has no space to update itself, so Sivix never takes it there.
pub const HEADROOM: u64 = 20_000_000_000;

/// The smallest shared partition worth creating.
pub const SHARED_MIN: u64 = 8_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Room {
    /// What the Windows volume is now.
    pub current: u64,
    /// The smallest Windows says it can be shrunk to.
    pub floor: u64,
}

impl Room {
    /// The most that could be handed over, keeping Windows' headroom.
    pub fn available(&self) -> u64 {
        let usable_floor = self.floor.saturating_add(HEADROOM);
        self.current.saturating_sub(usable_floor)
    }

    /// The size the Windows volume becomes if `give_away` bytes are taken from it.
    pub fn after(&self, give_away: u64) -> Result<u64, String> {
        if give_away == 0 {
            return Err("nothing was asked for".into());
        }
        if give_away > self.available() {
            return Err(format!(
                "Windows can only give back {:.0} GB, and {:.0} GB was asked for",
                self.available() as f64 / 1e9,
                give_away as f64 / 1e9
            ));
        }
        Ok(self.current - give_away)
    }
}

/// Shrinking Windows and creating what Linux needs. `linux` is left unformatted for the
/// distro's own installer; `shared` is the exFAT partition both systems can write to.
pub fn make_room(drive: &str, room: Room, linux: u64, shared: u64) -> Result<Plan, String> {
    if linux == 0 {
        return Err("Linux was given no space".into());
    }
    if shared > 0 && shared < SHARED_MIN {
        return Err(format!(
            "a shared partition under {:.0} GB isn't worth making",
            SHARED_MIN as f64 / 1e9
        ));
    }
    let total = linux.checked_add(shared).ok_or("those sizes don't add up")?;
    room.after(total)?;
    let step = |op: Op, reason: &str| Step { op, reason: reason.into() };
    let mut steps = vec![step(
        Op::ShrinkVolume { drive: drive.into(), bytes: total },
        "Windows gives back space it isn't using. Your files stay where they are.",
    )];
    if shared > 0 {
        steps.push(step(
            Op::CreatePartition {
                bytes: shared,
                fs: Fs::ExFat,
                label: crate::SHARED_LABEL.into(),
            },
            "exFAT is the one format both systems can safely read and write.",
        ));
    }
    steps.push(step(
        Op::CreatePartition { bytes: linux, fs: Fs::Unformatted, label: "Linux".into() },
        "Left empty for the distro's own installer to format the way it wants.",
    ));
    Ok(Plan { steps })
}

/// The installer's own small partition: big enough for any image Sivix will copy onto it.
pub const INSTALLER_BYTES: u64 = 12_000_000_000;

/// Freed on top of what was asked for. Windows rounds each new partition up to a whole
/// megabyte, so freeing exactly the total leaves the last one with no room.
pub const SLACK_BYTES: u64 = 64 * 1_048_576;

/// The whole disk side of an install: room for Linux, the shared partition, and the
/// temporary FAT32 partition the installer itself runs from. The installer partition is
/// created last so it is the one at the end of the disk, which is the one removed again.
pub fn install_space(drive: &str, room: Room, linux: u64, shared: u64) -> Result<Plan, String> {
    // Validate the actual requested shared size before adding installer space.
    // Otherwise a tiny shared partition would bypass make_room's minimum.
    if shared > 0 && shared < SHARED_MIN {
        return Err(format!("a shared partition under {:.0} GB isn't worth making", SHARED_MIN as f64 / 1e9));
    }
    let mut plan = make_room(
        drive,
        room,
        linux,
        shared.checked_add(INSTALLER_BYTES).ok_or("those sizes don't add up")?,
    )?;
    // make_room asked for the installer's space as part of the shared partition; undo that
    // and give the installer its own.
    for step in plan.steps.iter_mut() {
        if let Op::CreatePartition { bytes, fs: Fs::ExFat, .. } = &mut step.op {
            *bytes = shared;
        }
    }
    if shared == 0 {
        plan.steps.retain(|s| !matches!(s.op, Op::CreatePartition { fs: Fs::ExFat, .. }));
    }
    for step in plan.steps.iter_mut() {
        if let Op::ShrinkVolume { bytes, .. } = &mut step.op {
            let total = bytes.checked_add(SLACK_BYTES).ok_or("those sizes don't add up")?;
            if total > room.available() {
                return Err("there isn't quite enough room; pick a slightly smaller size".into());
            }
            *bytes = total;
        }
    }
    plan.steps.push(Step {
        op: Op::CreatePartition {
            bytes: INSTALLER_BYTES,
            fs: Fs::Fat32,
            label: "SIVIXINST".into(),
        },
        reason: "The installer runs from here, and this partition is deleted once it has finished."
            .into(),
    });
    Ok(plan)
}

/// What the disk slider offers: the floor, the top, and where it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slider {
    pub min: u64,
    pub max: u64,
    pub start: u64,
}

/// `min_gib` comes from the distro. The slider starts at the recommended size, or at
/// whatever is actually available when that is less.
pub fn slider(room: Room, min_gib: u32, recommended_gib: u32) -> Option<Slider> {
    let min = min_gib as u64 * 1_000_000_000;
    let max = room.available();
    if max < min {
        return None;
    }
    let start = (recommended_gib as u64 * 1_000_000_000).clamp(min, max);
    Some(Slider { min, max, start })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1_000_000_000;

    fn room(current_gb: u64, floor_gb: u64) -> Room {
        Room { current: current_gb * GB, floor: floor_gb * GB }
    }

    #[test]
    fn windows_keeps_its_headroom() {
        // 1 TB volume that could in theory go down to 300 GB.
        let r = room(1000, 300);
        assert_eq!(r.available(), 680 * GB);
        assert_eq!(r.after(680 * GB), Ok(320 * GB));
        assert!(r.after(681 * GB).is_err());
    }

    #[test]
    fn a_full_disk_offers_nothing() {
        let r = room(500, 495);
        assert_eq!(r.available(), 0);
        assert!(r.after(1).is_err());
        assert!(slider(r, 30, 120).is_none());
    }

    #[test]
    fn asking_for_nothing_is_refused_rather_than_ignored() {
        assert!(room(1000, 300).after(0).is_err());
    }

    #[test]
    fn the_plan_shrinks_once_and_creates_both_partitions() {
        let p = make_room("C:", room(1000, 300), 120 * GB, 50 * GB).expect("plan");
        assert_eq!(
            p.describe(),
            vec![
                "Shrink C: by 170 GB to make room",
                "Create a 50 GB exFAT partition called Shared",
                "Create a 120 GB unformatted partition called Linux",
            ]
        );
        assert!(p.touches_disk());
    }

    #[test]
    fn the_shared_partition_is_optional() {
        let p = make_room("C:", room(1000, 300), 120 * GB, 0).expect("plan");
        assert_eq!(p.steps.len(), 2);
        assert!(!p.describe().iter().any(|d| d.contains("exFAT")));
    }

    #[test]
    fn a_pointlessly_small_shared_partition_is_refused() {
        assert!(make_room("C:", room(1000, 300), 120 * GB, 2 * GB).is_err());
    }

    #[test]
    fn a_plan_bigger_than_the_disk_is_refused() {
        assert!(make_room("C:", room(1000, 300), 900 * GB, 0).is_err());
        // And the arithmetic can't be made to wrap round.
        assert!(make_room("C:", room(1000, 300), u64::MAX, 8 * GB).is_err());
    }

    #[test]
    fn an_install_also_makes_room_for_the_installer_itself() {
        let p = install_space("C:", room(1000, 300), 120 * GB, 50 * GB).expect("plan");
        let d = p.describe();
        assert_eq!(d.len(), 4);
        assert!(d[0].contains("Shrink C: by 182 GB"), "{:?}", d[0]);
        assert!(d[1].contains("50 GB exFAT"), "{:?}", d[1]);
        assert!(d[2].contains("120 GB unformatted"), "{:?}", d[2]);
        assert!(d[3].contains("FAT32 partition called SIVIXINST"), "{:?}", d[3]);
    }

    #[test]
    fn an_install_without_a_shared_partition_still_gets_an_installer_one() {
        let p = install_space("C:", room(1000, 300), 120 * GB, 0).expect("plan");
        assert_eq!(p.steps.len(), 3);
        assert!(!p.describe().iter().any(|d| d.contains("exFAT")));
    }

    #[test]
    fn an_install_rejects_a_too_small_shared_partition() {
        assert!(install_space("D:", room(1000, 300), 120 * GB, 2 * GB).is_err());
    }

    #[test]
    fn the_slider_starts_at_the_recommended_size_when_it_fits() {
        let s = slider(room(1000, 300), 30, 120).expect("slider");
        assert_eq!((s.min, s.start, s.max), (30 * GB, 120 * GB, 680 * GB));
        // With little room it starts as high as it can instead.
        let s = slider(room(400, 300), 30, 120).expect("slider");
        assert_eq!((s.min, s.start, s.max), (30 * GB, 80 * GB, 80 * GB));
    }
}

/// What Linux will call a partition of this disk. Windows knows the partition's number and
/// how the disk is attached, and those two decide the name: NVMe disks number their
/// partitions with a `p` in front, SATA and USB disks don't.
///
/// It is a derivation rather than a reading, so the installer is told the name *and* the
/// partition's size, and refuses if what it finds there doesn't match.
pub fn linux_device(bus: &str, partition: u32) -> String {
    match bus.to_ascii_uppercase().as_str() {
        "NVME" => format!("/dev/nvme0n1p{partition}"),
        "MMC" | "SD" => format!("/dev/mmcblk0p{partition}"),
        _ => format!("/dev/sda{partition}"),
    }
}

#[cfg(test)]
mod device_tests {
    use super::*;

    #[test]
    fn nvme_partitions_get_a_p() {
        assert_eq!(linux_device("NVMe", 5), "/dev/nvme0n1p5");
        assert_eq!(linux_device("nvme", 1), "/dev/nvme0n1p1");
    }

    #[test]
    fn everything_else_is_a_plain_letter() {
        assert_eq!(linux_device("SATA", 5), "/dev/sda5");
        assert_eq!(linux_device("RAID", 3), "/dev/sda3");
        assert_eq!(linux_device("", 1), "/dev/sda1");
    }

    #[test]
    fn a_card_reader_has_its_own_naming() {
        assert_eq!(linux_device("MMC", 2), "/dev/mmcblk0p2");
    }
}

