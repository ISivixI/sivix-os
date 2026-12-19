//! Folder entries: reading a directory, sorting (folders first, natural order), what kind
//! of thing a file is, and the colour-coded look each kind gets (design "A2").

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Folder,
    Image,
    Video,
    Audio,
    Archive,
    Pdf,
    Document,
    Sheet,
    Slides,
    Code,
    Text,
    Executable,
    Other,
}

impl Kind {
    /// Plain-language name for the list view's Type column.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Folder => "Folder",
            Kind::Image => "Image",
            Kind::Video => "Video",
            Kind::Audio => "Audio",
            Kind::Archive => "Archive",
            Kind::Pdf => "PDF document",
            Kind::Document => "Document",
            Kind::Sheet => "Spreadsheet",
            Kind::Slides => "Presentation",
            Kind::Code => "Source code",
            Kind::Text => "Text",
            Kind::Executable => "Program",
            Kind::Other => "File",
        }
    }

    /// Whether the shell can draw a real preview/icon for these (we ask Windows for one).
    pub fn has_preview(self) -> bool {
        matches!(self, Kind::Image | Kind::Video | Kind::Executable)
    }
}

pub fn kind_for_ext(ext: &str) -> Kind {
    match ext.to_ascii_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tif" | "tiff" | "heic" | "avif"
        | "svg" | "ico" => Kind::Image,
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "m4v" | "flv" => Kind::Video,
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" | "wma" => Kind::Audio,
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "bz2" | "zst" | "iso" | "cab" => {
            Kind::Archive
        }
        "pdf" => Kind::Pdf,
        "doc" | "docx" | "odt" | "rtf" => Kind::Document,
        "xls" | "xlsx" | "ods" | "csv" => Kind::Sheet,
        "ppt" | "pptx" | "odp" => Kind::Slides,
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "c" | "h" | "cpp" | "hpp" | "cs" | "java"
        | "go" | "rb" | "php" | "sh" | "ps1" | "bat" | "cmd" | "lua" | "kt" | "swift" | "html"
        | "css" | "json" | "toml" | "yaml" | "yml" | "xml" | "sql" => Kind::Code,
        "txt" | "md" | "log" | "ini" | "cfg" | "conf" => Kind::Text,
        "exe" | "msi" | "dll" | "lnk" | "appx" | "msix" => Kind::Executable,
        _ => Kind::Other,
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub hidden: bool,
    pub kind: Kind,
    /// Lower-case extension without the dot ("" for folders and extensionless files).
    pub ext: String,
}

impl Entry {
    pub fn new(path: &Path, meta: &std::fs::Metadata) -> Self {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let is_dir = meta.is_dir();
        let ext = if is_dir {
            String::new()
        } else {
            path.extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default()
        };
        Self {
            hidden: is_hidden(&name, meta),
            kind: if is_dir { Kind::Folder } else { kind_for_ext(&ext) },
            size: if is_dir { 0 } else { meta.len() },
            modified: meta.modified().ok(),
            name,
            path: path.to_path_buf(),
            is_dir,
            ext,
        }
    }
}

#[cfg(windows)]
fn is_hidden(_name: &str, meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM
    meta.file_attributes() & 0x6 != 0
}

#[cfg(not(windows))]
fn is_hidden(name: &str, _meta: &std::fs::Metadata) -> bool {
    name.starts_with('.')
}

/// Lists `dir`. Entries that can't be inspected (permissions, vanished mid-read) are
/// skipped rather than failing the whole listing.
pub fn read_dir(dir: &Path, show_hidden: bool) -> std::io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for item in std::fs::read_dir(dir)? {
        let Ok(item) = item else { continue };
        let path = item.path();
        let Ok(meta) = std::fs::metadata(&path).or_else(|_| item.metadata()) else {
            continue;
        };
        let e = Entry::new(&path, &meta);
        if e.hidden && !show_hidden {
            continue;
        }
        out.push(e);
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Modified,
    Size,
    Kind,
}

/// "file2" sorts before "file10"; letters compare case-insensitively.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(&c) = ai.peek() {
                    if c.is_ascii_digit() {
                        na.push(c);
                        ai.next();
                    } else {
                        break;
                    }
                }
                let mut nb = String::new();
                while let Some(&c) = bi.peek() {
                    if c.is_ascii_digit() {
                        nb.push(c);
                        bi.next();
                    } else {
                        break;
                    }
                }
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let o = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                let o = x.to_lowercase().cmp(y.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                ai.next();
                bi.next();
            }
        }
    }
}

/// Folders always come first; within each group the chosen key decides.
pub fn sort_entries(entries: &mut [Entry], key: SortKey, ascending: bool) {
    entries.sort_by(|a, b| {
        let groups = b.is_dir.cmp(&a.is_dir);
        if groups != Ordering::Equal {
            return groups;
        }
        let o = match key {
            SortKey::Name => natural_cmp(&a.name, &b.name),
            SortKey::Modified => a.modified.cmp(&b.modified),
            SortKey::Size => a.size.cmp(&b.size),
            SortKey::Kind => a
                .kind
                .label()
                .cmp(b.kind.label())
                .then_with(|| a.ext.cmp(&b.ext))
                .then_with(|| natural_cmp(&a.name, &b.name)),
        };
        if ascending {
            o
        } else {
            o.reverse()
        }
    });
}

/// Indices of entries whose name contains `query` (case-insensitive). Empty query: all.
pub fn search(entries: &[Entry], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| q.is_empty() || e.name.to_lowercase().contains(&q))
        .map(|(i, _)| i)
        .collect()
}

/// Colour (0xRRGGBB) and symbolic icon for well-known folders; `None` for ordinary ones,
/// which get the plain blue folder without a glyph.
pub fn folder_style(name: &str) -> Option<(u32, &'static str)> {
    Some(match name.to_ascii_lowercase().as_str() {
        "desktop" => (0x6c7a96, "user-desktop"),
        "documents" => (0x3584e4, "folder-documents"),
        "downloads" => (0x2ec27e, "folder-download"),
        "music" => (0xff7800, "folder-music"),
        "pictures" | "photos" | "screenshots" => (0x9141ac, "folder-pictures"),
        "videos" | "movies" => (0x1c9fb5, "folder-videos"),
        "templates" => (0xe5a50a, "folder-templates"),
        "projects" | "source" | "repos" | "code" | "dev" => (0xe01b24, "emblem-documents"),
        "public" | "shared" => (0xc061cb, "folder-publicshare"),
        _ => return None,
    })
}

/// File-type tile: the label drawn on it and its colour.
pub fn tile(kind: Kind, ext: &str) -> (String, u32) {
    let mut label: String = ext.to_ascii_uppercase().chars().take(4).collect();
    if label.is_empty() {
        label = "FILE".into();
    }
    let color = match kind {
        Kind::Executable => 0x6b6b76,
        Kind::Archive => 0xe5a50a,
        Kind::Pdf => 0xe01b24,
        Kind::Document => 0x3584e4,
        Kind::Sheet => 0x2ec27e,
        Kind::Slides => 0xff7800,
        Kind::Code => 0xe66100,
        Kind::Text => 0x77767b,
        Kind::Audio => 0xc061cb,
        Kind::Image => 0x9141ac,
        Kind::Video => 0x1c9fb5,
        Kind::Folder | Kind::Other => 0x5e5c64,
    };
    (label, color)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, dir: bool, size: u64) -> Entry {
        Entry {
            name: name.into(),
            path: PathBuf::from(name),
            is_dir: dir,
            size,
            modified: None,
            hidden: false,
            kind: if dir { Kind::Folder } else { kind_for_ext("txt") },
            ext: "txt".into(),
        }
    }

    #[test]
    fn natural_order_handles_numbers_and_case() {
        let mut v = ["file10", "File2", "file1", "a", "B"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["a", "B", "file1", "File2", "file10"]);
        assert_eq!(natural_cmp("x9", "x10"), Ordering::Less);
    }

    #[test]
    fn folders_first_then_key() {
        let mut v = vec![e("b.txt", false, 5), e("zdir", true, 0), e("a.txt", false, 9), e("adir", true, 0)];
        sort_entries(&mut v, SortKey::Name, true);
        let names: Vec<_> = v.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["adir", "zdir", "a.txt", "b.txt"]);
        sort_entries(&mut v, SortKey::Size, false);
        let names: Vec<_> = v.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(&names[2..], ["a.txt", "b.txt"]);
    }

    #[test]
    fn kinds_and_tiles() {
        assert_eq!(kind_for_ext("PNG"), Kind::Image);
        assert_eq!(kind_for_ext("rs"), Kind::Code);
        assert_eq!(kind_for_ext("zzz"), Kind::Other);
        let (label, color) = tile(Kind::Archive, "zip");
        assert_eq!((label.as_str(), color), ("ZIP", 0xe5a50a));
        assert_eq!(tile(Kind::Other, "").0, "FILE");
        assert_eq!(tile(Kind::Document, "docx").0, "DOCX");
    }

    #[test]
    fn folder_styles_are_case_insensitive() {
        assert_eq!(folder_style("Downloads").unwrap().0, 0x2ec27e);
        assert!(folder_style("holiday pics").is_none());
    }

    #[test]
    fn search_is_case_insensitive_substring() {
        let v = vec![e("Report.PDF", false, 1), e("notes.txt", false, 1), e("REPORT-old", true, 0)];
        assert_eq!(search(&v, "report"), vec![0, 2]);
        assert_eq!(search(&v, "  "), vec![0, 1, 2]);
        assert!(search(&v, "zzz").is_empty());
    }

    #[test]
    fn reads_a_real_directory() {
        let dir = std::env::temp_dir().join(format!("sivixfiles-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.txt"), b"hello").unwrap();
        std::fs::write(dir.join(".hidden"), b"x").unwrap();
        let mut v = read_dir(&dir, false).unwrap();
        sort_entries(&mut v, SortKey::Name, true);
        let names: Vec<_> = v.iter().map(|x| x.name.as_str()).collect();
        // ".hidden" only counts as hidden on non-Windows hosts, where the dot rule applies.
        #[cfg(not(windows))]
        assert_eq!(names, ["sub", "a.txt"]);
        #[cfg(windows)]
        assert!(names.contains(&"a.txt"));
        assert_eq!(v.iter().find(|x| x.name == "a.txt").unwrap().size, 5);
        assert!(read_dir(&dir.join("nope"), false).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
