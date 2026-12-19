//! Adwaita symbolic icons (adwaita-icon-theme, CC-BY-SA 3.0 / LGPL-3.0, see icons/COPYING*).
//! Embedded as text and rendered natively by Direct2D's SVG support, which has no
//! masks, filters or embedded images — icons using those are left out.

pub const ICONS: &[(&str, &str)] = &[
    (
        "airplane-mode",
        include_str!("icons/airplane-mode-symbolic.svg"),
    ),
    (
        "audio-volume-high",
        include_str!("icons/audio-volume-high-symbolic.svg"),
    ),
    (
        "audio-volume-low",
        include_str!("icons/audio-volume-low-symbolic.svg"),
    ),
    (
        "audio-volume-medium",
        include_str!("icons/audio-volume-medium-symbolic.svg"),
    ),
    (
        "audio-volume-muted",
        include_str!("icons/audio-volume-muted-symbolic.svg"),
    ),
    (
        "battery-level-10",
        include_str!("icons/battery-level-10-symbolic.svg"),
    ),
    (
        "battery-level-100",
        include_str!("icons/battery-level-100-symbolic.svg"),
    ),
    (
        "battery-level-100-charged",
        include_str!("icons/battery-level-100-charged-symbolic.svg"),
    ),
    (
        "battery-level-20",
        include_str!("icons/battery-level-20-symbolic.svg"),
    ),
    (
        "battery-level-50",
        include_str!("icons/battery-level-50-symbolic.svg"),
    ),
    (
        "battery-level-50-charging",
        include_str!("icons/battery-level-50-charging-symbolic.svg"),
    ),
    (
        "battery-level-80",
        include_str!("icons/battery-level-80-symbolic.svg"),
    ),
    ("bluetooth", include_str!("icons/bluetooth-symbolic.svg")),
    (
        "bluetooth-disabled",
        include_str!("icons/bluetooth-disabled-symbolic.svg"),
    ),
    (
        "camera-photo",
        include_str!("icons/camera-photo-symbolic.svg"),
    ),
    (
        "color-select",
        include_str!("icons/color-select-symbolic.svg"),
    ),
    ("computer", include_str!("icons/computer-symbolic.svg")),
    (
        "display-brightness",
        include_str!("icons/display-brightness-symbolic.svg"),
    ),
    ("edit-undo", include_str!("icons/edit-undo-symbolic.svg")),
    (
        "emblem-system",
        include_str!("icons/emblem-system-symbolic.svg"),
    ),
    ("folder", include_str!("icons/folder-symbolic.svg")),
    ("go-next", include_str!("icons/go-next-symbolic.svg")),
    (
        "go-previous",
        include_str!("icons/go-previous-symbolic.svg"),
    ),
    (
        "image-x-generic",
        include_str!("icons/image-x-generic-symbolic.svg"),
    ),
    (
        "network-offline",
        include_str!("icons/network-offline-symbolic.svg"),
    ),
    (
        "network-wired",
        include_str!("icons/network-wired-symbolic.svg"),
    ),
    (
        "network-wireless-offline",
        include_str!("icons/network-wireless-offline-symbolic.svg"),
    ),
    (
        "network-wireless-signal-excellent",
        include_str!("icons/network-wireless-signal-excellent-symbolic.svg"),
    ),
    (
        "network-wireless-signal-good",
        include_str!("icons/network-wireless-signal-good-symbolic.svg"),
    ),
    (
        "network-wireless-signal-none",
        include_str!("icons/network-wireless-signal-none-symbolic.svg"),
    ),
    (
        "network-wireless-signal-ok",
        include_str!("icons/network-wireless-signal-ok-symbolic.svg"),
    ),
    (
        "network-wireless-signal-weak",
        include_str!("icons/network-wireless-signal-weak-symbolic.svg"),
    ),
    (
        "night-light",
        include_str!("icons/night-light-symbolic.svg"),
    ),
    (
        "object-select",
        include_str!("icons/object-select-symbolic.svg"),
    ),
    ("pan-end", include_str!("icons/pan-end-symbolic.svg")),
    ("pan-start", include_str!("icons/pan-start-symbolic.svg")),
    (
        "power-profile-balanced",
        include_str!("icons/power-profile-balanced-symbolic.svg"),
    ),
    (
        "power-profile-performance",
        include_str!("icons/power-profile-performance-symbolic.svg"),
    ),
    (
        "power-profile-power-saver",
        include_str!("icons/power-profile-power-saver-symbolic.svg"),
    ),
    (
        "preferences-desktop-display",
        include_str!("icons/preferences-desktop-display-symbolic.svg"),
    ),
    (
        "preferences-system",
        include_str!("icons/preferences-system-symbolic.svg"),
    ),
    (
        "security-high",
        include_str!("icons/security-high-symbolic.svg"),
    ),
    (
        "system-lock-screen",
        include_str!("icons/system-lock-screen-symbolic.svg"),
    ),
    (
        "system-search",
        include_str!("icons/system-search-symbolic.svg"),
    ),
    (
        "system-shutdown",
        include_str!("icons/system-shutdown-symbolic.svg"),
    ),
    (
        "view-app-grid",
        include_str!("icons/view-app-grid-symbolic.svg"),
    ),
    ("view-dual", include_str!("icons/view-dual-symbolic.svg")),
    ("view-grid", include_str!("icons/view-grid-symbolic.svg")),
    (
        "weather-clear-night",
        include_str!("icons/weather-clear-night-symbolic.svg"),
    ),
    (
        "window-close",
        include_str!("icons/window-close-symbolic.svg"),
    ),
    (
        "go-up",
        include_str!("icons/go-up-symbolic.svg"),
    ),
    (
        "view-list",
        include_str!("icons/view-list-symbolic.svg"),
    ),
    (
        "edit-copy",
        include_str!("icons/edit-copy-symbolic.svg"),
    ),
    (
        "edit-cut",
        include_str!("icons/edit-cut-symbolic.svg"),
    ),
    (
        "edit-paste",
        include_str!("icons/edit-paste-symbolic.svg"),
    ),
    (
        "edit-delete",
        include_str!("icons/edit-delete-symbolic.svg"),
    ),
    (
        "folder-new",
        include_str!("icons/folder-new-symbolic.svg"),
    ),
    (
        "list-add",
        include_str!("icons/list-add-symbolic.svg"),
    ),
    (
        "window-minimize",
        include_str!("icons/window-minimize-symbolic.svg"),
    ),
    (
        "window-maximize",
        include_str!("icons/window-maximize-symbolic.svg"),
    ),
    (
        "window-restore",
        include_str!("icons/window-restore-symbolic.svg"),
    ),
    (
        "open-menu",
        include_str!("icons/open-menu-symbolic.svg"),
    ),
    (
        "user-home",
        include_str!("icons/user-home-symbolic.svg"),
    ),
    (
        "folder-download",
        include_str!("icons/folder-download-symbolic.svg"),
    ),
    (
        "folder-music",
        include_str!("icons/folder-music-symbolic.svg"),
    ),
    (
        "folder-pictures",
        include_str!("icons/folder-pictures-symbolic.svg"),
    ),
    (
        "folder-videos",
        include_str!("icons/folder-videos-symbolic.svg"),
    ),
    (
        "folder-documents",
        include_str!("icons/folder-documents-symbolic.svg"),
    ),
    (
        "folder-templates",
        include_str!("icons/folder-templates-symbolic.svg"),
    ),
    (
        "user-desktop",
        include_str!("icons/user-desktop-symbolic.svg"),
    ),
    (
        "user-trash",
        include_str!("icons/user-trash-symbolic.svg"),
    ),
    (
        "drive-harddisk",
        include_str!("icons/drive-harddisk-symbolic.svg"),
    ),
    (
        "drive-removable-media",
        include_str!("icons/drive-removable-media-symbolic.svg"),
    ),
    (
        "starred",
        include_str!("icons/starred-symbolic.svg"),
    ),
    (
        "document-open-recent",
        include_str!("icons/document-open-recent-symbolic.svg"),
    ),
    (
        "view-refresh",
        include_str!("icons/view-refresh-symbolic.svg"),
    ),
    (
        "document-edit",
        include_str!("icons/document-edit-symbolic.svg"),
    ),
    (
        "send-to",
        include_str!("icons/send-to-symbolic.svg"),
    ),
    (
        "folder-open",
        include_str!("icons/folder-open-symbolic.svg"),
    ),
    (
        "pan-down",
        include_str!("icons/pan-down-symbolic.svg"),
    ),
    (
        "view-sort-descending",
        include_str!("icons/view-sort-descending-symbolic.svg"),
    ),
    (
        "view-sort-ascending",
        include_str!("icons/view-sort-ascending-symbolic.svg"),
    ),
    (
        "emblem-documents",
        include_str!("icons/emblem-documents-symbolic.svg"),
    ),
    (
        "text-x-generic",
        include_str!("icons/text-x-generic-symbolic.svg"),
    ),
    (
        "folder-publicshare",
        include_str!("icons/folder-publicshare-symbolic.svg"),
    ),
    (
        "edit-find",
        include_str!("icons/edit-find-symbolic.svg"),
    ),
    (
        "media-playback-start",
        include_str!("icons/media-playback-start-symbolic.svg"),
    ),
    ("sx-display", include_str!("icons/sx-display-symbolic.svg")),
    ("sx-sound", include_str!("icons/sx-sound-symbolic.svg")),
    ("sx-bell", include_str!("icons/sx-bell-symbolic.svg")),
    ("sx-moon", include_str!("icons/sx-moon-symbolic.svg")),
    ("sx-battery", include_str!("icons/sx-battery-symbolic.svg")),
    ("sx-storage", include_str!("icons/sx-storage-symbolic.svg")),
    ("sx-layers", include_str!("icons/sx-layers-symbolic.svg")),
    ("sx-info", include_str!("icons/sx-info-symbolic.svg")),
    ("sx-wifi", include_str!("icons/sx-wifi-symbolic.svg")),
    ("sx-globe", include_str!("icons/sx-globe-symbolic.svg")),
    ("sx-palette", include_str!("icons/sx-palette-symbolic.svg")),
    ("sx-grid", include_str!("icons/sx-grid-symbolic.svg")),
    ("sx-user", include_str!("icons/sx-user-symbolic.svg")),
    ("sx-clock", include_str!("icons/sx-clock-symbolic.svg")),
    ("sx-gamepad", include_str!("icons/sx-gamepad-symbolic.svg")),
    ("sx-access", include_str!("icons/sx-access-symbolic.svg")),
    ("sx-shield", include_str!("icons/sx-shield-symbolic.svg")),
    ("sx-refresh", include_str!("icons/sx-refresh-symbolic.svg")),
    ("sx-search", include_str!("icons/sx-search-symbolic.svg")),
    ("sx-mouse", include_str!("icons/sx-mouse-symbolic.svg")),
    ("sx-keyboard", include_str!("icons/sx-keyboard-symbolic.svg")),
    ("sx-printer", include_str!("icons/sx-printer-symbolic.svg")),
    ("sx-lock", include_str!("icons/sx-lock-symbolic.svg")),
    ("sx-folder", include_str!("icons/sx-folder-symbolic.svg")),
    ("sx-plane", include_str!("icons/sx-plane-symbolic.svg")),
    ("sx-sun", include_str!("icons/sx-sun-symbolic.svg")),
    ("sx-gear", include_str!("icons/sx-gear-symbolic.svg")),
    ("sx-dash", include_str!("icons/sx-dash-symbolic.svg")),
    ("sx-term", include_str!("icons/sx-term-symbolic.svg")),
    ("sx-x", include_str!("icons/sx-x-symbolic.svg")),
    ("sx-back", include_str!("icons/sx-back-symbolic.svg")),
];
