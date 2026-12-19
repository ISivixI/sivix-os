//! Everything Sivix Files decides that doesn't need Windows, so it can be unit-tested
//! anywhere: reading and sorting a folder, which icon a file gets, selection rules, the
//! grid/list layout and hit-testing, a tiny text editor for the search and rename boxes,
//! and the wording of sizes and dates.

pub mod entry;
pub mod fmt;
pub mod grid;
pub mod nav;
pub mod ops;
pub mod path;
pub mod prefs;
pub mod select;
pub mod textedit;

pub use entry::{folder_style, read_dir, search, sort_entries, tile, Entry, Kind, SortKey};
pub use grid::{Dir, Layout, Rect, ViewMode};
pub use nav::History;
pub use path::{breadcrumbs, parse_user_path};
pub use prefs::Prefs;
pub use select::Selection;
pub use textedit::TextEdit;
