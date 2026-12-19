//! Putting Sivix Settings in Mirage's dock where Windows Settings was (or, if Windows
//! Settings isn't pinned, next to Sivix Files). Same rules as `files_pin`: text in, text
//! out, and the caller only writes while Mirage is stopped.

use serde_json::{json, Value};

use crate::files_pin::Swap;

/// Is this dock favourite the Windows Settings app?
pub fn is_windows_settings(id: &str, name: &str) -> bool {
    let (id, name) = (id.to_ascii_lowercase(), name.to_ascii_lowercase());
    id.contains("immersivecontrolpanel")
        || id.contains("ms-settings")
        || (name.trim() == "settings" && id.starts_with("app:"))
}

/// Replaces the Windows Settings favourite with Sivix Settings at the same position. With
/// no Windows Settings pinned, Sivix Settings is added after `after_id` (Sivix Files) or at
/// the end. Already pinned: nothing to do.
pub fn pin_settings(config_json: &str, settings_exe: &str, after_id: Option<&str>) -> Swap {
    let Ok(mut root) = serde_json::from_str::<Value>(config_json) else {
        return Swap::Unreadable;
    };
    let wanted = format!("path:{settings_exe}");
    let Some(pins) = root.get_mut("pinned").and_then(Value::as_array_mut) else {
        return Swap::NothingToReplace;
    };
    let field = |p: &Value, k: &str| p.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let already = pins.iter().any(|p| field(p, "id").eq_ignore_ascii_case(&wanted));
    let at = pins
        .iter()
        .position(|p| is_windows_settings(&field(p, "id"), &field(p, "name")));
    if already && at.is_none() {
        return Swap::NothingToReplace;
    }
    let entry = json!({ "id": wanted, "name": "Settings" });
    let mut out: Vec<Value> = Vec::with_capacity(pins.len() + 1);
    if at.is_some() {
        for (i, p) in pins.iter().enumerate() {
            let (id, name) = (field(p, "id"), field(p, "name"));
            if Some(i) == at {
                out.push(entry.clone());
            } else if is_windows_settings(&id, &name) || id.eq_ignore_ascii_case(&wanted) {
                continue;
            } else {
                out.push(p.clone());
            }
        }
    } else {
        out.extend(pins.iter().cloned());
        let after = after_id
            .and_then(|a| out.iter().position(|p| field(p, "id").eq_ignore_ascii_case(a)))
            .map(|i| i + 1)
            .unwrap_or(out.len());
        out.insert(after, entry);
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

    const SET: &str = "C:\\Users\\me\\AppData\\Local\\SivixOS\\SivixSettings.exe";
    const FILES_ID: &str = "path:C:\\Users\\me\\AppData\\Local\\SivixOS\\SivixFiles.exe";

    fn ids(json: &str) -> Vec<String> {
        let v: Value = serde_json::from_str(json).unwrap();
        v["pinned"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap().into()).collect()
    }

    #[test]
    fn detection() {
        assert!(is_windows_settings("app:windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", "Settings"));
        assert!(is_windows_settings("url:ms-settings:", "Anything"));
        assert!(is_windows_settings("app:Whatever", "Settings"));
        assert!(!is_windows_settings("app:Microsoft.WindowsTerminal", "Terminal"));
        assert!(!is_windows_settings("path:C:\\x\\SivixSettings.exe", "Settings"));
    }

    #[test]
    fn replaces_windows_settings_in_place() {
        let cfg = r#"{"pinned":[{"id":"app:Edge","name":"Edge"},
            {"id":"app:windows.immersivecontrolpanel_x!y","name":"Settings"},
            {"id":"app:Terminal","name":"Terminal"}]}"#;
        let Swap::Replaced(out) = pin_settings(cfg, SET, None) else { panic!() };
        assert_eq!(ids(&out), vec!["app:Edge".to_string(), format!("path:{SET}"), "app:Terminal".to_string()]);
    }

    #[test]
    fn adds_after_files_when_settings_isnt_pinned() {
        let cfg = format!(
            r#"{{"pinned":[{{"id":"app:Edge","name":"Edge"}},{{"id":"{}","name":"Files"}},{{"id":"app:Terminal","name":"Terminal"}}]}}"#,
            FILES_ID.replace('\\', "\\\\")
        );
        let Swap::Replaced(out) = pin_settings(&cfg, SET, Some(FILES_ID)) else { panic!() };
        assert_eq!(ids(&out), vec!["app:Edge".to_string(), FILES_ID.to_string(), format!("path:{SET}"), "app:Terminal".to_string()]);
        // And at the end when there's no Files pin to follow.
        let Swap::Replaced(end) = pin_settings(r#"{"pinned":[{"id":"app:Edge","name":"Edge"}]}"#, SET, Some(FILES_ID)) else { panic!() };
        assert_eq!(ids(&end).last().unwrap(), &format!("path:{SET}"));
    }

    #[test]
    fn is_idempotent_and_leaves_odd_configs_alone() {
        let Swap::Replaced(once) = pin_settings(r#"{"pinned":[{"id":"app:S","name":"Settings"}]}"#, SET, None) else { panic!() };
        assert_eq!(pin_settings(&once, SET, None), Swap::NothingToReplace);
        assert_eq!(pin_settings(r#"{"dock":{}}"#, SET, None), Swap::NothingToReplace);
        assert_eq!(pin_settings("nope", SET, None), Swap::Unreadable);
    }
}
