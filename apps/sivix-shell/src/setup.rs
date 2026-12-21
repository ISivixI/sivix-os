//! First-run setup: a full-screen, animated introduction and the few choices that
//! matter — Welcome → What's inside → Look → Taskbar → Summary → "You're all set".
//!
//! Nothing on the system changes until "Start Sivix OS" on the summary page. Closing
//! the window (or Esc) leaves Windows exactly as it was.
//!
//! Drawn with the same retained renderer as the shell: every element is a layer drawn
//! once; page slides, staggered fade-ins, hover and the moving background glow are
//! property animations on the compositor clock, so it stays smooth at any refresh rate.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use sivix_compositor::{now_seconds, Align, FrameClock, Gpu, Layer, Painter, Weight};
use sivix_core::config::{Accent, Config, StyleMode};
use sivix_core::drag_fx::DragFx;
use sivix_core::files_look::FilesLook;
use sivix_core::log;
use sivix_core::widgets::WidgetStyle;
use sivix_debloat::Preset;
use sivix_platform::monitors::{self, MonitorInfo};
use sivix_platform::sys;
use sivix_theme::motion::{Animated, Curve, Spring};
use sivix_theme::{Color, Palette, ACCENTS};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, VK_BACK, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::carousel::Carousel;
use crate::speed::{self, Mode, OvHit, Overlay};
use crate::ui::{child, Fade, Rect};
use crate::win::{self, Kind, Surface, WM_FRAME, WM_MOUSELEAVE};

// Content frame, logical px. Scaled down to fit small screens.
const FW: f32 = 960.0;
const FH: f32 = 620.0;
// The glass capsule that holds the progress dots and the main button.
const CAP_W: f32 = 384.0;
const CAP_H: f32 = 56.0;
// Floating cards on the welcome page (shown only when the screen is wide enough).
const CHIP_W: f32 = 236.0;
const CHIP_H: f32 = 172.0;

fn cap_x() -> f32 {
    (FW - CAP_W) / 2.0
}
fn cap_y() -> f32 {
    FH - CAP_H - 4.0
}
const PAGES: usize = 12;
const BRAND_RED: Color = Color::hex(0xe01b24);
const FG: Color = Color::WHITE;
const DIM: Color = Color::rgba8(255, 255, 255, 150);
const CARD: Color = Color::rgba8(255, 255, 255, 13);
const CARD_BORDER: Color = Color::rgba8(255, 255, 255, 18);
const GLOW_RES: f32 = 0.5; // glow drawn (dithered) at half resolution, scaled up
const WALL_RES: f32 = 1.0 / 3.0; // background wallpaper preview: soft on purpose
const DOT_GAP: f32 = 18.0;
const WM_SETUP_THUMBS: u32 = WM_APP + 20;
const WM_SETUP_WALL: u32 = WM_APP + 21;
const WM_SETUP_APPLIED: u32 = WM_APP + 22;
const THUMB_W: f32 = 222.0;
const THUMB_H: f32 = 125.0;

thread_local! {
    static SETUP: RefCell<Option<Setup>> = const { RefCell::new(None) };
}

pub enum Outcome {
    Finished(Box<Config>),
    Cancelled,
}

#[derive(Clone, Debug, PartialEq)]
enum MirageFound {
    /// Verified copy at `path` (in Sivix OS's folder or elsewhere).
    Ok(std::path::PathBuf),
    /// Found, but not the build Sivix OS was made with.
    WrongVersion(std::path::PathBuf),
    NotFound,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Next,
    Back,
    Skip,
    Style(StyleMode),
    Accent(usize),
    Mirage,
    Wallpaper(Option<usize>),
    /// Pick a speed-and-cleanup preset.
    Speed(Preset),
    /// "What does this change?" on a preset card.
    Info(Preset),
    /// "Compare all three".
    Compare,
    /// A look on the widget picker.
    Widget(WidgetStyle),
    /// A look on the "How should Files look?" page.
    Look(FilesLook),
    /// A drag animation on the "How should windows move?" page.
    Fx(DragFx),
    /// A card on the "How much Linux?" page.
    Linux(Linux),
    /// A drive card on the "Where should Linux go?" page.
    Drive(usize),
    /// A size button: least, recommended, most.
    Size(Sz),
    /// The shared-folder switch.
    Shared,
    /// The size slider (found by position, so it has no hover tint).
    Slider,
    /// "Restart now" / "Later" when Linux needs a restart.
    Restart,
    Later,
    /// Something inside the drawer or the compare table.
    Ov(OvHit),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ItemKind {
    Hero,
    DriveHead,
    DriveCard(usize),
    DrivePanel,
    DriveSlider,
    SizeChip(Sz),
    SharedRow,
    NativeHead,
    Title(&'static str, &'static str),
    Feature(usize),
    Label(&'static str),
    StyleCard(StyleMode),
    AccentDot(usize),
    Preview,
    TaskbarText,
    TaskbarStatus,
    TaskbarPreview,
    Chip(usize),
    WallpaperTile(Option<usize>),
    SpeedCard(Preset),
    SpeedInfo(Preset),
    SpeedNote,
    SpeedCompare,
    WidgetCard(WidgetStyle),
    LookCard(FilesLook),
    LookNote,
    FxCard(DragFx),
    FxNote,
    LinuxCard(Linux),
    LinuxNote,
    Summary,
    DoneCheck,
    DoneText,
    LinuxProgress,
    RestartBtn,
    LaterBtn,
}

struct Item {
    layer: Layer,
    rect: Rect,
    kind: ItemKind,
    delay: f32,
    appear: Animated,
    started: bool,
    hover: Option<Fade>,
    hit: Option<Hit>,
    bouncy: bool,
    /// Layers drawn on top of this item's own (kept so they live as long as it does).
    kids: Vec<Layer>,
}

struct Page {
    root: Layer,
    items: Vec<Item>,
    opacity: Animated,
    x: Animated,
    t: f32,
    leaving: bool,
    carousel: Option<Carousel>,
}

struct Button {
    layer: Layer,
    hover: Fade,
    rect: Rect,
    visible: Animated,
    press: Animated,
    label: String,
}

struct Choices {
    style: StyleMode,
    accent: usize,
    /// Index into `sivix_wallpapers::DESIGNS`; None = keep the current wallpaper.
    wallpaper: Option<usize>,
    /// Speed-and-cleanup preset; None = leave Windows as it is.
    speed: Option<Preset>,
    /// Desktop widgets and their look; None = no widgets.
    widgets: Option<WidgetStyle>,
    /// How Sivix Files looks.
    files: FilesLook,
    /// What is drawn around a window while it is dragged.
    drag: DragFx,
    /// Linux on its own partition, alongside Windows.
    linux: Linux,
    /// GB for Linux on the drive page; 0 = the distro's recommended size.
    gb: u32,
    /// A shared folder both systems can write to.
    shared: bool,
    /// Which drive card is selected (0 = the Windows drive).
    drive: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Sz {
    Least,
    Rec,
    Most,
}

#[derive(Clone, Debug)]
struct DriveScan {
    drives: Vec<sivix_dualboot::probe::Drive>,
}

/// The numbers on the drive page, all in whole GB.
struct Nums {
    /// The volume space is taken from, e.g. "D".
    letter: String,
    total: u64,
    used: u64,
    min: u64,
    max: u64,
    shared: u64,
    fits: bool,
}

const SHARED_GB: u64 = 32;

fn fmt_gb(b: u64) -> String {
    if b >= 1_000_000_000_000 {
        let t = b as f64 / 1e12;
        if (t - t.round()).abs() < 0.05 {
            format!("{} TB", t.round() as u64)
        } else {
            format!("{t:.1} TB")
        }
    } else {
        format!("{} GB", (b as f64 / 1e9).round() as u64)
    }
}

fn fmt_big(b: u64) -> String {
    if b >= 1_000_000_000 {
        format!("{:.1} GB", b as f64 / 1e9)
    } else {
        format!("{} MB", b / 1_000_000)
    }
}

/// An exact server total, a clearly labeled catalog estimate, or an
/// indeterminate download. Never invent a percentage or ETA from zero bytes.
fn native_download_progress(so_far: u64, total: u64, estimate: u64, rate: f64) -> (Option<u32>, bool, String) {
    let exact = total > 0 && total >= so_far;
    if exact && total == so_far {
        return (Some(100), false, format!("{} of {} downloaded. Checking checksum…", fmt_big(so_far), fmt_big(total)));
    }
    let approximate = !exact && estimate > so_far;
    let target = if exact { Some(total) } else if approximate { Some(estimate) } else { None };
    let pct = target.map(|n| ((u128::from(so_far) * 100 / u128::from(n)).min(99)) as u32);
    let mut msg = match target {
        Some(n) if approximate => format!("{} of about {}", fmt_big(so_far), fmt_big(n)),
        Some(n) => format!("{} of {}", fmt_big(so_far), fmt_big(n)),
        None => format!("{} downloaded, total not reported", fmt_big(so_far)),
    };
    if rate.is_finite() && rate >= 1_000_000.0 {
        msg.push_str(&format!(", {:.0} MB/s", rate / 1e6));
        if let Some(n) = target {
            let seconds = ((n - so_far) as f64 / rate).ceil() as u64;
            let eta = if seconds >= 90 {
                format!("about {} min left", seconds.div_ceil(60))
            } else {
                format!("about {} sec left", seconds.max(1))
            };
            msg.push_str(&format!(", {eta}"));
        }
    }
    (pct, approximate, msg)
}

#[cfg(test)]
mod native_download_tests {
    use super::*;

    #[test]
    fn displays_exact_total_and_percentage() {
        let (pct, estimate, text) = native_download_progress(797_000_000, 1_200_000_000, 0, 44_000_000.0);
        assert_eq!(pct, Some(66));
        assert!(!estimate);
        assert!(text.contains("797 MB of 1.2 GB") && text.contains("44 MB/s"));
    }

    #[test]
    fn missing_total_uses_a_labeled_estimate() {
        let (pct, estimate, text) = native_download_progress(797_000_000, 0, 1_200_000_000, 44_000_000.0);
        assert_eq!(pct, Some(66));
        assert!(estimate);
        assert!(text.contains("of about 1.2 GB"));
    }

    #[test]
    fn exceeded_estimate_becomes_indeterminate_and_has_no_eta() {
        let (pct, estimate, text) = native_download_progress(1_400_000_000, 0, 1_200_000_000, 44_000_000.0);
        assert_eq!(pct, None);
        assert!(!estimate);
        assert!(text.contains("total not reported"));
        assert!(!text.contains("left") && !text.contains("almost done"));
    }

    #[test]
    fn complete_download_retains_the_actual_size_during_checksum() {
        let (pct, estimate, text) = native_download_progress(1_200_000_000, 1_200_000_000, 0, 0.0);
        assert_eq!(pct, Some(100));
        assert!(!estimate);
        assert!(text.contains("1.2 GB of 1.2 GB") && text.contains("Checking checksum"));
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Linux {
    No,
    Fedora,
    Bazzite,
}

impl Linux {
    const ALL: [Linux; 3] = [Linux::No, Linux::Fedora, Linux::Bazzite];

    /// The catalog id this card stands for.
    fn id(self) -> Option<&'static str> {
        match self {
            Linux::No => None,
            Linux::Fedora => Some("fedora"),
            Linux::Bazzite => Some("bazzite"),
        }
    }
    fn distro(self) -> Option<&'static sivix_dualboot::Distro> {
        self.id().and_then(sivix_dualboot::catalog::find)
    }
    fn title(self) -> &'static str {
        match self {
            Linux::No => "Windows only",
            l => l.distro().map(|d| d.name).unwrap_or("Linux"),
        }
    }
    fn blurb(self) -> &'static str {
        match self {
            Linux::No => "Keep Windows exactly as it is. You can add Linux later, from Settings.",
            Linux::Fedora => "Fedora Workstation with GNOME, installed on your own partition. Requires internet during installation.",
            Linux::Bazzite => "Bazzite with the GNOME desktop. Built for gaming and NVIDIA cards, and updates can't half-apply.",
        }
    }
    fn size(self) -> String {
        match self.distro() {
            None => "Nothing to download".to_string(),
            Some(d) if d.id == "fedora" => "About 1 GB + online install".to_string(),
            Some(d) => format!("About {} GB download", (d.download_mib + 512) / 1024),
        }
    }
}

/// Work done on background threads, handed back through these slots.
/// (width, height, BGRA pixels)
type Pixels = (u32, u32, Vec<u8>);

#[derive(Default)]
struct Shared {
    thumbs: Mutex<Vec<Option<Pixels>>>,
    /// (generation, pixels) of the latest background-preview render.
    wall: Mutex<Option<(u32, Pixels)>>,
    wall_gen: AtomicU32,
    applied: AtomicBool,
    /// Set when the speed-and-cleanup step has finished (or wasn't asked for).
    speed_done: AtomicBool,
    /// Linux install: finished or not asked for, and (known/estimated percent, estimate flag, message).
    linux_done: AtomicBool,
    linux: Mutex<(Option<u32>, bool, String)>,
    linux_restart: AtomicBool,
    linux_failed: AtomicBool,
    /// What the drive page shows; filled in by a background read.
    scan: Mutex<Option<DriveScan>>,
    speed: Mutex<Option<sivix_debloat::Report>>,
}

pub struct Setup {
    gpu: Gpu,
    surf: Surface,
    clock: FrameClock,
    last: Option<f64>,
    s: f32,
    fx: f32,
    fy: f32,
    root: Layer,
    backdrop: Layer,
    aura: [Layer; 2],
    glow: Layer,
    capsule: Layer,
    capsule_op: Animated,
    glow_x: Animated,
    glow_y: Animated,
    glow_level: Animated,
    walls: [Layer; 2],
    wall_op: [Animated; 2],
    wall_front: usize,
    dim: Layer,
    dim_op: Animated,
    shared: Arc<Shared>,
    logo: Layer,
    dots: Layer,
    pill: Layer,
    pill_x: Animated,
    next: Button,
    back: Button,
    skip: Button,
    pages: Vec<Page>,
    page: usize,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    choice: Choices,
    /// On the widgets page: choosing a look, rather than being asked.
    widgets_picking: bool,
    /// The "What does this change?" drawer or the compare table, while one is open.
    overlay: Option<Overlay>,
    mirage: MirageFound,
    /// Mirage is up (started here or already running) — its dock is on screen.
    mirage_launched: bool,
    /// Setup itself started Mirage, so closing setup must close it again.
    mirage_started_here: bool,
    mirage_hash: Option<&'static str>,
    entering: Animated,
    finishing: bool,
    finish_t: f32,
    /// Last time the Linux progress was redrawn, and whether the restart buttons are up.
    linux_drawn: f64,
    demo_drawn: f64,
    restart_shown: bool,
    /// The WSL2 install is running (resumed after a restart): show its progress.
    wsl_install: bool,
    /// The Linux download and install started from the last page is running.
    native_install: bool,
    drives_started: bool,
    drive_auto: bool,
    dragging: bool,
    /// When the restart happens by itself (a countdown; "Later" cancels it).
    restart_at: Option<f64>,
    outcome: Option<Outcome>,
    base: Config,
}

const FEATURES: [(&str, &str, &str, bool); 6] = [
    ("computer", "Top Bar & Quick Settings", "Clock, calendar, Wi-Fi, Bluetooth, sound, power and Dark Style — one click away, on every monitor.", true),
    ("view-dual", "Your Mirage taskbar", "Your own dock replaces the Windows taskbar, with magnification, Launchpad and Control Center.", true),
    ("view-grid", "Activities & App Grid", "Tap the Windows key or push into the top-left corner to see every open window, then search or browse all your apps.", true),
    ("preferences-system", "Settings, revamped", "150+ Windows settings with instant search and real toggles. It takes Windows Settings' place in your dock.", true),
    ("folder", "Files", "A fast, colour-coded file manager with instant search and thumbnails. It takes File Explorer's place in your dock.", true),
    ("color-select", "Make it yours", "Light or dark style, nine accent colours and a 4K wallpaper to start from.", true),
];

fn accent_color(i: usize) -> Color {
    Color::hex(ACCENTS[i.min(ACCENTS.len() - 1)].1)
}

fn accent_enum(i: usize) -> Accent {
    match ACCENTS[i.min(ACCENTS.len() - 1)].0 {
        "teal" => Accent::Teal,
        "green" => Accent::Green,
        "yellow" => Accent::Yellow,
        "orange" => Accent::Orange,
        "red" => Accent::Red,
        "pink" => Accent::Pink,
        "purple" => Accent::Purple,
        "slate" => Accent::Slate,
        _ => Accent::Blue,
    }
}

fn accent_index(a: Accent) -> usize {
    let name = format!("{a:?}").to_lowercase();
    ACCENTS.iter().position(|(n, _)| *n == name).unwrap_or(0)
}

fn style_label(m: StyleMode) -> &'static str {
    match m {
        StyleMode::Light => "Light",
        StyleMode::Dark => "Dark",
        StyleMode::FollowSystem => "Automatic",
    }
}

/// Finds a mirage.exe whose SHA-256 matches the one baked into this build.
fn detect_mirage(hash: Option<&str>, extra: Option<std::path::PathBuf>) -> MirageFound {
    let mut candidates = vec![sivix_core::mirage_exe_path()];
    unsafe {
        if let Ok(h) = FindWindowW(
            None,
            &windows::core::HSTRING::from(sivix_platform::mirage::DOCK_TITLE),
        ) {
            if !h.is_invalid() {
                let exe = sys::process_exe(sys::window_pid(sys::raw(h)));
                if !exe.is_empty() {
                    candidates.push(exe.into());
                }
            }
        }
    }
    if let Some(e) = extra {
        candidates.insert(0, e);
    }
    let mut wrong = None;
    for c in candidates {
        if !c.exists() {
            continue;
        }
        let actual = sivix_platform::hash::file_sha256_hex(&c).unwrap_or_default();
        if hash.is_some_and(|h| h.eq_ignore_ascii_case(&actual)) {
            return MirageFound::Ok(c);
        }
        wrong.get_or_insert(c);
    }
    wrong
        .map(MirageFound::WrongVersion)
        .unwrap_or(MirageFound::NotFound)
}

// --- Drawing helpers --------------------------------------------------------------

fn draw_brand_tile(p: &Painter, x: f32, y: f32, size: f32) {
    p.soft_shadow(
        x,
        y,
        size,
        size,
        size * 0.22,
        Color::BLACK.with_alpha(0.45),
        size * 0.12,
    );
    p.fill_rrect_vgradient(
        x,
        y,
        size,
        size,
        size * 0.22,
        Color::hex(0xee3a41),
        BRAND_RED,
    );
    p.text(
        "S",
        x,
        y - size * 0.03,
        size,
        size,
        size * 0.66,
        Weight::Bold,
        Align::Center,
        Color::WHITE,
    );
}

const APP_COLORS: [u32; 6] = [0x3584e4, 0xe66100, 0x2ec27e, 0x9141ac, 0xf6d32d, 0xc01c28];

/// A miniature desktop showing the chosen style, accent and taskbar.
fn draw_mini_desktop(
    p: &Painter,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    dark: bool,
    accent: Color,
    show_qs: bool,
) {
    let pal = Palette::new(dark, accent);
    let (top, bottom) = if dark {
        (accent.mix(Color::BLACK, 0.62), Color::hex(0x101014))
    } else {
        (accent.mix(Color::WHITE, 0.55), Color::hex(0xe9e9ee))
    };
    p.fill_rrect_vgradient(x, y, w, h, 14.0, top, bottom);
    p.stroke_rrect(x, y, w, h, 14.0, CARD_BORDER, 1.0);
    // Top bar.
    let bh = (h * 0.065).max(10.0);
    p.fill_rrect(x, y, w, bh + 14.0, 14.0, Color::BLACK);
    p.fill_rect(x, y + 14.0, w, bh - 14.0 + 1.0, Color::BLACK);
    let cy = y + bh / 2.0;
    p.fill_rrect(x + 12.0, cy - 2.5, 16.0, 5.0, 2.5, Color::WHITE);
    p.fill_rrect(
        x + w / 2.0 - 22.0,
        cy - 2.5,
        44.0,
        5.0,
        2.5,
        Color::WHITE.with_alpha(0.85),
    );
    for i in 0..3 {
        p.fill_circle(
            x + w - 16.0 - i as f32 * 10.0,
            cy,
            2.5,
            Color::WHITE.with_alpha(0.85),
        );
    }
    // Quick Settings popover.
    if show_qs {
        let qw = w * 0.38;
        let qh = h * 0.52;
        let qx = x + w - qw - 8.0;
        let qy = y + bh + 6.0;
        p.soft_shadow(qx, qy, qw, qh, 12.0, pal.shadow, 8.0);
        p.fill_rrect(qx, qy, qw, qh, 12.0, pal.popover_bg);
        let pad = 8.0;
        let sy = qy + pad + 4.0;
        p.fill_rrect(qx + pad, sy, qw - pad * 2.0, 4.0, 2.0, pal.slider_trough);
        p.fill_rrect(qx + pad, sy, (qw - pad * 2.0) * 0.62, 4.0, 2.0, accent);
        p.fill_circle(
            qx + pad + (qw - pad * 2.0) * 0.62,
            sy + 2.0,
            4.5,
            Color::WHITE,
        );
        let tw = (qw - pad * 3.0) / 2.0;
        let th = (qh - pad * 2.0 - 18.0) / 3.0 - 6.0;
        for i in 0..6 {
            let (c, r) = ((i % 2) as f32, (i / 2) as f32);
            let tx = qx + pad + c * (tw + pad);
            let ty = sy + 14.0 + r * (th + 6.0);
            let on = i == 0 || i == 3;
            p.fill_rrect(
                tx,
                ty,
                tw,
                th,
                th / 2.0,
                if on { accent } else { pal.toggle_off },
            );
        }
    }
    // Taskbar.
    let icon = (h * 0.075).max(10.0);
    let sizes = [1.0, 1.15, 1.45, 1.15, 1.0, 1.0];
    let total: f32 = sizes.iter().map(|k| k * icon + 6.0).sum::<f32>() + 14.0;
    let dh = icon + 12.0;
    let dx = x + (w - total) / 2.0;
    let dy = y + h - dh - 8.0;
    let glass = if dark {
        Color::WHITE.with_alpha(0.16)
    } else {
        Color::WHITE.with_alpha(0.55)
    };
    p.fill_rrect(dx, dy, total, dh, 9.0, glass);
    p.stroke_rrect(dx, dy, total, dh, 9.0, Color::WHITE.with_alpha(0.25), 1.0);
    let mut ix = dx + 10.0;
    for (i, k) in sizes.iter().enumerate() {
        let sz = icon * k;
        p.fill_rrect(
            ix,
            dy + dh - 6.0 - sz,
            sz,
            sz,
            sz * 0.24,
            Color::hex(APP_COLORS[i]),
        );
        ix += sz + 6.0;
    }
}

impl Setup {
    fn new(base: &Config, mirage_hash: Option<&'static str>) -> windows::core::Result<Self> {
        let gpu = Gpu::new()?;
        let mon: MonitorInfo = monitors::all().into_iter().next().expect("a monitor");
        let ms = mon.scale;
        let (lw, lh) = (mon.width() as f32 / ms, mon.height() as f32 / ms);
        // Fill the screen: grow to fit the height (ultrawide screens included), shrink on
        // small ones.
        let margin = (lh * 0.14).max(32.0);
        let fit = ((lw - margin * 2.0) / FW)
            .min((lh - margin * 2.0) / FH)
            .clamp(0.5, 1.8);
        let s = ms * fit;
        let (wl, hl) = (mon.width() as f32 / s, mon.height() as f32 / s);
        let surf = Surface::create(&gpu, "Sivix OS Setup", Kind::Activating, mon.rect, s)?;
        let clock = FrameClock::start(surf.hwnd, WM_FRAME);
        let root = child(&gpu, &surf.target.root);
        root.set_group_opacity(true);
        let backdrop = child(&gpu, &root);
        let aura = [child(&gpu, &root), child(&gpu, &root)];
        let walls = [child(&gpu, &root), child(&gpu, &root)];
        let dim = child(&gpu, &root);
        let glow = child(&gpu, &root);
        let capsule = child(&gpu, &root);
        let logo = child(&gpu, &root);
        let dots = child(&gpu, &root);
        let pill = child(&gpu, &root);
        let mk_button = |gpu: &Gpu, root: &Layer| {
            let layer = child(gpu, root);
            let hover = Fade::hover(gpu, &layer);
            Button {
                layer,
                hover,
                rect: Rect::default(),
                visible: Animated::spring(1.0, 220.0),
                press: Animated::spring(1.0, 140.0),
                label: String::new(),
            }
        };
        let next = mk_button(&gpu, &root);
        let back = mk_button(&gpu, &root);
        let skip = mk_button(&gpu, &root);
        let accent = accent_index(base.appearance.accent);
        let mut me = Self {
            gpu,
            surf,
            clock,
            last: None,
            s,
            fx: ((wl - FW) / 2.0).round(),
            fy: ((hl - FH) / 2.0).round(),
            root,
            backdrop,
            aura,
            glow,
            capsule,
            capsule_op: Animated::ease(1.0, 300.0),
            glow_x: Animated::new(0.5, Curve::Spring(Spring::smooth(900.0))),
            glow_y: Animated::new(0.3, Curve::Spring(Spring::smooth(900.0))),
            glow_level: Animated::ease(0.0, 600.0),
            walls,
            wall_op: [Animated::ease(0.0, 450.0), Animated::ease(0.0, 450.0)],
            wall_front: 0,
            dim,
            dim_op: Animated::ease(0.0, 450.0),
            shared: Arc::new(Shared::default()),
            logo,
            dots,
            pill,
            pill_x: Animated::new(0.0, Curve::Spring(Spring::snappy(320.0, 0.75))),
            next,
            back,
            skip,
            pages: Vec::new(),
            page: 0,
            hover: None,
            pressed: None,
            choice: Choices {
                style: base.appearance.style,
                accent,
                wallpaper: base
                    .appearance
                    .wallpaper
                    .as_deref()
                    .and_then(|id| sivix_wallpapers::DESIGNS.iter().position(|d| d.id == id)),
                speed: Some(Preset::Balanced),
                widgets: base.widgets.enabled.then_some(base.widgets.style),
                files: base.files_look,
                drag: base.drag_fx,
                linux: Linux::No,
                gb: 0,
                shared: true,
                drive: 0,
            },
            widgets_picking: false,
            overlay: None,
            mirage: MirageFound::NotFound,
            mirage_launched: false,
            mirage_started_here: false,
            mirage_hash,
            entering: Animated::new(0.0, Curve::Spring(Spring::smooth(420.0))),
            finishing: false,
            finish_t: 0.0,
            linux_drawn: 0.0,
            demo_drawn: 0.0,
            restart_shown: false,
            wsl_install: false,
            native_install: false,
            drives_started: false,
            drive_auto: false,
            dragging: false,
            restart_at: None,
            outcome: None,
            base: base.clone(),
        };
        crate::bundled::ensure_installed(mirage_hash);
        me.mirage = detect_mirage(mirage_hash, None);
        me.start_thumbnails();
        me.draw_chrome();
        me.show_page(0, 1.0);
        me.root.set_opacity(0.0);
        me.entering.set_target(1.0);
        me.glow_level.set_target(1.0);
        me.show_as_app();
        me.kick();
        Ok(me)
    }

    /// Unlike shell surfaces, setup is a normal app window: in the taskbar and Alt+Tab,
    /// not always-on-top, with the Sivix OS icon.
    fn show_as_app(&self) {
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        let h = self.surf.hwnd;
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            let want = (ex & !(WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0)) | WS_EX_APPWINDOW.0;
            SetWindowLongPtrW(h, GWL_EXSTYLE, want as isize);
            if let Ok(module) = GetModuleHandleW(None) {
                // winresource embeds the app icon as resource #1.
                if let Ok(icon) = LoadIconW(
                    Some(module.into()),
                    windows::core::PCWSTR(std::ptr::without_provenance::<u16>(1)),
                ) {
                    let _ = SendMessageW(
                        h,
                        WM_SETICON,
                        Some(WPARAM(ICON_BIG as usize)),
                        Some(LPARAM(icon.0 as isize)),
                    );
                    let _ = SendMessageW(
                        h,
                        WM_SETICON,
                        Some(WPARAM(ICON_SMALL as usize)),
                        Some(LPARAM(icon.0 as isize)),
                    );
                }
            }
            let _ = SetWindowPos(
                h,
                Some(HWND_NOTOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
            );
            let _ = ShowWindow(h, SW_SHOW);
            let _ = SetForegroundWindow(h);
        }
    }

    /// The colour of Sivix OS's own setup: always the brand red.
    fn accent(&self) -> Color {
        BRAND_RED
    }

    /// The accent the user picked for their desktop; used by the previews of it.
    fn desk_accent(&self) -> Color {
        accent_color(self.choice.accent)
    }

    fn win_wh(&self) -> (f32, f32) {
        (self.surf.w() as f32 / self.s, self.surf.h() as f32 / self.s)
    }

    fn px(&self, v: f32) -> u32 {
        (v * self.s).ceil().max(1.0) as u32
    }

    // --- Chrome: backdrop, glow, logo, dots, buttons --------------------------------

    fn draw_chrome(&mut self) {
        let s = self.s;
        let (ww, wh) = self.win_wh();
        // Full resolution and dithered: no banding, no blockiness.
        let (bw, bh) = (self.surf.w() as u32, self.surf.h() as u32);
        let px = sivix_wallpapers::gradient_bgra(bw, bh, BG_TOP_HEX, BG_BOTTOM_HEX);
        upload(&self.gpu, &mut self.backdrop, bw, bh, &px);
        let _ = (ww, wh);
        let dim_c = Color::BLACK.with_alpha(0.55);
        let _ = self.dim.draw(&self.gpu, 8, 8, 1.0, |p| {
            p.fill_rect(0.0, 0.0, 8.0, 8.0, dim_c)
        });
        self.dim
            .set_scale(bw as f32 / 8.0, bh as f32 / 8.0, 0.0, 0.0);
        self.dim.set_opacity(0.0);
        self.draw_glow();
        self.draw_auras();

        let (fx, fy) = (self.fx, self.fy);
        let _ = self
            .logo
            .draw(&self.gpu, self.px(200.0), self.px(40.0), s, |p| {
                draw_brand_tile(p, 2.0, 4.0, 30.0);
                p.text(
                    "Sivix OS",
                    42.0,
                    4.0,
                    150.0,
                    30.0,
                    16.0,
                    Weight::Bold,
                    Align::Leading,
                    FG,
                );
            });
        self.logo.set_offset(fx * s, fy * s);

        // Progress dots and the sliding pill (like GNOME's workspace indicator).
        let dots_w = PAGES as f32 * DOT_GAP;
        let _ = self
            .dots
            .draw(&self.gpu, self.px(dots_w), self.px(10.0), s, |p| {
                for i in 0..PAGES {
                    p.fill_circle(
                        DOT_GAP / 2.0 + i as f32 * DOT_GAP,
                        5.0,
                        3.5,
                        Color::WHITE.with_alpha(0.25),
                    );
                }
            });
        let (cx, cy) = (cap_x(), cap_y());
        let dx = fx + cx + 24.0;
        let dy = fy + cy + CAP_H / 2.0 - 5.0;
        self.dots.set_offset(dx * s, dy * s);
        self.draw_pill();

        // The glass capsule behind the dots and the main button.
        let pad = 28.0;
        let _ = self.capsule.draw(
            &self.gpu,
            self.px(CAP_W + pad * 2.0),
            self.px(CAP_H + pad * 2.0),
            s,
            |p| {
                p.soft_shadow(
                    pad,
                    pad + 6.0,
                    CAP_W,
                    CAP_H,
                    28.0,
                    Color::BLACK.with_alpha(0.35),
                    16.0,
                );
                p.fill_rrect(pad, pad, CAP_W, CAP_H, 28.0, Color::rgba8(38, 14, 18, 215));
                p.fill_rrect(pad, pad, CAP_W, CAP_H, 28.0, Color::WHITE.with_alpha(0.05));
                p.stroke_rrect(
                    pad,
                    pad,
                    CAP_W,
                    CAP_H,
                    28.0,
                    Color::WHITE.with_alpha(0.14),
                    1.0,
                );
            },
        );
        self.capsule
            .set_offset((fx + cx - pad) * s, (fy + cy - pad) * s);

        self.next.rect = Rect::new(cx + CAP_W - 6.0 - 190.0, cy + 6.0, 190.0, 44.0);
        self.back.rect = Rect::new(cx - 14.0 - 110.0, cy + 6.0, 110.0, 44.0);
        self.skip.rect = Rect::new(FW - 84.0, 0.0, 84.0, 40.0);
        self.draw_buttons();
    }

    /// Warm red and deep crimson light in the bottom corners, under the wallpaper previews.
    fn draw_auras(&mut self) {
        let (ww, wh) = self.win_wh();
        let r = 520.0;
        let size = (r * 2.0 * self.s * GLOW_RES).ceil() as u32;
        for (i, (rgb, a, x)) in [(0xff4a3a_u32, 0.28_f32, 0.02_f32), (0xb0124a, 0.34, 0.98)]
            .into_iter()
            .enumerate()
        {
            let px = sivix_wallpapers::glow_bgra(size, rgb, a);
            upload(&self.gpu, &mut self.aura[i], size, size, &px);
            self.aura[i].set_scale(1.0 / GLOW_RES, 1.0 / GLOW_RES, 0.0, 0.0);
            self.aura[i].set_offset_f((x * ww - r) * self.s, (wh - r * 0.9) * self.s);
        }
    }

    fn draw_glow(&mut self) {
        // A smooth Gaussian with dithering, computed on the CPU (Direct2D's 8-bit
        // gradients band visibly in dark tones).
        let size = (560.0 * 2.0 * self.s * GLOW_RES).ceil() as u32;
        let px = sivix_wallpapers::glow_bgra(
            size,
            0xe01b24,
            0.50,
        );
        upload(&self.gpu, &mut self.glow, size, size, &px);
        self.glow
            .set_scale(1.0 / GLOW_RES, 1.0 / GLOW_RES, 0.0, 0.0);
    }

    fn draw_pill(&mut self) {
        let acc = self.accent();
        let _ = self
            .pill
            .draw(&self.gpu, self.px(24.0), self.px(10.0), self.s, |p| {
                p.fill_rrect(0.0, 0.0, 24.0, 9.0, 4.5, acc);
            });
    }

    fn next_label(&self) -> &'static str {
        match self.page {
            0 => "Get Started",
            6 if !self.widgets_picking => "Add widgets",
            7..=10 => "Continue",
            11 => "Start Sivix OS",
            _ => "Next",
        }
    }

    fn skip_label(&self) -> &'static str {
        if (6..=10).contains(&self.page) {
            "Not now"
        } else {
            "Skip"
        }
    }

    fn draw_buttons(&mut self) {
        let s = self.s;
        let acc = self.accent();
        let label = self.next_label().to_string();
        let skip_label = self.skip_label();
        let gpu = &self.gpu;
        let draw = |b: &mut Button, bg: Color, fg: Color, text: &str, w: f32, weight: Weight| {
            b.rect.w = w;
            let r = b.rect;
            let _ = b.layer.draw(
                gpu,
                (r.w * s).ceil() as u32,
                (r.h * s).ceil() as u32,
                s,
                |p| {
                    if bg.a > 0.0 {
                        p.fill_rrect(0.0, 0.0, r.w, r.h, r.h / 2.0, bg);
                    }
                    p.text(text, 0.0, 0.0, r.w, r.h, 15.0, weight, Align::Center, fg);
                },
            );
            b.hover.draw_rrect(
                gpu,
                Rect::new(0.0, 0.0, r.w, r.h),
                r.h / 2.0,
                Color::WHITE.with_alpha(0.12),
                s,
            );
            b.label = text.to_string();
        };
        let nw = 190.0;
        draw(&mut self.next, acc, Color::WHITE, &label, nw, Weight::Bold);
        draw(
            &mut self.back,
            Color::WHITE.with_alpha(0.08),
            FG,
            "Back",
            110.0,
            Weight::Semibold,
        );
        draw(
            &mut self.skip,
            Color::TRANSPARENT,
            DIM,
            skip_label,
            84.0,
            Weight::Semibold,
        );
        self.apply_buttons();
    }

    fn apply_buttons(&mut self) {
        let (s, fx, fy) = (self.s, self.fx, self.fy);
        for b in [&mut self.next, &mut self.back, &mut self.skip] {
            let v = b.visible.value().clamp(0.0, 1.0);
            b.layer.set_opacity(v);
            b.layer
                .set_offset_f((fx + b.rect.x) * s, (fy + b.rect.y + (1.0 - v) * 8.0) * s);
            let k = b.press.value();
            b.layer
                .set_scale(k, k, b.rect.w * s / 2.0, b.rect.h * s / 2.0);
        }
    }

    // --- Pages ----------------------------------------------------------------------

    fn item(
        &mut self,
        root: &Layer,
        rect: Rect,
        kind: ItemKind,
        delay: f32,
        hit: Option<Hit>,
    ) -> Item {
        let layer = child(&self.gpu, root);
        let hover = hit.map(|_| Fade::hover(&self.gpu, &layer));
        let bouncy = matches!(kind, ItemKind::Hero | ItemKind::DoneCheck);
        let curve = if bouncy {
            Curve::Spring(Spring::snappy(520.0, 0.55))
        } else {
            Curve::Spring(Spring::smooth(420.0))
        };
        let mut l = layer;
        l.set_opacity(0.0);
        Item {
            layer: l,
            rect,
            kind,
            delay,
            appear: Animated::new(0.0, curve),
            started: false,
            hover,
            hit,
            bouncy,
            kids: Vec::new(),
        }
    }

    fn build_page(&mut self, idx: usize) -> Page {
        let root = child(&self.gpu, &self.root);
        root.set_group_opacity(true);
        let mut items = Vec::new();
        let mut carousel = None;
        let r = &root;
        match idx {
            0 => {
                items.push(self.item(
                    r,
                    Rect::new(FW / 2.0 - 80.0, 52.0, 160.0, 160.0),
                    ItemKind::Hero,
                    0.05,
                    None,
                ));
                items.push(self.item(
                    r,
                    Rect::new(80.0, 232.0, FW - 160.0, 210.0),
                    ItemKind::Title(
                        "Welcome to Sivix OS",
                        "A GNOME-inspired desktop for Windows 11 — smooth, lightweight and fully reversible. Your apps, files and settings stay exactly where they are.",
                    ),
                    0.18,
                    None,
                ));
                // On wide screens, cards float in the empty space either side.
                let room = (self.win_wh().0 - FW) / 2.0;
                if room >= CHIP_W + 40.0 {
                    let left = -room + 40.0;
                    let right = FW + room - 40.0 - CHIP_W;
                    for (i, (x, y)) in [
                        (left, 110.0),
                        (left + 44.0, 330.0),
                        (right, 140.0),
                        (right - 44.0, 330.0),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        items.push(self.item(
                            r,
                            Rect::new(x, y, CHIP_W, CHIP_H),
                            ItemKind::Chip(i),
                            0.30 + i as f32 * 0.08,
                            None,
                        ));
                    }
                }
            }
            1 => {
                items.push(self.item(
                    r,
                    Rect::new(0.0, 56.0, FW, 90.0),
                    ItemKind::Title(
                        "Everything in one place",
                        "Here's what Sivix OS brings to your desktop.",
                    ),
                    0.0,
                    None,
                ));
                let (cw, ch, gap) = ((FW - 40.0) / 3.0, 172.0, 20.0);
                for i in 0..FEATURES.len() {
                    let (c, row) = ((i % 3) as f32, (i / 3) as f32);
                    let rect = Rect::new(c * (cw + gap), 158.0 + row * (ch + gap), cw, ch);
                    items.push(self.item(
                        r,
                        rect,
                        ItemKind::Feature(i),
                        0.10 + i as f32 * 0.06,
                        None,
                    ));
                }
            }
            2 => {
                items.push(self.item(
                    r,
                    Rect::new(0.0, 56.0, FW, 90.0),
                    ItemKind::Title(
                        "Make it yours",
                        "Pick a style and an accent colour. You can change both later.",
                    ),
                    0.0,
                    None,
                ));
                items.push(self.item(
                    r,
                    Rect::new(0.0, 160.0, 420.0, 24.0),
                    ItemKind::Label("Style"),
                    0.08,
                    None,
                ));
                for (i, m) in [StyleMode::Light, StyleMode::Dark, StyleMode::FollowSystem]
                    .into_iter()
                    .enumerate()
                {
                    let rect = Rect::new(i as f32 * 142.0, 192.0, 132.0, 112.0);
                    items.push(self.item(
                        r,
                        rect,
                        ItemKind::StyleCard(m),
                        0.12 + i as f32 * 0.05,
                        Some(Hit::Style(m)),
                    ));
                }
                items.push(self.item(
                    r,
                    Rect::new(0.0, 332.0, 420.0, 24.0),
                    ItemKind::Label("Accent colour"),
                    0.22,
                    None,
                ));
                for i in 0..ACCENTS.len() {
                    let (c, row) = ((i % 5) as f32, (i / 5) as f32);
                    let rect = Rect::new(c * 56.0, 366.0 + row * 56.0, 46.0, 46.0);
                    items.push(self.item(
                        r,
                        rect,
                        ItemKind::AccentDot(i),
                        0.25 + i as f32 * 0.025,
                        Some(Hit::Accent(i)),
                    ));
                }
                items.push(self.item(
                    r,
                    Rect::new(470.0, 160.0, 490.0, 330.0),
                    ItemKind::Preview,
                    0.15,
                    None,
                ));
            }
            3 => {
                items.push(self.item(
                    r,
                    Rect::new(0.0, 56.0, FW, 90.0),
                    ItemKind::Title(
                        "Pick a wallpaper",
                        "Eight wallpapers made for Sivix OS, rendered in 4K or sharper for your screen. Or keep your own.",
                    ),
                    0.0,
                    None,
                ));
                let gap = (FW - 4.0 * THUMB_W) / 3.0;
                for i in 0..sivix_wallpapers::DESIGNS.len() {
                    let (c, row) = ((i % 4) as f32, (i / 4) as f32);
                    let rect = Rect::new(
                        c * (THUMB_W + gap),
                        160.0 + row * (THUMB_H + 46.0),
                        THUMB_W,
                        THUMB_H + 34.0,
                    );
                    items.push(self.item(
                        r,
                        rect,
                        ItemKind::WallpaperTile(Some(i)),
                        0.08 + i as f32 * 0.04,
                        Some(Hit::Wallpaper(Some(i))),
                    ));
                }
                items.push(self.item(
                    r,
                    Rect::new(FW / 2.0 - 150.0, 512.0, 300.0, 40.0),
                    ItemKind::WallpaperTile(None),
                    0.45,
                    Some(Hit::Wallpaper(None)),
                ));
            }
            4 => {
                items.push(self.item(
                    r,
                    Rect::new(0.0, 112.0, 400.0, 190.0),
                    ItemKind::TaskbarText,
                    0.0,
                    None,
                ));
                items.push(self.item(
                    r,
                    Rect::new(0.0, 318.0, 400.0, 84.0),
                    ItemKind::TaskbarStatus,
                    0.12,
                    Some(Hit::Mirage),
                ));
                items.push(self.item(
                    r,
                    Rect::new(404.0 - 36.0, 128.0 - 36.0, 556.0 + 72.0, 348.0 + 72.0),
                    ItemKind::TaskbarPreview,
                    0.08,
                    None,
                ));
            }
            5 => {
                items.push(self.item(
                    r,
                    Rect::new(0.0, 44.0, FW, 90.0),
                    ItemKind::Title(
                        "Make it fast and clean",
                        "Windows ships with apps and services most people never use. Pick how much to trim.",
                    ),
                    0.0,
                    None,
                ));
                let (gap, cw) = (20.0, (FW - 40.0) / 3.0);
                for (i, pr) in Preset::ALL.into_iter().enumerate() {
                    let x = i as f32 * (cw + gap);
                    let d = i as f32 * 0.07;
                    items.push(self.item(
                        r,
                        Rect::new(x, 150.0, cw, 280.0),
                        ItemKind::SpeedCard(pr),
                        0.08 + d,
                        Some(Hit::Speed(pr)),
                    ));
                    items.push(self.item(
                        r,
                        Rect::new(x + 16.0, 390.0, cw - 32.0, 32.0),
                        ItemKind::SpeedInfo(pr),
                        0.12 + d,
                        Some(Hit::Info(pr)),
                    ));
                }
                items.push(self.item(
                    r,
                    Rect::new(0.0, 442.0, FW, 44.0),
                    ItemKind::SpeedNote,
                    0.30,
                    None,
                ));
                items.push(self.item(
                    r,
                    Rect::new(FW / 2.0 - 120.0, 498.0, 240.0, 34.0),
                    ItemKind::SpeedCompare,
                    0.34,
                    Some(Hit::Compare),
                ));
            }
            6 => {
                if self.widgets_picking {
                    items.push(self.item(
                        r,
                        Rect::new(0.0, 44.0, FW, 90.0),
                        ItemKind::Title(
                            "Pick a widget look",
                            "You can change it, or switch widgets off, any time in Settings.",
                        ),
                        0.0,
                        None,
                    ));
                    for (i, st) in WidgetStyle::ALL.into_iter().enumerate() {
                        let (c, row) = ((i % 2) as f32, (i / 2) as f32);
                        let rect = Rect::new(28.0 + c * 464.0, 148.0 + row * 192.0, 440.0, 172.0);
                        let mut it = self.item(
                            r,
                            rect,
                            ItemKind::WidgetCard(st),
                            0.06 + i as f32 * 0.06,
                            Some(Hit::Widget(st)),
                        );
                        // The look, drawn once on a miniature desktop.
                        let (pw, ph) = (240.0_f32, 150.0_f32);
                        let (lw, lh) = (self.px(pw), self.px(ph));
                        let mut kid = child(&self.gpu, &it.layer);
                        let k = pw / 1280.0;
                        let _ = kid.draw(&self.gpu, lw, lh, self.s * k, |p| {
                            crate::widgets_paint::paint_desktop(p, st)
                        });
                        kid.set_clip(&self.gpu, [0.0, 0.0, lw as f32, lh as f32], 12.0 * self.s);
                        kid.set_offset(12.0 * self.s, 11.0 * self.s);
                        it.kids.push(kid);
                        items.push(it);
                    }
                } else {
                    items.push(self.item(
                        r,
                        Rect::new(0.0, 44.0, FW, 90.0),
                        ItemKind::Title(
                            "Want desktop widgets?",
                            "A clock, weather, calendar and more, right on your wallpaper. Four looks to choose from.",
                        ),
                        0.0,
                        None,
                    ));
                    carousel = Some(Carousel::new(
                        &self.gpu,
                        &root,
                        self.s,
                        (self.fx, self.fy),
                        FW,
                        146.0,
                        BRAND_RED,
                    ));
                }
            }
            7 => {
                items.push(self.item(
                    r,
                    Rect::new(0.0, 44.0, FW, 90.0),
                    ItemKind::Title(
                        "How should Files look?",
                        "Pick a look for your file manager. Each one works the same way underneath.",
                    ),
                    0.0,
                    None,
                ));
                let (cw, gap) = (300.0, 30.0);
                let x0 = (FW - 3.0 * cw - 2.0 * gap) / 2.0;
                for (i, look) in FilesLook::ALL.into_iter().enumerate() {
                    let rect = Rect::new(x0 + i as f32 * (cw + gap), 140.0, cw, 330.0);
                    let mut it = self.item(
                        r,
                        rect,
                        ItemKind::LookCard(look),
                        0.06 + i as f32 * 0.06,
                        Some(Hit::Look(look)),
                    );
                    // A miniature of the real window, drawn once.
                    let (pw, ph) = (276.0_f32, 168.0_f32);
                    let (lw, lh) = (self.px(pw), self.px(ph));
                    let mut kid = child(&self.gpu, &it.layer);
                    let _ = kid.draw(&self.gpu, lw, lh, self.s, |p| {
                        crate::files_preview::paint(p, look, pw, ph)
                    });
                    kid.set_clip(&self.gpu, [0.0, 0.0, lw as f32, lh as f32], 12.0 * self.s);
                    kid.set_offset(12.0 * self.s, 12.0 * self.s);
                    it.kids.push(kid);
                    items.push(it);
                }
                items.push(self.item(
                    r,
                    Rect::new(0.0, 486.0, FW, 28.0),
                    ItemKind::LookNote,
                    0.30,
                    None,
                ));
            }
            8 => {
                items.push(self.item(
                    r,
                    Rect::new(0.0, 44.0, FW, 90.0),
                    ItemKind::Title(
                        "How should windows move?",
                        "Pick an animation for when you drag a window around. It works on every app.",
                    ),
                    0.0,
                    None,
                ));
                let (cw, gap) = (214.0, 20.0);
                let x0 = (FW - 4.0 * cw - 3.0 * gap) / 2.0;
                let accent = self.accent();
                for (i, fx) in DragFx::ALL.into_iter().take(4).enumerate() {
                    let rect = Rect::new(x0 + i as f32 * (cw + gap), 128.0, cw, 322.0);
                    let mut it = self.item(
                        r,
                        rect,
                        ItemKind::FxCard(fx),
                        0.06 + i as f32 * 0.05,
                        Some(Hit::Fx(fx)),
                    );
                    let (pw, ph) = (190.0_f32, 136.0_f32);
                    let (lw, lh) = (self.px(pw), self.px(ph));
                    let mut kid = child(&self.gpu, &it.layer);
                    let _ = kid.draw(&self.gpu, lw, lh, self.s, |p| {
                        crate::dragfx_preview::paint(p, fx, pw, ph, accent)
                    });
                    kid.set_clip(&self.gpu, [0.0, 0.0, lw as f32, lh as f32], 12.0 * self.s);
                    kid.set_offset(12.0 * self.s, 12.0 * self.s);
                    it.kids.push(kid);
                    items.push(it);
                }
                items.push(self.item(
                    r,
                    Rect::new((FW - 240.0) / 2.0, 462.0, 240.0, 40.0),
                    ItemKind::FxCard(DragFx::Off),
                    0.28,
                    Some(Hit::Fx(DragFx::Off)),
                ));
                items.push(self.item(
                    r,
                    Rect::new(0.0, 514.0, FW, 28.0),
                    ItemKind::FxNote,
                    0.32,
                    None,
                ));
            }
            9 => {
                items.push(self.item(
                    r,
                    Rect::new(0.0, 36.0, FW, 90.0),
                    ItemKind::Title(
                        "Want Linux on this PC?",
                        "Linux gets its own space on your drive. One click switches between it and Windows, and each is exactly as you left it.",
                    ),
                    0.0,
                    None,
                ));
                let (cw, gap) = (272.0, 22.0);
                let x0 = (FW - 3.0 * cw - 2.0 * gap) / 2.0;
                for (i, l) in Linux::ALL.into_iter().enumerate() {
                    items.push(self.item(
                        r,
                        Rect::new(x0 + i as f32 * (cw + gap), 116.0, cw, 128.0),
                        ItemKind::LinuxCard(l),
                        0.06 + i as f32 * 0.06,
                        Some(Hit::Linux(l)),
                    ));
                }
                items.push(self.item(
                    r,
                    Rect::new(x0, 256.0, FW - 2.0 * x0, 288.0),
                    ItemKind::LinuxNote,
                    0.26,
                    None,
                ));
            }
            10 => {
                items.push(self.item(r, Rect::new(0.0, 26.0, FW, 70.0), ItemKind::DriveHead, 0.0, None));
                items.push(self.item(r, Rect::new(40.0, 100.0, 880.0, 104.0), ItemKind::DriveCard(0), 0.05, None));
                items.push(self.item(r, Rect::new(40.0, 218.0, 880.0, 324.0), ItemKind::DrivePanel, 0.14, None));
                items.push(self.item(r, Rect::new(230.0, 218.0 + 136.0, 500.0, 24.0), ItemKind::DriveSlider, 0.18, None));
                for (i, sz) in [Sz::Least, Sz::Rec, Sz::Most].into_iter().enumerate() {
                    items.push(self.item(
                        r,
                        Rect::new(776.0, 218.0 + 104.0 + i as f32 * 30.0, 120.0, 26.0),
                        ItemKind::SizeChip(sz),
                        0.2,
                        Some(Hit::Size(sz)),
                    ));
                }
                items.push(self.item(r, Rect::new(64.0, 218.0 + 196.0, 832.0, 56.0), ItemKind::SharedRow, 0.22, Some(Hit::Shared)));
            }
            11 => {
                items.push(self.item(
                    r,
                    Rect::new(0.0, 56.0, FW, 90.0),
                    ItemKind::Title(
                        "Ready when you are",
                        "Here's what will happen when you press Start.",
                    ),
                    0.0,
                    None,
                ));
                items.push(self.item(
                    r,
                    Rect::new(130.0, 146.0, FW - 260.0, 398.0),
                    ItemKind::Summary,
                    0.10,
                    None,
                ));
            }
            _ if self.native_install => {
                items.push(self.item(r, Rect::new(0.0, 30.0, FW, 90.0), ItemKind::NativeHead, 0.0, None));
                items.push(self.item(r, Rect::new(40.0, 124.0, 880.0, 64.0), ItemKind::LinuxProgress, 0.1, None));
                items.push(self.item(r, Rect::new(40.0, 206.0, 880.0, 288.0), ItemKind::LinuxNote, 0.16, None));
            }
            _ => {
                items.push(self.item(
                    r,
                    Rect::new(FW / 2.0 - 70.0, 150.0, 140.0, 140.0),
                    ItemKind::DoneCheck,
                    0.0,
                    None,
                ));
                items.push(self.item(
                    r,
                    Rect::new(0.0, 320.0, FW, 120.0),
                    ItemKind::DoneText,
                    0.15,
                    None,
                ));
                if self.wsl_install {
                    items.push(self.item(
                        r,
                        Rect::new(FW / 2.0 - 280.0, 440.0, 560.0, 64.0),
                        ItemKind::LinuxProgress,
                        0.2,
                        None,
                    ));
                }
                if self.restart_shown {
                    items.push(self.item(r, Rect::new(FW / 2.0 - 190.0, 524.0, 200.0, 46.0), ItemKind::RestartBtn, 0.1, Some(Hit::Restart)));
                    items.push(self.item(r, Rect::new(FW / 2.0 + 30.0, 524.0, 160.0, 46.0), ItemKind::LaterBtn, 0.14, Some(Hit::Later)));
                }
            }
        }
        let mut page = Page {
            root,
            items,
            opacity: Animated::new(0.0, Curve::Spring(Spring::smooth(360.0))),
            x: Animated::new(0.0, Curve::Spring(Spring::smooth(420.0))),
            t: 0.0,
            leaving: false,
            carousel,
        };
        for i in 0..page.items.len() {
            self.draw_item(&mut page.items[i]);
        }
        page
    }

    fn draw_item(&self, it: &mut Item) {
        let s = self.s;
        let r = it.rect;
        let (w, h) = (self.px(r.w), self.px(r.h));
        let acc = self.accent();
        let desk = self.desk_accent();
        let gpu = &self.gpu;
        let choice = &self.choice;
        let mirage = &self.mirage;
        let launched = self.mirage_launched;
        let hover_c = Color::WHITE.with_alpha(0.06);
        let _ = it.layer.draw(gpu, w, h, s, |p| match it.kind {
            ItemKind::Hero => draw_brand_tile(p, 20.0, 14.0, 120.0),
            ItemKind::Title(t, sub) => {
                let big = r.h > 120.0;
                let ts = if big { 60.0 } else { 30.0 };
                p.text(t, 0.0, 0.0, r.w, ts * 1.4, ts, Weight::Bold, Align::Center, FG);
                let sw = if big { 640.0 } else { 800.0 };
                p.text_wrapped(sub, (r.w - sw).max(0.0) / 2.0, ts * 1.4 + 10.0, r.w.min(sw), r.h, if big { 19.5 } else { 16.5 }, Weight::Regular, Align::Center, DIM);
            }
            ItemKind::Feature(i) => {
                let (icon, title, desc, ready) = FEATURES[i];
                p.fill_rrect(0.0, 0.0, r.w, r.h, 18.0, CARD);
                p.stroke_rrect(0.0, 0.0, r.w, r.h, 18.0, CARD_BORDER, 1.0);
                p.fill_circle(36.0, 38.0, 20.0, acc.with_alpha(0.22));
                p.icon(icon, 26.0, 28.0, 20.0, acc.mix(Color::WHITE, 0.45));
                let badge = if ready { "Available now" } else { "Coming soon" };
                let (bw, _) = p.measure(badge, 11.5, Weight::Semibold);
                let bc = if ready { acc.with_alpha(0.28) } else { Color::WHITE.with_alpha(0.08) };
                p.fill_rrect(r.w - bw - 34.0, 22.0, bw + 18.0, 24.0, 12.0, bc);
                p.text(badge, r.w - bw - 34.0, 22.0, bw + 18.0, 24.0, 11.5, Weight::Semibold, Align::Center, if ready { FG } else { DIM });
                p.text(title, 18.0, 70.0, r.w - 36.0, 26.0, 16.5, Weight::Bold, Align::Leading, FG);
                p.text_wrapped(desc, 18.0, 100.0, r.w - 36.0, r.h - 104.0, 13.5, Weight::Regular, Align::Leading, DIM);
            }
            ItemKind::Label(t) => p.text(t, 0.0, 0.0, r.w, r.h, 14.0, Weight::Bold, Align::Leading, DIM),
            ItemKind::StyleCard(m) => {
                let sel = choice.style == m;
                p.fill_rrect(0.0, 0.0, r.w, r.h, 16.0, CARD);
                let (sw, sh) = (r.w - 24.0, 56.0);
                match m {
                    StyleMode::Light => p.fill_rrect(12.0, 12.0, sw, sh, 10.0, Color::hex(0xf2f2f5)),
                    StyleMode::Dark => p.fill_rrect(12.0, 12.0, sw, sh, 10.0, Color::hex(0x2a2a30)),
                    StyleMode::FollowSystem => {
                        p.fill_rrect(12.0, 12.0, sw, sh, 10.0, Color::hex(0xf2f2f5));
                        p.fill_rrect(12.0 + sw / 2.0, 12.0, sw / 2.0, sh, 10.0, Color::hex(0x2a2a30));
                        p.fill_rect(12.0 + sw / 2.0, 12.0, 10.0, sh, Color::hex(0x2a2a30));
                    }
                }
                p.fill_rrect(22.0, 24.0, sw * 0.5, 8.0, 4.0, desk);
                p.fill_rrect(22.0, 40.0, sw * 0.7, 6.0, 3.0, Color::hex(0x888890).with_alpha(0.7));
                p.text(style_label(m), 0.0, 76.0, r.w, 28.0, 14.0, Weight::Semibold, Align::Center, if sel { FG } else { DIM });
                if sel {
                    p.stroke_rrect(0.0, 0.0, r.w, r.h, 16.0, acc, 2.5);
                }
            }
            ItemKind::AccentDot(i) => {
                let c = accent_color(i);
                let sel = choice.accent == i;
                if sel {
                    p.fill_circle(r.w / 2.0, r.h / 2.0, r.w / 2.0, Color::WHITE.with_alpha(0.9));
                }
                p.fill_circle(r.w / 2.0, r.h / 2.0, r.w / 2.0 - if sel { 4.0 } else { 3.0 }, c);
                if sel {
                    p.icon("object-select", r.w / 2.0 - 8.0, r.h / 2.0 - 8.0, 16.0, Color::WHITE);
                }
            }
            ItemKind::Preview => {
                let dark = match choice.style {
                    StyleMode::Dark => true,
                    StyleMode::Light => false,
                    StyleMode::FollowSystem => sivix_platform::quick::dark_style(),
                };
                p.text("Preview", 0.0, 0.0, r.w, 24.0, 14.0, Weight::Bold, Align::Leading, DIM);
                draw_mini_desktop(p, 0.0, 32.0, r.w, r.h - 32.0, dark, desk, true);
            }
            ItemKind::TaskbarText => {
                p.text("STEP 5 OF 7", 0.0, 0.0, r.w, 20.0, 13.0, Weight::Bold, Align::Leading, acc);
                p.text("Your taskbar", 0.0, 28.0, r.w, 66.0, 50.0, Weight::Bold, Align::Leading, FG);
                p.text_wrapped(
                    "Sivix OS adds the GNOME top bar. Your own Mirage dock is the taskbar, and it's starting now.",
                    0.0, 108.0, r.w - 10.0, 80.0, 17.0, Weight::Regular, Align::Leading, DIM,
                );
            }
            ItemKind::TaskbarStatus => {
                let (title, sub, col) = match (mirage, launched) {
                    (MirageFound::Ok(_), true) => ("Mirage is running", "That is your dock, along the bottom of the preview.", Color::hex(0x57e389)),
                    (MirageFound::Ok(_), false) => ("Mirage is ready", "Click here to start it.", Color::hex(0xf6d32d)),
                    (MirageFound::WrongVersion(_), _) => ("A different Mirage build", "Not the one Sivix OS ships with. Click to pick another.", Color::hex(0xf6d32d)),
                    (MirageFound::NotFound, _) => ("Mirage not found", "Click to locate mirage.exe.", Color::hex(0xf6d32d)),
                };
                p.fill_rrect(0.0, 0.0, r.w, r.h, 18.0, col.with_alpha(0.12));
                p.stroke_rrect(0.0, 0.0, r.w, r.h, 18.0, col.with_alpha(0.38), 1.0);
                p.fill_circle(30.0, r.h / 2.0, 7.0, col);
                p.text(title, 54.0, 14.0, r.w - 70.0, 26.0, 17.0, Weight::Bold, Align::Leading, col.mix(Color::WHITE, 0.35));
                p.text_wrapped(sub, 54.0, 44.0, r.w - 70.0, 36.0, 13.0, Weight::Regular, Align::Leading, DIM);
            }
            ItemKind::TaskbarPreview => {
                let (m, pw, ph) = (36.0, r.w - 72.0, r.h - 72.0);
                p.soft_shadow(m, m, pw, ph, 14.0, Color::BLACK.with_alpha(0.55), 28.0);
                draw_mini_desktop(p, m, m, pw, ph, true, desk, false);
                // A window on the mock desktop, so the dock reads as part of a real one.
                let (wx, wy, ww, wh) = (m + pw * 0.09, m + ph * 0.17, pw * 0.52, ph * 0.48);
                p.soft_shadow(wx, wy, ww, wh, 10.0, Color::BLACK.with_alpha(0.4), 14.0);
                p.fill_rrect(wx, wy, ww, wh, 10.0, Color::hex(0x1f1f24));
                p.fill_rrect(wx, wy, ww, 22.0, 10.0, Color::hex(0x2a2a30));
                p.fill_rect(wx, wy + 12.0, ww, 10.0, Color::hex(0x2a2a30));
                p.text("Documents", wx, wy, ww, 22.0, 11.0, Weight::Semibold, Align::Center, Color::WHITE.with_alpha(0.85));
                p.fill_rect(wx, wy + 22.0, ww * 0.27, wh - 32.0, Color::hex(0x1a1a1f));
                for k in 0..4 {
                    p.fill_rrect(wx + 10.0, wy + 36.0 + k as f32 * 18.0, ww * 0.27 - 22.0 - k as f32 * 6.0, 7.0, 3.5, Color::WHITE.with_alpha(0.14));
                }
                let (lx, lw) = (wx + ww * 0.27 + 14.0, ww * 0.73 - 28.0);
                for (k, f) in [0.8_f32, 0.6, 0.7, 0.5, 0.62].into_iter().enumerate() {
                    p.fill_rrect(lx, wy + 36.0 + k as f32 * 20.0, lw * f, 8.0, 4.0, Color::WHITE.with_alpha(if k == 0 { 0.2 } else { 0.12 }));
                }
                // Label pointing at the dock.
                let (tw, _) = p.measure("Mirage dock", 11.5, Weight::Semibold);
                let (bx, by) = (m + pw / 2.0 - (tw + 22.0) / 2.0, m + ph - 86.0);
                p.fill_rrect(bx, by, tw + 22.0, 24.0, 12.0, Color::rgba8(20, 20, 24, 235));
                p.stroke_rrect(bx, by, tw + 22.0, 24.0, 12.0, Color::WHITE.with_alpha(0.16), 1.0);
                p.text("Mirage dock", bx, by, tw + 22.0, 24.0, 11.5, Weight::Semibold, Align::Center, FG);
            }
            ItemKind::Chip(i) => {
                p.fill_rrect(0.0, 0.0, r.w, r.h, 22.0, Color::rgba8(255, 255, 255, 20));
                p.stroke_rrect(0.0, 0.0, r.w, r.h, 22.0, Color::rgba8(255, 255, 255, 34), 1.0);
                let (iw, ih) = (r.w - 28.0, 92.0);
                let (title, sub) = match i {
                    0 => ("Top bar & Quick Settings", "Clock, Wi-Fi, sound, power"),
                    1 => ("Make it yours", "Style, accent and 4K wallpapers"),
                    2 => ("Your Mirage taskbar", "Magnification and Launchpad"),
                    _ => ("Settings & Files", "Revamped, coming soon"),
                };
                match i {
                    0 => draw_mini_desktop(p, 14.0, 14.0, iw, ih, true, desk, true),
                    2 => draw_mini_desktop(p, 14.0, 14.0, iw, ih, true, desk, false),
                    1 => p.fill_rrect_vgradient(14.0, 14.0, iw, ih, 12.0, Color::hex(0x62a0ea), Color::hex(0x9141ac)),
                    _ => {
                        p.fill_rrect(14.0, 14.0, iw, ih, 12.0, Color::WHITE.with_alpha(0.06));
                        p.icon("preferences-system", iw / 2.0 - 34.0, 14.0 + ih / 2.0 - 15.0, 30.0, FG);
                        p.icon("folder", iw / 2.0 + 14.0, 14.0 + ih / 2.0 - 15.0, 30.0, FG);
                    }
                }
                p.text(title, 16.0, 116.0, r.w - 32.0, 22.0, 15.0, Weight::Bold, Align::Leading, FG);
                p.text(sub, 16.0, 140.0, r.w - 32.0, 20.0, 12.5, Weight::Regular, Align::Leading, DIM);
            }
            ItemKind::SpeedCard(pr) => speed::draw_card(p, r, pr, choice.speed == Some(pr), acc),
            ItemKind::SpeedInfo(_) => speed::draw_info_button(p, r),
            ItemKind::SpeedNote => speed::draw_note(p, r),
            ItemKind::SpeedCompare => speed::draw_compare_button(p, r),
            ItemKind::WidgetCard(st) => {
                let sel = choice.widgets == Some(st);
                p.fill_rrect(0.0, 0.0, r.w, r.h, 18.0, if sel { acc.with_alpha(0.14) } else { CARD });
                p.stroke_rrect(0.0, 0.0, r.w, r.h, 18.0, if sel { acc } else { CARD_BORDER }, if sel { 2.5 } else { 1.0 });
                p.text(st.name(), 268.0, 34.0, r.w - 284.0, 30.0, 20.0, Weight::Bold, Align::Leading, FG);
                p.text_wrapped(st.blurb(), 268.0, 70.0, r.w - 288.0, 56.0, 14.0, Weight::Regular, Align::Leading, DIM);
                if sel {
                    p.fill_circle(r.w - 34.0, r.h - 34.0, 14.0, acc);
                    p.icon("object-select", r.w - 42.0, r.h - 42.0, 16.0, Color::WHITE);
                }
            }
            ItemKind::LookCard(look) => {
                let sel = choice.files == look;
                p.fill_rrect(0.0, 0.0, r.w, r.h, 18.0, if sel { acc.with_alpha(0.14) } else { CARD });
                p.stroke_rrect(0.0, 0.0, r.w, r.h, 18.0, if sel { acc } else { CARD_BORDER }, if sel { 2.5 } else { 1.0 });
                p.fill_rrect(12.0, 12.0, 276.0, 168.0, 12.0, Color::BLACK.with_alpha(0.25));
                // Radio, name, blurb.
                p.stroke_rrect(22.0, 200.0, 20.0, 20.0, 10.0, if sel { acc } else { Color::WHITE.with_alpha(0.35) }, 2.0);
                if sel {
                    p.fill_circle(32.0, 210.0, 5.0, acc);
                }
                p.text(look.label(), 52.0, 194.0, r.w - 64.0, 32.0, 19.0, Weight::Bold, Align::Leading, FG);
                p.text_wrapped(look.blurb(), 22.0, 236.0, r.w - 44.0, 84.0, 13.5, Weight::Regular, Align::Leading, DIM);
                if sel {
                    p.fill_circle(r.w - 30.0, 210.0, 12.0, acc);
                    p.icon("object-select", r.w - 38.0, 202.0, 16.0, Color::WHITE);
                }
            }
            ItemKind::FxCard(DragFx::Off) => {
                let sel = choice.drag == DragFx::Off;
                p.fill_rrect(0.0, 0.0, r.w, r.h, r.h / 2.0, if sel { acc.with_alpha(0.14) } else { CARD });
                p.stroke_rrect(0.0, 0.0, r.w, r.h, r.h / 2.0, if sel { acc } else { CARD_BORDER }, if sel { 2.5 } else { 1.0 });
                p.stroke_rrect(16.0, r.h / 2.0 - 9.0, 18.0, 18.0, 9.0, if sel { acc } else { Color::WHITE.with_alpha(0.35) }, 2.0);
                if sel {
                    p.fill_circle(25.0, r.h / 2.0, 4.5, acc);
                }
                p.text(DragFx::Off.label(), 46.0, 0.0, r.w - 56.0, r.h, 15.0, Weight::Medium, Align::Leading, FG);
            }
            ItemKind::FxCard(fx) => {
                let sel = choice.drag == fx;
                p.fill_rrect(0.0, 0.0, r.w, r.h, 18.0, if sel { acc.with_alpha(0.14) } else { CARD });
                p.stroke_rrect(0.0, 0.0, r.w, r.h, 18.0, if sel { acc } else { CARD_BORDER }, if sel { 2.5 } else { 1.0 });
                p.fill_rrect(12.0, 12.0, 190.0, 136.0, 12.0, Color::BLACK.with_alpha(0.25));
                p.stroke_rrect(18.0, 170.0, 18.0, 18.0, 9.0, if sel { acc } else { Color::WHITE.with_alpha(0.35) }, 2.0);
                if sel {
                    p.fill_circle(27.0, 179.0, 4.5, acc);
                }
                p.text(fx.label(), 44.0, 164.0, r.w - 54.0, 30.0, 16.0, Weight::Bold, Align::Leading, FG);
                p.text_wrapped(fx.blurb(), 18.0, 204.0, r.w - 36.0, 100.0, 13.0, Weight::Regular, Align::Leading, DIM);
            }
            ItemKind::DriveHead => {
                let name = choice.linux.title();
                p.text(&format!("Where should {name} go?"), 0.0, 0.0, r.w, 42.0, 30.0, Weight::Bold, Align::Center, FG);
                p.text("Pick a drive and how much of it Linux gets. Your files on it are not touched.", 0.0, 50.0, r.w, 24.0, 15.5, Weight::Regular, Align::Center, DIM);
            }
            ItemKind::DriveCard(_) => {
                // One row with a card per disk. Cards that can take Linux are selectable; the
                // rest say why not.
                let scan = self.shared.scan.lock().unwrap().clone();
                let drives: Vec<sivix_dualboot::probe::Drive> = scan.as_ref().map(|s| s.drives.iter().take(4).cloned().collect()).unwrap_or_default();
                let more = scan.as_ref().map(|s| s.drives.len().saturating_sub(4)).unwrap_or(0);
                let n = drives.len().max(1);
                let cw = ((r.w - 20.0 * (n as f32 - 1.0)) / n as f32).min(430.0);
                // Cuts a name short with "…" so it never runs into what is beside it.
                let fit = |t: &str, w: f32, size: f32, weight: Weight| -> String {
                    let mut out = t.to_string();
                    while out.chars().count() > 1 && p.measure(&out, size, weight).0 > w {
                        out.pop();
                        while out.ends_with(' ') {
                            out.pop();
                        }
                        if p.measure(&format!("{out}…"), size, weight).0 <= w {
                            return format!("{out}…");
                        }
                    }
                    out
                };
                if drives.is_empty() {
                    p.fill_rrect(0.0, 0.0, cw, r.h, 14.0, CARD);
                    p.stroke_rrect(0.0, 0.0, cw, r.h, 14.0, CARD_BORDER, 1.0);
                    let t = if scan.is_some() { "No drives could be read" } else { "Looking at your drives…" };
                    p.text(t, 16.0, 12.0, cw - 32.0, 24.0, 15.0, Weight::Semibold, Align::Leading, FG.with_alpha(0.8));
                }
                for (k, d) in drives.iter().enumerate() {
                    let ox = k as f32 * (cw + 20.0);
                    let why = d.why_not();
                    let offered = why.is_none();
                    let sel = offered && k == choice.drive;
                    p.fill_rrect(ox, 0.0, cw, r.h, 14.0, if sel { acc.with_alpha(0.16) } else { CARD });
                    p.stroke_rrect(ox, 0.0, cw, r.h, 14.0, if sel { acc } else { CARD_BORDER }, if sel { 2.0 } else { 1.0 });
                    let a = if offered { 1.0 } else { 0.55 };
                    let name = if d.name.is_empty() { "Disk".to_string() } else { d.name.clone() };
                    p.text(&fit(&name, cw - 32.0, 15.0, Weight::Semibold), ox + 16.0, 12.0, cw - 32.0, 24.0, 15.0, Weight::Semibold, Align::Leading, FG.with_alpha(a));
                    let kind = if d.system { "Windows drive".to_string() } else if d.external() { "External".to_string() } else { "Internal".to_string() };
                    let line = format!("{kind}, {}", d.letters());
                    p.text(&fit(&line, cw - 100.0, 12.0, Weight::Regular), ox + 16.0, 38.0, cw - 100.0, 18.0, 12.0, Weight::Regular, Align::Leading, DIM);
                    p.text(&fmt_gb(d.size), ox + cw - 84.0, 38.0, 68.0, 18.0, 12.0, Weight::Medium, Align::Trailing, DIM);
                    match (d.pick(), &why) {
                        (Some(v), None) => {
                            let frac = if v.size > 0 { (v.size - v.free.min(v.size)) as f32 / v.size as f32 } else { 0.0 };
                            p.fill_rrect(ox + 16.0, 62.0, cw - 32.0, 8.0, 4.0, Color::WHITE.with_alpha(0.12));
                            p.fill_rrect(ox + 16.0, 62.0, ((cw - 32.0) * frac).max(8.0), 8.0, 4.0, acc);
                            let t = format!("{} free on {}:", fmt_gb(v.free), v.letter.to_ascii_uppercase());
                            p.text(&fit(&t, cw - 70.0, 11.5, Weight::Regular), ox + 16.0, 76.0, cw - 70.0, 18.0, 11.5, Weight::Regular, Align::Leading, DIM);
                            if sel {
                                p.fill_circle(ox + cw - 26.0, r.h - 24.0, 10.0, acc);
                                p.icon("object-select", ox + cw - 33.0, r.h - 31.0, 14.0, Color::WHITE);
                            }
                        }
                        (_, Some(w)) => {
                            p.fill_rrect(ox + 16.0, r.h - 36.0, cw - 32.0, 22.0, 11.0, Color::WHITE.with_alpha(0.10));
                            p.text(&fit(w, cw - 44.0, 11.5, Weight::Medium), ox + 16.0, r.h - 36.0, cw - 32.0, 22.0, 11.5, Weight::Medium, Align::Center, Color::WHITE.with_alpha(0.7));
                        }
                        _ => {}
                    }
                }
                if more > 0 {
                    p.text(&format!("+{more} more not shown"), r.w - 200.0, r.h - 16.0, 200.0, 16.0, 11.0, Weight::Regular, Align::Trailing, DIM);
                }
            }
            ItemKind::DrivePanel => {
                p.fill_rrect(0.0, 0.0, r.w, r.h, 16.0, Color::BLACK.with_alpha(0.28));
                p.stroke_rrect(0.0, 0.0, r.w, r.h, 16.0, CARD_BORDER, 1.0);
                p.text("HOW THIS DRIVE WILL BE SHARED OUT", 24.0, 14.0, 500.0, 18.0, 11.0, Weight::Semibold, Align::Leading, Color::WHITE.with_alpha(0.5));
                let name = choice.linux.title();
                let scan = self.shared.scan.lock().unwrap().clone();
                let msg = match (&scan, self.nums()) {
                    (None, _) => Some("Looking at your drives…".to_string()),
                    (Some(_), None) => Some("None of your drives can take Linux from here. You can add it later from Settings → Linux.".to_string()),
                    (Some(_), Some(n)) if !n.fits => Some(format!(
                        "There isn't enough free space on {}: for {name}. It needs at least {} GB, and the drive keeps 20 GB free for itself. Pick another drive above, or free up some space.",
                        n.letter, n.min
                    )),
                    _ => None,
                };
                if let Some(m) = msg {
                    p.text_wrapped(&m, 24.0, 120.0, r.w - 48.0, 100.0, 15.0, Weight::Regular, Align::Center, DIM);
                } else if let Some(n) = self.nums() {
                    let gb = self.linux_gb(&n);
                    let keep = n.total.saturating_sub(n.used + gb + n.shared);
                    let (bx, by, bw, bh) = (24.0_f32, 40.0_f32, r.w - 48.0, 44.0_f32);
                    let w_of = |g: u64| bw * g as f32 / n.total.max(1) as f32;
                    let (wu, ws, wl) = (w_of(n.used), w_of(n.shared), w_of(gb));
                    let used_c = Color::hex(0x5b5560);
                    let shared_c = Color::hex(0x2f7be0);
                    p.fill_rrect(bx, by, bw, bh, 10.0, Color::WHITE.with_alpha(0.12));
                    p.fill_rrect(bx, by, wu.max(12.0), bh, 10.0, used_c);
                    p.fill_rect(bx + wu.max(12.0) - 10.0, by, 10.0, bh, used_c);
                    let lx = bx + bw - wl;
                    if n.shared > 0 {
                        p.fill_rect(lx - ws, by, ws, bh, shared_c);
                    }
                    p.fill_rrect(lx, by, wl.max(12.0), bh, 10.0, acc);
                    p.fill_rect(lx, by, 10.0, bh, acc);
                    p.text(&format!("{}: {} GB", n.letter, n.used), bx + 12.0, by, wu.max(0.0), bh, 12.0, Weight::Semibold, Align::Leading, FG);
                    if wl > 110.0 {
                        p.text(&format!("{} {} GB", name.split(' ').next().unwrap_or("Linux"), gb), lx + 12.0, by, wl - 12.0, bh, 13.0, Weight::Bold, Align::Leading, FG);
                    }
                    if w_of(keep) > 90.0 {
                        p.text(&format!("{keep} GB free"), bx + wu + 10.0, by, w_of(keep) - 10.0, bh, 12.0, Weight::Regular, Align::Leading, Color::WHITE.with_alpha(0.7));
                    }
                    // Legend.
                    let mut lxp = 24.0;
                    for (c, t) in [
                        (used_c, "In use now"),
                        (Color::WHITE.with_alpha(0.12), "Stays free on the drive"),
                        (shared_c, "Shared folder"),
                        (acc, name.split(' ').next().unwrap_or("Linux")),
                    ] {
                        p.fill_rrect(lxp, 94.0, 9.0, 9.0, 2.0, c);
                        let (tw, _) = p.measure(t, 11.5, Weight::Regular);
                        p.text(t, lxp + 15.0, 90.0, tw + 4.0, 18.0, 11.5, Weight::Regular, Align::Leading, Color::WHITE.with_alpha(0.6));
                        lxp += 15.0 + tw + 24.0;
                    }
                    // The number the slider sets.
                    p.text(&format!("Space for {}", name.split(' ').next().unwrap_or("Linux")), 24.0, 116.0, 190.0, 18.0, 12.0, Weight::Regular, Align::Leading, Color::WHITE.with_alpha(0.55));
                    p.text(&format!("{gb} GB"), 24.0, 134.0, 190.0, 44.0, 32.0, Weight::Bold, Align::Leading, FG);
                    p.text(&format!("{} GB least", n.min), 230.0 - 40.0, 168.0, 200.0, 16.0, 11.5, Weight::Regular, Align::Leading, Color::WHITE.with_alpha(0.5));
                    p.text(&format!("{} GB most", n.max), 230.0 + 500.0 - 200.0 - 40.0, 168.0, 200.0, 16.0, 11.5, Weight::Regular, Align::Trailing, Color::WHITE.with_alpha(0.5));
                    // Summary.
                    let tail = if n.shared > 0 { format!(", and {} GB is shared.", n.shared) } else { ".".to_string() };
                    p.text(&format!("{}: keeps {keep} GB free, {} gets {gb} GB{tail}", n.letter, name.split(' ').next().unwrap_or("Linux")), 24.0, 270.0, r.w - 48.0, 22.0, 13.5, Weight::Medium, Align::Leading, Color::WHITE.with_alpha(0.85));
                    p.text("Nothing changes until you press Start on the last page.", 24.0, 292.0, r.w - 48.0, 20.0, 12.0, Weight::Regular, Align::Leading, Color::WHITE.with_alpha(0.5));
                }
            }
            ItemKind::DriveSlider => {
                if let Some(n) = self.nums().filter(|n| n.fits) {
                    let gb = self.linux_gb(&n);
                    let f = if n.max > n.min { (gb - n.min) as f32 / (n.max - n.min) as f32 } else { 1.0 };
                    let cx = 11.0 + f * (r.w - 22.0);
                    p.fill_rrect(0.0, r.h / 2.0 - 3.0, r.w, 6.0, 3.0, Color::WHITE.with_alpha(0.16));
                    p.fill_rrect(0.0, r.h / 2.0 - 3.0, cx.max(6.0), 6.0, 3.0, acc);
                    p.fill_circle(cx, r.h / 2.0, 11.0, acc);
                    p.fill_circle(cx, r.h / 2.0, 7.0, Color::WHITE);
                }
            }
            ItemKind::SizeChip(_) if self.nums().filter(|n| n.fits).is_none() => {}
            ItemKind::SizeChip(sz) => {
                let (label, rec) = match sz {
                    Sz::Least => ("Least", false),
                    Sz::Rec => ("Recommended", true),
                    Sz::Most => ("Most", false),
                };
                p.fill_rrect(0.0, 0.0, r.w, r.h, 13.0, if rec { acc.with_alpha(0.3) } else { Color::WHITE.with_alpha(0.10) });
                if rec {
                    p.stroke_rrect(0.0, 0.0, r.w, r.h, 13.0, acc, 1.0);
                }
                p.text(label, 0.0, 0.0, r.w, r.h, 12.5, Weight::Medium, Align::Center, FG);
            }
            ItemKind::SharedRow => {
                p.fill_rrect(0.0, 0.0, r.w, r.h, 12.0, CARD);
                p.stroke_rrect(0.0, 0.0, r.w, r.h, 12.0, CARD_BORDER, 1.0);
                let on = choice.shared;
                p.fill_rrect(14.0, r.h / 2.0 - 11.0, 38.0, 22.0, 11.0, if on { acc } else { Color::WHITE.with_alpha(0.2) });
                p.fill_circle(if on { 41.0 } else { 25.0 }, r.h / 2.0, 8.0, Color::WHITE);
                p.text(&format!("Shared folder, {SHARED_GB} GB"), 66.0, 8.0, r.w - 80.0, 22.0, 14.0, Weight::Semibold, Align::Leading, FG);
                p.text("The one place both Windows and Linux can read and write. Everything else is read-only from the other side.", 66.0, 30.0, r.w - 80.0, 18.0, 12.0, Weight::Regular, Align::Leading, DIM);
            }
            ItemKind::NativeHead => {
                let busy = !self.shared.linux_done.load(Ordering::Acquire);
                let failed = self.shared.linux_failed.load(Ordering::Acquire);
                let name = choice.linux.title();
                let practice = self.base.dualboot_dry_run;
                let title = if failed {
                    "Linux couldn't be set up".to_string()
                } else if busy {
                    format!("Getting {name} ready")
                } else if practice {
                    "Practice run complete".to_string()
                } else {
                    "Installer prepared".to_string()
                };
                p.text(&title, 0.0, 0.0, r.w, 48.0, 34.0, Weight::Bold, Align::Center, FG);
                let sub = if failed {
                    "Check the install error and logs before trying again from Settings → Linux."
                } else if busy {
                    "Downloading and checking the installer. While you wait, here is how switching will work."
                } else if practice {
                    "Linux was not installed. No drive changes were made."
                } else {
                    "Linux is not ready until its installer finishes."
                };
                p.text(sub, 0.0, 54.0, r.w, 24.0, 15.5, Weight::Regular, Align::Center, DIM);
            }
            ItemKind::LinuxCard(l) => {
                let sel = choice.linux == l;
                p.fill_rrect(0.0, 0.0, r.w, r.h, 16.0, if sel { acc.with_alpha(0.16) } else { CARD });
                p.stroke_rrect(0.0, 0.0, r.w, r.h, 16.0, if sel { acc } else { CARD_BORDER }, if sel { 2.5 } else { 1.0 });
                p.stroke_rrect(16.0, 16.0, 18.0, 18.0, 9.0, if sel { acc } else { Color::WHITE.with_alpha(0.35) }, 2.0);
                if sel {
                    p.fill_circle(25.0, 25.0, 4.5, acc);
                }
                p.text(l.title(), 44.0, 12.0, r.w - 56.0, 26.0, 16.0, Weight::Bold, Align::Leading, FG);
                p.text_wrapped(l.blurb(), 16.0, 44.0, r.w - 32.0, 52.0, 12.5, Weight::Regular, Align::Leading, DIM);
                p.fill_rrect(16.0, r.h - 34.0, 170.0, 22.0, 11.0, Color::WHITE.with_alpha(0.10));
                p.text(&l.size(), 16.0, r.h - 34.0, 170.0, 22.0, 11.5, Weight::Medium, Align::Center, Color::WHITE.with_alpha(0.85));
            }
            ItemKind::LinuxNote => {
                if choice.linux == Linux::No {
                    p.fill_rrect(0.0, 0.0, r.w, 74.0, 16.0, CARD);
                    p.fill_circle(34.0, 37.0, 16.0, acc);
                    p.text("?", 18.0, 21.0, 32.0, 32.0, 16.0, Weight::Bold, Align::Center, Color::WHITE);
                    p.text_wrapped(
                        "How it works: Linux is installed on its own partition, not in a virtual machine, so it gets all of your PC's power. Switching hibernates one system and starts the other, and each comes back exactly as you left it. Setup changes nothing on your drive: afterwards you see exactly what will change and confirm it.",
                        66.0, 12.0, r.w - 84.0, 60.0, 13.0, Weight::Regular, Align::Leading, Color::WHITE.with_alpha(0.8));
                } else {
                    draw_linux_demo(p, r.w, r.h, acc, choice.linux);
                }
            }
            ItemKind::FxNote => {
                p.text("You can change this any time in Settings, under Windows.", 0.0, 0.0, r.w, r.h, 14.5, Weight::Regular, Align::Center, DIM);
            }
            ItemKind::LookNote => {
                p.text("You can change this any time in Settings, under Files.", 0.0, 0.0, r.w, r.h, 14.5, Weight::Regular, Align::Center, DIM);
            }
            ItemKind::Summary => {
                p.fill_rrect(0.0, 0.0, r.w, r.h, 20.0, CARD);
                p.stroke_rrect(0.0, 0.0, r.w, r.h, 20.0, CARD_BORDER, 1.0);
                let taskbar = if matches!(mirage, MirageFound::Ok(_)) {
                    "Mirage dock replaces the Windows taskbar; Sivix OS adds a top bar. Your files aren't touched.".to_string()
                } else {
                    "Mirage dock (not found yet — the Windows taskbar stays until it is)".to_string()
                };
                let accent_name = {
                    let n = ACCENTS[choice.accent].0;
                    let mut c = n.chars();
                    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
                };
                let wallpaper = match choice.wallpaper {
                    Some(i) => format!("{} (4K, from Sivix OS)", sivix_wallpapers::DESIGNS[i].name),
                    None => "Keep my current wallpaper".to_string(),
                };
                let speed_row = match choice.speed {
                    Some(pr) => {
                        let (a, t) = sivix_debloat::counts(pr);
                        format!("{}: removes {a} apps and makes {t} tweaks. A restore point is made first.", pr.name())
                    }
                    None => "Not changing anything. Windows stays exactly as it is.".to_string(),
                };
                let widgets_row = match choice.widgets {
                    Some(st) => format!("{} widgets on your desktop: clock, weather, calendar, PC stats, media and a note.", st.name()),
                    None => "No desktop widgets. You can add them later in Settings.".to_string(),
                };
                let rows: [(&str, &str, String); 7] = [
                    ("color-select", "Look", format!("{} style, {} accent. Files: {}. Dragging: {}.", style_label(choice.style), accent_name, choice.files.label(), choice.drag.label())),
                    ("image-x-generic", "Wallpaper", wallpaper),
                    ("view-dual", "Taskbar", taskbar),
                    ("power-profile-performance", "Speed and cleanup", speed_row),
                    ("view-grid", "Widgets", widgets_row),
                    ("computer", "Linux", match choice.linux {
                        Linux::No => "Windows only. You can add Linux later in Settings.".to_string(),
                        l => {
                            let sized = match self.nums().filter(|n| n.fits) {
                                Some(n) => {
                                    let gb = self.linux_gb(&n);
                                    let sh = if n.shared > 0 { format!(", plus {} GB shared", n.shared) } else { String::new() };
                                    format!("{gb} GB of drive {}:{sh}", n.letter)
                                }
                                None => "its own partition (the drive couldn't be read, so nothing will start)".to_string(),
                            };
                            let mode = if self.base.dualboot_dry_run {
                                "Practice mode is on, so your drive is not changed yet."
                            } else {
                                "Windows shrinks and the PC restarts into the installer."
                            };
                            format!("{}: {sized}. Start downloads it ({}). {mode}", l.title(), l.size().to_lowercase().replace("about ", "about "))
                        }
                    }),
                    ("edit-undo", "Undo any time", "Settings → Sivix desktop → Undo changes puts the speed settings back. SivixOS.exe --restore brings back the Windows taskbar and your wallpaper.".into()),
                ];
                for (i, (icon, t, d)) in rows.iter().enumerate() {
                    let y = 12.0 + i as f32 * 54.0;
                    p.fill_circle(42.0, y + 24.0, 20.0, acc.with_alpha(0.22));
                    p.icon(icon, 32.0, y + 14.0, 20.0, acc.mix(Color::WHITE, 0.45));
                    p.text(t, 78.0, y, r.w - 100.0, 24.0, 15.5, Weight::Bold, Align::Leading, FG);
                    p.text_wrapped(d, 78.0, y + 24.0, r.w - 100.0, 36.0, 13.0, Weight::Regular, Align::Leading, DIM);
                }
            }
            ItemKind::WallpaperTile(Some(i)) => {
                let sel = choice.wallpaper == Some(i);
                let (tw, th) = (THUMB_W, THUMB_H);
                let thumbs = self.shared.thumbs.lock().unwrap();
                match thumbs.get(i).and_then(|t| t.as_ref()) {
                    Some((pw, ph, px)) => {

                        if let Some(b) = p.create_bitmap(*pw, *ph, px) {
                            p.image_rounded(&b, *pw, *ph, 0.0, 0.0, tw, th, 14.0);
                        }
                    }
                    None => p.fill_rrect(0.0, 0.0, tw, th, 14.0, CARD),
                }
                drop(thumbs);
                if sel {
                    p.stroke_rrect(0.0, 0.0, tw, th, 14.0, acc, 3.0);
                    p.fill_circle(tw - 18.0, 18.0, 12.0, acc);
                    p.icon("object-select", tw - 26.0, 10.0, 16.0, Color::WHITE);
                }
                let d = sivix_wallpapers::DESIGNS[i];
                p.text(d.name, 0.0, th + 8.0, tw, 24.0, 14.0, if sel { Weight::Bold } else { Weight::Semibold }, Align::Center, if sel { FG } else { DIM });
            }
            ItemKind::WallpaperTile(None) => {
                let sel = choice.wallpaper.is_none();
                p.fill_rrect(0.0, 0.0, r.w, r.h, r.h / 2.0, if sel { acc.with_alpha(0.25) } else { Color::WHITE.with_alpha(0.08) });
                if sel {
                    p.stroke_rrect(0.0, 0.0, r.w, r.h, r.h / 2.0, acc, 2.0);
                }
                p.text("Keep my current wallpaper", 0.0, 0.0, r.w, r.h, 14.0, Weight::Semibold, Align::Center, FG);
            }
            ItemKind::RestartBtn => {
                p.fill_rrect(0.0, 0.0, r.w, r.h, 14.0, acc);
                p.text("Restart now", 0.0, 0.0, r.w, r.h, 15.5, Weight::Bold, Align::Center, Color::WHITE);
            }
            ItemKind::LaterBtn => {
                p.fill_rrect(0.0, 0.0, r.w, r.h, 14.0, Color::WHITE.with_alpha(0.10));
                p.text("Later", 0.0, 0.0, r.w, r.h, 15.5, Weight::Medium, Align::Center, FG);
            }
            ItemKind::LinuxProgress => {
                let (pct, estimated, msg) = self.shared.linux.lock().unwrap().clone();
                let done = self.shared.linux_done.load(Ordering::Acquire);
                let bw = r.w;
                p.fill_rrect(0.0, 0.0, bw, 10.0, 5.0, Color::WHITE.with_alpha(0.10));
                let fw = (bw * pct.unwrap_or(0).min(100) as f32 / 100.0).max(10.0);
                p.fill_rrect(0.0, 0.0, fw, 10.0, 5.0, acc);
                if !done {
                    // A soft glint sweeping along the filled part, so it never looks stuck.
                    let t = (now_seconds() * 0.6).fract() as f32;
                    let gx = -60.0 + t * (fw + 60.0);
                    p.push_clip(0.0, 0.0, fw, 10.0);
                    p.fill_rrect(gx, 0.0, 60.0, 10.0, 5.0, Color::WHITE.with_alpha(0.35));
                    p.pop_clip();
                }
                let line = if msg.is_empty() { "Preparing Linux".to_string() } else { msg };
                p.text(&line, 0.0, 22.0, bw - 60.0, 24.0, 14.5, Weight::Medium, Align::Leading, FG);
                let label = match pct {
                    Some(n) if estimated => format!("~{n}%"),
                    Some(n) => format!("{n}%"),
                    None => "—".to_string(),
                };
                p.text(&label, bw - 60.0, 22.0, 60.0, 24.0, 14.5, Weight::Bold, Align::Trailing, DIM);
            }
            ItemKind::DoneCheck => {
                p.fill_circle(r.w / 2.0, r.h / 2.0, r.w / 2.0 - 6.0, acc);
                p.icon("object-select", r.w / 2.0 - 28.0, r.h / 2.0 - 28.0, 56.0, Color::WHITE);
            }
            ItemKind::DoneText => {
                let linux_busy = !self.shared.linux_done.load(Ordering::Acquire);
                let restart = self.shared.linux_restart.load(Ordering::Acquire);
                let title = if restart { "Restart to finish Linux" } else if linux_busy { "Setting up Linux" } else { "You're all set" };
                p.text(title, 0.0, 0.0, r.w, 56.0, 40.0, Weight::Bold, Align::Center, FG);
                let busy = choice.speed.is_some() && !self.shared.speed_done.load(Ordering::Acquire);
                let line = if restart {
                    match self.restart_at {
                        Some(t) => format!(
                            "Restarting in {} seconds. Linux finishes by itself after you sign in.",
                            (t - now_seconds()).ceil().max(0.0) as i32
                        ),
                        None => "Restarting… Linux finishes by itself after you sign in.".to_string(),
                    }
                } else if linux_busy {
                    "Allow the administrator prompt. You can leave this running; it takes a while.".to_string()
                } else if busy {
                    "Tidying up Windows… allow the administrator prompt, then give it a minute.".to_string()
                } else {
                    "Sivix OS is starting…".to_string()
                };
                p.text(&line, 0.0, 62.0, r.w, 28.0, 16.5, Weight::Regular, Align::Center, DIM);
            }
        });
        if let Some(hv) = &mut it.hover {
            let radius = match it.kind {
                ItemKind::AccentDot(_) => r.w / 2.0,
                ItemKind::TaskbarStatus => 18.0,
                ItemKind::SpeedInfo(_) | ItemKind::SpeedCompare => r.h / 2.0,
                ItemKind::SpeedCard(_) | ItemKind::WidgetCard(_) | ItemKind::LookCard(_) => 18.0,
                ItemKind::FxCard(DragFx::Off) => r.h / 2.0,
                ItemKind::FxCard(_) | ItemKind::LinuxCard(_) => 18.0,
                ItemKind::RestartBtn | ItemKind::LaterBtn => 14.0,
                ItemKind::SizeChip(_) => 13.0,
                ItemKind::SharedRow => 12.0,
                ItemKind::WallpaperTile(None) => r.h / 2.0,
                ItemKind::WallpaperTile(Some(_)) => 14.0,
                _ => 16.0,
            };
            hv.draw_rrect(gpu, Rect::new(0.0, 0.0, r.w, r.h), radius, hover_c, s);
        }
    }

    fn show_page(&mut self, idx: usize, dir: f32) {
        for p in &mut self.pages {
            if !p.leaving {
                p.leaving = true;
                p.opacity.set_target(0.0);
                p.x.set_target(-60.0 * dir);
            }
        }
        self.page = idx;
        if idx == 4 {
            crate::bundled::ensure_installed(self.mirage_hash);
            self.mirage = detect_mirage(self.mirage_hash, None);
            self.start_mirage();
        }
        let mut page = self.build_page(idx);
        page.x.snap(60.0 * dir);
        page.opacity.snap(0.0);
        page.opacity.set_target(1.0);
        page.x.set_target(0.0);
        self.pages.push(page);
        // Chrome follows the page.
        let glow = [
            (0.5, 0.25),
            (0.2, 0.35),
            (0.78, 0.4),
            (0.5, 0.15),
            (0.5, 0.75),
            (0.5, 0.3),
            (0.5, 0.4),
            (0.5, 0.45),
            (0.5, 0.4),
            (0.5, 0.35),
            (0.5, 0.3),
            (0.5, 0.4),
        ];
        let (gx, gy) = glow[idx.min(glow.len() - 1)];
        self.glow_x.set_target(gx);
        self.glow_y.set_target(gy);
        self.pill_x.set_target(
            self.fx + cap_x() + 24.0 + DOT_GAP / 2.0 + idx.min(PAGES - 1) as f32 * DOT_GAP - 12.0,
        );
        let done = idx >= PAGES;
        self.capsule_op.set_target(if done { 0.0 } else { 1.0 });
        self.back
            .visible
            .set_target(if idx == 0 || done { 0.0 } else { 1.0 });
        self.skip
            .visible
            .set_target(if idx >= PAGES - 1 || idx == 4 {
                0.0
            } else {
                1.0
            });
        self.next.visible.set_target(if done { 0.0 } else { 1.0 });
        if self.next.label != self.next_label() || self.skip.label != self.skip_label() {
            self.draw_buttons();
        }
        self.hover = None;
        self.kick();
    }

    fn redraw_selection(&mut self) {
        let Some(pos) = self.pages.iter().rposition(|p| !p.leaving) else {
            return;
        };
        let mut page = self.pages.remove(pos);
        for it in &mut page.items {
            if matches!(
                it.kind,
                ItemKind::StyleCard(_)
                    | ItemKind::AccentDot(_)
                    | ItemKind::Preview
                    | ItemKind::TaskbarStatus
                    | ItemKind::WallpaperTile(_)
                    | ItemKind::Feature(_)
                    | ItemKind::SpeedCard(_)
                    | ItemKind::WidgetCard(_)
                    | ItemKind::LookCard(_)
                    | ItemKind::FxCard(_)
                    | ItemKind::LinuxCard(_)
                    | ItemKind::LinuxNote
                    | ItemKind::DriveCard(_)
                    | ItemKind::DrivePanel
                    | ItemKind::DriveSlider
                    | ItemKind::SizeChip(_)
                    | ItemKind::SharedRow
                    | ItemKind::NativeHead
                    | ItemKind::DoneText
                    | ItemKind::LinuxProgress
            ) {
                self.draw_item(it);
                if it.kind == ItemKind::Preview {
                    // A quick dip-and-rise reads as a cross-fade to the new look.
                    it.appear.snap(0.55);
                    it.appear.set_target(1.0);
                }
            }
        }
        self.pages.insert(pos, page);
        self.kick();
    }

    /// Repaint just the looping Linux picture.
    fn redraw_linux_demo(&mut self) {
        let Some(pos) = self.pages.iter().rposition(|p| !p.leaving) else {
            return;
        };
        let mut page = self.pages.remove(pos);
        for it in &mut page.items {
            if it.kind == ItemKind::LinuxNote {
                self.draw_item(it);
            }
        }
        self.pages.insert(pos, page);
    }

    // --- Actions ----------------------------------------------------------------------

    fn go_next(&mut self) {
        if self.finishing {
            return;
        }
        if self.page == 6 && !self.widgets_picking {
            // "Add widgets": now choose a look.
            self.widgets_picking = true;
            self.choice.widgets.get_or_insert(WidgetStyle::Glass);
            self.show_page(6, 1.0);
        } else if self.page + 1 < PAGES {
            let mut n = self.page + 1;
            if n == 10 && self.choice.linux == Linux::No {
                n = 11; // no drive to choose when there is no Linux
            }
            self.show_page(n, 1.0);
        } else {
            self.finish();
        }
    }

    fn go_back(&mut self) {
        if self.page == 6 && self.widgets_picking && !self.finishing {
            self.widgets_picking = false;
            self.show_page(6, -1.0);
        } else if self.page > 0 && !self.finishing {
            if self.page == 7 {
                // Back from the summary lands on the look you picked, if you did.
                self.widgets_picking = self.choice.widgets.is_some();
            }
            let mut n = self.page - 1;
            if n == 10 && self.choice.linux == Linux::No {
                n = 9;
            }
            self.show_page(n, -1.0);
        }
    }

    fn skip(&mut self) {
        // "Skip" moves on without applying this page's choices.
        match self.page {
            2 => {
                self.choice.style = self.base.appearance.style;
                self.choice.accent = accent_index(self.base.appearance.accent);
                self.restyle_accent();
            }
            3 => {
                self.choice.wallpaper = None;
                self.show_wall(None);
            }
            5 => self.choice.speed = None,
            6 => {
                self.choice.widgets = None;
                self.widgets_picking = false;
                self.show_page(7, 1.0);
                return;
            }
            7 => self.choice.files = self.base.files_look,
            8 => self.choice.drag = self.base.drag_fx,
            9 | 10 => self.choice.linux = Linux::No,
            _ => {}
        }
        self.go_next();
    }

    fn restyle_accent(&mut self) {
        self.draw_glow();
        self.glow_level.snap(0.6);
        self.glow_level.set_target(1.0);
        self.draw_pill();
        self.draw_buttons();
        self.redraw_selection();
    }

    fn finish(&mut self) {
        self.finishing = true;
        let mut cfg = self.base.clone();
        cfg.appearance.style = self.choice.style;
        cfg.appearance.accent = accent_enum(self.choice.accent);
        cfg.setup_done = true;
        cfg.files_look = self.choice.files;
        cfg.drag_fx = self.choice.drag;
        cfg.widgets.enabled = self.choice.widgets.is_some();
        if let Some(st) = self.choice.widgets {
            cfg.widgets.style = st;
        }
        {
            if let MirageFound::Ok(src) = &self.mirage {
                let dest = sivix_core::mirage_exe_path();
                if *src != dest {
                    if let Some(d) = dest.parent() {
                        let _ = std::fs::create_dir_all(d);
                    }
                    match std::fs::copy(src, &dest) {
                        Ok(_) => log::line("setup: copied Mirage into the Sivix OS folder"),
                        Err(e) => log::line(&format!("setup: couldn't copy Mirage: {e}")),
                    }
                }
            }
        }
        if let Some(i) = self.choice.wallpaper {
            let design = sivix_wallpapers::DESIGNS[i];
            // Remember what was there, once (a re-run keeps the original), so Undo can
            // put the user's own wallpaper back.
            if cfg.appearance.previous_wallpapers.is_empty() {
                cfg.appearance.previous_wallpapers = sivix_platform::wallpaper::current();
                cfg.appearance.previous_jpeg_quality =
                    Some(sivix_platform::wallpaper::jpeg_import_quality());
            }
            cfg.appearance.wallpaper = Some(design.id.to_string());
            self.apply_wallpaper(design.id);
        } else {
            self.shared.applied.store(true, Ordering::Release);
        }
        match self.choice.speed {
            Some(preset) => self.apply_speed(preset),
            None => self.shared.speed_done.store(true, Ordering::Release),
        }
        cfg.save();
        // Linux on its own partition: the drive and size were chosen on their page, and
        // pressing Start begins the download here, with the progress on the next screen. Real
        // changes to the drive still need practice mode off and an administrator prompt.
        let mut native_started = false;
        if let Some(distro) = self.choice.linux.distro() {
            let mut c = Config::load();
            c.linux_wsl = false;
            c.save();
            match self.nums().filter(|n| n.fits) {
                Some(n) => {
                    let gb = self.linux_gb(&n);
                    self.install_native(distro.id, gb, n.shared, n.letter.clone());
                    native_started = true;
                }
                None => log::line("setup: Linux was chosen but the drive couldn't be read or has too little room; nothing started"),
            }
        }
        if !native_started {
            self.shared.linux_done.store(true, Ordering::Release);
        }
        log::line("setup: finished");
        self.outcome = Some(Outcome::Finished(Box::new(cfg)));
        self.show_page(PAGES, 1.0);
    }

    fn cancel(&mut self) {
        self.outcome = Some(Outcome::Cancelled);
        unsafe { PostQuitMessage(0) };
    }

    fn act(&mut self, h: Hit) {
        match h {
            Hit::Next => self.go_next(),
            Hit::Back => self.go_back(),
            Hit::Skip => self.skip(),
            Hit::Style(m) => {
                self.choice.style = m;
                self.redraw_selection();
            }
            Hit::Wallpaper(w) => {
                if self.choice.wallpaper != w {
                    self.choice.wallpaper = w;
                    self.redraw_selection();
                    self.show_wall(w);
                }
            }
            Hit::Accent(i) => {
                self.choice.accent = i;
                self.restyle_accent();
            }
            Hit::Speed(p) => {
                if self.choice.speed != Some(p) {
                    self.choice.speed = Some(p);
                    self.redraw_selection();
                }
            }
            Hit::Widget(st) => {
                if self.choice.widgets != Some(st) {
                    self.choice.widgets = Some(st);
                    self.redraw_selection();
                }
            }
            Hit::Look(l) => {
                if self.choice.files != l {
                    self.choice.files = l;
                    self.redraw_selection();
                }
            }
            Hit::Restart => self.restart_now(),
            Hit::Later => {
                self.restart_at = None;
                self.shared.linux_done.store(true, Ordering::Release);
                self.kick();
            }
            Hit::Linux(l) => {
                if self.choice.linux != l {
                    self.choice.linux = l;
                    self.choice.gb = 0;
                    self.drive_auto = false;
                    if l != Linux::No {
                        self.start_scan();
                    }
                    self.redraw_selection();
                }
            }
            Hit::Drive(k) => {
                let ok = self
                    .shared
                    .scan
                    .lock()
                    .unwrap()
                    .as_ref()
                    .and_then(|sc| sc.drives.get(k).map(|d| d.why_not().is_none()))
                    .unwrap_or(false);
                if ok && self.choice.drive != k {
                    self.choice.drive = k;
                    self.choice.gb = 0;
                    self.drive_auto = true;
                    self.redraw_selection();
                }
            }
            Hit::Slider => {}
            Hit::Size(sz) => {
                if let Some(n) = self.nums() {
                    self.choice.gb = match sz {
                        Sz::Least => n.min as u32,
                        Sz::Rec => 0,
                        Sz::Most => n.max as u32,
                    };
                    self.redraw_selection();
                }
            }
            Hit::Shared => {
                let had = self.nums().map(|n| self.linux_gb(&n));
                self.choice.shared = !self.choice.shared;
                if let Some(g) = had {
                    self.choice.gb = g as u32;
                }
                self.redraw_selection();
            }
            Hit::Fx(f) => {
                if self.choice.drag != f {
                    self.choice.drag = f;
                    self.redraw_selection();
                }
            }
            Hit::Info(p) => self.open_overlay(Mode::Drawer(p)),
            Hit::Compare => self.open_overlay(Mode::Compare),
            Hit::Ov(o) => self.overlay_act(o),
            Hit::Mirage => {
                if !matches!(self.mirage, MirageFound::Ok(_)) {
                    let owner = sys::raw(self.surf.hwnd);
                    win::after(move || {
                        let picked = sivix_platform::shell::pick_file(
                            Some(owner),
                            "Locate mirage.exe",
                            ("Mirage", "*.exe"),
                        );
                        with_setup(|s| {
                            if let Some(path) = picked {
                                s.mirage = detect_mirage(s.mirage_hash, Some(path.into()));
                                s.start_mirage();
                            }
                            s.redraw_selection();
                            s.commit();
                        });
                    });
                } else if !self.mirage_launched {
                    self.start_mirage();
                    self.redraw_selection();
                }
            }
        }
    }

    fn open_overlay(&mut self, mode: Mode) {
        if let Some(old) = self.overlay.take() {
            old.detach(&self.root);
        }
        self.overlay = Some(Overlay::open(
            &self.gpu,
            &self.root,
            self.s,
            (self.fx, self.fy),
            FW,
            self.win_wh(),
            mode,
            self.choice.speed,
            self.accent(),
        ));
        self.hover = None;
        self.kick();
    }

    fn overlay_act(&mut self, o: OvHit) {
        match o {
            OvHit::Close | OvHit::Back => {
                if let Some(ov) = self.overlay.as_mut() {
                    ov.begin_close();
                }
            }
            OvHit::Tab(p) => {
                if let Some(ov) = self.overlay.as_mut() {
                    ov.switch_tab(&self.gpu, p);
                }
            }
            OvHit::Choose(p) => {
                self.choice.speed = Some(p);
                self.redraw_selection();
                if let Some(ov) = self.overlay.as_mut() {
                    ov.begin_close();
                }
            }
            OvHit::SeeAll(p) => self.open_overlay(Mode::Drawer(p)),
        }
        self.kick();
    }

    /// Runs the chosen preset on a worker thread (it waits for the administrator prompt
    /// and removes apps, which takes a while). Setup holds on "You're all set" until done.
    fn apply_speed(&mut self, preset: Preset) {
        let shared = self.shared.clone();
        let hwnd = self.surf.hwnd.0 as isize;
        let _ = std::thread::Builder::new()
            .name("sivix-speed".into())
            .spawn(move || {
                let report = sivix_debloat::exec::apply(preset);
                log::line(&format!(
                    "setup: speed and cleanup ({}): {}",
                    preset.name(),
                    report.summary(false).replace('\n', " ")
                ));
                *shared.speed.lock().unwrap() = Some(report);
                shared.speed_done.store(true, Ordering::Release);
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd as *mut _)),
                        WM_SETUP_APPLIED,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
    }

    /// Runs the verified Mirage (its SHA-256 must equal the pinned one) with the look
    /// chosen so far, so the dock is on screen while the user decides.
    fn start_mirage(&mut self) {
        use sivix_platform::mirage::{self, Launched, MirageArgs};
        let MirageFound::Ok(path) = self.mirage.clone() else {
            return;
        };
        let args = MirageArgs {
            managed_by: "sivix-os",
            skip_setup: true,
            accent: self.desk_accent().to_hex(),
            theme: match self.choice.style {
                StyleMode::FollowSystem => "auto",
                StyleMode::Light => "light",
                StyleMode::Dark => "dark",
            },
        };
        match mirage::launch(&path, self.mirage_hash, &args) {
            Ok(Launched::Started) => {
                log::line("setup: started Mirage");
                self.mirage_started_here = true;
                self.mirage_launched = true;
            }
            Ok(Launched::AlreadyRunning) => self.mirage_launched = true,
            Err(e) => log::line(&format!("setup: Mirage not started ({e:?})")),
        }
    }

    // --- Input ------------------------------------------------------------------------

    fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        let (lx, ly) = (x as f32 / self.s - self.fx, y as f32 / self.s - self.fy);
        // While the drawer or the table is open, nothing underneath can be pressed.
        if let Some(ov) = &self.overlay {
            return ov.hit(lx, ly).map(Hit::Ov);
        }
        for (b, h) in [
            (&self.next, Hit::Next),
            (&self.back, Hit::Back),
            (&self.skip, Hit::Skip),
        ] {
            if b.visible.target() > 0.5 && b.rect.contains(lx, ly) {
                return Some(h);
            }
        }
        let page = self.pages.iter().rev().find(|p| !p.leaving)?;
        if self.page == 10 && !self.finishing {
            if let Some(it) = page.items.iter().find(|it| it.kind == ItemKind::DriveCard(0)) {
                if it.rect.contains(lx, ly) {
                    let count = self.shared.scan.lock().unwrap().as_ref().map(|sc| sc.drives.len().min(4)).unwrap_or(0).max(1);
                    let cw = ((it.rect.w - 20.0 * (count as f32 - 1.0)) / count as f32).min(430.0);
                    let k = ((lx - it.rect.x) / (cw + 20.0)) as usize;
                    if k < count && (lx - it.rect.x) - k as f32 * (cw + 20.0) <= cw {
                        return Some(Hit::Drive(k));
                    }
                    return None;
                }
            }
            if let Some(it) = page.items.iter().find(|it| it.kind == ItemKind::DriveSlider) {
                if Rect::new(it.rect.x - 6.0, it.rect.y - 6.0, it.rect.w + 12.0, it.rect.h + 12.0).contains(lx, ly) {
                    return Some(Hit::Slider);
                }
            }
        }
        // Last drawn = on top (the "What does this change?" buttons sit over their cards).
        page.items
            .iter()
            .rev()
            .find(|it| it.hit.is_some() && it.rect.contains(lx, ly))
            .and_then(|it| it.hit)
    }

    fn set_hover(&mut self, h: Option<Hit>) {
        if h == self.hover {
            return;
        }
        self.hover = h;
        if let Some(ov) = self.overlay.as_mut() {
            ov.set_hover(
                &self.gpu,
                match h {
                    Some(Hit::Ov(o)) => Some(o),
                    _ => None,
                },
            );
        }
        self.next
            .hover
            .set(if h == Some(Hit::Next) { 1.0 } else { 0.0 });
        self.back
            .hover
            .set(if h == Some(Hit::Back) { 1.0 } else { 0.0 });
        self.skip
            .hover
            .set(if h == Some(Hit::Skip) { 1.0 } else { 0.0 });
        for p in &mut self.pages {
            for it in &mut p.items {
                if let Some(hv) = &mut it.hover {
                    hv.set(if it.hit.is_some() && it.hit == h {
                        1.0
                    } else {
                        0.0
                    });
                }
            }
        }
        unsafe {
            let cursor = if h.is_some() { IDC_HAND } else { IDC_ARROW };
            if let Ok(c) = LoadCursorW(None, cursor) {
                SetCursor(Some(c));
            }
        }
        self.kick();
    }

    fn press(&mut self, h: Option<Hit>, down: bool) {
        for (b, k) in [
            (&mut self.next, Hit::Next),
            (&mut self.back, Hit::Back),
            (&mut self.skip, Hit::Skip),
        ] {
            b.press
                .set_target(if down && h == Some(k) { 0.96 } else { 1.0 });
        }
        self.kick();
    }

    fn handle(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let (x, y) = win::mouse_xy(lp);
        match msg {
            WM_FRAME => self.on_frame(),
            WM_SETUP_THUMBS => {
                if self.page == 3 {
                    self.redraw_selection();
                }
            }
            WM_SETUP_WALL => self.on_wall_ready(),
            WM_SETUP_APPLIED => {
                // The wallpaper or the speed step finished: refresh what the Done page says.
                if self.shared.linux_restart.load(Ordering::Acquire) && !self.restart_shown {
                    self.restart_shown = true;
                    self.restart_at = Some(now_seconds() + RESTART_COUNTDOWN);
                    self.show_page(PAGES, 0.0);
                }
                self.auto_pick_drive();
                self.redraw_selection();
                self.kick();
            }
            WM_MOUSEWHEEL => {
                let delta = ((wp.0 >> 16) & 0xffff) as u16 as i16 as f32;
                if let Some(ov) = self.overlay.as_mut() {
                    ov.scroll_by(-delta / 120.0 * 64.0);
                }
            }
            WM_MOUSEMOVE => {
                self.surf.track_leave();
                if self.dragging {
                    self.drag_slider(x);
                }
                let h = self.hit(x, y);
                self.set_hover(h);
            }
            WM_SETCURSOR => {
                let c = if self.hover.is_some() {
                    IDC_HAND
                } else {
                    IDC_ARROW
                };
                unsafe {
                    if let Ok(c) = LoadCursorW(None, c) {
                        SetCursor(Some(c));
                    }
                }
                return Some(LRESULT(1));
            }
            WM_MOUSELEAVE => self.set_hover(None),
            WM_LBUTTONDOWN => {
                self.pressed = self.hit(x, y);
                self.press(self.pressed, true);
                if self.pressed == Some(Hit::Slider) {
                    self.dragging = true;
                    unsafe { SetCapture(self.surf.hwnd) };
                    self.drag_slider(x);
                }
            }
            WM_LBUTTONUP => {
                if self.dragging {
                    self.dragging = false;
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
                let h = self.hit(x, y);
                let p = self.pressed.take();
                self.press(None, false);
                if let (Some(hit), true) = (h, h == p) {
                    self.act(hit);
                }
            }
            WM_KEYDOWN if self.overlay.is_some() => {
                if wp.0 as u16 == VK_ESCAPE.0 {
                    if let Some(ov) = self.overlay.as_mut() {
                        ov.begin_close();
                    }
                }
            }
            WM_KEYDOWN => match wp.0 as u16 {
                k if k == VK_RETURN.0 || k == VK_RIGHT.0 => self.go_next(),
                k if k == VK_LEFT.0 || k == VK_BACK.0 => self.go_back(),
                k if k == VK_ESCAPE.0 => self.ask_cancel(),
                _ => return None,
            },
            WM_CLOSE => self.ask_cancel(),
            _ => return None,
        }
        self.commit();
        Some(LRESULT(0))
    }

    fn ask_cancel(&mut self) {
        if self.finishing {
            return;
        }
        win::after(|| {
            if sys::confirm(
                "Leave setup?",
                "Sivix OS hasn't changed anything yet. Quit setup and keep Windows as it is?",
            ) {
                with_setup(|s| s.cancel());
            }
        });
    }

    // --- Frames -----------------------------------------------------------------------

    fn kick(&mut self) {
        if !self.clock.is_active() {
            self.last = None;
            self.clock.request();
        }
    }

    fn commit(&self) {
        let _ = self.gpu.commit();
    }

    fn on_frame(&mut self) {
        self.clock.ack();
        let now = now_seconds();
        let dt = self.last.map(|t| (now - t) as f32).unwrap_or(1.0 / 120.0);
        let mut moving = false;

        moving |= self.entering.step(dt);
        let e = self.entering.value();
        self.root
            .set_opacity(if self.finishing && self.finish_t > 1.15 {
                self.root_fade()
            } else {
                e
            });
        let sc = 1.015 - 0.015 * e;
        let (cw, ch) = (self.surf.w() as f32 / 2.0, self.surf.h() as f32 / 2.0);
        self.root.set_scale(sc, sc, cw, ch);

        moving |= self.glow_x.step(dt) | self.glow_y.step(dt) | self.glow_level.step(dt);
        let (ww, wh) = self.win_wh();
        let r = 560.0;
        self.glow.set_offset_f(
            (self.glow_x.value() * ww - r) * self.s,
            (self.glow_y.value() * wh - r) * self.s,
        );
        self.glow.set_opacity(self.glow_level.value());

        for k in 0..2 {
            moving |= self.wall_op[k].step(dt);
            self.walls[k].set_opacity(self.wall_op[k].value());
        }
        moving |= self.dim_op.step(dt);
        self.dim.set_opacity(self.dim_op.value());
        moving |= self.pill_x.step(dt);
        moving |= self.capsule_op.step(dt);
        let co = self.capsule_op.value().clamp(0.0, 1.0);
        self.capsule.set_opacity(co);
        self.dots.set_opacity(co);
        self.pill.set_opacity(co);
        self.pill.set_offset_f(
            self.pill_x.value() * self.s,
            (self.fy + cap_y() + CAP_H / 2.0 - 5.5) * self.s,
        );

        for b in [&mut self.next, &mut self.back, &mut self.skip] {
            moving |= b.visible.step(dt) | b.press.step(dt) | b.hover.step(dt);
        }
        self.apply_buttons();
        if let Some(ov) = self.overlay.as_mut() {
            moving |= ov.step(dt);
            if ov.is_gone() {
                ov.detach(&self.root);
                self.overlay = None;
            }
        }

        let (s, fx, fy) = (self.s, self.fx, self.fy);
        for p in &mut self.pages {
            p.t += dt;
            if let Some(c) = p.carousel.as_mut() {
                if !p.leaving {
                    c.step(&self.gpu, dt);
                    moving = true;
                }
            }
            moving |= p.opacity.step(dt) | p.x.step(dt);
            p.root.set_opacity(p.opacity.value());
            p.root.set_offset_f(p.x.value() * s, 0.0);
            for it in &mut p.items {
                if !it.started && p.t >= it.delay {
                    it.started = true;
                    it.appear.set_target(1.0);
                }
                if !it.started {
                    moving = true;
                }
                moving |= it.appear.step(dt);
                if let Some(h) = &mut it.hover {
                    moving |= h.step(dt);
                }
                let a = it.appear.value();
                it.layer.set_opacity(a.clamp(0.0, 1.0));
                let rise = if it.bouncy { 0.0 } else { (1.0 - a) * 18.0 };
                it.layer
                    .set_offset_f((fx + it.rect.x) * s, (fy + it.rect.y + rise) * s);
                let k = if it.bouncy {
                    0.55 + 0.45 * a
                } else {
                    0.97 + 0.03 * a.min(1.0)
                };
                it.layer
                    .set_scale(k, k, it.rect.w * s / 2.0, it.rect.h * s / 2.0);
            }
        }
        // Drop pages that have finished sliding out.
        let root = &self.root;
        self.pages.retain(|p| {
            let gone = p.leaving && !p.opacity.is_moving();
            if gone {
                let _ = root.remove(&p.root);
            }
            !gone
        });

        if self.page == 9 && !self.finishing && self.choice.linux != Linux::No {
            // The "how you switch" picture loops for as long as it is on screen.
            moving = true;
            if now - self.demo_drawn > 0.04 {
                self.demo_drawn = now;
                self.redraw_linux_demo();
            }
        }
        if self.finishing {
            self.finish_t += dt;
            moving = true;
            let all_done = self.shared.applied.load(Ordering::Acquire)
                && self.shared.speed_done.load(Ordering::Acquire)
                && self.shared.linux_done.load(Ordering::Acquire);
            if self.restart_at.is_some_and(|t| now >= t) {
                self.restart_at = None;
                self.restart_now();
            }
            if !self.shared.linux_done.load(Ordering::Acquire) && now - self.linux_drawn > 0.05 {
                self.linux_drawn = now;
                self.redraw_selection();
            }
            if self.finish_t > 1.15 && !all_done {
                self.finish_t = 1.15; // hold on "You're all set" until the wallpaper and cleanup are done
            }
            if self.finish_t > 1.6 {
                unsafe { PostQuitMessage(0) };
                moving = false;
            }
        }
        self.commit();
        if moving {
            self.last = Some(now);
        } else {
            self.clock.idle();
            self.last = None;
        }
    }

    fn root_fade(&self) -> f32 {
        (1.0 - (self.finish_t - 1.15) / 0.4).clamp(0.0, 1.0)
    }
}

impl Setup {
    /// Renders every wallpaper's thumbnail on a background thread.
    fn start_thumbnails(&mut self) {
        let (tw, th) = (
            (THUMB_W * self.s).ceil() as u32,
            (THUMB_H * self.s).ceil() as u32,
        );
        let shared = self.shared.clone();
        *shared.thumbs.lock().unwrap() = vec![None; sivix_wallpapers::DESIGNS.len()];
        let hwnd = self.surf.hwnd.0 as isize;
        let _ = std::thread::Builder::new()
            .name("sivix-thumbs".into())
            .spawn(move || {
                for (i, d) in sivix_wallpapers::DESIGNS.iter().enumerate() {
                    let px = sivix_wallpapers::render_bgra(d.id, tw, th);
                    shared.thumbs.lock().unwrap()[i] = Some((tw, th, px));
                }
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd as *mut _)),
                        WM_SETUP_THUMBS,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
    }

    /// Cross-fades the setup background to wallpaper `w` (None = default backdrop).
    /// The render happens off the UI thread at a third of the screen's resolution —
    /// it sits under a dimming layer, so softness reads as depth.
    fn show_wall(&mut self, w: Option<usize>) {
        let gen = self.shared.wall_gen.fetch_add(1, Ordering::AcqRel) + 1;
        match w {
            None => {
                self.wall_op[0].set_target(0.0);
                self.wall_op[1].set_target(0.0);
                self.dim_op.set_target(0.0);
                self.glow_level.set_target(1.0);
                self.kick();
            }
            Some(i) => {
                let (pw, ph) = (
                    ((self.surf.w() as f32) * WALL_RES).ceil() as u32,
                    ((self.surf.h() as f32) * WALL_RES).ceil() as u32,
                );
                let shared = self.shared.clone();
                let hwnd = self.surf.hwnd.0 as isize;
                let id = sivix_wallpapers::DESIGNS[i].id;
                let _ = std::thread::Builder::new()
                    .name("sivix-wall".into())
                    .spawn(move || {
                        let px = sivix_wallpapers::render_bgra(id, pw, ph);
                        // A newer pick may have superseded this one; keep only the latest.
                        if shared.wall_gen.load(Ordering::Acquire) == gen {
                            *shared.wall.lock().unwrap() = Some((gen, (pw, ph, px)));
                            unsafe {
                                let _ = PostMessageW(
                                    Some(HWND(hwnd as *mut _)),
                                    WM_SETUP_WALL,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                        }
                    });
            }
        }
    }

    fn on_wall_ready(&mut self) {
        let Some((gen, (w, h, px))) = self.shared.wall.lock().unwrap().take() else {
            return;
        };
        if gen != self.shared.wall_gen.load(Ordering::Acquire) {
            return;
        }
        let back = 1 - self.wall_front;
        upload(&self.gpu, &mut self.walls[back], w, h, &px);
        self.walls[back].set_scale(1.0 / WALL_RES, 1.0 / WALL_RES, 0.0, 0.0);
        // Put the incoming one on top of the outgoing one and fade it in.
        let _ = self.root.remove(&self.walls[back]);
        let _ = self.root.add(&self.walls[back]);
        self.reorder_above_walls();
        self.wall_op[back].snap(0.0);
        self.wall_op[back].set_target(1.0);
        self.wall_op[self.wall_front].set_target(0.0);
        self.wall_front = back;
        self.dim_op.set_target(1.0);
        self.glow_level.set_target(0.45);
        self.kick();
        self.commit();
    }

    /// Keeps dim, glow, chrome and pages above the wallpaper layers after re-adding one.
    fn reorder_above_walls(&mut self) {
        let root = &self.root;
        for l in [
            &self.dim,
            &self.glow,
            &self.capsule,
            &self.logo,
            &self.dots,
            &self.pill,
        ] {
            let _ = root.remove(l);
            let _ = root.add(l);
        }
        for b in [&self.next, &self.back, &self.skip] {
            let _ = root.remove(&b.layer);
            let _ = root.add(&b.layer);
        }
        for p in &self.pages {
            let _ = root.remove(&p.root);
            let _ = root.add(&p.root);
        }
    }

    /// Renders the chosen wallpaper at 4K or the primary screen's size (whichever is
    /// larger), saves it and sets it on every monitor — on a background thread while
    /// the "You're all set" screen shows.
    fn apply_wallpaper(&mut self, id: &'static str) {
        let aspect = self.surf.w() as f32 / self.surf.h().max(1) as f32;
        let (uw, uh) = sivix_wallpapers::UHD;
        let (mut w, mut h) = if aspect >= uw as f32 / uh as f32 {
            (((uh as f32) * aspect).round() as u32, uh)
        } else {
            (uw, ((uw as f32) / aspect).round() as u32)
        };
        w = w.max(self.surf.w() as u32);
        h = h.max(self.surf.h() as u32);
        let shared = self.shared.clone();
        let hwnd = self.surf.hwnd.0 as isize;
        let _ = std::thread::Builder::new()
            .name("sivix-wallpaper".into())
            .spawn(move || {
                sivix_platform::shell::com_init();
                let t = std::time::Instant::now();
                let px = sivix_wallpapers::render_bgra(id, w, h);
                let dir = sivix_core::local_dir().join("wallpapers");
                let _ = std::fs::create_dir_all(&dir);
                let path = dir.join(format!("{id}-{w}x{h}.jpg"));
                match sivix_platform::wallpaper::save_jpeg(&path, w, h, &px) {
                    Ok(()) => {
                        sivix_platform::wallpaper::set_jpeg_import_quality(Some(100));
                        match sivix_platform::wallpaper::set_all(&path) {
                            Ok(()) => log::line(&format!(
                                "setup: wallpaper {id} {w}x{h} set in {:?}",
                                t.elapsed()
                            )),
                            Err(e) => log::line(&format!("setup: couldn't set the wallpaper: {e}")),
                        }
                    }
                    Err(e) => log::line(&format!("setup: couldn't save the wallpaper: {e}")),
                }
                shared.applied.store(true, Ordering::Release);
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd as *mut _)),
                        WM_SETUP_APPLIED,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
    }
}

const BG_TOP_HEX: u32 = 0x2b0b11;
const BG_BOTTOM_HEX: u32 = 0x0c0406;

/// Puts pixels on a layer 1:1 (no scaling, no filtering).
fn upload(gpu: &Gpu, layer: &mut Layer, w: u32, h: u32, bgra: &[u8]) {
    let _ = layer.draw(gpu, w, h, 1.0, |p| {
        if let Some(b) = p.create_bitmap(w, h, bgra) {
            p.image(&b, 0.0, 0.0, w as f32, h as f32, 1.0);
        }
    });
}

// --- Plumbing -------------------------------------------------------------------------

/// Route a window message to the setup window, if `h` is it.
/// Returns `Some(result)` when the message belonged to setup.
pub fn dispatch(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<Option<LRESULT>> {
    SETUP.with(|s| match s.try_borrow_mut() {
        Ok(mut g) => {
            let setup = g.as_mut()?;
            (setup.surf.hwnd == h).then(|| setup.handle(msg, wp, lp))
        }
        Err(_) => {
            if msg == WM_FRAME {
                unsafe {
                    let _ = PostMessageW(Some(h), msg, wp, lp);
                }
            }
            None
        }
    })
}

fn with_setup<R>(f: impl FnOnce(&mut Setup) -> R) -> Option<R> {
    SETUP.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

/// Shows setup and runs its own message loop until it finishes or is closed.
pub fn run(base: &Config, mirage_hash: Option<&'static str>) -> Outcome {
    win::register_class();
    match Setup::new(base, mirage_hash) {
        Ok(s) => SETUP.with(|c| *c.borrow_mut() = Some(s)),
        Err(e) => {
            log::line(&format!(
                "setup couldn't start ({e}); continuing without it"
            ));
            let mut cfg = base.clone();
            cfg.setup_done = true;
            return Outcome::Finished(Box::new(cfg));
        }
    }
    let mut msg = MSG::default();
    loop {
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 == 0 || r.0 == -1 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    let setup = SETUP.with(|c| c.borrow_mut().take());
    let (outcome, started_mirage, speed_report) = match setup {
        Some(s) => {
            let r = s.shared.speed.lock().ok().and_then(|mut g| g.take());
            (s.outcome, s.mirage_started_here, r)
        }
        None => (None, false, None),
    };
    // One plain line about what the cleanup did (or couldn't do).
    if let (Some(r), Some(Outcome::Finished(_))) = (speed_report, &outcome) {
        sys::message("Speed and cleanup", &r.summary(false));
    }
    let outcome = outcome.unwrap_or(Outcome::Cancelled);
    // Closing setup leaves Windows as it was: that includes a Mirage that setup started.
    if started_mirage && matches!(outcome, Outcome::Cancelled) {
        sivix_platform::mirage::close_and_restore(&sivix_core::mirage_exe_path());
    }
    outcome
}

/// After a restart: opens setup straight on the Linux screen and finishes the install
/// that was waiting for it. Returns when it's done (or put off again).
pub fn resume_linux(base: &Config) {
    let dir = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("SivixOS");
    let Ok(mode) = std::fs::read_to_string(dir.join("linux-pending.txt")) else {
        return;
    };
    let _ = std::fs::remove_file(dir.join("linux-pending.txt"));
    let desktop = mode.trim() != "apps";
    log::line("setup: finishing the Linux install after a restart");
    win::register_class();
    let Ok(mut s) = Setup::new(base, None) else {
        return;
    };
    s.wsl_install = true;
    s.finishing = true;
    s.outcome = Some(Outcome::Finished(Box::new(base.clone())));
    s.shared.applied.store(true, Ordering::Release);
    s.shared.speed_done.store(true, Ordering::Release);
    s.show_page(PAGES, 1.0);
    s.install_linux(desktop);
    SETUP.with(|c| *c.borrow_mut() = Some(s));
    let mut msg = MSG::default();
    loop {
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 == 0 || r.0 == -1 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    SETUP.with(|c| c.borrow_mut().take());
}

/// Seconds before setup restarts Windows by itself to finish Linux.
const RESTART_COUNTDOWN: f64 = 15.0;

impl Setup {
    fn restart_now(&mut self) {
        log::line("setup: restarting to finish Linux");
        crate::firstrun::start_at_sign_in();
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("shutdown.exe")
            .args(["/r", "/t", "0"])
            .creation_flags(0x0800_0000)
            .spawn();
    }

    /// Runs the WSL2 + Ubuntu (+ GNOME) install hidden, as administrator (Windows shows
    /// its approval prompt), and feeds its progress to the Done page.
    fn install_linux(&mut self, desktop: bool) {
        let shared = self.shared.clone();
        let hwnd = self.surf.hwnd.0 as isize;
        let dir = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("SivixOS");
        let _ = std::fs::create_dir_all(&dir);
        let script = dir.join("linux-setup.ps1");
        let status = dir.join("linux-status.txt");
        let _ = std::fs::remove_file(&status);
        let pending = dir.join("linux-pending.txt");
        let _ = std::fs::remove_file(&pending);
        let fail = |shared: &Shared, msg: &str| {
            *shared.linux.lock().unwrap() = (None, false, msg.to_string());
            shared.linux_done.store(true, Ordering::Release);
        };
        if std::fs::write(&script, include_str!("linux-setup.ps1")).is_err() {
            log::line("setup: couldn't write the Linux install script");
            fail(&shared, "");
            return;
        }
        let mode = if desktop { "full" } else { "apps" };
        use std::os::windows::process::CommandExt;
        let started = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File"])
            .arg(&script)
            .args(["-Mode", mode, "-Status"])
            .arg(&status)
            .arg("-Exe")
            .arg(std::env::current_exe().unwrap_or_default())
            .creation_flags(0x0800_0000)
            .spawn();
        if let Err(e) = started {
            log::line(&format!("setup: couldn't start the Linux install: {e}"));
            fail(&shared, "");
            return;
        }
        log::line(&format!("setup: started the Linux install ({mode})"));
        let _ = std::thread::Builder::new().name("sivix-linux".into()).spawn(move || {
            let poke = || unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_SETUP_APPLIED, WPARAM(0), LPARAM(0));
            };
            let start = std::time::Instant::now();
            let mut last = String::new();
            loop {
                std::thread::sleep(std::time::Duration::from_millis(400));
                let text = std::fs::read_to_string(&status).unwrap_or_default();
                let text = text.trim();
                if text.is_empty() {
                    if start.elapsed().as_secs() > 300 {
                        log::line("setup: Linux install never started (prompt not answered?)");
                        *shared.linux.lock().unwrap() = (None, false, "Linux didn't start. You can add it later by running setup again.".into());
                        break;
                    }
                    continue;
                }
                if text == last {
                    continue;
                }
                last = text.to_string();
                let mut parts = text.splitn(3, '|');
                let state = parts.next().unwrap_or("");
                let pct = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
                let msg = parts.next().unwrap_or("").to_string();
                *shared.linux.lock().unwrap() = (Some(pct), false, msg.clone());
                poke();
                if state == "restart" {
                    log::line("setup: Linux needs a restart; it will continue after sign-in");
                    let _ = std::fs::write(&pending, mode);
                    shared.linux_restart.store(true, Ordering::Release);
                    poke();
                    return;
                }
                if state != "run" {
                    log::line(&format!("setup: Linux install {state}: {msg}"));
                    // Leave the result on screen for a moment.
                    if state == "done" {
                        // The Linux inside Windows is now the one the Linux menu drives.
                        let mut c = Config::load();
                        c.linux_wsl = true;
                        c.save();
                    }
                    std::thread::sleep(std::time::Duration::from_secs(if state == "done" { 2 } else { 7 }));
                    break;
                }
            }
            shared.linux_done.store(true, Ordering::Release);
            poke();
        });
    }
}

/// `SivixOS.exe --linux-setup [apps|full]`: runs the Linux install (or repairs it) on its
/// own, with no wizard. Windows shows the administrator prompt once; when it's done the
/// running shell opens Linux.
pub fn linux_setup_cli(mode: &str) {
    let dir = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("SivixOS");
    let _ = std::fs::create_dir_all(&dir);
    let script = dir.join("linux-setup.ps1");
    let status = dir.join("linux-status.txt");
    let _ = std::fs::remove_file(&status);
    if std::fs::write(&script, include_str!("linux-setup.ps1")).is_err() {
        return;
    }
    use std::os::windows::process::CommandExt;
    let mode = if mode == "apps" { "apps" } else { "full" };
    let _ = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File"])
        .arg(&script)
        .args(["-Mode", mode, "-Status"])
        .arg(&status)
        .arg("-Exe")
        .arg(std::env::current_exe().unwrap_or_default())
        .creation_flags(0x0800_0000)
        .spawn();
    // The script runs elevated in another process: wait for its result.
    let start = std::time::Instant::now();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let text = std::fs::read_to_string(&status).unwrap_or_default();
        let state = text.split('|').next().unwrap_or("").trim();
        if matches!(state, "done" | "error" | "restart") || start.elapsed().as_secs() > 1800 {
            log::line(&format!("linux-setup: {}", text.trim()));
            if state == "done" {
                let mut c = sivix_core::config::Config::load();
                c.linux_wsl = true;
                c.save();
            }
            break;
        }
    }
}

impl Setup {
    /// The drive page's numbers for the selected drive, once the drives have been read.
    fn nums(&self) -> Option<Nums> {
        let scan = self.shared.scan.lock().unwrap().clone()?;
        self.nums_for(scan.drives.get(self.choice.drive)?)
    }

    fn nums_for(&self, d: &sivix_dualboot::probe::Drive) -> Option<Nums> {
        let distro = self.choice.linux.distro()?;
        if d.why_not().is_some() {
            return None;
        }
        let v = d.pick()?;
        let used = v.size.saturating_sub(v.free);
        // Windows only says how far a volume can shrink to an administrator, and setup isn't
        // one. This is a cautious guess; the administrator step measures for real and refuses
        // anything that doesn't fit.
        let floor = used + used / 10 + 2_000_000_000;
        let room = sivix_dualboot::space::Room { current: v.size, floor };
        let avail = room.available() / 1_000_000_000;
        let shared = if self.choice.shared { SHARED_GB } else { 0 };
        let min = distro.min_gib as u64;
        let max_raw = avail.saturating_sub(shared);
        Some(Nums {
            letter: v.letter.to_ascii_uppercase(),
            total: v.size / 1_000_000_000,
            used: used / 1_000_000_000,
            min,
            max: (max_raw / 5 * 5).max(min),
            shared,
            fits: max_raw >= min,
        })
    }

    /// Once the drives are read, start on the first one that can take Linux if the Windows
    /// drive can't. Only until the person picks a drive themselves.
    fn auto_pick_drive(&mut self) {
        if self.drive_auto {
            return;
        }
        let Some(scan) = self.shared.scan.lock().unwrap().clone() else {
            return;
        };
        self.drive_auto = true;
        if scan.drives.get(self.choice.drive).and_then(|d| self.nums_for(d)).is_some_and(|n| n.fits) {
            return;
        }
        if let Some(k) = scan.drives.iter().position(|d| self.nums_for(d).is_some_and(|n| n.fits)) {
            self.choice.drive = k;
            self.choice.gb = 0;
            log::line(&format!("setup: the Windows drive is too full for Linux, starting on drive {k}"));
        }
    }

    /// What Linux gets: the slider's value, or the recommended size, kept inside the limits.
    fn linux_gb(&self, n: &Nums) -> u64 {
        let rec = self.choice.linux.distro().map(|d| d.recommended_gib as u64).unwrap_or(n.min);
        let v = if self.choice.gb == 0 { rec } else { self.choice.gb as u64 };
        v.clamp(n.min, n.max)
    }

    /// Reads the drives in the background, the first time a distro is picked.
    fn start_scan(&mut self) {
        if self.drives_started {
            return;
        }
        self.drives_started = true;
        let shared = self.shared.clone();
        let hwnd = self.surf.hwnd.0 as isize;
        let _ = std::thread::Builder::new().name("sivix-drives".into()).spawn(move || {
            let drives = sivix_dualboot::probe::drives();
            for d in &drives {
                log::line(&format!(
                    "setup: disk \"{}\" {} {} {}{}: {}",
                    d.name,
                    d.bus,
                    d.style,
                    fmt_gb(d.size),
                    if d.system { " (Windows)" } else { "" },
                    d.letters()
                ));
            }
            *shared.scan.lock().unwrap() = Some(DriveScan { drives });
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_SETUP_APPLIED, WPARAM(0), LPARAM(0));
            }
        });
    }

    /// Mouse x (window pixels) to the slider's value, in steps of 5 GB.
    fn drag_slider(&mut self, x: i32) {
        let Some(n) = self.nums().filter(|n| n.fits) else {
            return;
        };
        let Some(page) = self.pages.iter().rev().find(|p| !p.leaving) else {
            return;
        };
        let Some(it) = page.items.iter().find(|it| it.kind == ItemKind::DriveSlider) else {
            return;
        };
        let lx = x as f32 / self.s - self.fx;
        let f = ((lx - it.rect.x - 11.0) / (it.rect.w - 22.0)).clamp(0.0, 1.0);
        let span = (n.max - n.min) as f32;
        let g = n.min + ((f * span / 5.0).round() as u64) * 5;
        let g = g.clamp(n.min, n.max) as u32;
        if self.choice.gb != g {
            self.choice.gb = g;
            self.redraw_selection();
        }
    }

    /// Starts the download and install from the last page. The prompt for administrator
    /// rights appears later, once the image is fetched and checked.
    fn install_native(&mut self, id: &'static str, gb: u64, shared_gb: u64, letter: String) {
        self.native_install = true;
        self.shared.linux_done.store(false, Ordering::Release);
        self.shared.linux_failed.store(false, Ordering::Release);
        *self.shared.linux.lock().unwrap() = (None, false, "Resolving the installer download".to_string());
        let shared = self.shared.clone();
        let _ = std::thread::Builder::new().name("sivix-install".into()).spawn(move || {
            let dry = Config::load().dualboot_dry_run;
            log::line(&format!("setup: starting the {id} install ({gb} GB on {letter}:, {shared_gb} GB shared, practice mode {dry})"));
            let estimate = sivix_dualboot::catalog::find(id)
                .map(|d| u64::from(d.download_mib) * 1_048_576).unwrap_or(0);
            let baseline = std::cell::Cell::new(None::<(u64, std::time::Instant)>);
            let progress = |so_far: u64, total: u64| {
                let (initial, started) = baseline.get().unwrap_or_else(|| {
                    let pair = (so_far, std::time::Instant::now());
                    baseline.set(Some(pair));
                    pair
                });
                let elapsed = started.elapsed().as_secs_f64();
                let rate = if elapsed >= 0.5 {
                    so_far.saturating_sub(initial) as f64 / elapsed
                } else {
                    0.0
                };
                *shared.linux.lock().unwrap() = native_download_progress(so_far, total, estimate, rate);
            };
            let result = sivix_dualboot::install::install(id, gb, shared_gb, dry, &letter, &progress, &|| false);
            match result {
                Ok(()) if dry => {
                    log::line("setup: practice install finished, nothing was changed");
                    *shared.linux.lock().unwrap() = (Some(100), false, "Download and checksum verified. No partitions or boot settings were changed.".into());
                    std::thread::sleep(std::time::Duration::from_secs(8));
                }
                Ok(()) => {
                    *shared.linux.lock().unwrap() = (Some(100), false, "Restarting into the installer…".into());
                    std::thread::sleep(std::time::Duration::from_secs(8));
                }
                Err(why) => {
                    log::line(&format!("setup: the install stopped: {why}"));
                    shared.linux_failed.store(true, Ordering::Release);
                    *shared.linux.lock().unwrap() = (None, false, format!("Stopped: {why}"));
                    std::thread::sleep(std::time::Duration::from_secs(12));
                }
            }
            shared.linux_done.store(true, Ordering::Release);
        });
    }
}

/// The looping "how you switch" picture on the Linux page: Windows desktop, the Linux menu,
/// the restart, then the Linux desktop with its way back. Drawn fresh each frame from the clock.
fn draw_linux_demo(p: &Painter, w: f32, h: f32, acc: Color, linux: Linux) {
    const LOOP: f64 = 14.0;
    let ph = ((now_seconds() % LOOP) / LOOP) as f32;
    let white = Color::WHITE;
    p.fill_rrect(0.0, 0.0, w, h, 16.0, Color::BLACK.with_alpha(0.28));
    p.stroke_rrect(0.0, 0.0, w, h, 16.0, CARD_BORDER, 1.0);
    p.text("HOW YOU WILL SWITCH", 22.0, 14.0, 300.0, 18.0, 11.0, Weight::Semibold, Align::Leading, white.with_alpha(0.5));

    let (sx, sy, sw, sh) = (22.0_f32, 40.0_f32, 400.0_f32, 234.0_f32);
    let scene = if ph < 0.25 { 0 } else if ph < 0.5 { 1 } else if ph < 0.75 { 2 } else { 3 };
    let (lin_bg, lin_b) = match linux {
        Linux::Bazzite => (Color::hex(0x2a1747), Color::hex(0x5b2fa0)),
        _ => (Color::hex(0x294172), Color::hex(0x3c6eb4)),
    };

    // Windows-side top bar: logo dash, the Linux button, clock, status dots.
    let bar = |hl: f32| {
        p.fill_rect(sx, sy + 10.0, sw, 12.0, Color::BLACK);
        p.fill_rrect(sx, sy, sw, 22.0, 10.0, Color::BLACK);
        p.fill_rrect(sx + 10.0, sy + 9.0, 18.0, 4.0, 2.0, white);
        if hl > 0.0 {
            p.fill_rrect(sx + 32.0, sy + 3.0, 56.0, 16.0, 6.0, white.with_alpha(hl));
        }
        p.stroke_rrect(sx + 39.0, sy + 7.5, 9.0, 7.0, 2.0, white, 1.3);
        p.text("Linux", sx + 52.0, sy + 3.0, 36.0, 16.0, 10.0, Weight::Bold, Align::Leading, white);
        p.text("Dec 20  6:09 PM", sx, sy + 3.0, sw, 16.0, 10.0, Weight::Bold, Align::Center, white);
        for i in 0..4 {
            p.fill_circle(sx + sw - 12.0 - i as f32 * 10.0, sy + 11.0, 2.5, white.with_alpha(0.85));
        }
    };
    let smooth = |a: f32, b: f32, t: f32| {
        let k = ((t - a) / (b - a)).clamp(0.0, 1.0);
        k * k * (3.0 - 2.0 * k)
    };

    match scene {
        0 | 1 => {
            p.fill_rrect_vgradient(sx, sy, sw, sh, 10.0, Color::hex(0x4a0d14), Color::hex(0x150608));
            p.fill_rrect(sx + 26.0, sy + 48.0, 190.0, 120.0, 7.0, white.with_alpha(0.10));
            p.fill_rrect(sx + 26.0, sy + 48.0, 190.0, 16.0, 7.0, white.with_alpha(0.12));
            if scene == 0 {
                p.fill_rrect(sx + 120.0, sy + 110.0, 200.0, 110.0, 7.0, white.with_alpha(0.07));
                p.fill_rrect(sx + 120.0, sy + 110.0, 200.0, 16.0, 7.0, white.with_alpha(0.09));
            }
            let hl = if scene == 1 { 0.22 } else { 0.22 * smooth(0.17, 0.21, ph) };
            bar(hl);
            if scene == 1 {
                p.soft_shadow(sx + 30.0, sy + 26.0, 156.0, 56.0, 9.0, Color::BLACK.with_alpha(0.5), 10.0);
                p.fill_rrect(sx + 30.0, sy + 26.0, 156.0, 56.0, 9.0, Color::hex(0x1e1618));
                p.stroke_rrect(sx + 30.0, sy + 26.0, 156.0, 56.0, 9.0, white.with_alpha(0.12), 1.0);
                p.fill_rrect(sx + 34.0, sy + 30.0, 148.0, 22.0, 6.0, acc);
                p.text("Switch to Linux", sx + 42.0, sy + 30.0, 138.0, 22.0, 10.0, Weight::Bold, Align::Leading, white);
                p.text("Restart into Linux", sx + 42.0, sy + 52.0, 138.0, 22.0, 10.0, Weight::Regular, Align::Leading, white.with_alpha(0.75));
            }
        }
        2 => {
            p.fill_rrect(sx, sy, sw, sh, 10.0, Color::BLACK);
            p.text("Switching to Linux", sx, sy + 78.0, sw, 24.0, 16.0, Weight::Bold, Align::Center, white);
            p.text("Windows is saving what you have open", sx, sy + 106.0, sw, 18.0, 11.5, Weight::Regular, Align::Center, white.with_alpha(0.6));
            let prog = smooth(0.5, 0.72, ph);
            p.fill_rrect(sx + 100.0, sy + 140.0, 200.0, 5.0, 2.5, white.with_alpha(0.14));
            if prog > 0.0 {
                p.fill_rrect(sx + 100.0, sy + 140.0, (200.0 * prog).max(5.0), 5.0, 2.5, acc);
            }
            let pulse = 0.35 + 0.5 * smooth(0.55, 0.65, ph) * (1.0 - smooth(0.70, 0.74, ph));
            p.text("Your PC restarts in a moment", sx, sy + 158.0, sw, 18.0, 10.5, Weight::Regular, Align::Center, white.with_alpha(pulse));
        }
        _ => {
            p.fill_rrect_vgradient(sx, sy, sw, sh, 10.0, lin_bg.mix(white, 0.12), lin_bg.mix(Color::BLACK, 0.45));
            p.fill_rect(sx, sy + 10.0, sw, 10.0, Color::BLACK);
            p.fill_rrect(sx, sy, sw, 20.0, 10.0, Color::BLACK);
            p.text("Activities", sx + 10.0, sy + 2.0, 80.0, 16.0, 10.0, Weight::Regular, Align::Leading, white);
            p.text("Dec 20  9:46 PM", sx, sy + 2.0, sw, 16.0, 10.0, Weight::Bold, Align::Center, white);
            p.fill_rrect(sx + 30.0, sy + 52.0, 210.0, 118.0, 8.0, white.with_alpha(0.14));
            p.fill_rrect(sx + 30.0, sy + 52.0, 210.0, 16.0, 8.0, white.with_alpha(0.16));
            p.fill_rrect(sx + 46.0, sy + 84.0, 120.0, 8.0, 4.0, lin_b);
            let (bw, bh) = (116.0, 22.0);
            p.soft_shadow(sx + sw - 12.0 - bw, sy + sh - 12.0 - bh, bw, bh, 11.0, Color::BLACK.with_alpha(0.45), 8.0);
            p.fill_rrect(sx + sw - 12.0 - bw, sy + sh - 12.0 - bh, bw, bh, 11.0, acc);
            p.text("Switch to Windows", sx + sw - 12.0 - bw, sy + sh - 12.0 - bh, bw, bh, 10.0, Weight::Bold, Align::Center, white);
        }
    }
    // A soft dip through the dark between scenes that change the whole picture.
    for b in [0.5_f32, 0.75, 1.0] {
        let d = (ph - b).abs().min((ph - b + 1.0).abs()).min((ph - b - 1.0).abs());
        if d < 0.02 {
            p.fill_rrect(sx, sy, sw, sh, 10.0, Color::BLACK.with_alpha(0.55 * (1.0 - d / 0.02)));
        }
    }
    p.stroke_rrect(sx, sy, sw, sh, 10.0, white.with_alpha(0.14), 1.0);

    // The pointer.
    const PATH: [(f32, f32, f32, f32); 13] = [
        (0.00, 190.0, 150.0, 1.0),
        (0.08, 190.0, 150.0, 1.0),
        (0.19, 58.0, 13.0, 1.0),
        (0.24, 58.0, 13.0, 1.0),
        (0.28, 72.0, 41.0, 1.0),
        (0.47, 72.0, 41.0, 1.0),
        (0.50, 72.0, 41.0, 0.0),
        (0.74, 180.0, 130.0, 0.0),
        (0.76, 180.0, 130.0, 1.0),
        (0.92, 332.0, 201.0, 1.0),
        (0.97, 332.0, 201.0, 1.0),
        (0.99, 332.0, 201.0, 0.0),
        (1.00, 190.0, 150.0, 0.0),
    ];
    for k in 0..PATH.len() - 1 {
        let (a, b) = (PATH[k], PATH[k + 1]);
        if ph >= a.0 && ph <= b.0 {
            let t = if b.0 > a.0 { smooth(a.0, b.0, ph) } else { 0.0 };
            let (cx, cy, al) = (a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t, a.3 + (b.3 - a.3) * t);
            if al > 0.02 {
                let (px, py) = (sx + cx, sy + cy);
                for row in 0..17 {
                    let wd = (1.0 + row as f32 * 0.6).min(10.0);
                    p.fill_rect(px - 1.0, py + row as f32 - 1.0, wd + 2.0, 1.0, Color::BLACK.with_alpha(0.55 * al));
                }
                for row in 0..15 {
                    let wd = (1.0 + row as f32 * 0.6).min(10.0);
                    p.fill_rect(px, py + row as f32, wd, 1.0, white.with_alpha(al));
                }
            }
            break;
        }
    }

    // The four steps, the current one lit.
    let steps = [
        ("Click Linux in the top bar", "It is always there, top left."),
        ("Choose Switch to Linux", "Windows saves everything you have open."),
        ("Your PC restarts", "No menus to pick from."),
        ("You are in Linux", "To come back, click Switch to Windows. Windows opens exactly as you left it."),
    ];
    let cur = ((ph * 4.0) as usize).min(3);
    let (rx, rw) = (sx + sw + 30.0, w - (sx + sw + 30.0) - 22.0);
    for (i, (t, s)) in steps.iter().enumerate() {
        let y = sy + i as f32 * 60.0;
        let on = i == cur;
        p.fill_rrect(rx, y, rw, 54.0, 11.0, if on { acc.with_alpha(0.2) } else { white.with_alpha(0.04) });
        p.stroke_rrect(rx, y, rw, 54.0, 11.0, if on { acc } else { white.with_alpha(0.10) }, 1.0);
        p.fill_circle(rx + 24.0, y + 27.0, 11.0, acc);
        p.text(&(i + 1).to_string(), rx + 13.0, y + 16.0, 22.0, 22.0, 12.0, Weight::Bold, Align::Center, white);
        p.text(t, rx + 46.0, y + 6.0, rw - 56.0, 20.0, 14.0, Weight::Bold, Align::Leading, white);
        p.text_wrapped(s, rx + 46.0, y + 26.0, rw - 56.0, 26.0, 11.5, Weight::Regular, Align::Leading, white.with_alpha(0.6));
    }
}

