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

#[cfg(sivix_embed_storage)]
static STORAGE_EXE: &[u8] = include_bytes!("../../../dist/SivixStorage.exe");
#[cfg(not(sivix_embed_storage))]
static STORAGE_EXE: &[u8] = &[];

#[cfg(sivix_embed_settings)]
static SETTINGS_EXE: &[u8] = include_bytes!("../../../dist/SivixSettings.exe");
#[cfg(not(sivix_embed_settings))]
static SETTINGS_EXE: &[u8] = &[];

/// An open window of the old version would keep answering when the app is opened again
/// (both apps allow one window), so a newer build closes it first and waits a moment.
fn close_running(class: &str, label: &str) {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, IsWindow, PostMessageW, WM_CLOSE};
    unsafe {
        let Ok(h) = FindWindowW(&HSTRING::from(class), None) else {
            return;
        };
        log::line(&format!("bundled: closing the open {label} window so the new version starts"));
        let _ = PostMessageW(Some(h), WM_CLOSE, Default::default(), Default::default());
        for _ in 0..30 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            if !IsWindow(Some(h)).as_bool() {
                break;
            }
        }
    }
}

/// Unpacks one of the apps that ship inside SivixOS.exe, replacing an older copy.
/// Returns true if a copy is on disk afterwards. `class` is empty for an app that allows
/// several windows: those already open just stay the old version.
fn unpack(bytes: &[u8], dest: std::path::PathBuf, label: &str, class: &str) -> bool {
    if bytes.is_empty() {
        return dest.exists();
    }
    let old = dest.with_extension("exe.old");
    // Left over if the old copy was still running when it was replaced.
    let _ = std::fs::remove_file(&old);
    let want = hash::sha256_hex(bytes).unwrap_or_default();
    if dest.exists() && hash::file_sha256_hex(&dest).unwrap_or_default().eq_ignore_ascii_case(&want) {
        return true;
    }
    let Some(dir) = dest.parent() else {
        return false;
    };
    let _ = std::fs::create_dir_all(dir);
    let update = dest.exists();
    if update && !class.is_empty() {
        close_running(class, label);
    }
    // A running exe can be renamed but not overwritten: move the old one aside first.
    if dest.exists() {
        let _ = std::fs::rename(&dest, &old);
    }
    let tmp = dest.with_extension("exe.tmp");
    match std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, &dest)) {
        Ok(()) => {
            log::line(&format!("bundled: unpacked {label}"));
            let _ = std::fs::remove_file(&old);
            if update {
                forget_icon(&dest);
            }
            true
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            log::line(&format!("bundled: couldn't unpack {label}: {e}"));
            dest.exists()
        }
    }
}

/// The pictures Mirage keeps of a program's icon. They are named after its path and size (see
/// `cache_file` and `icon_pixels` in Mirage's source), and never looked at again once there.
fn saved_icons(exe: &std::path::Path) -> Vec<std::path::PathBuf> {
    use std::hash::{Hash, Hasher};
    let Some(base) = std::env::var_os("LOCALAPPDATA") else { return Vec::new() };
    let dir = std::path::PathBuf::from(base).join("Mirage").join("icon-cache");
    let path = exe.to_string_lossy().to_lowercase();
    [128i32, 256]
        .into_iter()
        .map(|size| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            path.hash(&mut h);
            size.hash(&mut h);
            dir.join(format!("{:016x}.png", h.finish()))
        })
        .collect()
}

/// A replaced program would keep its old icon: remove the saved ones.
fn forget_icon(exe: &std::path::Path) {
    ICONS_CHANGED.store(true, std::sync::atomic::Ordering::Relaxed);
    // Windows keeps its own copy of the icon as well.
    sivix_platform::shell::file_changed(exe);
    for f in saved_icons(exe) {
        let _ = std::fs::remove_file(f);
    }
}

/// Saves a program's icon where Mirage looks first. Mirage gives Windows four seconds to read
/// an icon and otherwise shows a letter until it is restarted, and a program that has just
/// been unpacked can take longer than that (virus scanners look at it first).
fn save_icon(exe: &std::path::Path, png: &[u8]) {
    for f in saved_icons(exe) {
        if std::fs::read(&f).is_ok_and(|b| b == png) {
            continue;
        }
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match std::fs::write(&f, png) {
            Ok(()) => ICONS_CHANGED.store(true, std::sync::atomic::Ordering::Relaxed),
            Err(e) => log::line(&format!("bundled: couldn't save an icon for the dock: {e}")),
        }
    }
}

static ICONS_CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// An icon in the dock changed: a dock that is already running still shows the old one.
pub fn icons_changed() -> bool {
    ICONS_CHANGED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Unpacks Sivix Storage and puts it in the Start menu's app list, which is where the
/// overview's search and Mirage's Launchpad find apps.
pub fn ensure_storage_installed() -> bool {
    let exe = sivix_core::storage_exe_path();
    if !unpack(STORAGE_EXE, exe.clone(), "Sivix Storage", "") {
        return false;
    }
    if let Some(link) = storage_shortcut().filter(|l| !l.exists()) {
        sivix_platform::shell::com_init();
        if let Err(e) = sivix_platform::shell::create_link(&link, &exe, "See what takes up space on your drives") {
            log::line(&format!("bundled: no Start menu entry for Sivix Storage: {e}"));
        }
    }
    true
}

pub fn storage_shortcut() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA")
        .map(|a| std::path::PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\Sivix Storage.lnk"))
}

pub fn ensure_files_installed() -> bool {
    let exe = sivix_core::files_exe_path();
    let ok = unpack(FILES_EXE, exe.clone(), "Sivix Files", "SivixFilesWindow");
    if ok {
        save_icon(&exe, include_bytes!("../../../assets/sivixfiles-256.png"));
    }
    ok
}

pub fn ensure_settings_installed() -> bool {
    let exe = sivix_core::settings_exe_path();
    let ok = unpack(SETTINGS_EXE, exe.clone(), "Sivix Settings", "SivixSettingsWindow");
    if ok {
        save_icon(&exe, include_bytes!("../../../assets/sivixsettings-256.png"));
    }
    ok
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
    if dest.exists() {
        // An older Mirage of ours is on disk (and probably running): stop it, which also
        // gives the Windows taskbar back, and move it aside so the new one can take its
        // place. It is started again by the caller.
        if sivix_platform::mirage::is_running() {
            log::line("bundled: closing the running Mirage so the new version can be installed");
            sivix_platform::mirage::close_and_restore(&dest);
        }
        let old = dest.with_extension("exe.old");
        let _ = std::fs::remove_file(&old);
        let _ = std::fs::rename(&dest, &old);
    }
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
