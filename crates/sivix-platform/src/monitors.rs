//! Every connected monitor with its rectangle, DPI scale and refresh rate.
//! (Mirage only needed the primary one; Sivix OS puts a top bar on each.)

use windows::core::BOOL;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, DEVMODEW, ENUM_CURRENT_SETTINGS,
    HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

#[derive(Clone, Debug, PartialEq)]
pub struct MonitorInfo {
    /// HMONITOR as an integer (stable while the display configuration doesn't change).
    pub handle: isize,
    /// GDI device name ("\\.\DISPLAY1"): the stable key for per-monitor state.
    pub device: String,
    /// Physical pixels, virtual-screen coordinates.
    pub rect: [i32; 4],
    pub work: [i32; 4],
    pub scale: f32,
    pub refresh_hz: u32,
    pub primary: bool,
}

impl MonitorInfo {
    pub fn width(&self) -> i32 {
        self.rect[2] - self.rect[0]
    }
    pub fn height(&self) -> i32 {
        self.rect[3] - self.rect[1]
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.rect[0] && x < self.rect[2] && y >= self.rect[1] && y < self.rect[3]
    }
}

unsafe extern "system" fn collect(h: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
    let list = &mut *(lp.0 as *mut Vec<HMONITOR>);
    list.push(h);
    BOOL(1)
}

fn rect4(r: RECT) -> [i32; 4] {
    [r.left, r.top, r.right, r.bottom]
}

pub fn info(hm: HMONITOR) -> Option<MonitorInfo> {
    unsafe {
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(hm, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
            return None;
        }
        let len = mi
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(mi.szDevice.len());
        let device = String::from_utf16_lossy(&mi.szDevice[..len]);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(hm, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let mut dm = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let refresh_hz = if EnumDisplaySettingsW(
            windows::core::PCWSTR(mi.szDevice.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut dm,
        )
        .as_bool()
            && dm.dmDisplayFrequency > 1
        {
            dm.dmDisplayFrequency
        } else {
            60
        };
        Some(MonitorInfo {
            handle: hm.0 as isize,
            device,
            rect: rect4(mi.monitorInfo.rcMonitor),
            work: rect4(mi.monitorInfo.rcWork),
            scale: (dx as f32 / 96.0).max(0.5),
            refresh_hz,
            primary: mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        })
    }
}

/// All monitors, primary first, then left-to-right.
pub fn all() -> Vec<MonitorInfo> {
    let mut hs: Vec<HMONITOR> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&mut hs as *mut _ as isize),
        );
    }
    let mut out: Vec<MonitorInfo> = hs.into_iter().filter_map(info).collect();
    out.sort_by_key(|m| (!m.primary, m.rect[0], m.rect[1]));
    out
}

/// Highest refresh rate among connected monitors: the frame clock must tick at least
/// this fast for animations on the fastest screen to get a new frame every vblank.
pub fn max_refresh_hz(list: &[MonitorInfo]) -> u32 {
    list.iter().map(|m| m.refresh_hz).max().unwrap_or(60)
}
