//! Per-STA native objects; no interface leaves the worker that created it.
use super::{heif, hevc, logic, Stages, ThumbBitmap, ThumbSize};
use std::cell::RefCell;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Instant;
use windows::core::{w, Error, Interface, Result, PCWSTR, PROPVARIANT};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, GENERIC_READ, SIZE};
use windows::Win32::Graphics::Gdi::{DeleteObject, HBITMAP, HGDIOBJ, HPALETTE};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, IBindCtx, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};
use windows::Win32::UI::Shell::{
    IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SHCreateItemFromRelativeName,
    SIIGBF_INCACHEONLY, SIIGBF_THUMBNAILONLY,
};

pub(crate) struct Native {
    wic: IWICImagingFactory,
    /// Last parent folder item (nul-free UTF-16 path): items of one folder are parsed relative
    /// to it instead of from the desktop each time (M3.3b profile: the full parse was ~85 % of a
    /// Windows-cache lookup).
    parent: std::cell::RefCell<Option<(Vec<u16>, IShellItem)>>,
    hevc: RefCell<Option<hevc::Decoder>>,
    /// Largest side `pbgra` copies: 1024 for thumbnails, `PREVIEW_SIDE` for the preview panel.
    limit: u32,
}
/// Longest side of a preview-panel decode (the pixel cap bounds the memory).
pub(crate) const PREVIEW_SIDE: u32 = 16_384;
/// Largest BGRA buffer a HEIF image is assembled in. For the preview it holds a 24 MP photo at
/// full size; larger ones are halved while they are assembled.
const THUMB_CANVAS: u32 = 64 * 1024 * 1024;
const PREVIEW_CANVAS: u32 = 100 * 1024 * 1024;
/// Preview-panel decode: premultiplied BGRA plus the oriented original size.
pub(crate) struct PreviewDecode {
    pub bitmap: ThumbBitmap,
    pub original: [u32; 2],
    pub orientation: u16,
}
struct Bitmap(HBITMAP);
impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: GetImage transfers a unique HBITMAP, never shared or selected into a DC.
        let _ = unsafe { DeleteObject(HGDIOBJ(self.0 .0)) }; // No recovery during resource release.
    }
}
fn wide(path: &Path) -> Result<Vec<u16>> {
    let mut value: Vec<_> = path.as_os_str().encode_wide().collect();
    if value.is_empty() || value.contains(&0) {
        return Err(Error::from_hresult(E_INVALIDARG));
    }
    value.push(0);
    Ok(value)
}
impl Native {
    pub fn new() -> Result<Self> {
        // SAFETY: caller initialized this worker's STA. Factory lives/drops in this STA.
        let wic = unsafe {
            CoCreateInstance(
                &CLSID_WICImagingFactory,
                None::<&windows::core::IUnknown>,
                CLSCTX_INPROC_SERVER,
            )?
        };
        // SAFETY: pseudo-handle for this worker; no handle is retained or closed.
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) }; // Best-effort priority hint.
        Ok(Self {
            wic,
            parent: std::cell::RefCell::new(None),
            hevc: RefCell::new(None),
            limit: 1024,
        })
    }
    /// For the preview worker: same decoders, larger copy limit, thread priority unchanged.
    pub(crate) fn preview() -> Result<Self> {
        // SAFETY: caller initialized this worker's STA. Factory lives/drops in this STA.
        let wic = unsafe {
            CoCreateInstance(
                &CLSID_WICImagingFactory,
                None::<&windows::core::IUnknown>,
                CLSCTX_INPROC_SERVER,
            )?
        };
        Ok(Self {
            wic,
            parent: std::cell::RefCell::new(None),
            hevc: RefCell::new(None),
            limit: PREVIEW_SIDE,
        })
    }
    /// Frame 0 with EXIF orientation applied, fitted inside `bound` (displayed pixels) and
    /// `max_pixels`, never upscaled. JPEG uses the DCT reduction like thumbnails.
    pub(crate) fn decode_preview(
        &self,
        path: &Path,
        bound: [u32; 2],
        max_pixels: u64,
    ) -> Result<PreviewDecode> {
        let ext = path.extension().and_then(|ext| ext.to_str());
        if !ext.is_some_and(logic::is_heif) {
            return self.wic_preview(path, bound, max_pixels);
        }
        // Containers and crops the own reader does not support are WIC's; without the system's
        // HEIF codec the own reader still works.
        if let Ok(Some(decoded)) = self.heif_preview(path, bound, max_pixels, false) {
            return Ok(decoded);
        }
        self.wic_preview(path, bound, max_pixels).or_else(|error| {
            let own = self.heif_preview(path, bound, max_pixels, true);
            own.ok().flatten().ok_or(error)
        })
    }
    fn wic_preview(&self, path: &Path, bound: [u32; 2], max_pixels: u64) -> Result<PreviewDecode> {
        let path = wide(path)?;
        // SAFETY: live nul-terminated path, current STA; decoder owned locally.
        let decoder = unsafe {
            self.wic.CreateDecoderFromFilename(
                PCWSTR(path.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )?
        };
        // SAFETY: frame zero intentionally freezes GIFs; decoder stays live.
        let frame = unsafe { decoder.GetFrame(0)? };
        let (mut w, mut h) = (0, 0);
        // SAFETY: live frame and initialized outputs.
        unsafe {
            frame.GetSize(&mut w, &mut h)?;
        }
        let orient = exif(&frame);
        let (_, _, sw, sh) = logic::preview_fit(w, h, bound, max_pixels, orient)
            .ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let mut source: IWICBitmapSource = frame.cast()?;
        if let Ok(transform) = frame.cast::<IWICBitmapSourceTransform>() {
            // Unsupported/failed DCT optimization still allows normal WIC decoding.
            if let Ok(Some(reduced)) = self.reduce(&transform, w, h, sw, sh) {
                source = reduced;
            }
        }
        let bitmap = self.finish_frame(
            source,
            sw,
            sh,
            logic::orientation(orient),
            &mut Stages::default(),
        )?;
        let original = if (5..=8).contains(&orient) {
            [h, w]
        } else {
            [w, h]
        };
        Ok(PreviewDecode {
            bitmap,
            original,
            orientation: orient,
        })
    }
    pub fn prewarm(&self) {
        if let Ok(exe) = std::env::current_exe() {
            let _ = self.shell(&exe, ThumbSize::for_pixels(96), true); // Expected cache miss, bootstrap only.
        }
    }
    pub fn release_decoder(&self) {
        self.hevc.borrow_mut().take();
    }
    pub fn has_decoder(&self) -> bool {
        self.hevc.borrow().is_some()
    }
    fn pbgra(&self, source: &IWICBitmapSource) -> Result<ThumbBitmap> {
        // SAFETY: factory/source belong to this STA; converter retains its own source reference.
        let converter = unsafe { self.wic.CreateFormatConverter()? };
        // SAFETY: standard format, no palette, live COM references on initialized STA.
        unsafe {
            converter.Initialize(
                source,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None::<&IWICPalette>,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )?;
        }
        let (mut width, mut height) = (0, 0);
        // SAFETY: valid converter and live initialized output pointers.
        unsafe {
            converter.GetSize(&mut width, &mut height)?;
        }
        if !(1..=self.limit).contains(&width) || !(1..=self.limit).contains(&height) {
            return Err(Error::from_hresult(E_FAIL));
        }
        let stride = width * 4;
        let mut pixels = vec![0; stride as usize * height as usize];
        // SAFETY: bounded exact stride*height allocation; null rect means the whole image.
        unsafe {
            converter.CopyPixels(std::ptr::null(), stride, &mut pixels)?;
        }
        if pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel[3] = 255;
            }
        }
        Ok(ThumbBitmap {
            width,
            height,
            stride,
            pixels: pixels.into(),
        })
    }
    pub fn shell(&self, path: &Path, size: ThumbSize, cached: bool) -> Result<ThumbBitmap> {
        self.shell_timed(path, size, cached, &mut Default::default())
    }
    /// `shell` that also reports the time spent parsing the path into a Shell item.
    pub fn shell_timed(
        &self,
        path: &Path,
        size: ThumbSize,
        cached: bool,
        parse: &mut std::time::Duration,
    ) -> Result<ThumbBitmap> {
        let t = Instant::now();
        // Shell parsing rejects `/` separators (WIC accepts them); normalize for the Shell only.
        let path: Vec<u16> = wide(path)?
            .into_iter()
            .map(|c| {
                if c == u16::from(b'/') {
                    u16::from(b'\\')
                } else {
                    c
                }
            })
            .collect();
        let factory = self.shell_item(&path)?;
        *parse = t.elapsed();
        let flags = if cached {
            SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY
        } else {
            SIIGBF_THUMBNAILONLY
        };
        // SAFETY: live image factory; size <=512; owned HBITMAP immediately guarded.
        let bitmap = Bitmap(unsafe {
            factory.GetImage(
                SIZE {
                    cx: size.pixels() as i32,
                    cy: size.pixels() as i32,
                },
                flags,
            )?
        });
        // SAFETY: bitmap remains live through WIC conversion; WIC remains on this STA.
        let source = unsafe {
            self.wic.CreateBitmapFromHBITMAP(
                bitmap.0,
                HPALETTE::default(),
                WICBitmapUsePremultipliedAlpha,
            )?
        };
        let mut source: IWICBitmapSource = source.cast()?;
        let (mut w, mut h) = (0, 0);
        // SAFETY: valid source and output pointers, thread confined.
        unsafe {
            source.GetSize(&mut w, &mut h)?;
        }
        let (tw, th, _, _) =
            logic::fit(w, h, size.pixels(), 1).ok_or_else(|| Error::from_hresult(E_FAIL))?;
        if tw != w || th != h {
            source = self.scale(&source, tw, th)?;
        }
        self.pbgra(&source)
    }
    /// `path`: nul-terminated, `\` separators. Child of the cached parent → relative parse;
    /// otherwise (or if that fails) a full parse, and the parent is cached for the next item.
    fn shell_item(&self, path: &[u16]) -> Result<IShellItemImageFactory> {
        let full = || {
            // SAFETY: nul-terminated path lives throughout synchronous Shell parsing on this STA.
            unsafe {
                SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(
                    PCWSTR(path.as_ptr()),
                    None::<&IBindCtx>,
                )
            }
        };
        let Some((dir, name)) = split_parent(path) else {
            return full();
        };
        let mut cached = self.parent.borrow_mut();
        if cached.as_ref().is_none_or(|(d, _)| d.as_slice() != dir) {
            let mut dir_z = dir.to_vec();
            dir_z.push(0);
            // SAFETY: nul-terminated copy lives throughout synchronous parsing on this STA.
            let parsed = unsafe {
                SHCreateItemFromParsingName::<_, _, IShellItem>(
                    PCWSTR(dir_z.as_ptr()),
                    None::<&IBindCtx>,
                )
            };
            *cached = parsed.ok().map(|item| (dir.to_vec(), item));
        }
        let Some((_, parent)) = cached.as_ref() else {
            return full();
        };
        // SAFETY: `name` is the nul-terminated tail of `path`, alive for this synchronous call;
        // the parent item belongs to this STA.
        unsafe { SHCreateItemFromRelativeName(parent, PCWSTR(name.as_ptr()), None::<&IBindCtx>) }
            .or_else(|_| full())
    }
    fn scale(&self, source: &IWICBitmapSource, w: u32, h: u32) -> Result<IWICBitmapSource> {
        // SAFETY: factory and source in current STA; scaler receives positive bounded targets.
        let scaler = unsafe { self.wic.CreateBitmapScaler()? };
        // SAFETY: source retained by scaler, Fant only downscales in all callers.
        unsafe {
            scaler.Initialize(source, w, h, WICBitmapInterpolationModeFant)?;
        }
        scaler.cast()
    }
    pub fn decode(&self, path: &Path, size: ThumbSize, st: &mut Stages) -> Result<ThumbBitmap> {
        let t = Instant::now();
        let path = wide(path)?;
        // SAFETY: live nul-terminated path, current STA; decoder owned locally.
        let decoder = unsafe {
            self.wic.CreateDecoderFromFilename(
                PCWSTR(path.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )?
        };
        st.open = t.elapsed();
        self.decode_frame(&decoder, size, true, st)
    }
    /// HEIF's normative irot/imir properties define orientation; EXIF is intentionally ignored.
    /// Unsupported containers, crops, codecs or bounded-buffer failures fall back at the caller.
    pub fn decode_heif(
        &self,
        path: &Path,
        size: ThumbSize,
        st: &mut Stages,
    ) -> Result<ThumbBitmap> {
        self.decode_heif_or_defer(path, size, st, || false)?
            .ok_or_else(|| Error::from_hresult(E_FAIL))
    }
    /// `decode_heif`, except that `defer` is asked before a full primary-image decode (no usable
    /// embedded thumbnail): true returns `Ok(None)` with only the file's structure read.
    pub fn decode_heif_or_defer(
        &self,
        path: &Path,
        size: ThumbSize,
        st: &mut Stages,
        defer: impl FnOnce() -> bool,
    ) -> Result<Option<ThumbBitmap>> {
        let fit = |w, h| logic::fit(w, h, size.pixels(), 1).map(|f| (f.0, f.1));
        Ok(self
            .heif_image(path, fit, THUMB_CANVAS, st, defer)?
            .map(|(bitmap, _)| bitmap))
    }
    /// `decode_preview` for HEIF through the own reader. `Ok(None)` leaves the photo to WIC: its
    /// reduced decode is faster for a full image shown at less than half size, but near full
    /// size its scaler takes about 10 s for a 48 MP photo. `always` never leaves it to WIC.
    fn heif_preview(
        &self,
        path: &Path,
        bound: [u32; 2],
        max_pixels: u64,
        always: bool,
    ) -> Result<Option<PreviewDecode>> {
        let near_full = std::cell::Cell::new(always);
        let fit = |w: u32, h| {
            let (tw, th, _, _) = logic::preview_fit(w, h, bound, max_pixels, 1)?;
            near_full.set(always || tw > w / 2);
            Some((tw, th))
        };
        let leave = || !near_full.get();
        let decoded = self.heif_image(path, fit, PREVIEW_CANVAS, &mut Stages::default(), leave);
        self.release_decoder(); // Previews are single photos; nothing is kept between them.
        Ok(decoded?.map(|(bitmap, original)| PreviewDecode {
            bitmap,
            original,
            orientation: 1, // irot / imir are applied; like WIC, EXIF does not count here.
        }))
    }
    /// `fit` maps the displayed size to the target. Returns the displayed size of the original.
    fn heif_image(
        &self,
        path: &Path,
        fit: impl FnOnce(u32, u32) -> Option<(u32, u32)>,
        max_canvas: u32,
        st: &mut Stages,
        defer: impl FnOnce() -> bool,
    ) -> Result<Option<(ThumbBitmap, [u32; 2])>> {
        if hevc::no_decoder() {
            return Err(hevc::no_decoder_error());
        }
        let fail = || Error::from_hresult(E_FAIL);
        let t = Instant::now();
        let mut file = std::io::BufReader::new(std::fs::File::open(path).map_err(|_| fail())?);
        let info = heif::read_info(&mut file).ok_or_else(fail)?;
        let (tw, th) = fit(info.primary.0, info.primary.1).ok_or_else(fail)?;
        let thumbs: Vec<_> = info
            .thumbs
            .iter()
            .map(|t| {
                let (w, h) = t.shown();
                (w, h, t.cropped)
            })
            .collect();
        let primary = info.image.as_ref().map(|image| match image {
            heif::Image::Coded(item) => item.cropped,
            heif::Image::Grid(grid) => grid.cropped,
        });
        let (tiles, cols, w, h, bits, yuv, kind) =
            match logic::heif_choice(info.primary, &thumbs, primary, (tw, th)) {
                logic::HeifChoice::Thumb(i) => {
                    let t = &info.thumbs[i];
                    (
                        std::slice::from_ref(t),
                        1,
                        t.width,
                        t.height,
                        t.transform,
                        t.yuv,
                        "heif-thumb",
                    )
                }
                logic::HeifChoice::Primary if defer() => return Ok(None),
                logic::HeifChoice::Primary => match info.image.as_ref().ok_or_else(fail)? {
                    heif::Image::Coded(t) => (
                        std::slice::from_ref(t),
                        1,
                        t.width,
                        t.height,
                        t.transform,
                        t.yuv,
                        "heif-coded",
                    ),
                    heif::Image::Grid(g) => (
                        g.tiles.as_slice(),
                        g.cols,
                        g.width,
                        g.height,
                        g.transform,
                        g.yuv,
                        "heif-grid",
                    ),
                },
                logic::HeifChoice::None => return Err(fail()),
            };
        let tile = tiles.first().ok_or_else(fail)?;
        let (tile_w, tile_h) = (tile.width, tile.height);
        let (sw, sh) = if bits & 1 != 0 { (th, tw) } else { (tw, th) };
        if [w, h, tile_w, tile_h, cols, sw, sh].contains(&0) {
            return Err(fail());
        }
        let k = logic::reduce_factor(w, h, tile_w, tile_h, sw, sh);
        let k = logic::canvas_factor(k, (w, h), (tile_w, tile_h), max_canvas);
        let (cw, ch) = hevc::reduced(w, h, k);
        let (sw, sh) = (sw.min(cw), sh.min(ch));
        let stride = cw.checked_mul(4).ok_or_else(fail)?;
        let bytes = stride
            .checked_mul(ch)
            .filter(|&n| n <= max_canvas && n > 0)
            .ok_or_else(fail)?;
        st.open = t.elapsed();
        let t = Instant::now();
        let mut canvas = vec![0; bytes as usize];
        let mut slot = self.hevc.try_borrow_mut().map_err(|_| fail())?;
        if slot.is_none() {
            *slot = Some(hevc::Decoder::new()?);
        }
        slot.as_mut().ok_or_else(fail)?.decode_all(
            tiles.len(),
            tile_w,
            tile_h,
            |i| heif::read_item(&mut file, tiles.get(i).ok_or_else(fail)?).ok_or_else(fail),
            |i, frame| {
                if i >= tiles.len() {
                    return Err(fail());
                }
                let (col, row) = (i as u32 % cols, i as u32 / cols);
                let (x, y) = (
                    col.checked_mul(tile_w).ok_or_else(fail)?,
                    row.checked_mul(tile_h).ok_or_else(fail)?,
                );
                let (aw, ah) = (
                    tile_w.min(w.saturating_sub(x)),
                    tile_h.min(h.saturating_sub(y)),
                );
                if aw > 0 && ah > 0 {
                    hevc::blit(&frame, yuv, aw, ah, k, &mut canvas, cw, (x / k, y / k))
                        .ok_or_else(fail)?;
                }
                Ok(())
            },
        )?;
        st.reduce = t.elapsed();
        st.path = kind;
        (st.width, st.height) = info.primary;
        let t = Instant::now();
        // SAFETY: positive dimensions and exact stride*height allocation bounded by `max_canvas`;
        // WIC copies the BGRA memory, and the bitmap remains in this STA.
        let source = unsafe {
            self.wic.CreateBitmapFromMemory(
                cw,
                ch,
                &GUID_WICPixelFormat32bppBGRA,
                stride,
                &canvas,
            )?
        };
        let result = self.finish_frame(source.cast()?, sw, sh, bits, st);
        st.pixels = t.elapsed();
        let (w, h) = info.primary;
        result.map(|bitmap| Some((bitmap, [w, h])))
    }
    /// Decodes an in-memory image (embedded `.psd` JPEG preview). EXIF is ignored (spec 13).
    pub fn decode_memory(&self, bytes: &[u8], size: ThumbSize) -> Result<ThumbBitmap> {
        // SAFETY: per-STA factory; the stream only borrows `bytes`, which outlive the decoder:
        // the decoder, frame and every derived source are dropped before this function returns
        // because `pbgra` copies the pixels into an owned buffer.
        unsafe {
            let stream = self.wic.CreateStream()?;
            stream.InitializeFromMemory(bytes)?;
            let decoder = self.wic.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            )?;
            self.decode_frame(&decoder, size, false, &mut Stages::default())
        }
    }
    fn decode_frame(
        &self,
        decoder: &IWICBitmapDecoder,
        size: ThumbSize,
        apply_exif: bool,
        st: &mut Stages,
    ) -> Result<ThumbBitmap> {
        let t = Instant::now();
        // SAFETY: frame zero intentionally freezes GIFs; decoder stays live.
        let frame = unsafe { decoder.GetFrame(0)? };
        let (mut w, mut h) = (0, 0);
        // SAFETY: live frame and initialized outputs.
        unsafe {
            frame.GetSize(&mut w, &mut h)?;
        }
        let orient = if apply_exif { exif(&frame) } else { 1 };
        (st.width, st.height) = (w, h);
        st.open += t.elapsed();
        // Fit the oriented dimensions first, then map back to stored coordinates.
        let (_, _, sw, sh) =
            logic::fit(w, h, size.pixels(), orient).ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let t = Instant::now();
        if let Some(thumb) = embedded(&frame, w, h, sw, sh) {
            st.path = "thumbnail";
            st.reduce = t.elapsed();
            match self.finish_frame(thumb, sw, sh, logic::orientation(orient), st) {
                Ok(bitmap) => return Ok(bitmap),
                // A damaged embedded thumbnail must not lose the image: decode the frame.
                Err(_) => st.reduce = Default::default(),
            }
        }
        let mut source: IWICBitmapSource = frame.cast()?;
        st.path = "full";
        let t = Instant::now();
        if let Ok(transform) = frame.cast::<IWICBitmapSourceTransform>() {
            // Unsupported/failed DCT optimization still allows normal WIC decoding.
            if let Ok(Some(reduced)) = self.reduce(&transform, w, h, sw, sh) {
                source = reduced;
                st.path = "reduce";
            }
        }
        st.reduce += t.elapsed();
        self.finish_frame(source, sw, sh, logic::orientation(orient), st)
    }
    /// Scale to the stored-coordinate target, apply WIC transform bits, copy as PBGRA.
    fn finish_frame(
        &self,
        mut source: IWICBitmapSource,
        sw: u32,
        sh: u32,
        bits: u32,
        st: &mut Stages,
    ) -> Result<ThumbBitmap> {
        let t = Instant::now();
        let (mut cw, mut ch) = (0, 0);
        // SAFETY: live source and initialized outputs.
        unsafe {
            source.GetSize(&mut cw, &mut ch)?;
        }
        if (cw, ch) != (sw, sh) {
            source = self.scale(&source, sw, sh)?;
        }
        if bits != 0 {
            if self.limit > 1024 {
                // A 90° flip-rotator pulls the source column by column, re-running the
                // scaler / JPEG decode per strip (2.3 s for a panel-size EXIF-6 photo).
                // Preview sizes materialize the scaled pixels once first.
                // SAFETY: per-STA factory; the cached bitmap owns a copy of the pixels.
                source = unsafe {
                    self.wic
                        .CreateBitmapFromSource(&source, WICBitmapCacheOnLoad)?
                }
                .cast()?;
            }
            // SAFETY: per-STA factory, live scaled source and known WIC transform bits.
            let rotator = unsafe { self.wic.CreateBitmapFlipRotator()? };
            // SAFETY: rotator retains the source, all interfaces drop on the same STA.
            unsafe {
                rotator.Initialize(&source, WICBitmapTransformOptions(bits as i32))?;
            }
            source = rotator.cast()?;
        }
        let bitmap = self.pbgra(&source);
        st.pixels = t.elapsed();
        bitmap
    }
    fn reduce(
        &self,
        transform: &IWICBitmapSourceTransform,
        w: u32,
        h: u32,
        sw: u32,
        sh: u32,
    ) -> Result<Option<IWICBitmapSource>> {
        let Some(k) = [8, 4, 2]
            .into_iter()
            .find(|&k| w.div_ceil(k) >= sw && h.div_ceil(k) >= sh)
        else {
            return Ok(None);
        };
        let (mut cw, mut ch) = (w.div_ceil(k), h.div_ceil(k));
        let mut format = GUID_WICPixelFormat24bppBGR;
        // SAFETY: current-STA transform and live initialized output pointers.
        unsafe {
            transform.GetClosestSize(&mut cw, &mut ch)?;
            transform.GetClosestPixelFormat(&mut format)?;
        }
        let bpp = if format == GUID_WICPixelFormat24bppBGR {
            3
        } else if format == GUID_WICPixelFormat32bppBGR || format == GUID_WICPixelFormat32bppBGRA {
            4
        } else if format == GUID_WICPixelFormat8bppGray {
            1
        } else {
            return Ok(None);
        };
        if cw < sw || ch < sh || cw >= w || ch == 0 {
            return Ok(None);
        }
        let Some(stride) = cw
            .checked_mul(bpp)
            .and_then(|s| s.checked_add(3))
            .map(|s| s & !3)
        else {
            return Ok(None);
        };
        // Bound temporary optimization storage; a bogus codec size cannot overflow/allocate GBs.
        let Some(bytes) = stride.checked_mul(ch).filter(|&n| n <= 64 * 1024 * 1024) else {
            return Ok(None);
        };
        let mut pixels = vec![0; bytes as usize];
        // SAFETY: validated dimensions/stride; exactly stride*ch allocated bytes.
        unsafe {
            transform.CopyPixels(
                std::ptr::null(),
                cw,
                ch,
                &format,
                WICBitmapTransformRotate0,
                stride,
                &mut pixels,
            )?;
        }
        // SAFETY: WIC copies the supplied memory into its own bitmap, no buffer escapes.
        let bitmap = unsafe {
            self.wic
                .CreateBitmapFromMemory(cw, ch, &format, stride, &pixels)?
        };
        Ok(Some(bitmap.cast()?))
    }
}
/// Splits a nul-terminated `\` path into (parent without trailing separator, nul-terminated
/// name). Drive roots keep their separator (`C:\`). None when there is no usable parent.
fn split_parent(path: &[u16]) -> Option<(&[u16], &[u16])> {
    let sep = u16::from(b'\\');
    let body = path.strip_suffix(&[0])?;
    let i = body.iter().rposition(|&c| c == sep)?;
    let name = &path[i + 1..];
    if name.len() < 2 || i == 0 {
        return None;
    }
    let dir = if body[i - 1] == u16::from(b':') {
        &body[..=i]
    } else {
        &body[..i]
    };
    Some((dir, name))
}
/// The codec's embedded thumbnail (EXIF IFD1 for JPEG / TIFF) when it can stand in for the
/// image at this size: at least the target size in both axes (never upscaled) and the same
/// aspect ratio as the frame within 1 % (rejects letterboxed / stale-crop thumbnails). It is
/// stored in the same orientation as the frame, so the frame's EXIF orientation applies.
fn embedded(
    frame: &IWICBitmapFrameDecode,
    w: u32,
    h: u32,
    sw: u32,
    sh: u32,
) -> Option<IWICBitmapSource> {
    // SAFETY: current-STA frame; the thumbnail source is local to this STA.
    let thumb = unsafe { frame.GetThumbnail() }.ok()?;
    let (mut tw, mut th) = (0, 0);
    // SAFETY: live source and initialized outputs.
    unsafe { thumb.GetSize(&mut tw, &mut th) }.ok()?;
    logic::embedded_usable(w, h, tw, th, sw, sh).then_some(thumb)
}
fn exif(frame: &IWICBitmapFrameDecode) -> u16 {
    // SAFETY: current-STA frame, returned reader remains local.
    let Ok(reader) = (unsafe { frame.GetMetadataQueryReader() }) else {
        return 1;
    };
    for query in [w!("/app1/ifd/{ushort=274}"), w!("/ifd/{ushort=274}")] {
        let mut value = PROPVARIANT::default();
        // SAFETY: constant query and live PROPVARIANT; windows-core clears its owned value.
        if unsafe { reader.GetMetadataByName(query, &mut value) }.is_ok() {
            if let Ok(value) = u16::try_from(&value) {
                if (1..=8).contains(&value) {
                    return value;
                }
            }
        }
    }
    1
}

#[cfg(test)]
mod tests {
    use super::{split_parent, Native};
    use crate::native::Apartment;
    use crate::thumbs::ThumbSize;
    use std::path::Path;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::System::Com::IBindCtx;
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_INCACHEONLY,
        SIIGBF_THUMBNAILONLY,
    };

    #[test]
    fn absent_hevc_decoder_fails_before_opening_the_file() {
        let _apartment = Apartment::initialize().unwrap();
        let native = Native::new().unwrap();
        let _forced = super::hevc::force_no_decoder_for_tests(true);
        let count = super::hevc::enumeration_count_for_tests();
        let path = oriel_core::test_root::runs("tmp")
            .join(format!("no-such-heif-{}.heic", std::process::id()));
        assert!(!path.exists());
        let error = native
            .decode_heif(&path, ThumbSize::for_pixels(48), &mut Default::default())
            .unwrap_err();
        assert_eq!(error.code(), super::hevc::no_decoder_error().code());
        assert_eq!(super::hevc::enumeration_count_for_tests(), count);
    }

    #[test]
    fn service_heif_route_falls_back_to_wic_when_decoder_is_absent() {
        use super::super::{
            logic::Job, tests::shared, Produced, Stages, ThumbOutcome, ThumbPriority, ThumbRequest,
            ThumbSource,
        };
        let _apartment = Apartment::initialize().unwrap();
        let native = Native::new().unwrap();
        let _forced = super::hevc::force_no_decoder_for_tests(true);
        let Some(dir) = heif_fixture(&native) else {
            return;
        };
        let path = dir.0.join("gradient.heic");
        let size = ThumbSize::for_pixels(48);
        let expected = native.decode(&path, size, &mut Stages::default()).unwrap();
        let request = ThumbRequest {
            key: 1,
            file_size: std::fs::metadata(&path).unwrap().len(),
            path,
            modified: 0,
            attributes: 0,
            priority: ThumbPriority::Visible,
        };
        let job = Job {
            generation: 1,
            size,
            request,
            cache_key: [0; 20],
            no_worker: false,
            deferred: false,
            started: std::time::Instant::now(),
        };
        let mut stages = Stages::default();
        let Produced::Done(_, outcome, source, _) =
            shared().produce(Some(&native), job, &mut stages)
        else {
            panic!("not decoded in process");
        };
        assert_eq!(source, Some(ThumbSource::Wic));
        assert_eq!(outcome, ThumbOutcome::Bitmap(expected));
        assert!(!native.has_decoder());
    }

    #[test]
    fn heif_transform_order_matches_pixels_from_wic() {
        use super::super::{heif, Stages};
        use windows::core::Interface;
        use windows::Win32::Graphics::Imaging::GUID_WICPixelFormat32bppBGRA;
        let _apartment = Apartment::initialize().unwrap();
        let native = Native::new().unwrap();
        let values = vec![1u8, 2, 3, 4, 5, 6];
        let pixels: Vec<_> = values.iter().flat_map(|&v| [v, v, v, 255]).collect();
        // SAFETY: checked 3x2 BGRA source, exact buffer; WIC copies it on this test's STA.
        let source = unsafe {
            native
                .wic
                .CreateBitmapFromMemory(3, 2, &GUID_WICPixelFormat32bppBGRA, 12, &pixels)
                .unwrap()
        };
        for rotation in 0..4 {
            for mirror in [None, Some(0), Some(1)] {
                for first in [false, true] {
                    let (mut data, mut w, mut h) = (values.clone(), 3, 2);
                    let flip = |data: &mut Vec<u8>, w: usize, h: usize| {
                        let previous = data.clone();
                        for y in 0..h {
                            for x in 0..w {
                                data[y * w + x] = match mirror {
                                    Some(0) => previous[y * w + (w - 1 - x)],
                                    Some(1) => previous[(h - 1 - y) * w + x],
                                    _ => previous[y * w + x],
                                };
                            }
                        }
                    };
                    if first {
                        flip(&mut data, w, h);
                    }
                    // HEIF irot rotates anticlockwise, independently of WIC's bit encoding.
                    for _ in 0..rotation {
                        let mut turned = vec![0; data.len()];
                        for y in 0..h {
                            for x in 0..w {
                                turned[(w - 1 - x) * h + y] = data[y * w + x];
                            }
                        }
                        data = turned;
                        (w, h) = (h, w);
                    }
                    if !first {
                        flip(&mut data, w, h);
                    }
                    let got = native
                        .finish_frame(
                            source.cast().unwrap(),
                            3,
                            2,
                            heif::transform(rotation, mirror, first),
                            &mut Stages::default(),
                        )
                        .unwrap();
                    assert_eq!((got.width, got.height), (w as u32, h as u32));
                    assert_eq!(
                        got.pixels
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|p| p[0])
                            .collect::<Vec<_>>(),
                        data,
                        "rotation {rotation} mirror {mirror:?} first {first}"
                    );
                }
            }
        }
    }

    struct HeifFixtureDir(std::path::PathBuf);
    impl Drop for HeifFixtureDir {
        fn drop(&mut self) {
            let parent = oriel_core::test_root::runs("heif-test").canonicalize();
            // Delete only our direct child of the resolved fixture directory.
            if parent
                .as_ref()
                .is_ok_and(|root| self.0.parent() == Some(root.as_path()))
            {
                let _ = std::fs::remove_dir_all(&self.0); // Test cleanup is best effort.
            }
        }
    }

    /// `gradient.heic` (no embedded thumbnail) and `embedded.heic` (the same picture with one).
    fn heif_fixture(native: &Native) -> Option<HeifFixtureDir> {
        let path = oriel_core::test_root::create(&oriel_core::test_root::runs("heif-test"), "heif")
            .canonicalize()
            .unwrap();
        let dir = HeifFixtureDir(path);
        encode_heif(native, &dir.0.join("gradient.heic"), false)?;
        encode_heif(native, &dir.0.join("embedded.heic"), true)?;
        Some(dir)
    }

    fn encode_heif(native: &Native, path: &Path, embedded: bool) -> Option<()> {
        use windows::core::Result;
        use windows::Win32::Graphics::Imaging::*;
        // SAFETY: live factory on this test's STA; encoder is dropped before the apartment.
        let encoder = match unsafe {
            native
                .wic
                .CreateEncoder(&GUID_ContainerFormatHeif, std::ptr::null())
        } {
            Ok(encoder) => encoder,
            Err(error) => {
                eprintln!("SKIP HEIF roundtrip: WIC HEIF encoder unavailable: {error}");
                return None;
            }
        };
        let encode = || -> Result<()> {
            let mut pixels = Vec::new();
            for y in 0..500 {
                for x in 0..700 {
                    let pixel = if x < 170 && y < 110 {
                        [0, 240, 0]
                    } else {
                        [(x * 255 / 699) as u8, (y * 255 / 499) as u8, 100]
                    };
                    pixels.extend(pixel);
                }
            }
            let wide = super::wide(path)?;
            // SAFETY: this test owns the STA factory, source buffer and writable fixture path;
            // WIC copies the source and all encoder objects drop before returning.
            unsafe {
                let stream = native.wic.CreateStream()?;
                stream.InitializeFromFilename(PCWSTR(wide.as_ptr()), 0x4000_0000)?;
                encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
                let mut frame = None;
                encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
                let frame = frame.ok_or_else(|| {
                    windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
                })?;
                frame.Initialize(None)?;
                frame.SetSize(700, 500)?;
                let mut format = GUID_WICPixelFormat24bppBGR;
                frame.SetPixelFormat(&mut format)?;
                let bitmap = native.wic.CreateBitmapFromMemory(
                    700,
                    500,
                    &GUID_WICPixelFormat24bppBGR,
                    2100,
                    &pixels,
                )?;
                if embedded {
                    let small = native.wic.CreateBitmapScaler()?;
                    small.Initialize(&bitmap, 280, 200, WICBitmapInterpolationModeFant)?;
                    // The HEIF encoder reads the thumbnail as 32 bits per pixel, whatever it is.
                    let small = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &small)?;
                    frame.SetThumbnail(&small)?;
                }
                frame.WriteSource(&bitmap, std::ptr::null())?;
                frame.Commit()?;
                encoder.Commit()?;
            }
            Ok(())
        };
        encode().expect("available WIC HEIF encoder must encode the fixture");
        Some(())
    }

    /// Preview of a HEIF photo at every size class: own reader and WIC agree on size and pixels.
    #[test]
    fn heif_preview_matches_wic_when_reduced_near_full_and_from_the_thumbnail() {
        let _apartment = Apartment::initialize().unwrap();
        if let Err(e) = super::hevc::Decoder::new() {
            eprintln!("SKIP HEIF preview: HEVC decoder MFT unavailable: {e}");
            return;
        }
        let native = Native::preview().unwrap();
        let Some(dir) = heif_fixture(&native) else {
            return;
        };
        for (name, bound, size, own) in [
            ("gradient.heic", [4000, 4000], [700, 500], true),
            ("gradient.heic", [560, 4000], [560, 400], true),
            ("gradient.heic", [210, 4000], [210, 150], false),
            ("embedded.heic", [210, 4000], [210, 150], true),
            ("embedded.heic", [350, 4000], [350, 250], false),
        ] {
            let path = dir.0.join(name);
            let first = native
                .heif_preview(&path, bound, 16_000_000, false)
                .unwrap();
            assert_eq!(first.is_some(), own, "{name} {bound:?}");
            let wic = native.wic_preview(&path, bound, 16_000_000).unwrap();
            let always = native.heif_preview(&path, bound, 16_000_000, true).unwrap();
            let shown = native.decode_preview(&path, bound, 16_000_000).unwrap();
            for got in [always.unwrap(), shown] {
                assert_eq!([got.bitmap.width, got.bitmap.height], size);
                assert_eq!((got.original, got.orientation), ([700, 500], 1));
                assert_eq!([wic.bitmap.width, wic.bitmap.height], size);
                let sum: u64 = got
                    .bitmap
                    .pixels
                    .iter()
                    .zip(wic.bitmap.pixels.iter())
                    .map(|(a, b)| u64::from(a.abs_diff(*b)))
                    .sum();
                let mad = sum as f64 / got.bitmap.pixels.len() as f64;
                assert!(mad <= 6.0, "{name} {bound:?}: {mad}");
            }
        }
        assert!(!native.has_decoder(), "nothing is kept between previews");
        // Pixel budget, and a file that is not HEIF at all.
        let small = native
            .decode_preview(&dir.0.join("gradient.heic"), [4000, 4000], 100_000)
            .unwrap();
        assert!(small.bitmap.width * small.bitmap.height <= 100_000);
        let broken = dir.0.join("broken.heic");
        std::fs::write(&broken, b"not a photo").unwrap();
        assert!(native
            .decode_preview(&broken, [400, 400], 16_000_000)
            .is_err());
    }

    /// One STA, one batch: pictures with an embedded thumbnail are delivered before the ones
    /// that need their full image, each exactly once and with the pixels of a direct decode.
    #[test]
    fn service_delivers_embedded_heif_thumbnails_before_full_decodes() {
        use super::super::{
            hevc, ThumbConfig, ThumbOutcome, ThumbPriority, ThumbRequest, ThumbResult, ThumbSource,
            ThumbnailService,
        };
        use std::sync::{mpsc, Arc};
        use std::time::Duration;
        let _apartment = Apartment::initialize().unwrap();
        if let Err(e) = hevc::Decoder::new() {
            eprintln!("SKIP HEIF order: HEVC decoder MFT unavailable: {e}");
            return;
        }
        let native = Native::new().unwrap();
        let Some(dir) = heif_fixture(&native) else {
            return;
        };
        let size = ThumbSize::for_pixels(48);
        let names = [
            "gradient.heic",
            "gradient.heic",
            "embedded.heic",
            "embedded.heic",
        ];
        let direct = ["gradient.heic", "embedded.heic"].map(|name| {
            let mut stages = super::Stages::default();
            let bitmap = native
                .decode_heif(&dir.0.join(name), size, &mut stages)
                .unwrap();
            (bitmap, stages.path)
        });
        assert_ne!(direct[0].1, "heif-thumb");
        assert_eq!(direct[1].1, "heif-thumb");
        let items = names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                // Distinct files: identical cache keys would be answered from memory.
                let path = dir.0.join(format!("{i}.heic"));
                std::fs::copy(dir.0.join(name), &path).unwrap();
                ThumbRequest {
                    key: i as u64,
                    file_size: std::fs::metadata(&path).unwrap().len(),
                    path,
                    modified: 0,
                    attributes: 0,
                    priority: ThumbPriority::Visible,
                }
            })
            .collect();
        let (tx, rx) = mpsc::channel();
        let mut config = ThumbConfig::new(None);
        config.threads = 1;
        let service = ThumbnailService::start(config, tx, Arc::new(|| {})).unwrap();
        service.request_batch(1, size, items);
        let mut order = Vec::new();
        for _ in 0..names.len() {
            let ThumbResult::Thumb {
                key,
                outcome,
                source,
                ..
            } = rx.recv_timeout(Duration::from_secs(30)).unwrap()
            else {
                panic!("worker error");
            };
            assert_eq!(source, Some(ThumbSource::Wic));
            assert_eq!(
                outcome,
                ThumbOutcome::Bitmap(direct[usize::from(key > 1)].0.clone())
            );
            order.push(key);
        }
        assert_eq!(order, [2, 3, 0, 1]);
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        assert!(service.shutdown(Duration::from_secs(5)));
    }

    #[test]
    fn heif_encoder_roundtrip_matches_wic_at_small_and_xl_sizes() {
        use super::super::{hevc, Stages};
        let _apartment = Apartment::initialize().unwrap();
        if let Err(e) = hevc::Decoder::new() {
            eprintln!("SKIP HEIF roundtrip: HEVC decoder MFT unavailable: {e}");
            return;
        }
        let native = Native::new().unwrap();
        assert!(native.hevc.borrow().is_none(), "decoder must be lazy");
        let Some(dir) = heif_fixture(&native) else {
            return;
        };
        let path = dir.0.join("gradient.heic");
        for px in [48, 256] {
            let mut stages = Stages::default();
            let own = native
                .decode_heif(&path, ThumbSize::for_pixels(px), &mut stages)
                .unwrap();
            let wic = native
                .decode(&path, ThumbSize::for_pixels(px), &mut Stages::default())
                .unwrap();
            assert_eq!((own.width, own.height), (wic.width, wic.height));
            let mad = own
                .pixels
                .iter()
                .zip(wic.pixels.iter())
                .map(|(a, b)| u64::from(a.abs_diff(*b)))
                .sum::<u64>() as f64
                / own.pixels.len() as f64;
            eprintln!(
                "HEIF {px}: {}x{} {}, mean abs diff {mad:.3}",
                own.width, own.height, stages.path
            );
            assert!(mad <= 6.0, "{px}: {mad}");
            assert_eq!((stages.width, stages.height), (700, 500));
        }
        assert!(native.hevc.borrow().is_some());
        native.release_decoder();
        assert!(native.hevc.borrow().is_none());
        // A fresh decoder must still work after idle release.
        native
            .decode_heif(&path, ThumbSize::for_pixels(48), &mut Stages::default())
            .unwrap();
    }

    /// A relative parse finds exactly what a full parse finds in the Windows thumbnail cache.
    /// Uses Windows' own sample images (read only; generating their thumbnail fills the Windows
    /// cache as Explorer would). Skipped where the images or the cache are unavailable.
    #[test]
    fn relative_parse_hits_the_windows_cache_like_a_full_parse() {
        let _apartment = Apartment::initialize().unwrap();
        let images = [
            r"C:\Windows\Web\Screen\img100.jpg",
            r"C:\Windows\Web\Screen\img101.jpg",
            r"C:\Windows\Web\Wallpaper\Windows\img0.jpg",
        ];
        let size = ThumbSize::for_pixels(96);
        let warm = Native::new().unwrap();
        let mut checked = 0;
        for image in images.iter().map(Path::new).filter(|p| p.is_file()) {
            if warm.shell(image, size, false).is_err() {
                continue; // no Shell thumbnail at all on this system
            }
            let wide: Vec<u16> = image
                .as_os_str()
                .to_string_lossy()
                .encode_utf16()
                .chain(Some(0))
                .collect();
            // SAFETY: nul-terminated path alive for the call; this test thread is an STA.
            let full: IShellItemImageFactory = unsafe {
                SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>).unwrap()
            };
            let flags = SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY;
            let px = size.pixels() as i32;
            // SAFETY: live factory on this STA; the HBITMAP is only checked, then leaked to
            // the test process (no handle reuse).
            let full_hit = unsafe { full.GetImage(SIZE { cx: px, cy: px }, flags) }.is_ok();
            if !full_hit {
                continue; // thumbnail caching disabled here
            }
            // Fresh native (no cached parent), then a second item of the same folder.
            let fresh = Native::new().unwrap();
            assert!(
                fresh.shell(image, size, true).is_ok(),
                "{}",
                image.display()
            );
            assert!(
                fresh.shell(image, size, true).is_ok(),
                "{}",
                image.display()
            );
            checked += 1;
        }
        eprintln!("windows-cache relative parse: {checked} image(s) checked");
    }

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    fn split(s: &str) -> Option<(String, String)> {
        let path = w(s);
        split_parent(&path).map(|(d, n)| {
            (
                String::from_utf16_lossy(d),
                String::from_utf16_lossy(&n[..n.len() - 1]),
            )
        })
    }
    #[test]
    fn parent_split_keeps_roots_and_rejects_unusable_paths() {
        let pair = |d: &str, n: &str| Some((d.to_string(), n.to_string()));
        assert_eq!(split(r"C:\a\b.jpg"), pair(r"C:\a", "b.jpg"));
        assert_eq!(split(r"C:\b.jpg"), pair(r"C:\", "b.jpg"));
        assert_eq!(split(r"\\srv\share\b.jpg"), pair(r"\\srv\share", "b.jpg"));
        assert_eq!(split(r"\\?\C:\a\b.jpg"), pair(r"\\?\C:\a", "b.jpg"));
        assert_eq!(split(r"C:\a\"), None);
        assert_eq!(split("b.jpg"), None);
        assert_eq!(split(r"\b.jpg"), None);
    }
}
