//! Per-STA native objects; no interface leaves the worker that created it.
use super::{logic, Stages, ThumbBitmap, ThumbSize};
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

pub(super) struct Native {
    wic: IWICImagingFactory,
    /// Last parent folder item (nul-free UTF-16 path): items of one folder are parsed relative
    /// to it instead of from the desktop each time (M3.3b profile: the full parse was ~85 % of a
    /// Windows-cache lookup).
    parent: std::cell::RefCell<Option<(Vec<u16>, IShellItem)>>,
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
        })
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
            match self.finish_frame(thumb, sw, sh, orient, st) {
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
        self.finish_frame(source, sw, sh, orient, st)
    }
    /// Scale to the stored-coordinate target, apply the EXIF orientation, copy as PBGRA.
    fn finish_frame(
        &self,
        mut source: IWICBitmapSource,
        sw: u32,
        sh: u32,
        orient: u16,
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
