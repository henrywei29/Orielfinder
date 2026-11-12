//! Per-STA native objects; no interface leaves the worker that created it.
use super::{logic, ThumbBitmap, ThumbSize};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::core::{w, Error, Interface, Result, PCWSTR, PROPVARIANT};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, GENERIC_READ, SIZE};
use windows::Win32::Graphics::Gdi::{DeleteObject, HBITMAP, HGDIOBJ, HPALETTE};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, IBindCtx, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_INCACHEONLY, SIIGBF_THUMBNAILONLY,
};

pub(super) struct Native {
    wic: IWICImagingFactory,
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
        Ok(Self { wic })
    }
    pub fn prewarm(&self) {
        if let Ok(exe) = std::env::current_exe() {
            let _ = self.shell(&exe, ThumbSize::for_pixels(96), true); // Expected cache miss, bootstrap only.
        }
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
        if !(1..=1024).contains(&width) || !(1..=1024).contains(&height) {
            return Err(Error::from_hresult(E_FAIL));
        }
        let stride = width * 4;
        let mut pixels = vec![0; (stride * height) as usize];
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
        // SAFETY: nul-terminated path lives throughout synchronous Shell parsing on this STA.
        let factory: IShellItemImageFactory =
            unsafe { SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None::<&IBindCtx>)? };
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
    fn scale(&self, source: &IWICBitmapSource, w: u32, h: u32) -> Result<IWICBitmapSource> {
        // SAFETY: factory and source in current STA; scaler receives positive bounded targets.
        let scaler = unsafe { self.wic.CreateBitmapScaler()? };
        // SAFETY: source retained by scaler, Fant only downscales in all callers.
        unsafe {
            scaler.Initialize(source, w, h, WICBitmapInterpolationModeFant)?;
        }
        scaler.cast()
    }
    pub fn decode(&self, path: &Path, size: ThumbSize) -> Result<ThumbBitmap> {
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
        self.decode_frame(&decoder, size, true)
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
            self.decode_frame(&decoder, size, false)
        }
    }
    fn decode_frame(
        &self,
        decoder: &IWICBitmapDecoder,
        size: ThumbSize,
        apply_exif: bool,
    ) -> Result<ThumbBitmap> {
        // SAFETY: frame zero intentionally freezes GIFs; decoder stays live.
        let frame = unsafe { decoder.GetFrame(0)? };
        let (mut w, mut h) = (0, 0);
        // SAFETY: live frame and initialized outputs.
        unsafe {
            frame.GetSize(&mut w, &mut h)?;
        }
        let orient = if apply_exif { exif(&frame) } else { 1 };
        // Fit the oriented dimensions first, then map back to stored coordinates.
        let (_, _, sw, sh) =
            logic::fit(w, h, size.pixels(), orient).ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let mut source: IWICBitmapSource = frame.cast()?;
        if let Ok(transform) = frame.cast::<IWICBitmapSourceTransform>() {
            // Unsupported/failed DCT optimization still allows normal WIC decoding.
            if let Ok(Some(reduced)) = self.reduce(&transform, w, h, sw, sh) {
                source = reduced;
            }
        }
        let (mut cw, mut ch) = (0, 0);
        // SAFETY: live source and initialized outputs.
        unsafe {
            source.GetSize(&mut cw, &mut ch)?;
        }
        if (cw, ch) != (sw, sh) {
            source = self.scale(&source, sw, sh)?;
        }
        let bits = logic::orientation(orient);
        if bits != 0 {
            // SAFETY: per-STA factory, live scaled source and known WIC transform bits.
            let rotator = unsafe { self.wic.CreateBitmapFlipRotator()? };
            // SAFETY: rotator retains the source, all interfaces drop on the same STA.
            unsafe {
                rotator.Initialize(&source, WICBitmapTransformOptions(bits as i32))?;
            }
            source = rotator.cast()?;
        }
        self.pbgra(&source)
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
