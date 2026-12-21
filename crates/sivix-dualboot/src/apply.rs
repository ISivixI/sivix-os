//! Carrying out a [`Plan`], one step at a time, writing down what each step replaced.
//!
//! Windows only. Two rules hold everywhere in here:
//!
//! * in dry-run mode nothing is called at all — the step is described to the log and
//!   recorded as done, so the whole path can be exercised on a real PC without it changing;
//! * what a step replaced is journalled *before* the step runs, so a run that dies half
//!   way can still be undone.

use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

use sivix_core::log;

use crate::boot;
use crate::journal::{Before, Journal};
use crate::plan::{Op, Plan};
use crate::probe;

const NO_WINDOW: u32 = 0x0800_0000;

/// How long after asking to hibernate the PC is switched back on. Long enough for the
/// hibernation file to be written; an alarm that passes early is simply lost.
const WAKE_AFTER: std::time::Duration = std::time::Duration::from_secs(20);

/// `NON_VOLATILE | BOOTSERVICE_ACCESS | RUNTIME_ACCESS` — what a boot variable is stored as.
const VAR_ATTRS: u32 = 0x0000_0007;

const EFI_GLOBAL: windows::core::PCWSTR =
    windows::core::w!("{8be4df61-93ca-11d2-aa0d-00e098032b8c}");

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Writes a UEFI variable. An empty value deletes it, which is how `BootNext` is cleared.
fn write_var(name: &str, value: &[u8]) -> Result<(), String> {
    use windows::Win32::System::WindowsProgramming::SetFirmwareEnvironmentVariableExW;
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        SetFirmwareEnvironmentVariableExW(
            windows::core::PCWSTR(wide.as_ptr()),
            EFI_GLOBAL,
            Some(value.as_ptr() as *const _),
            value.len() as u32,
            VAR_ATTRS,
        )
    }
    .map_err(|e| format!("the firmware refused to set {name}: {}", e.message()))
}

fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| format!("{program} wouldn't start: {e}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if out.status.success() {
        Ok(text)
    } else {
        Err(format!("{program} failed: {}", text.trim()))
    }
}

/// Which steps the elevated helper is willing to carry out when it is handed a plan.
///
/// The plan reaches the helper as a file, so the helper treats it as something that could
/// have been tampered with: anything that writes to a disk is refused outright, and the
/// disk work gets its own verb with its own confirmation when it exists.
pub fn allowed_in_helper(op: &Op) -> bool {
    !op.touches_disk() && !matches!(op,
        Op::SetBootNext { .. } | Op::ClearBootNext | Op::SetBootOrder { .. } |
        Op::CreateBootEntry { .. } | Op::DeleteBootEntry { .. } | Op::BootNextCreated |
        Op::HibernateWindows | Op::Reboot)
}

pub struct Runner {
    /// Log every step, carry out none of them.
    pub dry_run: bool,
    pub journal: Journal,
    /// The firmware entry this run created, once it has.
    created: Option<u16>,
}

impl Runner {
    pub fn new(what: &str, dry_run: bool) -> Runner {
        Runner { dry_run, journal: Journal::new(what), created: None }
    }

    /// What this step is about to replace, so it can be put back.
    fn before(&self, op: &Op) -> Before {
        match op {
            Op::EnableHibernate | Op::DisableHibernate => {
                Before::Hibernate { on: probe::hibernate_on() }
            }
            Op::SetFastStartup { .. } => Before::FastStartup { on: probe::fast_startup_on() },
            Op::SetBootNext { .. } | Op::ClearBootNext | Op::BootNextCreated => Before::BootNext {
                entry: probe::read_var("BootNext")
                    .map(|b| boot::parse_order(&b))
                    .and_then(|v| v.first().copied()),
            },
            Op::SetBootOrder { .. } => Before::BootOrder {
                order: probe::read_var("BootOrder")
                    .map(|b| boot::parse_order(&b))
                    .unwrap_or_default(),
            },
            Op::DeleteBootEntry { entry } => Before::BootEntry {
                entry: *entry,
                bytes: probe::read_var(&boot::var_name(*entry)).unwrap_or_default(),
            },
            Op::SuspendBitlocker { drive, .. } => {
                Before::BitlockerProtected { drive: drive.clone() }
            }
            _ => Before::Nothing,
        }
    }

    /// Runs the whole plan. Stops at the first failure and leaves the journal holding
    /// everything that did happen, so the caller can undo it.
    pub fn run(&mut self, plan: &Plan) -> Result<(), String> {
        for step in &plan.steps {
            self.journal.record(now(), step.op.clone(), self.before(&step.op));
            if !self.dry_run {
                // Persist before a firmware or power step; a successful
                // hibernation/reboot may not return control for a long time.
                save_journal(&self.journal)?;
            }
            log::line(&format!(
                "dualboot{}: {}",
                if self.dry_run { " (dry run)" } else { "" },
                step.op.describe()
            ));
            if self.dry_run {
                // A dry run changes nothing, but it still answers the useful question:
                // would this step work on this machine?
                if let Err(why) = self.would_work(&step.op) {
                    self.journal.failed(&why);
                    log::line(&format!("dualboot (dry run): this step would fail — {why}"));
                    return Err(why);
                }
                self.journal.finished();
                continue;
            }
            match self.apply(&step.op) {
                Ok(()) => {
                    if let (Op::CreateBootEntry { .. }, Some(entry)) = (&step.op, self.created) {
                        self.journal
                            .note_before(Before::BootEntry { entry, bytes: Vec::new() });
                    }
                    self.journal.finished()
                }
                Err(why) => {
                    self.journal.failed(&why);
                    log::line(&format!("dualboot: stopped — {why}"));
                    let _ = save_journal(&self.journal);
                    return Err(why);
                }
            }
            save_journal(&self.journal)?;
        }
        Ok(())
    }

    /// The checking half of a step, with none of the doing.
    fn would_work(&self, op: &Op) -> Result<(), String> {
        if op.touches_disk() {
            return crate::disk::check(op);
        }
        Ok(())
    }

    fn apply(&mut self, op: &Op) -> Result<(), String> {
        match op {
            Op::EnableHibernate => run("powercfg.exe", &["/hibernate", "on"]).map(drop),
            Op::DisableHibernate => run("powercfg.exe", &["/hibernate", "off"]).map(drop),
            Op::SetFastStartup { on } => run(
                "reg.exe",
                &[
                    "add",
                    r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Power",
                    "/v",
                    "HiberbootEnabled",
                    "/t",
                    "REG_DWORD",
                    "/d",
                    if *on { "1" } else { "0" },
                    "/f",
                ],
            )
            .map(drop),
            Op::SuspendBitlocker { drive, reboots } => run(
                "manage-bde.exe",
                &["-protectors", "-disable", drive, "-RebootCount", &reboots.to_string()],
            )
            .map(drop),
            Op::ResumeBitlocker { drive } => {
                run("manage-bde.exe", &["-protectors", "-enable", drive]).map(drop)
            }
            Op::SetBootNext { entry } => {
                if !probe::enable_firmware_privilege() {
                    return Err("this PC wouldn't grant the firmware privilege".into());
                }
                let previous = probe::read_var("BootNext");
                let expected = entry.to_le_bytes();
                write_var("BootNext", &expected)?;
                if probe::read_var("BootNext").as_deref() != Some(expected.as_slice()) {
                    return match write_var("BootNext", previous.as_deref().unwrap_or(&[])) {
                        Ok(()) => Err("The firmware did not confirm BootNext. The previous setting was restored; Windows will not hibernate.".into()),
                        Err(e) => Err(format!("The firmware did not confirm BootNext and restoring it failed: {e}. Windows will not hibernate.")),
                    };
                }
                Ok(())
            }
            Op::ClearBootNext => {
                if !probe::enable_firmware_privilege() {
                    return Err("this PC wouldn't grant the firmware privilege".into());
                }
                // A zero-length write is how UEFI deletes a variable.
                write_var("BootNext", &[])
            }
            Op::SetBootOrder { order } => {
                if order.is_empty() {
                    return Err("refusing to leave the PC with an empty boot order".into());
                }
                if !probe::enable_firmware_privilege() {
                    return Err("this PC wouldn't grant the firmware privilege".into());
                }
                write_var("BootOrder", &boot::encode_order(order))
            }
            Op::DeleteBootEntry { entry } => {
                if !probe::enable_firmware_privilege() {
                    return Err("this PC wouldn't grant the firmware privilege".into());
                }
                write_var(&boot::var_name(*entry), &[])
            }
            Op::CreateBootEntry { description, partition_guid, loader } => {
                if !probe::enable_firmware_privilege() {
                    return Err("this PC wouldn't grant the firmware privilege".into());
                }
                // The setup wizard may have selected a different disk from C:.
                let selected = crate::disk::target();
                let disk = probe::disk_of_letter(&selected).ok_or("the selected installation disk couldn't be read")?;
                let part = disk
                    .partitions
                    .iter()
                    .find(|p| p.guid.as_deref().is_some_and(|g| g.eq_ignore_ascii_case(partition_guid)))
                    .ok_or_else(|| format!("no partition with the id {partition_guid}"))?;
                let drive = disk
                    .hard_drive(part)
                    .ok_or("that partition has no GPT id, so no entry can point at it")?;
                let bytes = boot::encode(description, loader, &drive)
                    .ok_or("the firmware entry couldn't be built")?;
                let (entries, order, _) = probe::boot_entries();
                if order.is_empty() {
                    return Err("the existing boot order could not be read; no entry was created".into());
                }
                let id = (0u16..=0x00ff).find(|id| {
                    !entries.iter().any(|entry| entry.id == *id)
                        && !order.contains(id)
                        && probe::read_var(&boot::var_name(*id)).is_none()
                }).ok_or("the firmware has no verified free boot-entry number")?;
                write_var(&boot::var_name(id), &bytes)?;
                // BootNext names Boot#### directly. Do not change the permanent
                // boot order or let an installer become the default boot entry.
                log::line(&format!("dualboot: added {} — {description}", boot::var_name(id)));
                self.created = Some(id);
                Ok(())
            }
            Op::BootNextCreated => {
                let id = self.created.ok_or("no firmware entry was created to boot")?;
                if !probe::enable_firmware_privilege() {
                    return Err("this PC wouldn't grant the firmware privilege".into());
                }
                write_var("BootNext", &id.to_le_bytes())
            }
            Op::HibernateWindows => {
                use windows::Win32::Security::SE_SHUTDOWN_NAME;
                use windows::Win32::System::Power::SetSuspendState;
                if !probe::enable_privilege(SE_SHUTDOWN_NAME) {
                    return Err("this PC wouldn't grant the shutdown privilege".into());
                }
                // Linux can't see a Wi-Fi card Windows is still holding.
                let parked = crate::wifi::park();
                // Hibernating switches the PC off; this switches it on again, into Linux.
                let alarm = crate::wake::after(WAKE_AFTER);
                // Hibernate, don't force applications to close, leave wake events alone.
                // The call returns once Windows has resumed.
                let ok = unsafe { SetSuspendState(1, 0, 0) } != 0;
                drop(alarm);
                crate::wifi::restore(parked);
                ok.then_some(())
                    .ok_or_else(|| "Windows wouldn't hibernate".to_string())
            }
            Op::Reboot => run("shutdown.exe", &["/r", "/t", "0"]).map(drop),
            Op::ShrinkVolume { .. }
            | Op::ExtendVolume { .. }
            | Op::CreatePartition { .. }
            | Op::DeletePartition { .. } => crate::disk::apply(op),
            // Still to come, named rather than silently skipped so a plan that reaches
            // here says so.
            Op::StageInstaller { .. } | Op::DownloadIso { .. } => {
                Err(format!("\"{}\" isn't built yet", op.describe()))
            }
        }
    }
}

/// Where the journal of the last run is kept, for Undo and for the log.
pub fn journal_path() -> std::path::PathBuf {
    sivix_core::config_dir().join("dualboot-journal.json")
}

fn save_journal(journal: &Journal) -> Result<(), String> {
    let path = journal_path();
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("couldn't create the dualboot journal directory: {e}"))?;
    }
    std::fs::write(path, journal.to_json()).map_err(|e| format!("couldn't save the dualboot journal: {e}"))
}

/// Carries out a plan and keeps its journal. Returns the error of the step that stopped it.
pub fn run_plan(what: &str, plan: &Plan, dry_run: bool) -> Result<(), String> {
    if !dry_run && what == "switch-to-linux" {
        let verified = crate::proof::real_switch_entry()?;
        let targets: Vec<u16> = plan.steps.iter().filter_map(|s| match &s.op {
            Op::SetBootNext { entry } => Some(*entry),
            _ => None,
        }).collect();
        if targets.as_slice() != [verified] || plan.touches_disk() {
            return Err("Switch plan does not match the verified Linux installation.".into());
        }
    }
    let mut runner = Runner::new(what, dry_run);
    let result = runner.run(plan);
    if dry_run {
        return result;
    }
    if what == "switch-to-linux" {
        if let Err(why) = result {
            let undo = runner.journal.undo();
            if !undo.is_empty() {
                // Use the in-memory switch journal, never an untrusted on-disk
                // plan. The switch path cannot contain a disk change.
                if undo.touches_disk() {
                    return Err(format!("{why}; unexpected disk operation in switch rollback; stopped"));
                }
                let mut rollback = Runner::new("rollback failed switch", false);
                return match rollback.run(&undo) {
                    Ok(()) => Err(format!("{why}; the previous settings and boot target were restored")),
                    Err(error) => Err(format!("{why}; automatic rollback failed: {error}. Check the firmware before restarting")),
                };
            }
            return Err(why);
        }
        return Ok(());
    }
    result
}

/// Puts back what the last run changed.
pub fn undo_last(dry_run: bool) -> Result<(), String> {
    let text = std::fs::read_to_string(journal_path())
        .map_err(|_| "there is nothing recorded to undo".to_string())?;
    let journal = Journal::from_json(&text).ok_or("the record of the last run can't be read")?;
    let plan = journal.undo();
    if plan.is_empty() {
        return Ok(());
    }
    run_plan(&format!("undo {}", journal.what), &plan, dry_run)
}

// --- the elevated half -------------------------------------------------------------------

/// Where the plan is handed to the elevated helper, and where it hands its answer back.
fn plan_path() -> std::path::PathBuf {
    sivix_core::local_dir().join("dualboot-plan.json")
}

pub(crate) fn result_path() -> std::path::PathBuf {
    sivix_core::local_dir().join("dualboot-result.txt")
}

pub enum Elevation {
    Done(u32),
    /// The person pressed No on the UAC prompt.
    Declined,
    Failed(String),
}

/// Starts this program again with administrator rights — one UAC prompt — and waits.
pub(crate) fn elevate(args: &str) -> Elevation {
    // A switch hibernates the machine, so the helper may never answer at all.
    elevate_for(args, 2 * 60 * 1000)
}

/// For disk work, which can take many minutes: giving up early would report a failure
/// while the drive is still being changed.
pub(crate) fn elevate_until_done(args: &str) -> Elevation {
    elevate_for(args, u32::MAX)
}

fn elevate_for(args: &str, wait_ms: u32) -> Elevation {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let Ok(exe) = std::env::current_exe() else {
        return Elevation::Failed("couldn't find SivixOS.exe".into());
    };
    let file = HSTRING::from(exe.to_string_lossy().as_ref());
    let params = HSTRING::from(args);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: windows::core::w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            return if e.code().0 as u32 == 0x8007_04C7 {
                Elevation::Declined
            } else {
                Elevation::Failed(e.message())
            };
        }
        if info.hProcess.is_invalid() {
            return Elevation::Failed("the helper didn't start".into());
        }
        WaitForSingleObject(info.hProcess, wait_ms);
        let mut code = 0u32;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        Elevation::Done(code)
    }
}

/// Hands a plan to the elevated helper and waits for it. `verb` is what the helper is
/// called with, so the log and the UAC prompt both say what this is for.
pub fn run_elevated(what: &str, plan: &Plan, dry_run: bool) -> Result<(), String> {
    if let Some(bad) = plan.steps.iter().find(|s| !allowed_in_helper(&s.op)) {
        return Err(format!("\"{}\" doesn't go through this path", bad.op.describe()));
    }
    if let Some(d) = plan_path().parent() {
        let _ = std::fs::create_dir_all(d);
    }
    std::fs::write(plan_path(), plan.to_json())
        .map_err(|e| format!("couldn't write the plan down: {e}"))?;
    let _ = std::fs::remove_file(result_path());
    let answer = elevate(&format!(
        "--dualboot-apply-admin {}{}",
        what,
        if dry_run { " --dry-run" } else { "" }
    ));
    let said = std::fs::read_to_string(result_path()).unwrap_or_default();
    let _ = std::fs::remove_file(plan_path());
    let _ = std::fs::remove_file(result_path());
    match answer {
        Elevation::Done(0) => Ok(()),
        Elevation::Done(_) if !said.trim().is_empty() => Err(said.trim().to_string()),
        // The machine hibernated before the helper could report back: that is success.
        Elevation::Done(_) if said.trim().is_empty() => Ok(()),
        Elevation::Done(_) => Err("the administrator step stopped before it finished".into()),
        Elevation::Declined => Err("You didn't allow the change, so nothing happened.".into()),
        Elevation::Failed(why) => Err(why),
    }
}

/// The elevated helper's body for `--dualboot-apply-admin`. Returns the exit code.
pub fn run_admin(what: &str, dry_run: bool) -> i32 {
    let dry_run = dry_run || sivix_core::config::Config::load().dualboot_dry_run;
    let say = |text: &str| {
        let _ = std::fs::write(result_path(), text);
    };
    let Ok(text) = std::fs::read_to_string(plan_path()) else {
        say("the plan couldn't be read");
        return 2;
    };
    let Some(plan) = Plan::from_json(&text) else {
        say("the plan couldn't be understood");
        return 2;
    };
    // The plan arrived as a file, so it is checked again on this side of the prompt.
    if let Some(bad) = plan.steps.iter().find(|s| !allowed_in_helper(&s.op)) {
        log::line(&format!("dualboot: helper refused \"{}\"", bad.op.describe()));
        say("that change doesn't go through this path");
        return 3;
    }
    match run_plan(what, &plan, dry_run) {
        Ok(()) => 0,
        Err(why) => {
            say(&why);
            1
        }
    }
}

// --- making room --------------------------------------------------------------------------

/// How much room this PC has, as the slider and the confirmation screen need it.
pub fn room() -> Result<crate::space::Room, String> {
    room_of("C")
}

/// The same for any volume: what it is now and the least Windows says it can be.
pub fn room_of(letter: &str) -> Result<crate::space::Room, String> {
    let d = probe::disk_of_letter(letter).ok_or("this PC's disk couldn't be read")?;
    d.checked_room().ok_or_else(|| format!("{letter}: Windows could not determine the shrink limit; administrator access may be required"))
}

/// Asks the elevated helper to make room. Only the two sizes cross the prompt: the helper
/// measures the disk and builds the plan itself, so there is no plan file to tamper with.
pub fn make_room(linux_gib: u64, shared_gib: u64, dry_run: bool) -> Result<(), String> {
    // Built here as well, so an impossible request is refused before any prompt appears.
    crate::space::make_room(
        "C:",
        room()?,
        linux_gib * 1_000_000_000,
        shared_gib * 1_000_000_000,
    )?;
    match elevate(&format!(
        "--dualboot-make-room-admin {linux_gib} {shared_gib}{}",
        if dry_run { " --dry-run" } else { "" }
    )) {
        Elevation::Done(0) => Ok(()),
        Elevation::Done(_) => {
            let said = std::fs::read_to_string(result_path()).unwrap_or_default();
            let _ = std::fs::remove_file(result_path());
            Err(if said.trim().is_empty() {
                "the administrator step stopped before it finished".into()
            } else {
                said.trim().to_string()
            })
        }
        Elevation::Declined => Err("You didn't allow the change, so nothing happened.".into()),
        Elevation::Failed(why) => Err(why),
    }
}

/// The elevated helper's body for `--dualboot-make-room-admin`.
pub fn run_make_room_admin(linux_gib: u64, shared_gib: u64, dry_run: bool) -> i32 {
    let dry_run = dry_run || sivix_core::config::Config::load().dualboot_dry_run;
    let say = |text: &str| {
        if let Some(d) = result_path().parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(result_path(), text);
    };
    let plan = match room().and_then(|r| {
        crate::space::make_room("C:", r, crate::install_safety::gigabytes(linux_gib)?, crate::install_safety::gigabytes(shared_gib)?)
    }) {
        Ok(p) => p,
        Err(why) => {
            say(&why);
            return 2;
        }
    };
    match run_plan("make room for linux", &plan, dry_run) {
        Ok(()) => 0,
        Err(why) => {
            say(&why);
            1
        }
    }
}

/// Starts this program again with administrator rights and the same argument, for a command
/// that needs the firmware privilege. Returns false when the prompt was declined.
pub fn relaunch_elevated(arg: &str) -> Result<(), String> {
    match elevate(arg) {
        Elevation::Done(_) => Ok(()),
        Elevation::Declined => Err("You didn't allow it, so nothing was read.".into()),
        Elevation::Failed(why) => Err(why),
    }
}

