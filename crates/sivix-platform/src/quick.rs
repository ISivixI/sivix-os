//! Quick Settings backends that Mirage didn't have: Dark Style, the Windows accent,
//! Power Mode, Wi-Fi network name / signal, and deep links for what has no API.
//!
//! Status of each (also in docs/ARCHITECTURE.md):
//! * Dark Style — registry values under Themes\Personalize + WM_SETTINGCHANGE
//!   "ImmersiveColorSet". Widely relied on, not formally documented.
//! * Power Mode — documented classic power plans (PowerSetActiveScheme), or, when
//!   `experimental.power_overlay_scheme` is on, powrprof's *undocumented*
//!   Power{Get,Set}ActiveOverlayScheme, which is what the Windows 11 slider uses.
//! * Wi-Fi name/signal — documented WLAN API. Since Windows 11 24H2 the SSID needs the
//!   user to allow "location" for desktop apps; without it we show "Wi-Fi".
//! * Night Light — no API; deep link (an undocumented registry toggle is planned
//!   behind `experimental.night_light_registry_toggle`).
//! * Airplane mode — no API to set the system flag; turning every radio off is the
//!   closest documented equivalent (done by the services thread).

use std::ffi::c_void;

use windows::core::{w, GUID, HSTRING, PCSTR};
use windows::Win32::Foundation::{LocalFree, HANDLE, HLOCAL, LPARAM, WPARAM};
use windows::Win32::NetworkManagement::WiFi::{
    wlan_interface_state_connected, wlan_intf_opcode_current_connection, WlanCloseHandle,
    WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WlanQueryInterface,
    WLAN_CONNECTION_ATTRIBUTES, WLAN_INTERFACE_INFO_LIST,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Power::{PowerGetActiveScheme, PowerSetActiveScheme};
use windows::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
};

// --- Dark Style --------------------------------------------------------------

const PERSONALIZE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";

pub fn dark_style() -> bool {
    crate::sys::system_dark_mode()
}

pub fn set_dark_style(dark: bool) {
    let v: u32 = if dark { 0 } else { 1 };
    unsafe {
        for name in ["AppsUseLightTheme", "SystemUsesLightTheme"] {
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(PERSONALIZE),
                &HSTRING::from(name),
                REG_DWORD.0,
                Some(&v as *const u32 as *const c_void),
                4,
            );
        }
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w!("ImmersiveColorSet").as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            300,
            None,
        );
    }
}

/// The Windows accent colour (documented UISettings API), as 0xRRGGBB.
pub fn system_accent() -> Option<u32> {
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    let c = UISettings::new()
        .ok()?
        .GetColorValue(UIColorType::Accent)
        .ok()?;
    Some((c.R as u32) << 16 | (c.G as u32) << 8 | c.B as u32)
}

// --- Power Mode --------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerMode {
    PowerSaver,
    Balanced,
    Performance,
}

impl PowerMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::PowerSaver => "Power Saver",
            Self::Balanced => "Balanced",
            Self::Performance => "Performance",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::PowerSaver => Self::Balanced,
            Self::Balanced => Self::Performance,
            Self::Performance => Self::PowerSaver,
        }
    }
}

// Overlay schemes (Windows 11 "Power mode").
const OVERLAY_EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const OVERLAY_BALANCED: GUID = GUID::zeroed();
const OVERLAY_PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);
// Classic plans (documented GUID_MAX/TYPICAL/MIN_POWER_SAVINGS).
const PLAN_SAVER: GUID = GUID::from_u128(0xa1841308_3541_4fab_bc81_f71556f20b4a);
const PLAN_BALANCED: GUID = GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e);
const PLAN_HIGH: GUID = GUID::from_u128(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c);

type GetOverlay = unsafe extern "system" fn(*mut GUID) -> u32;
type SetOverlay = unsafe extern "system" fn(*const GUID) -> u32;

fn powrprof(name: &[u8]) -> Option<*const c_void> {
    unsafe {
        let lib = LoadLibraryW(w!("powrprof.dll")).ok()?;
        GetProcAddress(lib, PCSTR(name.as_ptr())).map(|f| f as *const c_void)
    }
}

/// Current mode. `overlay` = use the undocumented overlay API when available.
pub fn power_mode(overlay: bool) -> Option<PowerMode> {
    if overlay {
        if let Some(f) = powrprof(b"PowerGetEffectiveOverlayScheme\0") {
            let f: GetOverlay = unsafe { std::mem::transmute(f) };
            let mut g = GUID::zeroed();
            if unsafe { f(&mut g) } == 0 {
                return Some(match g {
                    x if x == OVERLAY_EFFICIENCY => PowerMode::PowerSaver,
                    x if x == OVERLAY_PERFORMANCE => PowerMode::Performance,
                    _ => PowerMode::Balanced,
                });
            }
        }
    }
    unsafe {
        let mut p: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut p).is_err() || p.is_null() {
            return None;
        }
        let g = *p;
        let _ = LocalFree(Some(HLOCAL(p as *mut c_void)));
        Some(match g {
            x if x == PLAN_SAVER => PowerMode::PowerSaver,
            x if x == PLAN_HIGH => PowerMode::Performance,
            _ => PowerMode::Balanced,
        })
    }
}

pub fn set_power_mode(mode: PowerMode, overlay: bool) -> bool {
    if overlay {
        if let Some(f) = powrprof(b"PowerSetActiveOverlayScheme\0") {
            let f: SetOverlay = unsafe { std::mem::transmute(f) };
            let g = match mode {
                PowerMode::PowerSaver => OVERLAY_EFFICIENCY,
                PowerMode::Balanced => OVERLAY_BALANCED,
                PowerMode::Performance => OVERLAY_PERFORMANCE,
            };
            if unsafe { f(&g) } == 0 {
                return true;
            }
        }
    }
    let g = match mode {
        PowerMode::PowerSaver => PLAN_SAVER,
        PowerMode::Balanced => PLAN_BALANCED,
        PowerMode::Performance => PLAN_HIGH,
    };
    unsafe { PowerSetActiveScheme(None, Some(&g)).is_ok() }
}

// --- Wi-Fi details -----------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Default)]
pub struct WifiLink {
    /// Empty when Windows withholds it (location permission off, 24H2+).
    pub ssid: String,
    /// 0..=100
    pub signal: u32,
}

pub fn wifi_link() -> Option<WifiLink> {
    unsafe {
        let mut ver = 0u32;
        let mut h = HANDLE::default();
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
            return None;
        }
        let mut result = None;
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(h, None, &mut list) == 0 && !list.is_null() {
            let l = &*list;
            let items =
                std::slice::from_raw_parts(l.InterfaceInfo.as_ptr(), l.dwNumberOfItems as usize);
            for it in items {
                if it.isState != wlan_interface_state_connected {
                    continue;
                }
                let mut size = 0u32;
                let mut data: *mut c_void = std::ptr::null_mut();
                if WlanQueryInterface(
                    h,
                    &it.InterfaceGuid,
                    wlan_intf_opcode_current_connection,
                    None,
                    &mut size,
                    &mut data,
                    None,
                ) == 0
                    && !data.is_null()
                {
                    let a = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
                    let s = &a.wlanAssociationAttributes.dot11Ssid;
                    let len = (s.uSSIDLength as usize).min(s.ucSSID.len());
                    result = Some(WifiLink {
                        ssid: String::from_utf8_lossy(&s.ucSSID[..len]).into_owned(),
                        signal: a.wlanAssociationAttributes.wlanSignalQuality.min(100),
                    });
                    WlanFreeMemory(data);
                    break;
                }
            }
            WlanFreeMemory(list as *const c_void);
        }
        WlanCloseHandle(h, None);
        result
    }
}

// --- Deep links --------------------------------------------------------------

pub fn open_settings_page(uri: &str) {
    crate::sys::shell_open(uri, None);
}
