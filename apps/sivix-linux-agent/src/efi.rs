//! Reading `efibootmgr`'s output.
//!
//! The Linux side has no equivalent of Windows' firmware API worth binding to, so this
//! shells out and parses. The parsing is the part worth testing, so it lives on its own.

/// One line of `efibootmgr -v`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: u16,
    /// Whether the entry is marked active (`*`).
    pub active: bool,
    pub description: String,
    /// The rest of the line: the device path as efibootmgr prints it.
    pub path: String,
}

impl Entry {
    pub fn is_windows(&self) -> bool {
        // efibootmgr 17 prints `/File(\EFI\...)`; newer releases can print `/\EFI\...`.
        let path = self.path.to_ascii_lowercase();
        path.contains(r"file(\efi\microsoft\boot\bootmgfw.efi)")
            || path.contains(r"/\efi\microsoft\boot\bootmgfw.efi")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Boot {
    pub entries: Vec<Entry>,
    pub order: Vec<u16>,
    pub next: Option<u16>,
    pub current: Option<u16>,
}

impl Boot {
    /// The entry a switch back to Windows should point at: the first active Windows entry
    /// in boot order, else any active one.
    pub fn windows(&self) -> Option<u16> {
        self.windows_on_esp(None)
    }

    // For a Sivix-managed install require the exact recorded EFI partition.
    pub fn windows_on_esp(&self, esp: Option<&str>) -> Option<u16> {
        let ok = |e: &&Entry| e.active && e.is_windows() && esp.is_none_or(|guid| {
            e.path.to_ascii_lowercase().contains(&format!(",gpt,{},", guid.to_ascii_lowercase()))
        });
        self.order
            .iter()
            .find(|id| self.entries.iter().any(|e| e.id == **id && ok(&e)))
            .copied()
            .or_else(|| self.entries.iter().find(ok).map(|e| e.id))
    }
}

fn id(text: &str) -> Option<u16> {
    u16::from_str_radix(text.trim(), 16).ok()
}

/// Parses `efibootmgr -v`. Unknown lines are ignored rather than fatal, because firmware
/// adds things nobody has seen before.
pub fn parse(text: &str) -> Boot {
    let mut boot = Boot::default();
    for line in text.lines() {
        let line = line.trim_end();
        if let Some(rest) = line.strip_prefix("BootOrder:") {
            boot.order = rest.split(',').filter_map(id).collect();
            continue;
        }
        if let Some(rest) = line.strip_prefix("BootNext:") {
            boot.next = id(rest);
            continue;
        }
        if let Some(rest) = line.strip_prefix("BootCurrent:") {
            boot.current = id(rest);
            continue;
        }
        // "Boot0001* Windows Boot Manager   HD(1,GPT,...)/File(\EFI\...)"
        let Some(rest) = line.strip_prefix("Boot") else {
            continue;
        };
        if rest.len() < 5 {
            continue;
        }
        let (hex, tail) = rest.split_at(4);
        let Some(id) = id(hex) else { continue };
        let active = tail.starts_with('*');
        let tail = tail.trim_start_matches('*').trim_start();
        // efibootmgr separates the description from the device path with a tab, and
        // otherwise with a run of spaces.
        let (description, path) = match tail.find('\t').or_else(|| tail.find("  ")) {
            Some(at) => (tail[..at].trim(), tail[at..].trim()),
            None => (tail, ""),
        };
        boot.entries.push(Entry {
            id,
            active,
            description: description.to_string(),
            path: path.to_string(),
        });
    }
    boot
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL: &str = "\
BootCurrent: 0002
Timeout: 1 seconds
BootOrder: 0002,0001,2001
Boot0001* Windows Boot Manager\tHD(1,GPT,ab-cd,0x800,0x32000)/File(\\EFI\\Microsoft\\Boot\\bootmgfw.efi)
Boot0002* ubuntu\tHD(1,GPT,ab-cd,0x800,0x32000)/File(\\EFI\\ubuntu\\shimx64.efi)
Boot2001  EFI USB Device\tRC
";

    #[test]
    fn reads_a_real_listing() {
        let b = parse(REAL);
        assert_eq!(b.current, Some(2));
        assert_eq!(b.order, vec![2, 1, 0x2001]);
        assert_eq!(b.next, None);
        assert_eq!(b.entries.len(), 3);
        assert_eq!(b.entries[0].description, "Windows Boot Manager");
        assert!(b.entries[0].is_windows());
        assert!(!b.entries[1].is_windows());
        // The USB entry has no star, so it isn't active.
        assert!(!b.entries[2].active);
    }

    #[test]
    fn finds_windows_even_when_the_description_is_odd() {
        let text = "BootOrder: 0003\nBoot0003* UEFI OS\tHD(1,GPT,x,0,0)/File(\\EFI\\Microsoft\\Boot\\bootmgfw.efi)\n";
        assert_eq!(parse(text).windows(), Some(3));
    }

    #[test]
    fn boot_order_decides_between_two_windows_entries() {
        let text = "\
BootOrder: 0005,0004
Boot0004* Windows Boot Manager\tFile(\\EFI\\Microsoft\\Boot\\bootmgfw.efi)
Boot0005* Windows Boot Manager\tFile(\\EFI\\Microsoft\\Boot\\bootmgfw.efi)
";
        assert_eq!(parse(text).windows(), Some(5));
    }

    #[test]
    fn newer_efibootmgr_paths_are_recognised() {
        let text = "BootOrder: 0001\nBoot0001* Windows Boot Manager\tHD(1,GPT,ab-cd,1,2)/\\EFI\\Microsoft\\Boot\\bootmgfw.efi";
        assert_eq!(parse(text).windows_on_esp(Some("ab-cd")), Some(1));
    }

    #[test]
    fn description_only_or_wrong_efi_partition_is_not_offered() {
        let text = "BootOrder: 0001,0002,0003\nBoot0001* Windows Boot Manager\tHD(1,GPT,ab-cd,1,2)/File(\\EFI\\other.efi)\nBoot0002* Windows Boot Manager\tHD(1,GPT,old,1,2)/File(\\EFI\\Microsoft\\Boot\\bootmgfw.efi)\nBoot0003* Windows Boot Manager\tHD(1,GPT,ab-cd,1,2)/File(\\EFI\\Microsoft\\Boot\\bootmgfw.efi)";
        assert_eq!(parse(text).windows_on_esp(Some("ab-cd")), Some(3));
        assert_eq!(parse(text).windows_on_esp(Some("missing")), None);
    }

    #[test]
    fn an_inactive_windows_entry_is_not_offered() {
        let text = "BootOrder: 0004\nBoot0004  Windows Boot Manager\tFile(\\EFI\\Microsoft\\Boot\\bootmgfw.efi)\n";
        assert_eq!(parse(text).windows(), None);
    }

    #[test]
    fn nonsense_is_ignored_rather_than_fatal() {
        let b = parse("hello\nBoot\nBootOrder:\nBootZZZZ* x\n");
        assert!(b.entries.is_empty() && b.order.is_empty());
    }

    #[test]
    fn a_pending_one_off_choice_is_reported() {
        assert_eq!(parse("BootNext: 0001\n").next, Some(1));
    }
}

