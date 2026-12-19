//! One GPU context per process: D3D11 → DXGI → Direct2D device → DComp desktop device.
//! Creating DComp from the D2D device means `IDCompositionSurface::BeginDraw` hands us
//! a ready Direct2D device context — no swap chains, no render loop.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::core::{Interface, Result, HRESULT};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Device, ID2D1Factory1, ID2D1SvgDocument, D2D1_FACTORY_OPTIONS,
    D2D1_FACTORY_TYPE_SINGLE_THREADED,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice2, IDCompositionDesktopDevice,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
};

use crate::text::Fonts;

pub struct Gpu {
    pub d3d: ID3D11Device,
    pub d2d_factory: ID2D1Factory1,
    pub d2d: ID2D1Device,
    pub dcomp: IDCompositionDesktopDevice,
    pub fonts: Fonts,
    /// Recoloured SVG icons, keyed by (name, colour). Device-dependent resources.
    pub(crate) svg_cache: RefCell<HashMap<(&'static str, u32), ID2D1SvgDocument>>,
    /// Commits since start (shown in the debug overlay; should stay flat when idle).
    pub commits: std::cell::Cell<u64>,
}

fn create_d3d() -> Result<ID3D11Device> {
    let mut last = Err(windows::core::Error::from(HRESULT(-1)));
    // WARP keeps the shell alive on machines without a usable GPU driver.
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let mut dev = None;
        let r = unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                None,
            )
        };
        match (r, dev) {
            (Ok(()), Some(d)) => return Ok(d),
            (Err(e), _) => last = Err(e),
            _ => {}
        }
    }
    last
}

impl Gpu {
    pub fn new() -> Result<Self> {
        unsafe {
            let d3d = create_d3d()?;
            let dxgi: IDXGIDevice = d3d.cast()?;
            let d2d_factory: ID2D1Factory1 = D2D1CreateFactory(
                D2D1_FACTORY_TYPE_SINGLE_THREADED,
                Some(&D2D1_FACTORY_OPTIONS::default()),
            )?;
            let d2d = d2d_factory.CreateDevice(&dxgi)?;
            let dcomp: IDCompositionDesktopDevice = DCompositionCreateDevice2(&d2d)?;
            Ok(Self {
                d3d,
                d2d_factory,
                d2d,
                dcomp,
                fonts: Fonts::new()?,
                svg_cache: RefCell::new(HashMap::new()),
                commits: std::cell::Cell::new(0),
            })
        }
    }

    /// Publish every property and content change made since the last commit, atomically.
    pub fn commit(&self) -> Result<()> {
        self.commits.set(self.commits.get() + 1);
        unsafe { self.dcomp.Commit() }
    }

    /// The compositor's current frame rate (DXGI rational), if DComp reports it.
    pub fn composition_rate_hz(&self) -> Option<f32> {
        use windows::Win32::Graphics::DirectComposition::{
            IDCompositionDevice, DCOMPOSITION_FRAME_STATISTICS,
        };
        let dev: IDCompositionDevice = self.dcomp.cast().ok()?;
        let s: DCOMPOSITION_FRAME_STATISTICS = unsafe { dev.GetFrameStatistics().ok()? };
        let r = s.currentCompositionRate;
        (r.Denominator != 0).then(|| r.Numerator as f32 / r.Denominator as f32)
    }
}

/// Device loss (driver update, GPU reset, TDR): the shell rebuilds all its surfaces.
pub fn is_device_lost(e: &windows::core::Error) -> bool {
    const D2DERR_RECREATE_TARGET: HRESULT = HRESULT(0x8899000Cu32 as i32);
    let c = e.code();
    c == DXGI_ERROR_DEVICE_REMOVED || c == DXGI_ERROR_DEVICE_RESET || c == D2DERR_RECREATE_TARGET
}
