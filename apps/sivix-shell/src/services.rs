//! System state for the top bar and Quick Settings, kept on a background MTA thread.
//!
//! Everything here can block (WinRT radio calls, DDC/CI brightness, WLAN), so the UI
//! thread only ever reads a snapshot. Changes arrive by *notification*, not polling:
//! audio volume callbacks, default-device changes, IP interface changes and effective
//! power-mode changes. Battery and dark-mode changes come in as window messages on the
//! UI thread, which forwards a refresh request.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

use sivix_platform::quick::{self, PowerMode, WifiLink};
use sivix_platform::system::{self, Network, RadioKindSimple};
use windows::core::{implement, Result, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    eConsole, eMultimedia, eRender, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SystemState {
    pub volume: Option<f32>,
    pub muted: bool,
    pub brightness: Option<f32>,
    pub wifi_radio: Option<bool>,
    pub bt_radio: Option<bool>,
    pub airplane: bool,
    pub network: Network,
    pub wifi: Option<WifiLink>,
    pub battery: Option<(u8, bool)>,
    pub power_mode: Option<PowerMode>,
    pub dark: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    All,
    Volume,
    Network,
    Radios,
    Battery,
    Power,
    Theme,
    Brightness,
}

pub enum Req {
    Refresh(What),
    SetVolume(f32),
    ToggleMute,
    SetBrightness(f32),
    SetWifi(bool),
    SetBluetooth(bool),
    SetAirplane(bool),
    SetPowerMode(PowerMode),
    SetDark(bool),
    Quit,
}

pub struct Services {
    pub tx: Sender<Req>,
    pub state: Arc<Mutex<SystemState>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Services {
    pub fn start(notify: HWND, notify_msg: u32, overlay_power: bool) -> Self {
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(SystemState::default()));
        let st = state.clone();
        let tx2 = tx.clone();
        let target = notify.0 as isize;
        let thread = std::thread::Builder::new()
            .name("sivix-services".into())
            .spawn(move || run(rx, tx2, st, target, notify_msg, overlay_power))
            .ok();
        let _ = tx.send(Req::Refresh(What::All));
        Self { tx, state, thread }
    }

    pub fn send(&self, r: Req) {
        let _ = self.tx.send(r);
    }

    pub fn snapshot(&self) -> SystemState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

impl Drop for Services {
    fn drop(&mut self) {
        let _ = self.tx.send(Req::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// --- COM callbacks -------------------------------------------------------------

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeCb {
    tx: Sender<Req>,
    state: Arc<Mutex<SystemState>>,
    target: isize,
    msg: u32,
}

impl IAudioEndpointVolumeCallback_Impl for VolumeCb_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        if let Some(d) = unsafe { data.as_ref() } {
            if let Ok(mut s) = self.state.lock() {
                s.volume = Some(d.fMasterVolume);
                s.muted = d.bMuted.as_bool();
            }
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(self.target as *mut _)),
                    self.msg,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        } else {
            let _ = self.tx.send(Req::Refresh(What::Volume));
        }
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct DeviceCb {
    tx: Sender<Req>,
}

impl IMMNotificationClient_Impl for DeviceCb_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && (role == eConsole || role == eMultimedia) {
            let _ = self.tx.send(Req::Refresh(What::Volume));
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

// --- Other notifications ------------------------------------------------------

static NET_TX: Mutex<Option<Sender<Req>>> = Mutex::new(None);

unsafe extern "system" fn on_ip_change(
    _ctx: *const core::ffi::c_void,
    _row: *const windows::Win32::NetworkManagement::IpHelper::MIB_IPINTERFACE_ROW,
    _kind: windows::Win32::NetworkManagement::IpHelper::MIB_NOTIFICATION_TYPE,
) {
    if let Ok(g) = NET_TX.lock() {
        if let Some(tx) = g.as_ref() {
            let _ = tx.send(Req::Refresh(What::Network));
        }
    }
}

unsafe extern "system" fn on_power_mode(
    _mode: windows::Win32::System::Power::EFFECTIVE_POWER_MODE,
    _ctx: *const core::ffi::c_void,
) {
    if let Ok(g) = NET_TX.lock() {
        if let Some(tx) = g.as_ref() {
            let _ = tx.send(Req::Refresh(What::Power));
        }
    }
}

// --- The thread -----------------------------------------------------------------

struct Audio {
    endpoint: IAudioEndpointVolume,
    cb: IAudioEndpointVolumeCallback,
}

fn bind_audio(
    enumerator: &IMMDeviceEnumerator,
    cb: &IAudioEndpointVolumeCallback,
) -> Option<Audio> {
    unsafe {
        let dev = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .ok()?;
        let endpoint: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None).ok()?;
        endpoint.RegisterControlChangeNotify(cb).ok()?;
        Some(Audio {
            endpoint,
            cb: cb.clone(),
        })
    }
}

fn run(
    rx: Receiver<Req>,
    tx: Sender<Req>,
    state: Arc<Mutex<SystemState>>,
    target: isize,
    msg: u32,
    overlay_power: bool,
) {
    system::com_init_mta();
    *NET_TX.lock().unwrap() = Some(tx.clone());
    let notify = || unsafe {
        let _ = PostMessageW(Some(HWND(target as *mut _)), msg, WPARAM(0), LPARAM(0));
    };

    // Audio: volume callback + default-device callback.
    let enumerator: Option<IMMDeviceEnumerator> =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() };
    let vol_cb: IAudioEndpointVolumeCallback = VolumeCb {
        tx: tx.clone(),
        state: state.clone(),
        target,
        msg,
    }
    .into();
    let dev_cb: IMMNotificationClient = DeviceCb { tx: tx.clone() }.into();
    if let Some(e) = &enumerator {
        unsafe {
            let _ = e.RegisterEndpointNotificationCallback(&dev_cb);
        }
    }
    let mut audio = enumerator.as_ref().and_then(|e| bind_audio(e, &vol_cb));

    // Network and power-mode notifications.
    let mut ip_handle = windows::Win32::Foundation::HANDLE::default();
    unsafe {
        let _ = windows::Win32::NetworkManagement::IpHelper::NotifyIpInterfaceChange(
            windows::Win32::Networking::WinSock::AF_UNSPEC,
            Some(on_ip_change),
            None,
            0,
            &mut ip_handle,
        );
    }
    let mut power_reg: *mut core::ffi::c_void = std::ptr::null_mut();
    unsafe {
        let _ = windows::Win32::System::Power::PowerRegisterForEffectivePowerModeNotifications(
            windows::Win32::System::Power::EFFECTIVE_POWER_MODE_V2,
            Some(on_power_mode),
            None,
            &mut power_reg,
        );
    }

    // Radio states saved when Airplane Mode turned them off.
    let mut before_airplane: Option<(bool, bool)> = None;

    let refresh = |what: What, audio: &Option<Audio>, s: &mut SystemState| {
        let all = what == What::All;
        if all || what == What::Volume {
            if let Some(a) = audio {
                unsafe {
                    s.volume = a.endpoint.GetMasterVolumeLevelScalar().ok();
                    s.muted = a.endpoint.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                }
            } else {
                s.volume = None;
            }
        }
        if all || what == What::Network {
            s.network = system::network();
            s.wifi = if matches!(s.network, Network::WiFi(_)) {
                quick::wifi_link()
            } else {
                None
            };
        }
        if all || what == What::Radios {
            let (w, b) = system::radio_states();
            s.wifi_radio = w;
            s.bt_radio = b;
        }
        if all || what == What::Battery {
            s.battery = sivix_platform::sys::battery();
        }
        if all || what == What::Power {
            s.power_mode = quick::power_mode(overlay_power);
        }
        if all || what == What::Theme {
            s.dark = quick::dark_style();
        }
        if all || what == What::Brightness {
            s.brightness = system::brightness();
        }
    };

    let publish = |f: &dyn Fn(&mut SystemState)| {
        let mut snap = state.lock().map(|s| s.clone()).unwrap_or_default();
        f(&mut snap);
        if let Ok(mut s) = state.lock() {
            *s = snap;
        }
        notify();
    };

    while let Ok(first) = rx.recv() {
        // Drain the queue; for sliders only the latest value matters.
        let mut batch = vec![first];
        while let Ok(r) = rx.try_recv() {
            batch.push(r);
        }
        let mut last_volume = None;
        let mut last_brightness = None;
        let mut refreshes: Vec<What> = Vec::new();
        for r in batch {
            match r {
                Req::Quit => {
                    cleanup(&audio, &enumerator, &dev_cb, ip_handle, power_reg);
                    return;
                }
                Req::SetVolume(v) => last_volume = Some(v),
                Req::SetBrightness(v) => last_brightness = Some(v),
                Req::Refresh(w) => {
                    if w == What::Volume {
                        // Default device may have changed: rebind the callback.
                        if let Some(a) = audio.take() {
                            unsafe {
                                let _ = a.endpoint.UnregisterControlChangeNotify(&a.cb);
                            }
                        }
                        audio = enumerator.as_ref().and_then(|e| bind_audio(e, &vol_cb));
                    }
                    if !refreshes.contains(&w) {
                        refreshes.push(w);
                    }
                }
                Req::ToggleMute => {
                    if let Some(a) = &audio {
                        unsafe {
                            let m = a.endpoint.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                            let _ = a.endpoint.SetMute(!m, std::ptr::null());
                        }
                    }
                }
                Req::SetWifi(on) => {
                    system::set_radio(RadioKindSimple::WiFi, on);
                    refreshes.push(What::Radios);
                    refreshes.push(What::Network);
                }
                Req::SetBluetooth(on) => {
                    system::set_radio(RadioKindSimple::Bluetooth, on);
                    refreshes.push(What::Radios);
                }
                Req::SetAirplane(on) => {
                    let (w, b) = system::radio_states();
                    if on {
                        before_airplane = Some((w.unwrap_or(false), b.unwrap_or(false)));
                        system::set_radio(RadioKindSimple::WiFi, false);
                        system::set_radio(RadioKindSimple::Bluetooth, false);
                    } else {
                        let (w0, b0) = before_airplane.take().unwrap_or((true, true));
                        system::set_radio(RadioKindSimple::WiFi, w0);
                        system::set_radio(RadioKindSimple::Bluetooth, b0);
                    }
                    publish(&|s| s.airplane = on);
                    refreshes.push(What::Radios);
                }
                Req::SetPowerMode(m) => {
                    quick::set_power_mode(m, overlay_power);
                    refreshes.push(What::Power);
                }
                Req::SetDark(d) => {
                    quick::set_dark_style(d);
                    refreshes.push(What::Theme);
                }
            }
        }
        if let Some(v) = last_volume {
            if let Some(a) = &audio {
                unsafe {
                    let _ = a
                        .endpoint
                        .SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null());
                    if v > 0.0 {
                        let _ = a.endpoint.SetMute(false, std::ptr::null());
                    }
                }
            }
        }
        if let Some(v) = last_brightness {
            system::set_brightness(v);
            publish(&|s| s.brightness = Some(v));
        }
        if !refreshes.is_empty() {
            let mut snap = state.lock().map(|s| s.clone()).unwrap_or_default();
            for w in &refreshes {
                refresh(*w, &audio, &mut snap);
            }
            // Radios all off ⇒ show Airplane as on even if set elsewhere.
            if refreshes.contains(&What::Radios) || refreshes.contains(&What::All) {
                snap.airplane = snap.wifi_radio != Some(true)
                    && snap.bt_radio != Some(true)
                    && (snap.wifi_radio.is_some() || snap.bt_radio.is_some());
            }
            if let Ok(mut s) = state.lock() {
                *s = snap;
            }
            notify();
        }
    }
}

fn cleanup(
    audio: &Option<Audio>,
    enumerator: &Option<IMMDeviceEnumerator>,
    dev_cb: &IMMNotificationClient,
    ip: windows::Win32::Foundation::HANDLE,
    power: *mut core::ffi::c_void,
) {
    unsafe {
        if let Some(a) = audio {
            let _ = a.endpoint.UnregisterControlChangeNotify(&a.cb);
        }
        if let Some(e) = enumerator {
            let _ = e.UnregisterEndpointNotificationCallback(dev_cb);
        }
        if !ip.is_invalid() {
            let _ = windows::Win32::NetworkManagement::IpHelper::CancelMibChangeNotify2(ip);
        }
        if !power.is_null() {
            let _ =
                windows::Win32::System::Power::PowerUnregisterFromEffectivePowerModeNotifications(
                    power,
                );
        }
    }
    *NET_TX.lock().unwrap() = None;
}
