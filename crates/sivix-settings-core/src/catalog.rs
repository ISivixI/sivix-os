//! Every page, by category. Sivix Settings only lists what belongs to Sivix OS and its
//! parts: the shell, desktop widgets, window effects, Sivix Files and the Mirage dock.

use crate::{Action, Category, Entry, Native};

pub const CATEGORIES: &[Category] = &[
    Category { id: "updates", title: "Updates", icon: "sx-refresh", color: 0x2ec27e,
        blurb: ["Check for a newer Sivix OS", "Install it with one click", "No reinstalling needed"] },
    Category { id: "sivix", title: "Sivix OS", icon: "sx-dash", color: 0xe01b24,
        blurb: ["Welcome tour and setup", "Speed and cleanup", "Restore the Windows taskbar"] },
    Category { id: "widgets", title: "Desktop widgets", icon: "sx-clock", color: 0xe5a50a,
        blurb: ["Turn widgets on or off", "Liquid glass, solid, light, minimal", "Choose which ones show"] },
    Category { id: "windows", title: "Windows & motion", icon: "sx-layers", color: 0x9141ac,
        blurb: ["How a window feels when you drag it", "Wobble, lean or comet", "Or no animation at all"] },
    Category { id: "files", title: "Sivix Files", icon: "sx-folder", color: 0x3584e4,
        blurb: ["Open your file manager", "File extensions", "Hidden files"] },
    Category { id: "linux", title: "Linux", icon: "sx-term", color: 0xf5792a,
        blurb: ["Linux on its own partition", "Switch over with one click", "Check what this PC can do"] },
    Category { id: "dock", title: "Dock (Mirage)", icon: "sx-grid", color: 0xe66100,
        blurb: ["Size, pinned apps and icons", "Opens Mirage's own settings", "Packaged with Sivix OS"] },
];

const fn sw(cat: &'static str, group: &'static str, title: &'static str, desc: &'static str, n: Native, kw: &'static str) -> Entry {
    Entry { cat, group, title, desc, action: Action::Switch(n), keywords: kw }
}
const fn run(cat: &'static str, group: &'static str, title: &'static str, desc: &'static str, cmd: &'static str, kw: &'static str) -> Entry {
    Entry { cat, group, title, desc, action: Action::Run(cmd), keywords: kw }
}
const fn l(cat: &'static str, group: &'static str, title: &'static str, desc: &'static str, uri: &'static str, kw: &'static str) -> Entry {
    Entry { cat, group, title, desc, action: Action::Uri(uri), keywords: kw }
}

pub const ENTRIES: &[Entry] = &[
    // ---- Updates ----
    run("updates", "Sivix OS", "Check for updates", "Ask GitHub whether a newer Sivix OS has been released.", "update:check", "update upgrade version latest release github new"),
    run("updates", "Sivix OS", "Update Sivix OS", "Download the newest release and install it. Sivix OS restarts by itself.", "update:install", "update upgrade install download latest release github"),
    run("updates", "Sivix OS", "What's new", "Open the release notes on GitHub.", "update:notes", "changelog release notes releases github news"),
    // ---- Sivix OS ----
    run("sivix", "Setup", "Welcome tour", "Open the setup again: look, taskbar and wallpapers.", "setup", "first run onboarding wallpapers"),
    run("sivix", "Speed and cleanup", "Choose a preset again", "Open the tour at the speed and cleanup step: Light, Balanced or Maximum.", "setup", "debloat optimize faster remove apps privacy"),
    run("sivix", "Speed and cleanup", "Undo changes", "Put back the settings, services and tasks that the speed and cleanup step changed. Removed apps can be reinstalled from the Store.", "debloat-undo", "debloat revert restore telemetry services apps speed optimize"),
    run("sivix", "Undo", "Restore Windows taskbar", "Stop Sivix OS and put the Windows taskbar back.", "restore", "uninstall disable revert"),
    l("sivix", "More", "Windows Settings", "For everything that isn't part of Sivix OS: display, network, accounts and the rest.", "ms-settings:", "windows settings control panel wifi bluetooth display"),
    // ---- Linux ----
    run("linux", "This PC", "Check what this PC can do", "Reads the firmware, the disk and whether hibernating works, and writes it all down. Changes nothing.", "dualboot:check", "linux dual boot uefi bios gpt bitlocker hibernate secure boot partition check"),
    run("linux", "Switching", "Switch to Linux", "Hibernate Windows, with everything still open, and start Linux. Windows comes back exactly as you left it.", "dualboot:switch", "linux switch reboot boot hibernate swap os"),
    run("linux", "Install", "Install Fedora (GNOME) alongside Windows", "Shrinks Windows, gives Fedora Workstation with GNOME its own partition and runs its installer. Asks before anything is changed.", "dualboot:install:fedora", "linux install fedora gnome partition dual boot distro"),
    run("linux", "Install", "Install Bazzite (GNOME) alongside Windows", "Shrinks Windows, gives Bazzite with GNOME its own partition and runs its installer. Asks before anything is changed.", "dualboot:install:bazzite", "linux install bazzite gnome gaming nvidia partition dual boot distro"),
    run("linux", "Which Linux", "Linux on its own partition", "The Linux menu in the top bar switches the whole PC over to Linux. Needs Linux installed on a partition.", "dualboot:mode:native", "linux native partition dual boot switch mode"),
    run("linux", "Which Linux", "Linux inside Windows", "The Linux menu opens the Linux that runs in a window next to Windows. No restart, no partition.", "dualboot:mode:wsl", "linux wsl wsl2 window virtual mode"),
    run("linux", "Advanced", "Practice mode", "While this is on, Sivix checks every disk and firmware change against your PC but carries none of them out. On by default.", "dualboot:dry-run:on", "linux dry run practice safe test simulate"),
    run("linux", "Advanced", "Turn practice mode off", "Lets Sivix really change partitions and firmware. Only do this once a practice run has gone through cleanly.", "dualboot:dry-run:off", "linux dry run practice real apply disk"),
    run("linux", "Advanced", "Undo the last change", "Puts back the boot order, hibernation and anything else the last run changed.", "dualboot:undo", "linux undo revert restore boot order rollback"),
    run("linux", "Advanced", "Open the logs", "Opens the folder with the Linux and dual boot logs in it.", "dualboot:logs", "linux logs copy diagnostics troubleshoot"),
    // ---- Widgets ----
    run("widgets", "Desktop widgets", "Turn widgets on", "Show the clock, weather, calendar and more on your desktop.", "widgets:on", "desktop widgets clock weather calendar gadgets"),
    run("widgets", "Desktop widgets", "Turn widgets off", "Hide the desktop widgets.", "widgets:off", "desktop widgets hide remove gadgets"),
    run("widgets", "Look", "Look: Liquid glass", "See-through, frosted cards.", "widgets:glass", "widgets style design glass transparent"),
    run("widgets", "Look", "Look: Solid", "Flat cards that match Sivix OS.", "widgets:solid", "widgets style design dark flat"),
    run("widgets", "Look", "Look: Light frosted", "Pale, soft cards for bright wallpapers.", "widgets:light", "widgets style design white bright"),
    run("widgets", "Look", "Look: Minimal", "Just text on your wallpaper, no cards.", "widgets:minimal", "widgets style design plain text"),
    run("widgets", "Show or hide", "Show or hide: Clock", "Switch the clock widget on or off.", "widgets:toggle-clock", "widgets time"),
    run("widgets", "Show or hide", "Show or hide: Weather", "Switch the weather widget on or off.", "widgets:toggle-weather", "widgets forecast"),
    run("widgets", "Show or hide", "Show or hide: Now playing", "Switch the media widget on or off.", "widgets:toggle-media", "widgets music player spotify"),
    run("widgets", "Show or hide", "Show or hide: Calendar", "Switch the calendar widget on or off.", "widgets:toggle-calendar", "widgets month dates"),
    run("widgets", "Show or hide", "Show or hide: This PC", "Switch the PC stats widget on or off.", "widgets:toggle-system", "widgets cpu memory disk performance"),
    run("widgets", "Show or hide", "Show or hide: Note", "Switch the sticky note on or off.", "widgets:toggle-note", "widgets sticky notes"),
    run("widgets", "More", "Weather: find my city", "Look up your city from your internet address (asks first) so the weather widget works.", "widgets-city", "widgets weather location city forecast temperature"),
    run("widgets", "More", "Reset widget positions", "Put every widget back where it started. Drag a widget on the desktop to move it.", "widgets:reset-positions", "widgets move drag place layout"),
    // ---- Windows & motion ----
    run("windows", "Dragging a window", "Drag animation: Wobble", "The window bends like jelly as you drag it, then wobbles to rest. The default.", "drag-fx:wobble", "window drag move animation effect wobbly jelly bend spring"),
    run("windows", "Dragging a window", "Drag animation: Lean", "The window tilts into the direction you move, and straightens when you stop.", "drag-fx:lean", "window drag move animation effect tilt slant skew"),
    run("windows", "Dragging a window", "Drag animation: Comet", "A streak of light in your accent color follows the window and fades away.", "drag-fx:comet", "window drag move animation effect trail light glow streak"),
    run("windows", "Dragging a window", "Drag animation: None", "Windows move exactly like they do in Windows.", "drag-fx:off", "window drag move animation effect off none disable"),
    // ---- Sivix Files ----
    run("files", "Sivix Files", "Open Sivix Files", "Start the file manager. Its themes and layout are in its own options.", "files", "explorer folders theme look"),
    run("files", "Sivix Storage", "Open Sivix Storage", "See what takes up space on your drives, and clear it out.", "storage", "disk space drive full clean large files"),
    sw("files", "File view", "Show file extensions", "Show .txt, .png and friends at the end of names.", Native::FileExtensions, "hide extension suffix"),
    sw("files", "File view", "Show hidden files", "Show files and folders marked hidden.", Native::HiddenFiles, "dotfiles"),
    // ---- Dock ----
    run("dock", "Mirage", "Open dock settings", "Size, pinned apps and icons live in Mirage's own settings.", "mirage", "taskbar dock size pinned icons"),
];
