//! The catalog behind Sivix Settings: categories, every page we know how to reach, and
//! the search over them. Nothing here calls Windows, so it is tested on any host.
//!
//! A page is one of:
//! * `Uri`    — opens Windows' own page (`ms-settings:…`). We don't re-implement those.
//! * `Switch` / `Slider` — a setting Sivix Settings changes itself (see `Native`).
//! * `Run`    — a Sivix OS action.

mod catalog;
mod search;
pub mod switches;

pub use catalog::{CATEGORIES, ENTRIES};
pub use search::search;

/// Settings that the app reads and writes itself instead of sending you to Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Native {
    WiFi,
    Bluetooth,
    DarkStyle,
    Transparency,
    Notifications,
    GameMode,
    ClipboardHistory,
    FileExtensions,
    HiddenFiles,
    Autoplay,
    AdvertisingId,
    TailoredTips,
    Volume,
    Brightness,
    /// A per-user registry switch from `switches::REG_SWITCHES`, by id.
    Reg(&'static str),
    /// A switch that calls a Windows API, by id (`switches::API_SWITCHES`).
    Api(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Uri(&'static str),
    Switch(Native),
    Slider(Native),
    Run(&'static str),
}

pub struct Category {
    pub id: &'static str,
    pub title: &'static str,
    /// Icon name in the compositor's icon table.
    pub icon: &'static str,
    /// Tile colour, 0xRRGGBB.
    pub color: u32,
    /// Three short lines shown on the home card.
    pub blurb: [&'static str; 3],
}

pub struct Entry {
    pub cat: &'static str,
    pub group: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub action: Action,
    /// Extra words people search for that the title doesn't contain.
    pub keywords: &'static str,
}

pub fn category(id: &str) -> Option<usize> {
    CATEGORIES.iter().position(|c| c.id == id)
}

/// Indices into `ENTRIES` for one category, in catalog order.
pub fn entries_of(cat: &str) -> Vec<usize> {
    ENTRIES
        .iter()
        .enumerate()
        .filter(|(_, e)| e.cat == cat)
        .map(|(i, _)| i)
        .collect()
}

pub fn count_of(cat: &str) -> usize {
    ENTRIES.iter().filter(|e| e.cat == cat).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_has_a_category() {
        for e in ENTRIES {
            assert!(category(e.cat).is_some(), "unknown category {} for {}", e.cat, e.title);
        }
    }

    #[test]
    fn every_category_has_pages() {
        for c in CATEGORIES {
            assert!(count_of(c.id) > 0, "{} is empty", c.id);
        }
    }

    #[test]
    fn uris_look_right_and_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for e in ENTRIES {
            if let Action::Uri(u) = e.action {
                assert!(u.starts_with("ms-settings:"), "{u}");
                assert!(!u.contains(' '), "{u}");
                assert!(seen.insert((e.cat, u)), "duplicate {u} in {}", e.cat);
            }
        }
    }

    #[test]
    fn each_native_setting_appears_once() {
        let mut seen = std::collections::HashSet::new();
        for e in ENTRIES {
            if let Action::Switch(n) | Action::Slider(n) = e.action {
                assert!(seen.insert(n), "{n:?} is listed twice");
            }
        }
    }

    #[test]
    fn only_sivix_pages_are_listed() {
        let ids: Vec<&str> = CATEGORIES.iter().map(|c| c.id).collect();
        assert_eq!(ids, ["updates", "sivix", "widgets", "windows", "files", "linux", "dock"]);
        // The one door back to Windows' own Settings.
        let outside = ENTRIES.iter().filter(|e| matches!(e.action, Action::Uri(_))).count();
        assert_eq!(outside, 1);
    }

    #[test]
    fn the_linux_page_can_check_switch_and_install() {
        let cmds: Vec<&str> = entries_of("linux")
            .into_iter()
            .filter_map(|i| match ENTRIES[i].action {
                Action::Run(c) => Some(c),
                _ => None,
            })
            .collect();
        assert!(cmds.contains(&"dualboot:check"));
        assert!(cmds.contains(&"dualboot:switch"));
        assert!(cmds.iter().any(|c| c.starts_with("dualboot:install:")));
        // Practice mode can be turned on and off, and turning it off is its own entry
        // rather than a switch that could be flipped by accident.
        assert!(cmds.contains(&"dualboot:dry-run:on"));
        assert!(cmds.contains(&"dualboot:dry-run:off"));
        assert!(cmds.contains(&"dualboot:undo"));
        // Nothing on this page sets a Windows setting directly.
        assert!(entries_of("linux")
            .into_iter()
            .all(|i| matches!(ENTRIES[i].action, Action::Run(_))));
    }

    #[test]
    fn the_updates_page_has_check_install_and_notes() {
        let cmds: Vec<&str> = entries_of("updates")
            .into_iter()
            .filter_map(|i| match ENTRIES[i].action {
                Action::Run(c) => Some(c),
                _ => None,
            })
            .collect();
        assert_eq!(cmds, ["update:check", "update:install", "update:notes"]);
    }
}
