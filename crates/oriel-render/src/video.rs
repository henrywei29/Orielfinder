//! CPU frames from the media worker, uploaded into a UI-owned D2D bitmap.
use super::*;
use std::sync::{atomic::AtomicU64, Mutex};

impl Gfx {
    pub fn open_video(&self, surface: Arc<VideoSurface>) -> Result<VideoBitmap> {
        let (Some(dc), Some(device)) = (&self.resources.dc, &self.resources.d2d) else {
            return Err(Error::from_hresult(E_FAIL));
        };
        let [width, height] = surface.size;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        // SAFETY: the context is UI-owned and all bitmap properties are initialized.
        let bitmap = unsafe { dc.CreateBitmap(D2D_SIZE_U { width, height }, None, 0, &props)? };
        Ok(VideoBitmap {
            surface,
            bitmap,
            device: device.clone(),
            copied: 0,
            #[cfg(not(feature = "release"))]
            pixel: None,
        })
    }

    pub fn owns_video_bitmap(&self, video: &VideoBitmap) -> bool {
        self.resources.d2d.as_ref() == Some(&video.device)
    }
}

pub struct VideoSurface {
    pub size: [u32; 2],
    stride: u32,
    sequence: AtomicU64,
    latest: Mutex<VideoFrame>,
    #[cfg(not(feature = "release"))]
    sample: bool,
}

struct VideoFrame {
    bytes: Vec<u8>,
    #[cfg(not(feature = "release"))]
    pixel: Option<[u8; 4]>,
}

impl VideoSurface {
    pub fn new(size: [u32; 2], _sample: bool) -> Result<Self> {
        let stride = size[0]
            .checked_mul(4)
            .filter(|&n| n != 0)
            .ok_or_else(invalid_frame)?;
        let len = (stride as usize)
            .checked_mul(size[1] as usize)
            .filter(|&n| n != 0 && n <= isize::MAX as usize)
            .ok_or_else(invalid_frame)?;
        Ok(Self {
            size,
            stride,
            sequence: AtomicU64::new(0),
            latest: Mutex::new(VideoFrame {
                bytes: vec![0; len],
                #[cfg(not(feature = "release"))]
                pixel: None,
            }),
            #[cfg(not(feature = "release"))]
            sample: _sample,
        })
    }

    /// The producer fills its reusable slot before briefly locking the published slot.
    pub fn publish(&self, back: &mut Vec<u8>, rows: VideoRows<'_>, rotation: u32) {
        back.resize(self.stride as usize * self.size[1] as usize, 0);
        rows.copy_to(back, self.size, rotation);
        #[cfg(not(feature = "release"))]
        let pixel = self.sample.then(|| {
            let [x, y] = self.size.map(|side| (side / 2) as usize);
            let center = y * self.stride as usize + x * 4;
            [
                back[center],
                back[center + 1],
                back[center + 2],
                back[center + 3],
            ]
        });
        let mut latest = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::swap(&mut latest.bytes, back);
        #[cfg(not(feature = "release"))]
        {
            latest.pixel = pixel;
        }
        self.sequence.fetch_add(1, Ordering::Release);
    }
}

fn invalid_frame() -> Error {
    Error::from_hresult(E_INVALIDARG)
}

/// A validated view into locked RGB32 bytes. 'first' locates the top displayed row.
pub struct VideoRows<'a> {
    bytes: &'a [u8],
    first: usize,
    stride: isize,
    size: [u32; 2],
}

impl<'a> VideoRows<'a> {
    pub fn new(bytes: &'a [u8], first: usize, stride: i32, size: [u32; 2]) -> Result<Self> {
        let [w, h] = size;
        let row = (w as usize).checked_mul(4).ok_or_else(invalid_frame)?;
        let stride = stride as isize;
        let first = isize::try_from(first).map_err(|_| invalid_frame())?;
        let last = stride
            .checked_mul(h.saturating_sub(1) as isize)
            .and_then(|n| first.checked_add(n))
            .ok_or_else(invalid_frame)?;
        if w == 0
            || h == 0
            || stride.unsigned_abs() < row
            || first.min(last) < 0
            || (first.max(last) as usize).saturating_add(row) > bytes.len()
        {
            return Err(invalid_frame());
        }
        Ok(Self {
            bytes,
            first: first as usize,
            stride,
            size,
        })
    }

    fn offset(&self, x: usize, y: usize) -> usize {
        (self.first as isize + self.stride * y as isize) as usize + x * 4
    }

    fn copy_to(&self, out: &mut [u8], size: [u32; 2], rotation: u32) {
        let [w, h] = self.size.map(|n| n as usize);
        let [tw, th] = size.map(|n| n as usize);
        if rotation == 0 && self.size == size {
            for (y, dest) in out.chunks_exact_mut(w * 4).enumerate() {
                let start = self.offset(0, y);
                dest.copy_from_slice(&self.bytes[start..start + w * 4]);
                for alpha in dest.iter_mut().skip(3).step_by(4) {
                    *alpha = 255;
                }
            }
            return;
        }
        let (dw, dh) = if matches!(rotation, 90 | 270) {
            (h, w)
        } else {
            (w, h)
        };
        let center = |i: usize, native: usize, target: usize| {
            (((2 * i as u64 + 1) * native as u64) / (2 * target as u64)) as usize
        };
        let step = dw / tw;
        let fraction = dw % tw * 2;
        let denominator = tw * 2;
        for (y, dest) in out.chunks_exact_mut(tw * 4).enumerate() {
            let sy = center(y, dh, th);
            let mut sx = dw / denominator;
            let mut remainder = dw % denominator;
            for pixel in dest.as_chunks_mut::<4>().0 {
                let (x, y) = match rotation {
                    90 => (sy, h - 1 - sx),
                    180 => (w - 1 - sx, h - 1 - sy),
                    270 => (w - 1 - sy, sx),
                    _ => (sx, sy),
                };
                let start = self.offset(x, y);
                pixel[..3].copy_from_slice(&self.bytes[start..start + 3]);
                pixel[3] = 255;
                sx += step;
                remainder += fraction;
                if remainder >= denominator {
                    sx += 1;
                    remainder -= denominator;
                }
            }
        }
    }
}

pub struct VideoBitmap {
    surface: Arc<VideoSurface>,
    bitmap: ID2D1Bitmap1,
    device: ID2D1Device,
    copied: u64,
    #[cfg(not(feature = "release"))]
    pixel: Option<[u8; 4]>,
}

impl VideoBitmap {
    pub fn size(&self) -> [u32; 2] {
        self.surface.size
    }

    pub fn sequence(&self) -> u64 {
        self.copied
    }

    pub fn matches(&self, surface: &Arc<VideoSurface>) -> bool {
        Arc::ptr_eq(&self.surface, surface)
    }

    pub fn update(&mut self) -> Result<()> {
        let s = &self.surface;
        if s.sequence.load(Ordering::Acquire) == self.copied {
            return Ok(());
        }
        let Ok(frame) = s.latest.try_lock() else {
            return Ok(());
        };
        // SAFETY: this UI-owned bitmap has the same format, stride and dimensions as
        // the published bytes, which stay alive and immutable through the copy.
        unsafe {
            self.bitmap
                .CopyFromMemory(None, frame.bytes.as_ptr().cast(), s.stride)?
        };
        self.copied = s.sequence.load(Ordering::Acquire);
        #[cfg(not(feature = "release"))]
        {
            self.pixel = frame.pixel;
        }
        Ok(())
    }

    #[cfg(not(feature = "release"))]
    pub fn pixel(&self) -> Option<[u8; 4]> {
        self.pixel
    }
}

impl Frame<'_> {
    pub fn video(&self, video: &VideoBitmap, dest: [f32; 4]) -> bool {
        if video.sequence() == 0 {
            return false;
        }
        // SAFETY: the bitmap and context belong to the same UI-owned render device.
        unsafe {
            self.dc.DrawBitmap(
                &video.bitmap,
                Some(&rect(dest)),
                1.0,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            )
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_padded_rows_with_either_stride_and_forces_opaque_alpha() {
        let top = [1, 2, 3, 0, 4, 5, 6, 9, 0, 0, 0, 0];
        let bottom = [7, 8, 9, 0, 10, 11, 12, 5, 0, 0, 0, 0];
        let expected = [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255];
        let mut out = [0; 16];
        for (bytes, first, stride) in [
            ([top, bottom].concat(), 0, 12),
            ([bottom, top].concat(), 12, -12),
        ] {
            let rows = VideoRows::new(&bytes, first, stride, [2, 2]).unwrap();
            rows.copy_to(&mut out, [2, 2], 0);
            assert_eq!(out, expected);
        }
    }

    #[test]
    fn downsamples_and_rotates_in_display_order() {
        let bytes: Vec<_> = (0..16).flat_map(|i| [i, 0, 0, 0]).collect();
        let rows = VideoRows::new(&bytes, 0, 16, [4, 4]).unwrap();
        let mut out = [0; 16];
        rows.copy_to(&mut out, [2, 2], 0);
        assert_eq!(
            out,
            [5, 0, 0, 255, 7, 0, 0, 255, 13, 0, 0, 255, 15, 0, 0, 255]
        );
        let bytes = [1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 4, 0, 0, 0];
        let rows = VideoRows::new(&bytes, 0, 8, [2, 2]).unwrap();
        rows.copy_to(&mut out, [2, 2], 90);
        assert_eq!(
            out,
            [3, 0, 0, 255, 1, 0, 0, 255, 4, 0, 0, 255, 2, 0, 0, 255]
        );
        assert!(VideoRows::new(&bytes, 0, -8, [2, 2]).is_err());
    }
}
