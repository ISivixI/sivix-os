//! What Sivix Files remembers between runs: how you sort, how you view, whether hidden
//! files show, and the window's size. A plain `key=value` text file, so a bad edit can
//! never stop the app from starting: unknown or broken lines are just ignored.

use crate::{SortKey, ViewMode};

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    pub mode: ViewMode,
    pub sort: SortKey,
    pub ascending: bool,
    pub show_hidden: bool,
    /// Window size in logical pixels (at 100% scale); `None` until the user has resized it.
    pub size: Option<(u32, u32)>,
    pub maximized: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            mode: ViewMode::Grid,
            sort: SortKey::Name,
            ascending: true,
            show_hidden: false,
            size: None,
            maximized: false,
        }
    }
}

fn sort_name(k: SortKey) -> &'static str {
    match k {
        SortKey::Name => "name",
        SortKey::Modified => "modified",
        SortKey::Size => "size",
        SortKey::Kind => "kind",
    }
}

impl Prefs {
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        s.push_str(match self.mode {
            ViewMode::Grid => "view=grid\n",
            ViewMode::List => "view=list\n",
        });
        s.push_str(&format!("sort={}\n", sort_name(self.sort)));
        s.push_str(&format!("ascending={}\n", self.ascending));
        s.push_str(&format!("hidden={}\n", self.show_hidden));
        if let Some((w, h)) = self.size {
            s.push_str(&format!("width={w}\nheight={h}\n"));
        }
        s.push_str(&format!("maximized={}\n", self.maximized));
        s
    }

    pub fn parse(text: &str) -> Prefs {
        let mut p = Prefs::default();
        let (mut w, mut h) = (None, None);
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let flag = |v: &str| v.eq_ignore_ascii_case("true");
            match k {
                "view" => {
                    p.mode = if v == "list" { ViewMode::List } else { ViewMode::Grid };
                }
                "sort" => {
                    p.sort = match v {
                        "modified" => SortKey::Modified,
                        "size" => SortKey::Size,
                        "kind" => SortKey::Kind,
                        _ => SortKey::Name,
                    };
                }
                "ascending" => p.ascending = flag(v),
                "hidden" => p.show_hidden = flag(v),
                "width" => w = v.parse::<u32>().ok(),
                "height" => h = v.parse::<u32>().ok(),
                "maximized" => p.maximized = flag(v),
                _ => {}
            }
        }
        // A size is only believed when it is sane (a corrupt file must not make a tiny window).
        if let (Some(w), Some(h)) = (w, h) {
            if (640..=16000).contains(&w) && (420..=16000).contains(&h) {
                p.size = Some((w, h));
            }
        }
        // Missing "ascending" means the default (true), not false.
        if !text.lines().any(|l| l.trim_start().starts_with("ascending=")) {
            p.ascending = true;
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let p = Prefs {
            mode: ViewMode::List,
            sort: SortKey::Size,
            ascending: false,
            show_hidden: true,
            size: Some((1300, 800)),
            maximized: true,
        };
        assert_eq!(Prefs::parse(&p.to_text()), p);
    }

    #[test]
    fn defaults_and_garbage() {
        assert_eq!(Prefs::parse(""), Prefs::default());
        let p = Prefs::parse("junk\nsort=banana\nwidth=3\nheight=3\nview==\n");
        assert_eq!(p.sort, SortKey::Name);
        assert_eq!(p.size, None);
        assert!(p.ascending);
    }
}
