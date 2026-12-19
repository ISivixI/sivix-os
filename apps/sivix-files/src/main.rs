//! Sivix Files: a fast, modern, colour-coded file manager for Windows 11.
#![windows_subsystem = "windows"]

mod app;
mod icons;
mod input;
mod shellops;
mod theme;
mod thumbs;
mod window;

fn main() {
    if let Err(e) = window::run() {
        sivix_platform::sys::message("Sivix Files", &format!("Sivix Files couldn't start: {e}"));
    }
}
