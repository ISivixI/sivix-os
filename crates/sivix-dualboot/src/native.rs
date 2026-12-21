//! Volumes and partitions read straight from Windows. Windows only; nothing here writes.
//!
//! PowerShell's storage cmdlets answer the same questions, but took about twenty seconds
//! for one check on a real PC, which a switch cannot afford.

use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Ioctl::{
    DRIVE_LAYOUT_INFORMATION_EX, IOCTL_DISK_GET_DRIVE_LAYOUT_EX,
    IOCTL_DISK_GET_PARTITION_INFO_EX, IOCTL_STORAGE_GET_DEVICE_NUMBER, PARTITION_INFORMATION_EX,
    PARTITION_STYLE_GPT, STORAGE_DEVICE_NUMBER,
};
use windows::Win32::System::IO::DeviceIoControl;

/// The GPT type of an EFI system partition.
pub const ESP_TYPE: &str = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B";

const DRIVE_FIXED: u32 = 3;

pub struct Part {
    /// The GPT partition GUID, without braces.
    pub id: String,
    pub kind: String,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn text(g: &GUID) -> String {
    let d = g.data4;
    format!(
        "{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        g.data1, g.data2, g.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]
    )
}

/// The letter of the fixed volume with this label.
pub fn letter_by_label(label: &str) -> Option<char> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| mask & (1 << i) != 0).map(|i| (b'A' + i) as char).find(|letter| {
        let root = wide(&format!("{letter}:\\"));
        let root = PCWSTR(root.as_ptr());
        // Card readers and optical drives are never asked: an empty one can stall.
        if unsafe { GetDriveTypeW(root) } != DRIVE_FIXED {
            return false;
        }
        let mut name = [0u16; 261];
        unsafe { GetVolumeInformationW(root, Some(&mut name), None, None, None, None) }.is_ok()
            && String::from_utf16_lossy(&name)
                .trim_end_matches('\0')
                .eq_ignore_ascii_case(label)
    })
}

struct Device(HANDLE);

impl Device {
    /// Opened with no access rights: enough for these queries, and unable to change anything.
    fn open(path: &str) -> Option<Device> {
        let path = wide(path);
        unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }
        .ok()
        .map(Device)
    }

    fn query(&self, code: u32, out: *mut std::ffi::c_void, len: usize) -> bool {
        let mut got = 0u32;
        unsafe {
            DeviceIoControl(self.0, code, None, 0, Some(out), len as u32, Some(&mut got), None)
        }
        .is_ok()
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn part(info: &PARTITION_INFORMATION_EX) -> Option<Part> {
    if info.PartitionStyle != PARTITION_STYLE_GPT {
        return None;
    }
    // SAFETY: the style says the union holds the GPT form.
    let gpt = unsafe { info.Anonymous.Gpt };
    Some(Part { id: text(&gpt.PartitionId), kind: text(&gpt.PartitionType) })
}

/// The disk a volume is on, and its partition there.
pub fn partition(letter: char) -> Option<(u32, Part)> {
    let volume = Device::open(&format!(r"\\.\{letter}:"))?;
    let mut number = STORAGE_DEVICE_NUMBER::default();
    let mut info = PARTITION_INFORMATION_EX::default();
    if !volume.query(
        IOCTL_STORAGE_GET_DEVICE_NUMBER,
        &mut number as *mut _ as *mut _,
        std::mem::size_of_val(&number),
    ) || !volume.query(
        IOCTL_DISK_GET_PARTITION_INFO_EX,
        &mut info as *mut _ as *mut _,
        std::mem::size_of_val(&info),
    ) {
        return None;
    }
    Some((number.DeviceNumber, part(&info)?))
}

/// Every GPT partition on a disk.
pub fn partitions(disk: u32) -> Option<Vec<Part>> {
    let device = Device::open(&format!(r"\\.\PhysicalDrive{disk}"))?;
    // u64 keeps the buffer aligned for the structure read out of it; 64 KiB holds far more
    // than the 128 partitions GPT usually allows.
    let mut buffer = vec![0u64; 8192];
    let bytes = buffer.len() * 8;
    if !device.query(IOCTL_DISK_GET_DRIVE_LAYOUT_EX, buffer.as_mut_ptr() as *mut _, bytes) {
        return None;
    }
    let layout = buffer.as_ptr() as *const DRIVE_LAYOUT_INFORMATION_EX;
    // SAFETY: the call filled the buffer with a layout header and `PartitionCount` entries,
    // and the count is bounded by what fits.
    unsafe {
        let first = std::ptr::addr_of!((*layout).PartitionEntry) as *const PARTITION_INFORMATION_EX;
        let fits = (bytes - std::mem::size_of::<DRIVE_LAYOUT_INFORMATION_EX>())
            / std::mem::size_of::<PARTITION_INFORMATION_EX>();
        let count = ((*layout).PartitionCount as usize).min(fits);
        Some((0..count).filter_map(|i| part(&*first.add(i))).collect())
    }
}
