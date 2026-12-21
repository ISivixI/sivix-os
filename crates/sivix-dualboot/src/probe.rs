//! Reading the machine's real state. Nothing here changes anything.
//!
//! Windows only. The results come back as [`checks::Report`] and [`boot::Entry`] values,
//! which the rest of the crate and its tests already understand.

use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

use serde_json::Value;
use sivix_core::log;

use crate::boot::{self, Entry};
use crate::checks::{Finding, Report};

/// `CREATE_NO_WINDOW` — none of these probes may flash a console over the desktop.
const NO_WINDOW: u32 = 0x0800_0000;

/// The namespace UEFI global variables (`BootOrder`, `BootNext`, `Boot####`) live in.
const EFI_GLOBAL: windows::core::PCWSTR =
    windows::core::w!("{8be4df61-93ca-11d2-aa0d-00e098032b8c}");

// --- firmware ------------------------------------------------------------------------

/// Whether this Windows was started by UEFI rather than a legacy BIOS. Everything else
/// here depends on it, so it is checked first and nothing is read when it is false.
pub fn is_uefi() -> bool {
    use windows::Win32::System::SystemInformation::{FirmwareTypeUefi, GetFirmwareType};
    let mut kind = Default::default();
    unsafe { GetFirmwareType(&mut kind) }.is_ok() && kind == FirmwareTypeUefi
}

/// Even *reading* a firmware variable needs `SeSystemEnvironmentPrivilege`, which a process
/// has but does not hold enabled. Turning it on is not elevation: an unprivileged token
/// doesn't have it to enable, and the call below simply fails.
pub fn enable_firmware_privilege() -> bool {
    enable_privilege(windows::Win32::Security::SE_SYSTEM_ENVIRONMENT_NAME)
}

/// Enables one privilege in this process's own token, if the token has it to enable.
pub fn enable_privilege(name: windows::core::PCWSTR) -> bool {
    use windows::Win32::Foundation::{CloseHandle, LUID};
    use windows::Win32::Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = Default::default();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .is_err()
        {
            return false;
        }
        let mut luid = LUID::default();
        let found = LookupPrivilegeValueW(None, name, &mut luid).is_ok();
        let mut ok = false;
        if found {
            let tp = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: luid,
                    Attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            // AdjustTokenPrivileges reports success even when it enabled nothing, so the
            // last error is what actually answers.
            ok = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None).is_ok()
                && windows::Win32::Foundation::GetLastError().is_ok();
        }
        let _ = CloseHandle(token);
        ok
    }
}

/// One UEFI variable's bytes, or `None` when it doesn't exist or can't be read.
pub fn read_var(name: &str) -> Option<Vec<u8>> {
    use windows::Win32::System::WindowsProgramming::GetFirmwareEnvironmentVariableExW;
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buf = vec![0u8; 4096];
    let n = unsafe {
        GetFirmwareEnvironmentVariableExW(
            windows::core::PCWSTR(wide.as_ptr()),
            EFI_GLOBAL,
            Some(buf.as_mut_ptr() as *mut _),
            buf.len() as u32,
            None,
        )
    };
    (n > 0).then(|| {
        buf.truncate(n as usize);
        buf
    })
}

/// What the firmware will boot: the entries, the order, and the one-off choice if one is
/// pending. Entries named in `BootOrder` are read first; the rest of the low range is
/// scanned so entries outside the order still show up.
pub fn boot_entries() -> (Vec<Entry>, Vec<u16>, Option<u16>) {
    let order = read_var("BootOrder").map(|b| boot::parse_order(&b)).unwrap_or_default();
    let next = read_var("BootNext")
        .map(|b| boot::parse_order(&b))
        .and_then(|v| v.first().copied());
    let mut ids: Vec<u16> = order.clone();
    ids.extend(0u16..0x0100);
    ids.dedup();
    let mut entries = Vec::new();
    for id in ids {
        if entries.iter().any(|e: &Entry| e.id == id) {
            continue;
        }
        if let Some(option) = read_var(&boot::var_name(id)).and_then(|b| boot::parse(&b)) {
            entries.push(Entry { id, option });
        }
    }
    (entries, order, next)
}

// --- Windows settings ------------------------------------------------------------------

fn reg_dword(key: &str, name: &str) -> Option<u32> {
    use windows::core::HSTRING;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};
    let mut value = 0u32;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    r.is_ok().then_some(value)
}

pub fn hibernate_on() -> bool {
    reg_dword(r"SYSTEM\CurrentControlSet\Control\Power", "HibernateEnabled") == Some(1)
}

/// Fast Startup. Windows treats a missing value as on, so this does too.
pub fn fast_startup_on() -> bool {
    reg_dword(
        r"SYSTEM\CurrentControlSet\Control\Session Manager\Power",
        "HiberbootEnabled",
    )
    .unwrap_or(1)
        == 1
}

/// `Some(true)` when Secure Boot is on, `None` when the machine doesn't report it.
pub fn secure_boot() -> Option<bool> {
    reg_dword(
        r"SYSTEM\CurrentControlSet\Control\SecureBoot\State",
        "UEFISecureBootEnabled",
    )
    .map(|v| v == 1)
}

/// `None` on a desktop with no battery.
pub fn on_ac_power() -> Option<bool> {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_err() {
        return None;
    }
    // 128 = "no system battery", i.e. a desktop, where the question doesn't apply.
    (s.BatteryFlag != 128).then_some(s.ACLineStatus == 1)
}

// --- things Windows only tells you through its own tools ---------------------------------

fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .creation_flags(NO_WINDOW)
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Reads one value out of PowerShell's storage cmdlets, which are the Storage Management
/// API's own front end. Read-only here: nothing in this module writes.
fn storage_json(script: &str) -> Option<Value> {
    let text = run(
        "powershell.exe",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ],
    )?;
    serde_json::from_str(text.trim()).ok()
}

/// PowerShell gives one object where we asked for a list of one.
fn as_list(v: Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a,
        Value::Null => Vec::new(),
        other => vec![other],
    }
}

#[derive(Clone, Debug, Default)]
pub struct Partition {
    pub number: u32,
    pub letter: Option<String>,
    pub offset: u64,
    pub size: u64,
    pub kind: String,
    /// The GPT partition GUID, as a firmware entry needs it.
    pub guid: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Disk {
    /// "GPT", "MBR" or "RAW".
    pub style: String,
    pub size: u64,
    pub model: String,
    pub partitions: Vec<Partition>,
    /// How small Windows says the system volume can be made, in bytes.
    pub shrink_floor: Option<u64>,
    /// Free space on the Windows volume.
    pub c_free: Option<u64>,
    pub c_size: Option<u64>,
    /// Sectors are not always 512 bytes, and a firmware entry counts in sectors.
    pub sector_bytes: u64,
    /// "NVMe", "SATA", "RAID"… which decides what Linux will call the disk.
    pub bus: String,
}

impl Disk {
    /// Windows' measured partition bounds. Unknown limits are not zero room.
    pub fn checked_room(&self) -> Option<crate::space::Room> {
        match (self.c_size, self.shrink_floor) {
            (Some(current), Some(floor)) if floor > 0 && current >= floor =>
                Some(crate::space::Room { current, floor }),
            _ => None,
        }
    }

    /// Raw shrinkable bytes, for older status consumers.
    pub fn shrinkable(&self) -> u64 {
        self.checked_room().map(|r| r.current - r.floor).unwrap_or(0)
    }
}

/// The disk Windows is installed on.
pub fn system_disk() -> Option<Disk> {
    disk_of_letter("C")
}

/// The disk a volume lives on, with that volume's size, free space and shrink floor in the
/// `c_*` fields (they describe the chosen volume, whichever letter it is).
pub fn disk_of_letter(letter: &str) -> Option<Disk> {
    let l = letter.trim().trim_end_matches(':');
    if l.len() != 1 || !l.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let script = format!(
        "$target = Get-Partition -DriveLetter {l} -ErrorAction Stop; \
         $d = $target | Get-Disk -ErrorAction Stop; \
         $p = Get-Partition -DiskNumber $d.Number | Select-Object PartitionNumber,DriveLetter,Offset,Size,Type,Guid; \
         $s = Get-PartitionSupportedSize -DriveLetter {l} -ErrorAction SilentlyContinue; \
         $v = Get-Volume -DriveLetter {l}; \
         [pscustomobject]@{{ style = $d.PartitionStyle.ToString(); size = $d.Size; model = $d.FriendlyName; \
           parts = @($p); floor = $s.SizeMin; cfree = $v.SizeRemaining; csize = $target.Size; \
           sector = $d.LogicalSectorSize; bus = $d.BusType.ToString() }} \
         | ConvertTo-Json -Depth 4 -Compress"
    );
    let v = storage_json(&script)?;
    disk_from_json(&v)
}

fn disk_from_json(v: &Value) -> Option<Disk> {
    let num = |k: &str| v.get(k).and_then(Value::as_u64);
    let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let partitions = as_list(v.get("parts").cloned().unwrap_or(Value::Null))
        .into_iter()
        .map(|p| Partition {
            number: p.get("PartitionNumber").and_then(Value::as_u64).unwrap_or(0) as u32,
            letter: p
                .get("DriveLetter")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string()),
            offset: p.get("Offset").and_then(Value::as_u64).unwrap_or(0),
            size: p.get("Size").and_then(Value::as_u64).unwrap_or(0),
            kind: p.get("Type").and_then(Value::as_str).unwrap_or("").to_string(),
            guid: p
                .get("Guid")
                .and_then(Value::as_str)
                .map(|g| g.trim_matches(['{', '}']).to_ascii_uppercase())
                .filter(|g| g.len() == 36),
        })
        .collect();
    Some(Disk {
        style: text("style"),
        size: num("size").unwrap_or(0),
        model: text("model"),
        partitions,
        shrink_floor: num("floor"),
        c_free: num("cfree"),
        c_size: num("csize"),
        // 512 unless the disk says otherwise, which is what nearly every disk reports.
        sector_bytes: num("sector").filter(|n| *n > 0).unwrap_or(512),
        bus: text("bus"),
    })
}

/// A physical disk, for the drive picker in setup.
#[derive(Clone, Debug, Default)]
pub struct Vol {
    /// Without the colon, "D".
    pub letter: String,
    pub size: u64,
    pub free: u64,
    pub fs: String,
}

#[derive(Clone, Debug, Default)]
pub struct Drive {
    pub name: String,
    pub size: u64,
    /// "NVMe", "SATA"…
    pub bus: String,
    /// "GPT", "MBR" or "RAW".
    pub style: String,
    pub system: bool,
    pub vols: Vec<Vol>,
}

impl Drive {
    /// Drive letters on it, like "D: E:".
    pub fn letters(&self) -> String {
        self.vols.iter().map(|v| format!("{}:", v.letter)).collect::<Vec<_>>().join(" ")
    }

    pub fn external(&self) -> bool {
        self.bus.eq_ignore_ascii_case("USB")
    }

    /// The volume space would be taken from: C: on the Windows disk, otherwise the largest
    /// NTFS volume (the only kind Windows can shrink in place).
    pub fn pick(&self) -> Option<&Vol> {
        if self.system {
            return self.vols.iter().find(|v| v.letter.eq_ignore_ascii_case("C"));
        }
        self.vols
            .iter()
            .filter(|v| v.fs.eq_ignore_ascii_case("NTFS"))
            .max_by_key(|v| v.size)
    }

    /// Why this drive can't take Linux, or None when it can.
    pub fn why_not(&self) -> Option<String> {
        if self.external() {
            return Some("External drives aren't used".into());
        }
        if !self.style.eq_ignore_ascii_case("GPT") {
            return Some(format!("This disk is {}; Linux needs GPT", if self.style.is_empty() { "unreadable" } else { &self.style }));
        }
        if self.pick().is_none() {
            return Some("No NTFS volume to take space from".into());
        }
        None
    }
}

/// Every disk the PC reports, USB ones included, Windows' own first. Reading only.
pub fn drives() -> Vec<Drive> {
    let Some(v) = storage_json(
        "@(Get-Disk | ForEach-Object { \
           $n = $_.Number; \
           $vols = @(Get-Partition -DiskNumber $n -ErrorAction SilentlyContinue | Where-Object { $_.DriveLetter } | ForEach-Object { \
             $vv = Get-Volume -DriveLetter $_.DriveLetter -ErrorAction SilentlyContinue; \
             [pscustomobject]@{ letter = [string]$_.DriveLetter; size = [uint64]$vv.Size; free = [uint64]$vv.SizeRemaining; fs = [string]$vv.FileSystem } }); \
           [pscustomobject]@{ name = $_.FriendlyName; size = $_.Size; bus = $_.BusType.ToString(); style = $_.PartitionStyle.ToString(); \
             sys = [bool]$_.IsSystem; vols = $vols } }) \
         | ConvertTo-Json -Depth 4 -Compress",
    ) else {
        return Vec::new();
    };
    let mut out: Vec<Drive> = as_list(v)
        .into_iter()
        .map(|d| Drive {
            name: d.get("name").and_then(Value::as_str).unwrap_or("Disk").trim().to_string(),
            size: d.get("size").and_then(Value::as_u64).unwrap_or(0),
            bus: d.get("bus").and_then(Value::as_str).unwrap_or("").to_string(),
            style: d.get("style").and_then(Value::as_str).unwrap_or("").to_string(),
            system: d.get("sys").and_then(Value::as_bool).unwrap_or(false),
            vols: as_list(d.get("vols").cloned().unwrap_or(Value::Null))
                .into_iter()
                .map(|x| Vol {
                    letter: x.get("letter").and_then(Value::as_str).unwrap_or("").to_string(),
                    size: x.get("size").and_then(Value::as_u64).unwrap_or(0),
                    free: x.get("free").and_then(Value::as_u64).unwrap_or(0),
                    fs: x.get("fs").and_then(Value::as_str).unwrap_or("").to_string(),
                })
                .filter(|x| x.letter.len() == 1)
                .collect(),
        })
        .collect();
    // The disk holding C: is Windows' own, whatever Get-Disk's IsSystem says.
    for d in out.iter_mut() {
        if d.vols.iter().any(|v| v.letter.eq_ignore_ascii_case("C")) {
            d.system = true;
        }
    }
    out.sort_by_key(|d| !d.system);
    out
}

impl Disk {
    /// The partition as a firmware entry describes it: sectors, not bytes.
    pub fn hard_drive(&self, partition: &Partition) -> Option<crate::boot::HardDrive> {
        Some(crate::boot::HardDrive {
            partition: partition.number,
            start_lba: partition.offset / self.sector_bytes,
            size_lba: partition.size / self.sector_bytes,
            guid: Some(partition.guid.clone()?),
        })
    }

    /// The partition with this label's drive letter, or the one starting at this offset.
    pub fn at(&self, start_bytes: u64) -> Option<&Partition> {
        self.partitions.iter().find(|p| p.offset == start_bytes)
    }
}

/// BitLocker, as `manage-bde` reports it. `None` when the tool isn't there at all.
pub fn bitlocker_on(drive: &str) -> Option<bool> {
    // -protectors is a separate manage-bde verb, not a -status option.
    // Never turn an unrecognised status (including another language) into "off".
    let text = run("manage-bde.exe", &["-status", drive])?;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else { continue };
        if key.trim().eq_ignore_ascii_case("Protection Status") {
            return match value.trim().to_ascii_lowercase().as_str() {
                "protection on" => Some(true),
                "protection off" => Some(false),
                _ => None,
            };
        }
    }
    None
}

/// Check the selected filesystem without repairing, dismounting or scheduling
/// anything. This must run in the elevated installer, not the desktop process.
pub fn check_volume_health(letter: &str) -> Result<(), String> {
    let letter = crate::install_safety::normalize_drive(letter)?;
    let volume = storage_json(&format!(
        "$v = Get-Volume -DriveLetter {letter} -ErrorAction Stop; [pscustomobject]@{{ fs = [string]$v.FileSystem; health = [string]$v.HealthStatus }} | ConvertTo-Json -Compress"
    )).ok_or_else(|| format!("{letter}: volume health could not be read"))?;
    if !volume.get("fs").and_then(Value::as_str).is_some_and(|fs| fs.eq_ignore_ascii_case("NTFS")) {
        return Err(format!("{letter}: the selected volume must be NTFS"));
    }
    if !volume.get("health").and_then(Value::as_str).is_some_and(|h| h.eq_ignore_ascii_case("Healthy")) {
        return Err(format!("{letter}: Windows did not report a healthy volume"));
    }
    // Microsoft documents CHKDSK without repair parameters as read-only.
    // Only exit code 0 means that no filesystem errors were found.
    let exe = std::env::var_os("SystemRoot").map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"))
        .join("System32").join("chkdsk.exe");
    let output = Command::new(exe).arg(format!("{letter}:"))
        .stdin(Stdio::null()).creation_flags(NO_WINDOW).output()
        .map_err(|e| format!("{letter}: read-only CHKDSK could not start: {e}"))?;
    let code = output.status.code();
    log::line(&format!("dualboot: read-only CHKDSK on {letter}: returned {code:?}"));
    if code == Some(0) {
        Ok(())
    } else {
        Err(format!("{letter}: read-only CHKDSK did not pass (exit {code:?}). No repair was attempted."))
    }
}

/// Whether Windows itself believes it can hibernate (`powercfg /a`).
pub fn hibernate_available() -> bool {
    let Some(text) = run("powercfg.exe", &["/a"]) else {
        return false;
    };
    let lower = text.to_ascii_lowercase();
    // The "available" list comes before any "not available" list, so the section a mention
    // of hibernate falls in is what matters.
    let unavailable_at = lower.find("not available").unwrap_or(lower.len());
    lower
        .find("hibernate")
        .is_some_and(|at| at < unavailable_at)
}

// --- the whole picture -------------------------------------------------------------------

/// Runs every check. A probe that can't answer leaves its check failed, never passed, so a
/// machine Sivix can't read is treated as one it must not change.
pub fn report() -> Report {
    let mut f: Vec<Finding> = Vec::new();
    let uefi = is_uefi();
    f.push(if uefi {
        Finding::ok("uefi", "UEFI")
    } else {
        Finding::bad("uefi", "started in legacy BIOS mode")
    });

    let privileged = uefi && enable_firmware_privilege();
    let (entries, order, next) = if privileged {
        boot_entries()
    } else {
        (Vec::new(), Vec::new(), None)
    };
    f.push(match crate::proof::verified_entry() {
        Ok(id) => Finding::ok("linux-entry", format!("{} matches the first-boot receipt", boot::var_name(id))),
        Err(why) => Finding::bad("linux-entry", why),
    });

    f.push(if hibernate_on() && hibernate_available() {
        Finding::ok("hibernate", "on")
    } else if hibernate_on() {
        Finding::bad("hibernate", "turned on, but Windows reports it as unavailable")
    } else {
        Finding::bad("hibernate", "off")
    });

    f.push(if fast_startup_on() {
        Finding::bad("fast-startup", "on")
    } else {
        Finding::ok("fast-startup", "off")
    });

    f.push(match secure_boot() {
        Some(true) => Finding::ok("secure-boot", "on"),
        Some(false) => Finding::ok("secure-boot", "off"),
        None => Finding::ok("secure-boot", "not reported by this PC"),
    });

    f.push(match bitlocker_on("C:") {
        Some(true) => Finding::ok("bitlocker", "on — Sivix will pause it for one restart"),
        Some(false) => Finding::ok("bitlocker", "off"),
        None => Finding::bad("bitlocker", "couldn't be read"),
    });

    f.push(match on_ac_power() {
        Some(true) | None => Finding::ok("power", "plugged in"),
        Some(false) => Finding::bad("power", "running on battery"),
    });

    match system_disk() {
        Some(d) => {
            f.push(if d.style.eq_ignore_ascii_case("GPT") {
                Finding::ok("gpt", format!("GPT, {}", d.model))
            } else {
                Finding::bad("gpt", format!("{} — Linux can't boot from this", d.style))
            });
            f.push(match d.checked_room() {
                Some(room) if room.available() >= 30_000_000_000 =>
                    Finding::ok("space", format!("C: {:.0} GB can be freed while retaining headroom", room.available() as f64 / 1e9)),
                Some(room) => Finding::bad("space", format!("C: only {:.0} GB can be freed while retaining headroom", room.available() as f64 / 1e9)),
                None => Finding::bad("space", "C: shrink limit could not be measured; administrator access may be required"),
            });
        }
        None => {
            f.push(Finding::bad("gpt", "the disk couldn't be read"));
            f.push(Finding::bad("space", "the disk couldn't be read"));
        }
    }

    // A general status report is not an elevated filesystem scan.
    f.push(Finding::bad("healthy", "a read-only administrator filesystem check is required"));

    log::line(&format!(
        "dualboot: {} firmware entries, boot order {:?}, next {:?}",
        entries.len(),
        order,
        next
    ));
    Report { findings: f }
}

// --- what the installed system should be set to ------------------------------------------

/// This PC's language, keyboard and time zone, in the names Linux uses.
pub fn region() -> (String, String, String) {
    let tag = storage_json("(Get-WinSystemLocale).Name | ConvertTo-Json -Compress")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "en-US".into());
    let zone = storage_json("(Get-TimeZone).Id | ConvertTo-Json -Compress")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    (
        crate::region::posix_locale(&tag),
        crate::region::keyboard(&tag),
        crate::region::olson(&zone).to_string(),
    )
}

/// Whether an NVIDIA card is in this PC, which decides whether the proprietary driver and
/// its hibernate services are installed.
pub fn has_nvidia() -> bool {
    storage_json(
        "@(Get-CimInstance Win32_VideoController | Select-Object -ExpandProperty Name) | ConvertTo-Json -Compress",
    )
    .map(|v| v.to_string().to_ascii_uppercase().contains("NVIDIA"))
    .unwrap_or(false)
}

/// Elevated, before anything is resized: Windows' small EFI partition has to have room
/// for Fedora's loader, and must not already hold a Fedora one that would be overwritten.
pub fn check_windows_esp() -> Result<(), String> {
    let script = "$l = 'STUVWXYZ'.ToCharArray() | Where-Object { -not (Test-Path ($_ + ':\\')) } | Select-Object -First 1; \
        $d = [string]$l + ':'; mountvol $d /S; try { $free = [IO.DriveInfo]::new($d + '\\').AvailableFreeSpace; \
        $old = Test-Path -LiteralPath ($d + '\\EFI\\fedora'); [string]$free + '|' + [string]$old } finally { mountvol $d /D }";
    let out = run("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", script])
        .ok_or("Windows' EFI partition couldn't be checked. Nothing was changed.")?;
    esp_verdict(&out)
}

fn esp_verdict(out: &str) -> Result<(), String> {
    let (free, old) = out.trim().split_once('|').ok_or("Windows' EFI partition couldn't be checked. Nothing was changed.")?;
    let free: u64 = free.parse().map_err(|_| "Windows' EFI partition couldn't be measured. Nothing was changed.")?;
    if !old.eq_ignore_ascii_case("False") {
        return Err("Windows' EFI partition already has an EFI\\fedora folder. Nothing was changed.".into());
    }
    if free < 30_000_000 {
        return Err(format!("Windows' EFI partition only has {} MB free; Fedora needs 30. Nothing was changed.", free / 1_000_000));
    }
    Ok(())
}

/// Total physical memory, which is how big the swap has to be to hibernate into.
pub fn total_ram() -> u64 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() && m.ullTotalPhys > 0 {
        m.ullTotalPhys
    } else {
        16 * 1024 * 1024 * 1024
    }
}

