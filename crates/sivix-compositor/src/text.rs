//! DirectWrite text with Adwaita Sans.
//!
//! A Latin subset of Adwaita Sans (variable weight, optical size pinned to 14 —
//! 330 KB) is compiled in, so the exe runs on its own. If the full font
//! (AdwaitaSans-Regular.ttf) sits in `fonts\` next to the exe or in
//! %LOCALAPPDATA%\SivixOS\fonts, that's used instead. Either way it's a private font
//! set — no system-wide install, no admin rights. Characters outside the subset (CJK
//! app names, …) fall back to Windows' fonts through DirectWrite's font fallback.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use windows::core::{Interface, Result, HSTRING, PCWSTR};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory3, IDWriteFactory5, IDWriteFontCollection, IDWriteFontFile,
    IDWriteFontSetBuilder1, IDWriteTextFormat, IDWriteTextLayout, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP,
};

use crate::paint::{Align, Weight};

static EMBEDDED: &[u8] = include_bytes!("AdwaitaSans-ui.ttf");

pub struct Fonts {
    factory: IDWriteFactory3,
    collection: Option<IDWriteFontCollection>,
    family: HSTRING,
    family_name: String,
    formats: RefCell<HashMap<(u32, Weight, Align), IDWriteTextFormat>>,
}

fn font_candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            v.push(dir.join("fonts").join("AdwaitaSans-Regular.ttf"));
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        v.push(
            PathBuf::from(local)
                .join("SivixOS")
                .join("fonts")
                .join("AdwaitaSans-Regular.ttf"),
        );
    }
    v
}

impl Fonts {
    pub fn new() -> Result<Self> {
        let factory: IDWriteFactory3 = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let private = font_candidates()
            .into_iter()
            .find(|p| p.exists())
            .and_then(|p| unsafe { Self::file_font(&factory, &p).ok() })
            .or_else(|| unsafe { Self::embedded_font(&factory).ok() })
            .and_then(|f| unsafe { Self::collection(&factory, &f).ok() });
        let (collection, family) = match private {
            Some(c) => (Some(c), "Adwaita Sans".to_string()),
            None => (None, Self::installed_family(&factory)),
        };
        Ok(Self {
            factory,
            collection,
            family: HSTRING::from(family.as_str()),
            family_name: family,
            formats: RefCell::new(HashMap::new()),
        })
    }

    unsafe fn file_font(
        factory: &IDWriteFactory3,
        path: &std::path::Path,
    ) -> Result<IDWriteFontFile> {
        factory.CreateFontFileReference(&HSTRING::from(path.as_os_str()), None)
    }

    unsafe fn embedded_font(factory: &IDWriteFactory3) -> Result<IDWriteFontFile> {
        let f5: IDWriteFactory5 = factory.cast()?;
        let loader = f5.CreateInMemoryFontFileLoader()?;
        f5.RegisterFontFileLoader(&loader)?;
        // The bytes are 'static, so DirectWrite can reference them without an owner.
        loader.CreateInMemoryFontFileReference(
            &f5,
            EMBEDDED.as_ptr() as *const core::ffi::c_void,
            EMBEDDED.len() as u32,
            None::<&windows::core::IUnknown>,
        )
    }

    unsafe fn collection(
        factory: &IDWriteFactory3,
        file: &IDWriteFontFile,
    ) -> Result<IDWriteFontCollection> {
        let builder: IDWriteFontSetBuilder1 = factory.CreateFontSetBuilder()?.cast()?;
        // Adds every named instance of the variable font (Regular, Medium, Bold, …).
        builder.AddFontFile(file)?;
        let set = builder.CreateFontSet()?;
        factory.CreateFontCollectionFromFontSet(&set)?.cast()
    }

    fn installed_family(factory: &IDWriteFactory3) -> String {
        unsafe {
            let mut sys = None;
            if factory
                .GetSystemFontCollection(false, &mut sys, false)
                .is_ok()
            {
                if let Some(sys) = sys {
                    for name in sivix_theme::FONT_FAMILIES {
                        let mut idx = 0u32;
                        let mut exists = windows::core::BOOL(0);
                        if sys
                            .FindFamilyName(&HSTRING::from(name), &mut idx, &mut exists)
                            .is_ok()
                            && exists.as_bool()
                        {
                            return name.to_string();
                        }
                    }
                }
            }
        }
        "Segoe UI Variable Text".into()
    }

    pub fn family(&self) -> String {
        self.family_name.clone()
    }

    fn format(&self, size: f32, weight: Weight, align: Align) -> Option<IDWriteTextFormat> {
        let key = ((size * 100.0) as u32, weight, align);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Some(f.clone());
        }
        let f = unsafe {
            let f = self
                .factory
                .CreateTextFormat(
                    &self.family,
                    self.collection.as_ref(),
                    DWRITE_FONT_WEIGHT(weight.value()),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    &HSTRING::from(""),
                )
                .ok()?;
            let _ = f.SetTextAlignment(match align {
                Align::Leading => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Trailing => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            f
        };
        self.formats.borrow_mut().insert(key, f.clone());
        Some(f)
    }

    pub fn layout(
        &self,
        text: &str,
        size: f32,
        weight: Weight,
        align: Align,
        w: f32,
        h: f32,
    ) -> Option<IDWriteTextLayout> {
        let fmt = self.format(size, weight, align)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            self.factory
                .CreateTextLayout(&wide, &fmt, w.max(1.0), h.max(1.0))
                .ok()
        }
    }

    /// A wrapping, top-aligned layout (paragraphs, descriptions).
    pub fn layout_wrapped(
        &self,
        text: &str,
        size: f32,
        weight: Weight,
        align: Align,
        w: f32,
        h: f32,
    ) -> Option<IDWriteTextLayout> {
        use windows::Win32::Graphics::DirectWrite::{
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_WORD_WRAPPING_WRAP,
        };
        let l = self.layout(text, size, weight, align, w, h)?;
        unsafe {
            let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        }
        Some(l)
    }

    pub fn measure(&self, text: &str, size: f32, weight: Weight) -> (f32, f32) {
        let Some(l) = self.layout(text, size, weight, Align::Leading, 10_000.0, 1_000.0) else {
            return (0.0, 0.0);
        };
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            if l.GetMetrics(&mut m).is_err() {
                return (0.0, 0.0);
            }
        }
        (m.widthIncludingTrailingWhitespace.ceil(), m.height.ceil())
    }
}

#[allow(dead_code)]
fn _unused(_: PCWSTR) {}
