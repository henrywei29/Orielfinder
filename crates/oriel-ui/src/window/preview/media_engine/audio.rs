use super::{
    Apartment, AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_E_RESOURCES_INVALIDATED,
    AUDCLNT_E_SERVICE_NOT_RUNNING,
};
use std::{
    f32::consts::FRAC_1_SQRT_2,
    sync::mpsc::{self, Receiver},
};
use windows::{
    core::{Error, Result},
    Win32::{
        Foundation::{E_FAIL, E_INVALIDARG},
        Media::{
            Audio::*,
            MediaFoundation::{MFAudioFormat_Float, MFAudioFormat_PCM},
        },
        System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, CLSCTX_INPROC_SERVER},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Encoding {
    Float,
    Pcm16,
}

impl Encoding {
    fn bytes(self) -> usize {
        match self {
            Self::Float => 4,
            Self::Pcm16 => 2,
        }
    }

    fn read(self, bytes: &[u8]) -> f32 {
        let value = match self {
            Self::Float => f32::from_le_bytes(bytes.try_into().unwrap()),
            Self::Pcm16 => f32::from(i16::from_le_bytes(bytes.try_into().unwrap())) / 32768.0,
        };
        if value.is_finite() {
            value
        } else {
            0.0
        }
    }

    fn write(self, value: f32, output: &mut Vec<u8>) {
        let value = value.clamp(-1.0, 1.0);
        match self {
            Self::Float => output.extend_from_slice(&value.to_le_bytes()),
            Self::Pcm16 => {
                output.extend_from_slice(&((value * 32768.0).round() as i16).to_le_bytes())
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Format {
    pub rate: u32,
    pub channels: usize,
    pub encoding: Encoding,
}

impl Format {
    pub fn new(rate: u32, channels: u32, encoding: Encoding) -> Result<Self> {
        if rate == 0 || !(1..=32).contains(&channels) {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        Ok(Self {
            rate,
            channels: channels as usize,
            encoding,
        })
    }

    pub fn stride(self) -> usize {
        self.channels * self.encoding.bytes()
    }
}

pub(super) struct Converter {
    source: Format,
    destination: Format,
    // Position of the next output frame relative to 'previous', in destination-rate units.
    phase: u64,
    previous: Option<[f32; 32]>,
}

impl Converter {
    pub fn new(source: Format, destination: Format) -> Self {
        Self {
            source,
            destination,
            phase: 0,
            previous: None,
        }
    }

    pub fn push(&mut self, input: &[u8], output: &mut Vec<u8>) {
        let src_rate = u64::from(self.source.rate);
        let dst_rate = u64::from(self.destination.rate);
        let channels = self.destination.channels;
        let encoding = self.destination.encoding;
        let sample_bytes = self.source.encoding.bytes();
        for frame in input.chunks_exact(self.source.stride()) {
            let src = self.source.channels;
            let read = |i: usize| {
                let start = i * sample_bytes;
                self.source
                    .encoding
                    .read(&frame[start..start + sample_bytes])
            };
            let left = read(0);
            let right = if src == 1 { left } else { read(1) };
            let mut mixed = [0.0; 32];
            if channels <= 2 {
                let center = if src >= 3 {
                    read(2) * FRAC_1_SQRT_2
                } else {
                    0.0
                };
                if channels == 1 {
                    mixed[0] = ((left + right) * 0.5 + center).clamp(-1.0, 1.0);
                } else {
                    mixed[0] = (left + center).clamp(-1.0, 1.0);
                    mixed[1] = (right + center).clamp(-1.0, 1.0);
                }
            } else if src == 1 {
                mixed[..2].fill(left.clamp(-1.0, 1.0));
            } else {
                for (i, sample) in mixed[..src.min(channels)].iter_mut().enumerate() {
                    *sample = read(i).clamp(-1.0, 1.0);
                }
            }
            if src_rate == dst_rate {
                for &value in &mixed[..channels] {
                    encoding.write(value, output);
                }
            } else if let Some(previous) = self.previous.replace(mixed) {
                while self.phase <= dst_rate {
                    let weight = self.phase as f32 / dst_rate as f32;
                    for (&before, &after) in previous[..channels].iter().zip(&mixed) {
                        encoding.write(before + (after - before) * weight, output);
                    }
                    self.phase += src_rate;
                }
                self.phase -= dst_rate;
            } else {
                for &value in &mixed[..channels] {
                    encoding.write(value, output);
                }
                self.phase = src_rate;
            }
        }
    }

    pub fn finish(&mut self, output: &mut Vec<u8>) {
        if let Some(previous) = self.previous.take() {
            while self.phase < u64::from(self.destination.rate) {
                for &value in &previous[..self.destination.channels] {
                    self.destination.encoding.write(value, output);
                }
                self.phase += u64::from(self.source.rate);
            }
        }
    }
}

struct MixFormat(*mut WAVEFORMATEX);

impl MixFormat {
    fn format(&self) -> Result<Format> {
        if self.0.is_null() {
            return Err(Error::from_hresult(E_FAIL));
        }
        // SAFETY: this is the format allocated by IAudioClient::GetMixFormat. For
        // WAVEFORMATEXTENSIBLE the documented extension is present after cbSize.
        let (wave, tag) = unsafe {
            let wave = self.0.read_unaligned();
            let tag = match wave.wFormatTag {
                0xfffe if wave.cbSize >= 22 => {
                    let sub = self
                        .0
                        .cast::<WAVEFORMATEXTENSIBLE>()
                        .read_unaligned()
                        .SubFormat;
                    match sub {
                        sub if sub == MFAudioFormat_Float => 3, // WAVE_FORMAT_IEEE_FLOAT
                        sub if sub == MFAudioFormat_PCM => WAVE_FORMAT_PCM as u16,
                        _ => 0,
                    }
                }
                tag => tag,
            };
            (wave, tag)
        };
        let encoding = match (u32::from(tag), wave.wBitsPerSample) {
            (3, 32) => Encoding::Float,
            (WAVE_FORMAT_PCM, 16) => Encoding::Pcm16,
            _ => return Err(Error::from_hresult(E_INVALIDARG)),
        };
        let format = Format::new(wave.nSamplesPerSec, u32::from(wave.nChannels), encoding)?;
        if format.stride() != usize::from(wave.nBlockAlign) {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        Ok(format)
    }
}

impl Drop for MixFormat {
    fn drop(&mut self) {
        // SAFETY: GetMixFormat transfers ownership via the COM task allocator.
        unsafe { CoTaskMemFree(Some(self.0.cast())) };
    }
}

pub(super) struct InitializedClient {
    client: IAudioClient,
    endpoint: Vec<u16>,
    format: Format,
    frames: u32,
}

// SAFETY: this client is passed by ownership between two threads in the same process
// MTA. It has no render service or outstanding buffer, and the sender stops using it
// before handing it to the MTA player, which obtains and releases the render service.
unsafe impl Send for InitializedClient {}

pub(super) fn prepare(
    cached: Option<&WasapiSink>,
) -> std::io::Result<Receiver<Result<Option<InitializedClient>>>> {
    let cached = cached.map(|sink| sink.endpoint.clone());
    let (send, receive) = mpsc::channel();
    std::thread::Builder::new()
        .name("preview-wasapi-init".into())
        .spawn(move || match Apartment::enter() {
            Ok(_apartment) => {
                let _ = send.send(initialize(cached.as_deref()));
            }
            Err(error) => {
                let _ = send.send(Err(error));
            }
        })?;
    Ok(receive)
}

fn initialize(cached: Option<&[u16]>) -> Result<Option<InitializedClient>> {
    // SAFETY: this thread is in the player's MTA and owns the endpoint interfaces.
    let (device, endpoint) = unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let id = device.GetId()?;
        let endpoint = id.as_wide().to_vec();
        CoTaskMemFree(Some(id.0.cast()));
        (device, endpoint)
    };
    if cached == Some(endpoint.as_slice()) {
        return Ok(None);
    }
    // SAFETY: device belongs to this MTA. The allocated mix format remains alive
    // through Initialize and the client is handed off only after initialization.
    unsafe {
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let mix = MixFormat(client.GetMixFormat()?);
        let format = mix.format()?;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 500_000, 0, mix.0, None)?;
        let frames = client.GetBufferSize()?;
        Ok(Some(InitializedClient {
            client,
            endpoint,
            format,
            frames,
        }))
    }
}

pub(super) struct WasapiSink {
    // The service drops before its client, on the same thread that acquired it.
    render: IAudioRenderClient,
    client: IAudioClient,
    endpoint: Vec<u16>,
    pub format: Format,
    pub frames: u32,
    pub written: u64,
    pub running: bool,
}

impl WasapiSink {
    pub fn new(ready: InitializedClient) -> Result<Self> {
        // SAFETY: this is the player thread in the same MTA as the initialized client.
        let render = unsafe { ready.client.GetService()? };
        Ok(Self {
            render,
            client: ready.client,
            endpoint: ready.endpoint,
            format: ready.format,
            frames: ready.frames,
            written: 0,
            running: false,
        })
    }

    pub fn start(&mut self) -> Result<()> {
        // SAFETY: the player owns this initialized client and only calls Start when stopped.
        unsafe { self.client.Start()? };
        self.running = true;
        Ok(())
    }

    pub fn stop(&mut self) -> Result<()> {
        if self.running {
            // SAFETY: the initialized client is live and owned by this MTA player.
            unsafe { self.client.Stop()? };
            self.running = false;
        }
        Ok(())
    }

    pub fn reset(&mut self) -> Result<()> {
        self.stop()?;
        // SAFETY: the client is stopped and no render buffer is outstanding.
        unsafe { self.client.Reset()? };
        self.written = 0;
        Ok(())
    }

    pub fn padding(&self) -> Result<u32> {
        // SAFETY: the initialized client is live on the owning MTA player.
        unsafe { self.client.GetCurrentPadding() }
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<u32> {
        let frames = (bytes.len() / self.format.stride()) as u32;
        if frames == 0 {
            return Ok(0);
        }
        // SAFETY: the caller bounded the write by available shared-buffer space.
        // The player pairs GetBuffer and ReleaseBuffer exactly once on this thread.
        unsafe {
            let dest = self.render.GetBuffer(frames)?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dest, bytes.len());
            self.render.ReleaseBuffer(frames, 0)?;
        }
        self.written += u64::from(frames);
        Ok(frames)
    }
}

pub(super) fn invalidated(error: &Error) -> bool {
    matches!(
        error.code(),
        AUDCLNT_E_DEVICE_INVALIDATED
            | AUDCLNT_E_RESOURCES_INVALIDATED
            | AUDCLNT_E_SERVICE_NOT_RUNNING
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(rate: u32, channels: usize, encoding: Encoding) -> Format {
        Format {
            rate,
            channels,
            encoding,
        }
    }

    fn floats(bytes: &[u8]) -> Vec<f32> {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|v| f32::from_le_bytes(*v))
            .collect()
    }

    fn convert(source: Format, destination: Format, chunks: &[&[u8]]) -> Vec<u8> {
        let mut converter = Converter::new(source, destination);
        let mut output = Vec::new();
        for chunk in chunks {
            converter.push(chunk, &mut output);
        }
        converter.finish(&mut output);
        output
    }

    #[test]
    fn maps_mono_stereo_and_surround_into_stereo() {
        let dest = format(48_000, 2, Encoding::Float);
        for (input, expected) in [
            (vec![0.25_f32], [0.25, 0.25]),
            (vec![0.5, -0.5], [0.5, -0.5]),
            (
                vec![0.9, -0.2, 0.5, 1.0, 1.0, 1.0],
                [1.0, -0.2 + 0.5 * std::f32::consts::FRAC_1_SQRT_2],
            ),
        ] {
            let bytes: Vec<_> = input.iter().flat_map(|n| n.to_le_bytes()).collect();
            assert_eq!(
                floats(&convert(
                    format(48_000, input.len(), Encoding::Float),
                    dest,
                    &[&bytes]
                )),
                expected
            );
        }
    }

    #[test]
    fn interpolation_keeps_exact_phase_across_packets() {
        for rate in [44_100, 22_050] {
            let samples: Vec<_> = (0_i16..300).flat_map(|v| (v * 100).to_le_bytes()).collect();
            let source = format(rate, 1, Encoding::Pcm16);
            let dest = format(48_000, 2, Encoding::Float);
            let whole = convert(source, dest, &[&samples]);
            let chunks: Vec<_> = samples.chunks(34).collect();
            assert_eq!(convert(source, dest, &chunks), whole);
            let whole = floats(&whole);
            assert_eq!(
                whole.len() / 2,
                (300 * 48_000_usize).div_ceil(rate as usize)
            );
            for (n, frame) in whole.as_chunks::<2>().0.iter().enumerate() {
                let expected = (n as f64 * f64::from(rate) / 48_000.0).min(299.0) * 100.0 / 32768.0;
                assert!((f64::from(frame[0]) - expected).abs() < 1e-6);
                assert_eq!(frame[0], frame[1]);
            }
        }
    }

    #[test]
    fn formats_pcm16_boundaries_and_float() {
        let bytes: Vec<_> = [-1_f32, 0.5, 1.0, f32::NAN]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        let src = format(48_000, 2, Encoding::Float);
        let pcm = convert(src, format(48_000, 2, Encoding::Pcm16), &[&bytes]);
        assert_eq!(
            pcm,
            [i16::MIN, 16384, i16::MAX, 0]
                .into_iter()
                .flat_map(i16::to_le_bytes)
                .collect::<Vec<_>>()
        );
        assert_eq!(floats(&convert(src, src, &[&bytes])), [-1.0, 0.5, 1.0, 0.0]);
    }
}
