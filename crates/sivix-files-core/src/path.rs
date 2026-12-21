//! Paths as people read them: breadcrumbs, and turning what they type into a path.

use std::path::{Component, Path, PathBuf};

/// Clickable segments for the path bar: ("Home", C:\Users\me), ("Documents", …).
/// If `path` is inside `home`, the segments before it collapse into one "Home".
pub fn breadcrumbs(path: &Path, home: Option<&Path>) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let mut acc = PathBuf::new();
    let mut rest = path;
    if let Some(h) = home {
        if let Ok(r) = path.strip_prefix(h) {
            out.push(("Home".to_string(), h.to_path_buf()));
            acc = h.to_path_buf();
            rest = r;
        }
    }
    for c in rest.components() {
        match c {
            Component::Prefix(p) => {
                acc.push(p.as_os_str());
                out.push((p.as_os_str().to_string_lossy().into_owned(), acc.clone()));
            }
            Component::RootDir => {
                acc.push(std::path::MAIN_SEPARATOR_STR);
                // "C:" already stands for "C:\", so only a bare root gets its own crumb.
                if out.is_empty() {
                    out.push((
                        std::path::MAIN_SEPARATOR_STR.to_string(),
                        acc.clone(),
                    ));
                } else if let Some(last) = out.last_mut() {
                    last.1 = acc.clone();
                }
            }
            Component::Normal(n) => {
                acc.push(n);
                out.push((n.to_string_lossy().into_owned(), acc.clone()));
            }
            Component::CurDir | Component::ParentDir => {}
        }
    }
    out
}

/// What the user typed in the path box → a path. Handles quotes, `%VAR%`, a leading `~`
/// and `/` separators.
pub fn parse_user_path(text: &str, home: Option<&Path>, env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let t = text.trim().trim_matches('"').trim();
    if t.is_empty() {
        return None;
    }
    let mut s = String::new();
    let mut rest = t;
    while let Some(i) = rest.find('%') {
        s.push_str(&rest[..i]);
        match rest[i + 1..].find('%') {
            Some(j) => {
                let name = &rest[i + 1..i + 1 + j];
                match env(name) {
                    Some(v) => s.push_str(&v),
                    None => {
                        s.push('%');
                        s.push_str(name);
                        s.push('%');
                    }
                }
                rest = &rest[i + j + 2..];
            }
            None => {
                s.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    s.push_str(rest);
    if let Some(stripped) = s.strip_prefix('~') {
        if stripped.is_empty() || stripped.starts_with(['/', '\\']) {
            if let Some(h) = home {
                s = format!("{}{}", h.display(), stripped);
            }
        }
    }
    #[cfg(windows)]
    let s = s.replace('/', "\\");
    Some(PathBuf::from(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crumbs_collapse_home() {
        let c = breadcrumbs(Path::new("/home/sam/Documents/Reports"), Some(Path::new("/home/sam")));
        let names: Vec<_> = c.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(names, ["Home", "Documents", "Reports"]);
        assert_eq!(c[0].1, Path::new("/home/sam"));
        assert_eq!(c[2].1, Path::new("/home/sam/Documents/Reports"));
        let c = breadcrumbs(Path::new("/var/log"), Some(Path::new("/home/sam")));
        let names: Vec<_> = c.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(names, [std::path::MAIN_SEPARATOR_STR, "var", "log"]);
        let home_only = breadcrumbs(Path::new("/home/sam"), Some(Path::new("/home/sam")));
        assert_eq!(home_only.len(), 1);
    }

    #[test]
    fn user_paths() {
        let env = |k: &str| (k == "USERPROFILE").then(|| "/users/sam".to_string());
        let home = Some(Path::new("/users/sam"));
        assert_eq!(parse_user_path("  \"/tmp/x\" ", home, env), Some(PathBuf::from("/tmp/x")));
        assert_eq!(parse_user_path("%USERPROFILE%/Docs", home, env), Some(PathBuf::from("/users/sam/Docs")));
        assert_eq!(parse_user_path("~/Docs", home, env), Some(PathBuf::from("/users/sam/Docs")));
        assert_eq!(parse_user_path("~", home, env), Some(PathBuf::from("/users/sam")));
        assert_eq!(parse_user_path("%NOPE%/x", home, env), Some(PathBuf::from("%NOPE%/x")));
        assert_eq!(parse_user_path("50%", home, env), Some(PathBuf::from("50%")));
        assert_eq!(parse_user_path("   ", home, env), None);
    }
}

