//! Update logic that needs no Windows: reading GitHub's "latest release" answer, comparing
//! versions and choosing what to download. Sivix OS only ever READS from GitHub.

use serde_json::Value;

pub const REPO: &str = "ISivixI/sivix-os";
pub const API_URL: &str = "https://api.github.com/repos/ISivixI/sivix-os/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/ISivixI/sivix-os/releases";
/// A release asset is only downloaded from this repository's own release downloads.
pub const DOWNLOAD_PREFIX: &str = "https://github.com/ISivixI/sivix-os/releases/download/";
/// The version this build was made as.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// What a check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// The git tag, for example `v0.2.1`.
    pub tag: String,
    /// The tag without a leading `v`.
    pub version: String,
    pub asset_name: String,
    pub url: String,
    pub size: u64,
    /// Lower-case hex SHA-256 of the asset, when GitHub reports one.
    pub sha256: Option<String>,
    pub page: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckError {
    /// The repository has no published release yet.
    NoRelease,
    /// A release exists but carries nothing we know how to install.
    NoAsset(String),
    Bad(String),
}

impl CheckError {
    pub fn text(&self) -> String {
        match self {
            CheckError::NoRelease => "No release has been published yet.".into(),
            CheckError::NoAsset(t) => format!("Release {t} has no Sivix OS download attached."),
            CheckError::Bad(e) => e.clone(),
        }
    }
}

/// `v1.2.3`, `1.2` or `1.2.3-beta` → (1, 2, 3). Anything after a `-` or `+` is ignored.
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().map(|p| p.parse().ok()).unwrap_or(Some(0))?;
    let patch = parts.next().map(|p| p.parse().ok()).unwrap_or(Some(0))?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

/// Reads the body of `GET /repos/…/releases/latest`.
pub fn parse_release(json: &str) -> Result<Release, CheckError> {
    let v: Value = serde_json::from_str(json).map_err(|_| CheckError::Bad("GitHub sent something unexpected.".into()))?;
    let obj = v.as_object().ok_or_else(|| CheckError::Bad("GitHub sent something unexpected.".into()))?;
    if obj.get("tag_name").is_none() {
        let msg = obj.get("message").and_then(Value::as_str).unwrap_or("");
        return Err(if msg.eq_ignore_ascii_case("not found") {
            CheckError::NoRelease
        } else if msg.to_lowercase().contains("rate limit") {
            CheckError::Bad("GitHub is limiting requests from this network. Try again in a little while.".into())
        } else {
            CheckError::Bad("GitHub sent something unexpected.".into())
        });
    }
    let tag = obj["tag_name"].as_str().unwrap_or("").to_string();
    if parse_version(&tag).is_none() {
        return Err(CheckError::Bad(format!("The latest release is tagged '{tag}', which isn't a version number.")));
    }
    let page = obj
        .get("html_url")
        .and_then(Value::as_str)
        .filter(|u| u.starts_with("https://github.com/"))
        .unwrap_or(RELEASES_PAGE)
        .to_string();
    let assets = obj.get("assets").and_then(Value::as_array).cloned().unwrap_or_default();
    // SivixOS.zip is what we publish; a bare SivixOS.exe is accepted too.
    let pick = |name: &str| {
        assets.iter().find(|a| {
            a.get("name").and_then(Value::as_str).is_some_and(|n| n.eq_ignore_ascii_case(name))
        })
    };
    let asset = pick("SivixOS.zip").or_else(|| pick("SivixOS.exe")).ok_or_else(|| CheckError::NoAsset(tag.clone()))?;
    let url = asset.get("browser_download_url").and_then(Value::as_str).unwrap_or("").to_string();
    if !url.starts_with(DOWNLOAD_PREFIX) {
        return Err(CheckError::Bad("The download link isn't from the Sivix OS repository, so it was ignored.".into()));
    }
    let sha256 = asset
        .get("digest")
        .and_then(Value::as_str)
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()))
        .map(|h| h.to_lowercase());
    Ok(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        tag,
        asset_name: asset.get("name").and_then(Value::as_str).unwrap_or("SivixOS.zip").to_string(),
        url,
        size: asset.get("size").and_then(Value::as_u64).unwrap_or(0),
        sha256,
        page,
    })
}

pub fn size_text(bytes: u64) -> String {
    if bytes == 0 {
        String::new()
    } else {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "tag_name": "v0.3.0", "html_url": "https://github.com/ISivixI/sivix-os/releases/tag/v0.3.0",
      "assets": [
        {"name": "notes.txt", "browser_download_url": "https://github.com/ISivixI/sivix-os/releases/download/v0.3.0/notes.txt", "size": 5},
        {"name": "SivixOS.zip", "size": 10640000,
         "browser_download_url": "https://github.com/ISivixI/sivix-os/releases/download/v0.3.0/SivixOS.zip",
         "digest": "sha256:ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789"}
      ]}"#;

    #[test]
    fn versions_compare_by_number_not_text() {
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("v0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
        assert!(!is_newer("nonsense", "0.2.0"));
        assert_eq!(parse_version("v1.2"), Some((1, 2, 0)));
        assert_eq!(parse_version("2.0.1-beta.3"), Some((2, 0, 1)));
        assert_eq!(parse_version("1.2.3.4"), None);
    }

    #[test]
    fn picks_the_zip_and_reads_its_hash() {
        let r = parse_release(SAMPLE).unwrap();
        assert_eq!(r.version, "0.3.0");
        assert_eq!(r.asset_name, "SivixOS.zip");
        assert_eq!(r.size, 10_640_000);
        assert_eq!(r.sha256.as_deref(), Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789"));
    }

    #[test]
    fn no_release_is_its_own_case() {
        assert_eq!(parse_release(r#"{"message":"Not Found"}"#), Err(CheckError::NoRelease));
    }

    #[test]
    fn a_release_without_our_download_is_reported() {
        let j = r#"{"tag_name":"v1.0.0","assets":[]}"#;
        assert_eq!(parse_release(j), Err(CheckError::NoAsset("v1.0.0".into())));
    }

    #[test]
    fn downloads_from_other_places_are_refused() {
        let j = r#"{"tag_name":"v1.0.0","assets":[{"name":"SivixOS.zip","size":1,"browser_download_url":"https://evil.example/SivixOS.zip"}]}"#;
        assert!(matches!(parse_release(j), Err(CheckError::Bad(_))));
    }

    #[test]
    fn junk_does_not_panic() {
        assert!(parse_release("").is_err());
        assert!(parse_release("[]").is_err());
        assert!(parse_release(r#"{"tag_name":"latest"}"#).is_err());
    }
}
