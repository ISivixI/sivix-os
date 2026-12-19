//! The frame clock: wakes the UI thread once per compositor frame *only while something
//! animates*, and sleeps on an event otherwise (zero CPU when idle).
//!
//! Windows 11's `DCompositionWaitForCompositorClock` returns on every DWM composition
//! tick — DWM composes in step with each monitor's own vblank, so commits made on a
//! tick show up on the very next refresh of every screen (60–240 Hz, per monitor).
//! On older builds it falls back to `DwmFlush`. Never a sleep timer.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::Arc;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WAIT_FAILED, WPARAM};
use windows::Win32::Graphics::DirectComposition::DCompositionWaitForCompositorClock;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject, INFINITE};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

struct Shared {
    active: AtomicBool,
    /// A tick message is queued and not yet handled: don't queue another (coalescing,
    /// so a slow frame can never build up a backlog).
    pending: AtomicBool,
    wake: AtomicIsize, // HANDLE as integer, so the struct is Send
    target: AtomicIsize,
    message: AtomicU32,
    quit: AtomicBool,
}

pub struct FrameClock {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// High-resolution monotonic time in seconds.
pub fn now_seconds() -> f64 {
    let (mut c, mut f) = (0i64, 0i64);
    unsafe {
        let _ = QueryPerformanceCounter(&mut c);
        let _ = QueryPerformanceFrequency(&mut f);
    }
    c as f64 / f.max(1) as f64
}

impl FrameClock {
    /// Ticks arrive as `message` posted to `target`; call [`FrameClock::ack`] when one is handled.
    pub fn start(target: HWND, message: u32) -> Self {
        let wake = unsafe { CreateEventW(None, false, false, None).unwrap_or_default() };
        let shared = Arc::new(Shared {
            active: AtomicBool::new(false),
            pending: AtomicBool::new(false),
            wake: AtomicIsize::new(wake.0 as isize),
            target: AtomicIsize::new(target.0 as isize),
            message: AtomicU32::new(message),
            quit: AtomicBool::new(false),
        });
        let s = shared.clone();
        let thread = std::thread::Builder::new()
            .name("sivix-frame-clock".into())
            .spawn(move || run(s))
            .ok();
        Self { shared, thread }
    }

    /// Start ticking (no-op if already ticking).
    pub fn request(&self) {
        if !self.shared.active.swap(true, Ordering::AcqRel) {
            unsafe {
                let _ = SetEvent(HANDLE(self.shared.wake.load(Ordering::Relaxed) as *mut _));
            }
        }
    }

    /// Nothing is animating: stop after the current tick.
    pub fn idle(&self) {
        self.shared.active.store(false, Ordering::Release);
    }

    pub fn is_active(&self) -> bool {
        self.shared.active.load(Ordering::Acquire)
    }

    /// The UI thread handled a tick message.
    pub fn ack(&self) {
        self.shared.pending.store(false, Ordering::Release);
    }
}

fn run(s: Arc<Shared>) {
    let wake = HANDLE(s.wake.load(Ordering::Relaxed) as *mut _);
    let mut use_flush = false;
    loop {
        if s.quit.load(Ordering::Acquire) {
            break;
        }
        if !s.active.load(Ordering::Acquire) {
            unsafe { WaitForSingleObject(wake, INFINITE) };
            continue;
        }
        if !use_flush {
            // Returns on the next compositor tick (or after 100 ms if DWM is idle).
            let r = unsafe { DCompositionWaitForCompositorClock(None, 100) };
            if r == WAIT_FAILED.0 {
                use_flush = true;
            }
        }
        if use_flush && unsafe { DwmFlush() }.is_err() {
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        if !s.pending.swap(true, Ordering::AcqRel) {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(s.target.load(Ordering::Relaxed) as *mut _)),
                    s.message.load(Ordering::Relaxed),
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

impl Drop for FrameClock {
    fn drop(&mut self) {
        self.shared.quit.store(true, Ordering::Release);
        let wake = HANDLE(self.shared.wake.load(Ordering::Relaxed) as *mut _);
        unsafe {
            let _ = SetEvent(wake);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        unsafe {
            let _ = CloseHandle(wake);
        }
    }
}
