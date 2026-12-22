//! `Layer` = one DirectComposition visual (+ optional surface for its pixels).
//! Property setters skip redundant writes so an idle frame produces no DComp traffic.

use windows::core::{Interface, Result};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::Win32::Graphics::DirectComposition::{
    IDCompositionRectangleClip, IDCompositionSurface, IDCompositionTarget, IDCompositionVisual,
    IDCompositionVisual3, DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR,
    DCOMPOSITION_BORDER_MODE_SOFT, DCOMPOSITION_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, DCOMPOSITION_OPACITY_MODE_LAYER,
    DCOMPOSITION_OPACITY_MODE_MULTIPLY,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use windows_numerics::Matrix4x4;

use crate::paint::Painter;
use crate::Gpu;

pub struct WindowTarget {
    _target: IDCompositionTarget,
    pub root: Layer,
}

impl WindowTarget {
    /// The window must have WS_EX_NOREDIRECTIONBITMAP: DComp then is its only content.
    pub fn new(gpu: &Gpu, hwnd: HWND) -> Result<Self> {
        unsafe {
            let target = gpu.dcomp.CreateTargetForHwnd(hwnd, true)?;
            let root = Layer::new(gpu)?;
            target.SetRoot(&root.visual)?;
            Ok(Self {
                _target: target,
                root,
            })
        }
    }
}

pub struct Layer {
    pub visual: IDCompositionVisual3,
    surface: Option<IDCompositionSurface>,
    clip: Option<(IDCompositionRectangleClip, [f32; 4])>,
    size_px: (u32, u32),
    offset: (f32, f32),
    opacity: f32,
    scale: (f32, f32, f32, f32),
}

impl Layer {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        unsafe {
            let visual: IDCompositionVisual3 = gpu.dcomp.CreateVisual()?.cast()?;
            // Smooth scaling for zoom/pulse animations of bitmap content.
            visual.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
            Ok(Self {
                visual,
                surface: None,
                clip: None,
                size_px: (0, 0),
                offset: (0.0, 0.0),
                opacity: 1.0,
                scale: (1.0, 1.0, 0.0, 0.0),
            })
        }
    }

    /// Adds `child` on top of this layer's existing children.
    ///
    /// DComp's convention is inverted: with no reference visual, `insertAbove = TRUE`
    /// puts the child *below* all siblings and `FALSE` puts it on top. (Getting this
    /// wrong hid every icon and label under its background in the first build.)
    pub fn add(&self, child: &Layer) -> Result<()> {
        unsafe {
            self.visual
                .AddVisual(&child.visual, false, None::<&IDCompositionVisual>)
        }
    }

    pub fn remove(&self, child: &Layer) -> Result<()> {
        unsafe { self.visual.RemoveVisual(&child.visual) }
    }

    pub fn size_px(&self) -> (u32, u32) {
        self.size_px
    }

    /// Physical-pixel offset relative to the parent visual.
    pub fn set_offset(&mut self, x: f32, y: f32) {
        let (x, y) = (x.round(), y.round());
        if (x, y) == self.offset {
            return;
        }
        self.offset = (x, y);
        unsafe {
            let _ = self.visual.SetOffsetX2(x);
            let _ = self.visual.SetOffsetY2(y);
        }
    }

    /// Unrounded offset, for motion (sub-pixel positions look smoother while moving).
    pub fn set_offset_f(&mut self, x: f32, y: f32) {
        if (x, y) == self.offset {
            return;
        }
        self.offset = (x, y);
        unsafe {
            let _ = self.visual.SetOffsetX2(x);
            let _ = self.visual.SetOffsetY2(y);
        }
    }

    pub fn set_opacity(&mut self, o: f32) {
        let o = o.clamp(0.0, 1.0);
        if o == self.opacity {
            return;
        }
        self.opacity = o;
        unsafe {
            let _ = self.visual.SetOpacity2(o);
        }
    }

    /// Fade overlapping children as one picture (popovers), rather than each separately.
    pub fn set_group_opacity(&self, group: bool) {
        unsafe {
            let _ = self.visual.SetOpacityMode(if group {
                DCOMPOSITION_OPACITY_MODE_LAYER
            } else {
                DCOMPOSITION_OPACITY_MODE_MULTIPLY
            });
        }
    }

    /// Uniform/non-uniform scale around (cx, cy) in this layer's own pixel space.
    pub fn set_scale(&mut self, sx: f32, sy: f32, cx: f32, cy: f32) {
        if (sx, sy, cx, cy) == self.scale {
            return;
        }
        self.scale = (sx, sy, cx, cy);
        // IDCompositionVisual3's transform is 4×4; a 2D scale about (cx, cy).
        let m = Matrix4x4 {
            m11: sx,
            m22: sy,
            m33: 1.0,
            m44: 1.0,
            m41: cx - sx * cx,
            m42: cy - sy * cy,
            ..Default::default()
        };
        unsafe {
            let _ = self.visual.SetTransform2(&m);
        }
    }

    /// Slants and stretches this layer: its own top-left corner lands on (x, y), one pixel
    /// across becomes `sx` across, one pixel down becomes `sy` down and `slant` across.
    pub fn set_slant(&mut self, x: f32, y: f32, sx: f32, sy: f32, slant: f32) {
        let m = Matrix4x4 {
            m11: sx,
            m21: slant,
            m22: sy,
            m33: 1.0,
            m44: 1.0,
            m41: x,
            m42: y,
            ..Default::default()
        };
        // `set_scale` compares with this; a slanted layer is never equal to a plain scale.
        self.scale = (f32::NAN, f32::NAN, 0.0, 0.0);
        unsafe {
            let _ = self.visual.SetTransform2(&m);
        }
    }

    /// Smooth edges for a layer that is slanted.
    pub fn set_soft_edges(&self) {
        unsafe {
            let _ = self.visual.SetBorderMode(DCOMPOSITION_BORDER_MODE_SOFT);
        }
    }

    /// Clip this layer (and children) to [left, top, right, bottom] in its own pixel
    /// space, with rounded corners of `radius` px. Moving an edge is a property write —
    /// used for slider fills, so dragging never redraws pixels.
    pub fn set_clip(&mut self, gpu: &Gpu, r: [f32; 4], radius: f32) {
        unsafe {
            if self.clip.is_none() {
                let Ok(c) = gpu.dcomp.CreateRectangleClip() else {
                    return;
                };
                for f in [
                    IDCompositionRectangleClip::SetTopLeftRadiusX2,
                    IDCompositionRectangleClip::SetTopLeftRadiusY2,
                    IDCompositionRectangleClip::SetBottomLeftRadiusX2,
                    IDCompositionRectangleClip::SetBottomLeftRadiusY2,
                    IDCompositionRectangleClip::SetTopRightRadiusX2,
                    IDCompositionRectangleClip::SetTopRightRadiusY2,
                    IDCompositionRectangleClip::SetBottomRightRadiusX2,
                    IDCompositionRectangleClip::SetBottomRightRadiusY2,
                ] {
                    let _ = f(&c, radius);
                }
                let _ = self.visual.SetClip(&c);
                self.clip = Some((c, [f32::NAN; 4]));
            }
            let (c, cur) = self.clip.as_mut().unwrap();
            if *cur == r {
                return;
            }
            *cur = r;
            let _ = c.SetLeft2(r[0]);
            let _ = c.SetTop2(r[1]);
            let _ = c.SetRight2(r[2]);
            let _ = c.SetBottom2(r[3]);
        }
    }

    /// Crisp edges when this layer is stretched (solid fills scaled to a width).
    pub fn set_nearest(&self) {
        unsafe {
            let _ = self.visual.SetBitmapInterpolationMode(
                DCOMPOSITION_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
            );
        }
    }

    /// Show `false` = opacity 0 is cheaper for DWM than leaving content in the tree;
    /// removing the content entirely frees the surface memory.
    pub fn release_content(&mut self) {
        self.surface = None;
        self.size_px = (0, 0);
        unsafe {
            let _ = self.visual.SetContent(None::<&windows::core::IUnknown>);
        }
    }

    /// Redraws this layer's pixels. `w`/`h` are physical pixels; the painter works in
    /// logical units multiplied by `scale`. The surface is reused while the size holds.
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        w: u32,
        h: u32,
        scale: f32,
        f: impl FnOnce(&mut Painter),
    ) -> Result<()> {
        let (w, h) = (w.max(1), h.max(1));
        unsafe {
            if self.surface.is_none() || self.size_px != (w, h) {
                let s = gpu.dcomp.CreateSurface(
                    w,
                    h,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )?;
                self.visual.SetContent(&s)?;
                self.surface = Some(s);
                self.size_px = (w, h);
            }
            let surface = self.surface.as_ref().unwrap();
            let mut offset = POINT::default();
            let dc: ID2D1DeviceContext = surface.BeginDraw(None, &mut offset)?;
            {
                let mut p = Painter::new(gpu, dc, scale, offset.x as f32, offset.y as f32, w, h);
                p.clear();
                f(&mut p);
            }
            surface.EndDraw()
        }
    }
}
