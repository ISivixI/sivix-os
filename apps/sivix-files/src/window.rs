//! The Win32 side: window class, frame (borderless but resizable, with a shadow), message
//! routing, and the single-instance hand-off.

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;

use sivix_compositor::{FrameClock, Gpu, Layer, WindowTarget};
use sivix_files_core::{History, Layout, Selection};
use sivix_platform::sys;
use sivix_theme::motion::Animated;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::*;
use crate::input::{caption_zone, TIMER_CARET};
use crate::shellops;
use crate::thumbs::Worker;

const CLASS: PCWSTR = w!("SivixFilesWindow");
pub const WM_FRAME: u32 = WM_APP + 1;
pub const WM_WORKER: u32 = WM_APP + 2;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn loword(v: isize) -> i32 {
    (v & 0xffff) as u16 as i16 as i32
}
fn hiword(v: isize) -> i32 {
    ((v >> 16) & 0xffff) as u16 as i16 as i32
}

/// Runs `f`, then anything it asked for that can't happen while the app is borrowed:
/// context menus and message boxes both run nested message loops.
fn handle(f: impl FnOnce(&mut App)) {
    with_app(|app| {
        f(app);
        app.animate();
        app.flush();
    });
    loop {
        let menu = with_app(|a| a.st.menu_req.take()).flatten();
        let notices = with_app(|a| std::mem::take(&mut a.st.notices)).unwrap_or_default();
        if menu.is_none() && notices.is_empty() {
            break;
        }
        for n in notices {
            sys::message("Sivix Files", &n);
        }
        if let Some((items, x, y)) = menu {
            let owner = with_app(|a| sys::raw(a.st.hwnd)).unwrap_or(0);
            let id = sys::popup_menu(owner, &items, x, y, false);
            if let Some(id) = id {
                with_app(|a| {
                    a.command(id);
                    a.animate();
                    a.flush();
                });
            }
        }
    }
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCCALCSIZE if wp.0 != 0 => return LRESULT(0),
        WM_NCACTIVATE => return LRESULT(1),
        WM_ERASEBKGND => return LRESULT(1),
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lp.0 as *mut MINMAXINFO);
            let dpi = GetDpiForWindow(h).max(96) as f32;
            let s = dpi / 96.0;
            mmi.ptMinTrackSize.x = (840.0 * s) as i32;
            mmi.ptMinTrackSize.y = (520.0 * s) as i32;
            // Maximise to the work area, not over the taskbar.
            let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(mon, &mut mi).as_bool() {
                mmi.ptMaxPosition.x = mi.rcWork.left - mi.rcMonitor.left;
                mmi.ptMaxPosition.y = mi.rcWork.top - mi.rcMonitor.top;
                mmi.ptMaxSize.x = mi.rcWork.right - mi.rcWork.left;
                mmi.ptMaxSize.y = mi.rcWork.bottom - mi.rcWork.top;
            }
            return LRESULT(0);
        }
        WM_NCHITTEST => {
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            let (x, y) = (loword(lp.0) - r.left, hiword(lp.0) - r.top);
            let (pw, ph) = (r.right - r.left, r.bottom - r.top);
            let dpi = GetDpiForWindow(h).max(96) as f32;
            let s = dpi / 96.0;
            if !IsZoomed(h).as_bool() {
                let b = (7.0 * s) as i32;
                let c = (14.0 * s) as i32;
                let (l, rt, t, bt) = (x < b, x >= pw - b, y < b, y >= ph - b);
                if (l && y < c) || (t && x < c) {
                    return LRESULT(HTTOPLEFT as isize);
                }
                if (rt && y < c) || (t && x >= pw - c) {
                    return LRESULT(HTTOPRIGHT as isize);
                }
                if (l && y >= ph - c) || (bt && x < c) {
                    return LRESULT(HTBOTTOMLEFT as isize);
                }
                if (rt && y >= ph - c) || (bt && x >= pw - c) {
                    return LRESULT(HTBOTTOMRIGHT as isize);
                }
                if l {
                    return LRESULT(HTLEFT as isize);
                }
                if rt {
                    return LRESULT(HTRIGHT as isize);
                }
                if t {
                    return LRESULT(HTTOP as isize);
                }
                if bt {
                    return LRESULT(HTBOTTOM as isize);
                }
            }
            let caption = with_app(|a| {
                caption_zone(&a.st, x as f32 / s, y as f32 / s, &a.gfx.gpu)
            })
            .unwrap_or(false);
            return LRESULT(if caption { HTCAPTION } else { HTCLIENT } as isize);
        }
        WM_SIZE => {
            if wp.0 as u32 != SIZE_MINIMIZED {
                let (cw, ch) = (loword(lp.0) as u32, hiword(lp.0) as u32);
                handle(|a| {
                    a.st.pw = cw.max(1);
                    a.st.ph = ch.max(1);
                    a.st.maximized = wp.0 as u32 == SIZE_MAXIMIZED;
                    if !a.st.maximized {
                        let s = a.st.scale.max(0.5);
                        a.st.norm_size = Some(((cw as f32 / s).round() as u32, (ch as f32 / s).round() as u32));
                    }
                    a.st.relayout();
                    a.st.dirty = Dirty::all();
                });
            }
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let dpi = loword(wp.0 as isize) as f32;
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(
                h,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            handle(|a| {
                a.st.scale = dpi / 96.0;
                a.st.relayout();
                a.st.dirty = Dirty::all();
            });
            return LRESULT(0);
        }
        WM_MOUSEMOVE => handle(|a| a.mouse_move(lp)),
        WM_MOUSELEAVE => handle(|a| a.mouse_leave()),
        WM_LBUTTONDOWN => {
            let _ = SetFocus(Some(h));
            let _ = SetCapture(h);
            handle(|a| a.lbutton_down(lp));
        }
        WM_LBUTTONUP => {
            let _ = ReleaseCapture();
            handle(|a| a.lbutton_up(lp));
        }
        WM_LBUTTONDBLCLK => handle(|a| a.lbutton_dblclk(lp)),
        WM_RBUTTONUP => handle(|a| a.right_click(lp)),
        WM_XBUTTONUP => {
            handle(|a| a.xbutton_up(wp));
            return LRESULT(1);
        }
        WM_MOUSEWHEEL => handle(|a| a.wheel(wp)),
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            handle(|a| a.key_down(wp));
            // Alt+arrows are ours; don't let the system menu eat them.
            if msg == WM_KEYDOWN {
                return LRESULT(0);
            }
        }
        WM_CHAR => handle(|a| a.char_typed(wp)),
        WM_TIMER if wp.0 == TIMER_CARET => handle(|a| a.caret_tick()),
        WM_ACTIVATE => {
            if (wp.0 & 0xffff) != 0 {
                // Pick up changes made elsewhere while we were in the background.
                handle(|a| {
                    // A look picked in Settings applies to this open window.
                    let look = sivix_core::config::Config::load().files_look;
                    if look != a.st.look {
                        a.st.look = look;
                        a.st.relayout();
                        a.st.dirty = Dirty::all();
                    }
                    if a.st.focus == Focus::List {
                        a.st.load_current(true);
                    }
                });
            }
        }
        WM_FRAME => {
            if with_app(|a| a.on_frame()).is_none() {
                let _ = PostMessageW(Some(h), WM_FRAME, WPARAM(0), LPARAM(0));
            }
            return LRESULT(0);
        }
        WM_WORKER => {
            if with_app(|a| a.on_worker()).is_none() {
                let _ = PostMessageW(Some(h), WM_WORKER, WPARAM(0), LPARAM(0));
            }
            return LRESULT(0);
        }
        WM_COPYDATA => {
            let cd = &*(lp.0 as *const COPYDATASTRUCT);
            if cd.dwData == 0x5346 && !cd.lpData.is_null() {
                let units = std::slice::from_raw_parts(cd.lpData as *const u16, cd.cbData as usize / 2);
                let text = String::from_utf16_lossy(units).trim_end_matches('\0').to_string();
                handle(|a| a.go(PathBuf::from(text)));
                bring_to_front(h);
            }
            return LRESULT(1);
        }
        WM_DESTROY => {
            with_app(|a| a.st.save_prefs());
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

fn bring_to_front(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
}

/// If Sivix Files is already open, hand it the path and return true.
fn forward_to_running(path: &Option<PathBuf>) -> bool {
    unsafe {
        let Ok(existing) = FindWindowW(CLASS, PCWSTR::null()) else {
            return false;
        };
        if existing.0.is_null() {
            return false;
        }
        if let Some(p) = path {
            let wide: Vec<u16> = p.as_os_str().to_string_lossy().encode_utf16().collect();
            let cd = COPYDATASTRUCT {
                dwData: 0x5346,
                cbData: (wide.len() * 2) as u32,
                lpData: wide.as_ptr() as *mut c_void,
            };
            let _ = SendMessageW(
                existing,
                WM_COPYDATA,
                Some(WPARAM(0)),
                Some(LPARAM(&cd as *const COPYDATASTRUCT as isize)),
            );
        }
        bring_to_front(existing);
        true
    }
}

pub fn run() -> windows::core::Result<()> {
    let arg = std::env::args_os().nth(1).map(PathBuf::from);
    if forward_to_running(&arg) {
        return Ok(());
    }
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        );
        let inst = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        // Size: roomy, but never bigger than the screen.
        let dpi = GetDpiForSystem().max(96) as f32;
        let s = dpi / 96.0;
        let mut work = RECT::default();
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut work as *mut RECT as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        let (ww, wh) = ((work.right - work.left) as f32, (work.bottom - work.top) as f32);
        let prefs = load_prefs();
        let (lw, lh) = prefs.size.map(|(a, b)| (a as f32, b as f32)).unwrap_or((1180.0, 720.0));
        let w = (lw * s).min(ww * 0.98);
        let h = (lh * s).min(wh * 0.98);
        let x = work.left as f32 + (ww - w) / 2.0;
        let y = work.top as f32 + (wh - h) / 2.0;

        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_APPWINDOW,
            CLASS,
            w!("Files"),
            WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU,
            x as i32,
            y as i32,
            w as i32,
            h as i32,
            None,
            None,
            Some(inst.into()),
            None,
        )?;
        style_window(hwnd);

        let gpu = Gpu::new()?;
        let target = WindowTarget::new(&gpu, hwnd)?;
        target.root.set_group_opacity(true);
        let mk = |gpu: &Gpu, root: &Layer| {
            let l = Layer::new(gpu).expect("visual");
            let _ = root.add(&l);
            l
        };
        let (side, content, header, status) = (
            mk(&gpu, &target.root),
            mk(&gpu, &target.root),
            mk(&gpu, &target.root),
            mk(&gpu, &target.root),
        );
        let clock = FrameClock::start(hwnd, WM_FRAME);

        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let places = shellops::places();
        let start = arg
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| places.home.clone());
        let mut open_anim = Animated::ease(0.0, 200.0);
        open_anim.set_target(1.0);

        let look = sivix_core::config::Config::load().files_look;
        sivix_core::log::line(&format!("files: starting with the {} look", look.label()));
        let st = State {
            hwnd,
            scale,
            pw: (client.right - client.left).max(1) as u32,
            ph: (client.bottom - client.top).max(1) as u32,
            maximized: false,
            look,
            norm_size: prefs.size,
            places,
            drives: shellops::drives(),
            starred: load_starred(),
            hist: History::new(start),
            all: Vec::new(),
            items: Vec::new(),
            folders: 0,
            layout: Layout::new(prefs.mode, 900.0, 0, 0),
            load_error: None,
            sel: Selection::default(),
            hover: Hit::None,
            mouse_down: None,
            mode: prefs.mode,
            sort: prefs.sort,
            asc: prefs.ascending,
            show_hidden: prefs.show_hidden,
            scroll: Animated::spring(0.0, 220.0),
            focus: Focus::List,
            search: None,
            path_edit: None,
            rename: None,
            caret_on: true,
            entering: Animated::ease(1.0, 170.0),
            open_anim,
            purge_pending: false,
            purge_all: false,
            worker: Worker::start(hwnd, WM_WORKER),
            free: None,
            now: shellops::now(),
            reveal: None,
            pending_high: None,
            last_frame: None,
            dirty: Dirty::all(),
            tracking: false,
            menu_req: None,
            notices: Vec::new(),
        };
        let mut app = App {
            gfx: Gfx {
                gpu,
                target,
                clock,
                side,
                header,
                content,
                status,
                cache: Default::default(),
            },
            st,
        };
        sys::set_menu_theme(true);
        app.st.load_current(false);
        app.st.entering.snap(1.0);
        app.st.open_anim.snap(0.0);
        app.st.open_anim.set_target(1.0);
        app.flush();
        app.animate();
        APP.with(|a| *a.borrow_mut() = Some(app));

        let _ = ShowWindow(hwnd, if prefs.maximized { SW_SHOWMAXIMIZED } else { SW_SHOW });
        let _ = SetForegroundWindow(hwnd);
        // Frames while the open animation plays.
        with_app(|a| {
            a.animate();
        });

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        APP.with(|a| *a.borrow_mut() = None);
    }
    Ok(())
}

unsafe fn style_window(hwnd: HWND) {
    // Native shadow and rounded corners on a frameless window, dark title tint.
    let margins = MARGINS {
        cxLeftWidth: 1,
        cxRightWidth: 1,
        cyTopHeight: 1,
        cyBottomHeight: 1,
    };
    let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    let round = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        &round as *const _ as *const c_void,
        std::mem::size_of_val(&round) as u32,
    );
    let dark: i32 = 1;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &dark as *const i32 as *const c_void,
        4,
    );
    // The app icon (resource #1) for the dock, Alt+Tab and the taskbar.
    if let Ok(module) = GetModuleHandleW(None) {
        if let Ok(icon) = LoadIconW(Some(module.into()), PCWSTR(std::ptr::without_provenance::<u16>(1))) {
            for kind in [ICON_BIG, ICON_SMALL] {
                let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(kind as usize)), Some(LPARAM(icon.0 as isize)));
            }
        }
    }
}
