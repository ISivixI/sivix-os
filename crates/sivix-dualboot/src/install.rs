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

/// Phase one: the image, checked against the mirror's own published hash.
pub fn get_image(
    distro: &Distro,
    progress: &dyn Fn(u64, u64),
    cancel: &dyn Fn() -> bool,
) -> Result<PathBuf, String> {
    let found = fetch::resolve(distro)?;
    let hash = fetch::expected_hash(&found)?;
    fetch::download(&found, &hash, progress, cancel)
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
        // These catalog entries currently use live installer media. Anaconda
        // does not support unattended Kickstart installs from Fedora Live,
        // and Bazzite's automated storage/install path has not been implemented.
        // Do not begin irreversible partition changes until each has a verified
        // native installer route.
        if distro.id == "fedora" || distro.id == "bazzite" {
            return Err(format!("{} automatic installation is not yet validated. Practice mode is still required; no drive or firmware changes were made.", distro.name));
        }
    }
    crate::disk::set_target(&letter);
    preflight()?;

    // The path came across the prompt, so the file is checked again on this side.
    let found = fetch::resolve(distro)?;
    let expect = fetch::expected_hash(&found)?;
    let got = fetch::file_hash(iso)?;
    if got != expect {
        return Err("the image doesn't match the checksum the mirror published".into());
    }
    // Do not shrink a volume and only then discover the ISO cannot be staged.
    stage::inspect(iso)?;

    let before = probe::disk_of_letter(&letter).ok_or("The selected disk couldn't be read.")?;
    let before_ids = identities(&before)?;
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

    let room = apply::room_of(&letter)?;
    let partitions = space::install_space(
        &format!("{letter}:"),
        room,
        linux_bytes,
        shared_bytes,
    )?;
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
        space::INSTALLER_BYTES, &installer_letter,
    )?;
    let target = Target { letter: installer_letter, guid: installer.guid.clone() };
    let answers = answers_for(&windows, &root.guid)?;
    let loader = stage::stage(distro, iso, &target, &answers)?;
    debug_assert_eq!(loader, LOADER);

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

/// The whole install, from the signed-in user's side: check, fetch, then one prompt for the
/// rest. With `dry_run` the disk steps are only checked, and nothing is copied or started.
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
            distro.name, distro.min_gib
        ));
    }
    preflight()?;
    // Checked before the download as well, so several gigabytes aren't fetched for a plan
    // that was never going to fit.
    space::install_space(
        &format!("{letter}:"),
        apply::room_of(&letter)?,
        install_safety::gigabytes(linux_gib)?,
        install_safety::gigabytes(shared_gib)?,
    )?;

    let iso = get_image(distro, progress, cancel)?;
    log::line(&format!("dualboot: installing {} from {}", distro.name, iso.display()));

    let _ = std::fs::remove_file(apply::result_path());
    match apply::elevate(&format!(
        "--dualboot-install-admin {distro_id} {linux_gib} {shared_gib} \"{}\" --drive {letter}{}",
        iso.display(),
        if dry_run { " --dry-run" } else { "" }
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

