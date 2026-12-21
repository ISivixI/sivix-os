//! Writing the installer onto its own small partition.
//!
//! The image is mounted with Windows' own `Mount-DiskImage` and copied onto a FAT32
//! partition, with the distro's answer file beside it. The firmware is then pointed at the
//! loader in that copy, so the installer starts on the next boot with no USB stick and no
//! boot menu.
//!
//! FAT32 can't hold a file over 4 GB. Some images have one, and rather than fail half way
//! through a copy this checks first and says so.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use std::os::windows::process::CommandExt;

use sivix_core::log;

use crate::answers::{self, Answers};
use crate::catalog::Distro;
use crate::fedora_netinstall;
use crate::fetch;
use crate::install_safety;

const NO_WINDOW: u32 = 0x0800_0000;

fn powershell(script: &str) -> Result<String, String> {
    log::line(&format!("dualboot stage: {script}"));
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
        Err(text.trim().to_string())
    }
}

/// Mounts an image and gives back the drive letter it appeared as.
fn mount(iso: &Path) -> Result<String, String> {
    let letter = powershell(&format!(
        "$i = Mount-DiskImage -ImagePath '{}' -PassThru -ErrorAction Stop; \
         Start-Sleep -Milliseconds 500; \
         ($i | Get-Volume).DriveLetter",
        iso.to_string_lossy().replace('\'', "''")
    ))?;
    let letter = letter.trim().to_string();
    if install_safety::normalize_drive(&letter).is_err() {
        let _ = unmount(iso);
        return Err("the image mounted but Windows gave it no drive letter".into());
    }
    Ok(letter)
}

fn unmount(iso: &Path) -> Result<(), String> {
    powershell(&format!(
        "Dismount-DiskImage -ImagePath '{}' -ErrorAction SilentlyContinue | Out-Null",
        iso.to_string_lossy().replace('\'', "''")
    ))
    .map(drop)
}

/// The largest file in the mounted image, so a copy that can't fit is refused before it
/// starts rather than half way through.
fn inspect_root(root: &str) -> Result<(), String> {
    let text = powershell(&format!(
        "$files = @(Get-ChildItem -LiteralPath '{root}:\\' -Recurse -Force -File -ErrorAction Stop); \
         $f = $files | Sort-Object Length -Descending | Select-Object -First 1; \
         $sum = ($files | Measure-Object Length -Sum).Sum; \
         $loader = Test-Path -LiteralPath '{root}:\\EFI\\BOOT\\BOOTX64.EFI' -PathType Leaf; \
         if ($f) {{ \"$($f.Length)|$sum|$loader|$($f.Name)\" }} else {{ '0|0|False|' }}"
    ))?;
    let mut fields = text.trim().splitn(4, '|');
    let largest = fields.next().and_then(|v| v.parse().ok()).ok_or("Could not inspect the ISO's largest file.")?;
    let total = fields.next().and_then(|v| v.parse().ok()).ok_or("Could not measure the ISO contents.")?;
    let has_loader = fields.next().is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let name = fields.next().unwrap_or("ISO file");
    install_safety::check_image(name, largest, total, crate::space::INSTALLER_BYTES, has_loader)
}

/// The Linux companion that ships beside SivixOS.exe in the lab build. Fedora's first
/// boot installs it from the installer partition after checking its SHA-256.
pub const AGENT_FILE: &str = "sivix-agent";

fn companion() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Couldn't locate SivixOS.exe: {e}"))?;
    let path = exe.with_file_name(AGENT_FILE);
    let mut magic = [0u8; 4];
    std::fs::File::open(&path)
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut magic))
        .map_err(|_| format!("Keep the {AGENT_FILE} file in the same folder as SivixOS.exe."))?;
    if magic != *b"\x7fELF" {
        return Err(format!("{AGENT_FILE} is not a Linux program."));
    }
    Ok(path)
}

/// Test the verified image *before* any volume is resized. A mount is read-only.
pub fn inspect(distro: &Distro, iso: &Path) -> Result<(), String> {
    let letter = mount(iso)?;
    let result = (|| {
        inspect_root(&letter)?;
        if distro.id == "fedora" {
            inspect_fedora(&letter, iso)?;
            companion()?;
        }
        Ok(())
    })();
    let cleanup = unmount(iso);
    result.and(cleanup)
}

/// Test the actual boot files rather than assuming a future image has the
/// same directory layout as the last one.
fn inspect_fedora(letter: &str, iso: &Path) -> Result<String, String> {
    let name = iso.file_name().and_then(|n| n.to_str()).ok_or("Invalid Fedora ISO filename.")?;
    fedora_netinstall::release_from_iso(name)?;
    let root = PathBuf::from(format!("{letter}:\\"));
    for name in ["images/pxeboot/vmlinuz", "images/pxeboot/initrd.img", "images/install.img"] {
        if !root.join(name).is_file() {
            return Err(format!("The Fedora image is missing {name}."));
        }
    }
    let original = std::fs::read_to_string(root.join("EFI/BOOT/grub.cfg"))
        .map_err(|e| format!("Couldn't read Fedora's EFI boot configuration: {e}"))?;
    fedora_netinstall::grub(&original)
}

/// What a staging run has to be told. The partition is named by its drive letter, because
/// that is what the copy needs; it is given one only for as long as the install runs.
pub struct Target {
    /// The installer partition's drive letter, without a colon.
    pub letter: String,
    /// The GPT id of that partition, so a firmware entry can point at it.
    pub guid: String,
}

/// The loader a distro's image boots from, inside the image. All of them put a signed
/// loader here; a distro that doesn't would need its own entry in the catalog.
pub const LOADER: &str = r"\EFI\BOOT\BOOTX64.EFI";

/// Copies the image onto the installer partition and writes the answer file beside it.
/// Returns the loader path to point the firmware at.
pub fn stage(
    distro: &Distro,
    iso: &Path,
    target: &Target,
    answers: &Answers,
    linux_bytes: u64,
) -> Result<String, String> {
    let letter = mount(iso)?;
    let result = (|| {
        inspect_root(&letter)?;
        let fedora = if distro.id == "fedora" {
            let config = inspect_fedora(&letter, iso)?;
            let root_guid = answers.target.strip_prefix("/dev/disk/by-partuuid/").ok_or("No verified Linux partition GUID.")?;
            let esp_guid = answers.esp.strip_prefix("/dev/disk/by-partuuid/").ok_or("No verified EFI partition GUID.")?;
            let iso_name = iso.file_name().and_then(|n| n.to_str()).ok_or("Invalid Fedora ISO filename.")?;
            let agent = companion()?;
            let agent_sha256 = fetch::file_hash(&agent)?;
            let settings = fedora_netinstall::FedoraInstall {
                iso_name, root_guid, esp_guid, staging_guid: &target.guid, root_bytes: linux_bytes,
                native: cfg!(feature = "native-real"), ram_bytes: answers.ram_bytes, agent_sha256: &agent_sha256,
                locale: &answers.locale, keyboard: &answers.keyboard, timezone: &answers.timezone,
            };
            Some((config, fedora_netinstall::kickstart(&settings)?, agent))
        } else {
            None
        };
        powershell(&format!(
            "Copy-Item -Path '{letter}:\\*' -Destination '{to}:\\' -Recurse -Force -ErrorAction Stop",
            to = target.letter
        ))?;
        if let Some((config, kickstart, agent)) = fedora {
            let dest = PathBuf::from(format!("{}:\\", target.letter));
            install_safety::write_over(&dest.join("EFI/BOOT/grub.cfg"), &config)
                .map_err(|e| format!("Couldn't write Fedora's boot configuration: {e}"))?;
            install_safety::write_over(&dest.join("sivix.ks"), &kickstart)
                .map_err(|e| format!("Couldn't write Fedora's Kickstart: {e}"))?;
            std::fs::copy(&agent, dest.join(AGENT_FILE))
                .map_err(|e| format!("Couldn't copy the Linux companion: {e}"))?;
        } else if let Some((file, text)) = answers::build(distro, answers) {
            let path = PathBuf::from(format!("{}:\\{file}", target.letter));
            install_safety::write_over(&path, &text)
                .map_err(|e| format!("couldn't write {}: {e}", path.display()))?;
            log::line(&format!("dualboot stage: wrote {}", path.display()));
        }
        Ok(LOADER.to_string())
    })();
    // The image is always unmounted, whether the copy worked or not.
    let _ = unmount(iso);
    result
}

