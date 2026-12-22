// Taken from Mirage (github.com/ISivixI/mirage, MIT), src/platform/shell.rs.
// Keep edits minimal so fixes can flow both ways; Sivix OS-only code lives in sibling modules.

//! Shell (COM) helpers: the "All apps" catalogue, icon extraction, AppUserModelIDs,
//! file pickers and the current wallpaper.

use std::ffi::c_void;

use windows::core::{w, Interface, GUID, HSTRING, PWSTR};
use windows::Win32::Foundation::{HWND, PROPERTYKEY, SIZE};
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_Link_TargetParsingPath};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, FileOpenDialog, IEnumShellItems, IFileOpenDialog,
    IShellItem, IShellItem2, IShellItemImageFactory, SHCreateItemFromParsingName,
    SHGetKnownFolderItem, SHGetKnownFolderPath, KF_FLAG_DEFAULT, SIGDN_FILESYSPATH,
    SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

use super::sys::{hwnd, Hwnd};

/// Call once on every thread that touches the shell.
pub fn com_init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

unsafe fn take_pwstr(p: PWSTR) -> String {
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as *const c_void));
    s
}

/// One entry of Start's "All apps" list.
#[derive(Clone, Debug, PartialEq)]
pub struct AppEntry {
    pub name: String,
    /// Parsing name inside shell:AppsFolder (an AUMID or a known-folder relative path).
    pub parsing: String,
    /// Lower-cased executable path when one can be resolved (for matching running windows).
    pub exe: Option<String>,
    pub aumid: Option<String>,
}

fn item_string(item: &IShellItem2, key: &PROPERTYKEY) -> Option<String> {
    unsafe {
        item.GetString(key)
            .ok()
            .map(|p| take_pwstr(p))
            .filter(|s| !s.is_empty())
    }
}

/// Turns "{GUID}\sub\app.exe" into a real path using the known-folder GUID.
fn resolve_known_folder_path(parsing: &str) -> Option<String> {
    if !parsing.starts_with('{') {
        return None;
    }
    let end = parsing.find('}')?;
    let guid = GUID::try_from(&parsing[1..end]).ok()?;
    let base = unsafe { take_pwstr(SHGetKnownFolderPath(&guid, KF_FLAG_DEFAULT, None).ok()?) };
    Some(format!("{}{}", base, &parsing[end + 1..]))
}

fn exe_for(parsing: &str, item: &IShellItem2) -> Option<String> {
    let candidate = item_string(item, &PKEY_Link_TargetParsingPath)
        .or_else(|| resolve_known_folder_path(parsing))
        .or_else(|| {
            (parsing.len() > 2 && parsing.as_bytes()[1] == b':').then(|| parsing.to_string())
        })?;
    let lower = candidate.to_lowercase();
    lower.ends_with(".exe").then_some(lower)
}

/// Enumerates shell:AppsFolder — the same list Start shows, covering Win32 and Store apps.
pub fn enumerate_apps() -> Vec<AppEntry> {
    let mut out = Vec::new();
    unsafe {
        let Ok(folder) =
            SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)
        else {
            return out;
        };
        let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else {
            return out;
        };
        loop {
            let mut batch: [Option<IShellItem>; 32] = Default::default();
            let mut fetched = 0u32;
            if items.Next(&mut batch, Some(&mut fetched)).is_err() && fetched == 0 {
                break;
            }
            if fetched == 0 {
                break;
            }
            for item in batch.iter().take(fetched as usize).flatten() {
                let name = item
                    .GetDisplayName(SIGDN_NORMALDISPLAY)
                    .map(|p| take_pwstr(p))
                    .unwrap_or_default();
                let parsing = item
                    .GetDisplayName(SIGDN_PARENTRELATIVEPARSING)
                    .map(|p| take_pwstr(p))
                    .unwrap_or_default();
                if name.is_empty() || parsing.is_empty() {
                    continue;
                }
                let (exe, aumid) = match item.cast::<IShellItem2>() {
                    Ok(i2) => (
                        exe_for(&parsing, &i2),
                        item_string(&i2, &PKEY_AppUserModel_ID),
                    ),
                    Err(_) => (None, None),
                };
                out.push(AppEntry {
                    name,
                    parsing,
                    exe,
                    aumid,
                });
            }
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out.dedup_by(|a, b| a.parsing == b.parsing);
    out
}

/// The explicit AppUserModelID of a window, if it set one.
pub fn window_aumid(h: Hwnd) -> Option<String> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd(h)).ok()?;
        let value = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let s = PropVariantToStringAlloc(&value).ok()?;
        Some(take_pwstr(s)).filter(|s| !s.is_empty())
    }
}

/// Raw icon pixels in RGBA order.
#[derive(Clone)]
pub struct Rgba {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
    pub premultiplied: bool,
}

unsafe fn hbitmap_to_rgba(hbmp: HBITMAP) -> Option<Rgba> {
    let mut bm = BITMAP::default();
    if GetObjectW(
        HGDIOBJ(hbmp.0),
        std::mem::size_of::<BITMAP>() as i32,
        Some(&mut bm as *mut BITMAP as *mut c_void),
    ) == 0
    {
        let _ = DeleteObject(hbmp.into());
        return None;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut px = vec![0u8; (w * h * 4) as usize];
    let dc = GetDC(None);
    let lines = GetDIBits(
        dc,
        hbmp,
        0,
        h as u32,
        Some(px.as_mut_ptr() as *mut c_void),
        &mut info,
        DIB_RGB_COLORS,
    );
    ReleaseDC(None, dc);
    let _ = DeleteObject(hbmp.into());
    if lines == 0 || w <= 0 || h <= 0 {
        return None;
    }
    let mut any_alpha = false;
    let mut straight = false;
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2); // BGRA -> RGBA
        if p[3] != 0 {
            any_alpha = true;
        }
        if p[0].max(p[1]).max(p[2]) > p[3] {
            straight = true;
        }
    }
    if !any_alpha {
        // Legacy icons without an alpha channel.
        for p in px.chunks_exact_mut(4) {
            p[3] = 255;
        }
        straight = true;
    }
    Some(Rgba {
        width: w as usize,
        height: h as usize,
        pixels: px,
        premultiplied: !straight,
    })
}

/// Icon for anything the shell can parse: a path, "shell:AppsFolder\<id>", a CLSID path…
pub fn shell_icon(parsing_path: &str, size: i32) -> Option<Rgba> {
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(parsing_path), None).ok()?;
        let hbmp = factory
            .GetImage(
                SIZE { cx: size, cy: size },
                SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
            )
            .ok()?;
        hbitmap_to_rgba(hbmp)
    }
}

pub fn appsfolder_path(parsing: &str) -> String {
    format!("shell:AppsFolder\\{parsing}")
}

pub const RECYCLE_BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";

/// Native "Open" dialog. `filter` is (label, "*.png;*.ico").
pub fn pick_file(owner: Option<Hwnd>, title: &str, filter: (&str, &str)) -> Option<String> {
    unsafe {
        let dlg: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let name = HSTRING::from(filter.0);
        let spec = HSTRING::from(filter.1);
        let all = [
            COMDLG_FILTERSPEC {
                pszName: windows::core::PCWSTR(name.as_ptr()),
                pszSpec: windows::core::PCWSTR(spec.as_ptr()),
            },
            COMDLG_FILTERSPEC {
                pszName: w!("All files"),
                pszSpec: w!("*.*"),
            },
        ];
        let _ = dlg.SetFileTypes(&all);
        let _ = dlg.SetTitle(&HSTRING::from(title));
        dlg.Show(owner.map(hwnd).map(|h: HWND| h)).ok()?;
        let item = dlg.GetResult().ok()?;
        Some(take_pwstr(item.GetDisplayName(SIGDN_FILESYSPATH).ok()?))
    }
}

/// Native folder picker.
pub fn pick_folder(owner: Option<Hwnd>, title: &str) -> Option<String> {
    use windows::Win32::UI::Shell::FOS_PICKFOLDERS;
    unsafe {
        let dlg: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dlg.GetOptions().ok()?;
        let _ = dlg.SetOptions(opts | FOS_PICKFOLDERS);
        let _ = dlg.SetTitle(&HSTRING::from(title));
        dlg.Show(owner.map(hwnd)).ok()?;
        let item = dlg.GetResult().ok()?;
        Some(take_pwstr(item.GetDisplayName(SIGDN_FILESYSPATH).ok()?))
    }
}

pub fn wallpaper_path() -> Option<String> {
    let mut buf = [0u16; 1024];
    unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr() as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
    let s = String::from_utf16_lossy(&buf[..len]);
    (!s.is_empty()).then_some(s)
}

/// Tells Windows a file was replaced, so it reads its icon again.
pub fn file_changed(path: &std::path::Path) {
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_UPDATEITEM, SHCNF_FLUSH, SHCNF_PATHW};
    let p = HSTRING::from(path.as_os_str());
    unsafe { SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW | SHCNF_FLUSH, Some(p.as_ptr() as *const c_void), None) };
}

/// Writes a .lnk shortcut to a program.
pub fn create_link(link: &std::path::Path, target: &std::path::Path, about: &str) -> windows::core::Result<()> {
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        l.SetPath(&HSTRING::from(target.as_os_str()))?;
        if let Some(dir) = target.parent() {
            l.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        l.SetDescription(&HSTRING::from(about))?;
        l.cast::<IPersistFile>()?.Save(&HSTRING::from(link.as_os_str()), true)
    }
}

/// Target path of a .lnk shortcut.
pub fn link_target(path: &str) -> Option<String> {
    unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        item_string(&item, &PKEY_Link_TargetParsingPath)
    }
}
