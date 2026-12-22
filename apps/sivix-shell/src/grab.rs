//! Window snapshots for the Activities overview.
//!
//! `PrintWindow` asks the window to paint itself, which can block for as long as the
//! window's own thread does, so snapshots are taken on a worker thread and delivered
//! with a message, like icons. A window that Windows reports as hung is skipped.

use std::ffi::c_void;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HALFTONE, HGDIOBJ, SRCCOPY,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, IsHungAppWindow, IsIconic, IsWindow, PostMessageW,
};

/// `PW_RENDERFULLCONTENT`: also captures windows drawn by the GPU (browsers, Electron).
const RENDER_FULL_CONTENT: u32 = 2;

pub struct Thumb {
    pub hwnd: isize,
    pub w: u32,
    pub h: u32,
    /// Opaque BGRA (so already premultiplied).
    pub bgra: Vec<u8>,
}

/// Where a snapshot of `hwnd` would come out: the window's size scaled to fit the box,
/// never enlarged.
pub fn fit(w: i32, h: i32, max_w: u32, max_h: u32) -> (u32, u32) {
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    let k = (max_w as f32 / w).min(max_h as f32 / h).min(1.0);
    (((w * k).round() as u32).max(1), ((h * k).round() as u32).max(1))
}

fn capture(hwnd: isize, max_w: u32, max_h: u32) -> Option<Thumb> {
    unsafe {
        let h = HWND(hwnd as *mut c_void);
        if !IsWindow(Some(h)).as_bool() || IsIconic(h).as_bool() || IsHungAppWindow(h).as_bool() {
            return None;
        }
        let mut r = RECT::default();
        GetWindowRect(h, &mut r).ok()?;
        let (sw, sh) = (r.right - r.left, r.bottom - r.top);
        if sw < 8 || sh < 8 {
            return None;
        }
        let (tw, th) = fit(sw, sh, max_w, max_h);
        let screen = GetDC(None);
        let src = CreateCompatibleDC(Some(screen));
        let dst = CreateCompatibleDC(Some(screen));
        let src_bmp = CreateCompatibleBitmap(screen, sw, sh);
        let dst_bmp = CreateCompatibleBitmap(screen, tw as i32, th as i32);
        let old_src = SelectObject(src, HGDIOBJ(src_bmp.0));
        let old_dst = SelectObject(dst, HGDIOBJ(dst_bmp.0));
        let painted = PrintWindow(h, src, PRINT_WINDOW_FLAGS(RENDER_FULL_CONTENT)).as_bool();
        let mut out = None;
        if painted {
            SetStretchBltMode(dst, HALFTONE);
            let ok = StretchBlt(
                dst, 0, 0, tw as i32, th as i32, Some(src), 0, 0, sw, sh, SRCCOPY,
            )
            .as_bool();
            // Read the pixels with the bitmap deselected.
            SelectObject(dst, old_dst);
            if ok {
                let mut info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: tw as i32,
                        biHeight: -(th as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut px = vec![0u8; (tw * th * 4) as usize];
                let lines = GetDIBits(
                    dst,
                    dst_bmp,
                    0,
                    th,
                    Some(px.as_mut_ptr() as *mut c_void),
                    &mut info,
                    DIB_RGB_COLORS,
                );
                if lines != 0 {
                    for p in px.chunks_exact_mut(4) {
                        p[3] = 255;
                    }
                    // A window that painted nothing comes back all black: not worth showing.
                    if px.chunks_exact(4).any(|p| p[0] | p[1] | p[2] != 0) {
                        out = Some(Thumb { hwnd, w: tw, h: th, bgra: px });
                    }
                }
            }
        } else {
            SelectObject(dst, old_dst);
        }
        SelectObject(src, old_src);
        let _ = DeleteObject(HGDIOBJ(src_bmp.0));
        let _ = DeleteObject(HGDIOBJ(dst_bmp.0));
        let _ = DeleteDC(src);
        let _ = DeleteDC(dst);
        ReleaseDC(None, screen);
        out
    }
}

/// A picture of a whole window in its real size, cut to `part` ([left, top, right, bottom]
/// inside the window). Slow (it can wait for the window's own thread): not for the UI thread.
pub fn capture_part(hwnd: isize, part: [i32; 4]) -> Option<Thumb> {
    unsafe {
        let h = HWND(hwnd as *mut c_void);
        if !IsWindow(Some(h)).as_bool() || IsIconic(h).as_bool() || IsHungAppWindow(h).as_bool() {
            return None;
        }
        let mut r = RECT::default();
        GetWindowRect(h, &mut r).ok()?;
        let (sw, sh) = (r.right - r.left, r.bottom - r.top);
        let (w, ht) = (part[2] - part[0], part[3] - part[1]);
        if part[0] < 0 || part[1] < 0 || part[2] > sw || part[3] > sh || w < 8 || ht < 8 {
            return None;
        }
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, sw, sh);
        let old = SelectObject(dc, HGDIOBJ(bmp.0));
        let painted = PrintWindow(h, dc, PRINT_WINDOW_FLAGS(RENDER_FULL_CONTENT)).as_bool();
        SelectObject(dc, old);
        let mut out = None;
        if painted {
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: sw,
                    biHeight: -sh,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut all = vec![0u8; sw as usize * sh as usize * 4];
            let lines = GetDIBits(dc, bmp, 0, sh as u32, Some(all.as_mut_ptr() as *mut c_void), &mut info, DIB_RGB_COLORS);
            if lines == sh {
                let mut px = Vec::with_capacity(w as usize * ht as usize * 4);
                for y in part[1]..part[3] {
                    let at = (y as usize * sw as usize + part[0] as usize) * 4;
                    px.extend_from_slice(&all[at..at + w as usize * 4]);
                }
                let mut blank = true;
                for p in px.chunks_exact_mut(4) {
                    blank &= p[0] | p[1] | p[2] == 0;
                    p[3] = 255;
                }
                if !blank {
                    out = Some(Thumb { hwnd, w: w as u32, h: ht as u32, bgra: px });
                }
            }
        }
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        out
    }
}

pub struct Grabber {
    tx: Sender<(isize, u32, u32)>,
    pub done: Arc<Mutex<Vec<Thumb>>>,
}

impl Grabber {
    pub fn start(notify: HWND, msg: u32, kind: usize) -> Self {
        let done = Arc::new(Mutex::new(Vec::new()));
        let (tx, rx) = channel::<(isize, u32, u32)>();
        let out = done.clone();
        let target = notify.0 as isize;
        let _ = std::thread::Builder::new()
            .name("sivix-grab".into())
            .spawn(move || {
                while let Ok((hwnd, w, h)) = rx.recv() {
                    if let Some(t) = capture(hwnd, w, h) {
                        out.lock().unwrap().push(t);
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(target as *mut c_void)),
                                msg,
                                WPARAM(kind),
                                LPARAM(0),
                            );
                        }
                    }
                }
            });
        Self { tx, done }
    }

    pub fn request(&self, hwnd: isize, max_w: u32, max_h: u32) {
        let _ = self.tx.send((hwnd, max_w, max_h));
    }
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn fits_without_enlarging() {
        assert_eq!(fit(1920, 1080, 480, 300), (480, 270));
        assert_eq!(fit(400, 300, 480, 300), (400, 300));
        assert_eq!(fit(600, 1200, 480, 300), (150, 300));
        assert_eq!(fit(0, 0, 480, 300), (1, 1));
    }
}
