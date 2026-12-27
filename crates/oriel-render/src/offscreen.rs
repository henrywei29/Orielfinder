//! Drawing into bitmaps in memory, without a window or the GPU. Any thread.
use super::*;
use std::sync::OnceLock;
use windows::Win32::{
    Graphics::Imaging::*,
    System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    },
};

/// Keeps COM running on this thread for as long as it lives.
pub(crate) struct Com(bool);

impl Com {
    pub(crate) fn init() -> Self {
        // SAFETY: balanced below; an apartment of another kind is kept (no uninit).
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() })
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches the successful CoInitializeEx on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

pub(crate) fn wic() -> Result<IWICImagingFactory> {
    // SAFETY: COM is initialised on this thread by the caller's guard.
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

pub(crate) fn d2d_factory() -> Result<ID2D1Factory> {
    static MULTI: OnceLock<Option<ID2D1Factory1Holder>> = OnceLock::new();
    let holder = MULTI.get_or_init(|| {
        // SAFETY: a multithreaded factory may be used from every worker.
        unsafe { D2D1CreateFactory::<ID2D1Factory1>(D2D1_FACTORY_TYPE_MULTI_THREADED, None) }
            .ok()
            .map(ID2D1Factory1Holder)
    });
    holder
        .as_ref()
        .map(|h| h.0.clone().into())
        .ok_or_else(|| Error::from(E_FAIL))
}

/// The multithreaded factory is free-threaded by contract.
struct ID2D1Factory1Holder(ID2D1Factory1);
// SAFETY: D2D1_FACTORY_TYPE_MULTI_THREADED factories serialise access internally.
unsafe impl Send for ID2D1Factory1Holder {}
// SAFETY: as above.
unsafe impl Sync for ID2D1Factory1Holder {}

pub(crate) fn write_factory() -> Result<IDWriteFactory> {
    // SAFETY: the shared factory is free-threaded and process-wide.
    unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
}

/// Draws into `bitmap`, one unit per pixel. The bitmap must be premultiplied BGRA.
pub(crate) fn software_target(
    factory: &ID2D1Factory,
    bitmap: &IWICBitmap,
) -> Result<ID2D1RenderTarget> {
    let properties = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        usage: D2D1_RENDER_TARGET_USAGE_NONE,
        minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
    };
    // SAFETY: the target keeps its own reference to the live bitmap.
    unsafe { factory.CreateWicBitmapRenderTarget(bitmap, &properties) }
}

/// Lets `draw` paint on a memory DC and returns its pixels: BGRA, first row on top.
#[cfg(not(feature = "release"))]
pub(crate) fn draw_with_dc(
    [width, height]: [u32; 2],
    draw: impl FnOnce(HDC, &RECT) -> Result<()>,
) -> Result<Vec<u8>> {
    let bounds = RECT {
        right: width as i32,
        bottom: height as i32,
        ..Default::default()
    };
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: bounds.right,
            biHeight: -bounds.bottom,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    // SAFETY: both GDI objects are owned here. The bitmap is selected only while `draw`
    // runs, and its pixels are copied before it is deleted.
    unsafe {
        let bitmap = CreateDIBSection(HDC::default(), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let dc = CreateCompatibleDC(HDC::default());
        let previous = SelectObject(dc, bitmap);
        let result = draw(dc, &bounds);
        let _ = GdiFlush();
        let length = width as usize * height as usize * 4;
        let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), length).to_vec();
        SelectObject(dc, previous);
        let _ = DeleteDC(dc);
        let _ = DeleteObject(bitmap);
        result.map(|()| pixels)
    }
}
