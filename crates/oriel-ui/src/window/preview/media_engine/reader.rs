use super::audio::{Encoding, Format};
use oriel_render::video::{VideoRows, VideoSurface};
use std::{os::windows::ffi::OsStrExt, path::Path, ptr::null_mut, sync::Arc};
use windows::{
    core::{Error, Interface, Result, GUID, PCWSTR, PROPVARIANT},
    Win32::{Foundation::E_FAIL, Media::MediaFoundation::*},
};

pub(super) const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
pub(super) const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
pub(super) const TICKS: f64 = 10_000_000.0;

pub(super) struct Reader(pub IMFSourceReader);

impl Reader {
    pub fn open(path: &Path, video_processing: Option<bool>) -> Result<Self> {
        let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: owner MTA initialized MF. The path is NUL-terminated and the
        // byte stream and attributes stay live through source reader creation.
        unsafe {
            let file = MFCreateFile(
                MF_ACCESSMODE_READ,
                MF_OPENMODE_FAIL_IF_NOT_EXIST,
                MF_FILEFLAGS_NONE,
                PCWSTR(wide.as_ptr()),
            )?;
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 3)?;
            let attrs = attrs.ok_or_else(decode_error)?;
            attrs.SetUINT32(&MF_LOW_LATENCY, 1)?;
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            if let Some(advanced) = video_processing {
                let key = if advanced {
                    MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING
                } else {
                    MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING
                };
                attrs.SetUINT32(&key, 1)?;
            }
            let reader = MFCreateSourceReaderFromByteStream(&file, &attrs)?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            Ok(Self(reader))
        }
    }

    pub fn duration(&self) -> f64 {
        // SAFETY: queries the live reader and receives an owned PROPVARIANT.
        let value = unsafe {
            self.0
                .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
        };
        value
            .ok()
            .and_then(|n| u64::try_from(&n).ok())
            .map_or(0.0, |n| n as f64 / TICKS)
    }

    pub fn select(&self, stream: u32, selected: bool) -> Result<()> {
        // SAFETY: owner MTA, synchronous reader with no outstanding asynchronous read.
        unsafe { self.0.SetStreamSelection(stream, selected) }
    }

    pub fn seek(&self, seconds: f64) -> Result<()> {
        let position = PROPVARIANT::from((seconds * TICKS).round() as i64);
        // SAFETY: VT_I8 timestamp in 100-ns units, live through the synchronous call.
        unsafe { self.0.SetCurrentPosition(&GUID::zeroed(), &position) }
    }

    fn native_type(&self, stream: u32) -> Result<IMFMediaType> {
        // SAFETY: synchronous query on the live MTA reader.
        unsafe { self.0.GetNativeMediaType(stream, 0) }
    }

    fn current_type(&self, stream: u32) -> Result<IMFMediaType> {
        // SAFETY: synchronous query on the live MTA reader.
        unsafe { self.0.GetCurrentMediaType(stream) }
    }

    pub fn has_audio(&self) -> bool {
        self.native_type(AUDIO).is_ok()
    }

    pub fn video(&self, bound: [u32; 2], advanced: bool) -> Result<VideoFormat> {
        let native = self.native_type(VIDEO)?;
        let target = VideoFormat::target(&native, bound)?;
        // SAFETY: attributes are written to a newly created media type on the owner MTA.
        unsafe {
            let ty = media_type(&MFMediaType_Video, &MFVideoFormat_RGB32)?;
            if advanced && target.rotation == 0 && !target.size.contains(&1) {
                // Ask the processor to scale when it can, while retaining a CPU fallback.
                ty.SetUINT64(&MF_MT_FRAME_SIZE, pack(target.size))?;
                ty.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack([1, 1]))?;
                if self.0.SetCurrentMediaType(VIDEO, None, &ty).is_ok() {
                    return self.video_format(bound);
                }
                ty.DeleteItem(&MF_MT_FRAME_SIZE)?;
                ty.DeleteItem(&MF_MT_PIXEL_ASPECT_RATIO)?;
            }
            self.0.SetCurrentMediaType(VIDEO, None, &ty)?;
        }
        self.video_format(bound)
    }

    pub fn video_format(&self, bound: [u32; 2]) -> Result<VideoFormat> {
        let native = self.native_type(VIDEO)?;
        let ty = self.current_type(VIDEO)?;
        let target = VideoFormat::target(&native, bound)?;
        // SAFETY: type belongs to the live reader and these operations only query scalar attributes.
        let (size, stride) = unsafe {
            let size = unpack(ty.GetUINT64(&MF_MT_FRAME_SIZE)?);
            let stride = match ty.GetUINT32(&MF_MT_DEFAULT_STRIDE) {
                Ok(stride) => stride as i32,
                Err(_) => MFGetStrideForBitmapInfoHeader(MFVideoFormat_RGB32.data1, size[0])?,
            };
            (size, stride)
        };
        Ok(VideoFormat {
            size,
            stride,
            target,
        })
    }

    pub fn audio(&self) -> Result<Format> {
        // SAFETY: set the output type on the owner MTA. A rejected request can
        // be replaced by a PCM16 request before reading any samples.
        unsafe {
            let float = media_type(&MFMediaType_Audio, &MFAudioFormat_Float)?;
            if self.0.SetCurrentMediaType(AUDIO, None, &float).is_err() {
                let pcm = media_type(&MFMediaType_Audio, &MFAudioFormat_PCM)?;
                pcm.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                self.0.SetCurrentMediaType(AUDIO, None, &pcm)?;
            }
        }
        self.audio_format()
    }

    pub fn audio_format(&self) -> Result<Format> {
        let ty = self.current_type(AUDIO)?;
        // SAFETY: only scalar attributes are queried on a live media type.
        unsafe {
            let bits = ty.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE)?;
            let encoding = match (ty.GetGUID(&MF_MT_SUBTYPE)?, bits) {
                (sub, 32) if sub == MFAudioFormat_Float => Encoding::Float,
                (sub, 16) if sub == MFAudioFormat_PCM => Encoding::Pcm16,
                _ => return Err(decode_error()),
            };
            Format::new(
                ty.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?,
                ty.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?,
                encoding,
            )
        }
    }

    pub fn read(&self, stream: u32) -> Result<Read> {
        let (mut flags, mut time, mut sample) = (0, 0, None);
        // SAFETY: owner MTA, selected stream and writable local output parameters.
        unsafe {
            self.0.ReadSample(
                stream,
                0,
                None,
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample),
            )?
        };
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            return Err(decode_error());
        }
        Ok(Read {
            eos: flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0,
            changed: flags
                & (MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0
                    | MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED.0) as u32
                != 0,
            packet: sample.map(|sample| Packet {
                pts: time as f64 / TICKS,
                sample,
            }),
        })
    }
}

fn decode_error() -> Error {
    Error::from_hresult(MF_E_INVALIDMEDIATYPE)
}

fn media_type(major: &GUID, subtype: &GUID) -> Result<IMFMediaType> {
    // SAFETY: creates and initializes a new media type on the initialized MTA.
    unsafe {
        let ty = MFCreateMediaType()?;
        ty.SetGUID(&MF_MT_MAJOR_TYPE, major)?;
        ty.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        Ok(ty)
    }
}

fn pack([hi, lo]: [u32; 2]) -> u64 {
    u64::from(hi) << 32 | u64::from(lo)
}

fn unpack(n: u64) -> [u32; 2] {
    [(n >> 32) as u32, n as u32]
}

pub(super) struct Read {
    pub eos: bool,
    pub changed: bool,
    pub packet: Option<Packet>,
}

pub(super) struct Packet {
    pub pts: f64,
    sample: IMFSample,
}

impl Packet {
    pub fn bytes<T>(&self, f: impl FnOnce(&[u8]) -> T) -> Result<T> {
        let buffer = self.buffer()?;
        with_buffer(&buffer, f)
    }

    /// Avoid converting a single pitch-aware buffer to a contiguous copy.
    fn buffer(&self) -> Result<IMFMediaBuffer> {
        // SAFETY: packet still owns the sample, and the buffer reference is returned owned.
        unsafe {
            if self.sample.GetBufferCount()? == 1 {
                self.sample.GetBufferByIndex(0)
            } else {
                self.sample.ConvertToContiguousBuffer()
            }
        }
    }
}

struct Target {
    size: [u32; 2],
    rotation: u32,
}

pub(super) struct VideoFormat {
    size: [u32; 2],
    stride: i32,
    target: Target,
}

impl VideoFormat {
    fn target(native: &IMFMediaType, bound: [u32; 2]) -> Result<Target> {
        // SAFETY: queries scalar attributes on the reader's owned native media type.
        let (size, aspect, rotation) = unsafe {
            let size = unpack(native.GetUINT64(&MF_MT_FRAME_SIZE)?);
            let aspect = unpack(
                native
                    .GetUINT64(&MF_MT_PIXEL_ASPECT_RATIO)
                    .unwrap_or(pack([1, 1])),
            );
            let rotation = native.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0);
            (size, aspect, rotation)
        };
        if size.contains(&0) || bound.contains(&0) {
            return Err(decode_error());
        }
        let [mut w, mut h] = size.map(f64::from);
        if !aspect.contains(&0) {
            w *= f64::from(aspect[0]) / f64::from(aspect[1]);
        }
        if matches!(rotation, 90 | 270) {
            std::mem::swap(&mut w, &mut h);
        }
        let scale = (f64::from(bound[0]) / w)
            .min(f64::from(bound[1]) / h)
            .min(1.0);
        Ok(Target {
            size: [(w * scale).round() as u32, (h * scale).round() as u32].map(|n| n.max(1)),
            // MF records the orientation of the stored image. Correct it clockwise.
            rotation,
        })
    }

    pub fn publish(
        &self,
        packet: Packet,
        surface: &mut Option<Arc<VideoSurface>>,
        back: &mut Vec<u8>,
        sample: bool,
    ) -> Result<()> {
        if surface.as_ref().is_none_or(|s| s.size != self.target.size) {
            *surface = Some(Arc::new(VideoSurface::new(self.target.size, sample)?));
        }
        let surface = surface.as_ref().ok_or_else(decode_error)?;
        let mut publish = |bytes: &[u8], first, stride| {
            let rows = VideoRows::new(bytes, first, stride, self.size)?;
            surface.publish(back, rows, self.target.rotation);
            Ok(())
        };
        let buffer = packet.buffer()?;
        if let Ok(buffer) = buffer.cast::<IMF2DBuffer2>() {
            let (mut first, mut stride, mut start, mut len) = (null_mut(), 0, null_mut(), 0);
            // SAFETY: the buffer is live and all out pointers are writable.
            let locked = unsafe {
                buffer.Lock2DSize(
                    MF2DBuffer_LockFlags_Read,
                    &mut first,
                    &mut stride,
                    &mut start,
                    &mut len,
                )
            };
            if locked.is_ok() {
                let _unlock = Unlock2D(&buffer);
                let first = (first as usize)
                    .checked_sub(start as usize)
                    .ok_or_else(decode_error)?;
                if start.is_null() || len as usize > isize::MAX as usize {
                    return Err(decode_error());
                }
                // SAFETY: Lock2DSize supplies the accessible memory bounds and the guard unlocks it.
                let bytes = unsafe { std::slice::from_raw_parts(start, len as usize) };
                return publish(bytes, first, stride);
            }
        }
        with_buffer(&buffer, |bytes| {
            let first = if self.stride < 0 {
                (self.stride.unsigned_abs() as usize)
                    .checked_mul(self.size[1].saturating_sub(1) as usize)
                    .ok_or_else(decode_error)?
            } else {
                0
            };
            publish(bytes, first, self.stride)
        })?
    }
}

struct Unlock2D<'a>(&'a IMF2DBuffer2);
impl Drop for Unlock2D<'_> {
    fn drop(&mut self) {
        // SAFETY: paired with a successful Lock2DSize on this buffer and thread.
        let _ = unsafe { self.0.Unlock2D() };
    }
}

struct Unlock<'a>(&'a IMFMediaBuffer);
impl Drop for Unlock<'_> {
    fn drop(&mut self) {
        // SAFETY: paired with a successful Lock on this buffer and thread.
        let _ = unsafe { self.0.Unlock() };
    }
}

fn with_buffer<T>(buffer: &IMFMediaBuffer, f: impl FnOnce(&[u8]) -> T) -> Result<T> {
    let (mut start, mut len) = (null_mut(), 0);
    // SAFETY: the buffer is live and both outputs are writable.
    unsafe { buffer.Lock(&mut start, None, Some(&mut len))? };
    let _unlock = Unlock(buffer);
    if len == 0 {
        return Ok(f(&[]));
    }
    if start.is_null() || len as usize > isize::MAX as usize {
        return Err(Error::from_hresult(E_FAIL));
    }
    // SAFETY: Lock exposes len initialized bytes until the guard unlocks the buffer.
    Ok(f(unsafe {
        std::slice::from_raw_parts(start, len as usize)
    }))
}
