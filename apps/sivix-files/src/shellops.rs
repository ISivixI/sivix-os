//! Everything Sivix Files asks of Windows itself: well-known folders, drives, opening and
//! deleting through the shell (so the Recycle Bin, progress and conflict dialogs behave
//! exactly as people expect), and a clipboard that interoperates with Explorer.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use sivix_files_core::fmt::Stamp;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{FILETIME, GlobalFree, HANDLE, HGLOBAL, HWND, SYSTEMTIME};
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::Win32::UI::Shell::{
    DragQueryFileW, FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music,
    FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_Videos, SHFileOperationW, SHGetKnownFolderPath,
    ShellExecuteExW, ShellExecuteW, FOF_ALLOWUNDO, FOF_RENAMEONCOLLISION, FO_COPY, FO_DELETE,
    FO_MOVE, HDROP, KNOWN_FOLDER_FLAG, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW, SHFILEOPSTRUCTW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s.map(PathBuf::from)
    }
}

#[derive(Clone, Debug)]
pub struct Places {
    pub home: PathBuf,
    pub desktop: Option<PathBuf>,
    pub documents: Option<PathBuf>,
    pub downloads: Option<PathBuf>,
    pub music: Option<PathBuf>,
    pub pictures: Option<PathBuf>,
    pub videos: Option<PathBuf>,
}

pub fn places() -> Places {
    let home = known_folder(&FOLDERID_Profile)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("C:\\"));
    Places {
        desktop: known_folder(&FOLDERID_Desktop),
        documents: known_folder(&FOLDERID_Documents),
        downloads: known_folder(&FOLDERID_Downloads),
        music: known_folder(&FOLDERID_Music),
        pictures: known_folder(&FOLDERID_Pictures),
        videos: known_folder(&FOLDERID_Videos),
        home,
    }
}

#[derive(Clone, Debug)]
pub struct Drive {
    pub root: PathBuf,
    pub label: String,
    pub total: u64,
    pub free: u64,
    pub removable: bool,
}

pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    let p = HSTRING::from(path.as_os_str());
    let (mut free, mut total) = (0u64, 0u64);
    unsafe {
        GetDiskFreeSpaceExW(&p, Some(&mut free), Some(&mut total), None).ok()?;
    }
    Some((free, total))
}

pub fn drives() -> Vec<Drive> {
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        let rootw = HSTRING::from(root.as_str());
        let kind = unsafe { GetDriveTypeW(&rootw) };
        // 2 removable, 3 fixed, 4 network, 5 optical, 6 ram disk. Skip empty/unknown ones.
        if !(2..=6).contains(&kind) {
            continue;
        }
        let (free, total) = disk_space(Path::new(&root)).unwrap_or((0, 0));
        // An optical drive with no disc has no capacity and nothing to browse.
        if total == 0 && kind != 4 {
            continue;
        }
        let mut name = [0u16; 64];
        let label = unsafe {
            GetVolumeInformationW(&rootw, Some(&mut name), None, None, None, None).ok()
        }
        .map(|_| {
            let n = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            String::from_utf16_lossy(&name[..n])
        })
        .unwrap_or_default();
        let title = if label.is_empty() {
            match kind {
                2 => "Removable Disk".to_string(),
                4 => "Network Drive".to_string(),
                _ => "Local Disk".to_string(),
            }
        } else {
            label
        };
        out.push(Drive {
            label: format!("{title} ({letter}:)"),
            root: PathBuf::from(root),
            total,
            free,
            removable: kind == 2,
        });
    }
    out
}

/// Opens a file with its default app, or a folder in whatever handles folders.
pub fn open(path: &Path, owner: HWND) -> bool {
    let p = HSTRING::from(path.as_os_str());
    let dir = path.parent().map(|d| HSTRING::from(d.as_os_str()));
    let r = unsafe {
        ShellExecuteW(
            Some(owner),
            w!("open"),
            &p,
            PCWSTR::null(),
            dir.as_ref()
                .map(|d| PCWSTR(d.as_ptr()))
                .unwrap_or(PCWSTR::null()),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecute reports success with a value above 32.
    r.0 as isize > 32
}

/// The shell's own Properties dialog.
pub fn properties(path: &Path, owner: HWND) {
    let p = HSTRING::from(path.as_os_str());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST,
        hwnd: owner,
        lpVerb: w!("properties"),
        lpFile: PCWSTR(p.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        let _ = ShellExecuteExW(&mut info);
    }
}

/// Double-null-terminated list of paths, as SHFileOperation wants.
fn multi_wide(paths: &[PathBuf]) -> Vec<u16> {
    let mut v: Vec<u16> = Vec::new();
    for p in paths {
        v.extend(p.as_os_str().to_string_lossy().encode_utf16());
        v.push(0);
    }
    v.push(0);
    v
}

fn file_op(owner: HWND, func: u32, from: &[PathBuf], to: Option<&Path>, flags: u32) -> bool {
    if from.is_empty() {
        return true;
    }
    let from = multi_wide(from);
    let to_w = to.map(|t| multi_wide(&[t.to_path_buf()]));
    let mut op = SHFILEOPSTRUCTW {
        hwnd: owner,
        wFunc: func,
        pFrom: PCWSTR(from.as_ptr()),
        pTo: to_w
            .as_ref()
            .map(|t| PCWSTR(t.as_ptr()))
            .unwrap_or(PCWSTR::null()),
        fFlags: flags as u16,
        ..Default::default()
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    rc == 0 && !op.fAnyOperationsAborted.as_bool()
}

/// Moves to the Recycle Bin (the shell asks first if something would be deleted for good).
pub fn recycle(owner: HWND, paths: &[PathBuf]) -> bool {
    file_op(owner, FO_DELETE, paths, None, FOF_ALLOWUNDO.0)
}

/// Copies or moves into `dest`. Name clashes get Windows' usual " - Copy" treatment when
/// pasting into the same folder.
pub fn transfer(owner: HWND, paths: &[PathBuf], dest: &Path, mv: bool) -> bool {
    let same_folder = paths
        .iter()
        .all(|p| p.parent().is_some_and(|d| d == dest));
    let flags = if same_folder { FOF_RENAMEONCOLLISION.0 } else { 0 };
    file_op(owner, if mv { FO_MOVE } else { FO_COPY }, paths, Some(dest), flags)
}

// --- Clipboard ------------------------------------------------------------------------

#[repr(C)]
struct DropFiles {
    p_files: u32,
    pt_x: i32,
    pt_y: i32,
    f_nc: i32,
    f_wide: i32,
}

unsafe fn global_from(bytes: &[u8]) -> Option<HGLOBAL> {
    let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).ok()?;
    let p = GlobalLock(h);
    if p.is_null() {
        let _ = GlobalFree(Some(h));
        return None;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len());
    let _ = GlobalUnlock(h);
    Some(h)
}

/// Puts files on the clipboard the way Explorer does, so paste works in both directions.
pub fn clipboard_set_files(owner: HWND, paths: &[PathBuf], cut: bool) -> bool {
    if paths.is_empty() {
        return false;
    }
    let mut names: Vec<u16> = Vec::new();
    for p in paths {
        names.extend(p.as_os_str().to_string_lossy().encode_utf16());
        names.push(0);
    }
    names.push(0);
    let head = DropFiles {
        p_files: std::mem::size_of::<DropFiles>() as u32,
        pt_x: 0,
        pt_y: 0,
        f_nc: 0,
        f_wide: 1,
    };
    let mut bytes = Vec::with_capacity(20 + names.len() * 2);
    unsafe {
        let h = std::slice::from_raw_parts(
            &head as *const DropFiles as *const u8,
            std::mem::size_of::<DropFiles>(),
        );
        bytes.extend_from_slice(h);
    }
    for u in &names {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    // DROPEFFECT_COPY = 1, DROPEFFECT_MOVE = 2
    let effect: u32 = if cut { 2 } else { 1 };
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let mut ok = false;
        if let Some(h) = global_from(&bytes) {
            ok = SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(h.0))).is_ok();
        }
        let fmt = RegisterClipboardFormatW(w!("Preferred DropEffect"));
        if let Some(h) = global_from(&effect.to_le_bytes()) {
            let _ = SetClipboardData(fmt, Some(HANDLE(h.0)));
        }
        let _ = CloseClipboard();
        ok
    }
}

/// Files on the clipboard, and whether they were cut (move) rather than copied.
pub fn clipboard_get_files(owner: HWND) -> Option<(Vec<PathBuf>, bool)> {
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_err() {
            return None;
        }
        OpenClipboard(Some(owner)).ok()?;
        let mut out = Vec::new();
        let mut cut = false;
        if let Ok(h) = GetClipboardData(CF_HDROP.0 as u32) {
            let drop = HDROP(h.0);
            let n = DragQueryFileW(drop, u32::MAX, None);
            for i in 0..n {
                let len = DragQueryFileW(drop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                let got = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                out.push(PathBuf::from(String::from_utf16_lossy(&buf[..got])));
            }
        }
        let fmt = RegisterClipboardFormatW(w!("Preferred DropEffect"));
        if let Ok(h) = GetClipboardData(fmt) {
            let p = GlobalLock(HGLOBAL(h.0)) as *const u32;
            if !p.is_null() {
                cut = *p & 2 != 0 && *p & 1 == 0;
                let _ = GlobalUnlock(HGLOBAL(h.0));
            }
        }
        let _ = CloseClipboard();
        (!out.is_empty()).then_some((out, cut))
    }
}

pub fn clipboard_set_text(owner: HWND, text: &str) {
    let w = wide(text);
    let mut bytes = Vec::with_capacity(w.len() * 2);
    for u in &w {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Some(h) = global_from(&bytes) {
            let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(h.0)));
        }
        let _ = CloseClipboard();
    }
}

pub fn clipboard_get_text(owner: HWND) -> Option<String> {
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_err() {
            return None;
        }
        OpenClipboard(Some(owner)).ok()?;
        let mut text = None;
        if let Ok(h) = GetClipboardData(CF_UNICODETEXT.0 as u32) {
            let p = GlobalLock(HGLOBAL(h.0)) as *const u16;
            if !p.is_null() {
                let mut n = 0;
                while *p.add(n) != 0 {
                    n += 1;
                }
                text = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                let _ = GlobalUnlock(HGLOBAL(h.0));
            }
        }
        let _ = CloseClipboard();
        text
    }
}

// --- Time -----------------------------------------------------------------------------

fn from_systemtime(st: &SYSTEMTIME) -> Stamp {
    Stamp {
        year: st.wYear as i32,
        month: st.wMonth as u32,
        day: st.wDay as u32,
        hour: st.wHour as u32,
        minute: st.wMinute as u32,
    }
}

pub fn now() -> Stamp {
    from_systemtime(&unsafe { GetLocalTime() })
}

/// A file's modification time in the user's own time zone.
pub fn stamp(t: SystemTime) -> Option<Stamp> {
    let secs = t.duration_since(UNIX_EPOCH).ok()?.as_secs();
    // FILETIME counts 100 ns ticks since 1601-01-01.
    let ticks = (secs + 11_644_473_600) * 10_000_000;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(from_systemtime(&local))
}
