//! What each item does to Windows, as plain data.
//!
//! Nothing here touches the machine: a [`Plan`] is a list of [`Op`]s that `exec` applies
//! (and that tests can inspect on any OS).

use serde::{Deserialize, Serialize};

use crate::catalog::{Item, Preset, ITEMS};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Hive {
    /// HKEY_CURRENT_USER — no administrator needed.
    User,
    /// HKEY_LOCAL_MACHINE — needs administrator.
    Machine,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Value {
    Dword(u32),
    Str(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    /// Set one registry value (creating the key if needed).
    Reg {
        hive: Hive,
        key: String,
        name: String,
        value: Value,
    },
    /// Set a service's start type to Disabled.
    DisableService { name: String },
    /// Disable one scheduled task, e.g. `\Microsoft\Windows\Application Experience\ProgramDataUpdater`.
    DisableTask { path: String },
    /// Remove an app for the current user (if it is installed).
    RemoveApp { package: String },
    /// Remove an app from the Windows image, so new accounts and feature updates don't bring it back.
    RemoveProvisioned { package: String },
    /// Switch the active power plan.
    PowerPlan { guid: String },
    /// Delete leftover files in the user's temp folder.
    ClearTemp,
    /// Run OneDrive's own uninstaller.
    UninstallOneDrive,
}

impl Op {
    /// Whether this needs the elevated helper.
    pub fn needs_admin(&self) -> bool {
        match self {
            Op::Reg { hive, .. } => *hive == Hive::Machine,
            Op::DisableService { .. } | Op::DisableTask { .. } | Op::RemoveProvisioned { .. } => {
                true
            }
            Op::RemoveApp { .. }
            | Op::PowerPlan { .. }
            | Op::ClearTemp
            | Op::UninstallOneDrive => false,
        }
    }

    /// Whether `undo` can put things back exactly as they were.
    pub fn reversible(&self) -> bool {
        !matches!(
            self,
            Op::RemoveApp { .. }
                | Op::RemoveProvisioned { .. }
                | Op::ClearTemp
                | Op::UninstallOneDrive
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedOp {
    pub item: String,
    pub op: Op,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub ops: Vec<PlannedOp>,
}

impl Plan {
    /// The part that can run as the signed-in user.
    pub fn user_part(&self) -> Plan {
        Plan {
            ops: self.ops.iter().filter(|o| !o.op.needs_admin()).cloned().collect(),
        }
    }
    /// The part that needs the elevated helper.
    pub fn admin_part(&self) -> Plan {
        Plan {
            ops: self.ops.iter().filter(|o| o.op.needs_admin()).cloned().collect(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
    pub fn from_json(s: &str) -> Option<Plan> {
        serde_json::from_str(s).ok()
    }
}

/// Every item a preset includes, in catalog order.
pub fn items_in(preset: Preset) -> Vec<&'static Item> {
    ITEMS.iter().filter(|i| i.level <= preset.level()).collect()
}

/// `(apps removed, tweaks)` for a preset — the two numbers on each card.
pub fn counts(preset: Preset) -> (usize, usize) {
    let items = items_in(preset);
    let apps = items
        .iter()
        .filter(|i| i.kind == crate::catalog::Kind::App)
        .count();
    (apps, items.len() - apps)
}

/// The plan for a preset. `ssd` says whether Windows is installed on a solid-state drive;
/// the two SSD-only items make no changes otherwise.
pub fn build(preset: Preset, ssd: bool) -> Plan {
    let mut ops = Vec::new();
    for item in items_in(preset) {
        for op in ops_for(item.id, ssd) {
            ops.push(PlannedOp {
                item: item.id.to_string(),
                op,
            });
        }
    }
    Plan { ops }
}

// --- helpers ---------------------------------------------------------------------------

fn user(key: &str, name: &str, v: u32) -> Op {
    Op::Reg {
        hive: Hive::User,
        key: key.into(),
        name: name.into(),
        value: Value::Dword(v),
    }
}
fn user_s(key: &str, name: &str, v: &str) -> Op {
    Op::Reg {
        hive: Hive::User,
        key: key.into(),
        name: name.into(),
        value: Value::Str(v.into()),
    }
}
fn machine(key: &str, name: &str, v: u32) -> Op {
    Op::Reg {
        hive: Hive::Machine,
        key: key.into(),
        name: name.into(),
        value: Value::Dword(v),
    }
}
fn svc(name: &str) -> Op {
    Op::DisableService { name: name.into() }
}
fn task(path: &str) -> Op {
    Op::DisableTask { path: path.into() }
}
fn apps(packages: &[&str]) -> Vec<Op> {
    packages
        .iter()
        .flat_map(|p| {
            [
                Op::RemoveApp { package: (*p).into() },
                Op::RemoveProvisioned { package: (*p).into() },
            ]
        })
        .collect()
}

const CDM: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager";
const ADV: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
const POLICY_SYS: &str = "SOFTWARE\\Policies\\Microsoft\\Windows\\System";
const POLICY_EDGE: &str = "SOFTWARE\\Policies\\Microsoft\\Edge";
const DO_POLICY: &str = "SOFTWARE\\Policies\\Microsoft\\Windows\\DeliveryOptimization";

/// Windows' own "High performance" plan.
pub const HIGH_PERFORMANCE: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";

/// What an item does. Package names are Microsoft's; a package that isn't installed on
/// this PC is simply skipped when the plan runs.
pub fn ops_for(id: &str, ssd: bool) -> Vec<Op> {
    match id {
        // ---- apps ----
        "app-microsoft-clipchamp" => apps(&["Clipchamp.Clipchamp"]),
        "app-microsoft-news" => apps(&["Microsoft.BingNews"]),
        "app-solitaire-collection" => apps(&["Microsoft.MicrosoftSolitaireCollection"]),
        "app-feedback-hub" => apps(&["Microsoft.WindowsFeedbackHub"]),
        "app-get-help" => apps(&["Microsoft.GetHelp"]),
        "app-tips" => apps(&["Microsoft.Getstarted"]),
        "app-mixed-reality-portal" => apps(&["Microsoft.MixedReality.Portal"]),
        "app-microsoft-365-hub" => apps(&["Microsoft.MicrosoftOfficeHub"]),
        "app-teams-personal" => apps(&["MicrosoftTeams", "MSTeams"]),
        "app-copilot-app" => apps(&["Microsoft.Copilot", "Microsoft.Windows.Ai.Copilot.Provider"]),
        "app-widgets" => apps(&["MicrosoftWindows.Client.WebExperience"]),
        "app-cortana-app" => apps(&["Microsoft.549981C3F5F10"]),
        "app-skype" => apps(&["Microsoft.SkypeApp"]),
        "app-maps" => apps(&["Microsoft.WindowsMaps"]),
        "app-movies-and-tv" => apps(&["Microsoft.ZuneVideo"]),
        "app-power-automate" => apps(&["Microsoft.PowerAutomateDesktop"]),
        "app-xbox-app-and-game-bar" => apps(&[
            "Microsoft.GamingApp",
            "Microsoft.XboxGamingOverlay",
            "Microsoft.Xbox.TCUI",
            "Microsoft.XboxSpeechToTextOverlay",
        ]),
        "app-xbox-identity-provider" => apps(&["Microsoft.XboxIdentityProvider"]),
        "app-weather" => apps(&["Microsoft.BingWeather"]),
        "app-phone-link" => apps(&["Microsoft.YourPhone", "MicrosoftWindows.CrossDevice"]),
        "app-onedrive" => vec![Op::UninstallOneDrive],
        "app-quick-assist" => apps(&["MicrosoftCorporationII.QuickAssist"]),
        "app-dev-home" => apps(&["Microsoft.Windows.DevHome"]),
        "app-microsoft-family" => apps(&["MicrosoftCorporationII.MicrosoftFamily"]),

        // ---- privacy and ads ----
        "priv-stop-tips-and-suggestions" => vec![
            user(CDM, "SubscribedContent-338389Enabled", 0),
            user(CDM, "SubscribedContent-310093Enabled", 0),
            user(CDM, "SoftLandingEnabled", 0),
        ],
        "priv-remove-lock-screen-ads" => vec![
            user(CDM, "RotatingLockScreenOverlayEnabled", 0),
            user(CDM, "SubscribedContent-338387Enabled", 0),
        ],
        "priv-remove-ads-from-start" => vec![
            user(CDM, "SubscribedContent-338388Enabled", 0),
            user(ADV, "Start_IrisRecommendations", 0),
            user(ADV, "Start_AccountNotifications", 0),
        ],
        "priv-stop-suggested-apps-coming-back" => vec![
            user(CDM, "SilentInstalledAppsEnabled", 0),
            user(CDM, "OemPreInstalledAppsEnabled", 0),
            user(CDM, "PreInstalledAppsEnabled", 0),
            user(CDM, "PreInstalledAppsEverEnabled", 0),
            user(CDM, "ContentDeliveryAllowed", 0),
            user(CDM, "SystemPaneSuggestionsEnabled", 0),
        ],
        "priv-turn-off-bing-in-start-search" => vec![
            user(
                "Software\\Microsoft\\Windows\\CurrentVersion\\Search",
                "BingSearchEnabled",
                0,
            ),
            user(
                "Software\\Policies\\Microsoft\\Windows\\Explorer",
                "DisableSearchBoxSuggestions",
                1,
            ),
        ],
        "priv-turn-off-search-highlights" => vec![user(
            "Software\\Microsoft\\Windows\\CurrentVersion\\SearchSettings",
            "IsDynamicSearchBoxEnabled",
            0,
        )],
        "priv-turn-off-advertising-id" => vec![user(
            "Software\\Microsoft\\Windows\\CurrentVersion\\AdvertisingInfo",
            "Enabled",
            0,
        )],
        "priv-turn-off-tailored-experiences" => vec![user(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Privacy",
            "TailoredExperiencesWithDiagnosticDataEnabled",
            0,
        )],
        "priv-remove-settings-app-suggestions" => vec![
            user(CDM, "SubscribedContent-338393Enabled", 0),
            user(CDM, "SubscribedContent-353694Enabled", 0),
            user(CDM, "SubscribedContent-353696Enabled", 0),
        ],
        "priv-hide-finish-setting-up-nags" => vec![user(
            "Software\\Microsoft\\Windows\\CurrentVersion\\UserProfileEngagement",
            "ScoobeSystemSettingEnabled",
            0,
        )],
        "priv-remove-onedrive-promos-in-files" => {
            vec![user(ADV, "ShowSyncProviderNotifications", 0)]
        }
        "priv-remove-edge-first-run-prompts" => {
            vec![machine(POLICY_EDGE, "HideFirstRunExperience", 1)]
        }
        "priv-send-required-diagnostics-only" => vec![machine(
            "SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection",
            "AllowTelemetry",
            1,
        )],
        "priv-turn-off-tailored-diagnostics" => vec![machine(
            "SOFTWARE\\Policies\\Microsoft\\Windows\\CloudContent",
            "DisableTailoredExperiencesWithDiagnosticData",
            1,
        )],
        "priv-turn-off-activity-history" => vec![
            machine(POLICY_SYS, "EnableActivityFeed", 0),
            machine(POLICY_SYS, "PublishUserActivities", 0),
            machine(POLICY_SYS, "UploadUserActivities", 0),
        ],
        "priv-stop-feedback-prompts" => {
            vec![user("Software\\Microsoft\\Siuf\\Rules", "NumberOfSIUFInPeriod", 0)]
        }
        "priv-stop-cloud-clipboard-sync" => vec![machine(POLICY_SYS, "AllowCrossDeviceClipboard", 0)],
        "priv-turn-off-recall" => vec![machine(
            "SOFTWARE\\Policies\\Microsoft\\Windows\\WindowsAI",
            "DisableAIDataAnalysis",
            1,
        )],
        "priv-turn-off-cortana" => vec![machine(
            "SOFTWARE\\Policies\\Microsoft\\Windows\\Windows Search",
            "AllowCortana",
            0,
        )],

        // ---- speed ----
        "speed-high-performance-power-plan" => vec![Op::PowerPlan {
            guid: HIGH_PERFORMANCE.into(),
        }],
        "speed-remove-startup-delay" => vec![user(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Serialize",
            "StartupDelayInMSec",
            0,
        )],
        "speed-limit-background-apps" => vec![user(
            "Software\\Microsoft\\Windows\\CurrentVersion\\BackgroundAccessApplications",
            "GlobalUserDisabled",
            1,
        )],
        "speed-turn-game-mode-on" => vec![
            user("Software\\Microsoft\\GameBar", "AllowAutoGameMode", 1),
            user("Software\\Microsoft\\GameBar", "AutoGameModeEnabled", 1),
        ],
        "speed-hide-widgets-and-copilot-buttons" => {
            vec![user(ADV, "TaskbarDa", 0), user(ADV, "ShowCopilotButton", 0)]
        }
        "speed-shorter-menu-delay" => vec![user_s("Control Panel\\Desktop", "MenuShowDelay", "100")],
        "speed-clear-temporary-files" => vec![Op::ClearTemp],
        "speed-turn-storage-sense-on" => vec![user(
            "Software\\Microsoft\\Windows\\CurrentVersion\\StorageSense\\Parameters\\StoragePolicy",
            "01",
            1,
        )],
        "speed-close-stuck-apps-faster-on-shutdown" => vec![
            user_s("Control Panel\\Desktop", "WaitToKillAppTimeout", "2000"),
            user_s("Control Panel\\Desktop", "HungAppTimeout", "2000"),
            user_s("Control Panel\\Desktop", "AutoEndTasks", "1"),
        ],
        "speed-turn-off-sysmain-on-ssds" => {
            if ssd {
                vec![svc("SysMain")]
            } else {
                vec![]
            }
        }
        "speed-turn-off-search-indexing-on-ssds" => {
            if ssd {
                vec![svc("WSearch")]
            } else {
                vec![]
            }
        }

        // ---- background services ----
        "svc-turn-off-the-telemetry-service" => vec![svc("DiagTrack")],
        "svc-turn-off-telemetry-tasks" => vec![
            task("\\Microsoft\\Windows\\Application Experience\\Microsoft Compatibility Appraiser"),
            task("\\Microsoft\\Windows\\Application Experience\\ProgramDataUpdater"),
            task("\\Microsoft\\Windows\\Application Experience\\StartupAppTask"),
            task("\\Microsoft\\Windows\\Customer Experience Improvement Program\\Consolidator"),
            task("\\Microsoft\\Windows\\Customer Experience Improvement Program\\UsbCeip"),
            task("\\Microsoft\\Windows\\Customer Experience Improvement Program\\KernelCeipTask"),
        ],
        "svc-stop-edge-running-in-the-background" => vec![
            machine(POLICY_EDGE, "BackgroundModeEnabled", 0),
            machine(POLICY_EDGE, "StartupBoostEnabled", 0),
        ],
        "svc-stop-sharing-updates-with-other-pcs" => vec![machine(DO_POLICY, "DODownloadMode", 0)],
        "svc-turn-off-xbox-background-services" => vec![
            svc("XblAuthManager"),
            svc("XblGameSave"),
            svc("XboxGipSvc"),
            svc("XboxNetApiSvc"),
        ],
        "svc-turn-off-fax" => vec![svc("Fax")],
        "svc-turn-off-retail-demo" => vec![svc("RetailDemo")],
        "svc-stop-maps-downloads" => vec![svc("MapsBroker")],
        "svc-stop-windows-insider-checks" => vec![
            machine(
                "SOFTWARE\\Policies\\Microsoft\\Windows\\PreviewBuilds",
                "AllowBuildPreview",
                0,
            ),
            machine(
                "SOFTWARE\\Microsoft\\WindowsSelfHost\\UI\\Visibility",
                "HideInsiderPage",
                1,
            ),
        ],
        "svc-turn-off-remote-registry" => vec![svc("RemoteRegistry")],
        "svc-turn-off-the-compatibility-assistant" => vec![svc("PcaSvc")],
        _ => vec![],
    }
}
