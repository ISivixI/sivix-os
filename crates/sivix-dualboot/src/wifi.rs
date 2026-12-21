//! Letting go of the Wi-Fi card while Linux has the PC.
//!
//! Windows only. A Wi-Fi card that was in use when Windows hibernated can be missing
//! altogether in Linux, so it is disabled just before and enabled again on resume. The
//! disable is deliberately not persistent: a restart undoes it even if Windows never
//! resumes, so the card cannot be left off.

use std::time::Duration;

use windows::core::{GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Disable_DevNode, CM_Enable_DevNode, CM_Locate_DevNodeW, CM_DISABLE_UI_NOT_OK,
    CM_LOCATE_DEVNODE_NORMAL, CR_SUCCESS,
};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WiFi::{
    WlanCloseHandle, WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WLAN_INTERFACE_INFO,
    WLAN_INTERFACE_INFO_LIST,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};

use sivix_core::log;

/// The device class of network adapters, under which each connection names its device.
const NETWORK: &str =
    r"SYSTEM\CurrentControlSet\Control\Network\{4D36E972-E325-11CE-BFC1-08002BE10318}";

/// The cards this switch disabled, by device instance id.
pub struct Parked(Vec<String>);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The interface ids of the Wi-Fi adapters that are enabled now.
fn interfaces() -> Vec<GUID> {
    let mut found = Vec::new();
    let mut version = 0u32;
    let mut client = HANDLE::default();
    unsafe {
        if WlanOpenHandle(2, None, &mut version, &mut client) != 0 {
            return found;
        }
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(client, None, &mut list) == 0 && !list.is_null() {
            let first = std::ptr::addr_of!((*list).InterfaceInfo) as *const WLAN_INTERFACE_INFO;
            for i in 0..(*list).dwNumberOfItems as usize {
                found.push((*first.add(i)).InterfaceGuid);
            }
            WlanFreeMemory(list as *const _);
        }
        let _ = WlanCloseHandle(client, None);
    }
    found
}

/// The PCI device behind an interface. USB adapters are left alone.
fn device_of(g: &GUID) -> Option<String> {
    let d = g.data4;
    let key = wide(&format!(
        r"{NETWORK}\{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}\Connection",
        g.data1, g.data2, g.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]
    ));
    let value = wide("PnpInstanceID");
    let mut data = [0u16; 512];
    let mut size = std::mem::size_of_val(&data) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(data.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    if status.0 != 0 {
        return None;
    }
    let id = String::from_utf16_lossy(&data[..size as usize / 2]);
    let id = id.trim_end_matches('\0').to_string();
    id.to_ascii_uppercase().starts_with(r"PCI\").then_some(id)
}

fn node(id: &str) -> Option<u32> {
    let id = wide(id);
    let mut node = 0u32;
    let found = unsafe {
        CM_Locate_DevNodeW(&mut node, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_NORMAL)
    };
    (found == CR_SUCCESS).then_some(node)
}

/// Disables the Wi-Fi card. A failure is logged and does not stop the switch.
pub fn park() -> Parked {
    let mut parked = Vec::new();
    for id in interfaces().iter().filter_map(device_of) {
        let Some(node) = node(&id) else { continue };
        let result = unsafe { CM_Disable_DevNode(node, CM_DISABLE_UI_NOT_OK) };
        if result == CR_SUCCESS {
            log::line(&format!("dualboot: Wi-Fi off for Linux ({id})"));
            parked.push(id);
        } else {
            log::line(&format!("dualboot: couldn't release Wi-Fi ({id}), error {}", result.0));
        }
    }
    Parked(parked)
}

/// Enables whatever [`park`] disabled.
pub fn restore(parked: Parked) {
    for id in parked.0 {
        // The bus can take a moment to answer straight after a resume.
        let back = (0..10).any(|attempt| {
            if attempt > 0 {
                std::thread::sleep(Duration::from_secs(1));
            }
            node(&id).is_some_and(|n| unsafe { CM_Enable_DevNode(n, 0) } == CR_SUCCESS)
        });
        if back {
            log::line(&format!("dualboot: Wi-Fi back on ({id})"));
        } else {
            log::line(&format!("dualboot: Wi-Fi did not come back ({id}); a restart enables it"));
        }
    }
}
