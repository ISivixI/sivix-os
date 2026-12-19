//! Yes/no settings that live in the current user's registry. They are plain data so the
//! list can be checked on any host; the Windows code that reads and writes them is in
//! the Settings app. Nothing here needs administrator rights.
//!
//! Every default is what Windows assumes while the value has never been written, so a
//! fresh account shows the same position Windows' own Settings app would.

/// How the on/off position is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Store {
    /// A DWORD: `on` and `off` are the numbers that mean each position.
    Dword { on: u32, off: u32 },
    /// An app-permission switch: the text value `Value` under the key is "Allow" or
    /// "Deny" (Windows' own "let apps access your camera" style switches).
    Consent,
}

pub struct RegSwitch {
    /// Stable name used by the catalog (`Native::Reg(id)`).
    pub id: &'static str,
    /// Key under HKEY_CURRENT_USER.
    pub key: &'static str,
    /// Value name (ignored for `Consent`, which always uses "Value").
    pub name: &'static str,
    pub store: Store,
    pub default_on: bool,
}

const ADV: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
const EXPLORER: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer";
const CDM: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager";
const NOTIF: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings";
const SEARCH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\SearchSettings";
const GAMEBAR: &str = "Software\\Microsoft\\GameBar";
const PERSONALIZE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";

const fn d(id: &'static str, key: &'static str, name: &'static str, default_on: bool) -> RegSwitch {
    RegSwitch { id, key, name, store: Store::Dword { on: 1, off: 0 }, default_on }
}
/// A switch whose stored meaning is the other way round ("disable X": 1 = off).
const fn inv(id: &'static str, key: &'static str, name: &'static str, default_on: bool) -> RegSwitch {
    RegSwitch { id, key, name, store: Store::Dword { on: 0, off: 1 }, default_on }
}
const fn consent(id: &'static str, cap: &'static str) -> RegSwitch {
    RegSwitch {
        id,
        key: cap,
        name: "Value",
        store: Store::Consent,
        default_on: true,
    }
}

const CONSENT_ROOT: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\";

pub const REG_SWITCHES: &[RegSwitch] = &[
    // Windows and layout
    d("snap-assist", ADV, "SnapAssist", true),
    d("snap-flyout", ADV, "EnableSnapAssistFlyout", true),
    d("snap-bar", ADV, "EnableSnapBar", true),
    d("taskbar-animations", ADV, "TaskbarAnimations", true),
    d("accent-surfaces", PERSONALIZE, "ColorPrevalence", false),
    d("accent-titlebars", "Software\\Microsoft\\Windows\\DWM", "ColorPrevalence", false),
    // Storage and USB
    d("storage-sense", "Software\\Microsoft\\Windows\\CurrentVersion\\StorageSense\\Parameters\\StoragePolicy", "01", false),
    d("usb-errors", "Software\\Microsoft\\Shell\\USB", "NotifyOnUsbErrors", true),
    // Notifications
    d("notif-lockscreen", NOTIF, "NOC_GLOBAL_SETTING_ALLOW_TOASTS_ABOVE_LOCK", true),
    d("notif-critical-lock", NOTIF, "NOC_GLOBAL_SETTING_ALLOW_CRITICAL_TOASTS_ABOVE_LOCK", true),
    d("notif-sounds", NOTIF, "NOC_GLOBAL_SETTING_ALLOW_NOTIFICATION_SOUND", true),
    d("tips-suggestions", CDM, "SubscribedContent-338389Enabled", true),
    d("welcome-experience", CDM, "SubscribedContent-310093Enabled", true),
    d("settings-suggestions", CDM, "SubscribedContent-338393Enabled", true),
    d("silent-installs", CDM, "SilentInstalledAppsEnabled", true),
    // Lock screen
    d("lock-fun-facts", CDM, "RotatingLockScreenOverlayEnabled", true),
    d("lock-tips", CDM, "SubscribedContent-338387Enabled", true),
    // Start and recent items
    d("start-recent-files", ADV, "Start_TrackDocs", true),
    d("start-track-apps", ADV, "Start_TrackProgs", true),
    d("start-recommendations", ADV, "Start_IrisRecommendations", true),
    d("start-account-notices", ADV, "Start_AccountNotifications", true),
    d("start-suggestions", CDM, "SystemPaneSuggestionsEnabled", true),
    // File view
    d("show-system-files", ADV, "ShowSuperHidden", false),
    d("item-checkboxes", ADV, "AutoCheckSelect", false),
    d("compact-view", ADV, "UseCompactMode", false),
    d("separate-folder-windows", ADV, "SeparateProcess", false),
    d("full-path", "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\CabinetState", "FullPath", false),
    d("quick-frequent", EXPLORER, "ShowFrequent", true),
    d("quick-recent", EXPLORER, "ShowRecent", true),
    d("translucent-selection", ADV, "ListviewAlphaSelect", true),
    d("icons-only", ADV, "IconsOnly", false),
    // Search
    d("search-highlights", SEARCH, "IsDynamicSearchBoxEnabled", true),
    d("search-device-history", SEARCH, "IsDeviceSearchHistoryEnabled", true),
    d("search-work-account", SEARCH, "IsAADCloudSearchEnabled", true),
    d("search-microsoft-account", SEARCH, "IsMSACloudSearchEnabled", true),
    // Gaming
    d("game-bar-controller", GAMEBAR, "UseNexusForGameBarEnabled", true),
    d("game-bar-startup", GAMEBAR, "ShowStartupPanel", true),
    d("game-capture", "Software\\Microsoft\\Windows\\CurrentVersion\\GameDVR", "AppCaptureEnabled", true),
    d("game-recording", "System\\GameConfigStore", "GameDVR_Enabled", true),
    // Accessibility
    d("auto-hide-scrollbars", "Control Panel\\Accessibility", "DynamicScrollbars", true),
    // Privacy
    inv("language-list", "Control Panel\\International\\User Profile", "HttpAcceptLanguageOptOut", true),
    d("typing-personalization", "Software\\Microsoft\\Input\\TIPC", "Enabled", true),
    // App permissions (the main switch of each page: off blocks every app)
    consent("perm-camera", "webcam"),
    consent("perm-microphone", "microphone"),
    consent("perm-location", "location"),
    consent("perm-contacts", "contacts"),
    consent("perm-calendar", "appointments"),
    consent("perm-email", "email"),
    consent("perm-messaging", "chat"),
    consent("perm-calls", "phoneCall"),
    consent("perm-call-history", "phoneCallHistory"),
    consent("perm-account-info", "userAccountInformation"),
    consent("perm-notification-access", "userNotificationListener"),
    consent("perm-documents", "documentsLibrary"),
    consent("perm-pictures", "picturesLibrary"),
    consent("perm-videos", "videosLibrary"),
    consent("perm-file-system", "broadFileSystemAccess"),
    consent("perm-radios", "radios"),
    consent("perm-diagnostics", "appDiagnostics"),
    consent("perm-tasks", "userDataTasks"),
];

pub fn reg_switch(id: &str) -> Option<&'static RegSwitch> {
    REG_SWITCHES.iter().find(|s| s.id == id)
}

/// Full registry key of a switch (consent switches live under one shared root).
pub fn full_key(s: &RegSwitch) -> String {
    match s.store {
        Store::Consent => format!("{CONSENT_ROOT}{}", s.key),
        Store::Dword { .. } => s.key.to_string(),
    }
}

/// Switches that call a Windows API instead of the registry (named in the app).
pub const API_SWITCHES: &[&str] = &[
    "mouse-swap",
    "mouse-locate",
    "client-animations",
    "menu-animations",
    "tooltip-animations",
    "smooth-lists",
    "selection-fade",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for s in REG_SWITCHES {
            assert!(seen.insert(s.id), "{} twice", s.id);
        }
        for s in API_SWITCHES {
            assert!(seen.insert(*s), "{s} twice");
        }
    }

    #[test]
    fn dword_positions_differ_and_keys_are_user_level() {
        for s in REG_SWITCHES {
            if let Store::Dword { on, off } = s.store {
                assert_ne!(on, off, "{}", s.id);
            }
            assert!(!s.key.is_empty() && !s.name.is_empty(), "{}", s.id);
            assert!(!s.key.starts_with("HKEY"), "{} must be under HKCU", s.id);
        }
    }

    #[test]
    fn consent_keys_are_built_under_the_shared_root() {
        let s = reg_switch("perm-camera").unwrap();
        assert!(full_key(s).ends_with("ConsentStore\\webcam"));
        assert_eq!(s.name, "Value");
    }
}
