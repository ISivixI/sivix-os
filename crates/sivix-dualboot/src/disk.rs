//! Changing partitions, through the Windows Storage Management API.
//!
//! The storage cmdlets are that API's own front end — `Resize-Partition` is
//! `MSFT_Partition::Resize` — so this is the supported path and not a third-party resizer.
//! Every call is logged in full before it runs.
//!
//! Each operation checks itself first, and [`check`] runs that half alone: dry-run mode
//! uses it to say whether a step *would* work without doing anything.

use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

use sivix_core::log;

use crate::plan::{Fs, Op};
use crate::probe::{self, Disk};
use crate::space::Room;

const NO_WINDOW: u32 = 0x0800_0000;

fn gb(bytes: u64) -> String {
    format!("{:.0} GB", bytes as f64 / 1e9)
}

fn powershell(script: &str) -> Result<String, String> {
    log::line(&format!("dualboot disk: {script}"));
    let out = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        .stdin(Stdio::null())
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| format!("PowerShell wouldn't start: {e}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if out.status.success() {
        Ok(text)
    } else {
        Err(format!("the disk change failed: {}", text.trim()))
    }
}

/// The volume letter whose disk is being worked on. C: unless an install picked another
/// drive; set once, by the elevated helper, before it runs any step.
static TARGET: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub fn set_target(letter: &str) {
    *TARGET.lock().unwrap() = letter.trim().trim_end_matches(':').to_ascii_uppercase();
}

pub fn target() -> String {
    let t = TARGET.lock().unwrap().clone();
    if t.is_empty() { "C".to_string() } else { t }
}

fn disk() -> Result<Disk, String> {
    probe::disk_of_letter(&target()).ok_or_else(|| "this PC's disk couldn't be read".to_string())
}

fn room(d: &Disk) -> Result<Room, String> {
    match (d.c_size, d.shrink_floor) {
        (Some(current), Some(floor)) => Ok(Room { current, floor }),
        _ => Err("Windows didn't say how far its volume can shrink".into()),
    }
}

/// The partition number a start offset belongs to, and whether it is safe to remove.
fn removable(d: &Disk, start: u64) -> Result<u32, String> {
    let p = d
        .partitions
        .iter()
        .find(|p| p.offset == start)
        .ok_or_else(|| format!("there is no partition starting at {}", gb(start)))?;
    if p.letter.as_deref() == Some("C") {
        return Err("that is the Windows partition".into());
    }
    let kind = p.kind.to_ascii_lowercase();
    for reserved in ["system", "reserved", "recovery"] {
        if kind.contains(reserved) {
            return Err(format!("that is the {reserved} partition, which Windows needs"));
        }
    }
    Ok(p.number)
}

/// The number of the disk being worked on.
fn disk_number() -> Result<u32, String> {
    let text = powershell(&format!("(Get-Partition -DriveLetter {} | Get-Disk).Number", target()))?;
    text.trim()
        .parse()
        .map_err(|_| "the system disk's number couldn't be read".to_string())
}

/// Whether this step would work, without doing any of it.
pub fn check(op: &Op) -> Result<(), String> {
    let d = disk()?;
    if !d.style.eq_ignore_ascii_case("GPT") {
        return Err(format!("this disk is {}, and Linux can't boot from that", d.style));
    }
    match op {
        Op::ShrinkVolume { drive, bytes } => {
            if !drive.trim_end_matches(':').eq_ignore_ascii_case(&target()) {
                return Err(format!("{drive} isn't the volume this install was set up for"));
            }
            room(&d)?.after(*bytes).map(drop)
        }
        Op::ExtendVolume { bytes, .. } => {
            // Taking space back needs that space to be free and next to the volume; the
            // cmdlet is the only thing that can really say, so this is a sanity check.
            (*bytes > 0)
                .then_some(())
                .ok_or_else(|| "nothing to give back".to_string())
        }
        Op::CreatePartition { bytes, .. } => (*bytes > 0)
            .then_some(())
            .ok_or_else(|| "a partition of no size".to_string()),
        Op::DeletePartition { start_bytes } => removable(&d, *start_bytes).map(drop),
        _ => Ok(()),
    }
}

/// Carries out one disk step. Nothing here is called in dry-run mode.
pub fn apply(op: &Op) -> Result<(), String> {
    check(op)?;
    let d = disk()?;
    match op {
        Op::ShrinkVolume { drive, bytes } => {
            let target = room(&d)?.after(*bytes)?;
            log::line(&format!(
                "dualboot disk: shrinking {drive} from {} to {}",
                gb(d.c_size.unwrap_or(0)),
                gb(target)
            ));
            powershell(&format!(
                "Resize-Partition -DriveLetter {} -Size {target} -ErrorAction Stop",
                drive.trim_end_matches(':')
            ))
            .map(drop)
        }
        Op::ExtendVolume { drive, bytes } => {
            let target = d.c_size.unwrap_or(0).saturating_add(*bytes);
            powershell(&format!(
                "$max = (Get-PartitionSupportedSize -DriveLetter {d_letter}).SizeMax; \
                 $want = [math]::Min({target}, $max); \
                 Resize-Partition -DriveLetter {d_letter} -Size $want -ErrorAction Stop",
                d_letter = drive.trim_end_matches(':')
            ))
            .map(drop)
        }
        Op::CreatePartition { bytes, fs, label } => {
            let number = disk_number()?;
            let format = match fs {
                Fs::ExFat => Some("exFAT"),
                Fs::Fat32 => Some("FAT32"),
                Fs::Unformatted => None,
            };
            let script = match format {
                Some(f) => format!(
                    "$p = New-Partition -DiskNumber {number} -Size {bytes} -AssignDriveLetter -ErrorAction Stop; \
                     Format-Volume -Partition $p -FileSystem {f} -NewFileSystemLabel '{label}' -Confirm:$false -ErrorAction Stop | Out-Null"
                ),
                // Left without a drive letter as well: Windows has no business writing here.
                None => format!(
                    "New-Partition -DiskNumber {number} -Size {bytes} -ErrorAction Stop | Out-Null"
                ),
            };
            powershell(&script).map(drop)
        }
        Op::DeletePartition { start_bytes } => {
            let number = removable(&d, *start_bytes)?;
            let disk_number = disk_number()?;
            powershell(&format!(
                "Remove-Partition -DiskNumber {disk_number} -PartitionNumber {number} -Confirm:$false -ErrorAction Stop"
            ))
            .map(drop)
        }
        other => Err(format!("\"{}\" isn't a disk change", other.describe())),
    }
}

/// The drive letter a volume with this label has, without a colon.
pub fn volume_letter_by_label(label: &str) -> Result<String, String> {
    let text = powershell(&format!(
        "(Get-Volume -FileSystemLabel '{label}' -ErrorAction Stop | Select-Object -First 1).DriveLetter"
    ))?;
    let letter = text.trim().to_string();
    if letter.len() != 1 {
        return Err(format!("the {label} partition has no drive letter"));
    }
    Ok(letter)
}
