//! Putting Sivix Files in Mirage's dock in place of File Explorer.
//!
//! Mirage keeps its dock favourites in `%APPDATA%\Mirage\config.json` as
//! `"pinned": [{"id": "...", "name": "..."}]`, and rewrites that file whenever it changes
//! something, so the edit must only ever happen while Mirage isn't running. This module is
//! the pure part: text in, text out.

use serde_json::{json, Value};

/// Is this dock favourite the Windows File Explorer?
pub fn is_explorer(id: &str, name: &str) -> bool {
    let (id, name) = (id.to_ascii_lowercase(), name.to_ascii_lowercase());
    if name.trim() == "file explorer" {
        return true;
    }
    id.contains("explorer") && !id.contains("iexplore") && !id.contains("internet")
}

/// Has Mirage finished its own first-run setup (so its default pins exist)?
pub fn first_run_done(config_json: &str) -> bool {
    serde_json::from_str::<Value>(config_json)
        .ok()
        .and_then(|v| v.get("first_run_done").and_then(Value::as_bool))
        .unwrap_or(false)
}

/// What happened to the dock list.
#[derive(Debug, PartialEq, Eq)]
pub enum Swap {
    /// Explorer was replaced; here is the new config text.
    Replaced(String),
    /// Nothing to do: no Explorer pin (the user removed it, or it never existed).
    NothingToReplace,
    /// The config isn't JSON we understand; leave it alone.
    Unreadable,
}

/// Replaces the File Explorer favourite with Sivix Files at the same position. Other
/// favourites and every other setting are kept, and a second copy of either is dropped.
pub fn swap_explorer_for_files(config_json: &str, files_exe: &str) -> Swap {
    let Ok(mut root) = serde_json::from_str::<Value>(config_json) else {
        return Swap::Unreadable;
    };
    let wanted = format!("path:{files_exe}");
    let Some(pins) = root.get_mut("pinned").and_then(Value::as_array_mut) else {
        return Swap::NothingToReplace;
    };
    let field = |p: &Value, k: &str| p.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let Some(at) = pins
        .iter()
        .position(|p| is_explorer(&field(p, "id"), &field(p, "name")))
    else {
        return Swap::NothingToReplace;
    };
    let mut out: Vec<Value> = Vec::with_capacity(pins.len());
    for (i, p) in pins.iter().enumerate() {
        let (id, name) = (field(p, "id"), field(p, "name"));
        if i == at {
            out.push(json!({ "id": wanted, "name": "Files" }));
        } else if is_explorer(&id, &name) || id.eq_ignore_ascii_case(&wanted) {
            // A second Explorer, or Files pinned already somewhere else.
            continue;
        } else {
            out.push(p.clone());
        }
    }
    *pins = out;
    match serde_json::to_string_pretty(&root) {
        Ok(t) => Swap::Replaced(t),
        Err(_) => Swap::Unreadable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILES: &str = "C:\\Users\\me\\AppData\\Local\\SivixOS\\SivixFiles.exe";

    fn pinned(json: &str) -> Vec<(String, String)> {
        let v: Value = serde_json::from_str(json).unwrap();
        v["pinned"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["id"].as_str().unwrap().into(), p["name"].as_str().unwrap().into()))
            .collect()
    }

    #[test]
    fn explorer_detection() {
        assert!(is_explorer("app:Microsoft.Windows.Explorer", "File Explorer"));
        assert!(is_explorer("path:C:\\Windows\\explorer.exe", "Whatever"));
        assert!(is_explorer("app:x", "file explorer"));
        assert!(!is_explorer("path:C:\\Program Files\\Internet Explorer\\iexplore.exe", "Internet Explorer"));
        assert!(!is_explorer("app:Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", "Terminal"));
    }

    #[test]
    fn replaces_in_place_and_keeps_the_rest() {
        let cfg = r#"{"first_run_done":true,"dock":{"size":64},
            "pinned":[{"id":"app:Edge","name":"Edge"},
                      {"id":"app:Microsoft.Windows.Explorer","name":"File Explorer"},
                      {"id":"app:Terminal","name":"Terminal"}]}"#;
        let Swap::Replaced(out) = swap_explorer_for_files(cfg, FILES) else {
            panic!("expected a replacement")
        };
        assert_eq!(
            pinned(&out),
            vec![
                ("app:Edge".to_string(), "Edge".to_string()),
                (format!("path:{FILES}"), "Files".to_string()),
                ("app:Terminal".to_string(), "Terminal".to_string()),
            ]
        );
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["dock"]["size"], 64);
        assert_eq!(v["first_run_done"], true);
    }

    #[test]
    fn drops_duplicates_and_is_idempotent() {
        let cfg = format!(
            r#"{{"pinned":[{{"id":"path:{}","name":"Files"}},
                          {{"id":"app:Microsoft.Windows.Explorer","name":"File Explorer"}},
                          {{"id":"path:C:\\Windows\\explorer.exe","name":"Explorer"}}]}}"#,
            FILES.replace('\\', "\\\\")
        );
        let Swap::Replaced(once) = swap_explorer_for_files(&cfg, FILES) else {
            panic!()
        };
        assert_eq!(pinned(&once).len(), 1);
        // Nothing left to replace the second time.
        assert_eq!(swap_explorer_for_files(&once, FILES), Swap::NothingToReplace);
    }

    #[test]
    fn leaves_other_cases_alone() {
        assert_eq!(
            swap_explorer_for_files(r#"{"pinned":[{"id":"app:Edge","name":"Edge"}]}"#, FILES),
            Swap::NothingToReplace
        );
        assert_eq!(swap_explorer_for_files(r#"{"dock":{}}"#, FILES), Swap::NothingToReplace);
        assert_eq!(swap_explorer_for_files("not json", FILES), Swap::Unreadable);
    }

    #[test]
    fn first_run_flag() {
        assert!(first_run_done(r#"{"first_run_done":true}"#));
        assert!(!first_run_done(r#"{"first_run_done":false}"#));
        assert!(!first_run_done("{}"));
        assert!(!first_run_done("garbage"));
    }
}
