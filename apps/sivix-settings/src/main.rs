//! Sivix Settings: a modern Settings app for Windows 11 with search, quick toggles and
//! every Windows settings page in one place.
#![windows_subsystem = "windows"]

mod app;
mod input;
mod native;
mod theme;
mod updater;
mod window;

fn main() {
    if let Err(e) = window::run() {
        sivix_platform::sys::message("Sivix Settings", &format!("Sivix Settings couldn't start: {e}"));
    }
}
