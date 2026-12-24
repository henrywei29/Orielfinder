//! M3.3c diagnostic: per-item time of candidate thumbnail paths on a folder (read only).
//!
//!   thumb-probe <folder> [--ext heic] [--count N] [--px 48] [--threads 1]
//!               [--methods full,fthumb,dthumb,xform,provider,cache,donotcache] [--save <dir>]
//!
//! Methods: full = WIC frame decode + Fant scale (+EXIF rotate); fthumb = frame GetThumbnail;
//! dthumb = decoder GetThumbnail; xform = IWICBitmapSourceTransform closest size; provider =
//! IShellItem BindToHandler(BHID_ThumbnailHandler) → IThumbnailProvider (no cache write);
//! cache = SIIGBF_INCACHEONLY lookup; donotcache = IThumbnailCache WTS_EXTRACTDONOTCACHE.
//! `--save` writes each result as PNG (never into the source folder).
//! Own-path diagnostics: PROBE_MODE=thumb|grid, PROBE_KMAX=<power of two>,
//! PROBE_YUV=<matrix>,<full range 0|1>; PROBE_LIST=<file list>, PROBE_ALL=1.
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::core::{w, Interface, Result, GUID, PCWSTR, PROPVARIANT};
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, SIZE};
use windows::Win32::Graphics::Gdi::{DeleteObject, HBITMAP, HGDIOBJ, HPALETTE};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IBindCtx, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::UI::Shell::*;

struct Opts {
    folder: PathBuf,
    ext: String,
    count: usize,
    px: u32,
    threads: usize,
    methods: Vec<String>,
    save: Option<PathBuf>,
}

fn fail() -> windows::core::Error {
    windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
}

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

struct Ctx {
    wic: IWICImagingFactory,
    hevc: std::cell::RefCell<Option<oriel_shell::thumbs::hevc::Decoder>>,
}

#[derive(Default, Clone)]
struct Out {
    ok: bool,
    w: u32,
    h: u32,
    info: String,
    pixels: Option<(u32, u32, Vec<u8>)>,
}

fn fit(w: u32, h: u32, px: u32) -> (u32, u32) {
    let s = (px as f64 / w as f64).min(px as f64 / h as f64).min(1.0);
    (
        ((w as f64 * s).round() as u32).max(1),
        ((h as f64 * s).round() as u32).max(1),
    )
}
fn orient_bits(v: u16) -> i32 {
    match v {
        2 => 8,
        3 => 2,
        4 => 16,
        5 => 3 | 8,
        6 => 1,
        7 => 1 | 8,
        8 => 3,
        _ => 0,
    }
}

impl Ctx {
    fn new() -> Result<Self> {
        // SAFETY: each caller initializes its STA first; the factory stays on that thread.
        let wic =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
        Ok(Self {
            wic,
            hevc: Default::default(),
        })
    }
    fn size(s: &IWICBitmapSource) -> (u32, u32) {
        let (mut w, mut h) = (0, 0);
        // SAFETY: current-STA source and live initialized output pointers.
        let _ = unsafe { s.GetSize(&mut w, &mut h) };
        (w, h)
    }
    fn pull(&self, src: &IWICBitmapSource, px: u32, orient: u16, keep: bool) -> Result<Out> {
        self.pull_bits(src, px, orient_bits(orient), keep)
    }
    fn pull_bits(&self, src: &IWICBitmapSource, px: u32, bits: i32, keep: bool) -> Result<Out> {
        let (w, h) = Self::size(src);
        if w == 0 || h == 0 || px == 0 {
            return Err(fail());
        }
        let (fw, fh) = if bits & 1 != 0 { (h, w) } else { (w, h) };
        let (tw, th) = fit(fw, fh, px);
        let (tw, th) = if bits & 1 != 0 { (th, tw) } else { (tw, th) };
        let mut s: IWICBitmapSource = src.clone();
        if (tw, th) != (w, h) {
            // SAFETY: current-STA factory; scaler remains on this thread.
            let sc = unsafe { self.wic.CreateBitmapScaler()? };
            // SAFETY: positive target dimensions; scaler retains the live source.
            unsafe { sc.Initialize(&s, tw, th, WICBitmapInterpolationModeFant)? };
            s = sc.cast()?;
        }
        if bits != 0 {
            // SAFETY: current-STA factory and local rotator.
            let r = unsafe { self.wic.CreateBitmapFlipRotator()? };
            // SAFETY: known WIC transform bits and live source retained by the rotator.
            unsafe { r.Initialize(&s, WICBitmapTransformOptions(bits))? };
            s = r.cast()?;
        }
        // SAFETY: current-STA factory and local converter.
        let c = unsafe { self.wic.CreateFormatConverter()? };
        // SAFETY: live source, standard output format and no palette; converter retains source.
        unsafe {
            c.Initialize(
                &s,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )?
        };
        let (ow, oh) = Self::size(&c.cast()?);
        let bytes = ow
            .checked_mul(4)
            .and_then(|s| s.checked_mul(oh))
            .filter(|&n| n <= 64 * 1024 * 1024)
            .ok_or_else(fail)?;
        let mut px_buf = vec![0u8; bytes as usize];
        // SAFETY: exact checked stride*height allocation; whole-image copy on this STA.
        unsafe { c.CopyPixels(std::ptr::null(), ow * 4, &mut px_buf)? };
        Ok(Out {
            ok: true,
            w: ow,
            h: oh,
            info: String::new(),
            pixels: keep.then_some((ow, oh, px_buf)),
        })
    }
    fn decoder(&self, path: &Path) -> Result<IWICBitmapDecoder> {
        let p = wide(path);
        // SAFETY: nul-terminated path lives through the synchronous read-only open on this STA.
        unsafe {
            self.wic.CreateDecoderFromFilename(
                PCWSTR(p.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
        }
    }
    fn exif(frame: &IWICBitmapFrameDecode) -> (u16, String) {
        // SAFETY: live STA frame and local metadata reader.
        let Ok(r) = (unsafe { frame.GetMetadataQueryReader() }) else {
            return (1, "noreader".into());
        };
        let mut found = String::new();
        let mut val = 1;
        for (name, q) in [
            ("app1", w!("/app1/ifd/{ushort=274}")),
            ("ifd", w!("/ifd/{ushort=274}")),
            ("policy", w!("System.Photo.Orientation")),
        ] {
            let mut v = PROPVARIANT::default();
            // SAFETY: constant query and initialized PROPVARIANT (cleared by windows-core).
            if unsafe { r.GetMetadataByName(q, &mut v) }.is_ok() {
                if let Ok(x) = u16::try_from(&v) {
                    found.push_str(&format!("{name}={x} "));
                    if val == 1 && (1..=8).contains(&x) {
                        val = x;
                    }
                }
            }
        }
        (val, found)
    }
    fn run(&self, m: &str, path: &Path, px: u32, keep: bool) -> Result<Out> {
        match m {
            "full" => {
                let d = self.decoder(path)?;
                // SAFETY: live STA decoder; frame zero is local to this scope.
                let f = unsafe { d.GetFrame(0)? };
                let (o, info) = Self::exif(&f);
                let mut out = self.pull(&f.cast()?, px, o, keep)?;
                let (w, h) = Self::size(&f.cast()?);
                out.info = format!("frame {w}x{h} exif[{info}]");
                Ok(out)
            }
            "fthumb" => {
                let d = self.decoder(path)?;
                // SAFETY: live STA decoder; frame zero stays local.
                let f = unsafe { d.GetFrame(0)? };
                let (o, _) = Self::exif(&f);
                // SAFETY: live STA frame; thumbnail is retained locally.
                let t = unsafe { f.GetThumbnail()? };
                let (w, h) = Self::size(&t);
                let mut out = self.pull(&t, px, o, keep)?;
                out.info = format!("thumb {w}x{h} o={o}");
                Ok(out)
            }
            "own" => self.own(path, px, keep),
            "cmp" => {
                let a = self.own(path, px, true)?;
                let b = self.run("fthumb", path, px, true)?;
                let (_, _, pa) = a.pixels.as_ref().ok_or_else(fail)?;
                let (_, _, pb) = b.pixels.as_ref().ok_or_else(fail)?;
                let diff = if (a.w, a.h) == (b.w, b.h) {
                    let s: u64 = pa
                        .iter()
                        .zip(pb)
                        .map(|(x, y)| u64::from(x.abs_diff(*y)))
                        .sum();
                    format!("mad {:.1}", s as f64 / pa.len() as f64)
                } else {
                    format!("SIZE {}x{} vs {}x{}", a.w, a.h, b.w, b.h)
                };
                Ok(Out {
                    info: format!("{} | {diff}", a.info),
                    pixels: if keep { a.pixels } else { None },
                    ..a
                })
            }
            "preview" => {
                let d = self.decoder(path)?;
                // SAFETY: live STA decoder.
                let n = unsafe { d.GetFrameCount()? };
                let mut sizes = Vec::new();
                for i in 0..n.min(8) {
                    // SAFETY: index is below the reported frame count; decoder stays live.
                    let f = unsafe { d.GetFrame(i)? };
                    sizes.push(Self::size(&f.cast()?));
                }
                // SAFETY: live STA decoder; optional preview remains local.
                let p = unsafe { d.GetPreview() };
                let ps = p.as_ref().map(Self::size).ok();
                // SAFETY: live STA decoder, returning a value GUID.
                let fmt = unsafe { d.GetContainerFormat() }.ok();
                Ok(Out {
                    ok: true,
                    info: format!("frames {sizes:?} preview {ps:?} fmt {fmt:?}"),
                    ..Default::default()
                })
            }
            "open" => {
                let d = self.decoder(path)?;
                // SAFETY: live STA decoder; frame zero stays local.
                let f = unsafe { d.GetFrame(0)? };
                let (w, h) = Self::size(&f.cast()?);
                Ok(Out {
                    ok: true,
                    w,
                    h,
                    ..Default::default()
                })
            }
            "tsize" => {
                let d = self.decoder(path)?;
                // SAFETY: live STA decoder; frame zero stays local.
                let f = unsafe { d.GetFrame(0)? };
                // SAFETY: live STA frame; thumbnail stays local.
                let t = unsafe { f.GetThumbnail()? };
                let (w, h) = Self::size(&t);
                Ok(Out {
                    ok: true,
                    w,
                    h,
                    ..Default::default()
                })
            }
            "tcopy" => {
                // Thumbnail pixels at native size, no scaler (pure decode cost).
                let d = self.decoder(path)?;
                // SAFETY: live STA decoder; frame zero stays local.
                let f = unsafe { d.GetFrame(0)? };
                // SAFETY: live STA frame; thumbnail stays local.
                let t = unsafe { f.GetThumbnail()? };
                let (w, h) = Self::size(&t);
                // SAFETY: live STA thumbnail.
                let fmt = unsafe { t.GetPixelFormat()? };
                let bytes = w
                    .checked_mul(8)
                    .and_then(|s| s.checked_mul(h))
                    .filter(|&n| n <= 64 * 1024 * 1024)
                    .ok_or_else(fail)?;
                let mut buf = vec![0u8; bytes as usize];
                // SAFETY: checked allocation covers every row at the supplied stride.
                unsafe { t.CopyPixels(std::ptr::null(), w * 8, &mut buf)? };
                Ok(Out {
                    ok: true,
                    w,
                    h,
                    info: format!("fmt {fmt:?}"),
                    ..Default::default()
                })
            }
            "dthumb" => {
                let d = self.decoder(path)?;
                // SAFETY: live STA decoder; thumbnail stays local.
                let t = unsafe { d.GetThumbnail()? };
                let (w, h) = Self::size(&t);
                let mut out = self.pull(&t, px, 1, keep)?;
                out.info = format!("dthumb {w}x{h}");
                Ok(out)
            }
            "xform" => {
                let d = self.decoder(path)?;
                // SAFETY: live STA decoder; frame zero stays local.
                let f = unsafe { d.GetFrame(0)? };
                let t: IWICBitmapSourceTransform = f.cast()?;
                let (mut cw, mut ch) = (px, px);
                // SAFETY: live STA transform and initialized size outputs.
                unsafe { t.GetClosestSize(&mut cw, &mut ch)? };
                let mut fmt = GUID_WICPixelFormat32bppBGRA;
                // SAFETY: live STA transform and initialized format GUID.
                unsafe { t.GetClosestPixelFormat(&mut fmt)? };
                // SAFETY: live STA transform and documented orientation bits.
                let sup = unsafe { t.DoesSupportTransform(WICBitmapTransformRotate90) }
                    .map(|b| b.as_bool())
                    .unwrap_or(false);
                let bpp = if fmt == GUID_WICPixelFormat24bppBGR {
                    3
                } else {
                    4
                };
                let stride = cw
                    .checked_mul(bpp)
                    .and_then(|s| s.checked_add(3))
                    .map(|s| s & !3)
                    .ok_or_else(fail)?;
                let bytes = stride
                    .checked_mul(ch)
                    .filter(|&n| n <= 64 * 1024 * 1024)
                    .ok_or_else(fail)?;
                let mut buf = vec![0u8; bytes as usize];
                // SAFETY: checked dimensions/stride and exact allocation, live STA transform.
                unsafe {
                    t.CopyPixels(
                        std::ptr::null(),
                        cw,
                        ch,
                        &fmt,
                        WICBitmapTransformRotate0,
                        stride,
                        &mut buf,
                    )?
                };
                Ok(Out {
                    ok: true,
                    w: cw,
                    h: ch,
                    info: format!("closest {cw}x{ch} fmt {:?} rot90 {}", fmt, sup),
                    pixels: None,
                })
            }
            "provider" => {
                let p = wide(path);
                // SAFETY: nul-terminated path lives through synchronous parsing on this STA.
                let item: IShellItem =
                    unsafe { SHCreateItemFromParsingName(PCWSTR(p.as_ptr()), None::<&IBindCtx>)? };
                // SAFETY: live STA Shell item; provider stays local.
                let prov: IThumbnailProvider =
                    unsafe { item.BindToHandler(None::<&IBindCtx>, &BHID_ThumbnailHandler)? };
                let mut hb = HBITMAP::default();
                let mut alpha = WTS_ALPHATYPE::default();
                // SAFETY: live provider and initialized outputs; returned HBITMAP is consumed below.
                unsafe { prov.GetThumbnail(px, &mut hb, &mut alpha)? };
                let out = self.hbitmap(hb, px, keep);
                out.map(|mut o| {
                    o.info = format!("alpha {}", alpha.0);
                    o
                })
            }
            "cache" => {
                let p = wide(path);
                // SAFETY: nul-terminated path lives through synchronous parsing on this STA.
                let f: IShellItemImageFactory =
                    unsafe { SHCreateItemFromParsingName(PCWSTR(p.as_ptr()), None::<&IBindCtx>)? };
                // SAFETY: live STA factory and positive requested size; returned HBITMAP is consumed below.
                let hb = unsafe {
                    f.GetImage(
                        SIZE {
                            cx: px as i32,
                            cy: px as i32,
                        },
                        SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY,
                    )?
                };
                self.hbitmap(hb, px, keep)
            }
            "donotcache" => {
                let p = wide(path);
                // SAFETY: nul-terminated path lives through synchronous parsing on this STA.
                let item: IShellItem =
                    unsafe { SHCreateItemFromParsingName(PCWSTR(p.as_ptr()), None::<&IBindCtx>)? };
                // SAFETY: this thread initialized COM; cache remains local to this STA.
                let cache: IThumbnailCache =
                    unsafe { CoCreateInstance(&LocalThumbnailCache, None, CLSCTX_INPROC_SERVER)? };
                let mut bmp: Option<ISharedBitmap> = None;
                let mut flags = WTS_CACHEFLAGS::default();
                // SAFETY: live cache/item and initialized output slots, synchronous extraction.
                unsafe {
                    cache.GetThumbnail(
                        &item,
                        px,
                        WTS_EXTRACTDONOTCACHE | WTS_SCALETOREQUESTEDSIZE,
                        Some(&mut bmp),
                        Some(&mut flags),
                        None,
                    )?
                };
                let bmp = bmp.ok_or_else(|| {
                    windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
                })?;
                // SAFETY: Detach transfers ownership; hbitmap consumes and deletes it.
                let hb = unsafe { bmp.Detach()? };
                let mut o = self.hbitmap(hb, px, keep)?;
                o.info = format!("flags {}", flags.0);
                Ok(o)
            }
            _ => Err(windows::core::Error::from_hresult(
                windows::Win32::Foundation::E_INVALIDARG,
            )),
        }
    }
    fn own(&self, path: &Path, px: u32, keep: bool) -> Result<Out> {
        use oriel_shell::thumbs::{heif, hevc};
        let fail = || windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL);
        let t0 = Instant::now();
        let mut file = std::io::BufReader::new(std::fs::File::open(path).map_err(|_| fail())?);
        let info = heif::read_info(&mut file).ok_or_else(|| {
            eprintln!("info fail {}", path.display());
            fail()
        })?;
        let (pw, ph) = info.primary;
        let (tw, th) = fit(pw, ph, px);
        let mode = std::env::var("PROBE_MODE").unwrap_or_default();
        let thumb = info.thumbs.iter().find(|t| {
            let (w, h) = t.shown();
            w >= tw && h >= th && !t.cropped
        });
        let mut slot = self.hevc.borrow_mut();
        if slot.is_none() {
            *slot = Some(hevc::Decoder::new()?);
        }
        let dec = slot.as_mut().ok_or_else(fail)?;
        // (tiles, cols, width, height, transform, yuv, tile w, tile h)
        let (tiles, cols, w, h, transform, yuv, kind): (
            Vec<heif::Item>,
            u32,
            u32,
            u32,
            u32,
            heif::Yuv,
            &str,
        ) = match (thumb, &info.image) {
            (Some(t), _) if mode != "grid" => (
                vec![t.clone()],
                1,
                t.width,
                t.height,
                t.transform,
                t.yuv,
                "thumb",
            ),
            (_, Some(heif::Image::Grid(g))) if !g.cropped && mode != "thumb" => (
                g.tiles.clone(),
                g.cols,
                g.width,
                g.height,
                g.transform,
                g.yuv,
                "grid",
            ),
            (_, Some(heif::Image::Coded(c))) if !c.cropped && mode != "thumb" => (
                vec![c.clone()],
                1,
                c.width,
                c.height,
                c.transform,
                c.yuv,
                "coded",
            ),
            _ => {
                eprintln!("no source {} {:?}", path.display(), info.primary);
                return Err(fail());
            }
        };
        let tile = tiles.first().ok_or_else(fail)?;
        let (tile_w, tile_h) = (tile.width, tile.height);
        let yuv = if let Ok(value) = std::env::var("PROBE_YUV") {
            let (matrix, full) = value.split_once(',').ok_or_else(fail)?;
            heif::Yuv {
                matrix: matrix.parse().map_err(|_| fail())?,
                full_range: match full {
                    "1" => true,
                    "0" => false,
                    _ => return Err(fail()),
                },
            }
        } else {
            yuv
        };
        // stored-coordinate target
        let (sw, sh) = if transform & 1 != 0 {
            (th, tw)
        } else {
            (tw, th)
        };
        let k = [64u32, 32, 16, 8, 4, 2, 1]
            .into_iter()
            .find(|&k| {
                k <= std::env::var("PROBE_KMAX")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(64)
                    && tile_w.is_multiple_of(k)
                    && tile_h.is_multiple_of(k)
                    && w / k >= sw
                    && h / k >= sh
            })
            .unwrap_or(1);
        let (cw, ch) = hevc::reduced(w, h, k);
        let bytes = cw
            .checked_mul(4)
            .and_then(|s| s.checked_mul(ch))
            .filter(|&n| n <= 64 * 1024 * 1024)
            .ok_or_else(fail)?;
        let mut canvas = vec![0u8; bytes as usize];
        let mut t_read = Duration::ZERO;
        let mut t_dec = Duration::ZERO;
        let t = Instant::now();
        dec.decode_all(
            tiles.len(),
            tile_w,
            tile_h,
            |i| {
                let t = Instant::now();
                let result =
                    heif::read_item(&mut file, tiles.get(i).ok_or_else(fail)?).ok_or_else(fail);
                t_read += t.elapsed();
                result
            },
            |i, frame| {
                if i >= tiles.len() {
                    return Err(fail());
                }
                let (col, row) = (i as u32 % cols, i as u32 / cols);
                let (x0, y0) = (col * tile_w, row * tile_h);
                let (aw, ah) = (
                    tile_w.min(w.saturating_sub(x0)),
                    tile_h.min(h.saturating_sub(y0)),
                );
                if aw > 0 && ah > 0 {
                    hevc::blit(&frame, yuv, aw, ah, k, &mut canvas, cw, (x0 / k, y0 / k))
                        .ok_or_else(fail)?;
                }
                Ok(())
            },
        )
        .map_err(|e| {
            eprintln!("decode fail {} {e}", path.display());
            e
        })?;
        t_dec += t.elapsed();
        // SAFETY: checked canvas stride*height allocation, copied by this STA's WIC factory.
        let bmp = unsafe {
            self.wic.CreateBitmapFromMemory(
                cw,
                ch,
                &GUID_WICPixelFormat32bppBGRA,
                cw * 4,
                &canvas,
            )?
        };
        let mut o = self.pull_bits(&bmp.cast()?, px, transform as i32, keep)?;
        let t3 = t0.elapsed();
        o.info = format!(
            "{kind} {}x{} n{} k{k} t{transform} yuv{}/{} | read {:.1} dec {:.1} all {:.1}",
            w,
            h,
            tiles.len(),
            yuv.matrix,
            yuv.full_range as u8,
            t_read.as_secs_f64() * 1e3,
            t_dec.as_secs_f64() * 1e3,
            t3.as_secs_f64() * 1e3
        );
        Ok(o)
    }
    fn hbitmap(&self, hb: HBITMAP, px: u32, keep: bool) -> Result<Out> {
        // SAFETY: caller transferred its live HBITMAP; WIC copies it before it is deleted below.
        let src = unsafe {
            self.wic.CreateBitmapFromHBITMAP(
                hb,
                HPALETTE::default(),
                WICBitmapUsePremultipliedAlpha,
            )
        };
        let r = src.and_then(|s| {
            let s: IWICBitmapSource = s.cast()?;
            let (w, h) = Self::size(&s);
            let mut o = self.pull(&s, px, 1, keep)?;
            o.info = format!("hbm {w}x{h}");
            Ok(o)
        });
        // SAFETY: unique transferred HBITMAP, never selected into a DC; released once here.
        unsafe {
            let _ = DeleteObject(HGDIOBJ(hb.0));
        }
        r
    }
    fn save(&self, dir: &Path, name: &str, (w, h, px): &(u32, u32, Vec<u8>)) -> Result<()> {
        let path = wide(&dir.join(name));
        // SAFETY: output directory was checked against the scanned folder; all objects are on
        // this STA, pixels outlive synchronous writes, and the stream owns its file handle.
        unsafe {
            let stream = self.wic.CreateStream()?;
            stream.InitializeFromFilename(PCWSTR(path.as_ptr()), GENERIC_WRITE.0)?;
            let enc = self
                .wic
                .CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null::<GUID>())?;
            enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut frame = None;
            enc.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame = frame.ok_or_else(fail)?;
            frame.Initialize(None)?;
            frame.SetSize(*w, *h)?;
            let mut fmt = GUID_WICPixelFormat32bppPBGRA;
            frame.SetPixelFormat(&mut fmt)?;
            frame.WritePixels(*h, w * 4, px)?;
            frame.Commit()?;
            enc.Commit()?;
        }
        Ok(())
    }
}

fn parse() -> std::result::Result<Opts, String> {
    let mut a = std::env::args().skip(1);
    let mut o = Opts {
        folder: PathBuf::from(a.next().ok_or("usage: thumb-probe <folder> [options]")?),
        ext: "heic".into(),
        count: usize::MAX,
        px: 48,
        threads: 1,
        methods: vec!["full".into()],
        save: None,
    };
    while let Some(k) = a.next() {
        let v = a.next().ok_or_else(|| format!("{k} needs a value"))?;
        match k.as_str() {
            "--ext" => o.ext = v.to_ascii_lowercase(),
            "--count" => o.count = v.parse().map_err(|_| "invalid count")?,
            "--px" => o.px = v.parse().map_err(|_| "invalid px")?,
            "--threads" => o.threads = v.parse().map_err(|_| "invalid threads")?,
            "--methods" => o.methods = v.split(',').map(str::to_string).collect(),
            "--save" => o.save = Some(PathBuf::from(v)),
            _ => return Err(format!("unknown option {k}")),
        }
    }
    if o.px == 0 || o.px > 1024 || o.threads == 0 {
        return Err("px must be 1..1024 and threads must be positive".into());
    }
    Ok(o)
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("thumb-probe: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut o = parse().map_err(std::io::Error::other)?;
    let listed: Option<Vec<PathBuf>> = std::env::var("PROBE_LIST")
        .ok()
        .map(|f| {
            std::fs::read_to_string(f).map(|s| {
                s.lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(|l| PathBuf::from(l.trim()))
                    .collect()
            })
        })
        .transpose()?;
    let mut files: Vec<PathBuf> = match listed {
        Some(files) => files,
        None => std::fs::read_dir(&o.folder)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect(),
    }
    .into_iter()
    .filter(|p| {
        o.ext == "*"
            || p.extension()
                .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case(&o.ext))
    })
    .collect();
    files.sort();
    files.truncate(o.count);
    if let Some(dir) = &o.save {
        // Resolve aliases and `..` before creating anything, including a not-yet-existing dir.
        let mut ancestor = std::path::absolute(dir)?;
        let mut tail = Vec::new();
        while !ancestor.exists() {
            tail.push(
                ancestor
                    .file_name()
                    .ok_or("invalid save directory")?
                    .to_os_string(),
            );
            if !ancestor.pop() {
                return Err("invalid save directory".into());
            }
        }
        let mut resolved = ancestor.canonicalize()?;
        for name in tail.into_iter().rev() {
            resolved.push(name);
        }
        assert!(
            !resolved.starts_with(o.folder.canonicalize()?),
            "never save into the source folder"
        );
        for file in &files {
            if let Some(parent) = file.canonicalize()?.parent() {
                assert!(
                    !resolved.starts_with(parent),
                    "never save into a listed source folder"
                );
            }
        }
        std::fs::create_dir_all(&resolved)?;
        o.save = Some(resolved);
    }
    for m in &o.methods {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let times = std::sync::Mutex::new(Vec::<(usize, Duration, Out)>::new());
        let wall = Instant::now();
        std::thread::scope(|s| {
            for _ in 0..o.threads {
                s.spawn(|| {
                    // SAFETY: initializes this new thread's STA, paired below after COM drops.
                    if let Err(error) = unsafe {
                        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()
                    } {
                        eprintln!("STA: {error}");
                        return;
                    }
                    {
                        let ctx = Ctx::new();
                        if let Err(error) = &ctx {
                            eprintln!("WIC: {error}");
                        }
                        while let Ok(ctx) = &ctx {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(f) = files.get(i) else { break };
                            let t = Instant::now();
                            let r = ctx.run(m, f, o.px, o.save.is_some());
                            let d = t.elapsed();
                            let out = match r {
                                Ok(x) => x,
                                Err(e) => Out {
                                    info: format!("ERR {e}"),
                                    ..Default::default()
                                },
                            };
                            if let (Some(dir), Some(p)) = (&o.save, &out.pixels) {
                                let stem = f.file_stem().unwrap_or_default().to_string_lossy();
                                if let Err(error) =
                                    ctx.save(dir, &format!("{stem}.{m}.{}.png", o.px), p)
                                {
                                    eprintln!("save: {error}");
                                }
                            }
                            times.lock().unwrap().push((i, d, out));
                        }
                    }
                    // SAFETY: successful CoInitializeEx on this thread; all COM objects dropped.
                    unsafe { CoUninitialize() };
                });
            }
        });
        let wall = wall.elapsed();
        let mut t = times.into_inner().unwrap();
        t.sort_by_key(|x| x.0);
        let ok = t.iter().filter(|x| x.2.ok).count();
        let mut ms: Vec<f64> = t.iter().map(|x| x.1.as_secs_f64() * 1e3).collect();
        if ms.is_empty() {
            println!("{m}: no results");
            continue;
        }
        ms.sort_by(f64::total_cmp);
        let pct = |p: f64| ms[((ms.len() as f64 - 1.0) * p).round() as usize];
        let mean = ms.iter().sum::<f64>() / ms.len().max(1) as f64;
        println!(
            "{m:10} n={} ok={ok} threads={} wall={:.0}ms mean={mean:.1} p50={:.1} p95={:.1} max={:.1}",
            ms.len(),
            o.threads,
            wall.as_secs_f64() * 1e3,
            pct(0.5),
            pct(0.95),
            pct(1.0)
        );
        // Distinct info strings (sizes, errors) with counts.
        let mut infos = std::collections::BTreeMap::<String, usize>::new();
        for x in &t {
            *infos
                .entry(format!("{}x{} {}", x.2.w, x.2.h, x.2.info))
                .or_default() += 1;
        }
        for (k, n) in infos.iter().take(if std::env::var("PROBE_ALL").is_ok() {
            usize::MAX
        } else {
            8
        }) {
            println!("    {n:4} × {k}");
        }
    }
    Ok(())
}
