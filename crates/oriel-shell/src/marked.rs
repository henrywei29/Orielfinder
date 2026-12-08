//! Annotation exports and "copy image" (M6.8, 08 §6.5): full-resolution image decode,
//! the never-overwrite writer for `marked-files`, and the clipboard image (PNG + DIB).
//! Worker threads only; every call initialises and releases its own COM apartment.
use crate::{clipboard::hglobal_with, native::Apartment, thumbs, PreviewImage};
use oriel_preview::annotate::naming;
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use windows::{
    core::{w, Interface, Result, GUID},
    Win32::{
        Foundation::{GlobalFree, HANDLE, HGLOBAL},
        Graphics::Imaging::*,
        System::{
            Com::{
                CoCreateInstance, StructuredStorage::CreateStreamOnHGlobal,
                StructuredStorage::GetHGlobalFromStream, CLSCTX_INPROC_SERVER, STATFLAG_NONAME,
                STATSTG,
            },
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard,
                RegisterClipboardFormatW, SetClipboardData,
            },
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::CF_DIB,
        },
    },
};

pub use crate::pdf::snapshot::marked_files_root;

/// Frame 0 with the EXIF orientation applied, at full size up to `max_pixels`
/// (premultiplied BGRA). Reads the file; never call it for cloud placeholders.
pub fn decode_full(path: &Path, max_pixels: u64) -> Result<PreviewImage> {
    let _apartment = Apartment::initialize()?;
    let native = thumbs::wic::Native::preview()?;
    let side = oriel_preview::pdf::MAX_IMAGE_SIDE;
    let decoded = native.decode_preview(path, [side, side], max_pixels)?;
    Ok(PreviewImage {
        width: decoded.bitmap.width,
        height: decoded.bitmap.height,
        stride: decoded.bitmap.stride,
        pixels: decoded.bitmap.pixels,
        original: decoded.original,
        orientation: decoded.orientation,
    })
}

/// Product-icon worker path: choose the largest ICO frame, preserving its
/// original resolution and converting exactly once to premultiplied BGRA.
/// General image previews keep their existing frame-zero semantics.
pub fn decode_icon_largest(path: &Path, max_pixels: u64) -> Result<PreviewImage> {
    let _apartment = Apartment::initialize()?;
    // SAFETY: local COM apartment and immutable file; bounded output copied out
    // before releasing the decoder, converter and apartment on this worker.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let name = windows::core::HSTRING::from(path.as_os_str());
        let decoder = wic.CreateDecoderFromFilename(
            &name,
            None,
            windows::Win32::Foundation::GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?;
        let mut best = None;
        let mut area = 0;
        for index in 0..decoder.GetFrameCount()? {
            let frame = decoder.GetFrame(index)?;
            let (mut width, mut height) = (0, 0);
            frame.GetSize(&mut width, &mut height)?;
            let pixels = u64::from(width) * u64::from(height);
            if pixels > area && pixels <= max_pixels && width <= 16384 && height <= 16384 {
                area = pixels;
                best = Some((frame, width, height));
            }
        }
        let (frame, width, height) = best.ok_or_else(|| {
            windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
        })?;
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.,
            WICBitmapPaletteTypeMedianCut,
        )?;
        let stride = width * 4;
        let mut pixels = vec![0; stride as usize * height as usize];
        converter.CopyPixels(std::ptr::null(), stride, &mut pixels)?;
        Ok(PreviewImage {
            width,
            height,
            stride,
            pixels: pixels.into(),
            original: [width, height],
            orientation: 1,
        })
    }
}

/// Writes `bytes` as `{stem}_标记.pdf`, `{stem}_标记 (2).pdf`, … — each candidate is
/// created with `CREATE_NEW`, so an existing file is never replaced. A failed write
/// removes only the file this call created.
pub fn write_export(root: &Path, stem: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    fs::create_dir_all(root)?;
    for n in 1..=10_000 {
        let path = root.join(naming::candidate(stem, n));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(error);
                }
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free export file name",
    ))
}

fn png(pixels: &[u8], size: [u32; 2]) -> Result<Vec<u8>> {
    let _apartment = Apartment::initialize()?;
    // SAFETY: COM objects and the memory stream live in this apartment and function;
    // the pixel slice outlives the synchronous WritePixels call.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        let mut options = None;
        encoder.CreateNewFrame(&mut frame, &mut options)?;
        let frame = frame.ok_or_else(windows::core::Error::empty)?;
        frame.Initialize(options.as_ref())?;
        frame.SetSize(size[0], size[1])?;
        let mut format: GUID = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut format)?;
        if format != GUID_WICPixelFormat32bppBGRA {
            return Err(windows::core::Error::empty());
        }
        frame.WritePixels(size[1], size[0] * 4, pixels)?;
        frame.Commit()?;
        encoder.Commit()?;
        let mut stat = STATSTG::default();
        stream.Stat(&mut stat, STATFLAG_NONAME)?;
        let global = GetHGlobalFromStream(&stream)?;
        let data = GlobalLock(global);
        if data.is_null() {
            return Err(windows::core::Error::from_win32());
        }
        let len = (stat.cbSize as usize).min(GlobalSize(global));
        let bytes = std::slice::from_raw_parts(data.cast::<u8>(), len).to_vec();
        let _ = GlobalUnlock(global);
        drop(stream.cast::<windows::core::IUnknown>());
        Ok(bytes)
    }
}

fn dib(pixels: &[u8], size: [u32; 2]) -> Vec<u8> {
    let [w, h] = size;
    let row = (w * 4) as usize;
    let mut out = Vec::with_capacity(40 + pixels.len());
    out.extend(40u32.to_le_bytes());
    out.extend((w as i32).to_le_bytes());
    out.extend((h as i32).to_le_bytes()); // bottom-up
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend(0u32.to_le_bytes()); // BI_RGB
    out.extend((pixels.len() as u32).to_le_bytes());
    out.extend([0u8; 16]);
    for y in (0..h as usize).rev() {
        out.extend_from_slice(&pixels[y * row..(y + 1) * row]);
    }
    out
}

struct Clipboard;

impl Clipboard {
    fn open() -> Result<Self> {
        for attempt in 0..20 {
            // SAFETY: no owner window — the data is rendered up front, never delayed.
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Self);
            }
            if attempt < 19 {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        Err(windows::core::Error::from_win32())
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: balances the successful OpenClipboard on this thread.
        let _ = unsafe { CloseClipboard() };
    }
}

fn put(format: u32, bytes: &[u8]) -> Result<()> {
    let global = hglobal_with(bytes)?;
    // SAFETY: on success the system owns the HGLOBAL; on failure we still own it.
    unsafe {
        if let Err(error) = SetClipboardData(format, HANDLE(global.0)) {
            let _ = GlobalFree(global);
            return Err(error);
        }
    }
    Ok(())
}

/// Puts straight-alpha BGRA pixels on the clipboard as "PNG" and `CF_DIB`.
pub fn set_clipboard_image(pixels: &[u8], size: [u32; 2]) -> Result<()> {
    if pixels.len() != (size[0] * size[1] * 4) as usize {
        return Err(windows::core::Error::empty());
    }
    let encoded = png(pixels, size)?;
    let bitmap = dib(pixels, size);
    // SAFETY: registering a well-known format name has no side effects.
    let png_format = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    let _clipboard = Clipboard::open()?;
    // SAFETY: the clipboard is open on this thread.
    unsafe { EmptyClipboard()? };
    put(png_format, &encoded)?;
    put(u32::from(CF_DIB.0), &bitmap)
}

/// Dev check: (PNG bytes, DIB width, DIB height) of the clipboard image, if any.
pub fn clipboard_image_info() -> Option<(usize, i32, i32)> {
    let _clipboard = Clipboard::open().ok()?;
    // SAFETY: the clipboard is open; handles are only read while locked.
    unsafe {
        let png_format = RegisterClipboardFormatW(w!("PNG"));
        let png = GetClipboardData(png_format)
            .map(|h| GlobalSize(HGLOBAL(h.0)))
            .unwrap_or(0);
        let dib = GetClipboardData(u32::from(CF_DIB.0)).ok()?;
        let global = HGLOBAL(dib.0);
        let data = GlobalLock(global);
        if data.is_null() || GlobalSize(global) < 40 {
            return None;
        }
        let header = std::slice::from_raw_parts(data.cast::<u8>(), 12);
        let width = i32::from_le_bytes(header[4..8].try_into().ok()?);
        let height = i32::from_le_bytes(header[8..12].try_into().ok()?);
        let _ = GlobalUnlock(global);
        Some((png, width, height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_names_never_overwrite() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .unwrap()
            .join("build/m68-tests")
            .join(format!("marked-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let first = write_export(&base, "报告", b"%PDF-1").unwrap();
        let second = write_export(&base, "报告", b"%PDF-2").unwrap();
        assert_eq!(first.file_name().unwrap(), "报告_标记.pdf");
        assert_eq!(second.file_name().unwrap(), "报告_标记 (2).pdf");
        assert_eq!(fs::read(&first).unwrap(), b"%PDF-1");
        fs::write(base.join("报告_标记 (3).pdf"), b"user file").unwrap();
        let fourth = write_export(&base, "报告", b"%PDF-4").unwrap();
        assert_eq!(fourth.file_name().unwrap(), "报告_标记 (4).pdf");
        assert_eq!(
            fs::read(base.join("报告_标记 (3).pdf")).unwrap(),
            b"user file"
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn dib_is_bottom_up_with_a_bitmapinfoheader() {
        let pixels = [1, 2, 3, 4, 5, 6, 7, 8];
        let bytes = dib(&pixels, [1, 2]);
        assert_eq!(bytes.len(), 48);
        assert_eq!(&bytes[40..44], &[5, 6, 7, 8]);
        assert_eq!(u16::from_le_bytes([bytes[14], bytes[15]]), 32);
    }
}
