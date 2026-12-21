# Sivix native Linux: validation checkpoint

The final feature is native dual boot, not WSL or a production virtual machine.
The selected OS owns the CPU, GPU, RAM, and devices. The other OS is on disk in
a hibernated state. A disposable Gen 2 VM is only the first test environment.

## Current changes (development only)

- The desktop switch stops visibly if practice mode is on rather than giving
  an apparently successful UAC prompt.
- Setup no longer describes a completed simulation as Linux being installed.
- Installer preparation validates the ISO's EFI loader, file sizes, and
  capacity before a partition resize. Selected drive letters and sizes are
  validated on both sides of the elevation boundary.
- Root and staging partitions are identified by newly observed GPT GUIDs
  inside the released region, not by proximity, generic names, or drive order.
- Firmware-entry creation uses the selected disk and does not replace the
  permanent boot order. Switch failure attempts to restore the prior target.
- The Linux agent defaults to hibernation. If it is unavailable, the switch
  stops before BootNext is set. A deliberate --shutdown action performs a
  clean Linux restart into Windows; it does not preserve the Linux session.
- Linux now checks the kernel's reboot hibernation mode, effective systemd
  sleep configuration, and potentially shared writable NTFS/FAT/exFAT mounts
  before setting BootNext. The dedicated sleep policy is not installed yet.
- The existing Fedora and Bazzite automatic-install routes are blocked from
  real partition changes until supported, validated installers are in place.

## Hyper-V Fedora installer lab (explicit test-only artifact)

The standard test artifact keeps the real installer blocked. The separate
`sivix-hyperv-fedora-install-lab` artifact is built with the `native-vm-lab`
feature. It exits before setup on a physical PC, and defaults practice mode
off only after recognizing a UEFI Hyper-V guest named `SIVIX-LAB` (the Windows
computer name, not merely the host VM label). The elevated helper rechecks
the guest and recognized virtual disk models before writing any partitions.

Use a fresh Gen 2 VM, Windows installed on a dynamically expanding VHDX
with ample capacity (for example 200 GB or more), network access, and a
checkpoint. Attach **only disposable VHDX files** to the VM, never a drive
passed through from the host. A guest's disk model is defense in depth, not
proof of the host-side attachment type. For Secure Boot, test the supported
Microsoft UEFI CA template as appropriate for Linux. Do not change firmware
or security settings on the physical PC for this test.

Keep `sivix-agent` (the static Linux companion) in the same folder as the lab
`SivixOS.exe`. Setup refuses to touch a partition without it. Fedora's first
boot installs it with two app-grid launchers, a swap file sized to RAM and the
reboot hibernation mode. None of this has run on a real guest yet.

Run the lab executable in the guest, pick Fedora, choose the virtual drive
and partition sizes, and review the Fedora installer's summary before
proceeding. The Fedora network installer still requires an Internet connection.
This is an unvalidated installer candidate, not a finished release; if the
installer fails or makes an unexpected change, restore the guest checkpoint.
Bazzite and hibernation switching are not validated by booting the Fedora
installer.

## Physical-PC build (`native-real` feature)

The owner chose on 2026-12-21 to try real hardware without VM acceptance. This
build installs Fedora to drive F: only, keeps Secure Boot on, sets up no
hibernation for Fedora (kernel lockdown forbids it), keeps Windows first in the
boot order and checks Windows' EFI partition for 30 MB free before resizing.
It is unvalidated. Other builds keep the gates described above and below.

## Real-install preflight

- Real installation is rejected explicitly before downloads or disk operations until the selected distro passes VM acceptance. Turning practice mode off does not bypass that gate.
- The elevated candidate installer measures the selected volume, not the C: partition by default, checks measured partition bounds and headroom, and runs a read-only NTFS CHKDSK (no repair flags) against the selected volume. Unavailable shrink information is reported as unknown, not zero GB.

## Required implementation before release

1. Fedora: a Fedora Everything network-install candidate now generates a
   GUID-bound Kickstart and dedicated GRUB configuration. Verify the Workstation package
   selection, correct loader boot arguments, GPT target matching, EFI handling,
   and Linux account creation inside the guest.
   See Anaconda's documented live-image limitation:
   https://anaconda-installer.readthedocs.io/en/latest/user-guide/troubleshooting/common-bugs.html
2. Bazzite: choose a supported image deployment and exact partition scheme,
   including Btrfs, boot and EFI requirements. Its existing ImageDeploy entry
   does not supply an unattended installation configuration. The documented
   Fedora Silverblue-to-Bazzite GNOME rebase is another native installation
   candidate, but requires a separately verified dependency, signed image,
   compatible GPU variant, and Secure Boot key enrollment path.
   https://docs.bazzite.gg/General/Installation_Guide/manual_partitioning/
   https://docs.bazzite.gg/General/Installation_Guide/alternate-install-guide/
3. Integrate the companion on Linux, including controlled privileges for
   BootNext, install verification, and the GNOME top-bar menu. Proposed action
   design: **Switch to Windows** (preserves Linux), **Shut down Linux and switch
   to Windows** (confirm closing programs). Obtain design approval separately.
4. Verify hibernation and resume with swap, Secure Boot/kernel lockdown, and GPU
   drivers. Windows S4 normally powers down; firmware/wake support is necessary
   for automatic power-on. The Linux reboot hibernation mode must be tested
   before making the no-power-button promise. BootNext alone is not proof of a
   seamless switch or of an installed OS.
   https://learn.microsoft.com/windows/win32/power/system-power-states
   For a disposable Linux test guest only, a sleep.conf.d drop-in can use
   `[Sleep]`, an empty `HibernateMode=` reset, and `HibernateMode=reboot`.
   This is system-wide, so the eventual installer must isolate the setting
   to switching or explicitly account for its effect on ordinary hibernation.
   https://www.freedesktop.org/software/systemd/man/latest/systemd-sleep.conf.html
5. Unmount/flush any read-write shared volumes before either OS hibernates;
   do not permit the other side to write a filesystem frozen by hibernation.
   Verify safe cleanup and rollback for failed/partial installs.

## Acceptance tests

Use a Gen 2 test VM with only disposable virtual disks; never pass a physical
host disk through. Start with a Windows snapshot and test using separate VM
copies for each distro and target-drive arrangement.

- Verify practice mode downloads and verifies the ISO without requiring a real disk-health check or elevation. It must not change any partitions or firmware.
- Verify incorrect checksums, oversized images, invalid sizes, and target
  identity mismatches fail before unsafe operations.
- Install Fedora from setup on the Windows virtual drive, and on a second
  virtual drive. Check original partitions, user files and boot defaults.
- Repeat for Bazzite with its actual supported installer.
- Verify Windows -> Linux -> Windows twice. Open apps and unsaved test state
  remain present on the resumed sides; verify the default action is hibernate.
- Verify explicit Linux shutdown closes its session, asks first, and starts
  Windows; no hibernation failure silently turns into a reboot.
- Verify both directions with Secure Boot and relevant firmware settings.
- Test real hardware only after VM acceptance and separate approval. Do not
  turn off practice mode for a production build until then.

## Build

The source-checkpoint is not a release executable. The Windows build needs
the correct locked crate versions and the original bundled Mirage executable
as documented in dist/README.md. Development CI now builds the current shell
and companion packages; the test artifact does not bundle Mirage.
The isolated Linux companion logic and partition safety tests can be built
without any external dependencies:

    rustc --edition 2021 --test apps/sivix-linux-agent/src/main.rs -o agent-tests
    rustc --edition 2021 --test crates/sivix-dualboot/src/install_safety.rs -o safety-tests

Run only the resulting test harnesses (not the actual boot helper) on the host.

### First-boot guard
An ISO download and existing firmware descriptions are not installation evidence. Fedora writes a receipt only on its first boot, after checking the exact root and EFI partition GUIDs; Windows then validates the receipt, staging and root partitions, and exact active Fedora shim. The real switch is lab-only, independently of the practice setting; BootNext is read back before power changes. This guard does not establish that a particular firmware resumes cross-OS hibernation successfully. The disposable VM must validate the full sequence before a physical-PC build is enabled.

## Wi-Fi across a hibernate switch

Seen on an Intel AX210 (Killer AX1675x): after Windows hibernated, Fedora listed no Wi-Fi
adapter. Disabling the adapter in Device Manager before switching fixed it. The switch now
does this itself (not persistently, so a restart always brings it back). To check on
hardware: switch to Linux, confirm Wi-Fi, switch back, and confirm Windows reconnects.

## Powering back on after hibernating

Hibernation switches the PC off. The switch arms a wake timer (60 seconds, or the number in
`wake-seconds.txt` in the local data folder) so that the firmware clock starts it again.
On the first PC tried, a 20 second alarm did not bring it back. To check on hardware: the PC must start Fedora with no key
press. If it stays off, the delay is too short for that PC or its firmware ignores the alarm.
