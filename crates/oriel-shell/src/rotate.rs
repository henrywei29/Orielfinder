//! Quick Look "save rotation" (M6.5): lossless WIC re-encode for PNG / BMP / TIFF / GIF and
//! the atomic replace of the original. The JPEG path patches EXIF bytes (oriel-preview) and
//! only uses [`replace`] from here. Called on a short-lived background thread.
use crate::native::Apartment;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::core::{Error, Interface, Result, GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOTIMPL, GENERIC_WRITE};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, ReplaceFileW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    REPLACEFILE_IGNORE_MERGE_ERRORS,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// Decodes `source` (a single-frame PNG / BMP / TIFF / GIF), rotates it by `turns`
/// clockwise quarter turns and writes the same container format to `dest` with the
/// same pixel format (and palette). Multi-frame images and encoders that would change
/// the pixel format are refused (`E_NOTIMPL`) instead of losing data.
pub fn reencode_rotated(source: &[u8], turns: u8, dest: &Path) -> Result<()> {
    let option = match turns % 4 {
        1 => WICBitmapTransformRotate90,
        2 => WICBitmapTransformRotate180,
        3 => WICBitmapTransformRotate270,
        _ => return Err(Error::from(E_INVALIDARG)),
    };
    let _apartment = Apartment::initialize()?;
    // SAFETY: every COM object below lives in this function on this thread's apartment and
    // is dropped before the apartment guard; `source` and the path buffer outlive the calls.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let input = wic.CreateStream()?;
        input.InitializeFromMemory(source)?;
        let decoder =
            wic.CreateDecoderFromStream(&input, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        if decoder.GetFrameCount()? != 1 {
            return Err(Error::new(E_NOTIMPL, "multi-frame image"));
        }
        let container: GUID = decoder.GetContainerFormat()?;
        let frame = decoder.GetFrame(0)?;
        let rotator = wic.CreateBitmapFlipRotator()?;
        rotator.Initialize(&frame, option)?;
        let (mut width, mut height) = (0, 0);
        rotator.GetSize(&mut width, &mut height)?;
        let original = frame.GetPixelFormat()?;
        let path = wide(dest);
        let output = wic.CreateStream()?;
        output.InitializeFromFilename(PCWSTR(path.as_ptr()), GENERIC_WRITE.0)?;
        let encoder = wic.CreateEncoder(&container, std::ptr::null())?;
        encoder.Initialize(&output, WICBitmapEncoderNoCache)?;
        let mut target = None;
        let mut options = None;
        encoder.CreateNewFrame(&mut target, &mut options)?;
        let target = target.ok_or_else(|| Error::from(E_FAIL))?;
        target.Initialize(options.as_ref())?;
        target.SetSize(width, height)?;
        let mut format = original;
        target.SetPixelFormat(&mut format)?;
        if format != original {
            return Err(Error::new(E_NOTIMPL, "encoder changes the pixel format"));
        }
        let palette = wic.CreatePalette()?;
        if frame.CopyPalette(&palette).is_ok() {
            target.SetPalette(&palette)?;
        }
        let source: IWICBitmapSource = rotator.cast()?;
        target.WriteSource(&source, std::ptr::null())?;
        target.Commit()?;
        encoder.Commit()?;
        output.Commit(windows::Win32::System::Com::STGC_DEFAULT)?;
    }
    Ok(())
}

/// Replaces `original` with `replacement` (same folder) keeping the original's attributes,
/// ACL and creation time (`ReplaceFileW`); falls back to a write-through move.
pub fn replace(original: &Path, replacement: &Path) -> Result<()> {
    let (a, b) = (
        HSTRING::from(original.as_os_str()),
        HSTRING::from(replacement.as_os_str()),
    );
    // SAFETY: NUL-terminated paths live across the synchronous calls; no backup file.
    unsafe {
        if ReplaceFileW(
            &a,
            &b,
            PCWSTR::null(),
            REPLACEFILE_IGNORE_MERGE_ERRORS,
            None,
            None,
        )
        .is_ok()
        {
            return Ok(());
        }
        MoveFileExW(&b, &a, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)
    }
}
