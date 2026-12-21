//! First-boot evidence for a Sivix-managed Fedora installation. A firmware
//! entry or ISO download is not proof of a booted operating system.

use serde::{Deserialize, Serialize};
use crate::boot::{Entry, Os};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallProof {
    root: String,
    esp: String,
    staging: String,
}

fn canonical_guid(s: &str) -> Option<String> {
    (s.len() == 36 && s.bytes().enumerate().all(|(i, b)| {
        if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() }
    })).then(|| s.to_ascii_lowercase())
}

impl InstallProof {
    pub fn new(root: &str, esp: &str, staging: &str) -> Result<Self, String> {
        let root = canonical_guid(root).ok_or("Invalid Linux root GUID")?;
        let esp = canonical_guid(esp).ok_or("Invalid EFI partition GUID")?;
        let staging = canonical_guid(staging).ok_or("Invalid installer partition GUID")?;
        if root == esp || root == staging || esp == staging {
            return Err("The root, EFI and staging partitions must be distinct".into());
        }
        Ok(Self { root, esp, staging })
    }

    pub fn receipt(&self) -> String {
        format!("sivix-fedora-firstboot-v1\n{}\n{}\n{}\n", self.root, self.esp, self.staging)
    }

    pub fn receipt_matches(&self, text: &str) -> bool {
        text == self.receipt()
    }

    /// Even a Fedora-looking description is not sufficient. Its active EFI
    /// loader must be the exact expected shim on the recorded EFI partition.
    pub fn pick_entry(&self, entries: &[Entry], order: &[u16]) -> Option<u16> {
        let matches = |e: &&Entry| e.option.active() && e.option.os() == Os::Linux
            && e.option.loader.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(r"\EFI\fedora\shimx64.efi"))
            && e.option.drive.as_ref().and_then(|d| d.guid.as_deref()).is_some_and(|g| g.eq_ignore_ascii_case(&self.esp));
        order.iter().find(|id| entries.iter().any(|e| e.id == **id && matches(&e))).copied()
            .or_else(|| entries.iter().find(matches).map(|e| e.id))
    }
}

#[cfg(windows)]
fn pending_path() -> std::path::PathBuf {
    sivix_core::config_dir().join("native-install-pending.json")
}

/// Saved only after the verified installer was actually staged on new
/// partitions. This is not a successful-install flag.
#[cfg(windows)]
pub fn record_pending(root: &str, esp: &str, staging: &str) -> Result<(), String> {
    let proof = InstallProof::new(root, esp, staging)?;
    let path = pending_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't create installation record directory: {e}"))?;
    }
    let bytes = serde_json::to_vec(&proof).map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| format!("Couldn't save pending installation record: {e}"))
}

#[cfg(windows)]
fn check_receipt() -> Result<(InstallProof, String), String> {
    let raw = std::fs::read(pending_path())
        .map_err(|_| "No Sivix-managed native installation was staged. Downloading an ISO does not install Linux.".to_string())?;
    let old: InstallProof = serde_json::from_slice(&raw).map_err(|_| "The pending installation record is invalid")?;
    let proof = InstallProof::new(&old.root, &old.esp, &old.staging)?;
    // Asked of Windows directly: the same questions through PowerShell took seconds each.
    let drive = crate::native::letter_by_label("SIVIXINST").ok_or("The installer partition could not be found")?;
    let letter = crate::install_safety::normalize_drive(&drive.to_string())?;
    let (disk, staging) = crate::native::partition(drive).ok_or("The installer partition could not be read")?;
    let on_disk = crate::native::partitions(disk).ok_or("The installer disk could not be read")?;
    if !staging.id.eq_ignore_ascii_case(&proof.staging)
        || !on_disk.iter().any(|p| p.id.eq_ignore_ascii_case(&proof.root)) {
        return Err("The installer or root partition no longer matches the pending installation".into());
    }
    let windows = crate::native::partition('C')
        .and_then(|(disk, _)| crate::native::partitions(disk))
        .ok_or("The Windows EFI partition could not be read")?;
    if !windows.iter().any(|p| p.id.eq_ignore_ascii_case(&proof.esp) && p.kind == crate::native::ESP_TYPE) {
        return Err("The EFI partition no longer matches the pending installation".into());
    }
    let path = std::path::PathBuf::from(format!("{letter}:\\sivix-firstboot.txt"));
    let meta = std::fs::metadata(&path)
        .map_err(|_| "Fedora has not confirmed a successful first boot yet".to_string())?;
    if meta.len() > 256 {
        return Err("The Fedora first-boot receipt is invalid".into());
    }
    let receipt = std::fs::read_to_string(path).map_err(|_| "The Fedora first-boot receipt could not be read")?;
    if !proof.receipt_matches(&receipt) {
        return Err("The first-boot receipt does not match this installation's partition IDs".into());
    }
    Ok((proof, letter))
}

#[cfg(windows)]
pub fn verified_entry() -> Result<u16, String> {
    let (proof, _) = check_receipt()?;
    if !crate::probe::is_uefi() || !crate::probe::enable_firmware_privilege() {
        return Err("The firmware entries could not be verified".into());
    }
    let (entries, order, _) = crate::probe::boot_entries();
    proof.pick_entry(&entries, &order).ok_or_else(|| "No active Fedora EFI loader matches the verified installation".into())
}

/// The lab is the only place a real switch may be attempted until the
/// full install and hibernation cycle is validated. Recheck at execution.
#[cfg(windows)]
pub fn real_switch_entry() -> Result<u16, String> {
    if cfg!(feature = "native-real") {
        return verified_entry();
    }
    if !cfg!(feature = "native-vm-lab") {
        return Err("Native switching has not been validated for physical PCs. No boot or power settings were changed. Use the Hyper-V installer lab first.".into());
    }
    crate::lab::verify_guest()?;
    let (_, letter) = check_receipt()?;
    crate::lab::verify_virtual_disks(&letter)?;
    verified_entry()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boot::{HardDrive, LoadOption, ACTIVE};
    const ROOT: &str = "11111111-1111-1111-1111-111111111111";
    const ESP: &str = "22222222-2222-2222-2222-222222222222";
    const STAGE: &str = "33333333-3333-3333-3333-333333333333";

    fn entry(id: u16, desc: &str, loader: Option<&str>, guid: &str) -> Entry {
        Entry { id, option: LoadOption {
            attributes: ACTIVE, description: desc.into(),
            loader: loader.map(str::to_string),
            drive: Some(HardDrive { partition: 1, start_lba: 2048, size_lba: 204800, guid: Some(guid.into()) }),
            optional_data: Vec::new(),
        } }
    }
    #[test]
    fn receipt_is_tied_to_all_three_partitions() {
        let proof = InstallProof::new(ROOT, ESP, STAGE).unwrap();
        assert!(proof.receipt_matches(&proof.receipt()));
        assert!(!proof.receipt_matches(""));
        assert!(!proof.receipt_matches(&proof.receipt().replace(ROOT, STAGE)));
        assert!(InstallProof::new(ROOT, ESP, ROOT).is_err());
    }
    #[test]
    fn stale_description_and_old_esp_cannot_select_bootnext() {
        let proof = InstallProof::new(ROOT, ESP, STAGE).unwrap();
        let entries = [
            entry(2, "Fedora", None, ESP),
            entry(3, "Fedora", Some(r"\EFI\fedora\shimx64.efi"), ROOT),
            entry(4, "Ubuntu", Some(r"\EFI\ubuntu\shimx64.efi"), ESP),
        ];
        assert_eq!(proof.pick_entry(&entries, &[2, 3, 4]), None);
    }
    #[test]
    fn exact_fedora_loader_on_recorded_esp_is_required() {
        let proof = InstallProof::new(ROOT, ESP, STAGE).unwrap();
        let entries = [
            entry(2, "Old Fedora", Some(r"\EFI\fedora\shimx64.efi"), ROOT),
            entry(5, "Fedora", Some(r"\EFI\fedora\shimx64.efi"), ESP),
        ];
        assert_eq!(proof.pick_entry(&entries, &[2, 5]), Some(5));
    }
}
