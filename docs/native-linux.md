# Native Linux for Sivix OS

Linux installed on its own partition, with one-click switching between Windows and Linux
using hibernation, so each side resumes exactly where it was left. Not a VM and not WSL:
whichever OS is awake has the whole machine.

This is the Sivix OS version of the standalone "Shift" app idea. Nothing new is branded or
shipped separately — it becomes a feature of Sivix OS, built out of the parts the project
already has.

## What changes from the original idea

| Original | In Sivix OS |
| --- | --- |
| A new app called "Shift" | A feature of Sivix OS. No second brand, no second installer. |
| `shift-core` | `crates/sivix-dualboot` — catalog, checks, plans, boot-entry logic, journal. Pure data, tested on any OS. |
| `shift-windows` GUI | The shell and Settings that already exist: the setup wizard, the top-bar **Linux** menu, and a **Linux** page in Sivix Settings. |
| `shift-linux` daemon + tray | `apps/sivix-linux-agent` → `sivixd` (daemon) and `sivix` (CLI). Built for `x86_64-unknown-linux-gnu`, shipped as a payload inside `SivixOS.exe` and dropped onto the Linux partition during post-install, the way `mirage.exe` is already bundled and hash-checked. |
| "Match Mirage's UI stack" | Already true: `sivix-compositor` + `sivix-theme` are Mirage's stack. Reuse `Popover`, `ui::child`, `Fade`, the red Sivix theme, Adwaita Sans. |
| Its own `.exe` installer | The existing `SivixOS.zip` release and updater. |
| Admin via a manifest | The pattern already in `sivix-debloat::exec`: re-run `SivixOS.exe --<verb>-admin …` with the `runas` verb, hidden, and journal everything it did so Undo can put it back. |
| `%ProgramData%\Shift\logs` | `%ProgramData%\SivixOS\dualboot\` for the elevated helper (it runs as SYSTEM-ish and must log where the user's profile isn't loaded), plus the existing `%LOCALAPPDATA%\SivixOS\sivix.log` for everything the shell itself does. "Copy logs" collects both. |
| "Shift" boot entry | UEFI entry named **Linux (Sivix OS)**. |

## What happens to the WSL2 Linux that exists today

It stays, for now, as a second mode. `Config.linux_wsl: bool` chooses (off by default, so native is the normal one):

* **Linux in a window (WSL2)** — what ships today. Instant, no reboot, no partition. GNOME
  over xrdp, or Linux apps as plain windows.
* **Linux on its own partition (native)** — this document. Full hardware, needs a reboot
  and disk space.

Reason for keeping both until the native path works end to end: the native one can't even
be demonstrated on a machine until a distro is actually installed on a partition, and
removing the working path first would leave Linux broken in between. Once native is proven
on real hardware, the WSL2 code can go in one commit — it is already isolated in
`linux.rs`, `linuxmenu.rs` and `linux-setup.ps1`.

## Target system

* Windows 11, UEFI only. Legacy BIOS or an MBR disk is a hard refusal, with an explanation.
* GPT disk.
* NVIDIA RTX 5070 — hibernation on Linux must preserve video memory.
* Secure Boot may be on. BitLocker may be on.

## How switching works

### Windows → Linux

1. The user clicks **Switch to Linux** in the top-bar Linux menu (or the tray item, or a
   hotkey set in Settings → Advanced).
2. Pre-flight: hibernation enabled, a Linux boot entry exists, BitLocker state known.
   Anything missing stops here with a plain-language reason, not a crash.
3. If BitLocker protects the system drive, suspend protectors for exactly one reboot
   (`manage-bde -protectors -disable C: -RebootCount 1`) so changing the boot target
   doesn't trip recovery.
4. Set the UEFI `BootNext` variable to the Linux entry —
   `SetFirmwareEnvironmentVariableExW` with `SeSystemEnvironmentPrivilege` held, from the
   elevated helper.
5. Hibernate Windows (`SetSuspendState(TRUE, …)`), after making sure hibernation is on
   (`powercfg /h on`).
6. The machine boots straight into Linux with no boot menu. If Linux was hibernated it
   resumes.

### Linux → Windows

Handled by `sivixd` on the Linux side, reached from a tray item, a GNOME keybinding, or
`sivix switch windows`:

1. `efibootmgr --bootnext <windows entry>`.
2. `systemctl hibernate`. Windows resumes from `hiberfil.sys` with everything still open.
3. If hibernation isn't configured or fails, fall back to a normal reboot and say so
   rather than pretending it resumed.

### The rule that must never break

While one OS is hibernated its filesystem is frozen mid-write. So the other side mounts it
**read-only, always**. Linux mounts the Windows NTFS partition read-only with no option
anywhere to change that; the shared exFAT partition is the only read/write meeting point.

## Install flow

1. **Distro catalog** — Ubuntu, Fedora, Debian, Arch, Linux Mint, Pop!_OS, openSUSE,
   Bazzite, each with icon, one-line description, download size and a sensible minimum
   partition size. Plus **Custom ISO** for anything else.
2. **Download** — Windows' own `curl.exe`, the way `sivix-settings::updater` already does
   it, with `-C -` for resume. Progress comes from the growing file. The SHA-256 is
   checked against the distro's own published checksum before the ISO is used; a mismatch
   deletes the file and stops.
3. **Disk plan** — one screen showing the drive, current free space, a slider for how much
   Linux gets, and a second slider for a shared exFAT partition. Nothing is written until
   the user confirms, on a screen that lists every change in words, that they have a
   backup.
4. **Shrink Windows** — the Windows Storage Management API only (`MSFT_Partition`
   `GetSupportedSize` and `Resize`, driven through the storage cmdlets that are that API's
   own front end), never a third-party resizer. The requested size is clamped to what
   `GetSupportedSize` reports.
5. **Install**
   * Curated distros install hands-free with each one's own unattended method: Ubuntu
     autoinstall, Fedora kickstart, Debian preseed, Arch `archinstall` config, and so on.
     Sivix writes a small FAT32 boot partition holding the installer and the answer file,
     points `BootNext` at it, and reboots.
   * A custom ISO uses the same boot partition but runs the distro's normal installer,
     with on-screen notes about which partition to choose.
6. **First boot on the Linux side**, run automatically:
   * swap file at least as big as RAM, `resume=` and `resume_offset=` kernel parameters,
     and the initramfs resume hook;
   * NVIDIA proprietary driver, `NVreg_PreserveVideoMemoryAllocations=1`, and the
     `nvidia-suspend` / `nvidia-hibernate` / `nvidia-resume` services enabled;
   * `sivixd` plus its tray item installed and enabled;
   * the shared exFAT partition mounted read/write;
   * the Windows partition mounted read-only;
   * a UEFI entry named "Linux (Sivix OS)", through shim so Secure Boot stays on.
7. The installer partition is deleted once the install succeeded.

## Where it appears in the UI

* **Setup wizard** — the existing "How much Linux do you want?" page gains a fourth card,
  *Linux on its own partition*, next to the three WSL2 ones. Picking it hands over to the
  disk-plan screens instead of the WSL2 install.
* **Top-bar Linux menu** (`linuxmenu.rs`) — in native mode the rows become **Switch to
  Linux** (with the "this hibernates Windows" note) and **Restart into Linux** for when
  hibernation isn't available. The green/grey dot shows whether Linux is installed and
  bootable rather than whether a VM is running.
* **Sivix Settings → Linux** — the Manage screen: each installed distro with name, icon,
  size and status, and the actions *Switch to it*, *Set as default boot* and *Remove*
  (deletes the partition, removes the UEFI entry, offers the space back to Windows). An
  **Advanced** section holds dry-run mode, the hotkey, the boot-entry viewer and
  *Copy logs*.

## Safety rules

These are non-negotiable and belong in tests, not just in review:

* Pre-flight before any disk change: UEFI and GPT, free space, a healthy Windows partition
  (`chkdsk` scan, read-only), AC power on a laptop, BitLocker state, Fast Startup state.
* Before any switch: confirm hibernation actually works on both sides. If it doesn't, say
  so and offer a plain restart instead of silently doing something else.
* **Dry run** (Settings → Advanced) logs every disk and firmware action without running
  any of them. This is the default while the feature is unfinished.
* Every destructive step is confirmed on a screen that spells out exactly what will change.
* Undo: if an install fails part way, the boot order is restored and Windows is left
  bootable, from the journal — the same shape as `sivix-debloat`'s undo.
* Nothing touches Tyler's real drives without him saying so for that specific action.
  First proving ground is a Hyper-V Gen 2 VM with Secure Boot on.

## Build order

1. `sivix-dualboot` crate: distro catalog, pre-flight checks, plans and EFI load-option
   parsing — all data, all unit-tested, no machine touched. **(step 1)**
2. Read-only viewer: pre-flight results and the real boot entries, shown in Settings →
   Linux → Advanced. Nothing writable yet. **(step 2)**
3. `BootNext` + hibernate switching, usable on a machine that already dual-boots. **(step 3)**
4. `sivix-linux-agent`: `sivixd`, tray item, `sivix switch windows`. **(step 4)**
5. Partition shrink and the shared exFAT partition, dry-run first. **(step 5)**
6. Automated install: Ubuntu, then the rest, then Custom ISO. **(step 6)**
7. Manage and Remove. **(step 7)**

## Things worth deciding early

* **Hibernation and Secure Boot together.** Some distros refuse to hibernate while Secure
  Boot is on with lockdown enabled, because hibernation can be used to load unsigned code.
  Ubuntu is one of them. This may force either a signed-kernel path or leaving hibernation
  off on the Linux side for some distros, in which case "resumes where you left it" only
  holds for Windows. This is the biggest open risk in the whole plan and gets tested at
  step 3, before any of the install work.
* **Fast Startup.** It must be off for a shared disk to be safe, but turning it off makes
  Windows boot slower. Switching uses real hibernation rather than Fast Startup's hybrid
  shutdown, so off is right, and the pre-flight says so.
* **Storage cmdlets vs raw WMI.** The storage cmdlets are `MSFT_Partition`'s own front
  end, so they satisfy "Storage Management API only" while being a tenth of the code of
  driving WMI through COM. Every command is logged verbatim and runs through the dry-run
  gate.

## Where it stands (20 Dec 2026)

Built and unit-tested, nothing run against real hardware yet:

* `crates/sivix-dualboot` — catalog, checks, boot-entry parsing, plans, journal (34 tests),
  plus `probe` (reads the machine: firmware type, boot entries, hibernation, Fast Startup,
  Secure Boot, BitLocker, disk layout and shrink headroom) and `apply` (carries a plan out,
  with dry-run, the elevated helper, and undo from the journal).
* `apps/sivix-linux-agent` — the `sivix` command: `switch windows`, `status`,
  `install-desktop` (6 tests). A tray icon needs a GNOME shell extension, so the launcher
  goes in the app grid instead and can be given a keyboard shortcut; that is the one
  deliberate deviation from the original plan so far.
* `space` — the arithmetic of making room and the rules around it: Windows keeps 20 GB
  above the floor it reports, a shared partition under 8 GB is refused, and the sizes
  can't be made to overflow. `disk` carries the partition changes out through the storage
  cmdlets, and refuses to remove the Windows, system, reserved or recovery partitions.
* `iso` and `fetch` — turning "Ubuntu" into an exact file: walking a mirror's directory
  listing to the newest release, matching the image by pattern, reading the published
  SHA-256 (both the plain and the BSD form), and downloading with `curl -C -` so a part
  file resumes. A file whose hash doesn't match is deleted rather than kept, because a
  resumed download would only extend it. GitHub-release sources only accept an asset
  hosted on github.com.
* `answers` — the unattended answer file for each distro (autoinstall, kickstart, preseed,
  archinstall, AutoYaST), built from one set of settings. The rules are tested rather than
  reviewed: every file names the target partition and no other disk, sets up a swap file
  bigger than RAM with `resume=`, mounts Windows read-only and never writes a password
  down. The account is the one step left to the distro's own installer, because every
  format wants a hashed password and the only ways to produce one here would be to ship
  the same default on every machine or to write a password hash from scratch.
* `region` — Windows' language, keyboard and time zone turned into the names Linux uses,
  with an unknown time zone falling back to UTC rather than being guessed at.
* `stage` and `install` — the install itself: the image is mounted with Windows' own
  `Mount-DiskImage` and copied onto a FAT32 partition of its own with the answer file beside
  it, a firmware entry is built by hand (an `EFI_LOAD_OPTION` with the partition's GPT id
  and the loader's path, round-tripped through the parser in the tests) and pointed at with
  `BootNext`, and the PC restarts into it. An image holding a file over 4 GB is refused up
  front, because FAT32 can't take it and a copy that fails half way is worse than a clear
  message.
* Commands on the Windows side, all of which honour `Config.dualboot_dry_run`, on by
  default: `--dualboot-check`, `--dualboot-switch [--for-real]`,
  `--dualboot-make-room <Linux GB> [shared GB] [--for-real]`, `--dualboot-iso <distro>
  [--download]`, `--dualboot-answers <distro>`,
  `--dualboot-install <distro> <Linux GB> [shared GB] [--for-real]`, `--dualboot-undo`, and the
  elevated `--dualboot-apply-admin` / `--dualboot-make-room-admin`.

A dry run is not a no-op: it checks each step against the real disk and stops at the first
one that wouldn't work, so the whole path can be proved on a machine without changing it.
A disk change needs both `--for-real` and the dry-run setting turned off, so neither on its
own can repartition anything.

The elevated helper never trusts a plan it was handed for disk work: it is given the two
sizes and measures the disk and builds the plan itself.

The elevated half of an install is given the distro, the two sizes and the image's path,
nothing else: it measures the disk, builds the plan itself, and hashes the image again
before it uses it, so a path handed across the prompt can't be swapped for another file.

The UI is in: **Sivix Settings → Linux** has *Check what this PC can do*, *Switch to
Linux*, an install entry for Ubuntu, Fedora and Linux Mint, a choice between the Linux on
its own partition and the Linux inside Windows, and an Advanced group with practice mode,
Undo and the logs. Every entry that can change the PC asks first, and the confirmation says
in as many words whether practice mode is on. The top bar's Linux menu follows
`Config.linux_wsl` being off: in native mode its rows are *Switch to Linux* (hibernates Windows)
and *Restart into Linux*, with the dot lit when the last check found a Linux entry in the
firmware — the shell can't read the firmware itself, so that is what it goes by.

Not built yet: bundling the Linux agent into `SivixOS.exe` and running it on first boot, the
Manage screen, and a size slider (the install entries use each distro's recommended size).
Nothing has been run against real hardware, and `dualboot_dry_run` in `config.json` is on,
so `--for-real` alone changes nothing.

### Setup page and the top bar (20 Dec, later)

The setup wizard's Linux page now offers **Windows only**, **Ubuntu** and **Linux Mint** as
Linux on its own partition, drawn as a Windows screen and a Linux screen with the switch
between them. Setup changes nothing on the drive: it records the choice
(`Config.linux_distro`), and when Sivix OS starts it shows what the install would change and
asks once (`--dualboot-offer`); the answer clears the request either way. The Linux inside
Windows is no longer offered in setup, and stays reachable from Settings → Linux → *Linux
inside Windows* or `--linux-setup`; finishing that install sets `linux_wsl`, so people who
already use it keep it.

The top bar's Linux menu now defaults to the native menu. It was following a flag that
nothing ever set, so it stayed on the old Pause/Start one; the flag is now `linux_wsl`, off
unless the WSL install has been done or chosen. In native mode nothing starts WSL at sign-in.
