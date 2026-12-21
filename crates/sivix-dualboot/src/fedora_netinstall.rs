//! Fedora Everything has the installer that accepts Kickstart. The Fedora
//! Workstation Live image does not support this unattended installation path.
//! These renderers are pure and must be validated against a real ISO in a VM
//! before the Windows installer can use them for actual disk changes.

const PREFIX: &str = "Fedora-Everything-netinst-x86_64-";

/// Only use the same Fedora release as the verified installer; never mix the
/// current network tree with an old cached ISO.
pub fn release_from_iso(name: &str) -> Result<u32, String> {
    let version = name.strip_prefix(PREFIX)
        .and_then(|s| s.strip_suffix(".iso"))
        .ok_or("The image is not a Fedora Everything x86_64 network installer.")?;
    let (release, build) = version.split_once('-').ok_or("The Fedora image has no build version.")?;
    if release.is_empty() || !release.bytes().all(|b| b.is_ascii_digit())
        || build.is_empty() || !build.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    {
        return Err("Unrecognised Fedora image version.".into());
    }
    release.parse::<u32>().ok().filter(|n| *n > 0).ok_or_else(|| "Invalid Fedora release.".into())
}

fn guid(value: &str) -> Result<String, String> {
    if value.len() != 36 || !value.bytes().enumerate().all(|(i, b)| {
        if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() }
    }) {
        return Err("The Linux or EFI partition does not have a valid GPT identifier.".into());
    }
    Ok(value.to_ascii_lowercase())
}

fn safe_arg(value: &str, what: &str) -> Result<String, String> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_alphanumeric() || b"_./+-".contains(&b)) {
        return Err(format!("Invalid {what} for the installer."));
    }
    Ok(value.to_string())
}

pub struct FedoraInstall<'a> {
    pub iso_name: &'a str,
    pub root_guid: &'a str,
    pub esp_guid: &'a str,
    pub staging_guid: &'a str,
    pub root_bytes: u64,
    /// A physical PC with Secure Boot on: no hibernation (the kernel is locked down), so
    /// no swap file, and Windows stays first in the firmware's boot order.
    pub native: bool,
    pub ram_bytes: u64,
    pub agent_sha256: &'a str,
    pub locale: &'a str,
    pub keyboard: &'a str,
    pub timezone: &'a str,
}

/// Reserve disk swap for RAM plus a GiB, leaving 25 GB for Fedora.
pub fn swap_mib(ram_bytes: u64, root_bytes: u64) -> Result<u64, String> {
    const MIB: u64 = 1_048_576;
    if ram_bytes == 0 { return Err("Could not measure memory for hibernation".into()); }
    let mib = ram_bytes.checked_add(MIB - 1).ok_or("RAM size overflow")? / MIB;
    let mib = mib.checked_add(1024).ok_or("Swap size overflow")?;
    let required = mib.checked_mul(MIB).and_then(|n| n.checked_add(25_000_000_000)).ok_or("Swap size overflow")?;
    if root_bytes < required {
        return Err(format!("Fedora needs at least {} GB including persistent hibernation storage", required.div_ceil(1_000_000_000)));
    }
    Ok(mib)
}

/// A test-candidate Kickstart. The installer resolves and checks the GPT IDs in
/// its own Linux device namespace before emitting any partition commands.
/// No automatic repartitioning, drive wipes, or guessed /dev/sda paths.
pub fn kickstart(a: &FedoraInstall<'_>) -> Result<String, String> {
    let release = release_from_iso(a.iso_name)?;
    let root = guid(a.root_guid)?;
    let esp = guid(a.esp_guid)?;
    let staging = guid(a.staging_guid)?;
    if root == esp || root == staging || esp == staging || a.root_bytes < 25_000_000_000 {
        return Err("The EFI and Linux partitions must be separate and Linux must have enough room.".into());
    }
    let locale = safe_arg(a.locale, "locale")?;
    let keyboard = safe_arg(a.keyboard, "keyboard")?;
    let timezone = safe_arg(a.timezone, "time zone")?;
    let bytes = a.root_bytes;
    let swap_mib = if a.native { 0 } else { swap_mib(a.ram_bytes, bytes)? };
    let agent_hash = a.agent_sha256.to_ascii_lowercase();
    if agent_hash.len() != 64 || !agent_hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid Linux companion checksum".into());
    }
    let (marker, packages_extra) = if a.native { ("SIVIX-NATIVE", "zenity\n") } else { ("SIVIX-HYPERV-LAB", "") };
    let swap_block = if a.native { String::new() } else {
        let text = format!(r#"# The test installation is a plain, GUID-bound ext4 volume. Reserve
# persistent swap (Fedora's default zram alone cannot resume).
umask 077
[[ ! -e /sivix-hibernate.swap ]]
dd if=/dev/zero of=/sivix-hibernate.swap bs=1M count={swap_mib} status=none
chmod 0600 /sivix-hibernate.swap
mkswap /sivix-hibernate.swap
pagesize=$(getconf PAGESIZE)
offset=$(LC_ALL=C filefrag -v -b"$pagesize" /sivix-hibernate.swap | awk '$1 == "0:" {{split($4,a,"."); print a[1]; exit}}')
[[ "$offset" =~ ^[0-9]+$ && "$offset" != "0" ]]
rootdev=$(readlink -e /dev/disk/by-partuuid/{root})
rootuuid=$(blkid -s UUID -o value "$rootdev")
[[ "$rootuuid" =~ ^[0-9a-fA-F-]+$ ]]
printf '\n/sivix-hibernate.swap none swap defaults,pri=10 0 0\n' >> /etc/fstab
"#);
        text
    };
    let resume_block = if a.native {
        r#"# Windows may be hibernated: keep Fedora's file manager off its drives.
printf '%s\n' 'ENV{ID_FS_TYPE}=="ntfs", ENV{UDISKS_IGNORE}="1"' > /etc/udev/rules.d/90-sivix-ntfs.rules
# Windows stays the default. Fedora starts once, to confirm the install.
entries=$(efibootmgr -v)
win=$(printf '%s\n' "$entries" | grep -iF '{ESP}' | grep -iF 'bootmgfw.efi' | sed -n 's/^Boot\([0-9A-Fa-f]\{4\}\)\*.*/\1/p' | head -n1)
fed=$(printf '%s\n' "$entries" | grep -iF '{ESP}' | grep -iF 'fedora' | sed -n 's/^Boot\([0-9A-Fa-f]\{4\}\)\*.*/\1/p' | head -n1)
[[ -n "$win" && -n "$fed" ]]
rest=$(printf '%s\n' "$entries" | sed -n 's/^BootOrder: //p' | tr ',' '\n' | grep -vix "$win" | paste -sd, -)
efibootmgr -o "$win${rest:+,$rest}"
efibootmgr -n "$fed"
"#.replace("{ESP}", &esp)
    } else {
        let text = format!(r#"printf '%s\n' '[Sleep]' 'HibernateMode=' 'HibernateMode=reboot' > /etc/systemd/sleep.conf.d/90-sivix-lab.conf
printf '%s\n' 'add_dracutmodules+=" resume "' > /etc/dracut.conf.d/90-sivix-resume.conf
grubby --update-kernel=ALL --remove-args="resume resume_offset" --args="resume=UUID=$rootuuid resume_offset=$offset"
dracut --regenerate-all --force
"#);
        text
    };
    let launchers = if a.native {
        r#"cat > /usr/local/bin/sivix-desktop-switch <<'SIVIX_LAUNCH'
#!/bin/bash
set -u
zenity --question --title="Switch to Windows" --text="Fedora will close all programs and restart into Windows. Save your work first." || exit 0
if ! output=$(pkexec /usr/local/libexec/sivix-agent switch windows --shutdown 2>&1); then
    notify-send "Sivix OS" "$output"
    exit 1
fi
SIVIX_LAUNCH
chmod 0755 /usr/local/bin/sivix-desktop-switch
install -d -m 0755 /usr/local/share/applications
cat > /usr/local/share/applications/sivix-switch-windows.desktop <<'SIVIX_DESKTOP'
[Desktop Entry]
Type=Application
Name=Switch to Windows
Comment=Close Fedora and restart into Windows
Exec=/usr/local/bin/sivix-desktop-switch
Icon=computer
Terminal=false
Categories=System;
SIVIX_DESKTOP
"#.to_string()
    } else {
        r#"cat > /usr/local/bin/sivix-desktop-switch <<'SIVIX_LAUNCH'
#!/bin/bash
set -u
case "$#" in
  0) args=() ;;
  1) [[ "$1" == --shutdown ]] || exit 2; args=(--shutdown) ;;
  *) exit 2 ;;
esac
if ! output=$(pkexec /usr/local/libexec/sivix-agent switch windows "${args[@]}" 2>&1); then
    notify-send "Sivix OS" "$output"
    exit 1
fi
SIVIX_LAUNCH
chmod 0755 /usr/local/bin/sivix-desktop-switch
install -d -m 0755 /usr/local/share/applications
cat > /usr/local/share/applications/sivix-switch-windows.desktop <<'SIVIX_DESKTOP'
[Desktop Entry]
Type=Application
Name=Switch to Windows
Comment=Hibernate Fedora and boot Windows
Exec=/usr/local/bin/sivix-desktop-switch
Icon=computer
Terminal=false
Categories=System;
SIVIX_DESKTOP
cat > /usr/local/share/applications/sivix-shutdown-windows.desktop <<'SIVIX_DESKTOP'
[Desktop Entry]
Type=Application
Name=Shut down Fedora and switch to Windows
Comment=Close the Linux session and boot Windows
Exec=/usr/local/bin/sivix-desktop-switch --shutdown
Icon=system-shutdown
Terminal=false
Categories=System;
SIVIX_DESKTOP
"#.to_string()
    };
    // Use the project's signed package repositories; root is locked and the
    // user creates an account through the normal graphical setup.
    // Keep the confirmation screen on for the first VM validation.
    Ok(format!(r#"# Sivix OS - Fedora Workstation network installer (test candidate)
graphical
lang {locale}
keyboard {keyboard}
timezone {timezone} --utc
network --bootproto=dhcp --activate --hostname=sivix
url --url=https://download.fedoraproject.org/pub/fedora/linux/releases/{release}/Everything/x86_64/os/
rootpw --lock
firstboot --enable
%pre --erroronfail --log=/tmp/sivix-pre.log
#!/bin/bash
set -euo pipefail
udevadm settle
root=$(readlink -e /dev/disk/by-partuuid/{root})
esp=$(readlink -e /dev/disk/by-partuuid/{esp})
[[ -b "$root" && -b "$esp" && "$root" != "$esp" ]]
[[ "$(lsblk -dn -o TYPE "$root")" == "part" ]]
[[ "$(lsblk -dn -o TYPE "$esp")" == "part" ]]
[[ "$(lsblk -dn -o PARTUUID "$root" | tr A-F a-f)" == "{root}" ]]
[[ "$(lsblk -dn -o PARTUUID "$esp" | tr A-F a-f)" == "{esp}" ]]
[[ "$(lsblk -dn -o PARTTYPE "$esp" | tr A-F a-f)" == "c12a7328-f81f-11d2-ba4b-00a0c93ec93b" ]]
[[ "$(blkid -s TYPE -o value "$esp")" == "vfat" ]]
actual=$(blockdev --getsize64 "$root")
(( actual >= {bytes} - 2097152 && actual <= {bytes} + 2097152 ))
[[ -z "$(lsblk -dn -o MOUNTPOINTS "$root")" ]]
[[ -z "$(blkid -s TYPE -o value "$root" || true)" ]]
esp_disk=$(lsblk -dn -o PKNAME "$esp")
[[ -n "$esp_disk" && -b "/dev/$esp_disk" ]]
printf 'part / --onpart=%s --fstype=ext4\n' "${{root##*/}}" > /tmp/sivix-storage.ks
printf 'part /boot/efi --onpart=%s --fstype=efi --noformat\n' "${{esp##*/}}" >> /tmp/sivix-storage.ks
printf 'bootloader --boot-drive=%s\n' "$esp_disk" >> /tmp/sivix-storage.ks
%end
%include /tmp/sivix-storage.ks
%packages
@^workstation-product-environment
gnome-initial-setup
efibootmgr
e2fsprogs
grubby
dracut
polkit
libnotify
{packages_extra}%end
%post --erroronfail --log=/root/sivix-post.log
#!/bin/bash
set -euo pipefail
install -d -m 0755 /usr/local/libexec /var/lib/sivix /etc/systemd/system/multi-user.target.wants /etc/systemd/sleep.conf.d /etc/dracut.conf.d /etc/sivix
{swap_block}# Keep the shared EFI filesystem read-only while Windows is hibernated.
# A bootloader update requires a deliberate lab maintenance session.
awk 'BEGIN {{OFS="\t"}} $2 == "/boot/efi" {{if ($4 !~ /(^|,)ro(,|$)/) $4=$4 ",ro"}} {{print}}' /etc/fstab > /etc/fstab.sivix
cat /etc/fstab.sivix > /etc/fstab
rm /etc/fstab.sivix
{resume_block}printf '%s\n' '{esp}' > /etc/sivix/install-esp
printf '%s\n' '{marker}' > /etc/sivix/lab
chmod 0644 /etc/sivix/install-esp /etc/sivix/lab
umask 022
cat > /usr/local/libexec/sivix-firstboot-receipt <<'SIVIX_SCRIPT'
#!/bin/bash
set -euo pipefail
[[ ! -e /var/lib/sivix/firstboot-receipt.done ]] || exit 0
root=$(readlink -e "$(findmnt -n -o SOURCE /)")
esp=$(readlink -e "$(findmnt -n -o SOURCE /boot/efi)")
stage=$(readlink -e /dev/disk/by-partuuid/{staging})
[[ "$(lsblk -dn -o PARTUUID "$root" | tr A-F a-f)" == "{root}" ]]
[[ "$(lsblk -dn -o PARTUUID "$esp" | tr A-F a-f)" == "{esp}" ]]
[[ -f /boot/efi/EFI/fedora/shimx64.efi ]]
[[ -b "$stage" && "$stage" != "$root" && "$stage" != "$esp" ]]
[[ "$(blkid -s TYPE -o value "$stage")" == "vfat" ]]
[[ "$(blkid -s LABEL -o value "$stage")" == "SIVIXINST" ]]
! findmnt -rn -S "$stage" >/dev/null
mountpoint=$(mktemp -d /run/sivix-proof.XXXXXX)
cleanup() {{
    if mountpoint -q "$mountpoint"; then umount "$mountpoint"; fi
    rmdir "$mountpoint"
}}
trap cleanup EXIT
mount -t vfat -o rw,nodev,nosuid,noexec "$stage" "$mountpoint"
# Verify the bundled companion before installing it.
printf '%s  %s\n' '{agent_hash}' "$mountpoint/sivix-agent" | sha256sum -c -
install -m 0755 "$mountpoint/sivix-agent" /usr/local/libexec/sivix-agent
{launchers}if command -v restorecon >/dev/null; then
    restorecon /usr/local/libexec/sivix-agent /usr/local/bin/sivix-desktop-switch /usr/local/share/applications/sivix-*.desktop
fi
printf '%s\n' 'sivix-fedora-firstboot-v1' '{root}' '{esp}' '{staging}' > "$mountpoint/sivix-firstboot.new"
mv -f "$mountpoint/sivix-firstboot.new" "$mountpoint/sivix-firstboot.txt"
sync -f "$mountpoint"
umount "$mountpoint"
rmdir "$mountpoint"
trap - EXIT
touch /var/lib/sivix/firstboot-receipt.done
SIVIX_SCRIPT
chmod 0755 /usr/local/libexec/sivix-firstboot-receipt
cat > /etc/systemd/system/sivix-firstboot-receipt.service <<'SIVIX_UNIT'
[Unit]
Description=Confirm the first boot of the Sivix Fedora installation
After=local-fs.target
ConditionPathExists=!/var/lib/sivix/firstboot-receipt.done
[Service]
Type=oneshot
ExecStart=/usr/local/libexec/sivix-firstboot-receipt
[Install]
WantedBy=multi-user.target
SIVIX_UNIT
ln -sfn /etc/systemd/system/sivix-firstboot-receipt.service /etc/systemd/system/multi-user.target.wants/sivix-firstboot-receipt.service
if command -v restorecon >/dev/null; then restorecon /usr/local/libexec/sivix-firstboot-receipt /etc/systemd/system/sivix-firstboot-receipt.service; fi
%end
# The installer remains at its completion screen in this test candidate.
"#))
}

/// A new, single-purpose GRUB menu based on the loader commands actually used
/// by the verified source image, with the staged FAT32 label and Kickstart path.
/// Refuse unfamiliar templates instead of guessing how they work.
pub fn grub(original: &str) -> Result<String, String> {
    let lines = original.lines().map(str::trim_start).collect::<Vec<_>>();
    let pair = [("linuxefi", "initrdefi"), ("linux", "initrd")].into_iter().find(|(kernel, initrd)| {
        lines.iter().any(|s| s.starts_with(&format!("{kernel} /images/pxeboot/vmlinuz ")))
            && lines.iter().any(|s| s.starts_with(&format!("{initrd} /images/pxeboot/initrd.img")))
    }).ok_or("The Fedora EFI boot configuration does not use the expected kernel and initrd paths.")?;
    let (linux, initrd) = pair;
    Ok(format!(r#"set default=0
set timeout=0
search --no-floppy --label SIVIXINST --set=root
menuentry "Sivix OS - Fedora installation" {{
    {linux} /images/pxeboot/vmlinuz inst.stage2=hd:LABEL=SIVIXINST inst.ks=hd:LABEL=SIVIXINST:/sivix.ks inst.ksstrict inst.pauseatsummary
    {initrd} /images/pxeboot/initrd.img
}}
"#))
}

#[cfg(test)]
mod tests {
    use super::*;
    const ROOT: &str = "11111111-1111-1111-1111-111111111111";
    const ESP: &str = "22222222-2222-2222-2222-222222222222";
    const STAGE: &str = "33333333-3333-3333-3333-333333333333";
    const ISO: &str = "Fedora-Everything-netinst-x86_64-45-1.6.iso";
    fn input() -> FedoraInstall<'static> {
        FedoraInstall { iso_name: ISO, root_guid: ROOT, esp_guid: ESP, staging_guid: STAGE, root_bytes: 100_000_000_000, native: false, ram_bytes: 8 * 1024 * 1024 * 1024, agent_sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", locale: "en_US.UTF-8", keyboard: "us", timezone: "America/New_York" }
    }
    #[test] fn only_matching_network_media_is_accepted() {
        assert_eq!(release_from_iso(ISO), Ok(45));
        assert!(release_from_iso("Fedora-Workstation-Live-45.iso").is_err());
        assert!(release_from_iso("Fedora-Everything-netinst-x86_64-45-1.6.iso.manifest").is_err());
    }
    #[test] fn generated_storage_is_bound_to_two_guids() {
        let ks = kickstart(&input()).unwrap();
        assert!(ks.contains(ROOT) && ks.contains(ESP));
        assert!(ks.contains("part /boot/efi") && ks.contains("--noformat"));
        assert!(ks.contains("@^workstation-product-environment"));
        assert!(ks.contains("/releases/45/Everything/x86_64/os/"));
        for dangerous in ["clearpart", "autopart", "zerombr", "/dev/sda", "rootpw plaintext"] {
            assert!(!ks.contains(dangerous));
        }
    }
    #[test] fn first_boot_evidence_is_bound_to_three_partitions() {
        let ks = kickstart(&input()).unwrap();
        assert!(ks.contains(STAGE));
        assert!(ks.contains("sivix-fedora-firstboot-v1"));
        assert!(ks.contains("sivix-firstboot-receipt.service"));
        assert!(ks.contains("findmnt -n -o SOURCE /"));
        let mut a = input(); a.staging_guid = ROOT;
        assert!(kickstart(&a).is_err());
    }
    #[test] fn persistent_swap_and_agent_are_generated() {
        let ks = kickstart(&input()).unwrap();
        assert!(ks.contains("count=9216"));
        assert!(ks.contains("resume_offset=$offset"));
        assert!(ks.contains("HibernateMode=reboot"));
        assert!(ks.contains("sha256sum -c -"));
        assert!(ks.contains("pkexec /usr/local/libexec/sivix-agent switch windows"));
        assert!(swap_mib(8 * 1024 * 1024 * 1024, 30_000_000_000).is_err());
        assert!(swap_mib(0, 100_000_000_000).is_err());
        let mut a = input(); a.agent_sha256 = "bad";
        assert!(kickstart(&a).is_err());
    }
    #[test] fn physical_pc_variant_keeps_windows_first_and_never_hibernates() {
        let mut a = input(); a.native = true; a.ram_bytes = 0;
        let ks = kickstart(&a).unwrap();
        assert!(ks.contains("SIVIX-NATIVE") && !ks.contains("SIVIX-HYPERV-LAB"));
        assert!(!ks.contains("resume_offset") && !ks.contains("HibernateMode") && !ks.contains("swapfile"));
        assert!(ks.contains("switch windows --shutdown") && ks.contains("efibootmgr -n \"$fed\""));
        assert!(ks.contains("UDISKS_IGNORE") && ks.contains("zenity"));
    }
    #[test] fn duplicate_guid_or_injected_option_is_refused() {
        let mut a = input(); a.esp_guid = ROOT;
        assert!(kickstart(&a).is_err());
        let mut a = input(); a.keyboard = "us\nclearpart --all";
        assert!(kickstart(&a).is_err());
        let mut a = input(); a.root_bytes = 1;
        assert!(kickstart(&a).is_err());
    }
    #[test] fn old_and_new_grub_commands_keep_their_pair() {
        for kernel in ["linux", "linuxefi"] {
            let ramdisk = if kernel == "linux" { "initrd" } else { "initrdefi" };
            let original = format!("  {kernel} /images/pxeboot/vmlinuz inst.stage2=hd:LABEL=F45\n  {ramdisk} /images/pxeboot/initrd.img");
            let config = grub(&original).unwrap();
            assert!(config.contains(&format!("{kernel} /images/pxeboot/vmlinuz")));
            assert!(config.contains(&format!("{ramdisk} /images/pxeboot/initrd.img")));
            assert_eq!(config.matches("menuentry").count(), 1);
            assert!(config.contains("inst.ks=hd:LABEL=SIVIXINST:/sivix.ks"));
            assert!(config.contains("inst.pauseatsummary"));
        }
    }
    #[test] fn unknown_boot_layout_is_refused() {
        assert!(grub("linux /other/vmlinuz\ninitrd /other/initrd").is_err());
    }

    // Parse the actual generated shell script on the Linux CI runner without
    // executing the device inspection or running an installer.
    #[cfg(unix)]
    #[test] fn generated_pre_script_has_valid_bash_syntax() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        for native in [false, true] {
        let mut a = input(); a.native = native;
        let ks = kickstart(&a).unwrap();
        let script = ks.split_once("\n#!/bin/bash\n").unwrap().1.split_once("\n%end\n").unwrap().0;
        let post = ks.split_once("%post ").unwrap().1.split_once("\n%end").unwrap().0;
        let post = post.split_once("\n").unwrap().1;
        let firstboot = post.split_once("<<'SIVIX_SCRIPT'\n").unwrap().1.split_once("\nSIVIX_SCRIPT").unwrap().0;
        for script in [script, post, firstboot] {
            let mut bash = Command::new("bash").args(["-n", "-s"])
                .stdin(Stdio::piped()).spawn().unwrap();
            bash.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
            assert!(bash.wait().unwrap().success());
        }
        }
    }
}

