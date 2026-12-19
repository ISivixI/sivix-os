//! The settings Sivix Settings changes itself. Everything here is a documented API or a
//! well-known per-user registry value; nothing needs administrator rights.
//!
//! Reads and writes that can be slow (radios go through WinRT, brightness through the
//! monitor API) run on a worker thread and report back with `WM_NATIVE`, so the window
//! never waits on them.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Mutex;

use sivix_settings_core::switches::{self, Store};
use sivix_settings_core::Native;
use windows::core::HSTRING;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_DWORD,
    RRF_RT_REG_SZ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION,
    SPI_GETLISTBOXSMOOTHSCROLLING, SPI_GETMENUANIMATION, SPI_GETMOUSESONAR, SPI_GETSELECTIONFADE,
    SPI_GETTOOLTIPANIMATION, SPI_SETCLIENTAREAANIMATION,
    SPI_SETLISTBOXSMOOTHSCROLLING, SPI_SETMENUANIMATION, SPI_SETMOUSESONAR, SPI_SETSELECTIONFADE,
    SPI_SETTOOLTIPANIMATION, SYSTEM_PARAMETERS_INFO_ACTION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

pub const WM_NATIVE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Val {
    On(bool),
    Level(f32),
}

/// Results from the worker, waiting for the UI thread.
static INBOX: Mutex<Vec<(Native, Option<Val>)>> = Mutex::new(Vec::new());

pub fn drain() -> Vec<(Native, Option<Val>)> {
    INBOX.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default()
}

const PERSONALIZE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
const ADVANCED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";

/// Where a yes/no setting lives: key, value, the stored number that means "on" and
/// "off", and what Windows assumes when the value has never been written.
struct Reg {
    key: &'static str,
    name: &'static str,
    on: u32,
    off: u32,
    default_on: bool,
}

fn reg(n: Native) -> Option<Reg> {
    let r = |key, name, on, off, default_on| Some(Reg { key, name, on, off, default_on });
    match n {
        Native::Transparency => r(PERSONALIZE, "EnableTransparency", 1, 0, true),
        Native::Notifications => r("Software\\Microsoft\\Windows\\CurrentVersion\\PushNotifications", "ToastEnabled", 1, 0, true),
        Native::GameMode => r("Software\\Microsoft\\GameBar", "AutoGameModeEnabled", 1, 0, true),
        Native::ClipboardHistory => r("Software\\Microsoft\\Clipboard", "EnableClipboardHistory", 1, 0, false),
        // The registry says "hide", the page says "show".
        Native::FileExtensions => r(ADVANCED, "HideFileExt", 0, 1, false),
        Native::HiddenFiles => r(ADVANCED, "Hidden", 1, 2, false),
        Native::Autoplay => r("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\AutoplayHandlers", "DisableAutoplay", 0, 1, true),
        Native::AdvertisingId => r("Software\\Microsoft\\Windows\\CurrentVersion\\AdvertisingInfo", "Enabled", 1, 0, true),
        Native::TailoredTips => r("Software\\Microsoft\\Windows\\CurrentVersion\\Privacy", "TailoredExperiencesWithDiagnosticDataEnabled", 1, 0, false),
        _ => None,
    }
}

fn get_dword(key: &str, name: &str) -> Option<u32> {
    let mut data: u32 = 0;
    let mut size = 4u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    rc.is_ok().then_some(data)
}

fn set_dword(key: &str, name: &str, v: u32) {
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            REG_DWORD.0,
            Some(&v as *const u32 as *const c_void),
            4,
        );
    }
}

fn get_string(key: &str, name: &str) -> Option<String> {
    let mut buf = [0u16; 32];
    let mut size = (buf.len() * 2) as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
    };
    if rc.is_err() {
        return None;
    }
    let n = (size as usize / 2).saturating_sub(1).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]))
}

fn set_string(key: &str, name: &str, v: &str) {
    let wide: Vec<u16> = v.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            REG_SZ.0,
            Some(wide.as_ptr() as *const c_void),
            (wide.len() * 2) as u32,
        );
    }
}

fn read_reg_switch(id: &str) -> Option<Val> {
    let s = switches::reg_switch(id)?;
    let key = switches::full_key(s);
    let on = match s.store {
        Store::Dword { on, .. } => match get_dword(&key, s.name) {
            Some(v) => v == on,
            None => s.default_on,
        },
        Store::Consent => match get_string(&key, s.name) {
            Some(v) => !v.eq_ignore_ascii_case("Deny"),
            None => s.default_on,
        },
    };
    Some(Val::On(on))
}

fn write_reg_switch(id: &str, on: bool) {
    let Some(s) = switches::reg_switch(id) else { return };
    let key = switches::full_key(s);
    match s.store {
        Store::Dword { on: yes, off: no } => set_dword(&key, s.name, if on { yes } else { no }),
        Store::Consent => set_string(&key, s.name, if on { "Allow" } else { "Deny" }),
    }
}

/// Windows settings that are changed through `SystemParametersInfo`: id, getter, setter.
/// All of them take and return a plain yes/no.
fn spi(id: &str) -> Option<(SYSTEM_PARAMETERS_INFO_ACTION, SYSTEM_PARAMETERS_INFO_ACTION)> {
    Some(match id {
        "mouse-locate" => (SPI_GETMOUSESONAR, SPI_SETMOUSESONAR),
        "client-animations" => (SPI_GETCLIENTAREAANIMATION, SPI_SETCLIENTAREAANIMATION),
        "menu-animations" => (SPI_GETMENUANIMATION, SPI_SETMENUANIMATION),
        "tooltip-animations" => (SPI_GETTOOLTIPANIMATION, SPI_SETTOOLTIPANIMATION),
        "smooth-lists" => (SPI_GETLISTBOXSMOOTHSCROLLING, SPI_SETLISTBOXSMOOTHSCROLLING),
        "selection-fade" => (SPI_GETSELECTIONFADE, SPI_SETSELECTIONFADE),
        _ => return None,
    })
}

fn spi_get(get: SYSTEM_PARAMETERS_INFO_ACTION) -> Option<bool> {
    let mut v: i32 = 0;
    let ok = unsafe {
        SystemParametersInfoW(
            get,
            0,
            Some(&mut v as *mut i32 as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok().then_some(v != 0)
}

fn spi_set(set: SYSTEM_PARAMETERS_INFO_ACTION, on: bool) {
    // SPIF_UPDATEINIFILE | SPIF_SENDCHANGE: keep it after sign-out and tell open apps.
    let value = usize::from(on) as *mut c_void;
    unsafe {
        let _ = SystemParametersInfoW(
            set,
            0,
            Some(value),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0x0001 | 0x0002),
        );
    }
}

fn read_api(id: &str) -> Option<Val> {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};
    if id == "mouse-swap" {
        // 0 when there is no mouse at all would also read "off"; that is fine.
        return Some(Val::On(unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0));
    }
    let (get, _) = spi(id)?;
    spi_get(get).map(Val::On)
}

fn write_api(id: &str, on: bool) {
    use windows::Win32::UI::Input::KeyboardAndMouse::SwapMouseButton;
    if id == "mouse-swap" {
        unsafe {
            let _ = SwapMouseButton(on);
        }
        // SwapMouseButton only lasts until sign-out; make it stick like Settings does.
        set_string("Control Panel\\Mouse", "SwapMouseButtons", if on { "1" } else { "0" });
        return;
    }
    if let Some((_, set)) = spi(id) {
        spi_set(set, on);
    }
}

/// Current value of one setting (None: this PC has no such thing, e.g. no Bluetooth).
pub fn read(n: Native) -> Option<Val> {
    use sivix_platform::{quick, system};
    match n {
        Native::DarkStyle => Some(Val::On(quick::dark_style())),
        Native::WiFi => system::radio_states().0.map(Val::On),
        Native::Bluetooth => system::radio_states().1.map(Val::On),
        Native::Volume => system::volume().map(|(l, muted)| Val::Level(if muted { 0.0 } else { l })),
        Native::Brightness => system::brightness().map(Val::Level),
        Native::Reg(id) => read_reg_switch(id),
        Native::Api(id) => read_api(id),
        other => {
            let r = reg(other)?;
            Some(Val::On(match get_dword(r.key, r.name) {
                Some(v) => v == r.on,
                None => r.default_on,
            }))
        }
    }
}

pub fn write(n: Native, v: Val) {
    use sivix_platform::{quick, system};
    match (n, v) {
        (Native::DarkStyle, Val::On(on)) => quick::set_dark_style(on),
        (Native::WiFi, Val::On(on)) => system::set_radio(system::RadioKindSimple::WiFi, on),
        (Native::Bluetooth, Val::On(on)) => system::set_radio(system::RadioKindSimple::Bluetooth, on),
        (Native::Volume, Val::Level(l)) => system::set_volume(l),
        (Native::Brightness, Val::Level(l)) => system::set_brightness(l),
        (Native::Reg(id), Val::On(on)) => {
            write_reg_switch(id, on);
            broadcast_change(n);
        }
        (Native::Api(id), Val::On(on)) => write_api(id, on),
        (other, Val::On(on)) => {
            if let Some(r) = reg(other) {
                set_dword(r.key, r.name, if on { r.on } else { r.off });
                broadcast_change(other);
            }
        }
        _ => {}
    }
}

/// Explorer and the shell only notice some changes when told.
fn broadcast_change(n: Native) {
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };
    let area = match n {
        Native::Transparency => "ImmersiveColorSet",
        Native::FileExtensions | Native::HiddenFiles => "ShellState",
        // Explorer's own view options are re-read on this notice.
        Native::Reg(id) if switches::reg_switch(id).is_some_and(|s| s.key.contains("Explorer")) => {
            "ShellState"
        }
        Native::Reg("accent-surfaces" | "accent-titlebars") => "ImmersiveColorSet",
        _ => return,
    };
    unsafe {
        let text = HSTRING::from(area);
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(text.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            300,
            None,
        );
    }
}

fn post(hwnd: isize, results: Vec<(Native, Option<Val>)>) {
    if let Ok(mut inbox) = INBOX.lock() {
        inbox.extend(results);
    }
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut c_void)), WM_NATIVE, WPARAM(0), LPARAM(0));
    }
}

/// Reads these settings on a worker thread.
pub fn spawn_read(hwnd: HWND, which: Vec<Native>) {
    let h = hwnd.0 as isize;
    std::thread::spawn(move || {
        sivix_platform::system::com_init_mta();
        let out = which.into_iter().map(|n| (n, read(n))).collect();
        post(h, out);
    });
}

/// Writes one setting on a worker thread, then reads it back so the UI shows the truth
/// (a refused radio change flips back instead of lying).
pub fn spawn_write(hwnd: HWND, n: Native, v: Val) {
    let h = hwnd.0 as isize;
    std::thread::spawn(move || {
        sivix_platform::system::com_init_mta();
        write(n, v);
        post(h, vec![(n, read(n))]);
    });
}

pub fn all_natives() -> Vec<Native> {
    use sivix_settings_core::{Action, ENTRIES};
    let mut v: Vec<Native> = Vec::new();
    for e in ENTRIES {
        if let Action::Switch(n) | Action::Slider(n) = e.action {
            if !v.contains(&n) {
                v.push(n);
            }
        }
    }
    // The home tiles that have no catalog page of their own are still read at start-up.
    for n in [Native::WiFi, Native::Bluetooth, Native::DarkStyle, Native::Transparency, Native::Notifications, Native::GameMode] {
        if !v.contains(&n) {
            v.push(n);
        }
    }
    v
}

pub type Values = HashMap<Native, Option<Val>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_backed_settings_have_distinct_on_and_off() {
        for n in all_natives() {
            if let Some(r) = reg(n) {
                assert_ne!(r.on, r.off, "{n:?}");
            }
        }
    }
}
