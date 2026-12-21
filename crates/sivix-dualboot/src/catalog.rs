//! The distros Sivix can install, and where each one's current image lives.
//!
//! Version numbers are deliberately absent: a pinned ISO URL is wrong within months. Each
//! distro says where to *look*, and the downloader resolves the newest image at the moment
//! the user asks for it.

use serde::{Deserialize, Serialize};

/// How an install is made to run without anyone sitting in front of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unattended {
    /// Ubuntu's `autoinstall` (cloud-init `user-data`).
    Autoinstall,
    /// Anaconda kickstart — Fedora and its relatives.
    Kickstart,
    /// debian-installer preseed.
    Preseed,
    /// `archinstall --config`.
    ArchInstall,
    /// openSUSE AutoYaST.
    AutoYast,
    /// The distro installs itself from an image; only the target disk is chosen.
    ImageDeploy,
    /// No unattended method: the user is walked through the distro's own installer.
    Manual,
}

impl Unattended {
    /// The file the answers are written to on the installer partition.
    pub fn answer_file(&self) -> Option<&'static str> {
        match self {
            Unattended::Autoinstall => Some("user-data"),
            Unattended::Kickstart => Some("sivix.ks"),
            Unattended::Preseed => Some("preseed.cfg"),
            Unattended::ArchInstall => Some("sivix-archinstall.json"),
            Unattended::AutoYast => Some("autoinst.xml"),
            Unattended::ImageDeploy | Unattended::Manual => None,
        }
    }
}

/// Where to find the current image.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    /// A directory listing to read. `path` is walked from `url` before the files are
    /// looked at: each `*` in it means "the sub-directory with the highest version", and
    /// every other part is a fixed name. `iso` and `checksums` are file-name patterns
    /// where `*` matches anything.
    Index {
        url: &'static str,
        path: &'static str,
        iso: &'static str,
        checksums: &'static str,
    },
    /// A URL that always names the current build.
    Fixed {
        iso: &'static str,
        checksums: &'static str,
    },
    /// The newest release of a GitHub repository.
    GithubRelease {
        repo: &'static str,
        iso: &'static str,
        checksums: &'static str,
    },
    /// A file the user picked themselves.
    UserIso,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Distro {
    pub id: &'static str,
    pub name: &'static str,
    /// One line, shown under the name on the card.
    pub tagline: &'static str,
    /// Roughly how big the download is, in mebibytes, for the card.
    pub download_mib: u32,
    /// Below this the install won't fit. Enforced by the disk slider.
    pub min_gib: u32,
    /// What the slider starts at.
    pub recommended_gib: u32,
    pub unattended: Unattended,
    pub source: Source,
    /// The icon name in the shell's icon set.
    pub icon: &'static str,
    /// Where the project documents its releases, for the "about this distro" link.
    pub home: &'static str,
}

pub const DISTROS: &[Distro] = &[
    Distro {
        id: "ubuntu",
        name: "Ubuntu",
        tagline: "The one most guides are written for. GNOME, long-term support.",
        download_mib: 6100,
        min_gib: 30,
        recommended_gib: 120,
        unattended: Unattended::Autoinstall,
        source: Source::Index {
            url: "https://releases.ubuntu.com/",
            path: "*",
            iso: "ubuntu-*-desktop-amd64.iso",
            checksums: "SHA256SUMS",
        },
        icon: "distributor-logo-ubuntu",
        home: "https://ubuntu.com/download/desktop",
    },
    Distro {
        id: "fedora",
        name: "Fedora Workstation (GNOME)",
        tagline: "New GNOME first. Network installer (internet required).",
        download_mib: 1200,
        min_gib: 25,
        recommended_gib: 100,
        unattended: Unattended::Kickstart,
        source: Source::Index {
            // The master server, not the `download.` redirector: that sends each request to
            // a different mirror, and not all of them list files the same way or are in sync.
            url: "https://dl.fedoraproject.org/pub/fedora/linux/releases/",
            path: "*/Everything/x86_64/iso",
            iso: "Fedora-Everything-netinst-x86_64-*.iso",
            checksums: "*-CHECKSUM",
        },
        icon: "distributor-logo-fedora",
        home: "https://fedoraproject.org/workstation/",
    },
    Distro {
        id: "debian",
        name: "Debian",
        tagline: "Stable to a fault. Changes slowly, breaks rarely.",
        download_mib: 3600,
        min_gib: 25,
        recommended_gib: 100,
        unattended: Unattended::Preseed,
        source: Source::Index {
            url: "https://cdimage.debian.org/debian-cd/current-live/amd64/iso-hybrid/",
            path: "",
            iso: "debian-live-*-amd64-gnome.iso",
            checksums: "SHA256SUMS",
        },
        icon: "distributor-logo-debian",
        home: "https://www.debian.org/distrib/",
    },
    Distro {
        id: "arch",
        name: "Arch Linux",
        tagline: "You build it up yourself. Expect to read the wiki.",
        download_mib: 1300,
        min_gib: 20,
        recommended_gib: 80,
        unattended: Unattended::ArchInstall,
        source: Source::Index {
            url: "https://geo.mirror.pkgbuild.com/iso/latest/",
            path: "",
            iso: "archlinux-*-x86_64.iso",
            checksums: "sha256sums.txt",
        },
        icon: "distributor-logo-archlinux",
        home: "https://archlinux.org/download/",
    },
    Distro {
        id: "mint",
        name: "Linux Mint",
        tagline: "The friendliest landing for someone coming from Windows.",
        download_mib: 3100,
        min_gib: 25,
        recommended_gib: 100,
        unattended: Unattended::Preseed,
        source: Source::Index {
            url: "https://mirrors.edge.kernel.org/linuxmint/stable/",
            path: "*",
            iso: "linuxmint-*-cinnamon-64bit.iso",
            checksums: "sha256sum.txt",
        },
        icon: "distributor-logo-linuxmint",
        home: "https://linuxmint.com/download.php",
    },
    Distro {
        id: "popos",
        name: "Pop!_OS",
        tagline: "Built around NVIDIA machines. Ships the driver for you.",
        download_mib: 2900,
        min_gib: 25,
        recommended_gib: 100,
        unattended: Unattended::Autoinstall,
        source: Source::Fixed {
            iso: "https://iso.pop-os.org/current/amd64/nvidia/pop-os_amd64_nvidia.iso",
            checksums: "https://iso.pop-os.org/current/amd64/nvidia/SHA256SUMS",
        },
        icon: "distributor-logo-pop-os",
        home: "https://pop.system76.com/",
    },
    Distro {
        id: "opensuse",
        name: "openSUSE Tumbleweed",
        tagline: "Rolling, with snapshots you can roll back to.",
        download_mib: 4600,
        min_gib: 30,
        recommended_gib: 110,
        unattended: Unattended::AutoYast,
        source: Source::Fixed {
            iso: "https://download.opensuse.org/tumbleweed/iso/openSUSE-Tumbleweed-DVD-x86_64-Current.iso",
            checksums: "https://download.opensuse.org/tumbleweed/iso/openSUSE-Tumbleweed-DVD-x86_64-Current.iso.sha256",
        },
        icon: "distributor-logo-opensuse",
        home: "https://get.opensuse.org/tumbleweed/",
    },
    Distro {
        id: "bazzite",
        name: "Bazzite GNOME",
        tagline: "For gaming. Image-based, so an update can't half-apply.",
        download_mib: 7200,
        min_gib: 40,
        recommended_gib: 150,
        unattended: Unattended::ImageDeploy,
        source: Source::GithubRelease {
            repo: "ublue-os/bazzite",
            iso: "bazzite-gnome-nvidia-open-*.iso",
            checksums: "*.iso-CHECKSUM",
        },
        icon: "distributor-logo-bazzite",
        home: "https://bazzite.gg/",
    },
    Distro {
        id: "custom",
        name: "Custom ISO",
        tagline: "Any other distro. You pick the file and its installer runs as usual.",
        download_mib: 0,
        min_gib: 20,
        recommended_gib: 80,
        unattended: Unattended::Manual,
        source: Source::UserIso,
        icon: "application-x-cd-image",
        home: "",
    },
];

pub fn find(id: &str) -> Option<&'static Distro> {
    DISTROS.iter().find(|d| d.id == id)
}

/// `*` matches any run of characters; everything else is literal. Case is ignored, because
/// mirrors are not consistent about it.
pub fn matches(pattern: &str, name: &str) -> bool {
    fn go(p: &[u8], n: &[u8]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some(b'*') => (0..=n.len()).any(|i| go(&p[1..], &n[i..])),
            Some(c) => !n.is_empty() && n[0] == *c && go(&p[1..], &n[1..]),
        }
    }
    go(
        pattern.to_ascii_lowercase().as_bytes(),
        name.to_ascii_lowercase().as_bytes(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_sizes_make_sense() {
        let mut seen = HashSet::new();
        for d in DISTROS {
            assert!(seen.insert(d.id), "duplicate id {}", d.id);
            assert!(!d.name.is_empty() && !d.tagline.is_empty(), "{}", d.id);
            assert!(d.min_gib >= 20, "{} asks for too little room", d.id);
            assert!(
                d.recommended_gib >= d.min_gib,
                "{} recommends less than its minimum",
                d.id
            );
        }
    }

    #[test]
    fn every_unattended_install_has_somewhere_to_put_its_answers() {
        for d in DISTROS {
            let needs = !matches!(d.unattended, Unattended::Manual | Unattended::ImageDeploy);
            assert_eq!(
                needs,
                d.unattended.answer_file().is_some(),
                "{} disagrees about its answer file",
                d.id
            );
        }
    }

    #[test]
    fn only_the_custom_entry_expects_a_file_from_the_user() {
        for d in DISTROS {
            assert_eq!(d.source == Source::UserIso, d.id == "custom", "{}", d.id);
        }
    }

    #[test]
    fn downloads_come_from_the_projects_own_servers() {
        for d in DISTROS {
            let urls: Vec<&str> = match d.source {
                Source::Index { url, .. } => vec![url],
                Source::Fixed { iso, checksums } => vec![iso, checksums],
                Source::GithubRelease { .. } | Source::UserIso => vec![],
            };
            for u in urls {
                assert!(u.starts_with("https://"), "{} downloads over {u}", d.id);
            }
        }
    }

    #[test]
    fn patterns_match_real_file_names() {
        assert!(matches(
            "ubuntu-*-desktop-amd64.iso",
            "ubuntu-24.04.2-desktop-amd64.iso"
        ));
        assert!(!matches(
            "ubuntu-*-desktop-amd64.iso",
            "ubuntu-24.04.2-live-server-amd64.iso"
        ));
        assert!(matches("*.iso-CHECKSUM", "bazzite-nvidia-open-42.iso-CHECKSUM"));
        assert!(matches("SHA256SUMS", "sha256sums"));
        assert!(!matches("SHA256SUMS", "SHA256SUMS.gpg"));
        assert!(matches("*", "anything at all"));
    }
}

