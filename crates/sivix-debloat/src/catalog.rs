//! The list of everything a preset can change, and what each item does to Windows.
//!
//! Item ids are written into the undo journal, so never rename one.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A preinstalled app that gets removed.
    App,
    /// A privacy or advertising setting.
    Privacy,
    /// A setting that makes Windows lighter.
    Speed,
    /// A background service, scheduled task or policy.
    Service,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Preset {
    Light,
    Balanced,
    Maximum,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::Light, Preset::Balanced, Preset::Maximum];

    /// 1, 2 or 3 — an item with `level <= preset.level()` belongs to the preset.
    pub fn level(self) -> u8 {
        match self {
            Preset::Light => 1,
            Preset::Balanced => 2,
            Preset::Maximum => 3,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Preset::Light => "Light",
            Preset::Balanced => "Balanced",
            Preset::Maximum => "Maximum",
        }
    }
    pub fn from_name(s: &str) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(s))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Item {
    pub id: &'static str,
    pub kind: Kind,
    pub name: &'static str,
    /// One plain sentence. Empty for apps (their name says it all).
    pub desc: &'static str,
    /// First preset that includes this item: 1 Light, 2 Balanced, 3 Maximum.
    pub level: u8,
}

/// Things the presets never touch. Shown to people, and checked by a test against the
/// package names below so nothing here can be removed by accident.
pub const ALWAYS_LEFT_ALONE: &str =
    "Windows Update, Defender, the Microsoft Store, Photos, Calculator, Notepad, Edge itself, and all your drivers";

// GENERATED FROM THE APPROVED DESIGN LIST — edit carefully; ids are stored in journals.
pub const ITEMS: &[Item] = &[
    Item { id: "app-microsoft-clipchamp", kind: Kind::App, name: "Microsoft Clipchamp", desc: "", level: 1 },
    Item { id: "app-microsoft-news", kind: Kind::App, name: "Microsoft News", desc: "", level: 1 },
    Item { id: "app-solitaire-collection", kind: Kind::App, name: "Solitaire Collection", desc: "", level: 1 },
    Item { id: "app-feedback-hub", kind: Kind::App, name: "Feedback Hub", desc: "", level: 1 },
    Item { id: "app-get-help", kind: Kind::App, name: "Get Help", desc: "", level: 1 },
    Item { id: "app-tips", kind: Kind::App, name: "Tips", desc: "", level: 1 },
    Item { id: "app-mixed-reality-portal", kind: Kind::App, name: "Mixed Reality Portal", desc: "", level: 1 },
    Item { id: "app-microsoft-365-hub", kind: Kind::App, name: "Microsoft 365 hub", desc: "", level: 1 },
    Item { id: "app-teams-personal", kind: Kind::App, name: "Teams (personal)", desc: "", level: 2 },
    Item { id: "app-copilot-app", kind: Kind::App, name: "Copilot app", desc: "", level: 2 },
    Item { id: "app-widgets", kind: Kind::App, name: "Widgets", desc: "", level: 2 },
    Item { id: "app-cortana-app", kind: Kind::App, name: "Cortana app", desc: "", level: 2 },
    Item { id: "app-skype", kind: Kind::App, name: "Skype", desc: "", level: 2 },
    Item { id: "app-maps", kind: Kind::App, name: "Maps", desc: "", level: 2 },
    Item { id: "app-movies-and-tv", kind: Kind::App, name: "Movies and TV", desc: "", level: 2 },
    Item { id: "app-power-automate", kind: Kind::App, name: "Power Automate", desc: "", level: 2 },
    Item { id: "app-xbox-app-and-game-bar", kind: Kind::App, name: "Xbox app and Game Bar", desc: "", level: 3 },
    Item { id: "app-xbox-identity-provider", kind: Kind::App, name: "Xbox identity provider", desc: "", level: 3 },
    Item { id: "app-weather", kind: Kind::App, name: "Weather", desc: "", level: 3 },
    Item { id: "app-phone-link", kind: Kind::App, name: "Phone Link", desc: "", level: 3 },
    Item { id: "app-onedrive", kind: Kind::App, name: "OneDrive", desc: "", level: 3 },
    Item { id: "app-quick-assist", kind: Kind::App, name: "Quick Assist", desc: "", level: 3 },
    Item { id: "app-dev-home", kind: Kind::App, name: "Dev Home", desc: "", level: 3 },
    Item { id: "app-microsoft-family", kind: Kind::App, name: "Microsoft Family", desc: "", level: 3 },
    Item { id: "priv-stop-tips-and-suggestions", kind: Kind::Privacy, name: "Stop tips and suggestions", desc: "Windows stops popping up “did you know” notices.", level: 1 },
    Item { id: "priv-remove-lock-screen-ads", kind: Kind::Privacy, name: "Remove lock screen ads", desc: "Spotlight keeps pictures but drops promotions.", level: 1 },
    Item { id: "priv-remove-ads-from-start", kind: Kind::Privacy, name: "Remove ads from Start", desc: "No more “recommended” app promotions.", level: 1 },
    Item { id: "priv-stop-suggested-apps-coming-back", kind: Kind::Privacy, name: "Stop suggested apps coming back", desc: "Windows won't quietly reinstall things you removed.", level: 1 },
    Item { id: "priv-turn-off-bing-in-start-search", kind: Kind::Privacy, name: "Turn off Bing in Start search", desc: "Search only looks at this PC.", level: 1 },
    Item { id: "priv-turn-off-search-highlights", kind: Kind::Privacy, name: "Turn off search highlights", desc: "No daily doodles or trending items in search.", level: 1 },
    Item { id: "priv-turn-off-advertising-id", kind: Kind::Privacy, name: "Turn off advertising ID", desc: "Apps can't build an ad profile from your ID.", level: 1 },
    Item { id: "priv-turn-off-tailored-experiences", kind: Kind::Privacy, name: "Turn off tailored experiences", desc: "No personalised tips based on how you use Windows.", level: 1 },
    Item { id: "priv-remove-settings-app-suggestions", kind: Kind::Privacy, name: "Remove Settings app suggestions", desc: "No promoted offers inside Settings.", level: 1 },
    Item { id: "priv-hide-finish-setting-up-nags", kind: Kind::Privacy, name: "Hide “finish setting up” nags", desc: "The full-screen set-up reminders stop.", level: 1 },
    Item { id: "priv-remove-onedrive-promos-in-files", kind: Kind::Privacy, name: "Remove OneDrive promos in Files", desc: "No upsell banners in the file manager.", level: 1 },
    Item { id: "priv-remove-edge-first-run-prompts", kind: Kind::Privacy, name: "Remove Edge first-run prompts", desc: "No shopping or welcome pop-ups.", level: 1 },
    Item { id: "priv-send-required-diagnostics-only", kind: Kind::Privacy, name: "Send required diagnostics only", desc: "Windows sends the minimum it allows.", level: 2 },
    Item { id: "priv-turn-off-tailored-diagnostics", kind: Kind::Privacy, name: "Turn off tailored diagnostics", desc: "Diagnostic data isn't used for suggestions.", level: 2 },
    Item { id: "priv-turn-off-activity-history", kind: Kind::Privacy, name: "Turn off activity history", desc: "Windows stops keeping a timeline of what you open.", level: 2 },
    Item { id: "priv-stop-feedback-prompts", kind: Kind::Privacy, name: "Stop feedback prompts", desc: "No “how are we doing?” pop-ups.", level: 2 },
    Item { id: "priv-stop-cloud-clipboard-sync", kind: Kind::Privacy, name: "Stop cloud clipboard sync", desc: "Copied text stays on this PC.", level: 2 },
    Item { id: "priv-turn-off-recall", kind: Kind::Privacy, name: "Turn off Recall", desc: "No automatic screenshots of your screen.", level: 3 },
    Item { id: "priv-turn-off-cortana", kind: Kind::Privacy, name: "Turn off Cortana", desc: "The old assistant stays off.", level: 3 },
    Item { id: "speed-high-performance-power-plan", kind: Kind::Speed, name: "High performance power plan", desc: "The CPU is allowed to run at full speed when needed.", level: 2 },
    Item { id: "speed-remove-startup-delay", kind: Kind::Speed, name: "Remove startup delay", desc: "Apps that start with Windows no longer wait.", level: 2 },
    Item { id: "speed-limit-background-apps", kind: Kind::Speed, name: "Limit background apps", desc: "Apps stop running when you aren't using them.", level: 2 },
    Item { id: "speed-turn-game-mode-on", kind: Kind::Speed, name: "Turn Game Mode on", desc: "Games get priority over background work.", level: 2 },
    Item { id: "speed-hide-widgets-and-copilot-buttons", kind: Kind::Speed, name: "Hide Widgets and Copilot buttons", desc: "Fewer things loading behind the taskbar.", level: 2 },
    Item { id: "speed-shorter-menu-delay", kind: Kind::Speed, name: "Shorter menu delay", desc: "Menus open straight away.", level: 2 },
    Item { id: "speed-clear-temporary-files", kind: Kind::Speed, name: "Clear temporary files", desc: "Frees space used by leftovers.", level: 2 },
    Item { id: "speed-turn-storage-sense-on", kind: Kind::Speed, name: "Turn Storage Sense on", desc: "Windows tidies temp files on its own.", level: 2 },
    Item { id: "speed-close-stuck-apps-faster-on-shutdown", kind: Kind::Speed, name: "Close stuck apps faster on shutdown", desc: "Shutdown stops waiting on frozen apps.", level: 2 },
    Item { id: "speed-turn-off-sysmain-on-ssds", kind: Kind::Speed, name: "Turn off SysMain on SSDs", desc: "Skips pre-loading that an SSD doesn't need.", level: 3 },
    Item { id: "speed-turn-off-search-indexing-on-ssds", kind: Kind::Speed, name: "Turn off search indexing on SSDs", desc: "Less background disk work.", level: 3 },
    Item { id: "svc-turn-off-the-telemetry-service", kind: Kind::Service, name: "Turn off the telemetry service", desc: "Stops the DiagTrack service entirely.", level: 3 },
    Item { id: "svc-turn-off-telemetry-tasks", kind: Kind::Service, name: "Turn off telemetry tasks", desc: "Disables the scheduled data-collection tasks.", level: 3 },
    Item { id: "svc-stop-edge-running-in-the-background", kind: Kind::Service, name: "Stop Edge running in the background", desc: "Edge closes fully when you close it.", level: 3 },
    Item { id: "svc-stop-sharing-updates-with-other-pcs", kind: Kind::Service, name: "Stop sharing updates with other PCs", desc: "No peer-to-peer upload of Windows updates.", level: 3 },
    Item { id: "svc-turn-off-xbox-background-services", kind: Kind::Service, name: "Turn off Xbox background services", desc: "Frees memory if you don't use Xbox.", level: 3 },
    Item { id: "svc-turn-off-fax", kind: Kind::Service, name: "Turn off Fax", desc: "A service almost nobody uses.", level: 3 },
    Item { id: "svc-turn-off-retail-demo", kind: Kind::Service, name: "Turn off Retail Demo", desc: "A shop-display service.", level: 3 },
    Item { id: "svc-stop-maps-downloads", kind: Kind::Service, name: "Stop Maps downloads", desc: "No background map updates.", level: 3 },
    Item { id: "svc-stop-windows-insider-checks", kind: Kind::Service, name: "Stop Windows Insider checks", desc: "No preview-build checks.", level: 3 },
    Item { id: "svc-turn-off-remote-registry", kind: Kind::Service, name: "Turn off Remote Registry", desc: "Closes a remote-access service.", level: 3 },
    Item { id: "svc-turn-off-the-compatibility-assistant", kind: Kind::Service, name: "Turn off the compatibility assistant", desc: "No “this program may not run” pop-ups.", level: 3 },
];
