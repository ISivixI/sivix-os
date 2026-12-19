//! Everything Sivix OS asks of Windows, except drawing (that's `sivix-compositor`).
//!
//! `sys`, `shell` and `system` are Mirage's modules, reused as-is. The rest is new.
//! Anything that relies on undocumented behaviour says so in its module docs and is
//! listed in docs/ARCHITECTURE.md.

#[path = "mirage_shell.rs"]
pub mod shell;
#[path = "mirage_sys.rs"]
pub mod sys;
#[path = "mirage_system.rs"]
pub mod system;

pub mod hash;
pub mod locale;
pub mod mirage;
pub mod pcinfo;
pub mod monitors;
pub mod process;
pub mod quick;
pub mod taskbar;
pub mod wallpaper;
pub mod winevents;

pub use sys::{hwnd, raw, wide, Hwnd};
