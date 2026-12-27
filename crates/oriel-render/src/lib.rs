//! UI-thread graphics resources. WM_APP + 2 wakes the shell after deferred GPU creation.

mod emoji;
mod gradient;
mod ink;
mod offscreen;
pub use emoji::emoji_bitmap;
pub use gradient::LinearGradient;
mod shadow;
mod text;
pub mod video;
mod visible_text;
pub use ink::{
    burn, burn_preview, parse_icon, pixelate, rotate_quarter, text_outline, unpremultiply,
    InkCache, InkMark, InkShape, OutlineOp,
};
pub use text::{
    appearance_asset_path, spawn_text_warmup, spawn_text_warmup_traced, FontRuntimeConfig,
    LoadedFontSet, LoadedIconFont, PrivateFont, TextEngine, TextLayout, TextStyle,
};

use std::sync::{
    atomic::{AtomicIsize, Ordering},
    mpsc, Arc,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::*,
            Direct3D11::*,
            DirectWrite::*,
            Dxgi::{Common::*, *},
            Gdi::*,
        },
        UI::WindowsAndMessaging::{GetClientRect, PostMessageW, WM_APP},
    },
};

pub const WM_APP_GPU: u32 = WM_APP + 2;
/// Bitmap upload bytes per frame, equivalent to sixteen 96 × 96 BGRA tiles.
pub const UPLOAD_BYTES_PER_FRAME: u64 = 16 * 96 * 96 * 4;
/// Hard ceiling on bitmap upload calls per frame, even for tiny bitmaps.
pub const UPLOADS_PER_FRAME_MAX: u32 = 64;

/// Always admit the first nonzero upload so oversized bitmaps can make progress.
fn upload_allowed(used_bytes: u64, used_count: u32, bytes: u64) -> bool {
    bytes > 0
        && used_count < UPLOADS_PER_FRAME_MAX
        && (used_count == 0
            || used_bytes
                .checked_add(bytes)
                .is_some_and(|total| total <= UPLOAD_BYTES_PER_FRAME))
}
const MAX_CACHED_BITMAPS: usize = 1024;
/// CPU pixel-buffer address -> (buffer kept alive so the address stays unique, bitmap).
type BitmapCache = RefCell<HashMap<usize, (Arc<[u8]>, ID2D1Bitmap1, u64)>>;

/// Coordinates, corner radii and font sizes are DIPs. Targets use SetDpi;
/// UI layout converts its rounded physical-pixel edges back to DIPs once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paint {
    pub rgb: u32,
    pub opacity: f32,
}
impl From<u32> for Paint {
    fn from(rgb: u32) -> Self {
        Self { rgb, opacity: 1. }
    }
}
#[derive(Clone, Debug)]
pub enum DrawCmd {
    FillRect {
        rect: [f32; 4],
        color: Paint,
    },
    FillRoundedRect {
        rect: [f32; 4],
        radius: f32,
        color: Paint,
    },
    StrokeRoundedRect {
        rect: [f32; 4],
        radius: f32,
        width: f32,
        color: Paint,
    },
    StrokeRect {
        rect: [f32; 4],
        color: Paint,
        width: f32,
    },
    Text {
        origin: [f32; 2],
        text: String,
        size: f32,
        color: Paint,
    },
}
#[derive(Default)]
pub struct DisplayList(pub Vec<DrawCmd>);

pub struct GpuDevice {
    device: ID3D11Device,
    luid: [u32; 2],
}
// SAFETY: ID3D11Device is free-threaded (not SINGLETHREADED); only this concrete
// device crosses the channel. D2D factories/contexts never leave the UI thread.
unsafe impl Send for GpuDevice {}

pub type GpuReceiver = mpsc::Receiver<Result<GpuDevice>>;

/// The slot is cleared by WM_DESTROY. No worker is joined on exit.
pub fn spawn_gpu_init(monitor: isize, window: Arc<AtomicIsize>) -> std::io::Result<GpuReceiver> {
    spawn_gpu_init_with(monitor, window, || {}, || {})
}

/// Run optional startup coordination inside the existing worker. The device,
/// receiver and HWND wake have the same ownership as in spawn_gpu_init.
pub fn spawn_gpu_init_with(
    monitor: isize,
    window: Arc<AtomicIsize>,
    before: impl FnOnce() + Send + 'static,
    after: impl FnOnce() + Send + 'static,
) -> std::io::Result<GpuReceiver> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("gpu-init".into())
        .spawn(move || {
            let closed = || window.load(Ordering::Acquire) == 0;
            if closed() {
                return;
            }
            before();
            let result = create_device_until(HMONITOR(monitor as *mut _), false, closed);
            after();
            if !closed() && tx.send(result).is_ok() {
                let raw = window.load(Ordering::Acquire);
                if raw != 0 {
                    // SAFETY: PostMessage only queues the payload-free wake-up. The UI
                    // clears the live handle slot on destruction; no pointer is sent.
                    unsafe {
                        let _ = PostMessageW(HWND(raw as *mut _), WM_APP_GPU, WPARAM(0), LPARAM(0));
                    }
                }
            }
        })?;
    Ok(rx)
}

pub fn adapter_luid(monitor: HMONITOR) -> Option<[u32; 2]> {
    adapter_for_monitor(monitor).and_then(|a| {
        // SAFETY: live DXGI adapter, output description returned by value.
        unsafe {
            a.GetDesc1()
                .ok()
                .map(|d| [d.AdapterLuid.LowPart, d.AdapterLuid.HighPart as u32])
        }
    })
}

/// M9.13 (user feedback): the display output that shows a monitor, for frame
/// pacing at its refresh rate. Created and used on the frame pump thread only.
pub struct VBlank(IDXGIOutput);
impl VBlank {
    pub fn for_monitor(monitor: HMONITOR) -> Option<Self> {
        // SAFETY: factory/enumeration use owned COM references; monitor is only compared.
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
            let mut index = 0;
            while let Ok(adapter) = factory.EnumAdapters1(index) {
                index += 1;
                let mut output_index = 0;
                while let Ok(output) = adapter.EnumOutputs(output_index) {
                    output_index += 1;
                    if output.GetDesc().is_ok_and(|d| d.Monitor == monitor) {
                        return Some(Self(output));
                    }
                }
            }
        }
        None
    }
    /// Blocks until the output's next vertical blank; false when it cannot
    /// (remote session, output gone).
    pub fn wait(&self) -> bool {
        // SAFETY: live output owned by this thread; no other state.
        unsafe { self.0.WaitForVBlank().is_ok() }
    }
}

fn adapter_for_monitor(monitor: HMONITOR) -> Option<IDXGIAdapter1> {
    // SAFETY: factory/enumeration use owned COM references; monitor is only compared.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut index = 0;
        while let Ok(adapter) = factory.EnumAdapters1(index) {
            index += 1;
            let mut output_index = 0;
            while let Ok(output) = adapter.EnumOutputs(output_index) {
                output_index += 1;
                if output.GetDesc().is_ok_and(|d| d.Monitor == monitor) {
                    return Some(adapter);
                }
            }
        }
    }
    None
}

fn create_device(monitor: HMONITOR, warp: bool) -> Result<GpuDevice> {
    create_device_until(monitor, warp, || false)
}

fn create_device_until(
    monitor: HMONITOR,
    warp: bool,
    closed: impl Fn() -> bool,
) -> Result<GpuDevice> {
    if closed() {
        return Err(E_ABORT.into());
    }
    let mut device = None;
    if !warp {
        if let Some(adapter) = adapter_for_monitor(monitor) {
            if closed() {
                return Err(E_ABORT.into());
            }
            // SAFETY: D3D creates a free-threaded device; output lives through the call.
            unsafe {
                let desc = adapter.GetDesc1()?;
                if D3D11CreateDevice(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    None,
                )
                .is_ok()
                {
                    if let Some(device) = device.take() {
                        return Ok(GpuDevice {
                            device,
                            luid: [desc.AdapterLuid.LowPart, desc.AdapterLuid.HighPart as u32],
                        });
                    }
                }
            }
        }
    }
    if closed() {
        return Err(E_ABORT.into());
    }
    // Never ask for a default hardware adapter: it can select the iGPU on a
    // dGPU-driven display. Missing monitor ownership degrades directly to WARP.
    // SAFETY: no adapter for WARP; valid output pointer, normal multithreaded device.
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    Ok(GpuDevice {
        device: device.ok_or_else(Error::from_win32)?,
        luid: [0, 0],
    })
}

#[derive(Default)]
struct Resources {
    dc: Option<ID2D1DeviceContext>,
    brush: Option<ID2D1SolidColorBrush>,
    soft: Option<ID2D1DCRenderTarget>,
    panel: RefCell<Option<std::rc::Rc<ID2D1Bitmap1>>>,
    swap: Option<IDXGISwapChain1>,
    d2d: Option<ID2D1Device>,
    d3d: Option<ID3D11Device>,
}
impl Resources {
    fn release_target(&mut self) {
        // SAFETY: all resources are owned and used on the UI thread. Unbind before
        // dropping every back-buffer reference; no render-time clones are retained.
        unsafe {
            if let Some(d3d) = &self.d3d {
                if let Ok(context) = d3d.GetImmediateContext() {
                    context.ClearState();
                    context.Flush();
                }
            }
            if let Some(dc) = &self.dc {
                dc.SetTarget(None::<&ID2D1Image>);
            }
        }
        self.panel.get_mut().take();
        drop(self.brush.take());
        drop(self.dc.take());
        drop(self.soft.take());
        drop(self.swap.take());
    }

    fn release(&mut self) {
        self.release_target();
        drop(self.d2d.take());
        drop(self.d3d.take());
    }
}
impl Drop for Resources {
    fn drop(&mut self) {
        self.release();
    }
}

struct DeviceRelease {
    _d2d: Option<ID2D1Device>,
    _d3d: Option<ID3D11Device>,
    _factory: ID2D1Factory1,
}

// SAFETY: The factory was created MULTI_THREADED and its ID2D1Device is
// free-threaded. ID3D11Device was created without SINGLETHREADED. These native
// interfaces require no COM apartment. Targets and contexts stay on the UI thread.
unsafe impl Send for DeviceRelease {}

pub struct Gfx {
    hwnd: HWND,
    dpi: f32,
    resources: Resources,
    factory: Option<ID2D1Factory1>,
    threaded_factory: bool,
    d3d_bg_detached: bool,
    write: Option<IDWriteFactory>,
    format: Option<IDWriteTextFormat>,
    placeholder: Option<Placeholder>,
    text_cache: RefCell<HashMap<(String, u32), Placeholder>>,
    /// Device-bound icon bitmaps keyed by their CPU pixel buffer; the Arc keeps the
    /// key address alive. Dropped before every target/device change.
    bitmaps: BitmapCache,
    shadows: RefCell<shadow::Cache>,
    bitmap_tick: Cell<u64>,
    upload_bytes: Cell<u64>,
    upload_count: Cell<u32>,
    upload_deferred: Cell<bool>,
    pub adapter_name: String,
    pub adapter_luid: [u32; 2],
    /// CPU elapsed inside draw through EndDraw, before the vsync wait in Present.
    pub submission_cpu: std::time::Duration,
}

#[derive(Debug)]
pub struct DrawError {
    pub source: &'static str,
    pub error: Error,
}
impl DrawError {
    fn new(source: &'static str, error: Error) -> Self {
        Self { source, error }
    }
}

/// What every frame draws with, on a target that is ready.
struct FrameTarget<'a> {
    dc: &'a ID2D1DeviceContext,
    brush: &'a ID2D1SolidColorBrush,
    placeholder: &'a Placeholder,
}

fn placeholder_fonts(write: &IDWriteFactory) -> Result<IDWriteFontCollection> {
    // This English-only M1.2 placeholder needs one Windows-shipped face. Avoid
    // enumerating the entire system collection on the first-frame path.
    let mut directory = [0u16; 260];
    // SAFETY: bounded stack output; reject truncation before constructing a path.
    let length = unsafe {
        windows::Win32::System::SystemInformation::GetWindowsDirectoryW(Some(&mut directory))
    } as usize;
    if length == 0 || length >= directory.len() {
        return Err(Error::from_win32());
    }
    let mut path = directory[..length].to_vec();
    path.extend("\\Fonts\\segoeui.ttf".encode_utf16());
    path.push(0);
    let factory: IDWriteFactory3 = write.cast()?;
    // SAFETY: NUL path stays alive through the call; DirectWrite owns its file
    // reference. Local builders/collections are released on this same UI thread.
    unsafe {
        let face = factory.CreateFontFaceReference2(
            PCWSTR(path.as_ptr()),
            None,
            0,
            DWRITE_FONT_SIMULATIONS_NONE,
        )?;
        let builder = factory.CreateFontSetBuilder()?;
        builder.AddFontFaceReference2(&face)?;
        let set = builder.CreateFontSet()?;
        factory.CreateFontCollectionFromFontSet(&set)?.cast()
    }
}

// The fixed ASCII placeholder needs no fallback/shaping engine. Keep glyph data
// device-independent so a GPU rebuild does not retain old target references.
struct Placeholder {
    face: IDWriteFontFace,
    glyphs: Vec<u16>,
    advances: Vec<f32>,
    em: f32,
    baseline: f32,
}
fn placeholder_glyphs(format: &IDWriteTextFormat) -> Result<Placeholder> {
    text_glyphs(format, "OrielFolder Dev", 13.0, Some(44.0))
}
fn text_glyphs(
    format: &IDWriteTextFormat,
    label: &str,
    em: f32,
    line_height: Option<f32>,
) -> Result<Placeholder> {
    let text: Vec<u32> = label.chars().map(u32::from).collect();
    let mut glyphs = vec![0u16; text.len()];
    let mut metrics = vec![DWRITE_GLYPH_METRICS::default(); text.len()];
    let mut font_metrics = DWRITE_FONT_METRICS::default();
    // SAFETY: all input/output arrays have text.len() elements and are used only
    // synchronously. Face comes from the one-format font collection on this thread.
    unsafe {
        let collection = format.GetFontCollection()?;
        let mut family = 0;
        let mut exists = BOOL(0);
        collection.FindFamilyName(w!("Segoe UI"), &mut family, &mut exists)?;
        if !exists.as_bool() {
            return Err(Error::new(E_FAIL, "Segoe UI is unavailable"));
        }
        let face = collection
            .GetFontFamily(family)?
            .GetFirstMatchingFont(
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
            )?
            .CreateFontFace()?;
        face.GetGlyphIndices(text.as_ptr(), text.len() as u32, glyphs.as_mut_ptr())?;
        face.GetDesignGlyphMetrics(
            glyphs.as_ptr(),
            glyphs.len() as u32,
            metrics.as_mut_ptr(),
            false,
        )?;
        face.GetMetrics(&mut font_metrics);
        let scale = em / f32::from(font_metrics.designUnitsPerEm.max(1));
        let baseline = line_height
            .map(|height| {
                (height
                    - (f32::from(font_metrics.ascent) + f32::from(font_metrics.descent)) * scale)
                    * 0.5
                    + f32::from(font_metrics.ascent) * scale
            })
            .unwrap_or(f32::from(font_metrics.ascent) * scale);
        Ok(Placeholder {
            face,
            glyphs,
            advances: metrics
                .iter()
                .map(|m| m.advanceWidth as f32 * scale)
                .collect(),
            em,
            baseline,
        })
    }
}

impl Gfx {
    /// # Safety
    /// `hwnd` must be a live window owned by the calling UI thread. All methods
    /// and destruction must stay on that thread, before OLE is uninitialized.
    pub unsafe fn new_soft(hwnd: HWND, dpi: u32, record: impl FnMut(&str)) -> Result<Self> {
        Self::new_soft_with_factory(hwnd, dpi, false, record)
    }

    /// Create the software target for a Quick Look shell with asynchronous device release.
    ///
    /// # Safety
    /// The HWND must belong to this UI thread. Drawing and target teardown stay on it.
    pub unsafe fn new_quick_look(hwnd: HWND, dpi: u32) -> Result<Self> {
        Self::new_soft_with_factory(hwnd, dpi, true, |_| {})
    }

    /// # Safety
    /// Same HWND ownership and lifetime requirements as new_quick_look.
    #[cfg(not(feature = "release"))]
    pub unsafe fn new_quick_look_traced(
        hwnd: HWND,
        dpi: u32,
        trace: impl FnMut(&str),
    ) -> Result<Self> {
        Self::new_soft_with_factory(hwnd, dpi, true, trace)
    }

    fn new_soft_with_factory(
        hwnd: HWND,
        dpi: u32,
        threaded_factory: bool,
        mut record: impl FnMut(&str),
    ) -> Result<Self> {
        let factory_type = if threaded_factory {
            D2D1_FACTORY_TYPE_MULTI_THREADED
        } else {
            D2D1_FACTORY_TYPE_SINGLE_THREADED
        };
        // SAFETY: the factory is used on its creating thread until target teardown.
        let factory = unsafe {
            let factory: ID2D1Factory1 = D2D1CreateFactory(factory_type, None)?;
            factory
        };
        record("d2d_factory_ready");
        let resources = soft_resources(&factory, dpi as f32, || {
            #[cfg(not(feature = "release"))]
            if threaded_factory {
                record("dc_target_ready");
            }
        })?;
        record("software_target_ready");
        // SAFETY: DirectWrite factory/format stay on the UI thread with this Gfx.
        let (write, format) = unsafe {
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            record("dwrite_factory_ready");
            // Missing/unusable Windows font file keeps the ordinary system path.
            let fonts = placeholder_fonts(&write).ok();
            #[cfg(not(feature = "release"))]
            if threaded_factory {
                record("placeholder_fonts");
            }
            let format = write.CreateTextFormat(
                w!("Segoe UI"),
                fonts.as_ref(),
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                13.0,
                w!("zh-CN"),
            )?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            (write, format)
        };
        #[cfg(not(feature = "release"))]
        if threaded_factory {
            record("text_format");
        }
        let placeholder = placeholder_glyphs(&format)?;
        #[cfg(not(feature = "release"))]
        if threaded_factory {
            record("placeholder_glyphs");
        }
        Ok(Self {
            hwnd,
            dpi: dpi as f32,
            resources,
            factory: Some(factory),
            threaded_factory,
            d3d_bg_detached: false,
            write: Some(write),
            format: Some(format),
            placeholder: Some(placeholder),
            text_cache: RefCell::new(HashMap::new()),
            bitmaps: RefCell::new(HashMap::new()),
            shadows: RefCell::default(),
            bitmap_tick: Cell::new(0),
            upload_bytes: Cell::new(0),
            upload_count: Cell::new(0),
            upload_deferred: Cell::new(false),
            adapter_name: "software".into(),
            adapter_luid: [0, 0],
            submission_cpu: std::time::Duration::ZERO,
        })
    }

    pub fn is_gpu(&self) -> bool {
        self.resources.swap.is_some()
    }
    pub fn dpi(&self) -> f32 {
        self.dpi
    }
    pub fn set_dpi(&mut self, dpi: u32) {
        self.dpi = dpi.max(96) as f32;
        if let Some(dc) = &self.resources.dc {
            // SAFETY: live UI-owned D2D context; coordinates remain in DIP.
            unsafe {
                dc.SetDpi(self.dpi, self.dpi);
            }
        }
    }

    /// True when the last frame skipped an icon upload because of the per-frame
    /// budget; the caller schedules one more frame instead of rendering continuously.
    pub fn upload_deferred(&self) -> bool {
        self.upload_deferred.get()
    }
    /// Explicit eviction: the thumbnail service's memory LRU may still own the
    /// CPU Arc, so reference-count sweeps cannot release device memory reliably.
    pub fn release_bitmap(&self, pixels: &Arc<[u8]>) {
        let key = Arc::as_ptr(pixels) as *const u8 as usize;
        self.bitmaps.borrow_mut().remove(&key);
    }
    pub fn bitmap_cached(&self, pixels: &Arc<[u8]>) -> bool {
        let key = Arc::as_ptr(pixels) as *const u8 as usize;
        self.bitmaps.borrow().contains_key(&key)
    }
    pub fn upgrade(&mut self, gpu: GpuDevice) -> Result<()> {
        *self.shadows.get_mut() = shadow::Cache::default();
        self.bitmaps.get_mut().clear();
        self.resources.release();
        let result = self.build_gpu(gpu);
        if result.is_err() {
            self.restore_soft();
        }
        result
    }

    fn build_gpu(&mut self, gpu: GpuDevice) -> Result<()> {
        let factory = self.factory.as_ref().ok_or_else(Error::from_win32)?;
        self.resources.d3d = Some(gpu.device);
        let d3d = self.resources.d3d.as_ref().ok_or_else(Error::from_win32)?;
        // SAFETY: all COM objects are UI-owned. Old resources were completely
        // released before creating another flip chain on this same live HWND.
        unsafe {
            let dxgi: IDXGIDevice1 = d3d.cast()?;
            dxgi.SetMaximumFrameLatency(1)?;
            let adapter = dxgi.GetAdapter()?;
            let description = adapter.GetDesc()?;
            let end = description
                .Description
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(description.Description.len());
            self.adapter_name = String::from_utf16_lossy(&description.Description[..end]);
            self.adapter_luid = gpu.luid;
            let d2d = factory.CreateDevice(&dxgi)?;
            let dc = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            self.resources.brush = Some(dc.CreateSolidColorBrush(&rgb(0), None)?);
            self.resources.dc = Some(dc);
            self.resources.d2d = Some(d2d);
            let parent: IDXGIFactory2 = adapter.GetParent()?;
            let mut rc = RECT::default();
            GetClientRect(self.hwnd, &mut rc)?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: rc.right.max(1) as u32,
                Height: rc.bottom.max(1) as u32,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_NONE,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            self.resources.swap = Some(parent.CreateSwapChainForHwnd(
                d3d,
                self.hwnd,
                &desc,
                None,
                None::<&IDXGIOutput>,
            )?);
            // DXGI otherwise watches this window's queue and toggles exclusive
            // fullscreen on Alt+Enter by itself (M4.3 bug: Alt+Enter = properties
            // went fullscreen first). The app handles every key; no DXGI hotkeys.
            parent.MakeWindowAssociation(
                self.hwnd,
                DXGI_MWA_NO_WINDOW_CHANGES | DXGI_MWA_NO_ALT_ENTER,
            )?;
        }
        self.create_target()
    }

    fn create_target(&self) -> Result<()> {
        let Some(swap) = &self.resources.swap else {
            return Ok(());
        };
        let dc = self.resources.dc.as_ref().ok_or_else(Error::from_win32)?;
        // SAFETY: surface and bitmap stay local; only SetTarget retains the bitmap.
        unsafe {
            let surface: IDXGISurface = swap.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: self.dpi,
                dpiY: self.dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let bitmap = dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
            dc.SetTarget(&bitmap);
            dc.SetDpi(self.dpi, self.dpi);
        }
        Ok(())
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        if let (Some(swap), Some(dc)) = (&self.resources.swap, &self.resources.dc) {
            // SAFETY: no borrowed frame or retained bitmap; release target before resize.
            unsafe {
                dc.SetTarget(None::<&ID2D1Image>);
                swap.ResizeBuffers(
                    0,
                    width.max(1),
                    height.max(1),
                    DXGI_FORMAT_UNKNOWN,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )?;
            }
            self.create_target()?;
        }
        Ok(())
    }

    pub fn removed_reason(&self) -> String {
        // SAFETY: querying a live device; HRESULT is returned without retaining pointers.
        let hr = unsafe {
            self.resources
                .d3d
                .as_ref()
                .and_then(|d| d.GetDeviceRemovedReason().err())
                .map(|e| e.code())
                .unwrap_or(HRESULT(0))
        };
        format!("0x{:08X}", hr.0 as u32)
    }

    /// A single bounded rebuild attempt, then WARP; failure restores software.
    pub fn recover(&mut self, monitor: HMONITOR) -> Result<()> {
        *self.shadows.get_mut() = shadow::Cache::default();
        self.bitmaps.get_mut().clear();
        self.resources.release();
        let result = create_device(monitor, false).and_then(|gpu| self.build_gpu(gpu));
        if result.is_ok() {
            return result;
        }
        self.resources.release();
        let result = create_device(monitor, true).and_then(|gpu| self.build_gpu(gpu));
        if result.is_err() {
            self.restore_soft();
        }
        result
    }

    fn restore_soft(&mut self) {
        self.resources.release();
        if let Some(factory) = &self.factory {
            if let Ok(resources) = soft_resources(factory, self.dpi, || {}) {
                self.resources = resources;
            }
        }
        self.adapter_name = "software".into();
        self.adapter_luid = [0, 0];
    }

    pub fn draw(
        &mut self,
        paint: impl FnOnce(&Frame<'_>),
        _inject_loss: bool,
    ) -> std::result::Result<(), DrawError> {
        let started = std::time::Instant::now();
        let fail = DrawError::new;
        let target = self.frame_target()?;
        let mut hdc = None;
        if let Some(soft) = &self.resources.soft {
            // SAFETY: acquire a DC for this live HWND, bind its client rect, release
            // on every failure and after EndDraw. No DC escapes this method.
            unsafe {
                let h = GetDC(self.hwnd);
                if h.is_invalid() {
                    return Err(fail("get_dc", Error::from_win32()));
                }
                let mut rc = RECT::default();
                if let Err(error) =
                    GetClientRect(self.hwnd, &mut rc).and_then(|()| soft.BindDC(h, &rc))
                {
                    ReleaseDC(self.hwnd, h);
                    return Err(fail("bind_dc", error));
                }
                soft.SetDpi(self.dpi, self.dpi);
                hdc = Some(h);
            }
        }
        let mut result = self.paint_frame(&target, paint);
        if let Some(h) = hdc {
            // SAFETY: the DC acquired above; released even after a failed draw.
            unsafe {
                if result.as_ref().is_err_and(|e| blit_had_no_target(e, h)) {
                    result = Ok(());
                }
                ReleaseDC(self.hwnd, h);
            }
        }
        result.map_err(|e| fail("end_draw", e))?;
        self.submission_cpu = started.elapsed();
        if let Some(swap) = &self.resources.swap {
            #[cfg(not(feature = "release"))]
            if _inject_loss {
                return Err(fail("present", Error::from(DXGI_ERROR_DEVICE_REMOVED)));
            }
            // SAFETY: flip swap chain and all back-buffer operations are UI-owned.
            unsafe {
                swap.Present(1, DXGI_PRESENT(0))
                    .ok()
                    .map_err(|e| fail("present", e))?;
            }
        }
        Ok(())
    }

    fn frame_target(&self) -> std::result::Result<FrameTarget<'_>, DrawError> {
        let missing = |source| DrawError::new(source, Error::from_win32());
        Ok(FrameTarget {
            dc: self
                .resources
                .dc
                .as_ref()
                .ok_or_else(|| missing("target"))?,
            brush: self
                .resources
                .brush
                .as_ref()
                .ok_or_else(|| missing("brush"))?,
            placeholder: self.placeholder.as_ref().ok_or_else(|| missing("format"))?,
        })
    }

    /// Everything from BeginDraw to EndDraw. The caller has bound the target.
    fn paint_frame(&self, target: &FrameTarget<'_>, paint: impl FnOnce(&Frame<'_>)) -> Result<()> {
        let FrameTarget {
            dc,
            brush,
            placeholder,
        } = *target;
        // SAFETY: UI-thread context; Frame borrows resources only for this draw.
        unsafe {
            dc.BeginDraw();
            dc.Clear(Some(&D2D1_COLOR_F {
                r: 0.,
                g: 0.,
                b: 0.,
                a: 0.,
            }));
        }
        self.upload_bytes.set(0);
        self.upload_count.set(0);
        self.upload_deferred.set(false);
        let bitmap_tick = self.bitmap_tick.get().wrapping_add(1);
        self.bitmap_tick.set(bitmap_tick);
        {
            let mut bitmaps = self.bitmaps.borrow_mut();
            if bitmaps.len() > MAX_CACHED_BITMAPS {
                // Preserve last frame's visible images: clearing the whole
                // cache would turn already-presented thumbnails into icons
                // while the upload budget catches up. Re-upload older images
                // lazily if they become visible again.
                bitmaps.retain(|_, (_, _, tick)| *tick == bitmap_tick.wrapping_sub(1));
            }
        }
        paint(&Frame {
            dc,
            brush,
            placeholder,
            format: self.format.as_ref(),
            text_cache: &self.text_cache,
            bitmaps: &self.bitmaps,
            shadows: &self.shadows,
            bitmap_tick,
            panel: self.resources.swap.as_ref().map(|_| &self.resources.panel),
            bitmap_missed: Cell::new(false),
            dpi_scale: self.dpi / 96.0,
            upload_bytes: &self.upload_bytes,
            upload_count: &self.upload_count,
            upload_deferred: &self.upload_deferred,
        });
        // SAFETY: balances the BeginDraw above.
        unsafe { dc.EndDraw(None, None) }
    }

    /// Draws one frame of the software target into memory instead of the window, so
    /// tests can look at it. The result is premultiplied BGRA, first row on top.
    #[cfg(not(feature = "release"))]
    pub fn draw_in_memory(
        &self,
        size: [u32; 2],
        paint: impl FnOnce(&Frame<'_>),
    ) -> Result<Vec<u8>> {
        let soft = self.resources.soft.as_ref().ok_or(E_NOTIMPL)?;
        let target = self.frame_target().map_err(|e| e.error)?;
        offscreen::draw_with_dc(size, |dc, bounds| {
            // SAFETY: `dc` stays selected and alive until this closure has returned.
            unsafe {
                soft.BindDC(dc, bounds)?;
                soft.SetDpi(self.dpi, self.dpi);
            }
            self.paint_frame(&target, paint)
        })
    }

    pub fn shutdown(mut self) {
        self.release();
    }

    /// Only after painting has stopped for final process exit. Release the
    /// back buffer and swap chain while the owning HWND is still valid.
    pub fn detach_window_target(&mut self) {
        if self.resources.swap.is_some() {
            self.clear_bitmaps();
            self.resources.release_target();
            drop(self.resources.d2d.take());
        }
    }

    /// Detaches window-bound targets/D2D on this UI thread, then (under the
    /// default `background` exit policy) immediately hands the free-threaded
    /// D3D11 device to a background drop thread so driver teardown overlaps
    /// with `DestroyWindow` and other shutdown work.
    pub fn detach_window_target_for_exit(
        &mut self,
        window: u32,
        log: impl Fn(&str, &[(&str, &str)]) + Send + 'static,
    ) {
        self.detach_window_target();
        if exit_d3d_policy() != ExitD3dPolicy::Background {
            return;
        }
        if let Some(device) = self.resources.d3d.take() {
            match spawn_exit_d3d_drop(device, window, log) {
                Ok(()) => self.d3d_bg_detached = true,
                Err(device) => self.resources.d3d = Some(device),
            }
        }
    }

    /// Release the HWND target and device-bound resources on this UI thread.
    /// At final process exit, follows the configured D3D exit policy (`background`
    /// by default; Dev `ORIEL_DEV_EXIT_D3D` can also select `release` or `forget`).
    /// D2D objects stay on the owning UI thread; only free-threaded `ID3D11Device`
    /// may cross to a background drop thread.
    pub fn shutdown_window(mut self, exiting: bool, mut step: impl FnMut(&str)) {
        self.clear_bitmaps();
        step("gfx_bitmaps");
        if self.resources.dc.is_some() {
            self.resources.release_target();
        }
        step("gfx_target");
        drop(self.resources.d2d.take());
        step("gfx_d2d");
        let device = self.resources.d3d.take();
        if exiting && self.d3d_bg_detached {
            drop(device);
            step("gfx_d3d_background_exit");
        } else if exiting && device.is_some() {
            match exit_d3d_policy() {
                ExitD3dPolicy::Background => {
                    let device = device.expect("checked Some");
                    match spawn_exit_d3d_drop(device, 0, |_, _| {}) {
                        Ok(()) => {
                            self.d3d_bg_detached = true;
                            step("gfx_d3d_background_exit");
                        }
                        Err(device) => {
                            drop(device);
                            step("gfx_d3d_release_exit");
                        }
                    }
                }
                ExitD3dPolicy::Release => {
                    drop(device);
                    step("gfx_d3d_release_exit");
                }
                ExitD3dPolicy::Forget => {
                    // Final process exit only. Leave this one driver reference to OS
                    // cleanup instead of starting a driver thread during OLE rundown.
                    std::mem::forget(device);
                    step("gfx_d3d_process_exit");
                }
            }
        } else {
            drop(device);
            step("gfx_d3d");
            if exiting {
                if exit_d3d_policy() == ExitD3dPolicy::Release {
                    drop(self.factory.take());
                    step("gfx_factory_release_exit");
                } else {
                    // On a software frame with GPU init still in flight, the final
                    // factory release may serialize with the driver loading DLLs.
                    std::mem::forget(self.factory.take());
                    step("gfx_factory_process_exit");
                }
            }
        }
        self.release();
        step("gfx_text_factory");
    }

    /// Releases the HWND target immediately and detaches the free-threaded
    /// devices. The optional GPU receiver can contain another initialized device.
    pub fn shutdown_quick_look(mut self, gpu: Option<GpuReceiver>) {
        self.clear_bitmaps();
        self.resources.release_target();
        let devices = if self.threaded_factory {
            self.factory.take().map(|factory| DeviceRelease {
                _d2d: self.resources.d2d.take(),
                _d3d: self.resources.d3d.take(),
                _factory: factory,
            })
        } else {
            None
        };
        if devices.is_some() || gpu.is_some() {
            let _ = std::thread::Builder::new()
                .name("oriel-gfx-drop".into())
                .spawn(move || drop((devices, gpu)));
        }
    }

    pub fn clear_bitmaps(&mut self) {
        self.bitmaps.get_mut().clear();
        self.shadows.get_mut().clear();
    }
    /// Immediate drawing during an active draw session, sharing Frame's GPU cache.
    pub fn soft_shadow(&self, r: [f32; 4], radius: f32, blur: f32, opacity: f32) {
        if let (Some(dc), Some(brush)) = (&self.resources.dc, &self.resources.brush) {
            if !self.is_gpu()
                || !shadow::draw(dc, &self.shadows, self.dpi / 96.0, r, radius, blur, opacity)
            {
                shadow::fallback(dc, brush, r, radius, blur, opacity);
            }
        }
    }
    fn release(&mut self) {
        *self.shadows.get_mut() = shadow::Cache::default();
        self.bitmaps.get_mut().clear();
        self.resources.release();
        drop(self.placeholder.take());
        self.text_cache.get_mut().clear();
        drop(self.format.take());
        drop(self.write.take());
        drop(self.factory.take());
    }
}
impl Drop for Gfx {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg_attr(feature = "release", allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExitD3dPolicy {
    Background,
    Release,
    Forget,
}

#[cfg(not(feature = "release"))]
impl ExitD3dPolicy {
    fn parse(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some(v) if v.eq_ignore_ascii_case("forget") => Self::Forget,
            Some(v) if v.eq_ignore_ascii_case("release") => Self::Release,
            _ => Self::Background,
        }
    }

    fn current() -> Self {
        static POLICY: std::sync::OnceLock<ExitD3dPolicy> = std::sync::OnceLock::new();
        *POLICY.get_or_init(|| Self::parse(std::env::var("ORIEL_DEV_EXIT_D3D").ok().as_deref()))
    }
}

#[cfg(not(feature = "release"))]
fn exit_d3d_policy() -> ExitD3dPolicy {
    ExitD3dPolicy::current()
}

#[cfg(feature = "release")]
fn exit_d3d_policy() -> ExitD3dPolicy {
    ExitD3dPolicy::Background
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExitReleaseWait {
    pub timed_out: bool,
    pub remaining: usize,
    pub waited: std::time::Duration,
}

struct ExitD3dDevice {
    _device: ID3D11Device,
}

// SAFETY: Constructed only after checking GetCreationFlags() lacks
// D3D11_CREATE_DEVICE_SINGLETHREADED. ID3D11Device is free-threaded and
// requires no COM STA apartment to drop.
unsafe impl Send for ExitD3dDevice {}

fn exit_release_tracker() -> &'static (std::sync::Mutex<usize>, std::sync::Condvar) {
    static TRACKER: std::sync::OnceLock<(std::sync::Mutex<usize>, std::sync::Condvar)> =
        std::sync::OnceLock::new();
    TRACKER.get_or_init(|| (std::sync::Mutex::new(0), std::sync::Condvar::new()))
}

fn spawn_exit_d3d_drop(
    device: ID3D11Device,
    window: u32,
    log: impl Fn(&str, &[(&str, &str)]) + Send + 'static,
) -> std::result::Result<(), ID3D11Device> {
    // SAFETY: query creation flags on this live UI-owned device.
    let single_threaded =
        unsafe { device.GetCreationFlags() & D3D11_CREATE_DEVICE_SINGLETHREADED.0 != 0 };
    if single_threaded {
        return Err(device);
    }
    let (lock, cvar) = exit_release_tracker();
    *lock.lock().unwrap_or_else(|e| e.into_inner()) += 1;
    let wrapped = ExitD3dDevice { _device: device };
    let spawned = std::thread::Builder::new()
        .name(format!("oriel-exit-d3d-{window}"))
        .spawn(move || {
            let win = window.to_string();
            log("gpu_exit_release_start", &[("window", &win)]);
            let started = std::time::Instant::now();
            drop(wrapped);
            let ms = format!("{:.3}", started.elapsed().as_secs_f64() * 1000.);
            log("gpu_exit_release_end", &[("window", &win), ("ms", &ms)]);
            let (lock, cvar) = exit_release_tracker();
            let mut pending = lock.lock().unwrap_or_else(|e| e.into_inner());
            *pending = pending.saturating_sub(1);
            cvar.notify_all();
        });
    if spawned.is_err() {
        let mut pending = lock.lock().unwrap_or_else(|e| e.into_inner());
        *pending = pending.saturating_sub(1);
        cvar.notify_all();
        // Spawn failed: device was moved into the closure and already dropped on failure.
        return Ok(());
    }
    Ok(())
}

/// Waits up to `timeout` for every background exit D3D device release thread
/// to finish before `exit_released` and `TerminateProcess`.
pub fn wait_exit_releases(timeout: std::time::Duration) -> ExitReleaseWait {
    let started = std::time::Instant::now();
    let (lock, cvar) = exit_release_tracker();
    let mut pending = lock.lock().unwrap_or_else(|e| e.into_inner());
    let deadline = started + timeout;
    while *pending > 0 {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return ExitReleaseWait {
                timed_out: true,
                remaining: *pending,
                waited: started.elapsed(),
            };
        }
        let (guard, result) = cvar
            .wait_timeout(pending, left)
            .unwrap_or_else(|e| e.into_inner());
        pending = guard;
        if result.timed_out() && *pending > 0 && std::time::Instant::now() >= deadline {
            return ExitReleaseWait {
                timed_out: true,
                remaining: *pending,
                waited: started.elapsed(),
            };
        }
    }
    ExitReleaseWait {
        timed_out: false,
        remaining: 0,
        waited: started.elapsed(),
    }
}

/// A hidden or minimized window has an empty visible region. Depending on the
/// display state, GDI then either skips the software target's BitBlt or fails it
/// with ERROR_INVALID_HANDLE. Both mean no pixel could be shown, and Windows asks
/// for a full repaint once the window is visible, so this is not a lost target.
///
/// # Safety
/// `hdc` must be the live window DC the software target was bound to.
unsafe fn blit_had_no_target(error: &Error, hdc: HDC) -> bool {
    error.code() == ERROR_INVALID_HANDLE.to_hresult()
        // SAFETY: the caller still holds this DC; the RECT outlives the query.
        && unsafe { GetClipBox(hdc, &mut RECT::default()) } == NULLREGION
}

fn soft_resources(
    factory: &ID2D1Factory1,
    dpi: f32,
    target_ready: impl FnOnce(),
) -> Result<Resources> {
    // SAFETY: single-threaded factory is called on its owning UI thread.
    unsafe {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: dpi,
            dpiY: dpi,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let soft = factory.CreateDCRenderTarget(&props)?;
        target_ready();
        let dc: ID2D1DeviceContext = soft.cast()?;
        let brush = dc.CreateSolidColorBrush(&rgb(0), None)?;
        Ok(Resources {
            dc: Some(dc),
            brush: Some(brush),
            soft: Some(soft),
            panel: RefCell::default(),
            swap: None,
            d2d: None,
            d3d: None,
        })
    }
}

fn rgb(c: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((c >> 16) & 255) as f32 / 255.0,
        g: ((c >> 8) & 255) as f32 / 255.0,
        b: (c & 255) as f32 / 255.0,
        a: 1.0,
    }
}
fn rect(r: [f32; 4]) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r[0],
        top: r[1],
        right: r[2],
        bottom: r[3],
    }
}

/// Borrowed immediate drawing API; cannot retain device/back-buffer references.
pub struct Frame<'a> {
    dc: &'a ID2D1DeviceContext,
    brush: &'a ID2D1SolidColorBrush,
    placeholder: &'a Placeholder,
    format: Option<&'a IDWriteTextFormat>,
    text_cache: &'a RefCell<HashMap<(String, u32), Placeholder>>,
    bitmaps: &'a BitmapCache,
    shadows: &'a RefCell<shadow::Cache>,
    bitmap_tick: u64,
    panel: Option<&'a RefCell<Option<std::rc::Rc<ID2D1Bitmap1>>>>,
    bitmap_missed: Cell<bool>,
    dpi_scale: f32,
    upload_bytes: &'a Cell<u64>,
    upload_count: &'a Cell<u32>,
    upload_deferred: &'a Cell<bool>,
}
/// Brushes for DirectWrite drawing effects on one device context and frame.
pub struct TextEffects<const N: usize>([Option<ID2D1SolidColorBrush>; N]);

/// A weak handle so UI layout caches never retain a lost device.
#[derive(Default)]
pub struct OpaquePanel(std::rc::Weak<ID2D1Bitmap1>);

impl Frame<'_> {
    /// Apply a local affine transform for cached drawing and restore the frame's
    /// transform on return (also during unwinding). Uses the existing brush/DC.
    pub fn with_transform(&self, values: [f32; 6], draw: impl FnOnce(&Self)) {
        if values == [1., 0., 0., 1., 0., 0.] {
            draw(self);
            return;
        }
        use windows::Foundation::Numerics::Matrix3x2;
        struct Restore<'a>(&'a ID2D1DeviceContext, Matrix3x2);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                // SAFETY: borrowed UI-thread context outlives this stack guard.
                unsafe {
                    self.0.SetTransform(&self.1);
                }
            }
        }
        let mut previous = Matrix3x2::default();
        let [a, b, c, d, x, y] = values;
        let local = Matrix3x2 {
            M11: a,
            M12: b,
            M21: c,
            M22: d,
            M31: x,
            M32: y,
        };
        // SAFETY: this frame's owning UI thread; no retained pointers or resources.
        unsafe {
            self.dc.GetTransform(&mut previous);
            self.dc.SetTransform(&ink::mul(&local, &previous));
        }
        let _restore = Restore(self.dc, previous);
        draw(self);
    }
    /// One precomputed icon glyph; stack-only run, borrowed UI-thread brush/target.
    pub fn icon_glyph(
        &self,
        font: &LoadedIconFont,
        codepoint: u16,
        em_size: f32,
        rect: [f32; 4],
        color: u32,
        opacity: f32,
    ) -> bool {
        let Some(&(glyph, advance)) = font.glyphs.get(&codepoint) else {
            return false;
        };
        let advance = advance * em_size;
        let units = f32::from(font.metrics.designUnitsPerEm).max(1.);
        let ascent = f32::from(font.metrics.ascent) / units * em_size;
        let descent = f32::from(font.metrics.descent) / units * em_size;
        // SAFETY: immutable free-threaded IDWriteFontFace; stack glyph/advance live
        // through DrawGlyphRun. D2D target and brush belong to this calling UI thread.
        unsafe {
            self.brush.SetColor(&rgb(color));
            self.brush.SetOpacity(opacity);
            let mut run = DWRITE_GLYPH_RUN {
                fontFace: std::mem::ManuallyDrop::new(Some(font.face.clone())),
                fontEmSize: em_size,
                glyphCount: 1,
                glyphIndices: &glyph,
                glyphAdvances: &advance,
                glyphOffsets: std::ptr::null(),
                isSideways: BOOL(0),
                bidiLevel: 0,
            };
            ID2D1RenderTarget::DrawGlyphRun(
                self.dc,
                D2D_POINT_2F {
                    x: (rect[0] + rect[2] - advance) * 0.5,
                    y: (rect[1] + rect[3] - ascent - descent) * 0.5 + ascent,
                },
                &run,
                self.brush,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            std::mem::ManuallyDrop::drop(&mut run.fontFace);
            self.brush.SetOpacity(1.);
        }
        true
    }
    /// Cache an opaque, pixel-aligned panel at the frame origin. The caller
    /// replaces the handle when its contents, geometry or DPI changes.
    pub fn opaque_panel(&self, handle: &mut OpaquePanel, size: [u32; 2], paint: impl FnOnce()) {
        let Some(slot) = self.panel else {
            return paint();
        };
        let bitmap = if let Some(bitmap) = handle.0.upgrade() {
            bitmap
        } else {
            let dpi = self.dpi_scale * 96.;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: dpi,
                dpiY: dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                ..Default::default()
            };
            // SAFETY: same UI context, pixel format, DPI and text antialiasing as
            // the swap target. Restore the target before sampling the bitmap.
            unsafe {
                let Ok(target) = self.dc.GetTarget() else {
                    return paint();
                };
                let Ok(bitmap) = self.dc.CreateBitmap(
                    D2D_SIZE_U {
                        width: size[0],
                        height: size[1],
                    },
                    None,
                    0,
                    &props,
                ) else {
                    return paint();
                };
                self.dc.SetTarget(&bitmap);
                self.dc.Clear(Some(&D2D1_COLOR_F {
                    r: 0.,
                    g: 0.,
                    b: 0.,
                    a: 0.,
                }));
                self.bitmap_missed.set(false);
                paint();
                self.dc.SetTarget(&target);
                let bitmap = std::rc::Rc::new(bitmap);
                if !self.bitmap_missed.get() {
                    handle.0 = std::rc::Rc::downgrade(&bitmap);
                    *slot.borrow_mut() = Some(bitmap.clone());
                }
                bitmap
            }
        };
        // SAFETY: one-to-one pixel copy on the originating context. A flip-
        // discard back buffer still receives the entire panel on every frame.
        unsafe {
            self.dc.DrawBitmap(
                &*bitmap,
                None,
                1.,
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                None,
                None,
            );
        }
    }

    /// Rubber band inside the caller's body clip. A system Highlight color
    /// enables an opaque stroke with no fill.
    pub fn selection_rect(&self, r: [f32; 4], color: u32, high_contrast: bool) {
        if !high_contrast {
            self.fill_alpha(r, color, 0.15);
        }
        self.outline_alpha(
            r,
            color,
            if high_contrast { 2. } else { 1. },
            if high_contrast { 1. } else { 0.6 },
        );
    }
    pub fn dpi_scale(&self) -> f32 {
        self.dpi_scale
    }
    /// Draws a top-down premultiplied BGRA image into `r` (DIP). Returns false
    /// when it is not on the device yet and this frame's upload budget is spent.
    pub fn bitmap(
        &self,
        r: [f32; 4],
        width: u32,
        height: u32,
        stride: u32,
        pixels: &Arc<[u8]>,
        opacity: f32,
    ) -> bool {
        let drawn = self.bitmap_region(r, [width, height, stride], pixels, opacity, None);
        if !drawn {
            self.bitmap_missed.set(true);
        }
        drawn
    }
    /// Applies a clockwise quarter-turn around the center of the destination.
    /// The caller supplies the oriented bounds.
    pub fn bitmap_quarter_turn(
        &self,
        r: [f32; 4],
        dimensions: [u32; 3],
        pixels: &Arc<[u8]>,
        turns: u8,
    ) -> bool {
        use windows::Foundation::Numerics::Matrix3x2;
        let (a, b) = match turns % 4 {
            0 => return self.bitmap_region(r, dimensions, pixels, 1.0, None),
            1 => (0.0, 1.0),
            2 => (-1.0, 0.0),
            _ => (0.0, -1.0),
        };
        let (x, y) = ((r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5);
        let (mut w, mut h) = ((r[2] - r[0]) * 0.5, (r[3] - r[1]) * 0.5);
        if !turns.is_multiple_of(2) {
            std::mem::swap(&mut w, &mut h);
        }
        let mut previous = Matrix3x2::default();
        // SAFETY: this UI-thread frame owns the transform for the duration of
        // the bitmap draw. Clipping was set in the caller's coordinates.
        unsafe {
            self.dc.GetTransform(&mut previous);
            self.dc.SetTransform(&Matrix3x2 {
                M11: a,
                M12: b,
                M21: -b,
                M22: a,
                M31: x - a * x + b * y,
                M32: y - b * x - a * y,
            });
        }
        let drawn = self.bitmap_region([x - w, y - h, x + w, y + h], dimensions, pixels, 1.0, None);
        // SAFETY: restore the transform before the next draw on this frame.
        unsafe { self.dc.SetTransform(&previous) };
        drawn
    }

    /// Optional source rectangle is in source pixels (bitmap DPI is 96).
    pub fn bitmap_region(
        &self,
        r: [f32; 4],
        dimensions: [u32; 3],
        pixels: &Arc<[u8]>,
        opacity: f32,
        source: Option<[f32; 4]>,
    ) -> bool {
        self.bitmap_region_sampled(
            r,
            dimensions,
            pixels,
            opacity,
            source,
            D2D1_INTERPOLATION_MODE_LINEAR,
        )
    }
    /// Full-opacity product artwork, downsampled from the largest ICO frame.
    pub fn bitmap_high_quality(
        &self,
        r: [f32; 4],
        dimensions: [u32; 3],
        pixels: &Arc<[u8]>,
    ) -> bool {
        let drawn = self.bitmap_region_sampled(
            r,
            dimensions,
            pixels,
            1.,
            None,
            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
        );
        if !drawn {
            self.bitmap_missed.set(true);
        }
        drawn
    }
    fn bitmap_region_sampled(
        &self,
        r: [f32; 4],
        dimensions: [u32; 3],
        pixels: &Arc<[u8]>,
        opacity: f32,
        source: Option<[f32; 4]>,
        sampling: D2D1_INTERPOLATION_MODE,
    ) -> bool {
        let [width, height, stride] = dimensions;
        let key = Arc::as_ptr(pixels) as *const u8 as usize;
        let Ok(mut cache) = self.bitmaps.try_borrow_mut() else {
            return false;
        };
        if let std::collections::hash_map::Entry::Vacant(slot) = cache.entry(key) {
            let needed =
                u64::from(stride) * u64::from(height.saturating_sub(1)) + u64::from(width) * 4;
            if width == 0 || height == 0 || stride < width * 4 || (pixels.len() as u64) < needed {
                return false;
            }
            let bytes = u64::from(stride) * u64::from(height);
            if !upload_allowed(self.upload_bytes.get(), self.upload_count.get(), bytes) {
                self.upload_deferred.set(true);
                return false;
            }
            self.upload_bytes
                .set(self.upload_bytes.get().saturating_add(bytes));
            self.upload_count.set(self.upload_count.get() + 1);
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
            // SAFETY: the validated CPU buffer outlives this synchronous copy; the
            // bitmap belongs to this UI-thread context and is dropped with it.
            let created = unsafe {
                self.dc.CreateBitmap(
                    D2D_SIZE_U { width, height },
                    Some(pixels.as_ptr().cast()),
                    stride,
                    &props,
                )
            };
            match created {
                Ok(bitmap) => {
                    slot.insert((pixels.clone(), bitmap, self.bitmap_tick));
                }
                Err(_) => return false,
            }
        }
        let Some((_, bitmap, tick)) = cache.get_mut(&key) else {
            return false;
        };
        *tick = self.bitmap_tick;
        // SAFETY: cached bitmap was created on this same device context.
        unsafe {
            let source = source.map(rect);
            self.dc.DrawBitmap(
                &*bitmap,
                Some(&rect(r)),
                opacity,
                sampling,
                source.as_ref().map(|r| r as *const _),
                None,
            );
        }
        true
    }
    pub fn rounded_fill(&self, r: [f32; 4], radius: f32, color: impl Into<Paint>) {
        let color = color.into();
        self.rounded_fill_with(r, radius, color.rgb, color.opacity, None);
    }
    pub fn clip(&self, r: [f32; 4]) {
        // SAFETY: balanced by unclip within this borrowed UI-thread frame.
        unsafe {
            self.dc
                .PushAxisAlignedClip(&rect(r), D2D1_ANTIALIAS_MODE_ALIASED);
        }
    }
    /// Soft, zero-offset rounded shadow using concentric alpha fills. No effects
    /// or transient GPU resources, so the software first-frame path works too.
    pub fn rounded_shadow(&self, r: [f32; 4], radius: f32, blur: f32, opacity: f32) {
        shadow::fallback(self.dc, self.brush, r, radius, blur, opacity);
    }
    /// One cached premultiplied Shadow-effect bitmap per geometry/DPI/device.
    /// Position and opacity never invalidate it (Toast fade / Shelf slide).
    pub fn soft_shadow(&self, r: [f32; 4], radius: f32, blur: f32, opacity: f32) {
        if self.panel.is_none()
            || !shadow::draw(
                self.dc,
                self.shadows,
                self.dpi_scale,
                r,
                radius,
                blur,
                opacity,
            )
        {
            self.rounded_shadow(r, radius, blur, opacity);
        }
    }
    /// `rounded_fill` / `rounded_outline` with a uniform opacity (fading overlays
    /// such as the toast); the shared brush is back at opacity 1 afterwards.
    pub fn rounded_fill_alpha(
        &self,
        r: [f32; 4],
        radius: f32,
        color: impl Into<Paint>,
        opacity: f32,
    ) {
        let color = color.into();
        let opacity = opacity * color.opacity;
        self.rounded_fill_with(r, radius, color.rgb, opacity, None);
    }
    pub fn rounded_outline_alpha(
        &self,
        r: [f32; 4],
        radius: f32,
        width: f32,
        color: impl Into<Paint>,
        opacity: f32,
    ) {
        let color = color.into();
        let opacity = opacity * color.opacity;
        self.rounded_fill_with(r, radius, color.rgb, opacity, Some(width));
    }
    fn rounded_fill_with(
        &self,
        r: [f32; 4],
        radius: f32,
        color: u32,
        opacity: f32,
        stroke: Option<f32>,
    ) {
        let rounded = D2D1_ROUNDED_RECT {
            rect: rect(r),
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: synchronous drawing on the frame's UI-thread-owned resources.
        unsafe {
            self.brush.SetColor(&rgb(color));
            self.brush.SetOpacity(opacity.clamp(0.0, 1.0));
            match stroke {
                Some(width) => self
                    .dc
                    .DrawRoundedRectangle(&rounded, self.brush, width, None),
                None => self.dc.FillRoundedRectangle(&rounded, self.brush),
            }
            self.brush.SetOpacity(1.0);
        }
    }
    pub fn rounded_outline(&self, r: [f32; 4], radius: f32, width: f32, color: impl Into<Paint>) {
        let color = color.into();
        self.rounded_fill_with(r, radius, color.rgb, color.opacity, Some(width));
    }
    pub fn unclip(&self) {
        // SAFETY: caller balances each clip in the same synchronous draw.
        unsafe {
            self.dc.PopAxisAlignedClip();
        }
    }
    pub fn text_layout(
        &self,
        layout: &TextLayout,
        r: [f32; 4],
        color: impl Into<Paint>,
        opacity: f32,
    ) {
        let color = color.into();
        let opacity = opacity * color.opacity;
        // SAFETY: device-independent layout and UI-thread resources live through
        // the draw. Layout width, no-wrap and ellipsis bound each cell; the view
        // supplies one body/header clip instead of pushing a clip for every cell.
        unsafe {
            self.brush.SetColor(&rgb(color.rgb));
            self.brush.SetOpacity(opacity);
            self.dc.DrawTextLayout(
                D2D_POINT_2F { x: r[0], y: r[1] },
                &layout.raw,
                self.brush,
                if layout.monochrome {
                    D2D1_DRAW_TEXT_OPTIONS_NONE
                } else {
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT
                },
            );
            self.brush.SetOpacity(1.0);
        }
    }

    /// Draw against the caller's existing clip, submitting only intersecting glyphs.
    pub fn text_layout_clipped_x(
        &self,
        layout: &TextLayout,
        origin: [f32; 2],
        clip: [f32; 2],
        color: impl Into<Paint>,
    ) {
        let color = color.into();
        if let Some(glyphs) = &layout.visible_glyphs {
            if color.opacity >= 1. && glyphs.draw(self, origin, clip, color.rgb, layout.monochrome)
            {
                return;
            }
        }
        self.text_layout(layout, [origin[0], origin[1], 0.0, 0.0], color, 1.0);
    }
    pub fn text_effects<const N: usize>(&self, colors: [u32; N]) -> TextEffects<N> {
        // SAFETY: each brush is created by this frame's live device context.
        TextEffects(
            colors.map(|color| unsafe { self.dc.CreateSolidColorBrush(&rgb(color), None).ok() }),
        )
    }

    pub fn text_layout_with_effects<const N: usize>(
        &self,
        layout: &TextLayout,
        origin: [f32; 2],
        color: u32,
        effects: &TextEffects<N>,
        ranges: impl Iterator<Item = (std::ops::Range<usize>, usize)> + Clone,
    ) {
        use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE;
        for (range, index) in ranges.clone() {
            if let Some(Some(brush)) = effects.0.get(index) {
                // SAFETY: each effect is an ID2D1Brush owned by this frame's device.
                let _ = unsafe {
                    layout.raw.SetDrawingEffect(
                        brush,
                        DWRITE_TEXT_RANGE {
                            startPosition: range.start as u32,
                            length: range.len() as u32,
                        },
                    )
                };
            }
        }
        self.text_layout(layout, [origin[0], origin[1], 0.0, 0.0], color, 1.0);
        for (range, _) in ranges {
            // SAFETY: clear retained brush references before the frame ends,
            // so the cached layout survives a D2D device or theme change.
            let _ = unsafe {
                layout.raw.SetDrawingEffect(
                    None::<&windows::core::IUnknown>,
                    DWRITE_TEXT_RANGE {
                        startPosition: range.start as u32,
                        length: range.len() as u32,
                    },
                )
            };
        }
    }

    pub fn display_list(&self, list: &DisplayList) {
        for command in &list.0 {
            match command {
                DrawCmd::FillRect { rect, color } => self.fill(*rect, *color),
                DrawCmd::StrokeRoundedRect {
                    rect,
                    radius,
                    width,
                    color,
                } => self.rounded_outline(*rect, *radius, *width, *color),
                DrawCmd::StrokeRect { rect, color, width } => {
                    self.outline_alpha(*rect, color.rgb, *width, color.opacity)
                }
                DrawCmd::FillRoundedRect {
                    rect,
                    radius,
                    color,
                } => self.rounded_fill_alpha(*rect, *radius, *color, 1.),
                DrawCmd::Text {
                    origin,
                    text,
                    size,
                    color,
                } => {
                    let Some(format) = self.format else {
                        continue;
                    };
                    let Ok(mut cache) = self.text_cache.try_borrow_mut() else {
                        continue;
                    };
                    let key = (text.clone(), size.to_bits());
                    if !cache.contains_key(&key) {
                        if let Ok(glyphs) = text_glyphs(format, text, *size, None) {
                            cache.insert(key.clone(), glyphs);
                        }
                    }
                    if let Some(glyphs) = cache.get(&key) {
                        self.glyph_run(glyphs, *origin, *color);
                    }
                }
            }
        }
    }
    pub fn fill(&self, r: [f32; 4], color: impl Into<Paint>) {
        let c = color.into();
        self.fill_alpha(r, c.rgb, c.opacity);
    }
    pub fn fill_alpha(&self, r: [f32; 4], color: u32, opacity: f32) {
        if opacity <= 0. {
            return;
        }
        // SAFETY: the shared brush/context belongs to this UI-thread frame; restore opacity.
        unsafe {
            self.brush.SetColor(&rgb(color));
            self.brush.SetOpacity(opacity.clamp(0., 1.));
            self.dc.FillRectangle(&rect(r), self.brush);
            self.brush.SetOpacity(1.);
        }
    }
    /// Four to sixteen brush-interpolated strips, shared by the DC and GPU targets. No allocations.
    pub fn fill_h_gradient(&self, r: [f32; 4], from: impl Into<Paint>, to: impl Into<Paint>) {
        let from = from.into();
        let to = to.into();
        if (from.opacity <= 0. && to.opacity <= 0.) || r[2] <= r[0] || r[3] <= r[1] {
            return;
        }
        let steps = ((r[2] - r[0]).ceil() as usize).clamp(4, 16);
        let same_rgb = from.rgb == to.rgb;
        // SAFETY: the shared brush/context belongs to this UI-thread frame; restore opacity.
        unsafe {
            if same_rgb {
                self.brush.SetColor(&rgb(from.rgb));
            }
            for i in 0..steps {
                let t = (i as f32 + 0.5) / steps as f32;
                let opacity = from.opacity + (to.opacity - from.opacity) * t;
                if opacity <= 0. {
                    continue;
                }
                if !same_rgb {
                    let color = [16, 8, 0].into_iter().fold(0, |rgb, shift| {
                        let a = ((from.rgb >> shift) & 255) as f32;
                        let b = ((to.rgb >> shift) & 255) as f32;
                        rgb | (((a + (b - a) * t).round() as u32) << shift)
                    });
                    self.brush.SetColor(&rgb(color));
                }
                let strip = [
                    r[0] + (r[2] - r[0]) * i as f32 / steps as f32,
                    r[1],
                    r[0] + (r[2] - r[0]) * (i + 1) as f32 / steps as f32,
                    r[3],
                ];
                self.brush.SetOpacity(opacity.clamp(0., 1.));
                self.dc.FillRectangle(&rect(strip), self.brush);
            }
            self.brush.SetOpacity(1.);
        }
    }
    /// 20-DIP dotted indeterminate ring; used only by a visible loading panel.
    pub fn spinner(&self, center: [f32; 2], phase: f32, color: impl Into<Paint>) {
        self.spinner_sized(center, 8.0, 2.0, phase, color);
    }
    /// Dotted indeterminate ring with caller-specified ring radius and dot radius (DIP).
    pub fn spinner_sized(
        &self,
        center: [f32; 2],
        radius: f32,
        dot_radius: f32,
        phase: f32,
        color: impl Into<Paint>,
    ) {
        let color = color.into();
        // SAFETY: UI-thread frame resources live until EndDraw; no retained data.
        unsafe {
            self.brush.SetColor(&rgb(color.rgb));
            for i in 0..12 {
                let angle = phase + i as f32 * std::f32::consts::TAU / 12.0;
                self.brush.SetOpacity(color.opacity * (i + 1) as f32 / 12.0);
                self.dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: center[0] + angle.cos() * radius,
                            y: center[1] + angle.sin() * radius,
                        },
                        radiusX: dot_radius,
                        radiusY: dot_radius,
                    },
                    self.brush,
                );
            }
            self.brush.SetOpacity(1.0);
        }
    }
    pub fn outline(&self, r: [f32; 4], color: impl Into<Paint>) {
        let c = color.into();
        self.outline_alpha(r, c.rgb, 1.2, c.opacity);
    }
    pub fn outline_alpha(&self, r: [f32; 4], color: u32, width: f32, opacity: f32) {
        if opacity <= 0. || width <= 0. {
            return;
        }
        // SAFETY: borrowed UI-thread resources, no retained pointers; restore brush opacity.
        unsafe {
            self.brush.SetColor(&rgb(color));
            self.brush.SetOpacity(opacity.clamp(0., 1.));
            self.dc
                .DrawRectangle(&rect(r), self.brush, width, None::<&ID2D1StrokeStyle>);
            self.brush.SetOpacity(1.);
        }
    }
    pub fn line(&self, a: [f32; 2], b: [f32; 2], color: impl Into<Paint>) {
        let c = color.into();
        self.line_alpha(a, b, c.rgb, 1.2, c.opacity);
    }
    pub fn line_alpha(&self, a: [f32; 2], b: [f32; 2], color: u32, width: f32, opacity: f32) {
        if opacity <= 0. || width <= 0. {
            return;
        }
        // SAFETY: frame resources and copied coordinates live through this call; restore opacity.
        unsafe {
            self.brush.SetColor(&rgb(color));
            self.brush.SetOpacity(opacity.clamp(0., 1.));
            self.dc.DrawLine(
                D2D_POINT_2F { x: a[0], y: a[1] },
                D2D_POINT_2F { x: b[0], y: b[1] },
                self.brush,
                width,
                None::<&ID2D1StrokeStyle>,
            );
            self.brush.SetOpacity(1.);
        }
    }
    pub fn placeholder(&self, origin: [f32; 2], color: impl Into<Paint>) {
        let color = color.into();
        self.glyph_run(self.placeholder, origin, color);
    }
    fn glyph_run(&self, text: &Placeholder, origin: [f32; 2], color: impl Into<Paint>) {
        let color = color.into();
        // SAFETY: device-independent glyphs and device resources are borrowed
        // until EndDraw, all used on their owning UI thread.
        unsafe {
            self.brush.SetColor(&rgb(color.rgb));
            self.brush.SetOpacity(color.opacity);
            let mut run = DWRITE_GLYPH_RUN {
                fontFace: std::mem::ManuallyDrop::new(Some(text.face.clone())),
                fontEmSize: text.em,
                glyphCount: text.glyphs.len() as u32,
                glyphIndices: text.glyphs.as_ptr(),
                glyphAdvances: text.advances.as_ptr(),
                glyphOffsets: std::ptr::null(),
                isSideways: BOOL(0),
                bidiLevel: 0,
            };
            // Select the base render-target method (no glyph description needed).
            windows::Win32::Graphics::Direct2D::ID2D1RenderTarget::DrawGlyphRun(
                self.dc,
                D2D_POINT_2F {
                    x: origin[0],
                    y: origin[1] + text.baseline,
                },
                &run,
                self.brush,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            std::mem::ManuallyDrop::drop(&mut run.fontFace);
            self.brush.SetOpacity(1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closed_window_skips_device_creation_after_startup_coordination() {
        let slot = Arc::new(AtomicIsize::new(1));
        let close = slot.clone();
        let rx =
            spawn_gpu_init_with(0, slot, move || close.store(0, Ordering::Release), || {}).unwrap();
        assert!(matches!(
            rx.recv_timeout(std::time::Duration::from_secs(1)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
    }

    #[test]
    fn upload_budget_always_allows_the_first_nonzero_bitmap() {
        for bytes in [1, 589_824, 512 * 512 * 4, u64::MAX] {
            assert!(upload_allowed(0, 0, bytes));
        }
        assert!(!upload_allowed(0, 0, 0));
        assert!(!upload_allowed(512 * 512 * 4, 1, 4));
        assert!(!upload_allowed(u64::MAX, 1, 1));
    }
    #[test]
    fn upload_budget_fits_sixteen_reference_tiles() {
        let bytes = 96 * 96 * 4;
        for count in 0..16 {
            assert!(upload_allowed(u64::from(count) * bytes, count, bytes));
        }
        assert!(!upload_allowed(16 * bytes, 16, bytes));
    }
    #[test]
    fn tiny_uploads_obey_the_sixty_four_call_ceiling() {
        let bytes = 48 * 27 * 4;
        for count in 0..64 {
            assert!(upload_allowed(u64::from(count) * bytes, count, bytes));
        }
        assert!(!upload_allowed(64 * bytes, 64, bytes));
    }
    #[test]
    fn mixed_uploads_charge_full_stride_and_allow_an_exact_byte_fit() {
        let reference = 96 * 96 * 4;
        let small = 48 * 27 * 4;
        let used = 8 * reference + 8 * small;
        let remainder = 589_824 - used;
        assert!(upload_allowed(used, 16, remainder));
        assert!(!upload_allowed(used, 16, remainder + 1));
        // A padded 96px row has a 512-byte stride: twelve such uploads fit.
        let padded = 512 * 96;
        assert!(upload_allowed(11 * padded, 11, padded));
        assert!(!upload_allowed(12 * padded, 12, padded));
        assert!(!upload_allowed(4, 1, 512 * 512 * 4));
    }
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, GetWindowRect, PeekMessageW,
        PostMessageW, ShowWindow, TranslateMessage, HMENU, MSG, PM_REMOVE, SW_SHOWMINNOACTIVE,
        SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WM_SYSKEYDOWN, WM_SYSKEYUP, WS_OVERLAPPEDWINDOW,
    };
    struct TestWindow(HWND);
    impl Drop for TestWindow {
        fn drop(&mut self) {
            // SAFETY: test window destroyed on the creating test thread,
            // after the graphics object (declared later) has been shut down.
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }

    #[test]
    fn software_draw_survives_hidden_and_minimized_windows() {
        // SAFETY: built-in STATIC class, owned window, never activated.
        let window = TestWindow(unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("Oriel hidden draw test"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                320,
                200,
                HWND::default(),
                HMENU::default(),
                HINSTANCE::default(),
                None,
            )
            .unwrap()
        });
        // SAFETY: test owns HWND and graphics on this thread, drops graphics first.
        let mut gfx = unsafe { Gfx::new_soft(window.0, 96, |_| {}).unwrap() };
        let mut check = |state: &str, visible: bool| {
            // SAFETY: balanced DC on our live window; reads one pixel of it.
            let clip = |pixel: bool| unsafe {
                let hdc = GetDC(window.0);
                let kind = GetClipBox(hdc, &mut RECT::default());
                let color = if pixel { GetPixel(hdc, 20, 20).0 } else { 0 };
                ReleaseDC(window.0, hdc);
                (kind != NULLREGION, color)
            };
            assert_eq!(clip(false).0, visible, "{state}");
            gfx.draw(|f| f.fill([0., 0., 320., 200.], 0x336699), false)
                .unwrap_or_else(|e| panic!("{state}: {} {}", e.source, e.error));
            if visible {
                assert_eq!(clip(true).1, 0x996633, "{state}"); // COLORREF is BGR
            }
        };
        check("hidden", false);
        // SAFETY: show, minimize and hide only our test window, without activation.
        unsafe {
            let _ = ShowWindow(window.0, SW_SHOWNOACTIVATE);
        }
        check("shown", true);
        // SAFETY: as above.
        unsafe {
            let _ = ShowWindow(window.0, SW_SHOWMINNOACTIVE);
        }
        check("minimized", false);
        // SAFETY: as above.
        unsafe {
            let _ = ShowWindow(window.0, SW_SHOWNOACTIVATE);
        }
        check("restored", true);
        gfx.shutdown();
    }

    #[test]
    fn software_warp_resize_and_injected_loss_recover_on_the_same_hwnd() {
        // SAFETY: built-in STATIC class, owned window; no real mouse/input,
        // activation or shared application state is used by this test.
        let window = TestWindow(unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("Oriel render lifecycle test"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                320,
                200,
                HWND::default(),
                HMENU::default(),
                HINSTANCE::default(),
                None,
            )
            .unwrap()
        });
        // SAFETY: test owns HWND and graphics on this thread, drops graphics first.
        let mut gfx = unsafe { Gfx::new_soft(window.0, 96, |_| {}).unwrap() };
        // SAFETY: D2D DC presentation needs a visible client DC; show without
        // activation, just as the real first-frame path does.
        unsafe {
            let _ = ShowWindow(window.0, SW_SHOWNOACTIVATE);
        }
        let draw = |gfx: &mut Gfx, inject| {
            gfx.draw(
                |f| {
                    f.fill([0.0, 0.0, 320.0, 200.0], 0xFFFFFF);
                    assert_paint_helpers_restore_opacity(f);
                    assert_local_transforms_restore_the_context(f);
                    f.placeholder([16.0, 52.0], 0x1F2937);
                },
                inject,
            )
        };
        assert!(!gfx.is_gpu());
        draw(&mut gfx, false).unwrap(); // software first frame precedes D3D
                                        // SAFETY: monitor lookup for our live HWND.
        let monitor = unsafe { MonitorFromWindow(window.0, MONITOR_DEFAULTTONEAREST) };
        gfx.upgrade(create_device(monitor, true).unwrap()).unwrap();
        assert!(gfx.is_gpu());
        for id in [
            oriel_core::iconpack::IconPackId::Remix,
            oriel_core::iconpack::IconPackId::Phosphor,
            oriel_core::iconpack::IconPackId::Tabler,
        ] {
            let (_, json) = id.asset_dir_and_json().unwrap();
            let map = oriel_core::iconpack::IconPack::parse(
                id,
                &std::fs::read_to_string(appearance_asset_path(&format!(
                    "iconpacks/{}/{json}",
                    id.as_str()
                )))
                .unwrap(),
            )
            .unwrap();
            let font = LoadedIconFont::load(&map).unwrap();
            gfx.draw(
                |frame| {
                    assert!(frame.icon_glyph(
                        &font,
                        id.structural().folder,
                        24.,
                        [10., 10., 50., 50.],
                        0xFFD54F,
                        0.7
                    ));
                    for (i, code) in map.codepoints().iter().enumerate() {
                        let x = (i % 16) as f32 * 18.;
                        let y = (i / 16) as f32 * 18.;
                        let _ = frame.icon_glyph(
                            &font,
                            *code,
                            16.,
                            [x, y, x + 18., y + 18.],
                            0x4285C9,
                            1.,
                        );
                    }
                },
                false,
            )
            .unwrap();
        }
        assert_cached_panel_pixels(&mut gfx);
        // Device upgrade starts with an empty bitmap cache. Resident generic
        // icons must remain drawable after a burst reaches the upload call ceiling.
        let fallback: Arc<[u8]> = vec![255; 4].into();
        let thumbnails: Vec<Arc<[u8]>> = (0..66).map(|_| vec![128; 4].into()).collect();
        gfx.draw(
            |f| {
                assert!(f.bitmap([0.0, 0.0, 1.0, 1.0], 1, 1, 4, &fallback, 0.0));
                for (n, pixels) in thumbnails.iter().enumerate() {
                    let uploaded = f.bitmap([10.0, 10.0, 30.0, 30.0], 1, 1, 4, pixels, 1.0);
                    assert_eq!(uploaded, n < (UPLOADS_PER_FRAME_MAX - 1) as usize);
                    if !uploaded {
                        assert!(f.bitmap([10.0, 10.0, 30.0, 30.0], 1, 1, 4, &fallback, 1.0));
                    }
                }
            },
            false,
        )
        .unwrap();
        assert!(gfx.upload_deferred());
        assert!(gfx.bitmap_cached(&thumbnails[0]));
        gfx.release_bitmap(&thumbnails[0]);
        assert!(!gfx.bitmap_cached(&thumbnails[0]));
        assert!(draw(&mut gfx, false).is_ok());
        gfx.resize(400, 300).unwrap();
        assert!(draw(&mut gfx, false).is_ok());
        let failure = draw(&mut gfx, true).expect_err("injected Present must fail");
        assert_eq!(failure.source, "present");
        assert_eq!(failure.error.code(), DXGI_ERROR_DEVICE_REMOVED);
        gfx.recover(monitor).unwrap();
        assert!(draw(&mut gfx, false).is_ok());
        // An external back-buffer owner prevents a second flip chain. Verify the
        // bounded failure leaves software drawable, then succeeds once released.
        let held_swap = gfx.resources.swap.clone();
        assert!(gfx.recover(monitor).is_err());
        assert!(!gfx.is_gpu());
        assert!(draw(&mut gfx, false).is_ok());
        drop(held_swap);
        gfx.recover(monitor).unwrap();
        assert!(draw(&mut gfx, false).is_ok());
        gfx.shutdown();
    }
    fn assert_local_transforms_restore_the_context(f: &Frame<'_>) {
        use windows::Foundation::Numerics::Matrix3x2;
        let read = || {
            let mut m = Matrix3x2::default();
            // SAFETY: test reads its live UI-thread frame only.
            unsafe {
                f.dc.GetTransform(&mut m);
            }
            [m.M11, m.M12, m.M21, m.M22, m.M31, m.M32]
        };
        let previous = read();
        f.with_transform([0., 0.5, -0.5, 0., 80., 40.], |f| {
            let outer = read();
            assert_ne!(outer, previous);
            f.with_transform([1., 0., 0., 1., 10., 20.], |_| assert_ne!(read(), outer));
            assert_eq!(read(), outer);
        });
        assert_eq!(read(), previous);
    }
    fn assert_paint_helpers_restore_opacity(f: &Frame<'_>) {
        let paint = Paint {
            rgb: 0x1769D2,
            opacity: 0.25,
        };
        let check = || {
            // SAFETY: this test borrows the same live UI-thread brush as the frame.
            assert_eq!(
                unsafe { f.brush.GetOpacity() },
                1.,
                "alpha helper leaked state into the next draw (including redaction ink)"
            );
        };
        f.fill_alpha([2., 2., 16., 16.], paint.rgb, paint.opacity);
        check();
        f.outline_alpha([2., 2., 16., 16.], paint.rgb, 2., paint.opacity);
        check();
        f.line_alpha([2., 2.], [16., 16.], paint.rgb, 2., paint.opacity);
        check();
        f.fill_h_gradient(
            [20., 2., 36., 16.],
            Paint {
                rgb: paint.rgb,
                opacity: 0.,
            },
            paint,
        );
        check();
        f.rounded_fill([2., 2., 16., 16.], 3., paint);
        check();
        f.rounded_outline([2., 2., 16., 16.], 3., 2., paint);
        check();
        f.spinner([48., 12.], 0., paint);
        check();
        f.placeholder([64., 2.], paint);
        check();
    }
    // Exercise capture and reuse against a direct draw on a real WARP device.
    fn assert_cached_panel_pixels(gfx: &mut Gfx) {
        let layout = TextEngine::new()
            .unwrap()
            .layout(
                &"Favorites".encode_utf16().collect::<Vec<_>>(),
                100.,
                20.,
                TextStyle::Name,
                false,
            )
            .unwrap();
        let size = D2D_SIZE_U {
            width: 128,
            height: 48,
        };
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        // SAFETY: the staging bitmap and mapped rows stay on this test's device/thread.
        let readback = unsafe {
            gfx.resources
                .dc
                .as_ref()
                .unwrap()
                .CreateBitmap(size, None, 0, &props)
                .unwrap()
        };
        for dpi in [96, 144, 192] {
            gfx.set_dpi(dpi);
            let mut panel = OpaquePanel::default();
            let mut direct = Vec::new();
            for pass in 0..3 {
                gfx.draw(
                    |frame| {
                        let draw = || {
                            assert_ne!(pass, 2, "a cache hit replayed the panel");
                            frame.fill([0., 0., 128., 48.], 0xeff0f1);
                            frame.rounded_fill_alpha([7., 8., 17., 18.], 5., 0x339922, 0.35);
                            frame.text_layout(&layout, [20., 3., 100., 24.], 0x242428, 1.);
                        };
                        if pass == 0 {
                            draw()
                        } else {
                            frame.opaque_panel(&mut panel, [128, 48], draw)
                        }
                        // SAFETY: copy exactly the staging bitmap extent before flip-discard Present.
                        unsafe {
                            readback
                                .CopyFromRenderTarget(
                                    None,
                                    frame.dc,
                                    Some(&D2D_RECT_U {
                                        left: 0,
                                        top: 0,
                                        right: size.width,
                                        bottom: size.height,
                                    }),
                                )
                                .unwrap();
                        }
                    },
                    false,
                )
                .unwrap();
                let mut pixels = Vec::new();
                // SAFETY: only access the mapped width on each row, before Unmap.
                unsafe {
                    let mapped = readback.Map(D2D1_MAP_OPTIONS_READ).unwrap();
                    for y in 0..size.height {
                        pixels.extend_from_slice(std::slice::from_raw_parts(
                            mapped.bits.add((y * mapped.pitch) as usize),
                            size.width as usize * 4,
                        ));
                    }
                    readback.Unmap().unwrap();
                }
                if pass == 0 {
                    assert!(pixels
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|p| p[..3] == [0xf1, 0xf0, 0xef]));
                    assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[0] < 180));
                    direct = pixels;
                } else {
                    assert!(
                        pixels == direct,
                        "panel raster differs at {dpi} DPI, pass {pass}"
                    );
                }
            }
        }
        gfx.set_dpi(96);
    }
    #[test]
    fn alt_enter_never_toggles_dxgi_fullscreen() {
        // SAFETY: built-in STATIC class, owned window; messages are posted to it
        // only (no real input), the test drops graphics before the window.
        let window = TestWindow(unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("Oriel Alt+Enter test"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                320,
                200,
                HWND::default(),
                HMENU::default(),
                HINSTANCE::default(),
                None,
            )
            .unwrap()
        });
        // SAFETY: test-owned HWND and graphics on this thread.
        let mut gfx = unsafe { Gfx::new_soft(window.0, 96, |_| {}).unwrap() };
        // SAFETY: visible like the real window (DXGI ignores hidden ones), but
        // never activated; monitor lookup for our live HWND.
        let monitor = unsafe {
            let _ = ShowWindow(window.0, SW_SHOWNOACTIVATE);
            MonitorFromWindow(window.0, MONITOR_DEFAULTTONEAREST)
        };
        gfx.upgrade(create_device(monitor, true).unwrap()).unwrap();
        let mut before = RECT::default();
        // SAFETY: posted key messages to our own window, then a bounded pump on
        // this thread (DXGI reacts while messages are retrieved).
        unsafe {
            GetWindowRect(window.0, &mut before).unwrap();
            let _ = PostMessageW(window.0, WM_SYSKEYDOWN, WPARAM(0x0D), LPARAM(0x201C_0001));
            let _ = PostMessageW(
                window.0,
                WM_SYSKEYUP,
                WPARAM(0x0D),
                LPARAM(0xE01C_0001u32 as isize),
            );
            let start = std::time::Instant::now();
            let mut msg = MSG::default();
            while start.elapsed() < std::time::Duration::from_millis(400) {
                while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        let swap = gfx.resources.swap.clone().unwrap();
        let mut fullscreen = windows::Win32::Foundation::BOOL(0);
        // SAFETY: live swap chain; output target not requested.
        unsafe {
            swap.GetFullscreenState(Some(&mut fullscreen), None)
                .unwrap()
        };
        let mut after = RECT::default();
        // SAFETY: our live window.
        unsafe { GetWindowRect(window.0, &mut after).unwrap() };
        gfx.shutdown();
        assert!(!fullscreen.as_bool(), "DXGI took Alt+Enter");
        assert_eq!(
            (after.right - after.left, after.bottom - after.top),
            (before.right - before.left, before.bottom - before.top)
        );
    }
    #[test]
    fn windows_segoe_ui_shapes_placeholder_without_the_system_collection() {
        // SAFETY: independent DirectWrite factory used and dropped on this test thread;
        // UTF-16 text and output metrics live through the synchronous calls.
        unsafe {
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
            let fonts = placeholder_fonts(&write).unwrap();
            assert_eq!(fonts.GetFontFamilyCount(), 1);
            let format = write
                .CreateTextFormat(
                    w!("Segoe UI"),
                    &fonts,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    13.0,
                    w!("zh-CN"),
                )
                .unwrap();
            let text = placeholder_glyphs(&format).unwrap();
            assert_eq!(text.glyphs.len(), "OrielFolder Dev".len());
            assert!(text.glyphs.iter().all(|g| *g != 0));
            let width: f32 = text.advances.iter().sum();
            assert!(width > 0.0 && width < 200.0 && text.baseline > 0.0);
        }
    }
    #[cfg(not(feature = "release"))]
    #[test]
    fn exit_d3d_policy_parses_all_modes_and_defaults_to_background() {
        assert_eq!(ExitD3dPolicy::parse(None), ExitD3dPolicy::Background);
        assert_eq!(ExitD3dPolicy::parse(Some("")), ExitD3dPolicy::Background);
        assert_eq!(
            ExitD3dPolicy::parse(Some("background")),
            ExitD3dPolicy::Background
        );
        assert_eq!(
            ExitD3dPolicy::parse(Some(" BACKGROUND ")),
            ExitD3dPolicy::Background
        );
        assert_eq!(
            ExitD3dPolicy::parse(Some("other")),
            ExitD3dPolicy::Background
        );
        assert_eq!(ExitD3dPolicy::parse(Some("forget")), ExitD3dPolicy::Forget);
        assert_eq!(
            ExitD3dPolicy::parse(Some(" FORGET ")),
            ExitD3dPolicy::Forget
        );
        assert_eq!(
            ExitD3dPolicy::parse(Some("release")),
            ExitD3dPolicy::Release
        );
        assert_eq!(
            ExitD3dPolicy::parse(Some(" RELEASE ")),
            ExitD3dPolicy::Release
        );
        let waited = wait_exit_releases(std::time::Duration::from_millis(50));
        assert!(!waited.timed_out);
        assert_eq!(waited.remaining, 0);
    }
}
