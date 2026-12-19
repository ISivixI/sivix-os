//! Checking GitHub for a newer Sivix OS and installing it. Everything here only READS from
//! GitHub: it asks for the latest release and downloads that release's SivixOS.zip.
//!
//! Network work uses `curl.exe` and `tar.exe`, which ship with Windows 10 and 11, on worker
//! threads; results come back to the window as `WM_UPDATE`.

use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use sivix_core::update::{self, CheckError, Release};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_UPDATE: u32 = WM_APP + 5;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What the Updates page and the home banner show.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum UpdateState {
    #[default]
    Unknown,
    Checking,
    UpToDate,
    Available(Release),
    Downloading(Release),
    Installing(Release),
    NoRelease,
    Failed(String),
}

impl UpdateState {
    pub fn busy(&self) -> bool {
        matches!(self, UpdateState::Checking | UpdateState::Downloading(_) | UpdateState::Installing(_))
    }

    /// One line for the page and the banner.
    pub fn line(&self) -> String {
        let cur = update::CURRENT;
        match self {
            UpdateState::Unknown => format!("You have {cur}. Not checked yet."),
            UpdateState::Checking => format!("You have {cur}. Checking GitHub…"),
            UpdateState::UpToDate => format!("You have {cur}, the latest version."),
            UpdateState::Available(r) => {
                let size = update::size_text(r.size);
                let size = if size.is_empty() { String::new() } else { format!(" ({size})") };
                format!("Version {} is ready to install{size}. You have {cur}.", r.version)
            }
            UpdateState::Downloading(r) => format!("Downloading {}…", r.version),
            UpdateState::Installing(r) => format!("Installing {}. Sivix OS will restart in a moment.", r.version),
            UpdateState::NoRelease => format!("You have {cur}. No release has been published on GitHub yet."),
            UpdateState::Failed(e) => format!("Couldn't update: {e}"),
        }
    }
}

pub enum Event {
    Checked(Result<Release, CheckError>),
    Staged(Result<PathBuf, String>),
}

static INBOX: Mutex<Vec<Event>> = Mutex::new(Vec::new());

pub fn drain() -> Vec<Event> {
    INBOX.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default()
}

fn post(hwnd: isize, e: Event) {
    if let Ok(mut v) = INBOX.lock() {
        v.push(e);
    }
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut c_void)), WM_UPDATE, WPARAM(0), LPARAM(0));
    }
}

fn system_tool(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    let p = root.join("System32").join(name);
    if p.exists() {
        p
    } else {
        PathBuf::from(name)
    }
}

fn run(cmd: &mut Command) -> Result<std::process::Output, String> {
    cmd.creation_flags(CREATE_NO_WINDOW).output().map_err(|e| e.to_string())
}

pub fn spawn_check(hwnd: HWND) {
    let h = hwnd.0 as isize;
    std::thread::spawn(move || post(h, Event::Checked(fetch_latest())));
}

fn fetch_latest() -> Result<Release, CheckError> {
    let out = run(Command::new(system_tool("curl.exe")).args([
        "-sS",
        "-L",
        "--max-time",
        "20",
        "-H",
        "User-Agent: SivixOS-Updater",
        "-H",
        "Accept: application/vnd.github+json",
        update::API_URL,
    ]))
    .map_err(|_| CheckError::Bad("Windows' curl.exe wasn't found, so I can't reach GitHub.".into()))?;
    if !out.status.success() {
        return Err(CheckError::Bad("Couldn't reach GitHub. Check your internet connection.".into()));
    }
    update::parse_release(&String::from_utf8_lossy(&out.stdout))
}

pub fn spawn_stage(hwnd: HWND, release: Release) {
    let h = hwnd.0 as isize;
    std::thread::spawn(move || {
        let r = stage(&release);
        if let Err(e) = &r {
            sivix_core::log::line(&format!("update: {e}"));
        }
        post(h, Event::Staged(r));
    });
}

/// Downloads the release into `%LOCALAPPDATA%\SivixOS\update`, checks it, and returns the
/// path of the new SivixOS.exe.
fn stage(rel: &Release) -> Result<PathBuf, String> {
    let dir = sivix_core::local_dir().join("update");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't make a folder for the download ({e})"))?;
    let file = dir.join(&rel.asset_name);
    sivix_core::log::line(&format!("update: downloading {} ({})", rel.url, rel.tag));
    let out = run(Command::new(system_tool("curl.exe")).args([
        "-sS",
        "-f",
        "-L",
        "--max-time",
        "900",
        "-H",
        "User-Agent: SivixOS-Updater",
        "-o",
    ]).arg(&file).arg(&rel.url))
    .map_err(|_| "Windows' curl.exe wasn't found".to_string())?;
    if !out.status.success() {
        return Err("the download didn't finish. Check your internet connection and try again".into());
    }
    if let Some(want) = &rel.sha256 {
        let got = sivix_platform::hash::file_sha256_hex(&file).unwrap_or_default();
        if &got != want {
            let _ = std::fs::remove_file(&file);
            return Err("the download doesn't match the checksum GitHub lists for it, so it was thrown away".into());
        }
    }
    let exe = if rel.asset_name.to_lowercase().ends_with(".zip") {
        unzip_exe(&file, &dir)?
    } else {
        file
    };
    check_exe(&exe)?;
    Ok(exe)
}

fn unzip_exe(zip: &Path, dir: &Path) -> Result<PathBuf, String> {
    let into = dir.join("new");
    let _ = std::fs::create_dir_all(&into);
    let tar = run(Command::new(system_tool("tar.exe")).arg("-xf").arg(zip).arg("-C").arg(&into).arg("SivixOS.exe"));
    let exe = into.join("SivixOS.exe");
    if tar.map(|o| o.status.success()).unwrap_or(false) && exe.exists() {
        return Ok(exe);
    }
    // Older Windows: PowerShell can unzip too.
    let cmd = format!(
        "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
        zip.display().to_string().replace('\'', "''"),
        into.display().to_string().replace('\'', "''")
    );
    let _ = run(Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", &cmd]));
    if exe.exists() {
        Ok(exe)
    } else {
        Err("the download didn't contain SivixOS.exe".into())
    }
}

/// Cheap sanity check before an exe replaces the installed one.
fn check_exe(exe: &Path) -> Result<(), String> {
    use std::io::Read;
    let mut f = std::fs::File::open(exe).map_err(|_| "the new SivixOS.exe couldn't be read".to_string())?;
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut head = [0u8; 2];
    let _ = f.read_exact(&mut head);
    if len < 1_000_000 || &head != b"MZ" {
        return Err("the downloaded SivixOS.exe doesn't look like a program, so it wasn't installed".into());
    }
    Ok(())
}

/// Starts the new exe in "replace the installed copy" mode. Returns false if it couldn't.
pub fn launch_apply(new_exe: &Path, installed: &Path) -> bool {
    Command::new(new_exe)
        .arg("--apply-update")
        .arg(installed)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .is_ok()
}
