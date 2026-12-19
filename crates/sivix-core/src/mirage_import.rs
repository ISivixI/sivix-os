//! Reads dock favourites out of Mirage's config.json, so switching from Mirage keeps
//! the user's pinned apps. Mirage ids ("app:…", "path:…", "url:…") are used unchanged.

use serde::Deserialize;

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

#[cfg(test)]
mod tests {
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
