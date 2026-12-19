//! Desktop wallpaper: save a rendered image with WIC, set it on every monitor with the
//! documented `IDesktopWallpaper` COM API, and remember what was there before so
//! `--restore` can put it back.
//!
//! Windows re-encodes wallpapers as JPEG at quality 85 by default
//! (`HKCU\Control Panel\Desktop\JPEGImportQuality`), which can band smooth gradients;
//! Sivix OS raises it to 100 while its wallpaper is in use and restores the old value.

use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::GENERIC_WRITE;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR,
    IWICImagingFactory, WICBitmapEncoderNoCache,
};
use windows::Win32::System::Com::StructuredStorage::PROPBAG2;
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, CLSCTX_INPROC_SERVER,
};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{DesktopWallpaper, IDesktopWallpaper, DWPOS_FILL};

use crate::sys::{self, Hive};

const DESKTOP_KEY: &str = "Control Panel\\Desktop";
const JPEG_QUALITY: &str = "JPEGImportQuality";

/// Writes opaque BGRA pixels as a high-quality JPEG.
pub fn save_jpeg(path: &std::path::Path, w: u32, h: u32, bgra: &[u8]) -> windows::core::Result<()> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(path.as_os_str()), GENERIC_WRITE.0)?;
        let enc = factory.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        let mut props = None;
        enc.CreateNewFrame(&mut frame, &mut props)?;
        let frame =
            frame.ok_or_else(|| windows::core::Error::from_hresult(windows::core::HRESULT(-1)))?;
        if let Some(bag) = &props {
            let mut name: Vec<u16> = "ImageQuality".encode_utf16().chain(Some(0)).collect();
            let opt = PROPBAG2 {
                pstrName: PWSTR(name.as_mut_ptr()),
                ..Default::default()
            };
            let v = VARIANT::from(0.97f32);
            let _ = bag.Write(1, &opt, &v);
        }
        frame.Initialize(props.as_ref())?;
        frame.SetSize(w, h)?;
        let mut fmt = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut fmt)?;
        let mut bgr = Vec::with_capacity((w * h * 3) as usize);
        for p in bgra.chunks_exact(4) {
            bgr.extend_from_slice(&p[0..3]);
        }
        frame.WritePixels(h, w * 3, &bgr)?;
        frame.Commit()?;
        enc.Commit()?;
        Ok(())
    }
}

fn desktop() -> windows::core::Result<IDesktopWallpaper> {
    unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }
}

unsafe fn take(p: PWSTR) -> String {
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as *const core::ffi::c_void));
    s
}

/// (monitor device path, wallpaper file) for every monitor, as it is now.
pub fn current() -> Vec<(String, String)> {
    let mut out = Vec::new();
    unsafe {
        let Ok(dw) = desktop() else { return out };
        let n = dw.GetMonitorDevicePathCount().unwrap_or(0);
        for i in 0..n {
            if let Ok(id) = dw.GetMonitorDevicePathAt(i) {
                let id_s = take(id);
                let wp = dw
                    .GetWallpaper(&HSTRING::from(id_s.as_str()))
                    .map(|p| take(p))
                    .unwrap_or_default();
                out.push((id_s, wp));
            }
        }
    }
    out
}

/// Sets `path` as the wallpaper on every monitor, "Fill" position.
pub fn set_all(path: &std::path::Path) -> windows::core::Result<()> {
    unsafe {
        let dw = desktop()?;
        dw.SetPosition(DWPOS_FILL)?;
        dw.SetWallpaper(PCWSTR::null(), &HSTRING::from(path.as_os_str()))
    }
}

/// Puts back what [`current`] recorded.
pub fn restore(previous: &[(String, String)]) {
    unsafe {
        let Ok(dw) = desktop() else { return };
        for (id, wp) in previous {
            if !wp.is_empty() {
                let _ = dw.SetWallpaper(&HSTRING::from(id.as_str()), &HSTRING::from(wp.as_str()));
            }
        }
    }
}

/// Current JPEGImportQuality (None = not set, Windows uses 85).
pub fn jpeg_import_quality() -> Option<u32> {
    sys::reg_dword(Hive::CurrentUser, DESKTOP_KEY, JPEG_QUALITY, false)
}

/// Set (Some) or remove (None) JPEGImportQuality.
pub fn set_jpeg_import_quality(v: Option<u32>) {
    unsafe {
        match v {
            Some(q) => {
                let _ = RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    &HSTRING::from(DESKTOP_KEY),
                    &HSTRING::from(JPEG_QUALITY),
                    REG_DWORD.0,
                    Some(&q as *const u32 as *const core::ffi::c_void),
                    4,
                );
            }
            None => {
                let _ = RegDeleteKeyValueW(
                    HKEY_CURRENT_USER,
                    &HSTRING::from(DESKTOP_KEY),
                    &HSTRING::from(JPEG_QUALITY),
                );
            }
        }
    }
}
