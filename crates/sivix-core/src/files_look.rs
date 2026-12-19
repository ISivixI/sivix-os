//! How Sivix Files looks. One setting shared by Files, first-run setup and Settings, kept
//! in `config.json` so a change in Settings reaches an open Files window.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum FilesLook {
    /// Colour-coded folders, a clean sidebar and a bold red selection (the default).
    #[default]
    Classic,
    /// Tabs, a command bar and a details list, like File Explorer.
    Windows,
    /// A floating frosted sidebar and big tiles.
    Glass,
}

impl FilesLook {
    pub const ALL: [FilesLook; 3] = [FilesLook::Classic, FilesLook::Windows, FilesLook::Glass];

    pub fn id(self) -> &'static str {
        match self {
            FilesLook::Classic => "classic",
            FilesLook::Windows => "windows",
            FilesLook::Glass => "glass",
        }
    }

    pub fn from_id(id: &str) -> Option<FilesLook> {
        FilesLook::ALL.into_iter().find(|l| l.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            FilesLook::Classic => "Classic",
            FilesLook::Windows => "Windows style",
            FilesLook::Glass => "Glass",
        }
    }

    pub fn blurb(self) -> &'static str {
        match self {
            FilesLook::Classic => {
                "Colour-coded folders, a clean sidebar and a bold red selection. The Sivix default."
            }
            FilesLook::Windows => {
                "Tabs, a command bar and a details list. Familiar if you are coming from File Explorer."
            }
            FilesLook::Glass => "A floating frosted sidebar and big tiles that sit over your wallpaper.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_and_default_is_classic() {
        for l in FilesLook::ALL {
            assert_eq!(FilesLook::from_id(l.id()), Some(l));
        }
        assert_eq!(FilesLook::from_id("nope"), None);
        assert_eq!(FilesLook::default(), FilesLook::Classic);
    }

    #[test]
    fn old_configs_without_the_field_load_as_classic() {
        let c: crate::config::Config = serde_json::from_str(r#"{"setup_done":true}"#).unwrap();
        assert_eq!(c.files_look, FilesLook::Classic);
        let c: crate::config::Config = serde_json::from_str(r#"{"files_look":"glass"}"#).unwrap();
        assert_eq!(c.files_look, FilesLook::Glass);
    }
}
