//! `sivix` — the Sivix OS companion on the Linux side.
//!
//! ```text
//! sivix switch windows   hand the machine back to Windows
//! sivix status           what the firmware and hibernation look like from here
//! sivix install-desktop  add the "Switch to Windows" launcher for this user
//! ```
//!
//! Switching is the mirror of what the Windows side does: point the firmware's one-off
//! `BootNext` at the Windows entry, then hibernate, so Windows comes back from
//! `hiberfil.sys` with everything still open. If hibernation isn't available, stop.
//! A clean shutdown of Linux and boot into Windows is a separate explicit action.

mod efi;
mod sleep_policy;

use std::process::{Command, Stdio};

/// Dropped into the user's applications, so the switch is in the app grid and can be given
/// a keyboard shortcut in GNOME's settings. A tray icon needs a shell extension on GNOME 46,
/// which is more to go wrong than it is worth; this is the dependency-free way in.
const DESKTOP: &str = "\
[Desktop Entry]
Type=Application
Name=Switch to Windows
Comment=Hibernate Linux and start Windows, with everything still open
Exec=sivix switch windows
Icon=computer
Terminal=false
Categories=System;
";

fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{program} wouldn't start: {e}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if out.status.success() {
        Ok(text)
    } else {
        Err(format!("{program} failed: {}", text.trim()))
    }
}

fn boot_state() -> Result<efi::Boot, String> {
    Ok(efi::parse(&run("efibootmgr", &["-v"])?))
}

/// Whether this system can actually hibernate: the kernel has to offer `disk`, and a
/// resume device has to be configured, or the machine comes back from nothing.
fn hibernation_ready() -> Result<(), String> {
    let states = std::fs::read_to_string("/sys/power/state")
        .map_err(|_| "the kernel doesn't expose its sleep states".to_string())?;
    if !states.split_whitespace().any(|s| s == "disk") {
        return Err("this kernel has no hibernate state".into());
    }
    let resume = std::fs::read_to_string("/sys/power/resume").unwrap_or_default();
    if resume.trim() == "0:0" || resume.trim().is_empty() {
        return Err("no resume device is set, so Linux would start from scratch".into());
    }
    let modes = std::fs::read_to_string("/sys/power/disk")
        .map_err(|_| "the kernel does not expose its hibernation modes".to_string())?;
    let config = run("systemd-analyze", &["cat-config", "systemd/sleep.conf"])?;
    sleep_policy::reboot_mode(&modes, &config)?;
    let mounts = run("findmnt", &["--raw", "--noheadings", "--output", "FSTYPE,OPTIONS,TARGET"])?;
    sleep_policy::shared_volumes_clear(&mounts)?;
    Ok(())
}

fn switch_to_windows_with(
    boot: &efi::Boot,
    ready: Result<(), String>,
    dry_run: bool,
    shutdown: bool,
    mut execute: impl FnMut(&str, &[&str]) -> Result<String, String>,
) -> Result<(), String> {
    let entry = boot
        .windows()
        .ok_or("there is no Windows entry in this PC's firmware")?;
    let next = format!("{entry:04X}");
    if !shutdown {
        ready.map_err(|why| format!("Linux cannot hibernate: {why}. Your session and boot order were left alone. Save your work before choosing the explicit shutdown option."))?;
    }
    // Reboot means cleanly shut Linux down and start Windows via BootNext;
    // poweroff would turn the machine off instead of starting Windows.
    let action = if shutdown { "reboot" } else { "hibernate" };
    if dry_run {
        println!("Would set BootNext to Boot{next}");
        println!("Would {action} Linux");
        return Ok(());
    }
    execute("efibootmgr", &["--bootnext", &next])?;
    println!("Windows will start next. Boot{next}.");
    if let Err(why) = execute("systemctl", &[action]) {
        // Don't leave an unintended one-time Windows boot after a refusal.
        let restored = match boot.next {
            Some(previous) => execute("efibootmgr", &["--bootnext", &format!("{previous:04X}")]),
            None => execute("efibootmgr", &["--delete-bootnext"]),
        };
        return match restored {
            Ok(_) => Err(format!("{why}; the previous BootNext was restored.")),
            Err(error) => Err(format!("{why}; could not restore BootNext: {error}. Check firmware before restarting.")),
        };
    }
    Ok(())
}

fn switch_to_windows(dry_run: bool, shutdown: bool) -> Result<(), String> {
    switch_to_windows_with(&boot_state()?, hibernation_ready(), dry_run, shutdown, run)
}

fn status() -> Result<(), String> {
    let boot = boot_state()?;
    println!("Firmware entries");
    for e in &boot.entries {
        println!(
            "  Boot{:04X}{} {:<28} {}{}",
            e.id,
            if e.active { "*" } else { " " },
            e.description,
            if e.is_windows() { "windows  " } else { "" },
            e.path
        );
    }
    println!(
        "  Boot order: {}",
        boot.order
            .iter()
            .map(|e| format!("Boot{e:04X}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    match boot.windows() {
        Some(e) => println!("  Switching back would use Boot{e:04X}"),
        None => println!("  No Windows entry found, so there is nothing to switch back to"),
    }
    println!(
        "\nHibernation: {}",
        match hibernation_ready() {
            Ok(()) => "ready".to_string(),
            Err(why) => format!("not ready — {why}"),
        }
    );
    Ok(())
}

fn install_desktop() -> Result<(), String> {
    let home = std::env::var("HOME").map_err(|_| "no home directory".to_string())?;
    let dir = format!("{home}/.local/share/applications");
    std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't make {dir}: {e}"))?;
    let path = format!("{dir}/sivix-switch-to-windows.desktop");
    std::fs::write(&path, DESKTOP).map_err(|e| format!("couldn't write {path}: {e}"))?;
    println!("Added {path}");
    println!("Give it a shortcut in Settings → Keyboard → Custom Shortcuts if you want one.");
    Ok(())
}

const USAGE: &str = "\
sivix — the Sivix OS companion

  sivix switch windows [--dry-run]   hibernate Linux and start Windows
  sivix switch windows --shutdown   shut down Linux and start Windows
  sivix status                       firmware entries and whether hibernation is ready
  sivix install-desktop              add the \"Switch to Windows\" launcher
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let dry_run = words.contains(&"--dry-run");
    let result = match words.as_slice() {
        ["switch", "windows", rest @ ..] if rest.iter().all(|arg| matches!(*arg, "--dry-run" | "--shutdown")) => {
            switch_to_windows(dry_run, rest.contains(&"--shutdown"))
        }
        ["status", ..] => status(),
        ["install-desktop", ..] => install_desktop(),
        _ => {
            print!("{USAGE}");
            return;
        }
    };
    if let Err(why) = result {
        eprintln!("sivix: {why}");
        // The desktop launcher has no console. Best-effort notification;
        // a missing notification service must never trigger another action.
        let _ = Command::new("notify-send").args(["Sivix OS", &why]).status();
        std::process::exit(1);
    }
}

#[cfg(test)]
mod switching_tests {
    use super::*;

    fn windows(previous: Option<u16>) -> efi::Boot {
        let mut boot = efi::parse("BootOrder: 0002,0001\nBoot0001* Windows Boot Manager\tFile(\\EFI\\Microsoft\\Boot\\bootmgfw.efi)\n");
        boot.next = previous;
        boot
    }

    #[test]
    fn hibernate_is_the_default() {
        let mut calls = Vec::new();
        switch_to_windows_with(&windows(None), Ok(()), false, false, |p, args| {
            calls.push(format!("{p} {}", args.join(" "))); Ok(String::new())
        }).unwrap();
        assert_eq!(calls, ["efibootmgr --bootnext 0001", "systemctl hibernate"]);
    }

    #[test]
    fn unavailable_hibernation_never_reboots_or_sets_firmware() {
        let result = switch_to_windows_with(&windows(None), Err("no swap".into()), false, false, |_, _| {
            panic!("must not execute commands")
        });
        assert!(result.is_err());
    }

    #[test]
    fn explicit_shutdown_is_a_clean_reboot_into_windows() {
        let mut calls = Vec::new();
        switch_to_windows_with(&windows(None), Err("no swap".into()), false, true, |p, args| {
            calls.push(format!("{p} {}", args.join(" "))); Ok(String::new())
        }).unwrap();
        assert_eq!(calls, ["efibootmgr --bootnext 0001", "systemctl reboot"]);
    }

    #[test]
    fn dry_run_never_writes_firmware() {
        switch_to_windows_with(&windows(None), Ok(()), true, false, |_, _| {
            panic!("must not execute commands")
        }).unwrap();
    }

    #[test]
    fn failure_restores_previous_bootnext() {
        let mut calls = Vec::new();
        let result = switch_to_windows_with(&windows(Some(7)), Ok(()), false, false, |p, args| {
            calls.push(format!("{p} {}", args.join(" ")));
            if p == "systemctl" { Err("refused".into()) } else { Ok(String::new()) }
        });
        assert!(result.is_err());
        assert_eq!(calls, ["efibootmgr --bootnext 0001", "systemctl hibernate", "efibootmgr --bootnext 0007"]);
    }

    #[test]
    fn failure_clears_new_bootnext_when_none_was_set() {
        let mut calls = Vec::new();
        let result = switch_to_windows_with(&windows(None), Ok(()), false, false, |p, args| {
            calls.push(format!("{p} {}", args.join(" ")));
            if p == "systemctl" { Err("refused".into()) } else { Ok(String::new()) }
        });
        assert!(result.is_err());
        assert_eq!(calls.last().unwrap(), "efibootmgr --delete-bootnext");
    }
}

