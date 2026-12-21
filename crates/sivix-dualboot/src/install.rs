//! Installing a distro, from "Ubuntu" to "the installer is running".
//!
//! Three phases, because only the middle one needs administrator rights:
//!
//! 1. the image is fetched and checked, as the signed-in user, with no prompt;
//! 2. one elevated run makes room, copies the installer onto its own partition, writes the
//!    answer file and points the firmware at it;
//! 3. the PC restarts into the installer.
//!
//! The elevated half is given the distro and the sizes, nothing else: it measures the disk,
//! builds the plan itself, and checks the image's hash again before it uses it, so a path
//! handed across the prompt can't be swapped for another file.

use std::path::{Path, PathBuf};

use sivix_core::log;

use crate::answers::Answers;
use crate::apply::{self, run_plan};
use crate::catalog::{self, Distro};
use crate::checks::Gate;
use crate::fetch;
use crate::install_safety::{self, PartitionIdentity};
use crate::plan::{Op, Plan, Step};
use crate::probe;
use crate::space;
use crate::stage::{self, Target, LOADER};

/// Everything that has to be true before a disk is touched.
pub fn preflight() -> Result<(), String> {
    let report = probe::report();
    if report.allows(Gate::Disk) {
        return Ok(());
    }
    let why: Vec<String> = report
        .blockers(Gate::Disk)
        .iter()
        .map(|f| {
            let title = crate::checks::check(&f.id).map(|c| c.title).unwrap_or(&f.id);
            format!("{title} ({})", f.detail)
        })
        .collect();
    Err(why.join("; "))
}

/// Real installation is held behind a per-distro VM validation gate even
/// when the user turns practice mode off. Do not confuse this with a disk error.
const VALIDATED_NATIVE_DISTROS: &[&str] = &[];

fn require_validated_install(distro: &Distro) -> Result<(), String> {
    // The owner of this PC chose to try Fedora on real hardware before it is validated.
    // The drive is restricted separately, in `require_real_drive`.
    if cfg!(feature = "native-real") && distro.id == "fedora" {
        return Ok(());
    }
    if VALIDATED_NATIVE_DISTROS.contains(&distro.id) {
        return Ok(());
    }
    if cfg!(feature = "native-vm-lab") && crate::lab::candidate(distro.id) {
        return crate::lab::verify_guest();
    }
    Err(format!("{} native installation is not validated yet. Turn Practice Mode on to download and verify its ISO. No partitions or boot settings were changed.", distro.name))
}

/// The one drive the real-hardware build may change.
pub const REAL_DRIVE: &str = "F";

fn require_real_drive(letter: &str) -> Result<(), String> {
    if cfg!(feature = "native-real") && letter != REAL_DRIVE {
        return Err(format!("This build only installs to drive {REAL_DRIVE}:. Nothing was changed on {letter}:."));
    }
    Ok(())
}

/// Validate the *chosen* volume's measured bounds and plan, without touching
/// any partition. The Windows system disk is not a substitute for F: or D:.
fn selected_plan(letter: &str, disk: &probe::Disk, linux_bytes: u64, shared_bytes: u64) -> Result<Plan, String> {
    let letter = install_safety::normalize_drive(letter)?;
    if !disk.style.eq_ignore_ascii_case("GPT") || disk.bus.eq_ignore_ascii_case("USB") {
        return Err(format!("{letter}: Linux needs an internal GPT disk"));
    }
    if !disk.partitions.iter().any(|p| p.letter.as_deref().is_some_and(|l| l.eq_ignore_ascii_case(&letter))) {
        return Err(format!("{letter}: the selected partition was not found on the disk"));
    }
    let room = disk.checked_room().ok_or_else(|| format!("{letter}: shrink limit could not be measured; administrator access may be required"))?;
    space::install_space(&format!("{letter}:"), room, linux_bytes, shared_bytes)
        .map_err(|why| format!("{letter}: {why}"))
}

/// Elevated, read-only gate for the selected drive and the requested sizes.
fn selected_preflight(letter: &str, linux_bytes: u64, shared_bytes: u64) -> Result<(Plan, Vec<PartitionIdentity>), String> {
    if !probe::is_uefi() {
        return Err("Windows is not running in UEFI mode".into());
    }
    let disk = probe::disk_of_letter(letter)
        .ok_or_else(|| format!("{letter}: selected disk could not be read"))?;
    let plan = selected_plan(letter, &disk, linux_bytes, shared_bytes)?;
    let before = identities(&disk)?;
    probe::check_volume_health(letter)?;
    let after = probe::disk_of_letter(letter).ok_or("The selected disk could not be read after its filesystem check.")?;
    if identities(&after)? != before {
        return Err("The selected disk changed during the filesystem check. Nothing was resized.".into());
    }
    Ok((plan, before))
}

/// Phase one: the image, checked against the mirror's own published hash.
pub fn get_image(
    distro: &Distro,
    progress: &dyn Fn(u64, u64),
    cancel: &dyn Fn() -> bool,
) -> Result<PathBuf, String> {
    let found = fetch::resolve(distro)?;
    let (hash, published_size) = fetch::expected_image(&found)?;
    fetch::download_with_size(&found, &hash, published_size, progress, cancel)
}

/// Phase two and three, from inside the elevated helper.
pub fn run_admin(
    distro_id: &str,
    linux_gib: u64,
    shared_gib: u64,
    iso: &Path,
    dry_run: bool,
    letter: &str,
) -> Result<(), String> {
    let distro = catalog::find(distro_id).ok_or("no distro by that name")?;
    // Never trust raw helper arguments to disable practice mode or select a drive.
    let dry_run = dry_run || sivix_core::config::Config::load().dualboot_dry_run;
    let letter = install_safety::normalize_drive(letter)?;
    if linux_gib < distro.min_gib as u64 {
        return Err(format!("{} needs at least {} GB", distro.name, distro.min_gib));
    }
    let linux_bytes = install_safety::gigabytes(linux_gib)?;
    let shared_bytes = install_safety::gigabytes(shared_gib)?;
    if !dry_run {
        require_validated_install(distro)?;
        require_real_drive(&letter)?;
        if cfg!(feature = "native-real") {
            probe::check_windows_esp()?;
        } else if !VALIDATED_NATIVE_DISTROS.contains(&distro.id) {
            crate::lab::verify_virtual_disks(&letter)?;
        }
    }
    // Fedora also needs a swap file as large as RAM; refuse before anything is resized.
    if distro.id == "fedora" && !cfg!(feature = "native-real") {
        crate::fedora_netinstall::swap_mib(probe::total_ram(), linux_bytes)?;
    }
    crate::disk::set_target(&letter);
    let (partitions, before_ids) = selected_preflight(&letter, linux_bytes, shared_bytes)?;

    // The path came across the prompt, so the file is checked again on this side.
    let found = fetch::resolve(distro)?;
    let expect = fetch::expected_hash(&found)?;
    let got = fetch::file_hash(iso)?;
    if got != expect {
        return Err("the image doesn't match the checksum the mirror published".into());
    }
    // Do not shrink a volume and only then discover the ISO cannot be staged.
    stage::inspect(distro, iso)?;

    if !dry_run {
        // A protected or unknown volume is not a safe automated resize target.
        for volume in ["C".to_string(), letter.clone()] {
            match probe::bitlocker_on(&format!("{volume}:")) {
                Some(false) => {}
                Some(true) => return Err(format!("BitLocker protects {volume}:. Automatic partitioning is not allowed.")),
                None => return Err(format!("BitLocker status for {volume}: is unknown. Nothing was changed.")),
            }
        }
        if crate::disk::volume_letter_by_label("SIVIXINST").is_ok() {
            return Err("A previous Sivix installer partition is still present. Inspect it before starting another install.".into());
        }
    }

    // Recheck size and identity after the verified image was inspected; any
    // discrepancy fails before the first new partition.
    let current = probe::disk_of_letter(&letter).ok_or("The selected disk couldn't be read again.")?;
    if identities(&current)? != before_ids {
        return Err("The selected disk changed during preflight. No partitions were modified.".into());
    }
    let fresh = selected_plan(&letter, &current, linux_bytes, shared_bytes)?;
    if partitions != fresh {
        return Err("The selected drive's shrink plan changed. No partitions were modified.".into());
    }
    if !dry_run && !cfg!(feature = "native-real") && !VALIDATED_NATIVE_DISTROS.contains(&distro.id) {
        crate::lab::verify_virtual_disks(&letter)?;
    }
    run_plan(&format!("install {distro_id}: partitions"), &partitions, dry_run)?;

    if dry_run {
        log::line("dualboot (dry run): the partitions would now exist, so the copy stops here");
        return Ok(());
    }

    // The installer partition is the FAT32 one Sivix just labelled.
    let disk = probe::disk_of_letter(&letter).ok_or("this PC's disk couldn't be read")?;
    let windows = probe::system_disk().ok_or("this PC's Windows disk couldn't be read")?;
    let after_ids = identities(&disk)?;
    let installer_letter = crate::disk::volume_letter_by_label("SIVIXINST")?;
    let (root, installer) = install_safety::identify_new(
        &before_ids, &after_ids, &letter, linux_bytes, shared_bytes,
        space::INSTALLER_BYTES, space::SLACK_BYTES, &installer_letter,
    )?;
    let target = Target { letter: installer_letter, guid: installer.guid.clone() };
    let answers = answers_for(&windows, &root.guid)?;
    let loader = stage::stage(distro, iso, &target, &answers, linux_bytes)?;
    debug_assert_eq!(loader, LOADER);
    if distro.id == "fedora" {
        let esp = answers.esp.strip_prefix("/dev/disk/by-partuuid/").ok_or("Missing EFI identity")?;
        crate::proof::record_pending(&root.guid, esp, &target.guid)?;
    }

    let boot = Plan {
        steps: vec![
            Step {
                op: Op::CreateBootEntry {
                    description: "Sivix installer".into(),
                    partition_guid: target.guid.clone(),
                    loader,
                },
                reason: "The firmware needs an entry to start the installer from.".into(),
            },
            Step {
                op: Op::BootNextCreated,
                reason: "Once only: the default boot stays whatever it is now.".into(),
            },
            Step {
                op: Op::Reboot,
                reason: "The install runs on the next start.".into(),
            },
        ],
    };
    run_plan(&format!("install {distro_id}: start"), &boot, false)
}

fn identities(disk: &probe::Disk) -> Result<Vec<PartitionIdentity>, String> {
    disk.partitions.iter().map(|p| {
        Ok(PartitionIdentity {
            guid: p.guid.clone().ok_or("A partition has no GPT GUID.")?,
            size: p.size,
            offset: p.offset,
            letter: p.letter.clone(),
        })
    }).collect()
}

fn answers_for(
    windows: &probe::Disk,
    linux_guid: &str,
) -> Result<Answers, String> {
    // The boot loader goes on Windows' own EFI partition, which can be on another disk.
    let esp = windows
        .partitions
        .iter()
        .find(|p| p.kind.to_ascii_lowercase().contains("system"))
        .ok_or("this PC has no EFI system partition")?;
    let (locale, keyboard, timezone) = probe::region();
    Ok(Answers {
        target: format!("/dev/disk/by-partuuid/{}", linux_guid.to_ascii_lowercase()),
        esp: format!("/dev/disk/by-partuuid/{}", esp.guid.as_ref().ok_or("The EFI partition has no GPT GUID.")?.to_ascii_lowercase()),
        hostname: "sivix".into(),
        locale,
        keyboard,
        timezone,
        ram_bytes: probe::total_ram(),
        nvidia: probe::has_nvidia(),
    })
}

/// Practice mode is a download-and-checksum test, not a disk-layout test.
fn install_flow(
    practice: bool,
    check_disk: impl FnOnce() -> Result<(), String>,
    download: impl FnOnce() -> Result<PathBuf, String>,
    prepare_disk: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    if !practice {
        check_disk()?;
    }
    let iso = download()?;
    if practice {
        log::line(&format!("dualboot: practice download verified at {}; no partitioning, elevation or boot changes", iso.display()));
        return Ok(());
    }
    prepare_disk(&iso)
}

/// The whole install, from the signed-in user's side: check, fetch, then one prompt for the
/// rest. Practice mode only downloads and verifies the image; no disk preparation runs.
pub fn install(
    distro_id: &str,
    linux_gib: u64,
    shared_gib: u64,
    dry_run: bool,
    letter: &str,
    progress: &dyn Fn(u64, u64),
    cancel: &dyn Fn() -> bool,
) -> Result<(), String> {
    let distro = catalog::find(distro_id).ok_or("no distro by that name")?;
    let letter = install_safety::normalize_drive(letter)?;
    if linux_gib < distro.min_gib as u64 {
        return Err(format!(
            "{} needs at least {} GB",
            distro.name,
            distro.min_gib
        ));
    }
    install_safety::gigabytes(linux_gib)?;
    install_safety::gigabytes(shared_gib)?;
    install_flow(
        dry_run,
        || {
            require_validated_install(distro)?;
            require_real_drive(&letter)?;
            if !probe::is_uefi() {
                return Err("Windows is not running in UEFI mode".into());
            }
            // The authoritative, read-only shrink and health checks run in
            // the elevated helper against the selected volume, not C:.
            Ok(())
        },
        || get_image(distro, progress, cancel),
        |iso| {
            log::line(&format!("dualboot: installing {} from {}", distro.name, iso.display()));
            let _ = std::fs::remove_file(apply::result_path());
            match apply::elevate_until_done(&format!(
                "--dualboot-install-admin {distro_id} {linux_gib} {shared_gib} \"{}\" --drive {letter}",
                iso.display()
            )) {
                apply::Elevation::Done(0) => Ok(()),
                apply::Elevation::Done(_) => {
                    let said = std::fs::read_to_string(apply::result_path()).unwrap_or_default();
                    let _ = std::fs::remove_file(apply::result_path());
                    Err(if said.trim().is_empty() {
                        "the install stopped before it finished".into()
                    } else {
                        said.trim().to_string()
                    })
                }
                apply::Elevation::Declined => Err("You didn't allow the change, so nothing happened.".into()),
                apply::Elevation::Failed(why) => Err(why),
            }
        },
    )
}

#[cfg(test)]
mod practice_tests {
    use super::*;

    fn test_disk(letter: &str, current: u64, floor: Option<u64>) -> probe::Disk {
        probe::Disk {
            style: "GPT".into(), size: current, model: "disposable test disk".into(),
            partitions: vec![probe::Partition {
                number: 1, letter: Some(letter.into()), offset: 1_048_576,
                size: current, kind: "Basic".into(), guid: Some("11111111-1111-1111-1111-111111111111".into()),
            }],
            shrink_floor: floor, c_free: Some(current / 2), c_size: Some(current),
            sector_bytes: 512, bus: "NVMe".into(),
        }
    }

    #[test]
    fn selected_f_volume_not_c_can_supply_the_install() {
        let chosen = test_disk("F", 500_000_000_000, Some(200_000_000_000));
        let plan = selected_plan("F", &chosen, 100_000_000_000, 32_000_000_000).unwrap();
        assert!(matches!(&plan.steps[0].op, Op::ShrinkVolume { drive, bytes } if drive == "F:" && *bytes == 144_000_000_000 + space::SLACK_BYTES));
        assert!(selected_plan("C", &chosen, 100_000_000_000, 0).is_err());
    }

    #[test]
    fn unknown_shrink_limit_is_not_zero_space() {
        let chosen = test_disk("F", 500_000_000_000, None);
        let err = selected_plan("F", &chosen, 100_000_000_000, 0).unwrap_err();
        assert!(err.contains("F: shrink limit could not be measured"));
    }

    #[test]
    fn unvalidated_catalog_distros_remain_blocked_in_normal_build() {
        assert!(VALIDATED_NATIVE_DISTROS.is_empty());
        if !cfg!(any(feature = "native-vm-lab", feature = "native-real")) {
            for distro in crate::catalog::DISTROS {
                assert!(require_validated_install(distro).is_err());
            }
        }
        assert!(!crate::lab::candidate("bazzite"));
    }

    #[test]
    fn real_hardware_build_only_touches_f() {
        assert!(require_real_drive("F").is_ok());
        assert_eq!(require_real_drive("C").is_err(), cfg!(feature = "native-real"));
    }

    #[test]
    fn practice_downloads_without_disk_preflight_or_elevation() {
        let result = install_flow(true,
            || panic!("practice must not require real disk preflight"),
            || Ok(PathBuf::from("test.iso")),
            |_| panic!("practice must not prepare disks or elevate"),
        );
        assert!(result.is_ok());
    }

    #[test]
    fn practice_reports_download_failure() {
        let result = install_flow(true,
            || panic!("practice must not require real disk preflight"),
            || Err("checksum mismatch".into()),
            |_| panic!("practice must not prepare a disk"),
        );
        assert_eq!(result, Err("checksum mismatch".into()));
    }

    #[test]
    fn real_install_retains_disk_gate() {
        let result = install_flow(false,
            || Err("disk health not checked yet".into()),
            || panic!("real install must pass preflight first"),
            |_| panic!("real install cannot prepare disk after failed preflight"),
        );
        assert_eq!(result, Err("disk health not checked yet".into()));
    }
}

/// The elevated helper's body for `--dualboot-install-admin`. Returns the exit code.
pub fn run_install_admin(
    distro_id: &str,
    linux_gib: u64,
    shared_gib: u64,
    iso: &Path,
    dry_run: bool,
    letter: &str,
) -> i32 {
    match run_admin(distro_id, linux_gib, shared_gib, iso, dry_run, letter) {
        Ok(()) => 0,
        Err(why) => {
            log::line(&format!("dualboot: install stopped — {why}"));
            if let Some(d) = apply::result_path().parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(apply::result_path(), &why);
            1
        }
    }
}

