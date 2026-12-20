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
    VK_BACK, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT,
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
const PAGES: usize = 11;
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
    /// "Restart now" / "Later" when Linux needs a restart.
    Restart,
    Later,
    /// Something inside the drawer or the compare table.
    Ov(OvHit),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ItemKind {
    Hero,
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
    /// Linux alongside Windows (WSL2).
    linux: Linux,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Linux {
    No,
    Apps,
    Desktop,
}

impl Linux {
    const ALL: [Linux; 3] = [Linux::No, Linux::Apps, Linux::Desktop];
    fn title(self) -> &'static str {
        match self {
            Linux::No => "No Linux",
            Linux::Apps => "Linux apps",
            Linux::Desktop => "GNOME desktop",
        }
    }
    fn blurb(self) -> &'static str {
        match self {
            Linux::No => "Keep Windows exactly as it is. You can add Linux later.",
            Linux::Apps => "Ubuntu with a terminal. Linux apps open as normal windows next to your Windows apps.",
            Linux::Desktop => "A full Linux desktop in one window, opened from a Linux Desktop icon in the app grid.",
        }
    }
    fn size(self) -> &'static str {
        match self {
            Linux::No => "Nothing to download",
            Linux::Apps => "About 1 GB",
            Linux::Desktop => "About 5 GB",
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
    /// Linux install (WSL2): finished or not asked for, and (percent, message).
    linux_done: AtomicBool,
    linux: Mutex<(u32, String)>,
    linux_restart: AtomicBool,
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
    restart_shown: bool,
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
            restart_shown: false,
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
            7..=9 => "Continue",
            10 => "Start Sivix OS",
            _ => "Next",
        }
    }

    fn skip_label(&self) -> &'static str {
        if (6..=9).contains(&self.page) {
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
                        "How much Linux do you want?",
                        "Linux can run inside Windows with WSL2, so both are open at once. No reboot.",
                    ),
                    0.0,
                    None,
                ));
                let (cw, gap) = (272.0, 22.0);
                let x0 = (FW - 3.0 * cw - 2.0 * gap) / 2.0;
                for (i, l) in Linux::ALL.into_iter().enumerate() {
                    items.push(self.item(
                        r,
                        Rect::new(x0 + i as f32 * (cw + gap), 122.0, cw, 322.0),
                        ItemKind::LinuxCard(l),
                        0.06 + i as f32 * 0.06,
                        Some(Hit::Linux(l)),
                    ));
                }
                items.push(self.item(
                    r,
                    Rect::new(x0, 458.0, FW - 2.0 * x0, 74.0),
                    ItemKind::LinuxNote,
                    0.26,
                    None,
                ));
            }
            10 => {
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
                if self.choice.linux != Linux::No {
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
            ItemKind::LinuxCard(l) => {
                let sel = choice.linux == l;
                p.fill_rrect(0.0, 0.0, r.w, r.h, 18.0, if sel { acc.with_alpha(0.14) } else { CARD });
                p.stroke_rrect(0.0, 0.0, r.w, r.h, 18.0, if sel { acc } else { CARD_BORDER }, if sel { 2.5 } else { 1.0 });
                // Picture: what you get.
                let (px, py, pw, ph) = (14.0, 14.0, r.w - 28.0, 140.0);
                let win_blue = Color::hex(0x1b5fc0);
                let lin_bg = Color::hex(0x4a1d4f);
                p.fill_rrect(px, py, pw, ph, 12.0, match l { Linux::No => win_blue, Linux::Apps => Color::hex(0x2a2a52), Linux::Desktop => lin_bg });
                let light = Color::hex(0xf3f4f6);
                let bar = Color::hex(0xd8dbe2);
                let term = Color::hex(0x1d1a24);
                let green = Color::hex(0x7ee787);
                match l {
                    Linux::No => {
                        let (wx, wy) = (px + pw / 2.0 - 90.0, py + 26.0);
                        p.fill_rrect(wx, wy, 180.0, 96.0, 8.0, light);
                        p.fill_rrect(wx, wy, 180.0, 16.0, 8.0, bar);
                        for (k, f) in [0.8_f32, 0.55, 0.7].iter().enumerate() {
                            p.fill_rrect(wx + 12.0, wy + 28.0 + k as f32 * 14.0, 156.0 * f, 7.0, 3.5, Color::hex(0xb8bcc7));
                        }
                    }
                    Linux::Apps => {
                        let (wx, wy) = (px + 18.0, py + 20.0);
                        p.fill_rrect(wx, wy, 140.0, 86.0, 8.0, light);
                        p.fill_rrect(wx, wy, 140.0, 14.0, 8.0, bar);
                        let (tx, ty) = (px + pw - 168.0, py + 46.0);
                        p.fill_rrect(tx, ty, 150.0, 82.0, 8.0, term);
                        p.fill_rrect(tx, ty, 150.0, 14.0, 8.0, Color::hex(0x2c2833));
                        p.text("$ python3", tx + 10.0, ty + 22.0, 130.0, 16.0, 11.0, Weight::Medium, Align::Leading, green);
                        p.text("$ gimp &", tx + 10.0, ty + 40.0, 130.0, 16.0, 11.0, Weight::Medium, Align::Leading, green);
                    }
                    Linux::Desktop => {
                        let (dx, dy, dw, dh) = (px + 20.0, py + 12.0, pw - 40.0, ph - 24.0);
                        p.fill_rrect(dx, dy, dw, dh, 8.0, Color::hex(0x6a1f45));
                        p.fill_rrect(dx, dy, dw, 10.0, 4.0, Color::BLACK);
                        p.fill_rrect(dx + 14.0, dy + 22.0, 90.0, 58.0, 5.0, Color::hex(0x242428));
                        p.fill_rrect(dx + 78.0, dy + 38.0, 100.0, 58.0, 5.0, light);
                        p.fill_rrect(dx + dw / 2.0 - 50.0, dy + dh - 14.0, 100.0, 10.0, 5.0, Color::WHITE.with_alpha(0.25));
                    }
                }
                // Radio, title, text, size.
                p.stroke_rrect(18.0, 172.0, 18.0, 18.0, 9.0, if sel { acc } else { Color::WHITE.with_alpha(0.35) }, 2.0);
                if sel {
                    p.fill_circle(27.0, 181.0, 4.5, acc);
                    p.fill_circle(r.w - 30.0, 181.0, 12.0, acc);
                    p.icon("object-select", r.w - 38.0, 173.0, 16.0, Color::WHITE);
                }
                p.text(l.title(), 46.0, 166.0, r.w - 90.0, 30.0, 18.0, Weight::Bold, Align::Leading, FG);
                p.text_wrapped(l.blurb(), 18.0, 204.0, r.w - 36.0, 72.0, 13.5, Weight::Regular, Align::Leading, DIM);
                p.fill_rrect(18.0, r.h - 40.0, 150.0, 26.0, 13.0, Color::WHITE.with_alpha(0.10));
                p.text(l.size(), 18.0, r.h - 40.0, 150.0, 26.0, 12.5, Weight::Medium, Align::Center, Color::WHITE.with_alpha(0.85));
            }
            ItemKind::LinuxNote => {
                p.fill_rrect(0.0, 0.0, r.w, r.h, 16.0, CARD);
                p.fill_circle(34.0, r.h / 2.0, 16.0, acc);
                p.text("?", 18.0, r.h / 2.0 - 16.0, 32.0, 32.0, 16.0, Weight::Bold, Align::Center, Color::WHITE);
                p.text_wrapped(
                    "How it works: WSL2 is a built-in Windows feature that runs Linux in a small virtual machine. It starts in about a second, can use your GPU, and your Windows files stay where they are. Windows asks you to approve the install once.",
                    66.0, 12.0, r.w - 84.0, r.h - 20.0, 13.0, Weight::Regular, Align::Leading, Color::WHITE.with_alpha(0.8));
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
                        Linux::No => "No Linux. You can add it later.".to_string(),
                        l => format!("{} with WSL2 ({}). Windows asks you to approve it, then a window shows the install.", l.title(), l.size().to_lowercase()),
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
                let (pct, msg) = self.shared.linux.lock().unwrap().clone();
                let done = self.shared.linux_done.load(Ordering::Acquire);
                let bw = r.w;
                p.fill_rrect(0.0, 0.0, bw, 10.0, 5.0, Color::WHITE.with_alpha(0.10));
                let fw = (bw * pct.min(100) as f32 / 100.0).max(10.0);
                p.fill_rrect(0.0, 0.0, fw, 10.0, 5.0, acc);
                if !done {
                    // A soft glint sweeping along the filled part, so it never looks stuck.
                    let t = (now_seconds() * 0.6).fract() as f32;
                    let gx = -60.0 + t * (fw + 60.0);
                    p.push_clip(0.0, 0.0, fw, 10.0);
                    p.fill_rrect(gx, 0.0, 60.0, 10.0, 5.0, Color::WHITE.with_alpha(0.35));
                    p.pop_clip();
                }
                let line = if msg.is_empty() { "Waiting for the administrator prompt".to_string() } else { msg };
                p.text(&line, 0.0, 22.0, bw - 60.0, 24.0, 14.5, Weight::Medium, Align::Leading, FG);
                p.text(&format!("{pct}%"), bw - 60.0, 22.0, 60.0, 24.0, 14.5, Weight::Bold, Align::Trailing, DIM);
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
                    "Sivix OS will open the Linux setup again by itself after the restart."
                } else if linux_busy {
                    "Allow the administrator prompt. You can leave this running; it takes a while."
                } else if busy {
                    "Tidying up Windows… allow the administrator prompt, then give it a minute."
                } else {
                    "Sivix OS is starting…"
                };
                p.text(line, 0.0, 62.0, r.w, 28.0, 16.5, Weight::Regular, Align::Center, DIM);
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
            self.show_page(self.page + 1, 1.0);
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
            self.show_page(self.page - 1, -1.0);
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
            9 => self.choice.linux = Linux::No,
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
        if self.choice.linux != Linux::No {
            self.install_linux(self.choice.linux == Linux::Desktop);
        } else {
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
            Hit::Restart => {
                log::line("setup: restarting to finish Linux");
                crate::firstrun::start_at_sign_in();
                use std::os::windows::process::CommandExt;
                let _ = std::process::Command::new("shutdown.exe")
                    .args(["/r", "/t", "0"])
                    .creation_flags(0x0800_0000)
                    .spawn();
            }
            Hit::Later => {
                self.shared.linux_done.store(true, Ordering::Release);
                self.kick();
            }
            Hit::Linux(l) => {
                if self.choice.linux != l {
                    self.choice.linux = l;
                    self.redraw_selection();
                }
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
                    self.show_page(PAGES, 0.0);
                }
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
            }
            WM_LBUTTONUP => {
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

        if self.finishing {
            self.finish_t += dt;
            moving = true;
            let all_done = self.shared.applied.load(Ordering::Acquire)
                && self.shared.speed_done.load(Ordering::Acquire)
                && self.shared.linux_done.load(Ordering::Acquire);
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
    s.choice.linux = if desktop { Linux::Desktop } else { Linux::Apps };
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

impl Setup {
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
            *shared.linux.lock().unwrap() = (0, msg.to_string());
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
                        *shared.linux.lock().unwrap() = (0, "Linux didn't start. You can add it later by running setup again.".into());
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
                *shared.linux.lock().unwrap() = (pct, msg.clone());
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
                    std::thread::sleep(std::time::Duration::from_secs(if state == "done" { 2 } else { 7 }));
                    break;
                }
            }
            shared.linux_done.store(true, Ordering::Release);
            poke();
        });
    }
}
