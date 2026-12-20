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
//! `hiberfil.sys` with everything still open. If hibernation isn't available the fallback
//! is a plain restart, and it says so rather than pretending.

mod efi;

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
    Ok(())
}

fn switch_to_windows(dry_run: bool) -> Result<(), String> {
    let boot = boot_state()?;
    let entry = boot
        .windows()
        .ok_or("there is no Windows entry in this PC's firmware")?;
    let next = format!("{entry:04X}");
    let ready = hibernation_ready();
    if dry_run {
        println!("Would set BootNext to Boot{next}");
        println!(
            "Would {}",
            match &ready {
                Ok(()) => "hibernate Linux".to_string(),
                Err(why) => format!("restart instead, because {why}"),
            }
        );
        return Ok(());
    }
    run("efibootmgr", &["--bootnext", &next])?;
    println!("Windows will start next. Boot{next}.");
    match ready {
        Ok(()) => {
            run("systemctl", &["hibernate"])?;
            Ok(())
        }
        Err(why) => {
            println!("Hibernating isn't possible here ({why}), so this is a restart: your open apps will close.");
            run("systemctl", &["reboot"]).map(drop)
        }
    }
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

  sivix switch windows [--dry-run]   hand the machine back to Windows
  sivix status                       firmware entries and whether hibernation is ready
  sivix install-desktop              add the \"Switch to Windows\" launcher
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let dry_run = words.contains(&"--dry-run");
    let result = match words.as_slice() {
        ["switch", "windows", ..] => switch_to_windows(dry_run),
        ["status", ..] => status(),
        ["install-desktop", ..] => install_desktop(),
        _ => {
            print!("{USAGE}");
            return;
        }
    };
    if let Err(why) = result {
        eprintln!("sivix: {why}");
        std::process::exit(1);
    }
}
