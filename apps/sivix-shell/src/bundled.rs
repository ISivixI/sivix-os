//! The Mirage build that ships inside SivixOS.exe. Setup and startup unpack it to
//! `%LOCALAPPDATA%\SivixOS\mirage\mirage.exe` when it isn't already there, so one file
//! is all anyone has to download. Nothing is ever launched unless its SHA-256 equals the
//! hash pinned at build time (see `sivix_platform::mirage::launch`).

use sivix_core::log;
use sivix_platform::hash;

#[cfg(sivix_embed_mirage)]
static MIRAGE_EXE: &[u8] = include_bytes!("../../../dist/mirage.exe");
#[cfg(not(sivix_embed_mirage))]
static MIRAGE_EXE: &[u8] = &[];

#[cfg(sivix_embed_files)]
static FILES_EXE: &[u8] = include_bytes!("../../../dist/SivixFiles.exe");
#[cfg(not(sivix_embed_files))]
static FILES_EXE: &[u8] = &[];

#[cfg(sivix_embed_settings)]
static SETTINGS_EXE: &[u8] = include_bytes!("../../../dist/SivixSettings.exe");
#[cfg(not(sivix_embed_settings))]
static SETTINGS_EXE: &[u8] = &[];

/// Unpacks one of the apps that ship inside SivixOS.exe, replacing an older copy.
/// Returns true if a copy is on disk afterwards.
fn unpack(bytes: &[u8], dest: std::path::PathBuf, label: &str) -> bool {
    if bytes.is_empty() {
        return dest.exists();
    }
    let want = hash::sha256_hex(bytes).unwrap_or_default();
    if dest.exists() && hash::file_sha256_hex(&dest).unwrap_or_default().eq_ignore_ascii_case(&want) {
        return true;
    }
    let Some(dir) = dest.parent() else {
        return false;
    };
    let _ = std::fs::create_dir_all(dir);
    // A running exe can be renamed but not overwritten: move the old one aside first.
    if dest.exists() {
        let old = dest.with_extension("exe.old");
        let _ = std::fs::remove_file(&old);
        let _ = std::fs::rename(&dest, &old);
    }
    let tmp = dest.with_extension("exe.tmp");
    match std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, &dest)) {
        Ok(()) => {
            log::line(&format!("bundled: unpacked {label}"));
            true
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            log::line(&format!("bundled: couldn't unpack {label}: {e}"));
            dest.exists()
        }
    }
}

pub fn ensure_files_installed() -> bool {
    unpack(FILES_EXE, sivix_core::files_exe_path(), "Sivix Files")
}

pub fn ensure_settings_installed() -> bool {
    unpack(SETTINGS_EXE, sivix_core::settings_exe_path(), "Sivix Settings")
}

/// Makes sure the pinned Mirage is on disk. Returns true if a verified copy is in place.
pub fn ensure_installed(pinned: Option<&str>) -> bool {
    let Some(pinned) = pinned else {
        return false;
    };
    let dest = sivix_core::mirage_exe_path();
    let matches = |h: &str| h.eq_ignore_ascii_case(pinned);
    if dest.exists() && matches(&hash::file_sha256_hex(&dest).unwrap_or_default()) {
        return true;
    }
    if MIRAGE_EXE.is_empty() || !matches(&hash::sha256_hex(MIRAGE_EXE).unwrap_or_default()) {
        return false;
    }
    let Some(dir) = dest.parent() else {
        return false;
    };
    let _ = std::fs::create_dir_all(dir);
    let tmp = dest.with_extension("exe.tmp");
    let written = std::fs::write(&tmp, MIRAGE_EXE).and_then(|_| std::fs::rename(&tmp, &dest));
    match written {
        Ok(()) => {
            log::line("bundled: unpacked the Mirage that ships with Sivix OS");
            true
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            log::line(&format!("bundled: couldn't unpack Mirage: {e}"));
            false
        }
    }
}
