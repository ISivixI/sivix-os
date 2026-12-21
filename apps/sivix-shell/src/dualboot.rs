//! `SivixOS.exe --dualboot-check`: what the machine looks like to the native-Linux
//! feature, in plain text. Reads only — it changes nothing, sets nothing, and asks for no
//! administrator rights.
//!
//! The same report is what the Settings → Linux page will show; having it as a command
//! first means it can be run and read on a real PC before any of the writing code exists.

use std::fmt::Write as _;

use sivix_dualboot::boot::{self, Os};
use sivix_dualboot::checks::{self, Gate, Severity};
use sivix_dualboot::probe;

fn gb(bytes: u64) -> String {
    format!("{:.0} GB", bytes as f64 / 1e9)
}

/// The whole report as text.
pub fn text() -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Sivix OS — Linux on its own partition: what this PC looks like");
    let _ = writeln!(out, "Nothing was changed. This command only reads.\n");

    let report = probe::report();

    let _ = writeln!(out, "Checks");
    for c in checks::CHECKS {
        let Some(f) = report.get(c.id) else {
            let _ = writeln!(out, "  [ ?] {} — not run", c.title);
            continue;
        };
        let mark = match (f.ok, c.severity) {
            (true, _) => "ok",
            (false, Severity::Blocker) => "NO",
            (false, Severity::Warning) => " !",
            (false, Severity::Info) => "  ",
        };
        let _ = writeln!(out, "  [{mark}] {} — {}", c.title, f.detail);
        if !f.ok {
            let _ = writeln!(out, "        {}", c.why);
            if c.fixable {
                let _ = writeln!(out, "        Sivix can put this right, with your permission.");
            }
        }
    }

    let _ = writeln!(out, "\nFirmware boot entries");
    if probe::is_uefi() && probe::enable_firmware_privilege() {
        let (entries, order, next) = probe::boot_entries();
        if entries.is_empty() {
            let _ = writeln!(out, "  (none could be read)");
        }
        for e in &entries {
            let os = match e.option.os() {
                Os::Windows => "windows",
                Os::Linux => "linux",
                Os::SivixInstaller => "installer",
                Os::Other => "",
            };
            let _ = writeln!(
                out,
                "  {}  {:<28} {:<10} {}{}",
                e.name(),
                e.option.description,
                os,
                e.option.loader.as_deref().unwrap_or(""),
                if e.option.active() { "" } else { "  (not bootable)" }
            );
        }
        let names = |v: &[u16]| {
            v.iter().map(|e| boot::var_name(*e)).collect::<Vec<_>>().join(", ")
        };
        let _ = writeln!(out, "  Boot order: {}", names(&order));
        let _ = writeln!(
            out,
            "  Boot next:  {}",
            next.map(boot::var_name).unwrap_or_else(|| "none pending".into())
        );
    } else {
        let _ = writeln!(
            out,
            "  Couldn't read them: this PC either isn't in UEFI mode or wouldn't grant the firmware privilege."
        );
    }

    let _ = writeln!(out, "\nDisk");
    match probe::system_disk() {
        Some(d) => {
            let _ = writeln!(out, "  {} — {}, {}", d.model, d.style, gb(d.size));
            if let (Some(size), Some(free)) = (d.c_size, d.c_free) {
                let _ = writeln!(out, "  C: {} with {} free", gb(size), gb(free));
            }
            let _ = writeln!(
                out,
                "  Windows says it can shrink down to {}, so {} could go to Linux",
                d.shrink_floor.map(gb).unwrap_or_else(|| "?".into()),
                gb(d.shrinkable())
            );
            for p in &d.partitions {
                let _ = writeln!(
                    out,
                    "  {:>2}. {:<4} {:>9} at {:>9}  {}",
                    p.number,
                    p.letter.clone().unwrap_or_default(),
                    gb(p.size),
                    gb(p.offset),
                    p.kind
                );
            }
        }
        None => {
            let _ = writeln!(out, "  Couldn't be read.");
        }
    }

    let _ = writeln!(out, "\nWhere that leaves us");
    for (gate, what) in [(Gate::Switch, "Switching"), (Gate::Disk, "Installing Linux")] {
        if report.allows(gate) {
            let _ = writeln!(out, "  {what}: nothing in the way.");
        } else {
            let why: Vec<String> = report
                .blockers(gate)
                .iter()
                .map(|f| {
                    let title = checks::check(&f.id).map(|c| c.title).unwrap_or(&f.id);
                    format!("{title} ({})", f.detail)
                })
                .collect();
            let _ = writeln!(out, "  {what}: not yet — {}", why.join("; "));
        }
        for w in report.warnings(gate) {
            let title = checks::check(&w.id).map(|c| c.title).unwrap_or(&w.id);
            let _ = writeln!(out, "      warning: {title} ({})", w.detail);
        }
    }
    out
}

/// The command body. Writes the report beside the logs as well as to the console, because
/// a double-clicked window is gone before anyone can read it.
///
/// Reading firmware variables needs an elevated token, so a copy started without one asks
/// for it rather than reporting that the entries don't exist.
pub fn check_cli() {
    if probe::is_uefi() && !probe::enable_firmware_privilege() {
        match sivix_dualboot::apply::relaunch_elevated("--dualboot-check") {
            Ok(()) => return,
            Err(why) => println!("{why}\n"),
        }
    }
    let text = text();
    print!("{text}");
    let path = sivix_core::local_dir().join("dualboot-check.txt");
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    // The shell can't read the firmware itself, so what was found here is remembered for
    // the Linux menu's status dot.
    let installed = text.contains("linux-entry") && text.contains("is bootable");
    let mut cfg = sivix_core::config::Config::load();
    if cfg.linux_installed != installed {
        cfg.linux_installed = installed;
        cfg.save();
    }
    match std::fs::write(&path, text.as_bytes()) {
        Ok(()) => println!("\nSaved to {}", path.display()),
        Err(e) => println!("\nCouldn't save the report: {e}"),
    }
    sivix_core::log::line("dualboot: pre-flight report written");
}

// --- switching ---------------------------------------------------------------------------

use sivix_dualboot::plan::{self, State};
use sivix_dualboot::{apply, Plan};

/// What Sivix would do, or does, to hand the machine to Linux. The plan is built here so
/// the caller can show it before anything happens.
pub fn switch_plan(hibernate_wanted: bool) -> Result<(Plan, u16), String> {
    if !probe::is_uefi() {
        return Err("This PC started in legacy BIOS mode, so there is no boot variable to set.".into());
    }
    if !probe::enable_firmware_privilege() {
        return Err(
            "Reading this PC's firmware entries needs administrator rights, which this copy doesn't have."
                .into(),
        );
    }
    let (entries, order, _) = probe::boot_entries();
    let entry = boot::pick(&entries, &order, Os::Linux)
        .ok_or("There is no Linux entry in this PC's firmware yet.")?;
    let state = State {
        hibernate_on: probe::hibernate_on(),
        fast_startup_on: probe::fast_startup_on(),
        bitlocker: probe::bitlocker_on("C:").unwrap_or(false).then(|| "C:".to_string()),
    };
    let hibernate = hibernate_wanted && probe::hibernate_available();
    Ok((plan::switch_to_linux(entry, &state, hibernate), entry))
}

/// Hands the machine over. With `dry_run` the whole path runs and writes to the log, but
/// the firmware and Windows are left alone.
pub fn switch_to_linux(dry_run: bool, hibernate: bool) -> Result<(), String> {
    let (plan, entry) = switch_plan(hibernate)?;
    sivix_core::log::line(&format!(
        "dualboot: switching to {} ({} step{}{})",
        boot::var_name(entry),
        plan.steps.len(),
        if plan.steps.len() == 1 { "" } else { "s" },
        if dry_run { ", dry run" } else { "" }
    ));
    apply::run_elevated("switch-to-linux", &plan, dry_run)
}

/// `--dualboot-switch`: the switch, from the command line, for testing it before the menu
/// row exists. Honours the dry-run setting unless `--for-real` is given.
pub fn switch_cli(for_real: bool, hibernate: bool) {
    if probe::is_uefi() && !probe::enable_firmware_privilege() {
        let arg = match (for_real, hibernate) {
            (true, true) => "--dualboot-switch --for-real",
            (true, false) => "--dualboot-switch --for-real --restart",
            (false, true) => "--dualboot-switch",
            (false, false) => "--dualboot-switch --restart",
        };
        match sivix_dualboot::apply::relaunch_elevated(arg) {
            Ok(()) => return,
            Err(why) => {
                println!("{why}");
                return;
            }
        }
    }
    let dry_run = !for_real || sivix_core::config::Config::load().dualboot_dry_run;
    let (plan, _) = match switch_plan(hibernate) {
        Ok(p) => p,
        Err(why) => {
            println!("Can't switch: {why}");
            return;
        }
    };
    println!(
        "{}\n",
        if dry_run {
            "Dry run — nothing below will actually happen."
        } else {
            "This will hibernate Windows and start Linux."
        }
    );
    for (i, step) in plan.steps.iter().enumerate() {
        println!("  {}. {}\n     {}", i + 1, step.op.describe(), step.reason);
    }
    match switch_to_linux(dry_run, hibernate) {
        Ok(()) if dry_run => println!("\nDry run finished. Nothing was changed."),
        Ok(()) => println!("\nDone."),
        Err(why) => println!("\nStopped: {why}"),
    }
}

/// `--dualboot-apply-admin <what> [--dry-run]`: the elevated half.
pub fn apply_admin(args: &[String]) -> i32 {
    let what = args.first().map(String::as_str).unwrap_or("dualboot");
    let dry_run = args.iter().any(|a| a == "--dry-run");
    apply::run_admin(what, dry_run)
}

/// `--dualboot-undo`: put back what the last run changed.
pub fn undo_cli() {
    let dry_run = sivix_core::config::Config::load().dualboot_dry_run;
    match apply::undo_last(dry_run) {
        Ok(()) => println!("Put back what the last run changed."),
        Err(why) => println!("Couldn't undo: {why}"),
    }
}

/// `--dualboot-make-room <linux GB> <shared GB> [--for-real]`: shrink Windows and create
/// the Linux and shared partitions. Dry run unless `--for-real` is given *and* the dry-run
/// setting is off, so neither on its own can touch a disk.
pub fn make_room_cli(args: &[String], for_real: bool) {
    let gib = |i: usize| args.get(i).and_then(|s| s.parse::<u64>().ok());
    let (Some(linux), shared) = (gib(0), gib(1).unwrap_or(0)) else {
        println!("Usage: SivixOS.exe --dualboot-make-room <Linux GB> [shared GB] [--for-real]");
        return;
    };
    let dry_run = !for_real || sivix_core::config::Config::load().dualboot_dry_run;
    let room = match apply::room() {
        Ok(r) => r,
        Err(why) => {
            println!("Can't measure the disk: {why}");
            return;
        }
    };
    println!(
        "Windows is {:.0} GB and can give back up to {:.0} GB.",
        room.current as f64 / 1e9,
        room.available() as f64 / 1e9
    );
    let plan = match sivix_dualboot::space::make_room(
        "C:",
        room,
        linux * 1_000_000_000,
        shared * 1_000_000_000,
    ) {
        Ok(p) => p,
        Err(why) => {
            println!("That doesn't fit: {why}");
            return;
        }
    };
    println!(
        "\n{}\n",
        if dry_run {
            "Dry run — the steps below are checked against your disk but none of them run."
        } else {
            "THIS CHANGES YOUR DISK. Back up first."
        }
    );
    for (i, step) in plan.steps.iter().enumerate() {
        println!("  {}. {}\n     {}", i + 1, step.op.describe(), step.reason);
    }
    match apply::make_room(linux, shared, dry_run) {
        Ok(()) if dry_run => println!("\nEvery step would work. Nothing was changed."),
        Ok(()) => println!("\nDone."),
        Err(why) => println!("\nStopped: {why}"),
    }
}

/// `--dualboot-iso <distro> [--download]`: works out which image a distro would use and the
/// hash the mirror publishes for it. Without `--download` nothing but a few small pages is
/// fetched, which is how to check the catalog is still pointing at the right place.
pub fn iso_cli(args: &[String]) {
    use sivix_dualboot::{catalog, fetch};
    let id = args.first().map(String::as_str).unwrap_or("");
    if id.is_empty() || id == "list" {
        for d in catalog::DISTROS {
            println!("  {:<10} {:<22} {} GB   {}", d.id, d.name, d.download_mib / 1024, d.tagline);
        }
        return;
    }
    let Some(distro) = catalog::find(id) else {
        println!("No distro called \"{id}\". Try: --dualboot-iso list");
        return;
    };
    println!("{} — {}", distro.name, distro.tagline);
    let found = match fetch::resolve(distro) {
        Ok(f) => f,
        Err(why) => {
            println!("Couldn't work out which image to use: {why}");
            return;
        }
    };
    println!("  image:    {}", found.iso_url);
    println!("  checksum: {}", found.checksum_url);
    let hash = match fetch::expected_hash(&found) {
        Ok(h) => {
            println!("  sha256:   {h}");
            h
        }
        Err(why) => {
            println!("  sha256:   couldn't be read — {why}");
            return;
        }
    };
    if !args.iter().any(|a| a == "--download") {
        println!("\nNothing was downloaded. Add --download to fetch it (several GB).");
        return;
    }
    let shown = std::sync::atomic::AtomicU64::new(0);
    let progress = |so_far: u64, total: u64| {
        let pct = if total > 0 { so_far * 100 / total } else { 0 };
        if pct != shown.swap(pct, std::sync::atomic::Ordering::Relaxed) {
            println!("  {pct}%  ({:.1} of {:.1} GB)", so_far as f64 / 1e9, total as f64 / 1e9);
        }
    };
    match fetch::download(&found, &hash, &progress, &|| false) {
        Ok(path) => println!("\nDownloaded and verified: {}", path.display()),
        Err(why) => println!("\nStopped: {why}"),
    }
}

/// `--dualboot-answers <distro>`: the answer file that would make that distro install
/// itself on this PC, printed rather than used. Nothing is written anywhere.
pub fn answers_cli(args: &[String]) {
    use sivix_dualboot::{answers, catalog};
    let id = args.first().map(String::as_str).unwrap_or("ubuntu");
    let Some(distro) = catalog::find(id) else {
        println!("No distro called \"{id}\". Try: --dualboot-iso list");
        return;
    };
    let ram = sivix_platform::pcinfo::memory().1.max(4 * 1024 * 1024 * 1024);
    let a = answers::Answers {
        // The real paths come from the install once the partitions exist; these are what
        // they will look like, so the file can be read through before anything happens.
        target: "/dev/nvme0n1p5".into(),
        esp: "/dev/nvme0n1p1".into(),
        hostname: "sivix".into(),
        locale: "en_US.UTF-8".into(),
        keyboard: "us".into(),
        timezone: "America/New_York".into(),
        ram_bytes: ram,
        nvidia: true,
    };
    match answers::build(distro, &a) {
        Some((name, text)) => {
            println!("{} — {name}\n", distro.name);
            println!("{text}");
        }
        None => println!("{} installs itself from an image, so it has no answer file.", distro.name),
    }
}

/// `--dualboot-install <distro> <Linux GB> [shared GB] [--for-real]`: the whole install.
/// Dry run unless `--for-real` is given *and* the dry-run setting is off.
pub fn install_cli(args: &[String], for_real: bool) {
    use sivix_dualboot::{catalog, install};
    let Some(id) = args.first().cloned() else {
        println!("Usage: SivixOS.exe --dualboot-install <distro> <Linux GB> [shared GB] [--for-real]");
        return;
    };
    let gib = |i: usize| args.get(i).and_then(|s| s.parse::<u64>().ok());
    let Some(distro) = catalog::find(&id) else {
        println!("No distro called \"{id}\". Try: --dualboot-iso list");
        return;
    };
    let linux = gib(1).unwrap_or(distro.recommended_gib as u64);
    let shared = gib(2).unwrap_or(0);
    let dry_run = !for_real || sivix_core::config::Config::load().dualboot_dry_run;
    println!(
        "{} — {} GB for Linux{}{}\n",
        distro.name,
        linux,
        if shared > 0 { format!(", {shared} GB shared") } else { String::new() },
        if dry_run { "  (dry run: nothing is changed)" } else { "" }
    );
    let shown = std::sync::atomic::AtomicU64::new(0);
    let progress = |so_far: u64, total: u64| {
        let pct = if total > 0 { so_far * 100 / total } else { 0 };
        if pct != shown.swap(pct, std::sync::atomic::Ordering::Relaxed) {
            println!("  downloading… {pct}%");
        }
    };
    match install::install(&id, linux, shared, dry_run, "C", &progress, &|| false) {
        Ok(()) if dry_run => println!("\nEvery step up to the copy would work. Nothing was changed."),
        Ok(()) => println!("\nThe PC will restart into the installer."),
        Err(why) => println!("\nStopped: {why}"),
    }
}

/// `--dualboot-offer <distro>`: what setup leaves behind when someone picks Linux on its own
/// partition. Says exactly what would change and asks; the answer clears the request either
/// way, so it is asked once. Nothing is touched unless the answer is yes.
pub fn offer_cli(args: &[String]) {
    use sivix_dualboot::catalog;
    let Some(distro) = args.first().and_then(|id| catalog::find(id)) else {
        return;
    };
    // Cleared first: a crash or a closed dialog must not make this ask again at every start.
    let mut cfg = sivix_core::config::Config::load();
    cfg.linux_distro.clear();
    cfg.save();
    let practice = cfg.dualboot_dry_run;
    let question = format!(
        "You chose {name} in setup.\n\nSivix will download it (about {dl} GB), shrink your Windows partition by {gb} GB to give {name} its own space, then restart into its installer. Windows and your files stay as they are.\n\n{mode}\n\nStart now? You can also do this later from Settings → Linux.",
        name = distro.name,
        dl = (distro.download_mib + 512) / 1024,
        gb = distro.recommended_gib,
        mode = if practice {
            "Practice mode is on, so every step is checked against your drive and none of them is carried out."
        } else {
            "PRACTICE MODE IS OFF. This really will change your partitions. Back up anything you can't lose first."
        },
    );
    if !sivix_platform::sys::confirm(&format!("Install {}", distro.name), &question) {
        sivix_core::log::line("dualboot: the install offer was declined");
        return;
    }
    install_cli(
        &[distro.id.to_string(), distro.recommended_gib.to_string()],
        true,
    );
}
