//! Fetching a distro image with the tools Windows already has.
//!
//! `curl.exe` and `certutil.exe` ship with Windows 11, which is why Sivix OS carries no
//! HTTP or hashing library — the updater does the same. `curl -C -` is also what gives
//! resume for free on a download that can be several gigabytes.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use sivix_core::log;

use crate::catalog::{Distro, Source};
use crate::iso::{self, Found, Hop};

const NO_WINDOW: u32 = 0x0800_0000;

fn system_tool(name: &str) -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32")
        .join(name)
}

/// A page or a checksum file. Capped, because these are small by nature and a mirror that
/// hands back something enormous is a mirror to walk away from.
fn fetch_text(url: &str) -> Result<String, String> {
    let out = Command::new(system_tool("curl.exe"))
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--max-time",
            "60",
            "--max-filesize",
            "4000000",
            url,
        ])
        .stdin(Stdio::null())
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| format!("Windows' curl.exe wouldn't start: {e}"))?;
    if !out.status.success() {
        return Err(format!("couldn't read {url}"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Turns a distro into the exact file to fetch and the checksum file that vouches for it.
pub fn resolve(distro: &Distro) -> Result<Found, String> {
    if let Some(found) = iso::fixed(distro) {
        return Ok(found);
    }
    match distro.source {
        Source::Index { url, path, iso: iso_pat, checksums } => {
            let mut at = url.to_string();
            for hop in iso::hops(path) {
                let entries = iso::listing(&fetch_text(&at)?);
                let step = match hop {
                    Hop::Newest => iso::newest_dir(&entries)
                        .ok_or_else(|| format!("no release directory under {at}"))?,
                    Hop::Named(name) => name.to_string(),
                };
                at = iso::join(&at, &step);
            }
            let entries = iso::listing(&fetch_text(&at)?);
            let file = iso::newest_file(&entries, iso_pat)
                .ok_or_else(|| format!("no image matching {iso_pat} under {at}"))?;
            let sums = iso::newest_file(&entries, checksums)
                .ok_or_else(|| format!("no checksum file under {at}"))?;
            Ok(Found {
                iso_url: iso::join(&at, &file),
                checksum_url: iso::join(&at, &sums),
                file_name: file,
            })
        }
        Source::GithubRelease { repo, iso: iso_pat, checksums } => {
            let json = fetch_text(&format!("https://api.github.com/repos/{repo}/releases/latest"))?;
            let (file_name, iso_url) = iso::github_asset(&json, iso_pat)
                .ok_or_else(|| format!("{repo}'s latest release has no {iso_pat}"))?;
            let checksum_url = iso::github_asset(&json, checksums)
                .map(|(_, u)| u)
                .ok_or_else(|| format!("{repo}'s latest release has no checksum file"))?;
            Ok(Found { iso_url, checksum_url, file_name })
        }
        Source::Fixed { .. } | Source::UserIso => {
            Err("this entry has no image to look up".into())
        }
    }
}

/// The SHA-256 the mirror says the image must have.
pub fn expected_hash(found: &Found) -> Result<String, String> {
    let sums = fetch_text(&found.checksum_url)?;
    iso::checksum_for(&found.file_name, &sums).ok_or_else(|| {
        format!("{} isn't listed in the checksum file", found.file_name)
    })
}

/// `certutil` streams the file rather than reading it into memory, which matters when the
/// file is several gigabytes.
pub fn file_hash(path: &Path) -> Result<String, String> {
    let out = Command::new(system_tool("certutil.exe"))
        .args(["-hashfile", &path.to_string_lossy(), "SHA256"])
        .stdin(Stdio::null())
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| format!("certutil wouldn't start: {e}"))?;
    iso::certutil_hash(&String::from_utf8_lossy(&out.stdout))
        .ok_or_else(|| "the file couldn't be hashed".to_string())
}

/// Where images are kept between attempts, so a resumed download finds its part file.
pub fn cache_dir() -> PathBuf {
    sivix_core::local_dir().join("iso")
}

/// Downloads the image, resuming if part of it is already there, and checks it against the
/// mirror's own checksum before handing it back. `progress` is called with
/// `(bytes so far, bytes expected)`; expected is 0 until the size is known.
pub fn download(
    found: &Found,
    expect: &str,
    progress: &dyn Fn(u64, u64),
    cancel: &dyn Fn() -> bool,
) -> Result<PathBuf, String> {
    let dir = cache_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't make {}: {e}", dir.display()))?;
    let path = dir.join(&found.file_name);

    // Already here and already right: nothing to do.
    if path.exists() && file_hash(&path).map(|h| h == expect).unwrap_or(false) {
        log::line(&format!("dualboot: {} is already downloaded", found.file_name));
        return Ok(path);
    }

    log::line(&format!("dualboot: downloading {}", found.iso_url));
    let mut child = Command::new(system_tool("curl.exe"))
        .args([
            "-fL",
            "--proto",
            "=https",
            "-C",
            "-",
            "--retry",
            "3",
            "-o",
            &path.to_string_lossy(),
            &found.iso_url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Windows' curl.exe wouldn't start: {e}"))?;

    let total = content_length(&found.iso_url).unwrap_or(0);
    loop {
        if cancel() {
            let _ = child.kill();
            return Err("the download was stopped. The part already fetched is kept.".into());
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return Err("the download didn't finish".into()),
            Ok(None) => {}
            Err(e) => return Err(format!("the download couldn't be watched: {e}")),
        }
        let so_far = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        progress(so_far, total);
        std::thread::sleep(std::time::Duration::from_millis(500));
    }

    let got = file_hash(&path)?;
    if got != expect {
        // A wrong file is never kept: a resumed download would only extend it.
        let _ = std::fs::remove_file(&path);
        return Err(format!(
            "the downloaded image doesn't match the checksum the mirror published, so it was deleted (expected {}…, got {}…)",
            expect.chars().take(8).collect::<String>(),
            got.chars().take(8).collect::<String>()
        ));
    }
    log::line(&format!("dualboot: {} downloaded and verified", found.file_name));
    Ok(path)
}

/// How big the download is, from the server's own headers. Best effort: the progress bar
/// simply has no total without it.
fn content_length(url: &str) -> Option<u64> {
    let out = Command::new(system_tool("curl.exe"))
        .args(["-fsIL", "--proto", "=https", "--max-time", "30", "-o", "NUL", "-w", "%{size_download}\n%{header_json}", url])
        .stdin(Stdio::null())
        .creation_flags(NO_WINDOW)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let json: serde_json::Value = serde_json::from_str(text.lines().last()?).ok()?;
    json.get("content-length")?
        .as_array()?
        .first()?
        .as_str()?
        .parse()
        .ok()
}
