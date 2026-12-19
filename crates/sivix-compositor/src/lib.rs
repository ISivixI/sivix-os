//! Retained-mode rendering for the always-on shell surfaces.
//!
//! Each window gets a DirectComposition visual tree. Every visual that shows something
//! owns a small DComp surface that is drawn **once** with Direct2D/DirectWrite and
//! redrawn only when its content changes (a new minute, a toggled pill). Animations
//! change only visual properties — offset, opacity, scale — so a moving frame costs a
//! handful of property writes and one `Commit()`; DWM does the compositing on the GPU,
//! in step with each monitor's own vblank. When nothing changes, nothing runs.

#![allow(clippy::too_many_arguments)] // drawing calls take a box + style

mod clock;
mod device;
mod icon_data;
mod layer;
mod paint;
mod text;

pub use clock::{now_seconds, FrameClock};
pub use device::{is_device_lost, Gpu};
pub use layer::{Layer, WindowTarget};
pub use paint::{Align, Painter, Weight};
pub use text::Fonts;

pub use sivix_theme::Color;
