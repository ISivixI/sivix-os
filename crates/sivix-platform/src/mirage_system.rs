// Taken from Mirage (github.com/ISivixI/mirage, MIT), src/platform/system.rs.
// Keep edits minimal so fixes can flow both ways; Sivix OS-only code lives in sibling modules.

//! Quick-settings backends: volume, display brightness, Wi-Fi / Bluetooth radios and
//! network status. All calls here can be slow, so they run on a background thread.

use windows::core::BOOL;
use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, GetVCPFeatureAndVCPFeatureReply, SetVCPFeature,
    PHYSICAL_MONITOR,
};
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::NetworkManagement::IpHelper::{
    GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::AF_UNSPEC;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
};

pub fn com_init_mta() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn endpoint_volume() -> Option<IAudioEndpointVolume> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .ok()?;
        device
            .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
            .ok()
    }
}

/// (level 0..1, muted). None if there's no output device.
pub fn volume() -> Option<(f32, bool)> {
    let v = endpoint_volume()?;
    unsafe {
        let level = v.GetMasterVolumeLevelScalar().ok()?;
        let muted = v.GetMute().map(|b: BOOL| b.as_bool()).unwrap_or(false);
        Some((level, muted))
    }
}

pub fn set_volume(level: f32) {
    if let Some(v) = endpoint_volume() {
        unsafe {
            let _ = v.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null());
            if level > 0.0 {
                let _ = v.SetMute(false, std::ptr::null());
            }
        }
    }
}

pub fn set_mute(muted: bool) {
    if let Some(v) = endpoint_volume() {
        unsafe {
            let _ = v.SetMute(muted, std::ptr::null());
        }
    }
}

// --- Brightness -----------------------------------------------------------
//
// External monitors: the DDC/CI "VCP" brightness code (0x10), sent to every monitor.
// The high-level GetMonitorBrightness/SetMonitorBrightness API is skipped because many
// monitors report a value through it but ignore changes. Laptop screens don't speak
// DDC/CI, so they fall back to WMI.

const VCP_BRIGHTNESS: u8 = 0x10;

/// A physical monitor that answered a brightness query, with its maximum value.
struct DdcMonitor {
    handle: windows::Win32::Foundation::HANDLE,
    max: u32,
}

enum Backend {
    Unknown,
    Ddc(Vec<DdcMonitor>, Vec<PHYSICAL_MONITOR>),
    Wmi,
    None,
}

thread_local! {
    // Only the system thread touches brightness, so the handles stay on it.
    static BACKEND: std::cell::RefCell<Backend> = const { std::cell::RefCell::new(Backend::Unknown) };
}

unsafe extern "system" fn collect_monitor(h: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
    let list = &mut *(lp.0 as *mut Vec<HMONITOR>);
    list.push(h);
    BOOL(1)
}

fn detect() -> Backend {
    let mut hmons: Vec<HMONITOR> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            LPARAM(&mut hmons as *mut _ as isize),
        );
    }
    let mut all: Vec<PHYSICAL_MONITOR> = Vec::new();
    let mut ddc = Vec::new();
    for hm in hmons {
        unsafe {
            let mut n = 0u32;
            if GetNumberOfPhysicalMonitorsFromHMONITOR(hm, &mut n).is_err() || n == 0 {
                continue;
            }
            let mut mons = vec![PHYSICAL_MONITOR::default(); n as usize];
            if GetPhysicalMonitorsFromHMONITOR(hm, &mut mons).is_err() {
                continue;
            }
            for m in &mons {
                let (mut cur, mut max) = (0u32, 0u32);
                // Monitors are slow and sometimes miss a request: try twice.
                for _ in 0..2 {
                    if GetVCPFeatureAndVCPFeatureReply(
                        m.hPhysicalMonitor,
                        VCP_BRIGHTNESS,
                        None,
                        &mut cur,
                        Some(&mut max),
                    ) != 0
                        && max > 0
                    {
                        ddc.push(DdcMonitor {
                            handle: m.hPhysicalMonitor,
                            max,
                        });
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(40));
                }
            }
            all.extend(mons);
        }
    }
    if !ddc.is_empty() {
        return Backend::Ddc(ddc, all);
    }
    unsafe {
        let _ = DestroyPhysicalMonitors(&all);
    }
    if wmi_get().is_some() {
        Backend::Wmi
    } else {
        Backend::None
    }
}

/// Forget the monitors (call when displays may have changed); the next query re-detects.
pub fn reset_brightness() {
    BACKEND.with(|b| {
        if let Backend::Ddc(_, all) = &*b.borrow() {
            unsafe {
                let _ = DestroyPhysicalMonitors(all);
            }
        }
        *b.borrow_mut() = Backend::Unknown;
    });
}

fn with_backend<R>(f: impl FnOnce(&Backend) -> R) -> R {
    BACKEND.with(|b| {
        if matches!(*b.borrow(), Backend::Unknown) {
            let d = detect();
            *b.borrow_mut() = d;
        }
        f(&b.borrow())
    })
}

/// Brightness 0..1 (of the first monitor that supports it). None if no display can be dimmed.
pub fn brightness() -> Option<f32> {
    with_backend(|b| match b {
        Backend::Ddc(mons, _) => mons.iter().find_map(|m| unsafe {
            let (mut cur, mut max) = (0u32, 0u32);
            (GetVCPFeatureAndVCPFeatureReply(
                m.handle,
                VCP_BRIGHTNESS,
                None,
                &mut cur,
                Some(&mut max),
            ) != 0
                && max > 0)
                .then(|| cur.min(max) as f32 / max as f32)
        }),
        Backend::Wmi => wmi_get(),
        _ => None,
    })
}

/// Sets every dimmable display to `level` (0..1).
pub fn set_brightness(level: f32) {
    let level = level.clamp(0.0, 1.0);
    with_backend(|b| match b {
        Backend::Ddc(mons, _) => {
            for m in mons {
                let v = (m.max as f32 * level).round() as u32;
                unsafe {
                    if SetVCPFeature(m.handle, VCP_BRIGHTNESS, v) == 0 {
                        // One retry: monitors drop commands that arrive too quickly.
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        let _ = SetVCPFeature(m.handle, VCP_BRIGHTNESS, v);
                    }
                }
            }
        }
        Backend::Wmi => wmi_set(level),
        _ => {}
    })
}

fn powershell(script: &str) -> Option<String> {
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script]);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn wmi_get() -> Option<f32> {
    let s = powershell("(Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightness -ErrorAction Stop | Select-Object -First 1).CurrentBrightness")?;
    s.lines()
        .next()?
        .trim()
        .parse::<f32>()
        .ok()
        .map(|v| (v / 100.0).clamp(0.0, 1.0))
}

fn wmi_set(level: f32) {
    let pct = (level * 100.0).round() as u32;
    let _ = powershell(&format!(
        "Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightnessMethods | Invoke-CimMethod -MethodName WmiSetBrightness -Arguments @{{Timeout=0; Brightness={pct}}}"
    ));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RadioKindSimple {
    WiFi,
    Bluetooth,
}

fn radios() -> Vec<Radio> {
    let mut out = Vec::new();
    let _ = Radio::RequestAccessAsync().and_then(|op| op.join());
    if let Ok(list) = Radio::GetRadiosAsync().and_then(|op| op.join()) {
        let n = list.Size().unwrap_or(0);
        for i in 0..n {
            if let Ok(r) = list.GetAt(i) {
                out.push(r);
            }
        }
    }
    out
}

fn kind_of(r: &Radio) -> Option<RadioKindSimple> {
    match r.Kind().ok()? {
        k if k == RadioKind::WiFi => Some(RadioKindSimple::WiFi),
        k if k == RadioKind::Bluetooth => Some(RadioKindSimple::Bluetooth),
        _ => None,
    }
}

/// On/off for the Wi-Fi and Bluetooth radios (None = that radio doesn't exist).
pub fn radio_states() -> (Option<bool>, Option<bool>) {
    let (mut wifi, mut bt) = (None, None);
    for r in radios() {
        let on = r.State().map(|s| s == RadioState::On).unwrap_or(false);
        match kind_of(&r) {
            Some(RadioKindSimple::WiFi) => wifi = Some(wifi.unwrap_or(false) || on),
            Some(RadioKindSimple::Bluetooth) => bt = Some(bt.unwrap_or(false) || on),
            None => {}
        }
    }
    (wifi, bt)
}

pub fn set_radio(kind: RadioKindSimple, on: bool) {
    for r in radios() {
        if kind_of(&r) == Some(kind) {
            let state = if on { RadioState::On } else { RadioState::Off };
            let _ = r.SetStateAsync(state).and_then(|op| op.join());
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Network {
    #[default]
    Disconnected,
    Wired(String),
    WiFi(String),
}

/// The adapter carrying the default route (one with a gateway), wired or wireless.
pub fn network() -> Network {
    const IF_TYPE_ETHERNET: u32 = 6;
    const IF_TYPE_WIFI: u32 = 71;
    unsafe {
        let mut size = 16 * 1024u32;
        let mut buf = vec![0u8; size as usize];
        let mut r = GetAdaptersAddresses(
            AF_UNSPEC.0 as u32,
            GAA_FLAG_INCLUDE_GATEWAYS,
            None,
            Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
            &mut size,
        );
        if r == 111 {
            // ERROR_BUFFER_OVERFLOW
            buf = vec![0u8; size as usize];
            r = GetAdaptersAddresses(
                AF_UNSPEC.0 as u32,
                GAA_FLAG_INCLUDE_GATEWAYS,
                None,
                Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                &mut size,
            );
        }
        if r != 0 {
            return Network::Disconnected;
        }
        let mut best = Network::Disconnected;
        let mut p = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !p.is_null() {
            let a = &*p;
            if a.OperStatus == IfOperStatusUp && !a.FirstGatewayAddress.is_null() {
                let name = a.FriendlyName.to_string().unwrap_or_default();
                match a.IfType {
                    IF_TYPE_ETHERNET if best == Network::Disconnected => {
                        best = Network::Wired(name)
                    }
                    IF_TYPE_WIFI => best = Network::WiFi(name),
                    _ => {}
                }
            }
            p = a.Next;
        }
        best
    }
}
