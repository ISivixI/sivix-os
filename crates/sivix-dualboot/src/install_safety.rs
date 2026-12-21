//! Pure checks that keep the installer bound to the exact partitions it just made.
//! No disk or firmware access; runnable with plain rustc --test.

pub const FAT32_MAX_FILE: u64 = 4 * 1024 * 1024 * 1024 - 1;
pub const GB: u64 = 1_000_000_000;
const ALIGNMENT_TOLERANCE: u64 = 2 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartitionIdentity {
    pub guid: String,
    pub size: u64,
    pub offset: u64,
    pub letter: Option<String>,
}

fn valid_guid(guid: &str) -> bool {
    guid.len() == 36
        && guid.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() }
        })
}

pub fn normalize_drive(letter: &str) -> Result<String, String> {
    let letter = letter.trim().trim_end_matches(':').to_ascii_uppercase();
    if letter.len() == 1 && letter.as_bytes()[0].is_ascii_alphabetic() {
        Ok(letter)
    } else {
        Err("That isn't a drive letter.".into())
    }
}

pub fn gigabytes(gb: u64) -> Result<u64, String> {
    gb.checked_mul(GB).ok_or_else(|| "The requested size is too large.".into())
}

pub fn check_image(largest_name: &str, largest_bytes: u64, total_bytes: u64, capacity: u64, has_loader: bool) -> Result<(), String> {
    if !has_loader {
        return Err("The ISO has no x64 EFI boot loader at EFI/BOOT/BOOTX64.EFI.".into());
    }
    if largest_bytes > FAT32_MAX_FILE {
        return Err(format!("{largest_name} is too large for the FAT32 installer partition. No partitions will be changed."));
    }
    if total_bytes == 0 || total_bytes > capacity.saturating_sub(64 * 1024 * 1024) {
        return Err("The ISO cannot fit in the installer partition.".into());
    }
    Ok(())
}

fn close_size(actual: u64, expected: u64) -> bool {
    actual.abs_diff(expected) <= ALIGNMENT_TOLERANCE
}

/// Identify root and installer using a before/after set of unique GPT IDs.
/// All prior partitions must remain present, and the source volume must be
/// the same partition. Never infer a Linux target from adjacency or disk order.
pub fn identify_new<'a>(
    before: &[PartitionIdentity],
    after: &'a [PartitionIdentity],
    source_letter: &str,
    linux_size: u64,
    shared_size: u64,
    installer_size: u64,
    slack: u64,
    installer_letter: &str,
) -> Result<(&'a PartitionIdentity, &'a PartitionIdentity), String> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    for list in [before, after] {
        for (i, part) in list.iter().enumerate() {
            if !valid_guid(&part.guid) || list[..i].iter().any(|p| same(&p.guid, &part.guid)) {
                return Err("Partition identities are missing, invalid, or duplicated.".into());
            }
        }
    }
    let old_source = before.iter().find(|p| p.letter.as_deref() == Some(source_letter))
        .ok_or("The selected source volume was not found before partitioning.")?;
    let new_source = after.iter().find(|p| p.letter.as_deref() == Some(source_letter))
        .ok_or("The selected source volume disappeared.")?;
    if !same(&old_source.guid, &new_source.guid) || old_source.offset != new_source.offset {
        return Err("The selected drive identity changed during installation.".into());
    }
    for old in before {
        let new = after.iter().find(|p| same(&p.guid, &old.guid))
            .ok_or("A pre-existing partition disappeared.")?;
        if old.offset != new.offset || (!same(&old.guid, &old_source.guid) && old.size != new.size) {
            return Err("A pre-existing partition changed unexpectedly.".into());
        }
    }
    let requested = linux_size.checked_add(shared_size).and_then(|n| n.checked_add(installer_size)).and_then(|n| n.checked_add(slack))
        .ok_or("The partition sizes overflow.")?;
    let actual = old_source.size.checked_sub(new_source.size)
        .ok_or("The selected volume unexpectedly grew.")?;
    if !close_size(actual, requested) {
        return Err("The selected volume did not shrink by the expected amount.".into());
    }
    let new: Vec<_> = after.iter().filter(|p| !before.iter().any(|old| same(&old.guid, &p.guid))).collect();
    if new.len() != if shared_size == 0 { 2 } else { 3 } {
        return Err("The expected number of new partitions was not found.".into());
    }
    // The new partitions must be entirely inside the region just released.
    let start = new_source.offset.checked_add(new_source.size).ok_or("Invalid partition range.")?;
    let end = old_source.offset.checked_add(old_source.size).ok_or("Invalid partition range.")?;
    for part in &new {
        let part_end = part.offset.checked_add(part.size).ok_or("Invalid partition range.")?;
        if part.offset < start || part_end > end || part.size == 0 {
            return Err("A new partition is outside the space released by the selected volume.".into());
        }
    }
    for (i, a) in new.iter().enumerate() {
        for b in &new[..i] {
            if a.offset < b.offset + b.size && b.offset < a.offset + a.size {
                return Err("New partition ranges overlap.".into());
            }
        }
    }
    let roots: Vec<_> = new.iter().copied().filter(|p| p.letter.is_none() && close_size(p.size, linux_size)).collect();
    let installers: Vec<_> = new.iter().copied().filter(|p| p.letter.as_deref() == Some(installer_letter) && close_size(p.size, installer_size)).collect();
    if roots.len() != 1 || installers.len() != 1 {
        return Err("The newly created Linux or installer partition could not be identified uniquely.".into());
    }
    let root = roots[0];
    let installer = installers[0];
    if same(&root.guid, &installer.guid) {
        return Err("The Linux and installer partitions cannot be the same.".into());
    }
    if shared_size > 0 && !new.iter().any(|p| !same(&p.guid, &root.guid) && !same(&p.guid, &installer.guid) && close_size(p.size, shared_size) && p.letter.is_some()) {
        return Err("The requested shared partition could not be identified.".into());
    }
    Ok((root, installer))
}

/// Writes a file that may already be there and marked read-only. Everything copied off a
/// disc image keeps that mark, and Windows refuses to overwrite such a file.
pub fn write_over(path: &std::path::Path, contents: &str) -> std::io::Result<()> {
    if let Ok(meta) = std::fs::metadata(path) {
        let mut permissions = meta.permissions();
        if permissions.readonly() {
            permissions.set_readonly(false);
            std::fs::set_permissions(path, permissions)?;
        }
    }
    std::fs::write(path, contents)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_only_copy_from_the_image_can_be_replaced() {
        let path = std::env::temp_dir().join(format!("sivix-write-over-{}.cfg", std::process::id()));
        write_over(&path, "from the image").unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions).unwrap();
        write_over(&path, "ours").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "ours");
        assert!(!std::fs::metadata(&path).unwrap().permissions().readonly());
        std::fs::remove_file(path).unwrap();
    }
    fn part(n: u32, offset: u64, size: u64, letter: Option<&str>) -> PartitionIdentity {
        PartitionIdentity { guid: format!("00000000-0000-0000-0000-{n:012x}"), offset: offset * GB, size: size * GB, letter: letter.map(str::to_string) }
    }
    fn disks() -> (Vec<PartitionIdentity>, Vec<PartitionIdentity>) {
        // The old hidden partition is deliberately between the root and
        // installer in list order. Only new IDs in the released region count.
        let old = vec![part(1, 0, 1, None), part(2, 1, 200, Some("D")), part(3, 201, 2, None)];
        let new = vec![part(1, 0, 1, None), part(2, 1, 138, Some("D")), part(4, 139, 50, None), part(3, 201, 2, None), part(5, 189, 12, Some("E"))];
        (old, new)
    }
    #[test] fn different_drive_and_hidden_partitions() {
        let (old, new) = disks();
        let (root, installer) = identify_new(&old, &new, "D", 50*GB, 0, 12*GB, 0, "E").unwrap();
        assert_eq!(root.guid, new[2].guid);
        assert_eq!(installer.guid, new[4].guid);
    }
    #[test] fn rejects_old_installer_letter() {
        let (old, new) = disks();
        assert!(identify_new(&old, &new, "D", 50*GB, 0, 12*GB, 0, "D").is_err());
    }
    #[test] fn rejects_replaced_source() {
        let (old, mut new) = disks();
        new[1].guid = part(6, 1, 138, Some("D")).guid;
        assert!(identify_new(&old, &new, "D", 50*GB, 0, 12*GB, 0, "E").is_err());
    }
    #[test] fn rejects_partition_outside_released_region() {
        let (old, mut new) = disks();
        new[2].offset = 205*GB;
        assert!(identify_new(&old, &new, "D", 50*GB, 0, 12*GB, 0, "E").is_err());
    }
    #[test] fn rejects_overlapping_partitions() {
        let (old, mut new) = disks();
        new[4].offset = 188 * GB;
        assert!(identify_new(&old, &new, "D", 50*GB, 0, 12*GB, 0, "E").is_err());
    }
    #[test] fn accepts_a_shared_partition_only_when_it_is_new() {
        let (old, mut new) = disks();
        new[1].size -= 10 * GB;
        new.push(part(6, 129, 10, Some("F")));
        assert!(identify_new(&old, &new, "D", 50*GB, 10*GB, 12*GB, 0, "E").is_ok());
    }
    #[test] fn rejects_unknown_guid() {
        let (mut old, new) = disks();
        old[0].guid.clear();
        assert!(identify_new(&old, &new, "D", 50*GB, 0, 12*GB, 0, "E").is_err());
    }
    #[test] fn rejects_bad_drive_and_overflow() {
        assert_eq!(normalize_drive(" d: ").unwrap(), "D");
        assert!(normalize_drive("D; other command").is_err());
        assert!(gigabytes(u64::MAX).is_err());
    }
    #[test] fn rejects_large_iso_file_and_missing_loader() {
        assert!(check_image("image", FAT32_MAX_FILE+1, 8*GB, 12*GB, true).is_err());
        assert!(check_image("image", GB, 8*GB, 12*GB, false).is_err());
        assert!(check_image("image", GB, 13*GB, 12*GB, true).is_err());
        assert!(check_image("image", GB, 8*GB, 12*GB, true).is_ok());
    }
}
