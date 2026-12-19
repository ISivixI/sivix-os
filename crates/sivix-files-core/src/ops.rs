//! Naming rules for new, renamed and copied items.

/// Characters Windows doesn't allow in file names.
const BAD: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// `Ok(())` if `name` can be used for a file or folder, otherwise a sentence for the user.
pub fn validate_name(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() {
        return Err("A name can't be empty.");
    }
    if name.chars().count() > 255 {
        return Err("That name is too long.");
    }
    if name.chars().any(|c| BAD.contains(&c) || c.is_control()) {
        return Err("Names can't contain < > : \" / \\ | ? *");
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err("Names can't end with a dot or a space.");
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        return Err("Windows keeps that name for itself.");
    }
    Ok(())
}

/// "New folder", then "New folder (2)", "New folder (3)"… — whichever isn't taken.
pub fn unique_folder_name(taken: impl Fn(&str) -> bool, base: &str) -> String {
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base} ({n})"))
        .find(|c| !taken(c))
        .unwrap_or_else(|| base.to_string())
}

/// "report.txt" → "report (2).txt" (the number goes before the extension).
pub fn unique_file_name(taken: impl Fn(&str) -> bool, name: &str) -> String {
    if !taken(name) {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (2..)
        .map(|n| format!("{stem} ({n}){ext}"))
        .find(|c| !taken(c))
        .unwrap_or_else(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_validated() {
        assert!(validate_name("Holiday photos").is_ok());
        assert!(validate_name("a.tar.gz").is_ok());
        assert!(validate_name("").is_err());
        assert!(validate_name("   ").is_err());
        assert!(validate_name("what?").is_err());
        assert!(validate_name("a/b").is_err());
        assert!(validate_name("done.").is_err());
        assert!(validate_name("trailing ").is_err());
        assert!(validate_name("con").is_err());
        assert!(validate_name("NUL.txt").is_err());
        assert!(validate_name("console").is_ok());
        assert!(validate_name(&"x".repeat(256)).is_err());
    }

    #[test]
    fn unique_names() {
        let taken = |n: &str| ["New folder", "New folder (2)", "a.txt", "a (2).txt"].contains(&n);
        assert_eq!(unique_folder_name(taken, "New folder"), "New folder (3)");
        assert_eq!(unique_folder_name(taken, "Other"), "Other");
        assert_eq!(unique_file_name(taken, "a.txt"), "a (3).txt");
        assert_eq!(unique_file_name(taken, "b.txt"), "b.txt");
        assert_eq!(unique_file_name(|n| n == ".env", ".env"), ".env (2)");
    }
}
