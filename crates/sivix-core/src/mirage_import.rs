//! Reads dock favourites out of Mirage's config.json, so switching from Mirage keeps
//! the user's pinned apps. Mirage ids ("app:…", "path:…", "url:…") are used unchanged.

use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
struct Pin {
    id: String,
}

#[derive(Deserialize, Default)]
struct MirageConfig {
    #[serde(default)]
    pinned: Vec<Pin>,
}

/// Pinned dock ids from Mirage's config text, in order, without duplicates.
pub fn pinned_ids(config_json: &str) -> Vec<String> {
    let cfg: MirageConfig = serde_json::from_str(config_json).unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    for p in cfg.pinned {
        if !p.id.is_empty() && !out.contains(&p.id) {
            out.push(p.id);
        }
    }
    out
}

/// Same, reading Mirage's config from its usual location. Empty if Mirage isn't set up.
pub fn pinned_ids_from_disk() -> Vec<String> {
    std::fs::read_to_string(crate::mirage_config_path())
        .map(|t| pinned_ids(&t))
        .unwrap_or_default()
}

/// Mirage's config text with `id` added to the end of the dock's pins, or taken out of them.
/// `None` if that is already so, or the text isn't a config we understand.
pub fn with_pin(config_json: &str, id: &str, name: &str, pin: bool) -> Option<String> {
    if pinned_ids(config_json).iter().any(|p| p == id) == pin {
        return None;
    }
    let mut root: Value = serde_json::from_str(config_json).ok()?;
    let pins = root
        .as_object_mut()?
        .entry("pinned")
        .or_insert_with(|| json!([]))
        .as_array_mut()?;
    if pin {
        pins.push(json!({ "id": id, "name": name }));
    } else {
        pins.retain(|p| p["id"] != id);
    }
    serde_json::to_string_pretty(&root).ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn pins_and_unpins_one_app() {
        let cfg = r#"{"dock":{"icon_size":50.0},"pinned":[{"id":"app:Edge","name":"Edge"}]}"#;
        let on = super::with_pin(cfg, "app:Steam", "Steam", true).unwrap();
        assert_eq!(super::pinned_ids(&on), ["app:Edge", "app:Steam"]);
        assert!(on.contains("icon_size"));
        assert_eq!(super::with_pin(&on, "app:Steam", "Steam", true), None);
        let off = super::with_pin(&on, "app:Steam", "", false).unwrap();
        assert_eq!(super::pinned_ids(&off), ["app:Edge"]);
        assert_eq!(super::with_pin("broken", "app:Steam", "Steam", true), None);
        assert!(super::with_pin("{}", "app:Steam", "Steam", true).is_some());
    }

    #[test]
    fn reads_mirage_pins() {
        let json = r#"{"pinned":[{"id":"app:Microsoft.WindowsTerminal_8wekyb3d8bbwe!App","name":"Terminal"},
                     {"id":"path:C:\\Games\\x.exe","name":"X"},
                     {"id":"app:Microsoft.WindowsTerminal_8wekyb3d8bbwe!App","name":"dup"}],
                     "dock":{"size":64}}"#;
        assert_eq!(
            super::pinned_ids(json),
            vec![
                "app:Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".to_string(),
                "path:C:\\Games\\x.exe".to_string()
            ]
        );
        assert!(super::pinned_ids("not json").is_empty());
    }
}
