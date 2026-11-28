//! Quick Look "save rotation" (M6.5): lossless WIC re-encode for PNG / BMP / TIFF / GIF and
//! the atomic replace of the original. The JPEG path patches EXIF bytes (oriel-preview) and
//! only uses [`replace`] from here. Called on a short-lived background thread.
use crate::native::Apartment;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::core::{w, Error, Interface, Result, GUID, HSTRING, PCWSTR, PROPVARIANT};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOTIMPL, GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, ReplaceFileW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    REPLACEFILE_IGNORE_MERGE_ERRORS,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// A D4 transform: `flip` (horizontal mirror) is applied first, then `turns` clockwise
/// quarter turns. EXIF / TIFF orientation tags and Quick Look rotation compose in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transform {
    pub turns: u8,
    pub flip: bool,
}

impl Transform {
    /// The transform that turns raw pixels into the displayed image for orientation 1–8.
    pub fn from_orientation(orientation: u16) -> Self {
        let (turns, flip) = match orientation {
            2 => (0, true),
            3 => (2, false),
            4 => (2, true),
            5 => (3, true),
            6 => (1, false),
            7 => (1, true),
            8 => (3, false),
            _ => (0, false),
        };
        Self { turns, flip }
    }

    /// `self` followed by `next` (a mirror after a rotation reverses that rotation).
    pub fn then(self, next: Self) -> Self {
        let turns = if next.flip {
            (4 - self.turns % 4) % 4
        } else {
            self.turns % 4
        };
        Self {
            turns: (turns + next.turns) % 4,
            flip: self.flip ^ next.flip,
        }
    }
}

const ORIENTATION: [PCWSTR; 2] = [w!("/ifd/{ushort=274}"), w!("/app1/ifd/{ushort=274}")];

fn orientation(frame: &IWICBitmapFrameDecode) -> u16 {
    // SAFETY: frame and reader live on this thread's apartment for the call.
    let Ok(reader) = (unsafe { frame.GetMetadataQueryReader() }) else {
        return 1;
    };
    for query in ORIENTATION {
        let mut value = PROPVARIANT::default();
        // SAFETY: constant query and a live PROPVARIANT owned by this frame.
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

fn rotate_option(turns: u8) -> WICBitmapTransformOptions {
    match turns % 4 {
        1 => WICBitmapTransformRotate90,
        2 => WICBitmapTransformRotate180,
        3 => WICBitmapTransformRotate270,
        _ => WICBitmapTransformRotate0,
    }
}

/// Frames in an image file (animated GIF / multi-page TIFF > 1). Header and directory
/// only, no pixel decode (PR-10: the preview worker hides "save rotation" for those).
pub fn frame_count(path: &Path) -> Result<u32> {
    // The preview worker may already be in an apartment (STA or MTA); WIC works in either.
    let _apartment = Apartment::initialize().ok();
    let name = HSTRING::from(path.as_os_str());
    // SAFETY: COM objects stay in this function on this thread's apartment.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = wic.CreateDecoderFromFilename(
            &name,
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?;
        decoder.GetFrameCount()
    }
}

/// Decodes `source` (a single-frame PNG / BMP / TIFF / GIF), applies its orientation tag
/// and then `turns` clockwise quarter turns, and writes the same container format to `dest`
/// with the same pixel format (and palette) and orientation 1 (PR-8). PNG / TIFF metadata
/// blocks, colour profiles and resolution are carried over best effort (PR-9). Multi-frame
/// images and encoders that would change the pixel format are refused (`E_NOTIMPL`)
/// instead of losing data.
pub fn reencode_rotated(source: &[u8], turns: u8, dest: &Path) -> Result<()> {
    if turns.is_multiple_of(4) {
        return Err(Error::from(E_INVALIDARG));
    }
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
        let transform = Transform::from_orientation(orientation(&frame)).then(Transform {
            turns: turns % 4,
            flip: false,
        });
        // Two steps (mirror, then rotate) keep the order explicit.
        let mut rotated: IWICBitmapSource = frame.cast()?;
        if transform.flip {
            let mirror = wic.CreateBitmapFlipRotator()?;
            mirror.Initialize(&rotated, WICBitmapTransformFlipHorizontal)?;
            rotated = mirror.cast()?;
        }
        if transform.turns != 0 {
            let rotator = wic.CreateBitmapFlipRotator()?;
            rotator.Initialize(&rotated, rotate_option(transform.turns))?;
            rotated = rotator.cast()?;
        }
        let (mut width, mut height) = (0, 0);
        rotated.GetSize(&mut width, &mut height)?;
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
        copy_metadata(&wic, &frame, &target, container, transform.turns % 2 == 1);
        target.WriteSource(&rotated, std::ptr::null())?;
        target.Commit()?;
        encoder.Commit()?;
        output.Commit(windows::Win32::System::Com::STGC_DEFAULT)?;
    }
    Ok(())
}

/// PR-9, best effort: PNG text / time / gamma chunks and TIFF tags (metadata blocks; GIF
/// blocks carry frame geometry and are not copied), colour profiles and resolution —
/// swapped for a quarter turn — then orientation 1.
fn copy_metadata(
    wic: &IWICImagingFactory,
    frame: &IWICBitmapFrameDecode,
    target: &IWICBitmapFrameEncode,
    container: GUID,
    swap: bool,
) {
    // SAFETY: all objects belong to the calling thread's apartment and outlive these calls.
    unsafe {
        let blocks = container == GUID_ContainerFormatPng || container == GUID_ContainerFormatTiff;
        if blocks {
            if let (Ok(reader), Ok(writer)) = (
                frame.cast::<IWICMetadataBlockReader>(),
                target.cast::<IWICMetadataBlockWriter>(),
            ) {
                let _ = writer.InitializeFromBlockReader(&reader);
            }
        }
        let mut count = 0;
        if frame.GetColorContexts(&mut [], &mut count).is_ok() && count > 0 {
            let mut contexts: Vec<Option<IWICColorContext>> =
                (0..count).map(|_| wic.CreateColorContext().ok()).collect();
            if contexts.iter().all(Option::is_some)
                && frame.GetColorContexts(&mut contexts, &mut count).is_ok()
            {
                let _ = target.SetColorContexts(&contexts[..count as usize]);
            }
        }
        let (mut x, mut y) = (0.0, 0.0);
        if frame.GetResolution(&mut x, &mut y).is_ok() && x > 0.0 && y > 0.0 {
            let (x, y) = if swap { (y, x) } else { (x, y) };
            let _ = target.SetResolution(x, y);
        }
        if !blocks {
            return;
        }
        let Ok(writer) = target.GetMetadataQueryWriter() else {
            return;
        };
        // Copied blocks still hold the source's values: swap the resolution pair and reset
        // the orientation where present.
        if swap {
            for [a, b] in [
                [w!("/pHYs/PixelsPerUnitX"), w!("/pHYs/PixelsPerUnitY")],
                [w!("/ifd/{ushort=282}"), w!("/ifd/{ushort=283}")],
            ] {
                let (mut va, mut vb) = (PROPVARIANT::default(), PROPVARIANT::default());
                if writer.GetMetadataByName(a, &mut va).is_ok()
                    && writer.GetMetadataByName(b, &mut vb).is_ok()
                {
                    let _ = writer.SetMetadataByName(a, &vb);
                    let _ = writer.SetMetadataByName(b, &va);
                }
            }
        }
        for query in ORIENTATION {
            let mut value = PROPVARIANT::default();
            if writer.GetMetadataByName(query, &mut value).is_ok() {
                let _ = writer.SetMetadataByName(query, &PROPVARIANT::from(1u16));
            }
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use windows::Win32::System::Com::STGC_DEFAULT;

    const ROT: [Transform; 4] = [
        Transform {
            turns: 0,
            flip: false,
        },
        Transform {
            turns: 1,
            flip: false,
        },
        Transform {
            turns: 2,
            flip: false,
        },
        Transform {
            turns: 3,
            flip: false,
        },
    ];

    /// Reference: mirror (if `flip`), then `turns` clockwise quarter turns of a w × h grid.
    fn apply(t: Transform, w: usize, h: usize, px: &[u32]) -> (usize, usize, Vec<u32>) {
        let (mut w, mut h, mut px) = (w, h, px.to_vec());
        if t.flip {
            let old = px.clone();
            for y in 0..h {
                for x in 0..w {
                    px[y * w + x] = old[y * w + (w - 1 - x)];
                }
            }
        }
        for _ in 0..t.turns {
            // Clockwise: old (x, y) lands at (h - 1 - y, x) in the h × w result.
            let old = px.clone();
            let (nw, nh) = (h, w);
            for ny in 0..nh {
                for nx in 0..nw {
                    px[ny * nw + nx] = old[(h - 1 - nx) * w + ny];
                }
            }
            (w, h) = (nw, nh);
        }
        (w, h, px)
    }

    fn all() -> Vec<Transform> {
        (0..8)
            .map(|i| Transform {
                turns: i % 4,
                flip: i >= 4,
            })
            .collect()
    }

    #[test]
    fn composition_matches_applying_one_after_the_other() {
        let px: Vec<u32> = (0..6).collect();
        for a in all() {
            for b in all() {
                let (w, h, once) = apply(a, 3, 2, &px);
                let expected = apply(b, w, h, &once);
                assert_eq!(apply(a.then(b), 3, 2, &px), expected, "{a:?} then {b:?}");
            }
        }
    }

    #[test]
    fn orientation_table_matches_exif() {
        // 2 × 1 image [A, B]: orientation 6 shows A above B (rotate 90° CW).
        let px = [10, 20];
        assert_eq!(
            apply(Transform::from_orientation(6), 2, 1, &px),
            (1, 2, vec![10, 20])
        );
        assert_eq!(
            apply(Transform::from_orientation(8), 2, 1, &px),
            (1, 2, vec![20, 10])
        );
        assert_eq!(
            apply(Transform::from_orientation(2), 2, 1, &px),
            (2, 1, vec![20, 10])
        );
        assert_eq!(
            apply(Transform::from_orientation(3), 2, 1, &px),
            (2, 1, vec![20, 10])
        );
        // 5 = transpose, 7 = transverse (2 × 2 grid [a b; c d]).
        let grid = [1, 2, 3, 4];
        assert_eq!(
            apply(Transform::from_orientation(5), 2, 2, &grid).2,
            vec![1, 3, 2, 4]
        );
        assert_eq!(
            apply(Transform::from_orientation(7), 2, 2, &grid).2,
            vec![4, 2, 3, 1]
        );
        assert_eq!(Transform::from_orientation(0), ROT[0]);
        assert_eq!(Transform::from_orientation(9), ROT[0]);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../build/rotate-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let _ = std::fs::remove_file(&path);
        path
    }

    struct Image {
        width: u32,
        height: u32,
        pixels: Vec<u32>,
        orientation: u16,
        dpi: (f64, f64),
        text: Option<String>,
    }

    /// One 32bpp BGRA frame per entry of `frames`, with optional orientation / text.
    fn encode(
        path: &Path,
        container: &GUID,
        frames: usize,
        px: &[u32],
        orientation: Option<u16>,
        dpi: (f64, f64),
    ) {
        let _apartment = Apartment::initialize().unwrap();
        let name = wide(path);
        // SAFETY: test-local COM objects on this thread's apartment.
        unsafe {
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
            let stream = wic.CreateStream().unwrap();
            stream
                .InitializeFromFilename(PCWSTR(name.as_ptr()), GENERIC_WRITE.0)
                .unwrap();
            let encoder = wic.CreateEncoder(container, std::ptr::null()).unwrap();
            encoder
                .Initialize(&stream, WICBitmapEncoderNoCache)
                .unwrap();
            for _ in 0..frames {
                let (mut frame, mut options) = (None, None);
                encoder.CreateNewFrame(&mut frame, &mut options).unwrap();
                let frame = frame.unwrap();
                frame.Initialize(options.as_ref()).unwrap();
                frame.SetSize(3, 2).unwrap();
                let mut format = GUID_WICPixelFormat32bppBGRA;
                frame.SetPixelFormat(&mut format).unwrap();
                assert_eq!(format, GUID_WICPixelFormat32bppBGRA);
                frame.SetResolution(dpi.0, dpi.1).unwrap();
                let writer = frame.GetMetadataQueryWriter().unwrap();
                if let Some(o) = orientation {
                    writer
                        .SetMetadataByName(w!("/ifd/{ushort=274}"), &PROPVARIANT::from(o))
                        .unwrap();
                }
                let bytes: Vec<u8> = px.iter().flat_map(|p| p.to_le_bytes()).collect();
                frame.WritePixels(2, 12, &bytes).unwrap();
                frame.Commit().unwrap();
            }
            encoder.Commit().unwrap();
            stream.Commit(STGC_DEFAULT).unwrap();
        }
    }

    fn decode(path: &Path) -> Image {
        let _apartment = Apartment::initialize().unwrap();
        let name = HSTRING::from(path.as_os_str());
        // SAFETY: test-local COM objects on this thread's apartment.
        unsafe {
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
            let decoder = wic
                .CreateDecoderFromFilename(&name, None, GENERIC_READ, WICDecodeMetadataCacheOnLoad)
                .unwrap();
            let frame = decoder.GetFrame(0).unwrap();
            let (mut width, mut height) = (0, 0);
            frame.GetSize(&mut width, &mut height).unwrap();
            assert_eq!(
                frame.GetPixelFormat().unwrap(),
                GUID_WICPixelFormat32bppBGRA
            );
            let mut bytes = vec![0u8; (width * height * 4) as usize];
            frame
                .CopyPixels(std::ptr::null(), width * 4, &mut bytes)
                .unwrap();
            let pixels = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| u32::from_le_bytes(*c))
                .collect();
            let (mut x, mut y) = (0.0, 0.0);
            frame.GetResolution(&mut x, &mut y).unwrap();
            let text = frame.GetMetadataQueryReader().ok().and_then(|reader| {
                let mut value = PROPVARIANT::default();
                reader
                    .GetMetadataByName(w!("/tEXt/{str=Comment}"), &mut value)
                    .ok()
                    .map(|()| value.to_string())
            });
            Image {
                width,
                height,
                pixels,
                orientation: orientation(&frame),
                dpi: (x, y),
                text,
            }
        }
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    /// Inserts a `tEXt` chunk right after IHDR (signature 8 + IHDR 25 bytes).
    fn with_text(png: &[u8], keyword: &str, text: &str) -> Vec<u8> {
        let mut body = b"tEXt".to_vec();
        body.extend_from_slice(keyword.as_bytes());
        body.push(0);
        body.extend_from_slice(text.as_bytes());
        let mut chunk = ((body.len() - 4) as u32).to_be_bytes().to_vec();
        chunk.extend_from_slice(&body);
        chunk.extend_from_slice(&crc32(&body).to_be_bytes());
        let mut out = png[..33].to_vec();
        out.extend_from_slice(&chunk);
        out.extend_from_slice(&png[33..]);
        out
    }

    /// Distinct opaque BGRA pixels of a 3 × 2 image.
    fn pixels() -> Vec<u32> {
        (0..6)
            .map(|i| 0xFF00_0000 | (i * 0x0010_2030 + 0x0001_0203))
            .collect()
    }

    #[test]
    fn tiff_orientation_is_applied_then_reset() {
        let px = pixels();
        for orientation in [1, 2, 5, 6, 8] {
            let source = scratch(&format!("o{orientation}.tif"));
            encode(
                &source,
                &GUID_ContainerFormatTiff,
                1,
                &px,
                Some(orientation),
                (96.0, 96.0),
            );
            let bytes = std::fs::read(&source).unwrap();
            for turns in 1..=3u8 {
                let dest = scratch(&format!("o{orientation}-t{turns}.tif"));
                reencode_rotated(&bytes, turns, &dest).unwrap();
                let image = decode(&dest);
                let t = Transform::from_orientation(orientation).then(ROT[turns as usize]);
                let (w, h, expected) = apply(t, 3, 2, &px);
                assert_eq!(
                    (image.width as usize, image.height as usize),
                    (w, h),
                    "size o{orientation} t{turns}"
                );
                assert_eq!(image.pixels, expected, "pixels o{orientation} t{turns}");
                assert_eq!(image.orientation, 1, "orientation o{orientation} t{turns}");
            }
        }
    }

    #[test]
    fn png_resolution_swaps_and_text_survives() {
        let px = pixels();
        let source = scratch("meta.png");
        encode(
            &source,
            &GUID_ContainerFormatPng,
            1,
            &px,
            None,
            (72.0, 150.0),
        );
        let bytes = with_text(&std::fs::read(&source).unwrap(), "Comment", "oriel");
        std::fs::write(&source, &bytes).unwrap();
        let original = decode(&source);
        assert!(
            original
                .text
                .as_deref()
                .is_some_and(|t| t.contains("oriel")),
            "{:?}",
            original.text
        );
        let dest = scratch("meta-t1.png");
        reencode_rotated(&bytes, 1, &dest).unwrap();
        let image = decode(&dest);
        assert_eq!((image.width, image.height), (2, 3));
        assert!(
            (image.dpi.0 - 150.0).abs() < 1.0 && (image.dpi.1 - 72.0).abs() < 1.0,
            "{:?}",
            image.dpi
        );
        assert_eq!(image.text, original.text);
        let dest = scratch("meta-t2.png");
        reencode_rotated(&bytes, 2, &dest).unwrap();
        let image = decode(&dest);
        assert!(
            (image.dpi.0 - 72.0).abs() < 1.0 && (image.dpi.1 - 150.0).abs() < 1.0,
            "{:?}",
            image.dpi
        );
    }

    #[test]
    fn frame_count_sees_multi_page_tiff() {
        let px = pixels();
        let single = scratch("one.tif");
        encode(
            &single,
            &GUID_ContainerFormatTiff,
            1,
            &px,
            None,
            (96.0, 96.0),
        );
        let multi = scratch("two.tif");
        encode(
            &multi,
            &GUID_ContainerFormatTiff,
            2,
            &px,
            None,
            (96.0, 96.0),
        );
        assert_eq!(frame_count(&single).unwrap(), 1);
        assert_eq!(frame_count(&multi).unwrap(), 2);
        let bytes = std::fs::read(&multi).unwrap();
        assert!(reencode_rotated(&bytes, 1, &scratch("two-t1.tif")).is_err());
    }
}
