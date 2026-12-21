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
    // Mirrors fail or lag now and then, so one bad listing isn't the last word.
    let mut result = resolve_once(distro);
    for wait in [2, 5] {
        if result.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(wait));
        result = resolve_once(distro);
    }
    result
}

fn resolve_once(distro: &Distro) -> Result<Found, String> {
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

/// The checksum and optional exact byte count published by the mirror.
pub fn expected_image(found: &Found) -> Result<(String, Option<u64>), String> {
    let sums = fetch_text(&found.checksum_url)?;
    let hash = iso::checksum_for(&found.file_name, &sums).ok_or_else(|| {
        format!("{} isn't listed in the checksum file", found.file_name)
    })?;
    Ok((hash, checksum_bytes(&found.file_name, &sums)))
}

/// The SHA-256 the mirror says the image must have.
pub fn expected_hash(found: &Found) -> Result<String, String> {
    expected_image(found).map(|(hash, _)| hash)
}

/// Fedora's checksum manifests can include a comment with the exact ISO size.
fn checksum_bytes(file: &str, sums: &str) -> Option<u64> {
    sums.lines().find_map(|line| {
        let (name, size) = line.trim().strip_prefix('#')?.trim().split_once(':')?;
        if name.trim() != file {
            return None;
        }
        size.trim().strip_suffix(" bytes")?.trim().parse::<u64>().ok().filter(|n| *n > 0)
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
    download_with_size(found, expect, None, progress, cancel)
}

/// A mirror's published size takes precedence over an unavailable response size.
/// The checksum is still the only test that authenticates the downloaded bytes.
pub fn download_with_size(
    found: &Found,
    expect: &str,
    published_size: Option<u64>,
    progress: &dyn Fn(u64, u64),
    cancel: &dyn Fn() -> bool,
) -> Result<PathBuf, String> {
    let dir = cache_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't make {}: {e}", dir.display()))?;
    let path = dir.join(&found.file_name);

    // Already here and already right: nothing to do.
    if path.exists() && file_hash(&path).map(|h| h == expect).unwrap_or(false) {
        log::line(&format!("dualboot: {} is already downloaded", found.file_name));
        if let Ok(meta) = std::fs::metadata(&path) {
            progress(meta.len(), meta.len());
        }
        return Ok(path);
    }

    log::line(&format!("dualboot: downloading {}", found.iso_url));
    // Capture the actual GET's response headers (including redirects and a
    // 206 Content-Range for resumed transfers), rather than relying on HEAD.
    let headers = DownloadHeaders::create(&dir);
    let existing = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    progress(existing, published_size.filter(|n| *n >= existing).unwrap_or(0));
    let mut command = Command::new(system_tool("curl.exe"));
    command.args([
            "-fL",
            "--proto",
            "=https",
            "-C",
            "-",
            "--retry",
            "3",
            "-o",
            &path.to_string_lossy(),
        ]);
    if let Some(headers) = &headers {
        command.arg("--dump-header").arg(&headers.0);
    }
    let mut child = command.arg(&found.iso_url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Windows' curl.exe wouldn't start: {e}"))?;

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
        let total = headers.as_ref().and_then(DownloadHeaders::total)
            .or(published_size).filter(|n| *n >= so_far).unwrap_or(0);
        progress(so_far, total);
        std::thread::sleep(std::time::Duration::from_millis(500));
    }

    // Always report the actual complete file size, even when the server used
    // chunked transfer encoding or omitted a length. The UI can now show 100%.
    let size = std::fs::metadata(&path).map_err(|e| format!("couldn't measure the downloaded image: {e}"))?.len();
    progress(size, size);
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

/// A unique temporary header file owned by this download, removed on exit.
struct DownloadHeaders(PathBuf);

impl DownloadHeaders {
    fn create(dir: &Path) -> Option<Self> {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
        let path = dir.join(format!(".sivix-{}-{stamp}.headers", std::process::id()));
        std::fs::OpenOptions::new().write(true).create_new(true).open(&path).ok()?;
        Some(Self(path))
    }

    fn total(&self) -> Option<u64> {
        if std::fs::metadata(&self.0).ok()?.len() > 1024 * 1024 {
            return None;
        }
        let bytes = std::fs::read(&self.0).ok()?;
        http_total(&String::from_utf8_lossy(&bytes))
    }
}

impl Drop for DownloadHeaders {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Only the last complete successful response counts, never a redirect's
/// length or the remaining byte count of a resumed transfer.
fn http_total(headers: &str) -> Option<u64> {
    let mut status = None;
    let mut lengths = Vec::<u64>::new();
    let mut range = None;
    let mut chunked = false;
    let mut complete = None;
    for line in headers.lines().map(|s| s.trim_end_matches('\r')) {
        if let Some(rest) = line.strip_prefix("HTTP/") {
            status = rest.split_whitespace().nth(1).and_then(|s| s.parse::<u16>().ok());
            lengths.clear();
            range = None;
            chunked = false;
            complete = None;
        } else if line.is_empty() {
            if let Some(code) = status.take() {
                complete = match code {
                    206 => range,
                    200 if !chunked => lengths.first().copied()
                        .filter(|n| *n > 0 && lengths.iter().all(|v| v == n)),
                    _ => None,
                };
            }
        } else if status.is_some() {
            if let Some((key, value)) = line.split_once(':') {
                let value = value.trim();
                if key.eq_ignore_ascii_case("content-length") {
                    lengths.push(value.parse::<u64>().unwrap_or(0));
                } else if key.eq_ignore_ascii_case("content-range") {
                    range = range_total(value);
                } else if key.eq_ignore_ascii_case("transfer-encoding") {
                    chunked |= value.split(',').any(|v| v.trim().eq_ignore_ascii_case("chunked"));
                }
            }
        }
    }
    complete
}

fn range_total(value: &str) -> Option<u64> {
    let (unit, range) = value.split_once(' ')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (bounds, total) = range.split_once('/')?;
    let (start, end) = bounds.split_once('-')?;
    let (start, end, total) = (start.parse::<u64>().ok()?, end.parse::<u64>().ok()?, total.parse::<u64>().ok()?);
    (start <= end && end < total).then_some(total)
}

#[cfg(test)]
mod size_tests {
    use super::*;

    #[test]
    fn checksum_comment_is_exact_and_bound_to_the_image() {
        let sums = "# other.iso: 2400 bytes\n# Fedora.iso: 1200000000 bytes\n";
        assert_eq!(checksum_bytes("Fedora.iso", sums), Some(1_200_000_000));
        assert_eq!(checksum_bytes("missing.iso", sums), None);
    }

    #[test]
    fn final_get_length_not_redirect_length() {
        let headers = "HTTP/1.1 302 Found\r\nContent-Length: 123\r\n\r\nHTTP/2 200 OK\r\ncontent-length: 1258291200\r\n\r\n";
        assert_eq!(http_total(headers), Some(1_258_291_200));
    }

    #[test]
    fn resume_uses_full_content_range_not_remaining_bytes() {
        let headers = "HTTP/2 206 Partial Content\r\nContent-Length: 300\r\nContent-Range: bytes 700-999/1000\r\n\r\n";
        assert_eq!(http_total(headers), Some(1000));
        assert_eq!(http_total("HTTP/2 206 Partial Content\r\nContent-Length: 300\r\n\r\n"), None);
    }

    #[test]
    fn unknown_or_incomplete_headers_never_report_fake_totals() {
        assert_eq!(http_total("HTTP/2 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n"), None);
        assert_eq!(http_total("HTTP/2 200 OK\r\nContent-Length: 1000\r\n"), None);
        assert_eq!(http_total("HTTP/2 200 OK\r\nContent-Length: 1000\r\nContent-Length: 2000\r\n\r\n"), None);
        assert_eq!(range_total("bytes 900-1100/1000"), None);
    }
}
