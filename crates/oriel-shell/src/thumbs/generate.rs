//! Worker-side thumbnail generator used by `oriel-thumbhost` (spec 13 § 缩略图生成（worker 内部）).
//! Not an application API. One `Generator` per STA thread; it must be dropped on that thread.
use super::{psd, wic, ThumbBitmap, ThumbSize};
use crate::native::Apartment;
use std::path::Path;
use windows::core::Result;

pub struct Generator {
    // Field order matters: COM objects drop before the apartment is uninitialized.
    native: wic::Native,
    _apartment: Apartment,
}

impl Generator {
    /// Initializes an STA on the calling thread.
    pub fn new() -> Result<Self> {
        let apartment = Apartment::initialize()?;
        Ok(Self {
            native: wic::Native::new()?,
            _apartment: apartment,
        })
    }

    /// Embedded preview (`.psd` / `.psb`, not for cloud-only files) → Windows thumbnail cache →
    /// (unless cloud-only) Shell generation. Returns the bitmap and whether EXIF orientation is
    /// baked in (Shell thumbnails are upright; embedded previews ignore EXIF).
    pub fn generate(
        &self,
        path: &Path,
        size_px: u32,
        cloud_only: bool,
        apply_exif: bool,
    ) -> Option<(ThumbBitmap, bool)> {
        let size = ThumbSize::for_pixels(size_px);
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !cloud_only && (ext == "psd" || ext == "psb") {
            let preview = std::fs::File::open(path)
                .ok()
                .and_then(|f| psd::embedded_jpeg(&mut std::io::BufReader::new(f)));
            if let Some(jpeg) = preview {
                if let Ok(bitmap) = self.native.decode_memory(&jpeg, size) {
                    return Some((bitmap, false));
                }
            }
        }
        if let Ok(bitmap) = self.native.shell(path, size, true) {
            return Some((bitmap, apply_exif));
        }
        if cloud_only {
            return None;
        }
        self.native
            .shell(path, size, false)
            .ok()
            .map(|b| (b, apply_exif))
    }
}
