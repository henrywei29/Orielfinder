//! A persistent software HEVC decoder (Media Foundation MFT, one per STA thread) for the
//! intra-coded items of HEIF files. WIC's HEIF codec builds a new decoder for every file
//! (~30–50 ms of setup, serialized process-wide: 176 items take ~4.5 s at 2, 4 or 8 threads);
//! keeping one decoder per thread decodes a thumbnail item in ~3–6 ms and scales with
//! threads. No interface leaves the thread that created it.
use super::heif::Yuv;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};
use windows::core::{Error, Interface, Result, GUID, HRESULT};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;

static NO_DECODER: AtomicBool = AtomicBool::new(false);
// Serialize discovery so a batch of STA threads cannot all enumerate a missing extension.
static DECODER_LOOKUP: Mutex<()> = Mutex::new(());
static MF_USERS: Mutex<usize> = Mutex::new(0);

pub(super) fn no_decoder() -> bool {
    #[cfg(test)]
    if let Some(value) = NO_DECODER_OVERRIDE.with(std::cell::Cell::get) {
        return value;
    }
    NO_DECODER.load(Ordering::Relaxed)
}

pub(super) fn no_decoder_error() -> Error {
    Error::from_hresult(MF_E_TOPO_CODEC_NOT_FOUND)
}

#[cfg(test)]
thread_local! {
    static NO_DECODER_OVERRIDE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    static ENUMERATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn enumeration_count_for_tests() -> usize {
    ENUMERATIONS.with(std::cell::Cell::get)
}

/// Overrides only this test thread; the guard restores the previous state even on panic.
#[cfg(test)]
pub(super) fn force_no_decoder_for_tests(value: bool) -> impl Drop {
    struct Restore(Option<bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            NO_DECODER_OVERRIDE.with(|slot| slot.set(self.0));
        }
    }
    Restore(NO_DECODER_OVERRIDE.with(|slot| slot.replace(Some(value))))
}

/// Decoder output layouts this module converts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// 8-bit 4:2:0: Y plane, then interleaved UV at half resolution.
    Nv12,
    /// 10-bit 4:2:0 in 16-bit little-endian words (value in the high 10 bits), NV12 layout.
    P010,
    /// 10-bit 4:4:4 packed: U bits 0–9, Y 10–19, V 20–29 of a little-endian u32.
    Y410,
    /// 8-bit 4:4:4 packed bytes V, U, Y, A.
    Ayuv,
}

impl Format {
    fn of(subtype: GUID) -> Option<Self> {
        match subtype {
            s if s == MFVideoFormat_NV12 => Some(Self::Nv12),
            s if s == MFVideoFormat_P010 => Some(Self::P010),
            s if s == MFVideoFormat_Y410 => Some(Self::Y410),
            s if s == MFVideoFormat_AYUV => Some(Self::Ayuv),
            _ => None,
        }
    }
    /// Minimum bytes per row (of the Y plane for the planar formats).
    fn row_bytes(self, width: u32) -> usize {
        width as usize
            * match self {
                Self::Nv12 => 1,
                Self::P010 => 2,
                Self::Y410 | Self::Ayuv => 4,
            }
    }
    /// Total bytes of `height` rows at `stride` (plus the chroma plane for 4:2:0).
    fn total(self, stride: usize, height: u32) -> usize {
        let h = height as usize;
        match self {
            Self::Nv12 | Self::P010 => stride * (h + h.div_ceil(2)),
            Self::Y410 | Self::Ayuv => stride * h,
        }
    }
}

/// One decoded picture (decoder-aligned size; the item size is cropped on conversion).
pub struct Frame {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    /// Bytes per row (of the Y plane for the planar formats).
    pub stride: usize,
    pub data: Vec<u8>,
}

impl Frame {
    /// Row `row`, columns `0..width`, as 10-bit-scale (Y, U, V) samples.
    fn row(&self, row: usize, width: usize, out: &mut [[u16; 3]]) -> Option<()> {
        let s = self.stride;
        let h = self.height as usize;
        let out = out.get_mut(..width)?;
        match self.format {
            Format::Nv12 => {
                let y = self.data.get(row * s..row * s + width)?;
                let c0 = s * h + (row / 2) * s;
                let c = self.data.get(c0..c0 + width.div_ceil(2) * 2)?;
                for (x, px) in out.iter_mut().enumerate() {
                    let ci = x & !1;
                    *px = [
                        u16::from(y[x]) << 2,
                        u16::from(c[ci]) << 2,
                        u16::from(c[ci + 1]) << 2,
                    ];
                }
            }
            Format::P010 => {
                let word = |b: &[u8], i: usize| u16::from_le_bytes([b[2 * i], b[2 * i + 1]]) >> 6;
                let y = self.data.get(row * s..row * s + width * 2)?;
                let c0 = s * h + (row / 2) * s;
                let c = self.data.get(c0..c0 + width.div_ceil(2) * 4)?;
                for (x, px) in out.iter_mut().enumerate() {
                    let ci = x & !1;
                    *px = [word(y, x), word(c, ci), word(c, ci + 1)];
                }
            }
            Format::Y410 => {
                let r = self.data.get(row * s..row * s + width * 4)?;
                for (px, b) in out.iter_mut().zip(r.as_chunks::<4>().0) {
                    let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                    *px = [
                        ((v >> 10) & 0x3ff) as u16,
                        (v & 0x3ff) as u16,
                        ((v >> 20) & 0x3ff) as u16,
                    ];
                }
            }
            Format::Ayuv => {
                let r = self.data.get(row * s..row * s + width * 4)?;
                for (px, b) in out.iter_mut().zip(r.as_chunks::<4>().0) {
                    *px = [
                        u16::from(b[2]) << 2,
                        u16::from(b[1]) << 2,
                        u16::from(b[0]) << 2,
                    ];
                }
            }
        }
        Some(())
    }
}

struct Startup;
impl Startup {
    fn new() -> Result<Self> {
        let available = crate::media::media_platform_available();
        Self::retain(&mut crate::lock(&MF_USERS), available, || {
            // SAFETY: first live user under the process-wide mutex; paired with MFShutdown
            // when the last Startup token drops, after its MFT has been released.
            unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }
        })?;
        Ok(Self)
    }
    fn retain(
        users: &mut usize,
        available: bool,
        start: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        if !available {
            return Err(no_decoder_error());
        }
        if *users == 0 {
            start()?;
        }
        *users += 1;
        Ok(())
    }
    fn release(users: &mut usize, stop: impl FnOnce()) {
        *users -= 1;
        if *users == 0 {
            stop();
        }
    }
}
impl Drop for Startup {
    fn drop(&mut self) {
        Self::release(&mut crate::lock(&MF_USERS), || {
            // SAFETY: last live user under the same mutex; pairs the successful MFStartup.
            let _ = unsafe { MFShutdown() }; // No recovery during release.
        });
    }
}

/// The first synchronous software HEVC decoder MFT (Windows' HEVC Video Extensions).
fn find_decoder() -> Result<IMFTransform> {
    let _lookup = crate::lock(&DECODER_LOOKUP);
    if no_decoder() {
        return Err(no_decoder_error());
    }
    let base = MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT | MFT_ENUM_FLAG_SORTANDFILTER;
    discover_decoder(&NO_DECODER, |store| {
        decoder_for_flags(if store {
            base | MFT_ENUM_FLAG_UNTRUSTED_STOREMFT
        } else {
            base
        })
    })
}

/// Cache confirmed absence only. An enumeration/activation error such as out-of-memory
/// must leave future attempts (and other already working decoders) enabled.
fn discover_decoder<T>(
    missing: &AtomicBool,
    mut attempt: impl FnMut(bool) -> Result<Option<T>>,
) -> Result<T> {
    let mut transient = None;
    for store in [false, true] {
        match attempt(store) {
            Ok(Some(decoder)) => return Ok(decoder),
            Ok(None) => {}
            Err(error) if error.code() == MF_E_TOPO_CODEC_NOT_FOUND => {}
            Err(error) => transient = Some(error),
        }
    }
    if let Some(error) = transient {
        return Err(error);
    }
    missing.store(true, Ordering::Relaxed);
    Err(no_decoder_error())
}

fn decoder_for_flags(flags: MFT_ENUM_FLAG) -> Result<Option<IMFTransform>> {
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_HEVC,
    };
    let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    #[cfg(test)]
    ENUMERATIONS.with(|count| count.set(count.get() + 1));
    // SAFETY: valid in-pointers; on success `list` is a CoTaskMem array of `count` items.
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_DECODER,
            flags,
            Some(&input),
            None,
            &mut list,
            &mut count,
        )?;
    }
    if list.is_null() {
        return if count == 0 { Ok(None) } else { Err(fail()) };
    }
    // SAFETY: successful enumeration returned `count` initialized entries; all are taken below.
    let items = unsafe { std::slice::from_raw_parts_mut(list, count as usize) };
    let mut mft = None;
    let mut transient = None;
    for slot in items.iter_mut() {
        if let Some(activate) = slot.take() {
            if mft.is_none() {
                // SAFETY: live activation object on this STA; the returned MFT stays here.
                match unsafe { activate.ActivateObject::<IMFTransform>() } {
                    Ok(decoder) => mft = Some(decoder),
                    Err(error) if error.code() == MF_E_TOPO_CODEC_NOT_FOUND => {}
                    Err(error) => transient = Some(error),
                }
            }
        } else if mft.is_none() {
            transient = Some(fail()); // A malformed entry does not establish codec absence.
        }
    }
    // SAFETY: array allocated by MFTEnumEx; every entry was released above.
    unsafe { CoTaskMemFree(Some(list as *const _)) };
    match (mft, transient) {
        (Some(mft), _) => Ok(Some(mft)),
        (None, Some(error)) => Err(error),
        (None, None) => Ok(None),
    }
}

fn fail() -> Error {
    Error::from_hresult(E_FAIL)
}

fn is(error: &Error, code: HRESULT) -> bool {
    error.code() == code
}

/// Output type state after `SetOutputType`.
#[derive(Clone, Copy)]
struct Output {
    format: Format,
    width: u32,
    height: u32,
    /// Bytes per output sample buffer the MFT asked for; 0 when the MFT allocates.
    bytes: u32,
}

struct Mft {
    mft: IMFTransform,
    /// Input frame size of the current media type.
    size: Option<(u32, u32)>,
    out: Option<Output>,
}

/// One per STA thread; created lazily on the first HEIF item. Any decode error drops the
/// MFT; the next call creates a new one.
pub struct Decoder {
    mft: Option<Mft>,
    _mf: Startup,
}

impl Decoder {
    pub fn new() -> Result<Self> {
        if no_decoder() {
            return Err(no_decoder_error());
        }
        let mf = Startup::new()?;
        Ok(Self {
            mft: Some(Mft::new()?),
            _mf: mf,
        })
    }

    /// Decodes one intra-coded picture (Annex-B, parameter sets first) of `width`×`height`.
    pub fn decode(&mut self, annex_b: &[u8], width: u32, height: u32) -> Result<Frame> {
        let mut out = None;
        self.decode_all(
            1,
            width,
            height,
            |_| Ok(annex_b.to_vec()),
            |_, f| {
                out = Some(f);
                Ok(())
            },
        )?;
        out.ok_or_else(fail)
    }

    /// Decodes `count` equally sized intra pictures (grid tiles) in one stream: `picture(i)`
    /// supplies picture `i` (Annex-B), `frame(i, f)` receives it decoded, in input order.
    /// An error from either callback or the decoder ends the call.
    pub fn decode_all(
        &mut self,
        count: usize,
        width: u32,
        height: u32,
        picture: impl FnMut(usize) -> Result<Vec<u8>>,
        frame: impl FnMut(usize, Frame) -> Result<()>,
    ) -> Result<()> {
        if no_decoder() {
            return Err(no_decoder_error());
        }
        let mft = match &mut self.mft {
            Some(mft) => mft,
            slot => slot.insert(Mft::new()?),
        };
        let result = mft.decode_all(count, width, height, picture, frame);
        if result.is_err() {
            self.mft = None;
        }
        result
    }
}

impl Mft {
    fn new() -> Result<Self> {
        let mft = find_decoder()?;
        // SAFETY: live MFT attribute store on this thread. Both values are hints: the
        // decoder works without them.
        if let Ok(attributes) = unsafe { mft.GetAttributes() } {
            // One decode thread: the service already runs one decoder per STA thread. Without
            // this the HEVC decoder starts ~22 threads each (8 decoders: 187 threads, 276 MB
            // peak working set; with it: 36 threads, 177 MB, same speed). It has no ICodecAPI.
            // SAFETY: live attribute store in the decoder's STA; scalar hint, no retained pointer.
            let _ = unsafe { attributes.SetUINT32(&CODECAPI_AVDecNumWorkerThreads, 1) };
            // One picture in, one picture out.
            // SAFETY: same live STA attribute store and scalar hint.
            let _ = unsafe { attributes.SetUINT32(&MF_LOW_LATENCY, 1) };
        }
        Ok(Self {
            mft,
            size: None,
            out: None,
        })
    }

    fn set_types(&mut self, width: u32, height: u32) -> Result<()> {
        // SAFETY: all calls on this thread's live MFT / media types.
        unsafe {
            if self.size.is_some() {
                self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0)?;
            }
            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_HEVC)?;
            input.SetUINT64(
                &MF_MT_FRAME_SIZE,
                (u64::from(width) << 32) | u64::from(height),
            )?;
            self.mft.SetInputType(0, &input, 0)?;
        }
        self.size = Some((width, height));
        self.set_output()?;
        // SAFETY: live MFT.
        unsafe {
            self.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            self.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        }
        Ok(())
    }

    /// Selects the first offered output type this module converts (the decoder offers its
    /// native layout first: NV12 / P010 for 4:2:0, Y410 / AYUV for 4:4:4).
    fn set_output(&mut self) -> Result<()> {
        for i in 0..64 {
            // SAFETY: live MFT; the enumeration ends with an error.
            let ty = unsafe { self.mft.GetOutputAvailableType(0, i)? };
            // SAFETY: live media type.
            let Some(format) = unsafe { ty.GetGUID(&MF_MT_SUBTYPE) }
                .ok()
                .and_then(Format::of)
            else {
                continue;
            };
            // SAFETY: live MFT, type and attribute reads.
            unsafe {
                self.mft.SetOutputType(0, &ty, 0)?;
                let size = ty.GetUINT64(&MF_MT_FRAME_SIZE)?;
                let info = self.mft.GetOutputStreamInfo(0)?;
                let provides = (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0
                    | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0)
                    as u32;
                self.out = Some(Output {
                    format,
                    width: (size >> 32) as u32,
                    height: size as u32,
                    bytes: if info.dwFlags & provides != 0 {
                        0
                    } else {
                        info.cbSize.max(1)
                    },
                });
            }
            return Ok(());
        }
        Err(fail())
    }

    /// Starts a new stream for pictures of `width`×`height`. The input type is set only for
    /// the first stream: later size changes arrive in-band (new SPS → stream change).
    fn begin(&mut self, width: u32, height: u32) -> Result<()> {
        if self.size.is_some() {
            // SAFETY: live MFT.
            unsafe {
                self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0)?;
                self.mft
                    .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
            }
        } else {
            self.set_types(width, height)
        }
    }

    fn push(&mut self, annex_b: &[u8]) -> Result<()> {
        let len = u32::try_from(annex_b.len()).map_err(|_| fail())?;
        // SAFETY: a `len`-byte buffer, locked only for the copy; the sample owns the buffer.
        let sample = unsafe {
            let buffer = MFCreateMemoryBuffer(len)?;
            let mut ptr = std::ptr::null_mut();
            buffer.Lock(&mut ptr, None, None)?;
            std::ptr::copy_nonoverlapping(annex_b.as_ptr(), ptr, annex_b.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(len)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(0)?;
            sample.SetSampleDuration(1)?;
            sample
        };
        // SAFETY: live MFT and sample.
        unsafe { self.mft.ProcessInput(0, &sample, 0) }
    }

    /// Next decoded picture, `None` when the decoder needs more input.
    fn pull(&mut self) -> Result<Option<Frame>> {
        for _ in 0..4 {
            match self.output() {
                Ok(Some(f)) => return Ok(Some(f)),
                Ok(None) => self.set_output()?,
                Err(e) if is(&e, MF_E_TRANSFORM_NEED_MORE_INPUT) => return Ok(None),
                Err(e) => return Err(e),
            }
        }
        Err(fail())
    }

    /// Decodes `count` pictures in one stream (no drain between them), calling `frame` with
    /// each picture's index in input order.
    fn decode_all(
        &mut self,
        count: usize,
        width: u32,
        height: u32,
        mut picture: impl FnMut(usize) -> Result<Vec<u8>>,
        mut frame: impl FnMut(usize, Frame) -> Result<()>,
    ) -> Result<()> {
        self.begin(width, height)?;
        let mut done = 0;
        for i in 0..count {
            let data = picture(i)?;
            loop {
                match self.push(&data) {
                    Ok(()) => break,
                    Err(e) if is(&e, MF_E_NOTACCEPTING) => match self.pull()? {
                        Some(f) => {
                            frame(done, f)?;
                            done += 1;
                        }
                        None => return Err(e),
                    },
                    Err(e) => return Err(e),
                }
            }
            while let Some(f) = self.pull()? {
                frame(done, f)?;
                done += 1;
            }
        }
        // SAFETY: live MFT.
        unsafe { self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)? };
        while let Some(f) = self.pull()? {
            frame(done, f)?;
            done += 1;
        }
        if done == count {
            Ok(())
        } else {
            Err(fail())
        }
    }

    /// One `ProcessOutput`: `Some(frame)`, `None` on a stream (format) change, or the error.
    fn output(&mut self) -> Result<Option<Frame>> {
        let out = self.out.ok_or_else(fail)?;
        let sample = if out.bytes == 0 {
            None
        } else {
            // SAFETY: a fresh sample and buffer of the size the MFT asked for.
            unsafe {
                let s = MFCreateSample()?;
                s.AddBuffer(&MFCreateMemoryBuffer(out.bytes)?)?;
                Some(s)
            }
        };
        let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: std::mem::ManuallyDrop::new(sample),
            dwStatus: 0,
            pEvents: std::mem::ManuallyDrop::new(None),
        }];
        let mut status = 0;
        // SAFETY: one output descriptor; pSample / pEvents are reclaimed exactly once below.
        let result = unsafe { self.mft.ProcessOutput(0, &mut buffers, &mut status) };
        let [buffer] = buffers;
        let sample = std::mem::ManuallyDrop::into_inner(buffer.pSample);
        drop(std::mem::ManuallyDrop::into_inner(buffer.pEvents));
        match result {
            Ok(()) => {}
            Err(e) if is(&e, MF_E_TRANSFORM_STREAM_CHANGE) => return Ok(None),
            Err(e) => return Err(e),
        }
        let sample = sample.ok_or_else(fail)?;
        let min_row = out.format.row_bytes(out.width);
        // SAFETY: live sample; each buffer is locked only while it is copied, and the copied
        // range is checked against the locked length.
        let (stride, data) = unsafe {
            let buffer = sample.ConvertToContiguousBuffer()?;
            let mut copied = None;
            if let Ok(two) = buffer.cast::<IMF2DBuffer>() {
                let (mut scan0, mut pitch) = (std::ptr::null_mut(), 0i32);
                two.Lock2D(&mut scan0, &mut pitch)?;
                let length = two.GetContiguousLength().unwrap_or(0);
                let stride = usize::try_from(pitch).unwrap_or(0);
                let total = out.format.total(stride, out.height);
                if stride >= min_row && total <= length as usize {
                    copied = Some((stride, std::slice::from_raw_parts(scan0, total).to_vec()));
                }
                two.Unlock2D()?;
            }
            match copied {
                Some(c) => c,
                None => {
                    let (mut ptr, mut current) = (std::ptr::null_mut(), 0u32);
                    buffer.Lock(&mut ptr, None, Some(&mut current))?;
                    let total = out.format.total(min_row, out.height);
                    let data = (total <= current as usize)
                        .then(|| std::slice::from_raw_parts(ptr, total).to_vec());
                    buffer.Unlock()?;
                    (min_row, data.ok_or_else(fail)?)
                }
            }
        };
        Ok(Some(Frame {
            format: out.format,
            width: out.width,
            height: out.height,
            stride,
            data,
        }))
    }
}

/// Fixed-point YUV → RGB for 10-bit-scale samples (8-bit values × 4).
#[derive(Clone, Copy)]
struct Coefficients {
    y0: i32,
    cy: i32,
    crv: i32,
    cgu: i32,
    cgv: i32,
    cbu: i32,
}

impl Coefficients {
    fn new(yuv: Yuv) -> Self {
        let (kr, kb) = match yuv.matrix {
            // 2 = unspecified (VUI without colour description): WIC decodes it as BT.709.
            1 | 2 => (0.2126, 0.0722),
            9 | 10 => (0.2627, 0.0593),
            _ => (0.299, 0.114), // 5 / 6 (BT.601) and any other code
        };
        let kg = 1.0 - kr - kb;
        let (ys, cs) = if yuv.full_range {
            (1.0, 1.0)
        } else {
            (255.0 / 219.0, 255.0 / 224.0)
        };
        let f = |x: f64| (x * 1024.0).round() as i32;
        Self {
            y0: if yuv.full_range { 0 } else { 64 },
            cy: f(ys),
            crv: f(cs * 2.0 * (1.0 - kr)),
            cgu: f(cs * 2.0 * (1.0 - kb) * kb / kg),
            cgv: f(cs * 2.0 * (1.0 - kr) * kr / kg),
            cbu: f(cs * 2.0 * (1.0 - kb)),
        }
    }
    /// Sums of `n` 10-bit-scale samples → opaque BGRA.
    fn pixel(&self, sums: [u32; 4], out: &mut [u8]) {
        let n = sums[3].max(1);
        let avg = |s: u32| ((s + n / 2) / n) as i32;
        let y = (avg(sums[0]) - self.y0) * self.cy;
        let (u, v) = (avg(sums[1]) - 512, avg(sums[2]) - 512);
        // ×1024 coefficients on ×4 samples: shift by 12.
        let clamp = |x: i32| ((x + 2048) >> 12).clamp(0, 255) as u8;
        out[0] = clamp(y + self.cbu * u);
        out[1] = clamp(y - self.cgu * u - self.cgv * v);
        out[2] = clamp(y + self.crv * v);
        out[3] = 255;
    }
}

/// Size of a `width`×`height` area reduced by `k` (partial edge blocks count).
pub fn reduced(width: u32, height: u32, k: u32) -> (u32, u32) {
    (width.div_ceil(k.max(1)), height.div_ceil(k.max(1)))
}

/// Converts the top-left `width`×`height` of `frame` to opaque BGRA, averaging `k`×`k`
/// blocks (partial blocks at the right / bottom edge average the pixels present), into
/// `canvas` (`canvas_width` pixels per row, tightly packed) at block position `at`. Blocks
/// outside the canvas are skipped. `None` if the frame is smaller than the area, `k` is 0
/// or the frame data is short.
#[allow(clippy::too_many_arguments)] // Explicit source area, reduction and destination geometry.
pub fn blit(
    frame: &Frame,
    yuv: Yuv,
    width: u32,
    height: u32,
    k: u32,
    canvas: &mut [u8],
    canvas_width: u32,
    at: (u32, u32),
) -> Option<()> {
    if k == 0 || width == 0 || height == 0 || width > frame.width || height > frame.height {
        return None;
    }
    let c = Coefficients::new(yuv);
    let (w, h, k) = (width as usize, height as usize, k as usize);
    let (bw, bh) = (w.div_ceil(k), h.div_ceil(k));
    let canvas_width = canvas_width as usize;
    let canvas_height = canvas.len() / (canvas_width * 4).max(1);
    let (x, y) = (at.0 as usize, at.1 as usize);
    let mut sums = vec![[0u32; 4]; bw];
    let mut row_px = vec![[0u16; 3]; w];
    for by in 0..bh {
        let cy = y + by;
        if cy >= canvas_height {
            break;
        }
        sums.iter_mut().for_each(|s| *s = [0; 4]);
        // Blocks of 8+ pixels are averaged over a 4×4 lattice of sample rows / columns
        // (offset to the lattice cell centres): enough for a thumbnail that is Fant-scaled
        // afterwards, and 16× less conversion work at k = 16.
        let step = if k >= 8 { k / 4 } else { 1 };
        let row_end = ((by + 1) * k).min(h);
        let first_row = by * k + (step / 2).min(row_end - by * k - 1);
        for row in (first_row..row_end).step_by(step) {
            frame.row(row, w, &mut row_px)?;
            for (bx, s) in sums.iter_mut().enumerate() {
                let end = ((bx + 1) * k).min(w);
                let first = bx * k + (step / 2).min(end - bx * k - 1);
                for col in (first..end).step_by(step) {
                    let p = row_px[col];
                    s[0] += u32::from(p[0]);
                    s[1] += u32::from(p[1]);
                    s[2] += u32::from(p[2]);
                    s[3] += 1;
                }
            }
        }
        for (bx, s) in sums.iter().enumerate() {
            let cx = x + bx;
            if cx >= canvas_width {
                break;
            }
            let i = (cy * canvas_width + cx) * 4;
            c.pixel(*s, &mut canvas[i..i + 4]);
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovery_caches_only_absence_and_retries_transient_enumeration_or_activation_errors() {
        use windows::Win32::Foundation::E_OUTOFMEMORY;
        for replies in [
            vec![Ok(None), Ok(None)],
            vec![
                Err(Error::from_hresult(MF_E_TOPO_CODEC_NOT_FOUND)),
                Ok(None),
            ],
        ] {
            let missing = AtomicBool::new(false);
            let mut replies = replies.into_iter();
            let error = discover_decoder::<u32>(&missing, |_| replies.next().unwrap()).unwrap_err();
            assert_eq!(error.code(), MF_E_TOPO_CODEC_NOT_FOUND);
            assert!(missing.load(Ordering::Relaxed));
        }
        for fail_at in [0, 1] {
            let missing = AtomicBool::new(false);
            let error = discover_decoder::<u32>(&missing, |attempt| {
                if usize::from(attempt) == fail_at {
                    Err(Error::from_hresult(E_OUTOFMEMORY))
                } else {
                    Ok(None)
                }
            })
            .unwrap_err();
            assert_eq!(error.code(), E_OUTOFMEMORY);
            assert!(!missing.load(Ordering::Relaxed));
            // A later attempt remains enabled and succeeds after the transient error.
            assert_eq!(discover_decoder(&missing, |_| Ok(Some(42))).unwrap(), 42);
        }
        let missing = AtomicBool::new(false);
        assert_eq!(
            discover_decoder(&missing, |store| if store {
                Ok(Some(7))
            } else {
                Err(fail())
            })
            .unwrap(),
            7
        );
        assert!(!missing.load(Ordering::Relaxed));
    }
    #[test]
    fn forced_missing_decoder_skips_startup_enumeration_and_decode_callbacks() {
        let before = enumeration_count_for_tests();
        {
            let _forced = force_no_decoder_for_tests(true);
            assert!(no_decoder());
            assert_eq!(
                Decoder::new().err().unwrap().code(),
                MF_E_TOPO_CODEC_NOT_FOUND
            );
            let _apartment = crate::native::Apartment::initialize().unwrap();
            let mut decoder = Decoder {
                mft: None,
                _mf: Startup::new().unwrap(),
            };
            let error = decoder
                .decode_all(
                    1,
                    16,
                    16,
                    |_| panic!("must not read a picture"),
                    |_, _| panic!("must not emit a frame"),
                )
                .unwrap_err();
            assert_eq!(error.code(), MF_E_TOPO_CODEC_NOT_FOUND);
            assert_eq!(enumeration_count_for_tests(), before);
        }
        assert_eq!(NO_DECODER_OVERRIDE.with(std::cell::Cell::get), None);
    }
    #[test]
    fn missing_media_platform_skips_hevc_startup() {
        let mut users = 0;
        let mut started = false;
        let start = || {
            started = true;
            Err(Error::from_hresult(
                windows::Win32::Foundation::ERROR_MOD_NOT_FOUND.to_hresult(),
            ))
        };
        let error = Startup::retain(&mut users, false, start).unwrap_err();
        assert!(!started, "must not call MFStartup without mfplat.dll");
        assert_eq!(error.code(), MF_E_TOPO_CODEC_NOT_FOUND);
        assert_eq!(users, 0);
    }
    #[test]
    fn mf_refcount_pairs_start_stop_for_overlapping_and_sequential_users() {
        let mut users = 0;
        let events = std::cell::RefCell::new(Vec::new());
        let start = || {
            events.borrow_mut().push("start");
            Ok(())
        };
        let stop = || events.borrow_mut().push("stop");
        Startup::retain(&mut users, true, start).unwrap();
        Startup::retain(&mut users, true, start).unwrap();
        assert_eq!(users, 2);
        Startup::release(&mut users, stop);
        assert_eq!(users, 1);
        assert_eq!(*events.borrow(), ["start"]);
        Startup::release(&mut users, stop);
        assert_eq!(users, 0);
        assert_eq!(*events.borrow(), ["start", "stop"]);
        assert!(Startup::retain(&mut users, true, || Err(fail())).is_err());
        assert_eq!(users, 0);
        Startup::retain(&mut users, true, start).unwrap();
        Startup::release(&mut users, stop);
        assert_eq!(*events.borrow(), ["start", "stop", "start", "stop"]);
    }
    #[test]
    fn decode_error_does_not_cache_decoder_absence() {
        let _apartment = crate::native::Apartment::initialize().unwrap();
        let mut decoder = match Decoder::new() {
            Ok(decoder) => decoder,
            Err(error) => {
                eprintln!("SKIP transient HEVC error recovery: decoder unavailable: {error}");
                return;
            }
        };
        assert!(decoder
            .decode_all(1, 16, 16, |_| Err(fail()), |_, _| Ok(()))
            .is_err());
        assert!(!no_decoder());
        assert!(decoder.mft.is_none());
        assert!(Decoder::new().is_ok());
    }
    fn solid(format: Format, y: u16, u: u16, v: u16) -> Frame {
        let data = match format {
            Format::Nv12 => vec![
                (y / 4) as u8,
                (y / 4) as u8,
                (y / 4) as u8,
                (y / 4) as u8,
                (u / 4) as u8,
                (v / 4) as u8,
            ],
            Format::P010 => [y << 6, y << 6, y << 6, y << 6, u << 6, v << 6]
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect(),
            Format::Y410 => (0..4)
                .flat_map(|_| {
                    (u32::from(u) | (u32::from(y) << 10) | (u32::from(v) << 20)).to_le_bytes()
                })
                .collect(),
            Format::Ayuv => [v / 4, u / 4, y / 4, 255]
                .repeat(4)
                .into_iter()
                .map(|v| v as u8)
                .collect(),
        };
        Frame {
            format,
            width: 2,
            height: 2,
            stride: format.row_bytes(2),
            data,
        }
    }
    #[test]
    fn all_layouts_convert_known_full_limited_and_709_colours() {
        for format in [Format::Nv12, Format::P010, Format::Y410, Format::Ayuv] {
            for (matrix, full_range, y, u, v, want) in [
                (6, true, 0, 512, 512, [0, 0, 0, 255]),
                (6, true, 1020, 512, 512, [255, 255, 255, 255]),
                (6, false, 64, 512, 512, [0, 0, 0, 255]),
                (6, false, 940, 512, 512, [255, 255, 255, 255]),
                (6, true, 304, 340, 1020, [0, 0, 254, 255]),
                (6, false, 324, 360, 960, [0, 0, 254, 255]),
                (1, true, 216, 396, 1020, [0, 1, 254, 255]),
                (1, false, 252, 408, 960, [0, 0, 255, 255]),
            ] {
                let mut canvas = vec![0; 16];
                blit(
                    &solid(format, y, u, v),
                    Yuv { matrix, full_range },
                    2,
                    2,
                    1,
                    &mut canvas,
                    2,
                    (0, 0),
                )
                .unwrap();
                for px in canvas.as_chunks::<4>().0 {
                    for (got, expected) in px.iter().zip(want) {
                        assert!(
                            got.abs_diff(expected) <= 1,
                            "{format:?}: {px:?} != {want:?}"
                        );
                    }
                }
            }
        }
    }
    fn gray(w: u32, h: u32, values: impl Fn(u32, u32) -> u8) -> Frame {
        let mut data = Vec::new();
        for y in 0..h {
            for x in 0..w {
                data.extend([128, 128, values(x, y), 255]);
            }
        }
        Frame {
            format: Format::Ayuv,
            width: w,
            height: h,
            stride: w as usize * 4,
            data,
        }
    }
    #[test]
    fn block_average_includes_partial_edges_and_clips_canvas() {
        let yuv = Yuv {
            matrix: 6,
            full_range: true,
        };
        let frame = gray(3, 3, |x, y| ((y * 3 + x) * 20) as u8);
        let mut canvas = vec![0; 16];
        blit(&frame, yuv, 3, 3, 2, &mut canvas, 2, (0, 0)).unwrap();
        assert_eq!(
            canvas,
            [40, 40, 40, 255, 70, 70, 70, 255, 130, 130, 130, 255, 160, 160, 160, 255]
        );
        let mut clipped = vec![7; 16];
        blit(&frame, yuv, 3, 3, 1, &mut clipped, 2, (1, 1)).unwrap();
        assert_eq!(clipped, [7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 0, 0, 0, 255]);
        // k >= 8 samples a sparse lattice; a one-pixel edge must still have a sample.
        let frame = gray(9, 9, |_, _| 200);
        blit(&frame, yuv, 9, 9, 8, &mut canvas, 2, (0, 0)).unwrap();
        assert_eq!(canvas, [200, 200, 200, 255].repeat(4));
        assert_eq!(reduced(9, 9, 8), (2, 2));
    }
    #[test]
    fn short_frames_and_invalid_geometry_return_none() {
        for format in [Format::Nv12, Format::P010, Format::Y410, Format::Ayuv] {
            let mut frame = solid(format, 512, 512, 512);
            let mut canvas = vec![0; 16];
            frame.data.pop();
            assert!(blit(&frame, Yuv::default(), 2, 2, 1, &mut canvas, 2, (0, 0)).is_none());
            assert!(blit(&frame, Yuv::default(), 3, 2, 1, &mut canvas, 2, (0, 0)).is_none());
            assert!(blit(&frame, Yuv::default(), 2, 2, 0, &mut canvas, 2, (0, 0)).is_none());
        }
    }
}
