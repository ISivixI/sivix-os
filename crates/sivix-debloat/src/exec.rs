//! Applies and undoes plans on Windows.
//!
//! * Changes that need no administrator run in the calling process.
//! * Everything else runs in a copy of `SivixOS.exe` started with the "runas" verb
//!   (`--debloat-apply-admin <preset> <ssd>` / `--debloat-undo-admin`), after one UAC prompt.
//!   That copy rebuilds the plan from this crate's own catalog instead of reading one from
//!   disk, and validates every journal entry against the catalog before undoing it, so a
//!   process without administrator rights can't use it to change anything outside the list.
//! * Every change is journaled with the value it replaced; Undo reads the journal back.
//!
//! Nothing here has been run on a real PC by its author: see docs/ARCHITECTURE.md.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
    REG_DWORD, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

use crate::catalog::{Preset, ITEMS};
use crate::journal::{Entry, Journal, Report, Undo};
use crate::plan::{build, ops_for, Hive, Op, Plan, Value};

const NO_WINDOW: u32 = 0x0800_0000;

// --- paths ---------------------------------------------------------------------------

fn user_journal_path() -> PathBuf {
    sivix_core::config_dir().join("debloat-user.json")
}

fn admin_dir() -> PathBuf {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\ProgramData"))
        .join(sivix_core::DIR_NAME)
}
fn admin_journal_path() -> PathBuf {
    admin_dir().join("debloat-admin.json")
}
fn admin_report_path() -> PathBuf {
    admin_dir().join("debloat-admin-report.json")
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn load_journal(path: &Path, preset: &str) -> Journal {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| Journal::from_json(&s))
        .unwrap_or_else(|| Journal::new(preset, now_secs()))
}

fn save_journal(path: &Path, j: &Journal) {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    // Write beside, then rename, so a crash never leaves half a journal.
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, j.to_json()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// Whether anything has been changed that Undo could restore.
pub fn has_changes() -> bool {
    user_journal_path().exists() || admin_journal_path().exists()
}

// --- running programs ----------------------------------------------------------------

fn run(program: &str, args: &[&str]) -> (bool, String) {
    match std::process::Command::new(program)
        .args(args)
        .creation_flags(NO_WINDOW)
        .output()
    {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(&o.stdout).to_string();
            if !o.status.success() {
                s.push_str(&String::from_utf8_lossy(&o.stderr));
            }
            (o.status.success(), s.trim().to_string())
        }
        Err(e) => (false, e.to_string()),
    }
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Runs a PowerShell script. It is passed encoded, so quotes in it can't be mangled.
fn powershell(script: &str) -> (bool, String) {
    let utf16: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let enc = base64(&utf16);
    run(
        "powershell.exe",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &enc,
        ],
    )
}

/// PowerShell single-quoted string.
fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

// --- registry ------------------------------------------------------------------------

fn root(h: Hive) -> HKEY {
    match h {
        Hive::User => HKEY_CURRENT_USER,
        Hive::Machine => HKEY_LOCAL_MACHINE,
    }
}

fn read_dword(h: Hive, key: &str, name: &str) -> Option<u32> {
    let mut v: u32 = 0;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(
            root(h),
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    r.is_ok().then_some(v)
}

fn read_str(h: Hive, key: &str, name: &str) -> Option<String> {
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            root(h),
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
    };
    if r.is_err() {
        return None;
    }
    let n = (size as usize / 2).min(buf.len());
    let end = buf[..n].iter().position(|&c| c == 0).unwrap_or(n);
    Some(String::from_utf16_lossy(&buf[..end]))
}

fn read_any(h: Hive, key: &str, name: &str) -> Option<Value> {
    read_dword(h, key, name)
        .map(Value::Dword)
        .or_else(|| read_str(h, key, name).map(Value::Str))
}

fn write_value(h: Hive, key: &str, name: &str, v: &Value) -> bool {
    unsafe {
        match v {
            Value::Dword(d) => RegSetKeyValueW(
                root(h),
                &HSTRING::from(key),
                &HSTRING::from(name),
                REG_DWORD.0,
                Some(d as *const u32 as *const c_void),
                4,
            )
            .is_ok(),
            Value::Str(s) => {
                let wide: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
                RegSetKeyValueW(
                    root(h),
                    &HSTRING::from(key),
                    &HSTRING::from(name),
                    REG_SZ.0,
                    Some(wide.as_ptr() as *const c_void),
                    (wide.len() * 2) as u32,
                )
                .is_ok()
            }
        }
    }
}

fn delete_value(h: Hive, key: &str, name: &str) -> bool {
    unsafe { RegDeleteKeyValueW(root(h), &HSTRING::from(key), &HSTRING::from(name)).is_ok() }
}

// --- services and tasks --------------------------------------------------------------

fn service_key(name: &str) -> String {
    format!("SYSTEM\\CurrentControlSet\\Services\\{name}")
}

fn set_service_start(name: &str, start: u32, delayed: bool) -> bool {
    let mode = match (start, delayed) {
        (0, _) => "boot",
        (1, _) => "system",
        (2, true) => "delayed-auto",
        (2, false) => "auto",
        (3, _) => "demand",
        _ => "disabled",
    };
    run("sc.exe", &["config", name, "start=", mode]).0
}

/// `\a\b\Name` -> (`\a\b\`, `Name`)
fn split_task(path: &str) -> (String, String) {
    match path.rfind('\\') {
        Some(i) => (path[..=i].to_string(), path[i + 1..].to_string()),
        None => ("\\".to_string(), path.to_string()),
    }
}

/// Task path -> "Ready", "Disabled", ... (missing tasks are left out).
fn task_states(paths: &[String]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if paths.is_empty() {
        return out;
    }
    let mut script = String::new();
    for p in paths {
        let (dir, name) = split_task(p);
        script.push_str(&format!(
            "$t = Get-ScheduledTask -TaskPath {} -TaskName {} -ErrorAction SilentlyContinue; if ($t) {{ {} + '|' + $t.State }}\n",
            q(&dir),
            q(&name),
            q(p)
        ));
    }
    let (_, text) = powershell(&script);
    for line in text.lines() {
        if let Some((p, s)) = line.trim().rsplit_once('|') {
            out.insert(p.to_string(), s.to_string());
        }
    }
    out
}

// --- apps ----------------------------------------------------------------------------

/// package -> "removed" | "missing" | "failed: why"
fn remove_packages(packages: &[String], provisioned: bool) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if packages.is_empty() {
        return out;
    }
    let list = packages.iter().map(|p| q(p)).collect::<Vec<_>>().join(",");
    let script = if provisioned {
        format!(
            "$prov = Get-AppxProvisionedPackage -Online -ErrorAction SilentlyContinue\n\
             foreach ($n in @({list})) {{\n\
               $m = $prov | Where-Object {{ $_.DisplayName -eq $n }}\n\
               if (-not $m) {{ \"missing|$n\"; continue }}\n\
               try {{ $m | Remove-AppxProvisionedPackage -Online -ErrorAction Stop | Out-Null; \"removed|$n\" }}\n\
               catch {{ \"failed|$n|\" + $_.Exception.Message }}\n\
             }}"
        )
    } else {
        format!(
            "foreach ($n in @({list})) {{\n\
               $p = Get-AppxPackage -Name $n -ErrorAction SilentlyContinue\n\
               if (-not $p) {{ \"missing|$n\"; continue }}\n\
               try {{ $p | Remove-AppxPackage -ErrorAction Stop; \"removed|$n\" }}\n\
               catch {{ \"failed|$n|\" + $_.Exception.Message }}\n\
             }}"
        )
    };
    let (_, text) = powershell(&script);
    for line in text.lines() {
        let mut parts = line.trim().splitn(3, '|');
        match (parts.next(), parts.next(), parts.next()) {
            (Some("removed"), Some(n), _) => {
                out.insert(n.to_string(), "removed".into());
            }
            (Some("missing"), Some(n), _) => {
                out.insert(n.to_string(), "missing".into());
            }
            (Some("failed"), Some(n), why) => {
                out.insert(n.to_string(), format!("failed: {}", why.unwrap_or("").trim()));
            }
            _ => {}
        }
    }
    out
}

fn active_power_plan() -> Option<String> {
    let (ok, text) = run("powercfg.exe", &["/getactivescheme"]);
    ok.then(|| find_guid(&text)).flatten()
}

/// The first `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx` in a line of text.
fn find_guid(s: &str) -> Option<String> {
    let b = s.as_bytes();
    (0..b.len().saturating_sub(35)).find_map(|i| {
        let c = &s[i..i + 36];
        let ok = c.bytes().enumerate().all(|(k, ch)| {
            if matches!(k, 8 | 13 | 18 | 23) {
                ch == b'-'
            } else {
                ch.is_ascii_hexdigit()
            }
        });
        ok.then(|| c.to_lowercase())
    })
}

fn set_power_plan(guid: &str) -> bool {
    if run("powercfg.exe", &["/setactive", guid]).0 {
        return true;
    }
    // The plan is hidden on some PCs: make a copy of it, then switch to the copy.
    let (ok, text) = run("powercfg.exe", &["/duplicatescheme", guid]);
    ok && find_guid(&text)
        .map(|g| run("powercfg.exe", &["/setactive", &g]).0)
        .unwrap_or(false)
}

fn clear_temp() {
    fn sweep(dir: &Path, cutoff: Duration) -> bool {
        let Ok(rd) = std::fs::read_dir(dir) else { return false };
        let mut empty = true;
        for e in rd.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else { empty = false; continue };
            if ft.is_symlink() {
                empty = false;
                continue;
            }
            if ft.is_dir() {
                if sweep(&p, cutoff) && std::fs::remove_dir(&p).is_ok() {
                    continue;
                }
                empty = false;
            } else {
                let old = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .map(|a| a > cutoff)
                    .unwrap_or(false);
                if !(old && std::fs::remove_file(&p).is_ok()) {
                    empty = false;
                }
            }
        }
        empty
    }
    // Only things untouched for a day, so anything an app is using right now stays.
    sweep(&std::env::temp_dir(), Duration::from_secs(24 * 3600));
}

/// OneDrive is left alone if Documents, Desktop or Downloads live inside it.
fn onedrive_holds_folders() -> bool {
    const KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders";
    ["Personal", "Desktop", "{374DE290-123F-4565-9164-39C4925E467B}", "My Pictures"]
        .iter()
        .filter_map(|n| read_str(Hive::User, KEY, n))
        .any(|p| p.to_lowercase().contains("onedrive"))
}

fn onedrive_setup() -> Option<PathBuf> {
    let win = std::env::var_os("SystemRoot").map(PathBuf::from)?;
    ["SysWOW64", "System32"]
        .iter()
        .map(|d| win.join(d).join("OneDriveSetup.exe"))
        .find(|p| p.exists())
}

pub fn detect_ssd() -> bool {
    let script = "$l = $env:SystemDrive.Substring(0,1)\n\
        $d = Get-Partition -DriveLetter $l -ErrorAction SilentlyContinue | Get-Disk -ErrorAction SilentlyContinue\n\
        if ($d) { (Get-PhysicalDisk | Where-Object { $_.DeviceId -eq [string]$d.Number }).MediaType }";
    let (_, text) = powershell(script);
    text.to_uppercase().contains("SSD")
}

// --- applying ------------------------------------------------------------------------

fn restore_point() -> &'static str {
    // Windows allows one automatic restore point a day; asking for 0 minutes' gap lets this
    // one through, and the previous setting is put back right after.
    let script = "$k = 'HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\SystemRestore'\n\
        $old = (Get-ItemProperty $k -Name SystemRestorePointCreationFrequency -ErrorAction SilentlyContinue).SystemRestorePointCreationFrequency\n\
        Set-ItemProperty $k -Name SystemRestorePointCreationFrequency -Value 0 -Type DWord -ErrorAction SilentlyContinue\n\
        try { Checkpoint-Computer -Description 'Sivix OS speed and cleanup' -RestorePointType MODIFY_SETTINGS -ErrorAction Stop; 'ok' } catch { 'fail' }\n\
        if ($null -ne $old) { Set-ItemProperty $k -Name SystemRestorePointCreationFrequency -Value $old -Type DWord -ErrorAction SilentlyContinue } else { Remove-ItemProperty $k -Name SystemRestorePointCreationFrequency -ErrorAction SilentlyContinue }";
    let (_, text) = powershell(script);
    if text.lines().any(|l| l.trim() == "ok") {
        "created"
    } else {
        "failed"
    }
}

/// Applies `plan`, journaling each change into `journal` (and saving it as it goes).
fn apply_plan(plan: &Plan, journal: &mut Journal, journal_path: &Path, report: &mut Report) {
    // The slow PowerShell work is done once for the whole plan, not once per item.
    let app_pkgs: Vec<String> = plan
        .ops
        .iter()
        .filter_map(|o| match &o.op {
            Op::RemoveApp { package } => Some(package.clone()),
            _ => None,
        })
        .collect();
    let prov_pkgs: Vec<String> = plan
        .ops
        .iter()
        .filter_map(|o| match &o.op {
            Op::RemoveProvisioned { package } => Some(package.clone()),
            _ => None,
        })
        .collect();
    let task_paths: Vec<String> = plan
        .ops
        .iter()
        .filter_map(|o| match &o.op {
            Op::DisableTask { path } => Some(path.clone()),
            _ => None,
        })
        .collect();
    let app_results = remove_packages(&app_pkgs, false);
    let prov_results = remove_packages(&prov_pkgs, true);
    let states = task_states(&task_paths);

    let record = |journal: &mut Journal, item: &str, undo: Undo| {
        journal.push_new(Entry { item: item.to_string(), undo });
        save_journal(journal_path, journal);
    };

    for po in &plan.ops {
        let item = po.item.as_str();
        match &po.op {
            Op::Reg { hive, key, name, value } => {
                let before = read_any(*hive, key, name);
                if before.as_ref() == Some(value) {
                    report.skipped += 1;
                    continue;
                }
                if write_value(*hive, key, name, value) {
                    report.changed += 1;
                    record(
                        journal,
                        item,
                        Undo::Reg { hive: *hive, key: key.clone(), name: name.clone(), before },
                    );
                } else {
                    report.problems.push(format!("Couldn't change {name}."));
                }
            }
            Op::DisableService { name } => {
                let key = service_key(name);
                let Some(start) = read_dword(Hive::Machine, &key, "Start") else {
                    report.skipped += 1;
                    continue;
                };
                if start == 4 {
                    report.skipped += 1;
                    continue;
                }
                let delayed = read_dword(Hive::Machine, &key, "DelayedAutostart") == Some(1);
                if set_service_start(name, 4, false) {
                    let _ = run("sc.exe", &["stop", name]);
                    report.changed += 1;
                    record(journal, item, Undo::Service { name: name.clone(), start, delayed });
                } else {
                    report.problems.push(format!("Windows wouldn't let the {name} service be turned off."));
                }
            }
            Op::DisableTask { path } => match states.get(path).map(String::as_str) {
                None | Some("Disabled") => report.skipped += 1,
                Some(_) => {
                    if run("schtasks.exe", &["/Change", "/TN", path, "/Disable"]).0 {
                        report.changed += 1;
                        record(journal, item, Undo::Task { path: path.clone() });
                    } else {
                        report.problems.push(format!("Couldn't turn off a scheduled task ({path})."));
                    }
                }
            },
            Op::RemoveApp { package } => match app_results.get(package).map(String::as_str) {
                Some("removed") => {
                    report.changed += 1;
                    record(journal, item, Undo::Irreversible { what: format!("Removed the app {package}") });
                }
                Some(s) if s.starts_with("failed") => {
                    report.problems.push(format!("Couldn't remove {package}."));
                }
                _ => report.skipped += 1,
            },
            Op::RemoveProvisioned { package } => {
                if let Some(s) = prov_results.get(package) {
                    if s.starts_with("failed") {
                        report.problems.push(format!("Couldn't remove {package} from the Windows image."));
                    }
                }
            }
            Op::PowerPlan { guid } => {
                let before = active_power_plan();
                if before.as_deref() == Some(guid.as_str()) {
                    report.skipped += 1;
                } else if set_power_plan(guid) {
                    report.changed += 1;
                    if let Some(b) = before {
                        record(journal, item, Undo::PowerPlan { guid: b });
                    }
                } else {
                    report.problems.push("This PC has no High performance power plan.".into());
                }
            }
            Op::ClearTemp => {
                clear_temp();
                report.changed += 1;
                record(journal, item, Undo::Irreversible { what: "Cleared old temporary files".into() });
            }
            Op::UninstallOneDrive => {
                if onedrive_holds_folders() {
                    report.problems.push(
                        "OneDrive was kept because your Documents or Desktop live inside it.".into(),
                    );
                } else if let Some(setup) = onedrive_setup() {
                    let _ = run("taskkill.exe", &["/f", "/im", "OneDrive.exe"]);
                    if run(&setup.to_string_lossy(), &["/uninstall"]).0 {
                        report.changed += 1;
                        record(journal, item, Undo::Irreversible { what: "Uninstalled OneDrive".into() });
                    } else {
                        report.problems.push("OneDrive's uninstaller didn't finish.".into());
                    }
                } else {
                    report.skipped += 1;
                }
            }
        }
    }
}

/// Everything in the catalog's operations that Undo may touch, for validating the admin
/// journal before the elevated helper trusts it.
struct Allowed {
    regs: HashSet<(Hive, String, String)>,
    services: HashSet<String>,
    tasks: HashSet<String>,
}

impl Allowed {
    fn new() -> Self {
        let mut a = Allowed { regs: HashSet::new(), services: HashSet::new(), tasks: HashSet::new() };
        for item in ITEMS {
            for op in ops_for(item.id, true) {
                match op {
                    Op::Reg { hive, key, name, .. } => {
                        a.regs.insert((hive, key.to_lowercase(), name.to_lowercase()));
                    }
                    Op::DisableService { name } => {
                        a.services.insert(name.to_lowercase());
                    }
                    Op::DisableTask { path } => {
                        a.tasks.insert(path.to_lowercase());
                    }
                    _ => {}
                }
            }
        }
        a
    }
}

/// Puts back what `journal` recorded. `validate` is on for the elevated helper.
fn undo_journal(journal: &Journal, validate: bool, report: &mut Report) {
    let allowed = validate.then(Allowed::new);
    for e in journal.undo_order() {
        match &e.undo {
            Undo::Reg { hive, key, name, before } => {
                if let Some(a) = &allowed {
                    if !a.regs.contains(&(*hive, key.to_lowercase(), name.to_lowercase())) {
                        report.problems.push("Skipped a journal entry that isn't one of ours.".into());
                        continue;
                    }
                }
                let ok = match before {
                    Some(v) => write_value(*hive, key, name, v),
                    None => {
                        // Deleting a value that's already gone is fine.
                        delete_value(*hive, key, name) || read_any(*hive, key, name).is_none()
                    }
                };
                if ok {
                    report.changed += 1;
                } else {
                    report.problems.push(format!("Couldn't put {name} back."));
                }
            }
            Undo::Service { name, start, delayed } => {
                if let Some(a) = &allowed {
                    if !a.services.contains(&name.to_lowercase()) {
                        report.problems.push("Skipped a journal entry that isn't one of ours.".into());
                        continue;
                    }
                }
                if set_service_start(name, *start, *delayed) {
                    report.changed += 1;
                } else {
                    report.problems.push(format!("Couldn't turn the {name} service back on."));
                }
            }
            Undo::Task { path } => {
                if let Some(a) = &allowed {
                    if !a.tasks.contains(&path.to_lowercase()) {
                        report.problems.push("Skipped a journal entry that isn't one of ours.".into());
                        continue;
                    }
                }
                if run("schtasks.exe", &["/Change", "/TN", path, "/Enable"]).0 {
                    report.changed += 1;
                } else {
                    report.problems.push("Couldn't turn a scheduled task back on.".into());
                }
            }
            Undo::PowerPlan { guid } => {
                if find_guid(guid).as_deref() == Some(guid.as_str()) && set_power_plan(guid) {
                    report.changed += 1;
                } else {
                    report.problems.push("Couldn't switch the power plan back.".into());
                }
            }
            Undo::Irreversible { .. } => {}
        }
    }
}

// --- elevation -----------------------------------------------------------------------

enum Elevation {
    Done(u32),
    Declined,
    Failed(String),
}

/// Starts this program again with administrator rights (one UAC prompt) and waits.
fn elevate(args: &str) -> Elevation {
    let Ok(exe) = std::env::current_exe() else {
        return Elevation::Failed("couldn't find SivixOS.exe".into());
    };
    let file = HSTRING::from(exe.to_string_lossy().as_ref());
    let params = HSTRING::from(args);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            // ERROR_CANCELLED: the person pressed No on the UAC prompt.
            return if e.code().0 as u32 == 0x8007_04C7 {
                Elevation::Declined
            } else {
                Elevation::Failed(e.message())
            };
        }
        let h = info.hProcess;
        if h.is_invalid() {
            return Elevation::Failed("the helper didn't start".into());
        }
        // Generous: removing a dozen apps from the image can take minutes.
        WaitForSingleObject(h, 20 * 60 * 1000);
        let mut code = 0u32;
        let _ = GetExitCodeProcess(h, &mut code);
        let _ = CloseHandle(h);
        Elevation::Done(code)
    }
}

// --- entry points --------------------------------------------------------------------

/// Applies a preset: one UAC prompt for the administrator part, then the rest here.
/// Blocks for as long as it takes (minutes with many apps), so call it from a worker thread.
pub fn apply(preset: Preset) -> Report {
    let ssd = detect_ssd();
    let plan = build(preset, ssd);
    let mut report = Report { restore_point: "not attempted".into(), ..Default::default() };

    if !plan.admin_part().is_empty() {
        let _ = std::fs::remove_file(admin_report_path());
        match elevate(&format!("--debloat-apply-admin {} {}", preset.name(), ssd as u8)) {
            Elevation::Done(code) => {
                match std::fs::read_to_string(admin_report_path()).ok().and_then(|s| Report::from_json(&s)) {
                    Some(r) => report.merge(r),
                    None if code != 0 => report
                        .problems
                        .push("The administrator step stopped before it finished.".into()),
                    None => {}
                }
                let _ = std::fs::remove_file(admin_report_path());
            }
            Elevation::Declined => report.declined_admin = true,
            Elevation::Failed(why) => report
                .problems
                .push(format!("Couldn't start the administrator step: {why}")),
        }
    }

    let user = plan.user_part();
    let path = user_journal_path();
    let mut journal = load_journal(&path, preset.name());
    apply_plan(&user, &mut journal, &path, &mut report);
    report
}

/// Undoes everything this PC has journaled.
pub fn undo() -> Report {
    let mut report = Report::default();
    if admin_journal_path().exists() {
        let _ = std::fs::remove_file(admin_report_path());
        match elevate("--debloat-undo-admin") {
            Elevation::Done(_) => {
                if let Some(r) =
                    std::fs::read_to_string(admin_report_path()).ok().and_then(|s| Report::from_json(&s))
                {
                    report.merge(r);
                }
                let _ = std::fs::remove_file(admin_report_path());
            }
            Elevation::Declined => report.declined_admin = true,
            Elevation::Failed(why) => report
                .problems
                .push(format!("Couldn't start the administrator step: {why}")),
        }
    }
    let path = user_journal_path();
    if let Some(j) = std::fs::read_to_string(&path).ok().and_then(|s| Journal::from_json(&s)) {
        // Keep the journal if some of it couldn't be undone, so Undo can be run again.
        let mut r = Report::default();
        undo_journal(&j, false, &mut r);
        let clean = r.problems.is_empty();
        report.merge(r);
        if clean {
            let _ = std::fs::remove_file(&path);
        }
    }
    report
}

/// Reinstall hints: the apps this PC has had removed, from both journals.
pub fn removed_things() -> Vec<String> {
    let mut v = Vec::new();
    for p in [user_journal_path(), admin_journal_path()] {
        if let Some(j) = std::fs::read_to_string(p).ok().and_then(|s| Journal::from_json(&s)) {
            for e in j.entries {
                if let Undo::Irreversible { what } = e.undo {
                    v.push(what);
                }
            }
        }
    }
    v
}

/// The elevated helper's body for `--debloat-apply-admin <preset> <ssd>`. Returns the exit code.
pub fn run_admin_apply(preset: Preset, ssd: bool) -> i32 {
    let dir = admin_dir();
    let _ = std::fs::create_dir_all(&dir);
    let mut report = Report { restore_point: restore_point().into(), ..Default::default() };
    let path = admin_journal_path();
    let mut journal = load_journal(&path, preset.name());
    let plan = build(preset, ssd).admin_part();
    apply_plan(&plan, &mut journal, &path, &mut report);
    let _ = std::fs::write(admin_report_path(), report.to_json());
    0
}

/// The elevated helper's body for `--debloat-undo-admin`.
pub fn run_admin_undo() -> i32 {
    let mut report = Report::default();
    let path = admin_journal_path();
    if let Some(j) = std::fs::read_to_string(&path).ok().and_then(|s| Journal::from_json(&s)) {
        undo_journal(&j, true, &mut report);
        if report.problems.is_empty() {
            let _ = std::fs::remove_file(&path);
        }
    }
    let _ = std::fs::create_dir_all(admin_dir());
    let _ = std::fs::write(admin_report_path(), report.to_json());
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_known_values() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn guid_is_found_in_powercfg_output() {
        let s = "Power Scheme GUID: 381B4222-F694-41F0-9685-FF5BB260DF2E  (Balanced)";
        assert_eq!(find_guid(s).as_deref(), Some("381b4222-f694-41f0-9685-ff5bb260df2e"));
        assert_eq!(find_guid("nothing here"), None);
    }

    #[test]
    fn task_paths_split() {
        assert_eq!(
            split_task("\\Microsoft\\Windows\\X\\Y"),
            ("\\Microsoft\\Windows\\X\\".to_string(), "Y".to_string())
        );
    }

    #[test]
    fn quoting_doubles_single_quotes() {
        assert_eq!(q("a'b"), "'a''b'");
    }
}
