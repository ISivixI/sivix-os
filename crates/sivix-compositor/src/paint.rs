//! `Painter`: the few drawing primitives the shell needs, in logical pixels.
//! Only used while a layer's content is (re)drawn — never per animation frame.

use windows::core::{Interface, HSTRING};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1DeviceContext, ID2D1DeviceContext5, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_NONE,
    D2D1_BITMAP_PROPERTIES1,
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows_numerics::{Matrix3x2, Vector2};

use crate::{Color, Gpu};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Medium,
    Semibold,
    Bold,
}

impl Weight {
    pub fn value(self) -> i32 {
        match self {
            Weight::Regular => 400,
            Weight::Medium => 500,
            Weight::Semibold => 600,
            Weight::Bold => 700,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Align {
    Leading,
    Center,
    Trailing,
}

pub struct Painter<'a> {
    pub gpu: &'a Gpu,
    pub dc: ID2D1DeviceContext,
    pub scale: f32,
    ox: f32,
    oy: f32,
    /// Size of the drawable area in logical px.
    pub width: f32,
    pub height: f32,
}

fn color_f(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

impl<'a> Painter<'a> {
    pub(crate) fn new(
        gpu: &'a Gpu,
        dc: ID2D1DeviceContext,
        scale: f32,
        ox: f32,
        oy: f32,
        w: u32,
        h: u32,
    ) -> Self {
        unsafe {
            // DComp may hand out a region of a shared atlas: clip to our own rectangle.
            dc.SetTransform(&Matrix3x2::identity());
            dc.PushAxisAlignedClip(
                &rect(ox, oy, w as f32, h as f32),
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
            dc.SetTransform(&Matrix3x2 {
                m11: scale,
                m12: 0.0,
                m21: 0.0,
                m22: scale,
                m31: ox,
                m32: oy,
            });
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }
        Self {
            gpu,
            dc,
            scale,
            ox,
            oy,
            width: w as f32 / scale,
            height: h as f32 / scale,
        }
    }

    fn base(&self) -> Matrix3x2 {
        Matrix3x2 {
            m11: self.scale,
            m12: 0.0,
            m21: 0.0,
            m22: self.scale,
            m31: self.ox,
            m32: self.oy,
        }
    }

    pub fn clear(&self) {
        unsafe { self.dc.Clear(Some(&color_f(Color::TRANSPARENT))) }
    }

    pub fn brush(&self, c: Color) -> Option<ID2D1SolidColorBrush> {
        unsafe { self.dc.CreateSolidColorBrush(&color_f(c), None).ok() }
    }

    pub fn fill_rrect(&self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color) {
        if c.a <= 0.0 {
            return;
        }
        let Some(b) = self.brush(c) else { return };
        let r = r.min(w / 2.0).min(h / 2.0);
        unsafe {
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: rect(x, y, w, h),
                    radiusX: r,
                    radiusY: r,
                },
                &b,
            )
        }
    }

    pub fn stroke_rrect(&self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color, width: f32) {
        let Some(b) = self.brush(c) else { return };
        let r = r.min(w / 2.0).min(h / 2.0);
        let i = width / 2.0;
        unsafe {
            self.dc.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: rect(x + i, y + i, w - width, h - width),
                    radiusX: r,
                    radiusY: r,
                },
                &b,
                width,
                None,
            )
        }
    }

    /// Restricts drawing to a rectangle (logical px) until [`Painter::pop_clip`].
    pub fn push_clip(&self, x: f32, y: f32, w: f32, h: f32) {
        unsafe {
            self.dc
                .PushAxisAlignedClip(&rect(x, y, w, h), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE)
        }
    }

    pub fn pop_clip(&self) {
        unsafe { self.dc.PopAxisAlignedClip() }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, r: f32, c: Color) {
        let Some(b) = self.brush(c) else { return };
        unsafe {
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { x: cx, y: cy },
                    radiusX: r,
                    radiusY: r,
                },
                &b,
            )
        }
    }

    pub fn fill_rect(&self, x: f32, y: f32, w: f32, h: f32, c: Color) {
        let Some(b) = self.brush(c) else { return };
        unsafe { self.dc.FillRectangle(&rect(x, y, w, h), &b) }
    }

    /// A soft drop shadow made of stacked translucent rounded rectangles. Drawn once
    /// with the popover background, so its cost doesn't matter; looks like a blur.
    pub fn soft_shadow(&self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color, spread: f32) {
        let steps = 8;
        for i in 0..steps {
            let t = i as f32 / steps as f32;
            let grow = spread * (1.0 - t);
            let a = c.a * (t * t) / steps as f32 * 2.2;
            self.fill_rrect(
                x - grow,
                y - grow + spread * 0.25,
                w + grow * 2.0,
                h + grow * 2.0,
                r + grow,
                c.with_alpha(a),
            );
        }
    }

    fn stops(
        &self,
        stops: &[(f32, Color)],
    ) -> Option<windows::Win32::Graphics::Direct2D::ID2D1GradientStopCollection1> {
        use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
        use windows::Win32::Graphics::Direct2D::{
            D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
            D2D1_COLOR_SPACE_SRGB, D2D1_EXTEND_MODE_CLAMP,
        };
        let st: Vec<D2D1_GRADIENT_STOP> = stops
            .iter()
            .map(|(p, c)| D2D1_GRADIENT_STOP {
                position: *p,
                color: color_f(*c),
            })
            .collect();
        unsafe {
            self.dc
                .CreateGradientStopCollection(
                    &st,
                    D2D1_COLOR_SPACE_SRGB,
                    D2D1_COLOR_SPACE_SRGB,
                    D2D1_BUFFER_PRECISION_8BPC_UNORM,
                    D2D1_EXTEND_MODE_CLAMP,
                    D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
                )
                .ok()
        }
    }

    /// A soft round glow: `c` at the centre fading to transparent at radius `r`.
    pub fn fill_glow(&self, cx: f32, cy: f32, r: f32, c: Color) {
        use windows::Win32::Graphics::Direct2D::D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES;
        let Some(stops) = self.stops(&[
            (0.0, c),
            (0.45, c.with_alpha(c.a * 0.45)),
            (1.0, c.with_alpha(0.0)),
        ]) else {
            return;
        };
        let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
            center: Vector2 { x: cx, y: cy },
            gradientOriginOffset: Vector2 { x: 0.0, y: 0.0 },
            radiusX: r,
            radiusY: r,
        };
        unsafe {
            if let Ok(b) = self.dc.CreateRadialGradientBrush(&props, None, &*stops) {
                self.dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { x: cx, y: cy },
                        radiusX: r,
                        radiusY: r,
                    },
                    &b,
                );
            }
        }
    }

    /// Rounded rectangle with a top-to-bottom gradient.
    pub fn fill_rrect_vgradient(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        top: Color,
        bottom: Color,
    ) {
        use windows::Win32::Graphics::Direct2D::D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES;
        let Some(stops) = self.stops(&[(0.0, top), (1.0, bottom)]) else {
            return;
        };
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 { x, y },
            endPoint: Vector2 { x, y: y + h },
        };
        let r = r.min(w / 2.0).min(h / 2.0);
        unsafe {
            if let Ok(b) = self.dc.CreateLinearGradientBrush(&props, None, &*stops) {
                self.dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(x, y, w, h),
                        radiusX: r,
                        radiusY: r,
                    },
                    &b,
                );
            }
        }
    }

    // --- Text ------------------------------------------------------------------

    /// Multi-line text that wraps inside `w`, top-aligned in the box.
    pub fn text_wrapped(
        &self,
        s: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        size: f32,
        weight: Weight,
        align: Align,
        c: Color,
    ) {
        let Some(layout) = self.gpu.fonts.layout_wrapped(s, size, weight, align, w, h) else {
            return;
        };
        let Some(b) = self.brush(c) else { return };
        unsafe {
            self.dc.DrawTextLayout(
                Vector2 { x, y },
                &layout,
                &b,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
        }
    }

    /// Width and height of `text` in logical px.
    pub fn measure(&self, text: &str, size: f32, weight: Weight) -> (f32, f32) {
        self.gpu.fonts.measure(text, size, weight)
    }

    /// Draws `text` inside the box (x, y, w, h), vertically centred.
    pub fn text(
        &self,
        s: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        size: f32,
        weight: Weight,
        align: Align,
        c: Color,
    ) {
        let Some(layout) = self.gpu.fonts.layout(s, size, weight, align, w, h) else {
            return;
        };
        let Some(b) = self.brush(c) else { return };
        unsafe {
            self.dc.DrawTextLayout(
                Vector2 { x, y },
                &layout,
                &b,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
        }
    }

    // --- Icons -----------------------------------------------------------------

    pub fn has_icon(name: &str) -> bool {
        crate::icon_data::ICONS.iter().any(|(n, _)| *n == name)
    }

    /// Draws an Adwaita symbolic icon (16×16 design grid) recoloured to `c`.
    pub fn icon(&self, name: &str, x: f32, y: f32, size: f32, c: Color) {
        let Some(&(key, svg)) = crate::icon_data::ICONS.iter().find(|(n, _)| *n == name) else {
            return;
        };
        let Ok(dc5) = self.dc.cast::<ID2D1DeviceContext5>() else {
            return;
        };
        let ck = c.key();
        let doc = {
            let mut cache = self.gpu.svg_cache.borrow_mut();
            if let Some(d) = cache.get(&(key, ck)) {
                d.clone()
            } else {
                let hex = c.to_hex();
                let text = svg
                    .replace("#2e3436", &hex)
                    .replace("#2e3434", &hex)
                    .replace("fill=\"#222\"", &format!("fill=\"{hex}\""));
                let Some(stream) = (unsafe { SHCreateMemStream(Some(text.as_bytes())) }) else {
                    return;
                };
                let Ok(d) = (unsafe {
                    dc5.CreateSvgDocument(
                        &stream,
                        D2D_SIZE_F {
                            width: 16.0,
                            height: 16.0,
                        },
                    )
                }) else {
                    return;
                };
                cache.insert((key, ck), d.clone());
                d
            }
        };
        let s = size / 16.0;
        let b = self.base();
        let m = Matrix3x2 {
            m11: s * b.m11,
            m12: 0.0,
            m21: 0.0,
            m22: s * b.m22,
            m31: b.m31 + x * b.m11,
            m32: b.m32 + y * b.m22,
        };
        unsafe {
            dc5.SetTransform(&m);
            dc5.DrawSvgDocument(&doc);
            dc5.SetTransform(&b);
        }
        let _ = c.a; // symbolic icons are opaque; fade via the layer's opacity instead
    }

    // --- Bitmaps -----------------------------------------------------------------

    /// Uploads premultiplied BGRA pixels as a GPU bitmap (reusable on any layer).
    pub fn create_bitmap(&self, w: u32, h: u32, bgra_premul: &[u8]) -> Option<ID2D1Bitmap1> {
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: std::mem::ManuallyDrop::new(None),
        };
        unsafe {
            self.dc
                .CreateBitmap(
                    D2D_SIZE_U {
                        width: w,
                        height: h,
                    },
                    Some(bgra_premul.as_ptr() as *const _),
                    w * 4,
                    &props,
                )
                .ok()
        }
    }

    /// Draws `bmp` (pw×ph pixels) into a rounded rectangle, e.g. thumbnails.
    pub fn image_rounded(
        &self,
        bmp: &ID2D1Bitmap1,
        pw: u32,
        ph: u32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
    ) {
        use windows::Win32::Graphics::Direct2D::{
            D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_EXTEND_MODE_CLAMP,
        };
        let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
        };
        unsafe {
            let Ok(brush) = self.dc.CreateBitmapBrush(bmp, Some(&props), None) else {
                return;
            };
            let (sx, sy) = (w / pw.max(1) as f32, h / ph.max(1) as f32);
            brush.SetTransform(&Matrix3x2 {
                m11: sx,
                m12: 0.0,
                m21: 0.0,
                m22: sy,
                m31: x,
                m32: y,
            });
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: rect(x, y, w, h),
                    radiusX: r,
                    radiusY: r,
                },
                &brush,
            );
        }
    }

    pub fn image(&self, bmp: &ID2D1Bitmap1, x: f32, y: f32, w: f32, h: f32, opacity: f32) {
        unsafe {
            self.dc.DrawBitmap(
                bmp,
                Some(&rect(x, y, w, h)),
                opacity,
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                None,
                None,
            );
        }
    }

    /// Text label helper used for debugging: draws a string at a point (no box).
    pub fn label(&self, s: &str, x: f32, y: f32, size: f32, c: Color) {
        let (w, h) = self.measure(s, size, Weight::Regular);
        self.text(
            s,
            x,
            y,
            w + 2.0,
            h,
            size,
            Weight::Regular,
            Align::Leading,
            c,
        );
    }

    pub fn wide(s: &str) -> HSTRING {
        HSTRING::from(s)
    }
}

impl Drop for Painter<'_> {
    fn drop(&mut self) {
        unsafe {
            self.dc.SetTransform(&Matrix3x2::identity());
            self.dc.PopAxisAlignedClip();
        }
    }
}
