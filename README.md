# Sivix OS

*(working name)* — a GNOME desktop for Windows 11, in Rust: top bar on every monitor, Quick Settings, calendar, Dash, an Activities overview with an App Grid, optional desktop widgets in four looks, a GNOME Settings look-alike, a Nautilus-style file manager and an optional speed-and-cleanup step.

The first time it runs, an animated setup introduces Sivix OS and asks for style, accent colour and wallpaper, then starts your Mirage dock (bundled inside the exe) as the taskbar. Nothing changes until you press **Start Sivix OS**. Run it again any time from Quick Settings → Power → *Run Setup Again…* or with `SivixOS.exe --setup`.

**Status: milestone M1 + setup + Files + Settings + Speed and cleanup + Activities** — top bar, Quick Settings, calendar popover, Dash, crash-safe watchdog, frame-time overlay, the **Activities overview**, **Sivix Files**, a colour-coded file manager that takes File Explorer's place in the dock, and **Sivix Settings**, which takes Windows Settings' place. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the plan, the API list and the M1 test checklist.

## Top bar

One on every monitor. It gets out of the way on a monitor where an app is full screen or maximized, and stays away while you use another monitor. Over a maximized app, rest the pointer against the top edge for a moment to bring it back; over a game or a video it stays hidden. To keep it over maximized apps, set `layout.hide_for_maximized` to `false` in `%APPDATA%\SivixOS\config.json` and restart Sivix OS.

## Sivix Files

A separate app (`apps/sivix-files` → `SivixFiles.exe`, about 1 MB) that ships inside `SivixOS.exe` and is unpacked to `%LOCALAPPDATA%\SivixOS\SivixFiles.exe`. It is a separate exe so that Mirage can pin it like any app and show a running-dot for it, and so a problem in the file manager can never take the shell down.

- Grid and list views; folders are colour-coded by name (Documents blue, Downloads green, Music orange, Pictures purple, Projects red, …); image, video and app thumbnails load in the background.
- Sidebar: Recent, Starred, Home, the known folders, Trash, and your drives with a free-space bar.
- Select with click, Ctrl and Shift; arrows, Enter, Backspace, Alt+←/→/↑, F2 rename (in place), Delete (to the Recycle Bin), Ctrl+C/X/V (shared with Explorer's clipboard), Ctrl+L path box, Ctrl+F or just start typing to search, Ctrl+Shift+N new folder, Ctrl+H hidden files, F5.
- **Remembers your choices** (`%APPDATA%\SivixFiles\settings.txt`): sort key and direction, grid or list, hidden files, and the window's size and maximized state. A **Refresh** button sits next to the path bar (F5 too).
- Right-click menus, sort by name, modified, size or type, a Properties dialog from Windows, mouse back/forward buttons.
- Only one window: opening it again (from the dock, or `SivixFiles.exe C:\some\folder`) brings the open one forward.
- **Three looks, one app.** *Classic* (the default), *Windows style* (a tab strip, address bar, command bar with New, cut, copy, paste, rename and delete, a nav pane and a details list with sortable column headings) and *Glass* (a floating frosted sidebar, translucent tiles and a floating dock). Setup asks which one on its "How should Files look?" page; Settings → Sivix Files changes it any time, and an open Files window switches the next time it is activated. The choice is `files_look` in `%APPDATA%\SivixOS\config.json`. Glass draws its own gradient backdrop rather than using the system blur.
- **Dock:** the first time Sivix OS starts after setup it swaps Mirage's *File Explorer* favourite for *Files*, once, while Mirage is briefly stopped (the original is saved as `config.json.before-sivixos`). If you pin File Explorer again later it is left alone.

Not included yet: drag and drop, tabs, rubber-band selection, zip handling, tags. It does not watch folders live; it refreshes when you switch back to the window, after your own changes, and on F5.

## Sivix Settings

A separate app (`apps/sivix-settings` → `SivixSettings.exe`, about 1 MB) that ships inside `SivixOS.exe` and is unpacked to `%LOCALAPPDATA%\SivixOS\SivixSettings.exe`, like Files. The catalog and search live in `crates/sivix-settings-core` (no Windows calls, unit-tested).

- **Only Sivix OS and its parts.** Six categories: *Updates*, *Sivix OS* (welcome tour, speed and cleanup, restore the Windows taskbar), *Desktop widgets*, *Windows & motion* (the four drag animations), *Sivix Files* (the three looks, file extensions, hidden files) and *Dock (Mirage)*. Windows' own settings are no longer duplicated here; one row, *Sivix OS → More → Windows Settings*, opens them.
- **Home:** your name, a search box, an update banner and a card for each category.
- **Updates:** the banner and the *Updates* page check the latest release of `ISivixI/sivix-os` on GitHub when Settings opens. When a newer version exists the banner says so and its button reads *Update*. One click downloads `SivixOS.zip`, checks its SHA-256 against the checksum GitHub lists for the file, unpacks `SivixOS.exe`, stops the running Sivix OS, replaces the installed `SivixOS.exe` with it and starts it again; the new copy unpacks its own Files, Settings and Mirage. It only ever *reads* from GitHub (the API's "latest release" and that release's download) and uses Windows' own `curl.exe` and `tar.exe`. Releases must be tagged with a higher version than the installed one (the version is the workspace `version` in `Cargo.toml`, currently 0.3.2) and carry an asset named `SivixOS.zip`.
- **Search:** just start typing, or Ctrl+K. Every word must match a title, description, keyword or category; title matches rank first; Up/Down/Enter open a result. Esc or Alt+← goes back.
- Only one window: `SivixSettings.exe updates` (a category id) or `SivixSettings.exe search:glass` brings the open one forward on that page.
- **Dock:** the first time Sivix OS starts it swaps Mirage's *Settings* favourite for Sivix Settings (or adds it after Files if Windows Settings isn't pinned), in the same one-off edit as Files.

Not included: general Windows settings (display, network, accounts, privacy and so on); use Windows Settings for those.

## Speed and cleanup

A step in the setup (**Speed**, between Taskbar and Summary): *Light*, *Balanced* (default) or *Maximum*, or skip. Each card has **What does this change?**, a drawer listing every app, privacy setting, speed tweak and service in that preset, and **Compare all three** shows them side by side. Nothing changes until **Start Sivix OS**.

- The code is `crates/sivix-debloat` (catalog, plan and journal, unit-tested on any host) plus a Windows-only executor. Apps are removed per package for you and, from the elevated half, from the image for new accounts. Settings are per-user registry values, services are set to Manual or Disabled, tasks are disabled.
- **One UAC prompt.** The admin half runs as `SivixOS.exe --debloat-apply-admin <preset> <ssd>`. It rebuilds the plan from its own catalog (it never reads a plan file) and only touches catalog items.
- **Always left alone:** Windows Update, Defender, the Microsoft Store, Photos, Calculator, Notepad, Edge itself, and all your drivers.
- **Undo:** Settings → Sivix OS → *Undo changes* (or `SivixOS.exe --debloat-undo`) puts back every registry value, service and task from the journals (`%APPDATA%\SivixOS\debloat-user.json` and `%ProgramData%\SivixOS\debloat-admin.json`). **Removed apps and cleared temp files cannot be undone here**; apps can be reinstalled from the Store.
- A **restore point** is made first if System Protection is on. If it is off, the report says so and Sivix OS does not switch it on for you.
- OneDrive is only uninstalled if your Documents, Desktop and Downloads are not inside it. SysMain and Search indexing are only changed on SSDs.

## Activities and App Grid

Open it with a **tap of the Windows key**, the **Activities** button in the top bar, or by **pushing the pointer into the top-left corner** (after a short pause). Win+E, Win+D and every other Win combination work as before.

- **Windows:** every open window as a card with a snapshot of its contents (taken when the overview opens, so it is a still picture, not live; minimised windows show their icon). Click a card to switch to it, the × on its corner to close it. Esc or a click on the empty background leaves.
- **App Grid:** the round button at the bottom (or Tab) shows every installed app. Just type to search; Enter starts the first match. Up/Down/PgUp/PgDn or the wheel scroll.
- It appears on the primary monitor, under the top bar.
- The Windows-key tap is a low-level keyboard hook that only posts a message; to switch it or the hot corner off, set `layout.overview` or `layout.hot_corner` to `false` in `%APPDATA%\SivixOS\config.json` and restart Sivix OS. With it off, the Windows key opens Start as usual.

Not included yet: workspaces, live thumbnails, dragging windows between monitors.

## Screenshots

![Setup, the Widgets step](docs/images/setup-widgets.png)

*Setup's Widgets step on Windows 11, from an early build: the four looks as a carousel. In this build the side previews overlapped the front one; they now sit beside it.*

More screenshots are welcome in `docs/images/`.

## Desktop widgets

Hold the left mouse button on a widget and drag to move it. Positions are remembered; Settings → Desktop widgets → "Reset widget positions" puts them back.

Optional, off unless you pick them in setup (a *Widgets* step after Speed) or in Settings → Desktop widgets. Six widgets sit on the wallpaper of your main monitor, under every window: **clock**, **weather**, **now playing**, **calendar**, **This PC** (CPU, memory, disk C:) and a **note**. Choose one of four looks: **Liquid glass**, **Solid**, **Light frosted** or **Minimal**.

- Clicking: the clock opens Windows Clock, This PC opens Task Manager, the note opens `%APPDATA%\SivixOS\note.txt` in Notepad (the first four lines show), the media buttons press your keyboard's media keys, a click on the weather refreshes it.
- **Weather** needs the internet and a city. Settings → Widgets → *Weather: find my city* (or a click on the weather card) asks first, then looks your city up from your IP address with ipapi.co, which sees your IP address. After that the forecast comes from Open-Meteo every 20 minutes. Both requests go through the `curl.exe` that ships with Windows 11. Fahrenheit or Celsius follows your region (`widgets.fahrenheit` in `config.json` overrides it, `widgets.city` sets the city by hand).
- **Now playing** reads the Windows media session (Spotify, browsers, the Media app, …).
- **Liquid glass** and **Light frosted** are *translucent*, not truly blurred: Windows gives a desktop window no way to blur the wallpaper behind it, so the cards are drawn with see-through gradients, a highlight and a bright edge instead.
- Switch things from Settings, or with `SivixOS.exe --widgets on|off|glass|solid|light|minimal|toggle-clock|toggle-weather|toggle-media|toggle-calendar|toggle-system|toggle-note`.
- Widgets are placed in two columns (clock, weather and media on the left; calendar, PC and note on the right) and any that would not fit are left out. They can't be dragged yet.

## Build and run (Windows 11)

```powershell
# Rust from https://rustup.rs with the default MSVC toolchain
cargo test --workspace              # pure logic: policy, springs, calendar, config
.\scripts\run-dev.ps1               # release build, stage fonts (and Mirage), start with the watchdog
```

**From Linux** (how the prebuilt exe was made): MinGW-w64 + the Rust std source.

```bash
sudo apt install mingw-w64            # linker config is in .cargo/config.toml
rustup component add rust-src         # or: rustup target add x86_64-pc-windows-gnu (then drop -Zbuild-std)
# Files and Settings first: SivixOS.exe embeds dist/SivixFiles.exe and dist/SivixSettings.exe
for app in sivix-files sivix-settings; do
  RUSTC_BOOTSTRAP=1 cargo build --release -Zbuild-std=std,panic_abort \
      --target x86_64-pc-windows-gnu -p $app
done
cp target/x86_64-pc-windows-gnu/release/SivixFiles.exe target/x86_64-pc-windows-gnu/release/SivixSettings.exe dist/
RUSTC_BOOTSTRAP=1 cargo build --release -Zbuild-std=std,panic_abort \
    --target x86_64-pc-windows-gnu -p sivix-shell
```

Always pass `--target`: without it cargo builds for Linux and fails on the Windows APIs.

`run-dev.ps1 -Mirage C:\path\to\mirage.exe` also stages Mirage. Sivix OS always launches it: Mirage is the only taskbar.

| Command | What it does |
|---|---|
| `SivixOS.exe` | Starts the watchdog, which runs and supervises the shell |
| `SivixOS.exe --no-watchdog` | The shell alone, for debugging |
| `SivixOS.exe --quit` | Quit cleanly (taskbar restored) |
| `SivixOS.exe --restore` | Put everything back: taskbar, Mirage, work area |
| `SivixOS.exe --debloat-undo` | Undo the speed-and-cleanup changes (asks first) |
| **Windows key (tap)** | Activities overview |
| **Ctrl+Alt+Shift+F12** | Frame-time / memory overlay |
| Quick Settings → ⏻ → *Quit Sivix OS* | Quit from the UI |

Log: `%LOCALAPPDATA%\SivixOS\sivix.log`.

## Credits

- Platform code from [Mirage](https://github.com/ISivixI/mirage) (MIT).
- Adwaita symbolic icons: adwaita-icon-theme, CC-BY-SA 3.0 / LGPL-3.0 (`crates/sivix-compositor/src/icons/COPYING*`).
- Adwaita Sans: SIL Open Font License (`assets/fonts/AdwaitaSans-LICENSE.txt`).
- GNOME is a trademark of the GNOME Foundation. Sivix OS is not affiliated with the GNOME project.

- **Window drag animations.** Pick one in setup (or Settings, under Windows): Lift and glow, Ghost trail, Jelly wobble, Pulse and underglow, or none. A click-through overlay draws around the dragged window, so it works on every app.
