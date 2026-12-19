//! Small live readings for the desktop widgets: CPU, memory, disk, what's playing,
//! the media keys, the user's unit system and a plain HTTPS GET (through the
//! `curl.exe` that ships with Windows 11, so the shell needs no HTTP library).

use sivix_core::widgets::NowPlaying;
use windows::core::HSTRING;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IMEASURE};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VIRTUAL_KEY,
};

fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

/// Busy fraction between two calls. The first call has nothing to compare with and
/// returns 0.
#[derive(Default)]
pub struct CpuSampler {
    last: Option<(u64, u64)>,
}

impl CpuSampler {
    pub fn sample(&mut self) -> f32 {
        let (mut idle, mut kernel, mut user) =
            (FILETIME::default(), FILETIME::default(), FILETIME::default());
        let ok = unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) };
        if ok.is_err() {
            return 0.0;
        }
        // Kernel time includes idle time.
        let total = ft(kernel) + ft(user);
        let idle = ft(idle);
        let out = match self.last {
            Some((li, lt)) if total > lt => {
                let dt = (total - lt) as f32;
                let di = idle.saturating_sub(li) as f32;
                (1.0 - di / dt).clamp(0.0, 1.0)
            }
            _ => 0.0,
        };
        self.last = Some((idle, total));
        out
    }
}

/// (used, total) physical memory in bytes.
pub fn memory() -> (u64, u64) {
    let mut m = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() {
        (m.ullTotalPhys.saturating_sub(m.ullAvailPhys), m.ullTotalPhys)
    } else {
        (0, 0)
    }
}

/// (used, total) bytes of a drive such as "C:\\".
pub fn disk(root: &str) -> (u64, u64) {
    let (mut free, mut total) = (0u64, 0u64);
    let ok = unsafe {
        GetDiskFreeSpaceExW(&HSTRING::from(root), None, Some(&mut total), Some(&mut free))
    };
    if ok.is_ok() {
        (total.saturating_sub(free), total)
    } else {
        (0, 0)
    }
}

/// True where the region setting is the US measurement system, which is what decides
/// Fahrenheit.
pub fn uses_us_units() -> bool {
    let mut buf = [0u16; 4];
    let n = unsafe {
        GetLocaleInfoEx(
            windows::core::PCWSTR::null(),
            LOCALE_IMEASURE,
            Some(&mut buf),
        )
    };
    n >= 2 && buf[0] == '1' as u16
}

/// What the system media controls say is playing. Blocks for a few ms; call it from a
/// worker thread, after COM is initialised on that thread.
pub fn now_playing() -> NowPlaying {
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };
    let go = || -> windows::core::Result<NowPlaying> {
        let mgr = Manager::RequestAsync()?.join()?;
        let s = mgr.GetCurrentSession()?;
        let props = s.TryGetMediaPropertiesAsync()?.join()?;
        let playing = s.GetPlaybackInfo()?.PlaybackStatus()? == Status::Playing;
        Ok(NowPlaying {
            title: props.Title()?.to_string_lossy(),
            artist: props.Artist()?.to_string_lossy(),
            playing,
        })
    };
    go().unwrap_or_default()
}

pub fn init_com_for_thread() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

#[derive(Clone, Copy)]
pub enum MediaKey {
    Previous,
    PlayPause,
    Next,
}

/// Press a media key, as the keyboard's own would; whichever app is playing answers.
pub fn media_key(k: MediaKey) {
    let vk = match k {
        MediaKey::Previous => 0xB1,
        MediaKey::PlayPause => 0xB3,
        MediaKey::Next => 0xB0,
    };
    let key = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        SendInput(&[key(false), key(true)], std::mem::size_of::<INPUT>() as i32);
    }
}

/// GET `url` and return the body, or None on any failure. Blocks up to ~12 s.
pub fn http_get(url: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("curl.exe")
        .args(["-s", "-f", "-L", "--max-time", "10", url])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}
