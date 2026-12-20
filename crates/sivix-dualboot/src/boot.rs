//! UEFI boot variables, as data.
//!
//! Windows hands these over as raw bytes (`Boot0001`, `BootOrder`, `BootNext`), so the
//! parsing lives here where it can be tested on any machine. The shapes come from the UEFI
//! specification: an `EFI_LOAD_OPTION` is
//!
//! ```text
//! u32  attributes
//! u16  file path list length
//! u16* description, null terminated
//! ..   device path nodes, `file path list length` bytes of them
//! ..   optional data, whatever is left
//! ```

use serde::{Deserialize, Serialize};

/// `LOAD_OPTION_ACTIVE` — the entry is one the firmware will boot.
pub const ACTIVE: u32 = 0x0000_0001;
/// `LOAD_OPTION_HIDDEN`.
pub const HIDDEN: u32 = 0x0000_0008;

/// Which operating system an entry appears to start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Os {
    Windows,
    /// A Linux boot loader (shim, GRUB, systemd-boot, a distro's own stub).
    Linux,
    /// The temporary entry Sivix creates to run a distro's installer.
    SivixInstaller,
    Other,
}

/// The `HD()` device path node: which partition the loader sits on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardDrive {
    pub partition: u32,
    pub start_lba: u64,
    pub size_lba: u64,
    /// GPT partition GUID, upper-case with dashes, when the signature is a GPT one.
    pub guid: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadOption {
    pub attributes: u32,
    /// The name the firmware's own boot menu shows.
    pub description: String,
    /// The loader's path on the EFI system partition, e.g. `\EFI\ubuntu\shimx64.efi`.
    pub loader: Option<String>,
    pub drive: Option<HardDrive>,
    pub optional_data: Vec<u8>,
}

impl LoadOption {
    pub fn active(&self) -> bool {
        self.attributes & ACTIVE != 0 && self.attributes & HIDDEN == 0
    }

    /// What this entry looks like it boots. Judged by the loader's path first, because a
    /// description is whatever whoever created the entry felt like typing.
    pub fn os(&self) -> Os {
        let loader = self.loader.as_deref().unwrap_or("").to_ascii_lowercase();
        let desc = self.description.to_ascii_lowercase();
        if loader.contains("bootmgfw.efi") || desc.contains("windows boot manager") {
            return Os::Windows;
        }
        if desc.contains("sivix installer") {
            return Os::SivixInstaller;
        }
        const LINUX_LOADERS: [&str; 6] = [
            "shimx64.efi",
            "grubx64.efi",
            "systemd-bootx64.efi",
            "vmlinuz",
            "\\efi\\ubuntu\\",
            "\\efi\\fedora\\",
        ];
        if LINUX_LOADERS.iter().any(|l| loader.contains(l)) {
            return Os::Linux;
        }
        const LINUX_WORDS: [&str; 8] = [
            "linux", "ubuntu", "fedora", "debian", "arch", "mint", "pop!_os", "opensuse",
        ];
        if LINUX_WORDS.iter().any(|w| desc.contains(w)) {
            return Os::Linux;
        }
        Os::Other
    }
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]))
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], i: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?))
}

/// Reads a null-terminated UTF-16LE string, and where it ends.
fn utf16z(b: &[u8], from: usize) -> Option<(String, usize)> {
    let mut units = Vec::new();
    let mut i = from;
    loop {
        let u = u16_at(b, i)?;
        i += 2;
        if u == 0 {
            break;
        }
        units.push(u);
    }
    Some((String::from_utf16_lossy(&units), i))
}

/// A GPT partition GUID is stored as a mixed-endian GUID, the same as everywhere else in
/// Windows: first three fields little-endian, last two as written.
fn guid(b: &[u8]) -> Option<String> {
    let d1 = u32_at(b, 0)?;
    let d2 = u16_at(b, 4)?;
    let d3 = u16_at(b, 6)?;
    let rest = b.get(8..16)?;
    let tail: String = rest.iter().map(|x| format!("{x:02X}")).collect();
    Some(format!(
        "{d1:08X}-{d2:04X}-{d3:04X}-{}-{}",
        &tail[..4],
        &tail[4..]
    ))
}

/// Walks the device path nodes, picking out the parts Sivix cares about.
fn device_path(b: &[u8]) -> (Option<String>, Option<HardDrive>) {
    let (mut loader, mut drive) = (None, None);
    let mut i = 0usize;
    while i + 4 <= b.len() {
        let (kind, sub) = (b[i], b[i + 1]);
        let len = match u16_at(b, i + 2) {
            Some(l) if l as usize >= 4 => l as usize,
            // A zero or truncated length would loop forever.
            _ => break,
        };
        let Some(data) = b.get(i + 4..i + len) else {
            break;
        };
        // 0x7F = end of the whole device path.
        if kind == 0x7F {
            break;
        }
        match (kind, sub) {
            // Media / File Path: the loader, as UTF-16 (not always null terminated).
            (0x04, 0x04) => {
                let units: Vec<u16> = data
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|u| *u != 0)
                    .collect();
                loader = Some(String::from_utf16_lossy(&units));
            }
            // Media / Hard Drive.
            (0x04, 0x01) => {
                let sig_type = data.get(37).copied().unwrap_or(0);
                drive = Some(HardDrive {
                    partition: u32_at(data, 0).unwrap_or(0),
                    start_lba: u64_at(data, 4).unwrap_or(0),
                    size_lba: u64_at(data, 12).unwrap_or(0),
                    // 0x02 = GPT; 0x01 would be an MBR signature, which Sivix refuses anyway.
                    guid: (sig_type == 0x02)
                        .then(|| data.get(20..36).and_then(guid))
                        .flatten(),
                });
            }
            _ => {}
        }
        i += len;
    }
    (loader, drive)
}

/// Reads one `Boot####` variable. Returns `None` for bytes that aren't a load option.
pub fn parse(b: &[u8]) -> Option<LoadOption> {
    let attributes = u32_at(b, 0)?;
    let path_len = u16_at(b, 4)? as usize;
    let (description, after) = utf16z(b, 6)?;
    let path = b.get(after..after + path_len)?;
    let (loader, drive) = device_path(path);
    Some(LoadOption {
        attributes,
        description,
        loader,
        drive,
        optional_data: b.get(after + path_len..).unwrap_or(&[]).to_vec(),
    })
}

/// `BootOrder` / any other `u16` list variable.
pub fn parse_order(b: &[u8]) -> Vec<u16> {
    b.chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect()
}

pub fn encode_order(order: &[u16]) -> Vec<u8> {
    order.iter().flat_map(|e| e.to_le_bytes()).collect()
}

/// `Boot0003` for 3 — the name Windows wants when reading or writing the variable.
pub fn var_name(id: u16) -> String {
    format!("Boot{id:04X}")
}

/// The id in a `Boot####` name, if that is what this is.
pub fn id_of(name: &str) -> Option<u16> {
    let hex = name.strip_prefix("Boot")?;
    (hex.len() == 4).then(|| u16::from_str_radix(hex, 16).ok())?
}

/// A GUID written back the way firmware stores it: first three fields little-endian.
fn guid_bytes(text: &str) -> Option<[u8; 16]> {
    let hex: String = text.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for i in 0..16 {
        out[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    // d1 (4 bytes), d2 (2) and d3 (2) are stored little-endian; the last 8 as written.
    out[0..4].reverse();
    out[4..6].reverse();
    out[6..8].reverse();
    Some(out)
}

/// Builds the bytes of a new `Boot####` entry: an active option pointing at `loader` on
/// the partition `drive` describes.
///
/// Round-tripped by [`parse`] in the tests, which is the check that matters — the firmware
/// either understands these bytes or the entry doesn't boot.
pub fn encode(description: &str, loader: &str, drive: &HardDrive) -> Option<Vec<u8>> {
    let mut path = Vec::new();

    // Media / Hard Drive node, 42 bytes.
    let mut hd = vec![0x04u8, 0x01, 42, 0];
    hd.extend(drive.partition.to_le_bytes());
    hd.extend(drive.start_lba.to_le_bytes());
    hd.extend(drive.size_lba.to_le_bytes());
    hd.extend(guid_bytes(drive.guid.as_deref()?)?);
    hd.push(0x00); // MBR type: unused for GPT
    hd.push(0x02); // signature type: GPT
    path.extend(hd);

    // Media / File Path node.
    let file: Vec<u8> = loader
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let mut node = vec![0x04u8, 0x04];
    node.extend(u16::try_from(file.len() + 4).ok()?.to_le_bytes());
    node.extend(file);
    path.extend(node);

    // End of the device path.
    path.extend([0x7F, 0xFF, 0x04, 0x00]);

    let mut out = Vec::new();
    out.extend(ACTIVE.to_le_bytes());
    out.extend(u16::try_from(path.len()).ok()?.to_le_bytes());
    out.extend(
        description
            .encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(|u| u.to_le_bytes()),
    );
    out.extend(path);
    Some(out)
}

/// One entry as the firmware holds it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: u16,
    pub option: LoadOption,
}

impl Entry {
    pub fn name(&self) -> String {
        var_name(self.id)
    }
}

/// The entry a switch should point `BootNext` at: the first active one for that OS, in
/// boot order, falling back to any active one.
pub fn pick(entries: &[Entry], order: &[u16], os: Os) -> Option<u16> {
    let matches = |e: &&Entry| e.option.active() && e.option.os() == os;
    order
        .iter()
        .find(|id| entries.iter().any(|e| e.id == **id && matches(&e)))
        .copied()
        .or_else(|| entries.iter().find(matches).map(|e| e.id))
}

/// The lowest `Boot####` id nothing is using, for a new entry.
pub fn free_id(entries: &[Entry]) -> Option<u16> {
    (0u16..=0xFFFF).find(|id| !entries.iter().any(|e| e.id == *id))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds the bytes of a load option the way firmware would.
    fn option_bytes(attrs: u32, desc: &str, loader: &str, part: Option<u32>) -> Vec<u8> {
        let mut path = Vec::new();
        if let Some(n) = part {
            let mut node = vec![0x04u8, 0x01, 42, 0];
            node.extend(n.to_le_bytes()); // partition number
            node.extend(2048u64.to_le_bytes()); // start
            node.extend(204800u64.to_le_bytes()); // size
            // GPT partition GUID.
            node.extend(0x1234_5678u32.to_le_bytes());
            node.extend(0x9ABCu16.to_le_bytes());
            node.extend(0xDEF0u16.to_le_bytes());
            node.extend([0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]);
            node.push(0x00); // MBR type
            node.push(0x02); // signature type: GPT
            assert_eq!(node.len(), 42);
            path.extend(node);
        }
        let loader16: Vec<u8> = loader
            .encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(|u| u.to_le_bytes())
            .collect();
        let mut node = vec![0x04u8, 0x04];
        node.extend(((loader16.len() + 4) as u16).to_le_bytes());
        node.extend(loader16);
        path.extend(node);
        path.extend([0x7F, 0xFF, 0x04, 0x00]); // end of device path

        let mut out = Vec::new();
        out.extend(attrs.to_le_bytes());
        out.extend((path.len() as u16).to_le_bytes());
        out.extend(
            desc.encode_utf16()
                .chain(std::iter::once(0))
                .flat_map(|u| u.to_le_bytes()),
        );
        out.extend(path);
        out
    }

    #[test]
    fn reads_a_windows_entry() {
        let b = option_bytes(
            ACTIVE,
            "Windows Boot Manager",
            "\\EFI\\Microsoft\\Boot\\bootmgfw.efi",
            Some(1),
        );
        let o = parse(&b).expect("parsed");
        assert_eq!(o.description, "Windows Boot Manager");
        assert_eq!(o.loader.as_deref(), Some("\\EFI\\Microsoft\\Boot\\bootmgfw.efi"));
        assert_eq!(o.os(), Os::Windows);
        assert!(o.active());
        let d = o.drive.expect("hard drive node");
        assert_eq!(d.partition, 1);
        assert_eq!(d.guid.as_deref(), Some("12345678-9ABC-DEF0-1122-334455667788"));
    }

    #[test]
    fn reads_a_linux_entry_by_its_loader() {
        // The description says nothing useful on purpose.
        let b = option_bytes(ACTIVE, "UEFI OS", "\\EFI\\ubuntu\\shimx64.efi", Some(1));
        assert_eq!(parse(&b).unwrap().os(), Os::Linux);
    }

    #[test]
    fn a_hidden_entry_is_not_bootable() {
        let b = option_bytes(ACTIVE | HIDDEN, "Windows Boot Manager", "bootmgfw.efi", None);
        assert!(!parse(&b).unwrap().active());
    }

    #[test]
    fn rubbish_bytes_do_not_panic() {
        assert!(parse(&[]).is_none());
        assert!(parse(&[1, 2, 3]).is_none());
        // A device path whose node length is zero must not loop forever.
        let mut b = option_bytes(ACTIVE, "x", "y", None);
        let at = 6 + 4; // first node's length field
        b[at] = 0;
        b[at + 1] = 0;
        assert!(parse(&b).is_some());
    }

    #[test]
    fn order_round_trips() {
        let order = vec![0x0003, 0x0001, 0x2001];
        assert_eq!(parse_order(&encode_order(&order)), order);
        // An odd trailing byte is ignored rather than fatal.
        assert_eq!(parse_order(&[1, 0, 2]), vec![1]);
    }

    #[test]
    fn names_and_ids_match() {
        assert_eq!(var_name(0x1F), "Boot001F");
        assert_eq!(id_of("Boot001F"), Some(0x1F));
        assert_eq!(id_of("BootOrder"), None);
        assert_eq!(id_of("Boot1"), None);
    }

    fn entry(id: u16, desc: &str, loader: &str) -> Entry {
        Entry {
            id,
            option: parse(&option_bytes(ACTIVE, desc, loader, Some(1))).unwrap(),
        }
    }

    #[test]
    fn picks_the_first_matching_entry_in_boot_order() {
        let entries = vec![
            entry(1, "Windows Boot Manager", "bootmgfw.efi"),
            entry(2, "Ubuntu", "\\EFI\\ubuntu\\shimx64.efi"),
            entry(3, "Fedora", "\\EFI\\fedora\\shimx64.efi"),
        ];
        let order = vec![3, 1, 2];
        assert_eq!(pick(&entries, &order, Os::Linux), Some(3));
        assert_eq!(pick(&entries, &order, Os::Windows), Some(1));
        // Nothing in the order still finds an entry that exists.
        assert_eq!(pick(&entries, &[], Os::Linux), Some(2));
        assert_eq!(pick(&[], &[], Os::Linux), None);
    }

    #[test]
    fn a_built_entry_reads_back_as_what_was_asked_for() {
        let drive = HardDrive {
            partition: 5,
            start_lba: 2048,
            size_lba: 204800,
            guid: Some("12345678-9ABC-DEF0-1122-334455667788".into()),
        };
        let bytes = encode("Linux (Sivix OS)", r"\EFI\ubuntu\shimx64.efi", &drive).expect("encoded");
        let back = parse(&bytes).expect("parsed");
        assert_eq!(back.description, "Linux (Sivix OS)");
        assert_eq!(back.loader.as_deref(), Some(r"\EFI\ubuntu\shimx64.efi"));
        assert_eq!(back.drive.as_ref(), Some(&drive));
        assert_eq!(back.os(), Os::Linux);
        assert!(back.active());
    }

    #[test]
    fn an_entry_without_a_gpt_guid_cannot_be_built() {
        let drive = HardDrive { partition: 1, start_lba: 0, size_lba: 0, guid: None };
        assert!(encode("x", "y", &drive).is_none());
        let bad = HardDrive { guid: Some("not-a-guid".into()), ..drive };
        assert!(encode("x", "y", &bad).is_none());
    }

    #[test]
    fn a_new_entry_gets_an_unused_id() {
        let entries = vec![entry(0, "a", "a"), entry(1, "b", "b"), entry(3, "c", "c")];
        assert_eq!(free_id(&entries), Some(2));
    }
}
