# Sivix OS architecture

*Working name "Sivix OS". Renaming it means changing `sivix_core::APP_NAME` and the `sivix-` crate prefixes.*

Sivix OS makes Windows 11 look and behave like a GNOME desktop. Its priorities, in order: smooth animation, a light footprint, a simple first-run setup, and debloating that can always be undone. This document covers the plan for every milestone and describes M1 as it is built.

---

## 1. Cargo workspace

```
sivix/
├── Cargo.toml                 workspace, shared deps, release profiles
├── crates/
│   ├── sivix-core/            no Windows deps → unit-tested anywhere
│   │   ├── config.rs          %APPDATA%\SivixOS\config.json (atomic saves, defaults)
│   │   ├── policy.rs          taskbar ownership + watchdog decisions (tested)
│   │   ├── mirage_import.rs   read Mirage's dock pins
│   │   ├── calendar.rs        month-grid arithmetic (tested)
│   │   ├── frame_stats.rs     frame-time ring buffer for the overlay (tested)
│   │   └── log.rs
│   ├── sivix-theme/           Adwaita palette, accents, metrics, motion (springs, tested)
│   ├── sivix-platform/        everything that talks to Windows (except drawing)
│   │   ├── mirage_sys.rs      ← Mirage src/platform/sys.rs (verbatim)
│   │   ├── mirage_shell.rs    ← Mirage src/platform/shell.rs (verbatim)
│   │   ├── mirage_system.rs   ← Mirage src/platform/system.rs (verbatim)
│   │   ├── taskbar.rs         hide/restore + AppBars on any monitor
│   │   ├── mirage.rs          detect / hash-check / launch / close Mirage
│   │   ├── monitors.rs, winevents.rs, quick.rs, locale.rs, hash.rs, process.rs
│   │   └── (M2) vdesk/        virtual-desktop trait + per-build backends
│   ├── sivix-compositor/      DirectComposition + Direct2D + DirectWrite retained renderer
│   ├── (M3) sivix-debloat/    presets, journal, undo — library used by setup, settings, uninstaller
│   └── (M4) sivix-egui-theme/ libadwaita look for egui (Settings, Setup, Files)
├── apps/
│   ├── sivix-shell/           always-on: watchdog + top bars + popovers + Dash (+ M2 overview)
│   ├── (M3) sivix-setup/      full-screen OOBE (egui, on demand)
│   ├── (M3) sivix-elevate/    tiny admin helper: restore point, HKLM policies, Appx, tasks
├── assets/fonts/              Adwaita Sans (OFL), shipped as a file, not embedded
├── dist/mirage.sha256         SHA-256 of the mirage.exe the installer ships (baked in at build)
├── apps/sivix-files           Sivix Files, the file manager (own exe; embedded in SivixOS.exe)
├── apps/sivix-settings        Sivix Settings (own exe; embedded in SivixOS.exe): Sivix-only pages (updates, shell, widgets, window effects, Files, dock), search, update banner
├── crates/sivix-settings-core Settings' catalog of pages and the search over it
├── crates/sivix-files-core    Files' pure logic: folder reading, sorting, selection, grid layout, text editing, dock-pin edit
└── docs/
```

Mirage's platform files are copied in unchanged, so fixes can move between the two projects. Code that only Sivix OS needs lives in sibling modules instead.

## 2. Process model

```
SivixOS.exe                 ← watchdog (≈1 MB, sleeps in WaitForSingleObject)
 └── SivixOS.exe --shell    ← the shell (one process, one UI thread)
      ├── UI thread             messages, input, DComp commits, frame loop
      ├── frame-clock thread    asleep unless something animates
      ├── services thread (MTA) audio/WLAN/radios/power/brightness; notification-driven
      ├── catalog thread (STA)  Start's app list, once at startup
      └── icon thread (STA)     icon extraction on demand

on demand:  SivixSettings.exe · SivixFiles.exe (both unpacked from SivixOS.exe) · setup (first run)
elevated:   sivix-elevate.exe (UAC prompt only for the debloat/restore-point steps)
optional:   mirage.exe --managed-by=sivix-os --skip-setup  (when Mirage is the taskbar)
```

The watchdog and the shell are the same binary, so there is one file to sign and ship. The watchdog runs the shell and waits for it to exit. It then applies `policy::on_shell_exit`:

| Shell exit | Taskbar | Restart? |
|---|---|---|
| clean quit (0) | Restore if Sivix OS owned it | no |
| restart request (75) | leave hidden | yes |
| already running (3) | nothing | no |
| crash / killed, Sivix OS owns the taskbar | **restore now** | yes, at most 3 times a minute |
| crash, Mirage owns it and is running | **leave alone** (Mirage's dock is still the taskbar) | yes |
| crash, Mirage owns it but is gone | `mirage.exe --restore-taskbar`, plus Sivix OS's restore if it had fallen back | yes |

Further protections:
- The original auto-hide state is written to config.json *before* the taskbar is touched.
- Every start checks for leftover state first.
- The panic hook restores the taskbar without taking any locks.
- `WM_ENDSESSION` puts the persistent auto-hide setting back.
- `SivixOS.exe --restore` puts everything back at any time.

**Memory budget (estimates, to be checked with the overlay):** shell 25–40 MB working set, mostly the D3D11/D2D device and DComp surfaces; watchdog under 1 MB after `EmptyWorkingSet`; Mirage, if chosen, adds its own footprint (see §8). That fits the < 60 MB target for the shell processes. With Mirage it fits only after the size cuts in §8.

## 3. Rendering choice

| Option | Idle cost | Frame pacing | Footprint | Verdict |
|---|---|---|---|---|
| **egui** (Mirage today) | Repaints the whole window on any change; a GL context and swap chain per window | Mirage had to turn vsync off because each window waiting for it in turn cost several intervals | 10–20 MB per surface plus the text stack (§8) | Keep for Settings/Setup/Files only |
| **wgpu** | Needs our own retained scene and damage tracking | Swap chain per window; mixed refresh rates are awkward | +2–4 MB binary, Vulkan/D3D12 init | Too much engine for a top bar |
| **Windows.UI.Composition** (WinRT visual layer) | Zero | Compositor-driven, built-in springs | Needs a DispatcherQueue and WinRT activation; text still needs D2D/DWrite | Good option for M2's blurred overview backdrop (`CreateHostBackdropBrush`) |
| **DirectComposition + Direct2D + DirectWrite** ✅ | **Zero**: nothing runs when nothing changes | DWM composites in step with each monitor's vblank; we wake once per compositor tick only while animating | `windows` crate only; no GL, no swap chains | **Chosen** for the shell |

How it works (`sivix-compositor`):
- Each surface is a `WS_EX_NOREDIRECTIONBITMAP` window whose only content is a DComp visual tree.
- A visual that shows something owns a small DComp surface. That surface is drawn once with D2D and redrawn only when its *content* changes: the clock text each minute, an icon set, a toggle's subtitle.
- Animations only write visual *properties*: offset, opacity, 2D transform, and the edges of a rectangle clip. A frame in motion is a handful of property writes plus one `Commit()`. DWM does the compositing on the GPU.
- **Frame pacing.** `FrameClock` blocks in `DCompositionWaitForCompositorClock` (Windows 11), or in `DwmFlush` on older builds, and posts one coalesced tick to the UI thread. It runs only while an animation is moving; otherwise it sleeps on an event. No sleep timers.
- **Per-monitor refresh.** DWM composes each display at its own rate. The compositor clock ticks at least as fast as the fastest display. Springs are integrated with their exact closed-form solution, so motion is correct on 60, 144 or 240 Hz and on mixed setups.
- **Curves.** `motion::Spring::smooth(ms)` is critically damped and settles in about `ms`, so it reads like an ease-out that can be retargeted. Retargeting keeps both position and velocity (tested: no jumps). `EaseOutCubic` handles fixed-length fades. GNOME durations: popovers 200 ms, Dash 250 ms, hover 140 ms, launch pulse 320 ms.
- **Text.** DirectWrite with Adwaita Sans loaded as a *private* font set from `fonts\AdwaitaSans-Regular.ttf` (a variable font with wght and opsz axes). No install and no admin rights are needed. If the file is missing, Sivix OS falls back to Adwaita Sans/Cantarell if installed, then Segoe UI Variable. Grayscale antialiasing, as in GNOME.
- **Icons.** Adwaita *symbolic* SVGs (37 files, 35 KB) are embedded as text and rendered by Direct2D's own SVG support (`ID2D1DeviceContext5::CreateSvgDocument`). They are recoloured per palette and cached. No resvg or tiny-skia is needed.
- **Device loss** (driver update or TDR) restarts the shell, which takes under 300 ms.

## 4. Windows APIs by feature

✅ documented · 🟡 semi-documented (widely relied on, stable for years) · 🔴 undocumented (isolated behind a module, trait or flag)

| Feature | API | Status |
|---|---|---|
| Hide/restore taskbar | `FindWindow(Shell_TrayWnd / Shell_SecondaryTrayWnd)`, `ShowWindow`, `SHAppBarMessage(ABM_SETSTATE)` | 🟡 hiding Explorer's window |
| Re-hide after Explorer restarts | `RegisterWindowMessage("TaskbarCreated")` | ✅ |
| Reserve top-bar space on every monitor | AppBar API (`ABM_NEW/QUERYPOS/SETPOS`), `ABN_FULLSCREENAPP` | ✅ |
| Rendering | D3D11, Direct2D 1.1, DirectComposition, DirectWrite font sets, D2D SVG | ✅ |
| Frame clock | `DCompositionWaitForCompositorClock` (Win11), `DwmFlush` fallback, `GetFrameStatistics` | ✅ |
| Disable DWM's window animations | `DWMWA_TRANSITIONS_FORCEDISABLED` | ✅ |
| Monitors, DPI, refresh | `EnumDisplayMonitors`, `GetDpiForMonitor`, `EnumDisplaySettingsW`, PerMonitorV2 manifest | ✅ |
| Window tracking (Dash, fullscreen, intellihide) | `SetWinEventHook` out-of-context; LOCATIONCHANGE scoped to the foreground process; `DWMWA_EXTENDED_FRAME_BOUNDS` | ✅ |
| Window → app matching | `SHGetPropertyStoreForWindow(PKEY_AppUserModel_ID)`, `QueryFullProcessImageNameW` | ✅ |
| Installed apps + icons | `shell:AppsFolder` enumeration, `IShellItemImageFactory` | ✅ |
| Launch apps | `ShellExecuteW`, `shell:AppsFolder\<AUMID>` | ✅ |
| Activate windows | `SetForegroundWindow` (+ Mirage's synthetic Alt-key workaround for the foreground lock) | 🟡 |
| Volume | `IAudioEndpointVolume` + `IAudioEndpointVolumeCallback` + `IMMNotificationClient` | ✅ |
| Brightness | DDC/CI `SetVCPFeature` (external monitors); WMI `WmiMonitorBrightnessMethods` (laptops). Mirage calls WMI through PowerShell; replacing that with native COM WMI is an M4 task | ✅ |
| Wi-Fi / Bluetooth on/off | `Windows.Devices.Radios` | ✅ |
| Wi-Fi network name/signal | WLAN API `WlanQueryInterface(current_connection)`. Since **24H2** the SSID needs the user's location permission; without it Sivix OS shows "Wi-Fi" | ✅ |
| Network changes | `NotifyIpInterfaceChange`, `GetAdaptersAddresses` | ✅ |
| Battery | `GetSystemPowerStatus` + `RegisterPowerSettingNotification` | ✅ |
| Power Mode | Classic plans `PowerSetActiveScheme` ✅; the Windows 11 overlay `Power{Get,Set}ActiveOverlayScheme` (what the Settings slider uses) | 🔴 behind `experimental.power_overlay_scheme` (on by default, falls back automatically) |
| Power-mode change notifications | `PowerRegisterForEffectivePowerModeNotifications` | ✅ |
| Dark Style | `HKCU\…\Themes\Personalize\{Apps,System}UsesLightTheme` + `WM_SETTINGCHANGE "ImmersiveColorSet"` | 🟡 |
| Accent colour | `UISettings.GetColorValue(Accent)` | ✅ |
| Night Light toggle | No API. Its state lives in an undocumented CloudStore registry blob | 🔴 M1 opens `ms-settings:nightlight` instead; a blob toggle is planned behind `experimental.night_light_registry_toggle` |
| Airplane mode | No public API for the system flag; Sivix OS turns every radio off/on | ✅ (approximation) |
| Notifications list | `UserNotificationListener` needs package identity and a capability | needs a sparse package (M4); M1 opens Win+N |
| Dark native menus | uxtheme ordinals 135/136 (from Mirage) | 🔴 harmless if missing |
| Mirage hash check | CNG `BCryptHash(BCRYPT_SHA256_ALG_HANDLE)`, file held open deny-write until launched | ✅ |
| (M2) Overview thumbnails | **Built with `PrintWindow(PW_RENDERFULLCONTENT)` on a worker thread**, not `DwmRegisterThumbnail`: DWM thumbnails draw onto the destination window's own surface and it is unclear how they order against a DirectComposition tree. The cost is a still picture taken at open, not a live one; hung windows are skipped | 🟡 unverified on Windows |
| (M2) Super-tap / hot corner | `SetWindowsHookEx(WH_KEYBOARD_LL)` (`kbhook.rs`) ✅; hot corner = the top bar's own mouse messages at (0,0) plus a 180 ms timer, no mouse hook ✅ | 🟡 unverified on Windows |
| (M2) Workspaces | Public `IVirtualDesktopManager` (move/query only) ✅ + `IVirtualDesktopManagerInternal` / `IApplicationViewCollection` for create/switch/list | 🔴 per-build GUIDs behind a `VirtualDesktops` trait, falling back to Win+Ctrl+←/→ |
| (M2) Tray overflow | Becoming a `Shell_TrayWnd` sink for `Shell_NotifyIcon` `WM_COPYDATA` (the ManagedShell/Cairo technique) and forwarding to Explorer | 🔴 isolated in `trayhost`, opt-out |
| (M3) Debloat | **Built:** `Checkpoint-Computer` (PowerShell) for the restore point, per-user and policy registry values, `sc.exe config`, `schtasks`, `Remove-AppxPackage` / `Remove-AppxProvisionedPackage`, one UAC prompt for a self-elevated `SivixOS.exe --debloat-apply-admin`; JSON journals and *Undo changes* | 🟡 unverified on Windows |
| (M4) Settings panels | WLAN API, Core Audio, `SetDisplayConfig`, power schemes, …; everything else deep-links `ms-settings:` | ✅ |
| (M5) Files | `IFileOperation`, `IContextMenu`/`IContextMenu3`, `IThumbnailCache`, `SHGetKnownFolderPath` | ✅ |

## 5. Taskbar ownership and Mirage

`policy.rs` is the single source of truth, and every rule below is unit-tested.

- **One owner.** With `taskbar.provider = "sivix"`, Sivix OS hides and restores both `Shell_TrayWnd` and every `Shell_SecondaryTrayWnd`. With `"mirage"`, Sivix OS never touches the taskbar, its Dash is off, and Mirage's dock acts as the Dash. The top bar stays either way.
- **Launching Mirage.** Sivix OS starts `%LOCALAPPDATA%\SivixOS\mirage\mirage.exe` only after its SHA-256 matches `dist/mirage.sha256`, which is baked in at build time. The file is held open deny-write from the hash check until `ShellExecuteW` returns. If Mirage is already running (its mutex is `Local\MirageDesktopShell`), Sivix OS doesn't start a second copy. If Mirage is missing or its hash doesn't match, the shell logs a friendly message and falls back to Sivix OS's own top bar and Dash *for that session*, without changing the saved choice.
- **Switching providers.** When the provider changes from Mirage to Sivix OS, Sivix OS first asks Mirage to close (`WM_CLOSE` to "Mirage Dock"; Mirage restores the taskbar as it exits), waits for its mutex to disappear, runs `mirage.exe --restore-taskbar`, and only then takes over.
- **Restore.** `--restore`, used by the uninstaller and Undo, does the same for both apps.
- **M3 Mirage patch.** Mirage itself needs `--managed-by=sivix-os --skip-setup --accent=#rrggbb --theme=auto|light|dark`. These flags skip its wizard, apply Sivix OS's look, and remove Mirage's own Run-key entry so Sivix OS handles autostart. Today's Mirage ignores unknown flags, so the current launch line is safe, but Mirage would still show its own setup.

## 6. What Windows can't do, and what Sivix OS does instead

| Wanted | Why not | Instead |
|---|---|---|
| Restyle other apps' title bars as libadwaita headerbars | The non-client area is drawn by each app or by DWM; changing it means injecting code into every process | Accent-coloured borders and rounded corners via `DWMWA_BORDER_COLOR` / `DWMWA_WINDOW_CORNER_PREFERENCE` (opt-in, M4); Sivix OS's own apps use real headerbars |
| Replace Explorer as the shell | Breaks Start/Store/notification plumbing | Explorer keeps running as the shell host; Sivix OS only hides its taskbar |
| Read other apps' notifications | `UserNotificationListener` needs package identity | M1: Win+N button. M4: sparse MSIX package for identity, then a real GNOME notification list |
| Toggle Night Light / Airplane flag | No API | Deep link / radios off (see §4) |
| Real blur behind the top bar and popovers | DComp can't sample what's behind a window | GNOME's bar is solid black anyway. M2 uses `CreateHostBackdropBrush` (WinRT Composition) for the overview's blurred wallpaper |
| Real blur behind desktop widgets | Same: no API to sample the wallpaper from a window's own surface | "Liquid glass" and "Light frosted" are translucent gradients with a highlight and bright edge, not blurred glass |
| A widget that sits *on* the desktop | There is no official desktop-widget host; the wallpaper window is owned by Explorer | A tool window placed just above `Progman` and put back there on each focus change and every second; Win+D can cover it until the next second |
| Super tap without side effects | Windows opens Start on Win key-up | M2's LL hook swallows a *lone* Win tap and lets every Win+key combination through |

## 7. Milestones

| | Contents | Exit criteria (tested on 2 monitors) |
|---|---|---|
| **M1** | Top bar on every monitor, calendar popover, Quick Settings, Dash from Mirage, watchdog, frame overlay | §9 checklist |
| **M2** | Activities Overview ✅ (snapshots, not live), Super tap ✅, hot corner ✅, App Grid ✅ (one scrolling grid, search; no pages or folders yet), workspaces ⏳, tray overflow ⏳, Dash moves into the overview ⏳ | No dropped frames over 50 overview toggles at 144 Hz; Win+key combinations unaffected |
| **M3** | OOBE (Welcome → Look → Layout → Taskbar/Mirage → Debloat → Privacy → Summary → Done), Mirage `--managed-by` patch, debloat engine with restore point, JSON journal and Undo, installer | Undo returns a fresh VM to a byte-identical registry diff for every preset |
| **M4** | Settings app (native panels and deep links, listed per panel), sparse package for notifications, native WMI brightness | Every panel either works natively or deep-links |
| **M5** | Files app | Copy/move/rename/delete all go through `IFileOperation` (undo, Recycle Bin, progress) |

## 8. Why mirage.exe is 16 MB, and the cuts

Measured on the attached `mirage.exe` (v0.1.5): `.text` 9.3 MB, `.rdata` 6.8 MB. The largest contributors, judging by crate paths left in the binary:

1. **egui 0.38's own text and raster stack**: harfrust (shaping), read-fonts + skrifa (font parsing), vello_cpu + vello_common + filtra kernels + fearless_simd (CPU rasterizer), plus epaint.
2. **A second vector stack**: resvg + usvg + tiny-skia + roxmltree + svgtypes + simplecss + kurbo, used only to rasterize icon SVGs.
3. **Five image codecs**: image + image-webp + zune-jpeg + png + fdeflate. WIC, built into Windows, decodes all of them.
4. **egui's `default_fonts`** (Ubuntu-Light, Hack, emoji fonts, about 1 MB) plus Poppins and 56 PNG glyph tiles.
5. **winit + glutin + glow** (windowing and OpenGL).
6. **Build settings**: `lto = "thin"` with 16 codegen units and `panic = unwind`.

Cuts for Mirage, in order of payoff:
1. `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `opt-level = "s"`.
2. Drop `default_fonts`; ship one font file next to the exe.
3. Replace `image` with WIC.
4. Replace resvg with D2D SVG, or pre-rasterize the glyph tiles at build time.
5. In the long run, move the dock onto `sivix-compositor`.

`sivix-shell` itself depends only on `windows`, `serde` and `serde_json`. Expect about 1–2 MB; CI prints the exact size for every build.

## 9. M1 test checklist (2 monitors)

1. Run `scripts\run-dev.ps1`. Both taskbars disappear and a black top bar appears on each monitor. Maximized windows start below it on both monitors.
2. **Idle check.** With the overlay open (Ctrl+Alt+Shift+F12), leave the desktop alone for a minute. The commit count stays flat apart from the per-minute clock, and CPU in Task Manager reads 0 %.
3. Open and close Quick Settings and the calendar on each monitor, repeatedly and fast, including reversing mid-animation. Nothing jumps, and the overlay's dropped count stays at 0 on a 144 Hz display.
4. Toggle Wi-Fi, Bluetooth, Dark Style (the whole UI restyles) and Power Mode. Drag the volume slider, then press the hardware volume keys: the slider and the top-bar icon follow. Scroll over the status area to change the volume.
5. Dash: open and close apps. Items slide in and out, the background width animates, dots appear, the label shows on hover. Maximize a window: the Dash slides away. Push the pointer to the bottom edge: it comes back.
6. Start a fullscreen game or video on one monitor: only that monitor's top bar hides. A browser or video player in F11 / fullscreen mode counts too, and so does a maximized window while Windows reports the user as busy (presentation or fullscreen mode). A normal maximized window keeps the bar. The log (`%LOCALAPPDATA%\SivixOS\sivix.log`) says "fullscreen app in front, hiding top bar" with the window's details when it decides to hide.
7. Kill only the shell, not the watchdog: `scripts\kill-shell.ps1`. The taskbar comes back immediately, and the watchdog restarts the shell, which hides it again. Do it three times in a minute: the watchdog gives up and leaves the Windows taskbar. (`taskkill /im SivixOS.exe` kills both processes, since they're the same exe; then the next start restores first and recovers.)
8. Restart Explorer (`taskkill /f /im explorer.exe & start explorer`): the taskbar is hidden again within a second.
9. Plug or unplug the second monitor and change its scale: the bars rebuild.
10. Set `"taskbar": {"provider": "mirage"}`, put mirage.exe in `%LOCALAPPDATA%\SivixOS\mirage\` and restart. Mirage starts once, Sivix OS's Dash is gone, and killing the Sivix OS shell doesn't bring the Windows taskbar back while Mirage runs. Corrupt mirage.exe by one byte: Sivix OS falls back to its own Dash and logs why.
11. `SivixOS.exe --restore`: everything is back to stock.

### Sivix Files

Nothing in Sivix Files has been run on Windows by its author; this is the first pass over it.

12. Start `SivixFiles.exe`: a dark window with a red-tinted *Home* in the sidebar, folders in colour, and a drive bar under Devices. Drag the header to move it; drag any edge to resize; double-click the header to maximize (it must stop at the taskbar). Min/max/close in the corner work; the window has a shadow and rounded corners.
13. Open Pictures: image thumbnails appear after a moment and the scroll stays smooth while they load. Open a folder of `.exe` files: real app icons appear.
14. Click, Ctrl-click and Shift-click select; arrows move; Enter opens; Backspace and Alt+← go back and up; the path bar shows clickable segments, Ctrl+L turns it into a text box.
15. F2 renames in place (the name without its extension is selected); Enter commits; a name with `?` is refused with a message. Ctrl+Shift+N makes a folder and starts renaming it.
16. Delete sends to the Recycle Bin (Trash in the sidebar shows it). Ctrl+C in Files then Ctrl+V in Explorer copies, and the other way round; Ctrl+X then paste moves.
17. Type letters in a folder: a search box opens and filters. Escape closes it. Right-click on an item and on empty space shows the menus; Properties opens the Windows dialog.
18. Open the list view (header button): rows with Modified, Size and Type. Resize narrower than about 900 px: the Type column hides.
19. Move the window to a monitor with a different scale: the layout re-scales without blur.
20. Dock: delete `%LOCALAPPDATA%\SivixOS\files-pinned`, restart Sivix OS: Mirage's dock shows *Files* where *File Explorer* was, and `%APPDATA%\Mirage\config.json.before-sivixos` exists. Clicking the dock icon opens Files; a second click focuses the same window.

21b. Files looks: Settings → Sivix Files → *Look: Windows style*, then click into an open Files window. It becomes a tab strip, address bar, command bar and details list; the buttons grey out with no selection, *Sort* and *View* open menus, clicking a column heading sorts by it and clicking it again reverses. *Look: Glass* gives a floating sidebar, translucent tiles and a dock with New, Sort, View and More. *Look: Classic* returns to the original. In all three: drag the empty header to move the window, search, rename in place, resize, toggle grid and list.

21a. Refresh: the circular-arrow button beside Up reloads the folder (create a file in Explorer, press it: the file appears) and re-reads drive free space. Sort by Size, descending, switch to the list view, turn on hidden files, resize the window, close Files and reopen it: all of it comes back. Deleting `%APPDATA%\SivixFiles\settings.txt` restores the defaults.

### Desktop widgets

Nothing in the widgets has been run on Windows by its author.

28. Setup, *Widgets* step: four sample desktops move through like a carousel, one look every 3 seconds, with the look's name and four dots underneath. *Add widgets* shows a 2 by 2 picker (the card you click gets a red ring and tick); *Not now* (or Skip) goes on without. The Back button on the picker returns to the carousel. The summary page lists your choice. The whole of setup is red-black with red buttons; the style cards and previews still use the accent you picked.
29. After setup with widgets on: clock and weather at the top left, calendar and This PC at the top right, under every window and clear of the dock. Open any window over them: it covers them. Click the desktop, then look again: the widgets are still visible (they are put back above the wallpaper on each focus change and every second).
30. Clicking empty desktop between and around the widgets works as normal (icons select, the desktop menu opens). Right next to a widget (within about 8 px) clicks are swallowed by it.
31. Weather shows *Add your city* until you click it (or use Settings → Widgets → Weather: find my city). The confirmation names ipapi.co. Afterwards the card shows your city, temperature, conditions, high and low and the next five hours. Turning Wi-Fi off keeps the last reading.
32. Play something in Spotify or a browser: the media card shows the title and artist within about two seconds; the play/pause, previous and next buttons act like the keyboard's media keys.
33. Settings → Desktop widgets: *Turn widgets off*, the four *Look* entries, and the *Show or hide* entries each restart the shell and the change shows.
34. Change the scale or plug a monitor: the widgets are rebuilt for the main monitor.

### Sivix Settings

Nothing in Sivix Settings has been run on Windows by its author; this is the first pass over it.

21. Start `SivixSettings.exe`: a dark window, your name with a red avatar, a search box, an update banner and six category cards (Updates, Sivix OS, Desktop widgets, Windows & motion, Sivix Files, Dock). Drag the header, resize, maximise: same behaviour as Files.
22. The banner says *Checking GitHub…* and then *You have 0.2.0, the latest version.*, *No release has been published on GitHub yet.* or *Version X is ready to install*. With no network it says it couldn't reach GitHub. *Check for updates* re-checks.
23. Publish a release (by the repo owner) tagged higher than the installed version with a `SivixOS.zip` asset: the banner offers *Update*. One click: Settings closes, the desktop restarts, and `sivix.log` has `update: applying…` then `update: installed file replaced`. Afterwards Settings → banner shows the new version. Put the exe in a protected folder to see the "couldn't be put in place" message.
24. *Sivix OS → More → Windows Settings* opens Windows' own Settings. Nothing else in Settings is a Windows page.
25. Type `jelly`, `glass`, `github`: results appear with the category in grey; Down/Up/Enter opens one; Ctrl+K focuses the box.
26. *Sivix OS → Welcome tour* reopens setup; *Sivix Files → Show file extensions* and *Show hidden files* change Explorer and Sivix Files.
27. Dock: delete `%LOCALAPPDATA%\SivixOS\settings-pinned`, restart Sivix OS: the dock shows *Settings* (Sivix) where Windows Settings was.

35. Widgets: hold left click on a widget and drag; it follows the pointer, stays on screen and below the top bar, and is where you left it after restarting Sivix OS. A plain click still opens its app. The clock's "PM" is not cut off.
36. Windows key: the overview opens with the search pill sliding in, a red ring with one ripple, and a blinking caret; typing starts searching at once. Clicking the pill keeps the overview open; clicking empty backdrop still closes it.
37. Quick Settings: Power Mode cycles Power Saver / Balanced / Performance and Dark Style switches Windows' theme. If either fails, the tile snaps back and sivix.log says why.
38. Setup has a "How should Files look?" page after the widgets page, with three cards (Classic, Windows style, Glass) and *Not now*. The summary's *Look* row names the choice. Whatever is picked is `files_look` in `config.json`, and Settings → Sivix Files lists the same three looks.

## Drag animations
`apps/sivix-shell/src/dragfx.rs`: EVENT_SYSTEM_MOVESIZESTART/END hooks (winevents.rs) start and end a 16 ms timer (`TIMER_DRAGFX`). One click-through overlay (WS_EX_LAYERED|TRANSPARENT, set at creation) is window-sized (the dragged window plus a margin) and moves with it each tick; it draws glow/ghost/outline/ring layers around `DWMWA_EXTENDED_FRAME_BOUNDS` of the dragged window. Foreign windows' pixels cannot be bent, so Jelly is a spring-lagged outline. Choice: `Config.drag_fx`, read from disk at each drag so Settings applies at once. Unverified on real Windows.

## Updater
`crates/sivix-core/src/update.rs` (pure, tested): parses `GET /repos/ISivixI/sivix-os/releases/latest`, compares versions numerically, picks the `SivixOS.zip` asset (only from `github.com/ISivixI/sivix-os/releases/download/`) and its `sha256:` digest. `apps/sivix-settings/src/updater.rs`: worker threads run `curl.exe` (check, download) and `tar.exe` (extract `SivixOS.exe`), verify the digest and an `MZ`/size check, post `WM_UPDATE`. Install = run the new exe as `SivixOS.exe --apply-update <installed path>` (`apps/sivix-shell/src/main.rs`): it asks the shell to quit, waits for the watchdog mutex to clear, copies itself to `<installed>.new`, renames the old file to `.old`, renames `.new` into place and starts it; the next start deletes `.old` and `%LOCALAPPDATA%\SivixOS\update`. Read-only towards GitHub. Unverified on real Windows.

Settings scope: `crates/sivix-settings-core/src/catalog.rs` lists only Sivix OS pages; the registry/API switch tables in `switches.rs` remain for future native pages but no page uses them.
