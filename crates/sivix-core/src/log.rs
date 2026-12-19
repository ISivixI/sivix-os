//! A small append-only log at %LOCALAPPDATA%\SivixOS\sivix.log, capped at ~128 KB.
//! Used for crash diagnosis (the watchdog writes here too). No timestamps library:
//! seconds since the Unix epoch are enough to correlate events.

use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 128 * 1024;

pub fn line(msg: &str) {
    let path = crate::local_dir().join("sivix.log");
    if std::fs::metadata(&path)
        .map(|m| m.len() > MAX_BYTES)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(&path, path.with_extension("log.old"));
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "{secs} [{}] {msg}", std::process::id());
    }
}
