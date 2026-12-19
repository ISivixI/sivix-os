//! A background thread that asks the shell for thumbnails and folder item counts, so
//! scrolling never waits on the disk.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

use windows::core::{Interface, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{
    IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK,
    SIIGBF_ICONONLY, SIIGBF_THUMBNAILONLY,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub enum Job {
    Thumb { path: PathBuf, icon: bool },
    Count { path: PathBuf },
}

pub enum Done {
    /// Premultiplied BGRA.
    Thumb {
        path: PathBuf,
        w: u32,
        h: u32,
        bgra: Vec<u8>,
    },
    NoThumb {
        path: PathBuf,
    },
    Count {
        path: PathBuf,
        n: Option<usize>,
    },
}

pub struct Worker {
    tx: Sender<(u32, Job)>,
    results: Arc<Mutex<Vec<Done>>>,
    generation: Arc<AtomicU32>,
}

const THUMB_PX: i32 = 256;

impl Worker {
    pub fn start(hwnd: HWND, msg: u32) -> Self {
        let (tx, rx) = channel::<(u32, Job)>();
        let results: Arc<Mutex<Vec<Done>>> = Arc::new(Mutex::new(Vec::new()));
        let generation = Arc::new(AtomicU32::new(0));
        let (res, generation2) = (results.clone(), generation.clone());
        let target = hwnd.0 as isize;
        let _ = std::thread::Builder::new()
            .name("sivix-files-thumbs".into())
            .spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                }
                while let Ok((gen, job)) = rx.recv() {
                    // The user already left that folder.
                    if gen != generation2.load(Ordering::Relaxed) {
                        continue;
                    }
                    let done = match job {
                        Job::Thumb { path, icon } => match unsafe { shell_image(&path, icon) } {
                            Some((w, h, bgra)) => Done::Thumb { path, w, h, bgra },
                            None => Done::NoThumb { path },
                        },
                        Job::Count { path } => {
                            let n = std::fs::read_dir(&path).ok().map(|d| d.count());
                            Done::Count { path, n }
                        }
                    };
                    if let Ok(mut r) = res.lock() {
                        r.push(done);
                    }
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(target as *mut c_void)),
                            msg,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            });
        Self {
            tx,
            results,
            generation,
        }
    }

    pub fn submit(&self, job: Job) {
        let _ = self
            .tx
            .send((self.generation.load(Ordering::Relaxed), job));
    }

    /// Everything queued for the previous folder is skipped from now on.
    pub fn new_folder(&self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
    }

    pub fn drain(&self) -> Vec<Done> {
        self.results
            .lock()
            .map(|mut r| std::mem::take(&mut *r))
            .unwrap_or_default()
    }
}

unsafe fn shell_image(path: &Path, icon: bool) -> Option<(u32, u32, Vec<u8>)> {
    let name = HSTRING::from(path.as_os_str());
    let item: IShellItem = SHCreateItemFromParsingName(&name, None).ok()?;
    let factory: IShellItemImageFactory = item.cast().ok()?;
    let flags = if icon {
        SIIGBF_ICONONLY
    } else {
        SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK
    };
    let hbmp = factory
        .GetImage(
            SIZE {
                cx: THUMB_PX,
                cy: THUMB_PX,
            },
            flags,
        )
        .ok()?;

    let mut bm = BITMAP::default();
    let got = GetObjectW(
        hbmp.into(),
        std::mem::size_of::<BITMAP>() as i32,
        Some(&mut bm as *mut BITMAP as *mut c_void),
    );
    if got == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
        let _ = DeleteObject(hbmp.into());
        return None;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight);
    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            // Negative height: top-down rows, whatever the source's orientation.
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let hdc = GetDC(None);
    let lines = GetDIBits(
        hdc,
        hbmp,
        0,
        h as u32,
        Some(buf.as_mut_ptr() as *mut c_void),
        &mut bmi,
        DIB_RGB_COLORS,
    );
    ReleaseDC(None, hdc);
    let _ = DeleteObject(hbmp.into());
    if lines == 0 {
        return None;
    }

    if icon {
        // App icons carry real alpha; the GPU wants it premultiplied.
        for px in buf.chunks_exact_mut(4) {
            let a = px[3] as u32;
            px[0] = (px[0] as u32 * a / 255) as u8;
            px[1] = (px[1] as u32 * a / 255) as u8;
            px[2] = (px[2] as u32 * a / 255) as u8;
        }
    } else {
        // Photo thumbnails are opaque; some providers leave alpha at 0.
        for px in buf.chunks_exact_mut(4) {
            px[3] = 255;
        }
    }
    Some((w as u32, h as u32, buf))
}
