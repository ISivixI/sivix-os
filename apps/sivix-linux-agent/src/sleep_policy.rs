//! Read-only preflight for the Linux side of a native switch. No sleep or
//! firmware changes are made here. systemd's normal hibernate mode may power
//! off the PC, so a switch requires a separately validated reboot-mode policy.

pub fn reboot_mode(kernel_modes: &str, config: &str) -> Result<(), String> {
    if !kernel_modes.split_whitespace().any(|m| m.trim_matches(['[', ']']) == "reboot") {
        return Err("this kernel does not support hibernate-and-reboot".into());
    }
    let mut in_sleep = false;
    let mut modes = Vec::new();
    let mut allowed = true;
    // systemd-analyze cat-config emits the effective files in precedence order.
    // For list-valued directives, an empty assignment resets prior values.
    for line in config.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if line.starts_with('[') {
            in_sleep = line == "[Sleep]";
            continue;
        }
        if !in_sleep { continue; }
        if line.ends_with('\\') {
            return Err("the sleep policy contains unsupported multiline settings".into());
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        match key.trim() {
            "HibernateMode" if value.trim().is_empty() => modes.clear(),
            "HibernateMode" => modes.extend(value.split_whitespace()),
            "AllowHibernation" => {
                allowed = match value.trim() {
                    "yes" | "true" | "on" | "1" => true,
                    "no" | "false" | "off" | "0" => false,
                    _ => return Err("the sleep policy has an unrecognized AllowHibernation setting".into()),
                };
            }
            _ => {}
        }
    }
    if !allowed {
        return Err("systemd hibernation is disabled".into());
    }
    if modes.is_empty() || modes.iter().any(|m| *m != "reboot") {
        return Err("the validated Sivix hibernate-and-reboot policy is not active; ordinary hibernation might power the PC off".into());
    }
    Ok(())
}

/// Refuse hibernation if a potentially shared filesystem is still mounted
/// writable. We cannot safely force unmounts of a user's open files. This is
/// an additional check, not proof that all possible shared volumes are safe.
pub fn shared_volumes_clear(mounts: &str) -> Result<(), String> {
    for line in mounts.lines().filter(|l| !l.trim().is_empty()) {
        let mut cols = line.split_whitespace();
        let fs = cols.next().ok_or("invalid mount listing")?;
        let options = cols.next().ok_or("invalid mount options")?;
        let target = cols.next().ok_or("invalid mount target")?;
        if matches!(fs, "ntfs" | "ntfs3" | "fuseblk" | "exfat" | "vfat" | "msdos")
            && options.split(',').any(|o| o == "rw") {
            return Err(format!("close applications using {target} and unmount it before switching; it may be shared with Windows"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const MODES: &str = "[platform] shutdown reboot suspend test_resume";
    #[test]
    fn explicit_reboot_mode_is_required() {
        assert!(reboot_mode(MODES, "[Sleep]\nHibernateMode=reboot").is_ok());
        assert!(reboot_mode(MODES, "[Sleep]\nHibernateMode=platform shutdown").is_err());
        assert!(reboot_mode("[platform] shutdown", "[Sleep]\nHibernateMode=reboot").is_err());
        assert!(reboot_mode(MODES, "[Sleep]\n#HibernateMode=reboot").is_err());
    }
    #[test]
    fn reset_list_prevents_shutdown_fallback() {
        assert!(reboot_mode(MODES, "[Sleep]\nHibernateMode=platform\n[Sleep]\nHibernateMode=reboot").is_err());
        assert!(reboot_mode(MODES, "[Sleep]\nHibernateMode=platform shutdown\n[Sleep]\nHibernateMode=\nHibernateMode=reboot").is_ok());
    }
    #[test]
    fn disabled_or_wrong_section_cannot_be_used() {
        assert!(reboot_mode(MODES, "[Sleep]\nHibernateMode=reboot\nAllowHibernation=no").is_err());
        assert!(reboot_mode(MODES, "[Other]\nHibernateMode=reboot").is_err());
    }
    #[test]
    fn writable_shared_mounts_are_refused() {
        assert!(shared_volumes_clear("ext4 rw,relatime /\nntfs3 ro /mnt/windows").is_ok());
        assert!(shared_volumes_clear("ext4 rw /\nexfat rw,nosuid /mnt/shared").is_err());
        assert!(shared_volumes_clear("fuseblk rw /mnt/windows").is_err());
        assert!(shared_volumes_clear("vfat rw /boot/efi").is_err());
        assert!(shared_volumes_clear("vfat ro /boot/efi").is_ok());
        assert!(shared_volumes_clear("ntfs3").is_err());
    }
}

