//! The answer file that makes each distro install itself.
//!
//! One shape of settings in, one distro's own format out. Pure text, so the rules that
//! matter — the right target device, a swap file big enough to hibernate into, and no
//! other disk ever named — are testable without installing anything.
//!
//! The account is the one thing Sivix does not fill in. Every distro's unattended format
//! wants a *hashed* password, and the only ways to produce one here are to ship a default
//! (which would be the same on every machine) or to implement a password hash from
//! scratch. So the account step is left to the distro's own installer and everything else
//! is answered. That is one screen at the end of an otherwise hands-free install.

use crate::catalog::{Distro, Unattended};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answers {
    /// The partition the distro installs onto, e.g. `/dev/nvme0n1p5`.
    pub target: String,
    /// The EFI system partition to put the loader on, e.g. `/dev/nvme0n1p1`.
    pub esp: String,
    pub hostname: String,
    /// IETF tag, e.g. `en_US.UTF-8`.
    pub locale: String,
    pub keyboard: String,
    /// Olson name, e.g. `America/New_York`.
    pub timezone: String,
    /// How much memory the machine has, in bytes: the swap must be at least this for
    /// hibernation to have anywhere to go.
    pub ram_bytes: u64,
    /// Install the proprietary NVIDIA driver.
    pub nvidia: bool,
}

impl Answers {
    /// Swap has to hold everything in memory, plus a little, or a hibernate can fail with
    /// the machine full.
    pub fn swap_bytes(&self) -> u64 {
        self.ram_bytes + self.ram_bytes / 10
    }

    pub fn swap_mib(&self) -> u64 {
        self.swap_bytes() / (1024 * 1024)
    }
}

/// The number at the end of a partition path: 5 for both `/dev/sda5` and
/// `/dev/nvme0n1p5`. Some formats want the number rather than the path.
pub fn partition_number(path: &str) -> Option<u32> {
    let digits: String = path
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().ok()
}

/// The commands that make hibernation work on the installed system. The same list for
/// every distro, because it is the kernel's own requirements, not the distro's.
fn hibernation_setup(a: &Answers) -> Vec<String> {
    let mib = a.swap_mib();
    let mut cmds = vec![
        format!("fallocate -l {mib}M /swapfile || dd if=/dev/zero of=/swapfile bs=1M count={mib}"),
        "chmod 600 /swapfile".into(),
        "mkswap /swapfile".into(),
        "grep -q '^/swapfile' /etc/fstab || echo '/swapfile none swap sw 0 0' >> /etc/fstab".into(),
        // resume= needs the device the swap file lives on, and resume_offset= the first
        // block of the file within it.
        "RESUME_UUID=$(findmnt -no UUID -T /swapfile)".into(),
        "RESUME_OFFSET=$(filefrag -v /swapfile | awk 'NR==4 {gsub(/\\.\\./, \"\", $4); print $4}')".into(),
        "echo \"GRUB_CMDLINE_LINUX_DEFAULT=\\\"quiet splash resume=UUID=$RESUME_UUID resume_offset=$RESUME_OFFSET\\\"\" > /etc/default/grub.d/99-sivix-resume.cfg".into(),
    ];
    if a.nvidia {
        // Without this the GPU's memory is not saved, and the desktop comes back corrupted.
        cmds.push(
            "echo 'options nvidia NVreg_PreserveVideoMemoryAllocations=1 NVreg_TemporaryFilePath=/var/tmp' > /etc/modprobe.d/99-sivix-nvidia.conf"
                .into(),
        );
        cmds.push(
            "systemctl enable nvidia-suspend.service nvidia-hibernate.service nvidia-resume.service"
                .into(),
        );
    }
    cmds
}

/// Mount the shared exFAT partition read/write, and Windows read-only. Windows is
/// hibernated while Linux runs, so writing to it would corrupt it; there is no option
/// anywhere to make that mount writable.
fn mount_setup() -> Vec<String> {
    vec![
        "mkdir -p /mnt/shared /mnt/windows".into(),
        "echo 'LABEL=Shared /mnt/shared exfat defaults,uid=1000,gid=1000,nofail 0 0' >> /etc/fstab".into(),
        "echo '# Windows is hibernated while Linux runs: read-only, always.' >> /etc/fstab".into(),
        "blkid -t TYPE=ntfs -o device | head -1 | xargs -r -I{} echo '{} /mnt/windows ntfs3 ro,nofail 0 0' >> /etc/fstab".into(),
    ]
}

fn late_commands(a: &Answers) -> Vec<String> {
    let mut all = hibernation_setup(a);
    all.extend(mount_setup());
    all.push("update-grub || grub2-mkconfig -o /boot/grub2/grub.cfg || true".into());
    all
}

fn ubuntu(a: &Answers) -> String {
    let late = late_commands(a)
        .into_iter()
        .map(|c| format!("    - curtin in-target --target=/target -- bash -c \"{}\"", c.replace('"', "\\\"")))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "#cloud-config\n\
         autoinstall:\n\
         \x20 version: 1\n\
         \x20 # The account is the one question left to the installer: see answers.rs.\n\
         \x20 interactive-sections:\n\
         \x20   - identity\n\
         \x20 locale: {locale}\n\
         \x20 keyboard:\n\
         \x20   layout: {keyboard}\n\
         \x20 timezone: {timezone}\n\
         \x20 storage:\n\
         \x20   config:\n\
         \x20     - type: partition\n\
         \x20       id: sivix-target\n\
         \x20       path: {target}\n\
         \x20       preserve: true\n\
         \x20     - type: format\n\
         \x20       id: sivix-root\n\
         \x20       volume: sivix-target\n\
         \x20       fstype: ext4\n\
         \x20     - type: mount\n\
         \x20       device: sivix-root\n\
         \x20       path: /\n\
         \x20     - type: partition\n\
         \x20       id: sivix-esp\n\
         \x20       path: {esp}\n\
         \x20       preserve: true\n\
         \x20       grub_device: true\n\
         \x20 packages:\n\
         {packages}\
         \x20 late-commands:\n\
         {late}\n",
        locale = a.locale,
        keyboard = a.keyboard,
        timezone = a.timezone,
        target = a.target,
        esp = a.esp,
        packages = if a.nvidia {
            "   - ubuntu-drivers-common\n   - nvidia-driver-570\n"
        } else {
            "   - linux-generic\n"
        },
        late = late,
    )
}

fn kickstart(a: &Answers) -> String {
    let post = late_commands(a).join("\n");
    format!(
        "# Sivix OS — Fedora kickstart\n\
         lang {locale}\n\
         keyboard {keyboard}\n\
         timezone {timezone} --utc\n\
         network --hostname={hostname}\n\
         # Only the partition Sivix made is touched; the rest of the disk is left alone.\n\
         part / --onpart={target} --fstype=ext4\n\
         part /boot/efi --onpart={esp} --fstype=efi --noformat\n\
         bootloader --location=mbr --boot-drive=none\n\
         # The account is asked for on first boot.\n\
         firstboot --enable\n\
         %post --log=/root/sivix.log\n\
         {post}\n\
         %end\n",
        locale = a.locale,
        keyboard = a.keyboard,
        timezone = a.timezone,
        hostname = a.hostname,
        target = a.target,
        esp = a.esp,
    )
}

fn preseed(a: &Answers) -> String {
    let late = late_commands(a)
        .into_iter()
        .map(|c| format!("in-target bash -c \"{}\";", c.replace('"', "\\\"")))
        .collect::<Vec<_>>()
        .join(" \\\n    ");
    format!(
        "# Sivix OS — Debian preseed\n\
         d-i debian-installer/locale string {locale}\n\
         d-i keyboard-configuration/xkb-keymap select {keyboard}\n\
         d-i time/zone string {timezone}\n\
         d-i netcfg/get_hostname string {hostname}\n\
         # Only Sivix's own partition is used; nothing else on the disk is touched.\n\
         d-i partman-auto/method string regular\n\
         d-i partman/early_command string debconf-set partman-auto/disk {target}\n\
         d-i grub-installer/bootdev string {esp}\n\
         d-i preseed/late_command string \\\n    {late}\n",
        locale = a.locale,
        keyboard = a.keyboard,
        timezone = a.timezone,
        hostname = a.hostname,
        target = a.target,
        esp = a.esp,
    )
}

fn archinstall(a: &Answers) -> String {
    let cmds: Vec<String> = late_commands(a);
    let json = serde_json::json!({
        "config_version": "2.8.0",
        "archinstall-language": "English",
        "bootloader": "Grub",
        "hostname": a.hostname,
        "kernels": ["linux"],
        "sys-language": a.locale,
        "keyboard-layout": a.keyboard,
        "timezone": a.timezone,
        "profile_config": { "profile": { "main": "Desktop", "details": ["Gnome"] } },
        "packages": if a.nvidia { vec!["nvidia", "nvidia-utils"] } else { vec!["mesa"] },
        "disk_config": {
            "config_type": "manual_partitioning",
            "device_modifications": [{
                "partitions": [
                    { "status": "existing", "mountpoint": "/", "dev_path": a.target, "fs_type": "ext4", "flags": [] },
                    { "status": "existing", "mountpoint": "/boot", "dev_path": a.esp, "fs_type": "fat32", "flags": ["boot", "esp"] }
                ]
            }]
        },
        "custom-commands": cmds,
    });
    serde_json::to_string_pretty(&json).unwrap_or_default()
}

fn autoyast(a: &Answers) -> String {
    let scripts = late_commands(a).join("\n");
    format!(
        "<?xml version=\"1.0\"?>\n\
         <!-- Sivix OS — openSUSE AutoYaST -->\n\
         <profile xmlns=\"http://www.suse.com/1.0/yast2ns\">\n\
         \x20 <language><language>{locale}</language></language>\n\
         \x20 <keyboard><keymap>{keyboard}</keymap></keyboard>\n\
         \x20 <timezone><timezone>{timezone}</timezone></timezone>\n\
         \x20 <networking><dns><hostname>{hostname}</hostname></dns></networking>\n\
         \x20 <partitioning config:type=\"list\">\n\
         \x20   <drive>\n\
         \x20     <device>{disk}</device>\n\
         \x20     <use>{number}</use>\n\
         \x20     <partitions config:type=\"list\">\n\
         \x20       <partition><create config:type=\"boolean\">false</create><format config:type=\"boolean\">true</format><mount>/</mount><partition_nr config:type=\"integer\">{number}</partition_nr><filesystem config:type=\"symbol\">ext4</filesystem></partition>\n\
         \x20     </partitions>\n\
         \x20   </drive>\n\
         \x20 </partitioning>\n\
         \x20 <scripts><chroot-scripts config:type=\"list\"><script>\n\
         \x20   <source><![CDATA[\n{scripts}\n]]></source>\n\
         \x20 </script></chroot-scripts></scripts>\n\
         </profile>\n",
        locale = a.locale,
        keyboard = a.keyboard,
        timezone = a.timezone,
        hostname = a.hostname,
        disk = a.target.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end_matches('p'),
        number = partition_number(&a.target).unwrap_or(0),
    )
}

/// The answer file for a distro, and the name it has to be saved under. `None` for the
/// distros that have no unattended method.
pub fn build(distro: &Distro, a: &Answers) -> Option<(&'static str, String)> {
    let name = distro.unattended.answer_file()?;
    let text = match distro.unattended {
        Unattended::Autoinstall => ubuntu(a),
        Unattended::Kickstart => kickstart(a),
        Unattended::Preseed => preseed(a),
        Unattended::ArchInstall => archinstall(a),
        Unattended::AutoYast => autoyast(a),
        Unattended::ImageDeploy | Unattended::Manual => return None,
    };
    Some((name, text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog;

    fn answers() -> Answers {
        Answers {
            target: "/dev/nvme0n1p5".into(),
            esp: "/dev/nvme0n1p1".into(),
            hostname: "sivix".into(),
            locale: "en_US.UTF-8".into(),
            keyboard: "us".into(),
            timezone: "America/New_York".into(),
            ram_bytes: 32 * 1024 * 1024 * 1024,
            nvidia: true,
        }
    }

    #[test]
    fn swap_can_hold_everything_in_memory() {
        let a = answers();
        assert!(a.swap_bytes() >= a.ram_bytes);
        assert_eq!(a.swap_mib(), 36044);
    }

    #[test]
    fn every_unattended_distro_produces_a_file() {
        for d in catalog::DISTROS {
            let made = build(d, &answers());
            let expected = d.unattended.answer_file().is_some();
            assert_eq!(made.is_some(), expected, "{}", d.id);
            if let Some((name, text)) = made {
                assert_eq!(Some(name), d.unattended.answer_file());
                assert!(text.len() > 200, "{}'s answer file is suspiciously short", d.id);
            }
        }
    }

    #[test]
    fn the_target_partition_is_named_and_no_other_disk_is() {
        for d in catalog::DISTROS {
            let Some((_, text)) = build(d, &answers()) else { continue };
            // Either the whole path, or the disk plus the partition number, which is the
            // only form AutoYaST takes.
            let by_path = text.contains("/dev/nvme0n1p5");
            let by_number = text.contains("/dev/nvme0n1")
                && text.contains("<partition_nr config:type=\"integer\">5</partition_nr>");
            assert!(by_path || by_number, "{} doesn't name the target partition", d.id);
            for dangerous in ["/dev/sda", "/dev/nvme0n1 ", "clearpart", "--all", "wipefs"] {
                assert!(
                    !text.contains(dangerous),
                    "{}'s answer file mentions {dangerous}",
                    d.id
                );
            }
        }
    }

    #[test]
    fn a_partition_number_is_read_from_either_naming_scheme() {
        assert_eq!(partition_number("/dev/nvme0n1p5"), Some(5));
        assert_eq!(partition_number("/dev/sda5"), Some(5));
        assert_eq!(partition_number("/dev/sda"), None);
    }

    #[test]
    fn hibernation_is_set_up_everywhere() {
        for d in catalog::DISTROS {
            let Some((_, text)) = build(d, &answers()) else { continue };
            assert!(text.contains("swapfile"), "{} makes no swap", d.id);
            assert!(text.contains("resume"), "{} sets no resume device", d.id);
        }
    }

    #[test]
    fn windows_is_only_ever_mounted_read_only() {
        for d in catalog::DISTROS {
            let Some((_, text)) = build(d, &answers()) else { continue };
            if text.contains("/mnt/windows") {
                assert!(text.contains("ntfs3 ro,"), "{} mounts Windows writable", d.id);
                assert!(!text.contains("ntfs3 rw"), "{} mounts Windows writable", d.id);
            }
        }
    }

    #[test]
    fn the_nvidia_driver_preserves_video_memory() {
        let (_, text) = build(catalog::find("ubuntu").unwrap(), &answers()).unwrap();
        assert!(text.contains("NVreg_PreserveVideoMemoryAllocations=1"));
        // And none of that appears when the machine has no NVIDIA card.
        let plain = Answers { nvidia: false, ..answers() };
        let (_, text) = build(catalog::find("ubuntu").unwrap(), &plain).unwrap();
        assert!(!text.contains("NVreg"));
    }

    #[test]
    fn no_password_is_ever_written_into_an_answer_file() {
        for d in catalog::DISTROS {
            let Some((_, text)) = build(d, &answers()) else { continue };
            let lower = text.to_ascii_lowercase();
            for word in ["password", "passwd", "crypted", "pwhash"] {
                assert!(!lower.contains(word), "{} writes a {word} down", d.id);
            }
        }
    }

    #[test]
    fn arch_config_is_valid_json() {
        let (name, text) = build(catalog::find("arch").unwrap(), &answers()).unwrap();
        assert_eq!(name, "sivix-archinstall.json");
        let v: serde_json::Value = serde_json::from_str(&text).expect("valid json");
        assert_eq!(v["hostname"], "sivix");
        assert_eq!(v["disk_config"]["config_type"], "manual_partitioning");
    }
}
