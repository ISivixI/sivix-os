//! Finding and checking a distro image.
//!
//! Mirrors publish a directory listing and a checksum file, and both have to be read to
//! turn "Ubuntu" into "this exact file, and the hash it must have". The reading is pure, so
//! it is tested here; fetching lives in `fetch`.

use crate::catalog::{matches, Distro, Source};

/// A file in a directory listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub is_dir: bool,
}

/// Pulls the hrefs out of an Apache/nginx style listing. Anything that isn't a plain name
/// in this directory — a parent link, a sort link, an absolute URL — is left out.
pub fn listing(html: &str) -> Vec<Listed> {
    let mut out: Vec<Listed> = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find("href=\"") {
        rest = &rest[at + 6..];
        let Some(end) = rest.find('"') else { break };
        let href = &rest[..end];
        rest = &rest[end + 1..];
        // Some servers write `./name`, or the whole path for a file.
        let href = href.strip_prefix("./").unwrap_or(href);
        let href = match href.rsplit_once('/') {
            Some((_, file)) if !file.is_empty() && (href.starts_with('/') || href.starts_with("https://")) => file,
            _ => href,
        };
        let name = href.trim_end_matches('/');
        let skip = name.is_empty()
            || name.starts_with('?')
            || name.starts_with('/')
            || name.starts_with('.')
            || name.contains("://")
            || name.contains('/');
        if skip {
            continue;
        }
        let entry = Listed { name: name.to_string(), is_dir: href.ends_with('/') };
        if !out.contains(&entry) {
            out.push(entry);
        }
    }
    out
}

/// Compares two names that start with a version, newest first. "24.04.2" beats "22.04.5",
/// and anything with a number beats a name without one.
fn version_key(name: &str) -> Vec<u64> {
    let mut parts = Vec::new();
    let mut digits = String::new();
    for c in name.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else if !digits.is_empty() {
            parts.push(digits.parse().unwrap_or(0));
            digits.clear();
        }
    }
    if !digits.is_empty() {
        parts.push(digits.parse().unwrap_or(0));
    }
    parts
}

/// The sub-directory to follow: the highest version. Names with no version at all, and the
/// ones mirrors use for things that aren't releases, are ignored.
pub fn newest_dir(entries: &[Listed]) -> Option<String> {
    const NOT_RELEASES: [&str; 6] = ["test", "daily", "dev", "pending", "pool", "archive"];
    entries
        .iter()
        .filter(|e| e.is_dir)
        .filter(|e| {
            let lower = e.name.to_ascii_lowercase();
            !NOT_RELEASES.iter().any(|w| lower.contains(w))
        })
        .filter(|e| !version_key(&e.name).is_empty())
        .max_by(|a, b| version_key(&a.name).cmp(&version_key(&b.name)))
        .map(|e| e.name.clone())
}

/// The file in a listing that a distro's pattern names, newest first when several match.
pub fn newest_file(entries: &[Listed], pattern: &str) -> Option<String> {
    entries
        .iter()
        .filter(|e| !e.is_dir && matches(pattern, &e.name))
        .max_by(|a, b| version_key(&a.name).cmp(&version_key(&b.name)))
        .map(|e| e.name.clone())
}

/// The SHA-256 a checksum file gives for one file name. Handles both the plain
/// `<hash>  <name>` form and the `SHA256 (<name>) = <hash>` form, and ignores the `*`
/// that marks a binary file.
pub fn checksum_for(file: &str, sums: &str) -> Option<String> {
    for line in sums.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("SHA256 (").or_else(|| line.strip_prefix("SHA256(")) {
            if let Some((name, hash)) = rest.split_once(") = ") {
                if name.trim() == file {
                    return hex32(hash);
                }
            }
            continue;
        }
        if let Some((hash, name)) = line.split_once(char::is_whitespace) {
            if name.trim().trim_start_matches('*') == file {
                return hex32(hash);
            }
        }
    }
    None
}

/// Only a real 64-character hex digest counts; anything else is treated as not found, so a
/// mangled checksum file can never pass as a match.
fn hex32(text: &str) -> Option<String> {
    let t = text.trim().to_ascii_lowercase();
    (t.len() == 64 && t.chars().all(|c| c.is_ascii_hexdigit())).then_some(t)
}

/// Where a download got to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub iso_url: String,
    pub checksum_url: String,
    pub file_name: String,
}

/// Joins a directory URL and a name, with exactly one slash between them.
pub fn join(base: &str, name: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), name.trim_start_matches('/'))
}

/// The two fixed URLs a distro carries, when it carries them. Index and GitHub sources
/// have to be looked up, which needs the network, so they answer `None` here.
pub fn fixed(distro: &Distro) -> Option<Found> {
    match distro.source {
        Source::Fixed { iso, checksums } => Some(Found {
            file_name: iso.rsplit('/').next().unwrap_or(iso).to_string(),
            iso_url: iso.to_string(),
            checksum_url: checksums.to_string(),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UBUNTU_INDEX: &str = r#"
    <a href="?C=N;O=D">Name</a>
    <a href="/">Parent</a>
    <a href="22.04.5/">22.04.5/</a>
    <a href="24.04.2/">24.04.2/</a>
    <a href="25.10/">25.10/</a>
    <a href="daily-live/">daily-live/</a>
    <a href="https://ubuntu.com/">Home</a>
    <a href="FOOTER.html">FOOTER.html</a>
    "#;

    #[test]
    fn file_links_written_as_paths_are_still_files() {
        let html = r#"<a href="./a.iso">a</a><a href="/pub/x/b.iso">b</a><a href="https://m.example/pub/x/c.iso">c</a><a href="/pub/">up</a>"#;
        let names: Vec<String> = listing(html).into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["a.iso", "b.iso", "c.iso"]);
    }

    #[test]
    fn reads_a_directory_listing() {
        let e = listing(UBUNTU_INDEX);
        let names: Vec<&str> = e.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, vec!["22.04.5", "24.04.2", "25.10", "daily-live", "FOOTER.html"]);
        assert!(e[0].is_dir);
        assert!(!e.last().unwrap().is_dir);
    }

    #[test]
    fn follows_the_newest_release_and_skips_the_dailies() {
        assert_eq!(newest_dir(&listing(UBUNTU_INDEX)), Some("25.10".into()));
    }

    #[test]
    fn picks_the_newest_matching_image() {
        let html = r#"
        <a href="ubuntu-24.04.1-desktop-amd64.iso">x</a>
        <a href="ubuntu-24.04.2-desktop-amd64.iso">x</a>
        <a href="ubuntu-24.04.2-live-server-amd64.iso">x</a>
        <a href="SHA256SUMS">x</a>"#;
        let e = listing(html);
        assert_eq!(
            newest_file(&e, "ubuntu-*-desktop-amd64.iso"),
            Some("ubuntu-24.04.2-desktop-amd64.iso".into())
        );
        assert_eq!(newest_file(&e, "SHA256SUMS"), Some("SHA256SUMS".into()));
        assert_eq!(newest_file(&e, "nothing-*.iso"), None);
    }

    const SUMS: &str = "\
# a comment
a2a1e4b1bd7d5f4eb3f2cdee9b5e8c3f9c3d4e5f60718293a4b5c6d7e8f90123  ubuntu-24.04.2-desktop-amd64.iso
deadbeef  short-and-wrong.iso
";

    #[test]
    fn finds_a_checksum_by_file_name() {
        assert_eq!(
            checksum_for("ubuntu-24.04.2-desktop-amd64.iso", SUMS).as_deref(),
            Some("a2a1e4b1bd7d5f4eb3f2cdee9b5e8c3f9c3d4e5f60718293a4b5c6d7e8f90123")
        );
        assert_eq!(checksum_for("not-there.iso", SUMS), None);
    }

    #[test]
    fn a_checksum_that_is_not_a_sha256_is_not_accepted() {
        assert_eq!(checksum_for("short-and-wrong.iso", SUMS), None);
    }

    #[test]
    fn reads_the_bsd_style_form_too() {
        let sums = "SHA256 (Fedora.iso) = 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n";
        assert!(checksum_for("Fedora.iso", sums).is_some());
    }

    #[test]
    fn urls_are_joined_with_one_slash() {
        assert_eq!(join("https://x.test/dir/", "/f.iso"), "https://x.test/dir/f.iso");
        assert_eq!(join("https://x.test/dir", "f.iso"), "https://x.test/dir/f.iso");
    }

    #[test]
    fn a_fixed_source_needs_no_lookup() {
        let pop = crate::catalog::find("popos").expect("pop!_os");
        let f = fixed(pop).expect("fixed urls");
        assert_eq!(f.file_name, "pop-os_amd64_nvidia.iso");
        assert!(f.iso_url.starts_with("https://"));
        // Ubuntu's has to be looked up instead.
        assert!(fixed(crate::catalog::find("ubuntu").unwrap()).is_none());
    }
}

/// One step of an index source's `path`: either a fixed directory name, or "the newest
/// versioned directory here".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hop<'a> {
    Newest,
    Named(&'a str),
}

/// Splits an index source's `path` into the hops to walk.
pub fn hops(path: &str) -> Vec<Hop<'_>> {
    path.split('/')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| if p == "*" { Hop::Newest } else { Hop::Named(p) })
        .collect()
}

/// The GitHub release asset whose name matches `pattern`, from the API's answer.
pub fn github_asset(json: &str, pattern: &str) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let assets = v.get("assets")?.as_array()?;
    assets.iter().find_map(|a| {
        let name = a.get("name")?.as_str()?;
        let url = a.get("browser_download_url")?.as_str()?;
        // Only ever from GitHub's own release downloads.
        (matches(pattern, name) && url.starts_with("https://github.com/"))
            .then(|| (name.to_string(), url.to_string()))
    })
}

/// `certutil -hashfile <file> SHA256` prints a header, the digest in groups, then a
/// footer. This pulls the digest out of it, whatever the spacing.
pub fn certutil_hash(output: &str) -> Option<String> {
    let mut joined = String::new();
    for line in output.lines() {
        let t = line.trim();
        if t.is_empty() || t.contains(':') || t.contains("CertUtil") {
            continue;
        }
        if t.chars().all(|c| c.is_ascii_hexdigit() || c == ' ') {
            joined.extend(t.chars().filter(|c| c.is_ascii_hexdigit()));
        }
    }
    hex32(&joined)
}

#[cfg(test)]
mod lookup_tests {
    use super::*;

    #[test]
    fn a_path_becomes_hops() {
        assert_eq!(hops("*"), vec![Hop::Newest]);
        assert_eq!(hops(""), Vec::new());
        assert_eq!(
            hops("*/Workstation/x86_64/iso"),
            vec![Hop::Newest, Hop::Named("Workstation"), Hop::Named("x86_64"), Hop::Named("iso")]
        );
    }

    #[test]
    fn every_index_distro_has_a_walkable_path() {
        for d in crate::catalog::DISTROS {
            if let crate::catalog::Source::Index { path, .. } = d.source {
                // No surprises: a hop is either a fixed name or the newest version.
                assert!(hops(path).len() < 6, "{} walks too far", d.id);
            }
        }
    }

    #[test]
    fn a_github_asset_is_found_by_pattern() {
        let json = r#"{"assets":[
            {"name":"bazzite-42.iso","browser_download_url":"https://github.com/ublue-os/bazzite/releases/download/42/bazzite-42.iso"},
            {"name":"bazzite-nvidia-open-42.iso","browser_download_url":"https://github.com/ublue-os/bazzite/releases/download/42/bazzite-nvidia-open-42.iso"}]}"#;
        let (name, url) = github_asset(json, "bazzite-nvidia-open-*.iso").expect("asset");
        assert_eq!(name, "bazzite-nvidia-open-42.iso");
        assert!(url.starts_with("https://github.com/"));
    }

    #[test]
    fn an_asset_hosted_somewhere_else_is_refused() {
        let json = r#"{"assets":[{"name":"x.iso","browser_download_url":"https://evil.test/x.iso"}]}"#;
        assert_eq!(github_asset(json, "*.iso"), None);
    }

    #[test]
    fn certutil_output_is_read() {
        let out = "SHA256 hash of ubuntu.iso:\n\
                   a2a1e4b1bd7d5f4e b3f2cdee9b5e8c3f 9c3d4e5f60718293 a4b5c6d7e8f90123\n\
                   CertUtil: -hashfile command completed successfully.\n";
        assert_eq!(
            certutil_hash(out).as_deref(),
            Some("a2a1e4b1bd7d5f4eb3f2cdee9b5e8c3f9c3d4e5f60718293a4b5c6d7e8f90123")
        );
    }

    #[test]
    fn a_failed_certutil_yields_nothing() {
        assert_eq!(certutil_hash("CertUtil: The system cannot find the file specified.\n"), None);
    }
}
