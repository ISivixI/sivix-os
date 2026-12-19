//! SHA-256 through Windows CNG (BCrypt), so verifying mirage.exe costs no dependency.

use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};

pub fn sha256(data: &[u8]) -> Option<[u8; 32]> {
    let mut out = [0u8; 32];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    status.is_ok().then_some(out)
}

pub fn sha256_hex(data: &[u8]) -> Option<String> {
    sha256(data).map(|d| d.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn file_sha256_hex(path: &std::path::Path) -> Option<String> {
    sha256_hex(&std::fs::read(path).ok()?)
}
