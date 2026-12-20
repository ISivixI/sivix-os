//! Turning Windows' idea of language, keyboard and time zone into Linux's.
//!
//! Pure lookups, so they are testable: Windows names its time zones its own way, and the
//! installer needs the names the rest of the world uses.

/// Windows' time zone ids, as the installers want them. The ones most likely to be in use;
/// anything else falls back to UTC, which is wrong but harmless and fixable in Settings.
const ZONES: &[(&str, &str)] = &[
    ("Dateline Standard Time", "Etc/GMT+12"),
    ("Hawaiian Standard Time", "Pacific/Honolulu"),
    ("Alaskan Standard Time", "America/Anchorage"),
    ("Pacific Standard Time", "America/Los_Angeles"),
    ("Mountain Standard Time", "America/Denver"),
    ("US Mountain Standard Time", "America/Phoenix"),
    ("Central Standard Time", "America/Chicago"),
    ("Canada Central Standard Time", "America/Regina"),
    ("Eastern Standard Time", "America/New_York"),
    ("US Eastern Standard Time", "America/Indianapolis"),
    ("Atlantic Standard Time", "America/Halifax"),
    ("SA Pacific Standard Time", "America/Bogota"),
    ("SA Eastern Standard Time", "America/Cayenne"),
    ("E. South America Standard Time", "America/Sao_Paulo"),
    ("GMT Standard Time", "Europe/London"),
    ("Greenwich Standard Time", "Atlantic/Reykjavik"),
    ("W. Europe Standard Time", "Europe/Berlin"),
    ("Central Europe Standard Time", "Europe/Budapest"),
    ("Romance Standard Time", "Europe/Paris"),
    ("Central European Standard Time", "Europe/Warsaw"),
    ("W. Central Africa Standard Time", "Africa/Lagos"),
    ("GTB Standard Time", "Europe/Bucharest"),
    ("E. Europe Standard Time", "Europe/Chisinau"),
    ("South Africa Standard Time", "Africa/Johannesburg"),
    ("FLE Standard Time", "Europe/Kiev"),
    ("Turkey Standard Time", "Europe/Istanbul"),
    ("Israel Standard Time", "Asia/Jerusalem"),
    ("Arabic Standard Time", "Asia/Baghdad"),
    ("Arab Standard Time", "Asia/Riyadh"),
    ("Russian Standard Time", "Europe/Moscow"),
    ("Iran Standard Time", "Asia/Tehran"),
    ("Arabian Standard Time", "Asia/Dubai"),
    ("Pakistan Standard Time", "Asia/Karachi"),
    ("India Standard Time", "Asia/Kolkata"),
    ("Bangladesh Standard Time", "Asia/Dhaka"),
    ("SE Asia Standard Time", "Asia/Bangkok"),
    ("China Standard Time", "Asia/Shanghai"),
    ("Singapore Standard Time", "Asia/Singapore"),
    ("W. Australia Standard Time", "Australia/Perth"),
    ("Tokyo Standard Time", "Asia/Tokyo"),
    ("Korea Standard Time", "Asia/Seoul"),
    ("Cen. Australia Standard Time", "Australia/Adelaide"),
    ("AUS Eastern Standard Time", "Australia/Sydney"),
    ("E. Australia Standard Time", "Australia/Brisbane"),
    ("New Zealand Standard Time", "Pacific/Auckland"),
    ("UTC", "UTC"),
];

/// The Olson name for a Windows time zone id.
pub fn olson(windows_zone: &str) -> &'static str {
    ZONES
        .iter()
        .find(|(w, _)| w.eq_ignore_ascii_case(windows_zone.trim()))
        .map(|(_, o)| *o)
        .unwrap_or("UTC")
}

/// `en-US` becomes `en_US.UTF-8`, which is the form every installer takes.
pub fn posix_locale(tag: &str) -> String {
    let tag = tag.trim();
    if tag.is_empty() {
        return "en_US.UTF-8".into();
    }
    let cleaned: String = tag
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    match cleaned.split_once(['-', '_']) {
        Some((lang, region)) => format!(
            "{}_{}.UTF-8",
            lang.to_ascii_lowercase(),
            region.to_ascii_uppercase()
        ),
        None => format!("{}.UTF-8", cleaned.to_ascii_lowercase()),
    }
}

/// The X keyboard layout for a language tag. The region decides it, not the language:
/// `en-GB` is `gb`, not `en`.
pub fn keyboard(tag: &str) -> String {
    const BY_REGION: &[(&str, &str)] = &[
        ("US", "us"),
        ("GB", "gb"),
        ("DE", "de"),
        ("AT", "de"),
        ("CH", "ch"),
        ("FR", "fr"),
        ("BE", "be"),
        ("ES", "es"),
        ("IT", "it"),
        ("PT", "pt"),
        ("BR", "br"),
        ("NL", "us"),
        ("SE", "se"),
        ("NO", "no"),
        ("DK", "dk"),
        ("FI", "fi"),
        ("PL", "pl"),
        ("CZ", "cz"),
        ("RU", "ru"),
        ("UA", "ua"),
        ("TR", "tr"),
        ("JP", "jp"),
        ("KR", "kr"),
        ("CN", "cn"),
        ("IN", "in"),
        ("CA", "ca"),
        ("AU", "us"),
        ("NZ", "us"),
        ("IE", "ie"),
        ("MX", "latam"),
    ];
    let region = tag
        .split(['-', '_'])
        .nth(1)
        .unwrap_or("")
        .to_ascii_uppercase();
    BY_REGION
        .iter()
        .find(|(r, _)| *r == region)
        .map(|(_, k)| (*k).to_string())
        .unwrap_or_else(|| "us".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_windows_zones_map_to_olson_names() {
        assert_eq!(olson("Eastern Standard Time"), "America/New_York");
        assert_eq!(olson("  GMT Standard Time "), "Europe/London");
        assert_eq!(olson("india standard time"), "Asia/Kolkata");
    }

    #[test]
    fn an_unknown_zone_falls_back_to_utc_rather_than_guessing() {
        assert_eq!(olson("Narnia Standard Time"), "UTC");
        assert_eq!(olson(""), "UTC");
    }

    #[test]
    fn every_mapping_is_a_real_looking_olson_name() {
        for (w, o) in ZONES {
            assert!(!w.is_empty());
            assert!(o.contains('/') || *o == "UTC", "{o} doesn't look like a zone");
        }
    }

    #[test]
    fn language_tags_become_posix_locales() {
        assert_eq!(posix_locale("en-US"), "en_US.UTF-8");
        assert_eq!(posix_locale("pt-BR"), "pt_BR.UTF-8");
        assert_eq!(posix_locale("de"), "de.UTF-8");
        assert_eq!(posix_locale(""), "en_US.UTF-8");
    }

    #[test]
    fn the_region_picks_the_keyboard() {
        assert_eq!(keyboard("en-US"), "us");
        assert_eq!(keyboard("en-GB"), "gb");
        assert_eq!(keyboard("de-DE"), "de");
        assert_eq!(keyboard("fr-CH"), "ch");
        // Anything unknown gets the layout most keyboards actually are.
        assert_eq!(keyboard("xx-ZZ"), "us");
        assert_eq!(keyboard("de"), "us");
    }
}
