//! Test-only native installer access. A Gen 2 guest identity and a dedicated
//! guest computer name are required, even when practice mode is disabled.
//! The user must create a fresh, disposable VM with VHDX files only; a guest
//! cannot prove the host has not attached a physical pass-through disk.

pub const LAB_NAME: &str = "SIVIX-LAB";

pub fn guest_matches(name: &str, manufacturer: &str, model: &str, hypervisor: bool, uefi: bool) -> bool {
    name.trim().eq_ignore_ascii_case(LAB_NAME)
        && manufacturer.trim().eq_ignore_ascii_case("Microsoft Corporation")
        && model.trim().eq_ignore_ascii_case("Virtual Machine")
        && hypervisor && uefi
}

pub fn virtual_disk_matches(model: &str, bus: &str) -> bool {
    (model.trim().eq_ignore_ascii_case("Msft Virtual Disk")
        || model.trim().eq_ignore_ascii_case("Microsoft Virtual Disk"))
        && (bus.trim().eq_ignore_ascii_case("SCSI") || bus.trim().eq_ignore_ascii_case("Virtual"))
}

// Fedora's Everything installer is the only candidate with a generated
// GUID-bound Kickstart. No other distro receives lab write access.
pub fn candidate(id: &str) -> bool {
    id == "fedora"
}

#[cfg(windows)]
pub fn verify_guest() -> Result<(), String> {
    if !cfg!(feature = "native-vm-lab") {
        return Err("This is not a native VM lab build".into());
    }
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    let powershell = std::env::var_os("SystemRoot").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe");
    let out = Command::new(powershell)
        .args(["-NoProfile", "-NonInteractive", "-Command",
            "$c = Get-CimInstance Win32_ComputerSystem -ErrorAction Stop; [pscustomobject]@{ name = [string]$c.Name; manufacturer = [string]$c.Manufacturer; model = [string]$c.Model; hypervisor = [bool]$c.HypervisorPresent } | ConvertTo-Json -Compress"])
        .stdin(Stdio::null()).creation_flags(0x0800_0000).output()
        .map_err(|e| format!("Cannot verify the VM identity: {e}"))?;
    if !out.status.success() {
        return Err("Windows could not verify the Hyper-V guest".into());
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)
        .map_err(|_| "Windows returned an unreadable VM identity".to_string())?;
    let name = v.get("name").and_then(serde_json::Value::as_str).unwrap_or("");
    let manufacturer = v.get("manufacturer").and_then(serde_json::Value::as_str).unwrap_or("");
    let model = v.get("model").and_then(serde_json::Value::as_str).unwrap_or("");
    let hypervisor = v.get("hypervisor").and_then(serde_json::Value::as_bool).unwrap_or(false);
    if guest_matches(name, manufacturer, model, hypervisor, crate::probe::is_uefi()) {
        Ok(())
    } else {
        Err("The Fedora installer lab requires a fresh Hyper-V Gen 2 Windows guest whose Windows computer name is SIVIX-LAB. It will not run on a physical PC, an unidentified guest, or a Generation 1 guest.".into())
    }
}

/// Elevated check before any partition or boot operation. All visible disk
/// models must match virtual devices, and both the target and system disk
/// must be GPT virtual disks. This is defense in depth, not a substitute for
/// verifying that every host disk connection is a VHDX file.
#[cfg(windows)]
pub fn verify_virtual_disks(letter: &str) -> Result<(), String> {
    verify_guest()?;
    let chosen = crate::install_safety::normalize_drive(letter)?;
    let all = crate::probe::drives();
    if all.is_empty() || all.iter().any(|d| !virtual_disk_matches(&d.name, &d.bus)) {
        return Err("The lab found a non-virtual or unidentified disk. Use only disposable VHDX files, with no physical pass-through disks.".into());
    }
    for l in ["C", chosen.as_str()] {
        let disk = crate::probe::disk_of_letter(l)
            .ok_or_else(|| format!("{l}: lab disk could not be read"))?;
        if !virtual_disk_matches(&disk.model, &disk.bus) || !disk.style.eq_ignore_ascii_case("GPT") {
            return Err(format!("{l}: the lab requires a recognized GPT virtual disk"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_named_gen2_guest_is_required() {
        assert!(guest_matches("SIVIX-LAB", "Microsoft Corporation", "Virtual Machine", true, true));
        assert!(!guest_matches("SIVIX-LAB", "Dell Inc.", "Desktop", true, true));
        assert!(!guest_matches("SIVIX-LAB", "Microsoft Corporation", "Virtual Machine", true, false));
        assert!(!guest_matches("SIVIX-LAB", "Microsoft Corporation", "Virtual Machine", false, true));
        assert!(!guest_matches("OTHER-VM", "Microsoft Corporation", "Virtual Machine", true, true));
    }

    #[test]
    fn rejects_unknown_and_physical_disk_models() {
        assert!(virtual_disk_matches("Msft Virtual Disk", "SCSI"));
        assert!(virtual_disk_matches("Microsoft Virtual Disk", "Virtual"));
        assert!(!virtual_disk_matches("Samsung SSD", "NVMe"));
        assert!(!virtual_disk_matches("WD Physical Disk", "SCSI"));
        assert!(!virtual_disk_matches("Msft Virtual Disk", "USB"));
        assert!(!virtual_disk_matches("", "SCSI"));
    }

    #[test]
    fn fedora_is_the_only_lab_candidate() {
        assert!(candidate("fedora"));
        assert!(!candidate("bazzite"));
        assert!(!candidate("ubuntu"));
    }
}
