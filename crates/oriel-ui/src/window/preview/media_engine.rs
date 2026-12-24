//! One lazy MTA per window owns playback, transport and audio rendering.

use super::WM_PREVIEW_MEDIA;
use audio::{Converter, Format, InitializedClient, WasapiSink};
use oriel_preview::media::{Kind, Phase, Player, Transport};
use oriel_render::video::VideoSurface;
use reader::{Packet, Reader, VideoFormat, AUDIO, VIDEO};
#[cfg(not(feature = "release"))]
use std::sync::atomic::AtomicU32;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicIsize, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
        Arc, OnceLock,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{Error, HRESULT},
    Win32::{
        Foundation::*,
        Media::{
            Audio::{
                AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_E_RESOURCES_INVALIDATED,
                AUDCLNT_E_SERVICE_NOT_RUNNING,
            },
            MediaFoundation::*,
        },
        System::{
            Com::*,
            Memory::{
                GetProcessHeap, HeapCompact, HeapOptimizeResources, HeapSetInformation, HEAP_FLAGS,
            },
        },
        UI::WindowsAndMessaging::PostMessageW,
    },
};

mod audio;
mod reader;

static MF_STARTED: OnceLock<Result<(), Problem>> = OnceLock::new();
#[cfg(not(feature = "release"))]
static LIVE_ENGINES: AtomicU32 = AtomicU32::new(0);
#[cfg(not(feature = "release"))]
static CREATED_ENGINES: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Problem {
    MissingComponents,
    Unsupported,
    AudioDevice,
    File,
    Empty,
    Graphics,
    Playback,
}

fn start_media(
    available: bool,
    start: impl FnOnce() -> windows::core::Result<()>,
) -> Result<(), Problem> {
    if !available {
        return Err(Problem::MissingComponents);
    }
    start().map_err(|error| Problem::from_code(error.code()))
}

impl Problem {
    fn from_code(code: HRESULT) -> Self {
        match code {
            AUDCLNT_E_DEVICE_INVALIDATED
            | AUDCLNT_E_SERVICE_NOT_RUNNING
            | AUDCLNT_E_RESOURCES_INVALIDATED
            | MF_E_NO_AUDIO_PLAYBACK_DEVICE
            | MF_E_AUDIO_PLAYBACK_DEVICE_INVALIDATED
            | MF_E_AUDIO_PLAYBACK_DEVICE_IN_USE
            | MF_E_AUDIO_SERVICE_NOT_RUNNING => Self::AudioDevice,
            code if code == ERROR_NOT_FOUND.to_hresult() => Self::AudioDevice,
            MF_E_UNSUPPORTED_BYTESTREAM_TYPE
            | MF_E_INVALID_FILE_FORMAT
            | MF_E_INVALIDSTREAMNUMBER
            | MF_E_TOPO_CODEC_NOT_FOUND
            | MF_E_UNSUPPORTED_FORMAT
            | MF_E_INVALIDMEDIATYPE => Self::Unsupported,
            code if [
                ERROR_FILE_NOT_FOUND,
                ERROR_PATH_NOT_FOUND,
                ERROR_ACCESS_DENIED,
                ERROR_SHARING_VIOLATION,
                ERROR_LOCK_VIOLATION,
            ]
            .iter()
            .any(|e| e.to_hresult() == code) =>
            {
                Self::File
            }
            _ => Self::Playback,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Snapshot {
    pub phase: Phase,
    pub problem: Option<Problem>,
    pub position: f64,
    pub duration: f64,
    pub frame: Option<Arc<VideoSurface>>,
    #[cfg(not(feature = "release"))]
    pub audio_started: Option<Duration>,
    #[cfg(not(feature = "release"))]
    pub trace: PlayTrace,
    #[cfg(not(feature = "release"))]
    pub transport: [u32; 4],
}

#[cfg(not(feature = "release"))]
#[derive(Clone, Default)]
pub(super) struct PlayTrace {
    pub times: [Option<Duration>; 18],
    pub memory: [usize; 5],
    pub frame_bytes: usize,
}

#[cfg(not(feature = "release"))]
impl PlayTrace {
    pub const TIMES: [&str; 18] = [
        "thread_dispatch_ms",
        "coinit_ms",
        "file_check_ms",
        "mf_startup_ms",
        "d3d_device_ms",
        "dxgi_manager_ms",
        "engine_create_ms",
        "set_source_call_ms",
        "autoplay_config_ms",
        "loadedmetadata_at_ms",
        "canplay_at_ms",
        "frame_transfer_at_ms",
        "set_source_at_ms",
        "playing_at_ms",
        "loadstart_at_ms",
        "durationchange_at_ms",
        "audio_packet_at_ms",
        "audio_device_ready_at_ms",
    ];
    pub const MEMORY: [&str; 5] = [
        "ws_before_mf_bytes",
        "ws_after_mf_bytes",
        "ws_after_device_bytes",
        "ws_after_engine_bytes",
        "ws_at_first_output_bytes",
    ];
}

#[cfg(not(feature = "release"))]
pub(super) fn working_set() -> usize {
    super::super::platform::working_set().unwrap_or_default()
}

struct Wake {
    window: Arc<AtomicIsize>,
    pending: AtomicBool,
}

impl Wake {
    fn post(&self) {
        let raw = self.window.load(Ordering::Acquire);
        if raw == 0 || self.pending.swap(true, Ordering::AcqRel) {
            return;
        }
        // SAFETY: the live HWND slot gates advisory, payload-free wake messages.
        if unsafe { PostMessageW(HWND(raw as *mut _), WM_PREVIEW_MEDIA, WPARAM(0), LPARAM(0)) }
            .is_err()
        {
            self.pending.store(false, Ordering::Release);
        }
    }
}

struct Session {
    stopped: OnceLock<Instant>,
    updates: Sender<Snapshot>,
    #[cfg(not(feature = "release"))]
    play_at: Instant,
    #[cfg(not(feature = "release"))]
    new_thread: bool,
}

pub(super) struct Binding {
    session: Arc<Session>,
    commands: Sender<Command>,
    updates: Receiver<Snapshot>,
}

impl Binding {
    pub fn update(&self, current: &mut Snapshot) {
        if let Some(latest) = self.updates.try_iter().last() {
            *current = latest;
        }
    }

    pub fn send(&self, input: Input) {
        let _ = self
            .commands
            .send(Command::Input(self.session.clone(), input));
    }
}

impl Drop for Binding {
    fn drop(&mut self) {
        let _ = self.session.stopped.set(Instant::now());
        let _ = self.commands.send(Command::Wake);
    }
}

#[derive(Clone, Copy)]
pub(super) enum Input {
    Play,
    Pause,
    Seek(f64),
}

pub(super) struct Source {
    pub path: PathBuf,
    pub kind: Kind,
    pub gpu: bool,
    pub frame_bound: [u32; 2],
    pub sample: bool,
}

enum Command {
    Open(Arc<Session>, Source),
    Input(Arc<Session>, Input),
    Wake,
    Quit,
}

#[derive(Default)]
pub(crate) struct Worker(Option<Box<Running>>);

struct Running {
    commands: Sender<Command>,
    wake: Arc<Wake>,
    quitting: Arc<AtomicBool>,
    #[cfg(not(feature = "release"))]
    releases: Receiver<ReleaseTrace>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.quitting.store(true, Ordering::Release);
        let _ = self.commands.send(Command::Quit);
    }
}

impl Worker {
    pub(super) fn open(
        &mut self,
        source: Source,
        window: &Arc<AtomicIsize>,
        started: Instant,
    ) -> Option<Binding> {
        let new_thread = self.0.is_none();
        if new_thread {
            let (tx, rx) = mpsc::channel();
            let wake = Arc::new(Wake {
                window: window.clone(),
                pending: AtomicBool::new(false),
            });
            let quitting = Arc::new(AtomicBool::new(false));
            #[cfg(not(feature = "release"))]
            let (released, releases) = mpsc::channel();
            let thread = PlayerThread {
                wake: wake.clone(),
                quitting: quitting.clone(),
                #[cfg(not(feature = "release"))]
                released,
            };
            std::thread::Builder::new()
                .name("preview-media-mta".into())
                .spawn(move || thread.run(rx))
                .ok()?;
            self.0 = Some(Box::new(Running {
                commands: tx,
                wake,
                quitting,
                #[cfg(not(feature = "release"))]
                releases,
            }));
        }
        #[cfg(feature = "release")]
        let _ = started;
        let running = self.0.as_ref()?;
        let (tx, updates) = mpsc::channel();
        let session = Arc::new(Session {
            stopped: OnceLock::new(),
            updates: tx,
            #[cfg(not(feature = "release"))]
            play_at: started,
            #[cfg(not(feature = "release"))]
            new_thread,
        });
        running
            .commands
            .send(Command::Open(session.clone(), source))
            .ok()?;
        Some(Binding {
            session,
            commands: running.commands.clone(),
            updates,
        })
    }

    pub(crate) fn acknowledge(&self) {
        if let Some(running) = &self.0 {
            running.wake.pending.store(false, Ordering::Release);
        }
    }

    pub(crate) fn abandon(&mut self) {
        self.0 = None;
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn released(&self) -> Option<ReleaseTrace> {
        self.0.as_ref()?.releases.try_recv().ok()
    }
}

#[cfg(not(feature = "release"))]
pub(in crate::window) fn diagnostics() -> (bool, u32, u32) {
    (
        MF_STARTED.get().is_some_and(Result::is_ok),
        LIVE_ENGINES.load(Ordering::Acquire),
        CREATED_ENGINES.load(Ordering::Acquire),
    )
}

#[cfg(not(feature = "release"))]
pub(super) struct ReleaseTrace {
    pub elapsed: Duration,
    pub working_set: [usize; 3],
}

struct PlayerThread {
    wake: Arc<Wake>,
    quitting: Arc<AtomicBool>,
    #[cfg(not(feature = "release"))]
    released: Sender<ReleaseTrace>,
}

impl PlayerThread {
    fn run(self, rx: Receiver<Command>) {
        #[cfg(not(feature = "release"))]
        let entered = Instant::now();
        let apartment = Apartment::enter();
        #[cfg(not(feature = "release"))]
        let coinit = entered.elapsed();
        let mut active: Option<Active> = None;
        let mut sink = None;
        while !self.quitting.load(Ordering::Acquire) {
            if active
                .as_ref()
                .is_some_and(|a| a.session.stopped.get().is_some())
            {
                self.retire(active.take().unwrap(), &mut sink);
            }
            let command = if let Some(a) = &active {
                match rx.recv_timeout(a.period()) {
                    Ok(command) => command,
                    Err(RecvTimeoutError::Timeout) => Command::Wake,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            } else {
                let Ok(command) = rx.recv() else { break };
                command
            };
            match command {
                Command::Quit => break,
                Command::Open(session, source) => {
                    if self.quitting.load(Ordering::Acquire) {
                        break;
                    }
                    if session.stopped.get().is_some() {
                        self.released_without_engine(&session);
                        continue;
                    }
                    if let Some(previous) = active.take() {
                        self.retire(previous, &mut sink);
                    }
                    #[cfg(not(feature = "release"))]
                    let trace = {
                        let mut trace = PlayTrace::default();
                        trace.times[0] = Some(if session.new_thread {
                            entered.saturating_duration_since(session.play_at)
                        } else {
                            session.play_at.elapsed()
                        });
                        trace.times[1] = Some(if session.new_thread {
                            coinit
                        } else {
                            Duration::ZERO
                        });
                        trace
                    };
                    let result = if apartment.is_ok() {
                        Active::open(
                            session.clone(),
                            source,
                            sink.as_ref(),
                            #[cfg(not(feature = "release"))]
                            trace,
                        )
                    } else {
                        Err(Problem::Playback)
                    };
                    match result {
                        Ok(a) => active = Some(a),
                        Err(problem) => {
                            self.publish(
                                &session,
                                Snapshot {
                                    phase: Phase::Error,
                                    problem: Some(problem),
                                    ..Snapshot::default()
                                },
                            );
                            self.released_without_engine(&session);
                        }
                    }
                }
                Command::Input(session, input) => {
                    if let Some(a) = active
                        .as_mut()
                        .filter(|a| Arc::ptr_eq(&a.session, &session))
                    {
                        a.input(input, &mut sink);
                    }
                }
                Command::Wake => (),
            }
            if let Some(a) = &mut active {
                if a.session.stopped.get().is_some() || self.quitting.load(Ordering::Acquire) {
                    continue;
                }
                let frame = a.tick(&mut sink);
                if matches!(a.state.phase, Phase::Error | Phase::Ended) {
                    let done = active.take().unwrap();
                    let session = done.session.clone();
                    let state = done.state.clone();
                    self.retire(done, &mut sink);
                    self.publish(&session, state);
                } else if std::mem::take(&mut a.dirty) {
                    self.publish(&a.session, a.state.clone());
                } else if frame {
                    self.wake.post();
                }
            }
        }
        // Release the reader and audio interfaces on this MTA. The UI never joins it.
        drop(active);
        drop(sink);
    }

    fn publish(&self, session: &Session, state: Snapshot) {
        if session.updates.send(state).is_ok() {
            self.wake.post();
        }
    }

    fn retire(&self, active: Active, sink: &mut Option<WasapiSink>) {
        #[cfg(not(feature = "release"))]
        let stopped = active.session.stopped.get().copied();
        #[cfg(not(feature = "release"))]
        let before = stopped.map_or(0, |_| working_set());
        let quitting = self.quitting.load(Ordering::Acquire);
        if !quitting
            && active.audio.is_some()
            && sink.as_mut().is_some_and(|sink| sink.reset().is_err())
        {
            *sink = None;
        }
        drop(active);
        #[cfg(not(feature = "release"))]
        let after_engine = stopped.map_or(0, |_| working_set());
        if !quitting {
            // SAFETY: retired reader and buffers have been released on this MTA.
            // COM only unloads unused servers. The process heap handle is live, and
            // the initialized heap information stays on the stack through the call.
            unsafe {
                CoFreeUnusedLibrariesEx(0, 0);
                if let Ok(heap) = GetProcessHeap() {
                    HeapCompact(heap, HEAP_FLAGS(0));
                    // HEAP_OPTIMIZE_RESOURCES_INFORMATION { Version: 1, Flags: 0 }.
                    let optimize = [1_u32, 0];
                    let _ = HeapSetInformation(
                        heap,
                        HeapOptimizeResources,
                        Some(optimize.as_ptr().cast()),
                        std::mem::size_of_val(&optimize),
                    );
                }
            }
        }
        #[cfg(not(feature = "release"))]
        if let Some(stopped) = stopped {
            let _ = self.released.send(ReleaseTrace {
                elapsed: stopped.elapsed(),
                working_set: [before, after_engine, working_set()],
            });
            self.wake.post();
        }
    }

    fn released_without_engine(&self, _session: &Session) {
        #[cfg(not(feature = "release"))]
        if let Some(stopped) = _session.stopped.get() {
            let _ = self.released.send(ReleaseTrace {
                elapsed: stopped.elapsed(),
                working_set: [working_set(); 3],
            });
            self.wake.post();
        }
    }
}

struct Apartment;
impl Apartment {
    fn enter() -> windows::core::Result<Self> {
        // SAFETY: each thread calling this enters the process MTA before using COM.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: pairs with this thread's successful CoInitializeEx.
        unsafe { CoUninitialize() };
    }
}

struct Engine(Reader, #[cfg(not(feature = "release"))] LiveEngine);

impl Engine {
    fn new(reader: Reader) -> Self {
        #[cfg(not(feature = "release"))]
        {
            LIVE_ENGINES.fetch_add(1, Ordering::AcqRel);
            CREATED_ENGINES.fetch_add(1, Ordering::AcqRel);
        }
        Self(
            reader,
            #[cfg(not(feature = "release"))]
            LiveEngine,
        )
    }
}

#[cfg(not(feature = "release"))]
struct LiveEngine;

#[cfg(not(feature = "release"))]
impl Drop for LiveEngine {
    fn drop(&mut self) {
        LIVE_ENGINES.fetch_sub(1, Ordering::AcqRel);
    }
}

const AUDIO_TICK: Duration = Duration::from_millis(10);
const READ_RETRY: Duration = Duration::from_millis(2);
type SinkRequest = Receiver<windows::core::Result<Option<InitializedClient>>>;

struct WallClock {
    base: f64,
    start: Option<Instant>,
}

impl WallClock {
    fn set(&mut self, base: f64, running: bool) {
        self.base = base;
        self.start = running.then(Instant::now);
    }

    fn position(&self) -> f64 {
        self.base
            + self
                .start
                .map_or(0.0, |start| start.elapsed().as_secs_f64())
    }
}

struct Video {
    format: VideoFormat,
    bound: [u32; 2],
    sample: bool,
    back: Vec<u8>,
    packet: Option<Packet>,
    eos: bool,
}

impl Video {
    fn read(&mut self, reader: &Reader) -> windows::core::Result<()> {
        if self.packet.is_none() && !self.eos {
            let read = reader.read(VIDEO)?;
            if read.changed {
                self.format = reader.video_format(self.bound)?;
            }
            self.eos = read.eos;
            self.packet = read.packet;
        }
        Ok(())
    }
}

struct Audio {
    format: Option<Format>,
    converter: Option<Converter>,
    packet: Option<Packet>,
    bytes: Vec<u8>,
    consumed: usize,
    base: Option<f64>,
    seek_to: Option<f64>,
    eos: bool,
    drained: bool,
}

impl Audio {
    fn new() -> Self {
        Self {
            format: None,
            converter: None,
            packet: None,
            bytes: Vec::new(),
            consumed: 0,
            base: None,
            seek_to: None,
            eos: false,
            drained: false,
        }
    }

    fn seek(&mut self, time: f64) {
        self.converter = None;
        self.packet = None;
        self.bytes.clear();
        self.consumed = 0;
        self.base = None;
        self.seek_to = Some(time);
        self.eos = false;
        self.drained = false;
    }

    fn read(&mut self, reader: &Reader) -> windows::core::Result<()> {
        if self.packet.is_some() || self.eos {
            return Ok(());
        }
        if self.format.is_none() {
            self.format = Some(reader.audio()?);
        }
        let read = reader.read(AUDIO)?;
        self.eos = read.eos;
        if read.changed {
            self.format = Some(reader.audio_format()?);
            self.converter = None;
        }
        self.packet = read.packet;
        Ok(())
    }

    fn skip_early(&mut self) -> windows::core::Result<()> {
        if let (Some(time), Some(packet), Some(format)) = (self.seek_to, &self.packet, self.format)
        {
            if packet.pts < time {
                let cut = ((time - packet.pts) * f64::from(format.rate)).ceil() as usize;
                if packet.bytes(|bytes| cut >= bytes.len() / format.stride())? {
                    self.packet = None;
                }
            }
        }
        Ok(())
    }

    fn convert(&mut self, destination: Format) -> windows::core::Result<()> {
        self.bytes.clear();
        self.consumed = 0;
        if let (Some(packet), Some(format)) = (self.packet.take(), self.format) {
            let keep_from = self.seek_to.take().unwrap_or(packet.pts);
            let skip = ((keep_from - packet.pts) * f64::from(format.rate)).ceil() as usize;
            let converter = self
                .converter
                .get_or_insert_with(|| Converter::new(format, destination));
            packet.bytes(|bytes| {
                let start = skip.saturating_mul(format.stride()).min(bytes.len());
                converter.push(&bytes[start..], &mut self.bytes);
            })?;
            if !self.bytes.is_empty() {
                self.base
                    .get_or_insert((packet.pts + skip as f64 / f64::from(format.rate)).max(0.0));
            }
        }
        if self.eos {
            if let Some(converter) = &mut self.converter {
                converter.finish(&mut self.bytes);
            }
        }
        Ok(())
    }
}

struct Seek {
    time: f64,
    started: Instant,
    previous: Option<Packet>,
    video_ready: bool,
}

struct Active {
    // Drop queued samples and scratch buffers before releasing the reader.
    video: Option<Video>,
    audio: Option<Audio>,
    engine: Engine,
    session: Arc<Session>,
    player: Player,
    state: Snapshot,
    sink_request: Option<SinkRequest>,
    retried_device: bool,
    wall: WallClock,
    clock: f64,
    started: Instant,
    seek: Option<Seek>,
    dirty: bool,
}

impl Active {
    fn open(
        session: Arc<Session>,
        source: Source,
        cached: Option<&WasapiSink>,
        #[cfg(not(feature = "release"))] mut trace: PlayTrace,
    ) -> Result<Self, Problem> {
        let started = Instant::now();
        // Recheck at Play as well: a previously local item may have been freed
        // since selection. This opens metadata without recalling its content.
        let file = super::worker::open_file(&source.path, 7).map_err(|_| Problem::File)?;
        if file.metadata().map_err(|_| Problem::File)?.len() == 0 {
            return Err(Problem::Empty);
        }
        drop(file);
        if session.stopped.get().is_some() {
            return Err(Problem::Playback);
        }
        if source.kind == Kind::Video && !source.gpu {
            return Err(Problem::Graphics);
        }
        #[cfg(not(feature = "release"))]
        let phase = {
            trace.times[2] = Some(started.elapsed());
            trace.memory[0] = working_set();
            Instant::now()
        };
        let mut sink_request = if source.kind == Kind::Audio {
            audio::prepare(cached).ok()
        } else {
            None
        };
        (*MF_STARTED.get_or_init(|| {
            start_media(oriel_shell::media_playback_available(), || {
                // SAFETY: both DLLs are loaded, initialized player MTA, one startup per process.
                unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }
            })
        }))?;
        #[cfg(not(feature = "release"))]
        let phase = {
            trace.times[3] = Some(phase.elapsed());
            trace.memory[1] = working_set();
            trace.times[14] = Some(session.play_at.elapsed());
            Instant::now()
        };
        let video_processing = (source.kind == Kind::Video).then_some(true);
        let mut create = |processing| {
            let reader = Reader::open(&source.path, processing)?;
            let has_audio = source.kind == Kind::Audio || reader.has_audio();
            // Discover the audio track before warming WASAPI for video. Device
            // setup still overlaps output type negotiation and the initial decode.
            if has_audio && sink_request.is_none() {
                sink_request = audio::prepare(cached).ok();
            }
            let video = if let Some(advanced) = processing {
                reader.select(VIDEO, true)?;
                Some(Video {
                    format: reader.video(source.frame_bound, advanced)?,
                    bound: source.frame_bound,
                    sample: source.sample,
                    back: Vec::new(),
                    packet: None,
                    eos: false,
                })
            } else {
                None
            };
            Ok((reader, video, has_audio))
        };
        let (reader, video, has_audio) = create(video_processing)
            .or_else(|error: Error| {
                if video_processing.is_some() && Problem::from_code(error.code()) != Problem::File {
                    create(Some(false))
                } else {
                    Err(error)
                }
            })
            .map_err(|error| Problem::decode(&error))?;
        let duration = reader.duration();
        let audio = if has_audio {
            reader
                .select(AUDIO, true)
                .map_err(|error| Problem::decode(&error))?;
            Some(Audio::new())
        } else {
            None
        };
        let sink_request = sink_request.filter(|_| has_audio);
        #[cfg(not(feature = "release"))]
        {
            let at = session.play_at.elapsed();
            trace.times[6] = Some(phase.elapsed());
            trace.times[9] = Some(at);
            trace.times[12] = Some(at);
            trace.times[15] = Some(at);
            trace.memory[3] = working_set();
        }
        let mut player = Player::default();
        player.play();
        Ok(Self {
            video,
            audio,
            engine: Engine::new(reader),
            session,
            player,
            state: Snapshot {
                phase: Phase::Loading,
                duration,
                #[cfg(not(feature = "release"))]
                trace,
                ..Snapshot::default()
            },
            sink_request,
            retried_device: false,
            wall: WallClock {
                base: 0.0,
                start: None,
            },
            clock: 0.0,
            started,
            seek: None,
            dirty: true,
        })
    }

    fn period(&self) -> Duration {
        if self.seek.is_some()
            || self.player.phase() == Phase::Loading
            || self.sink_request.is_some()
        {
            return READ_RETRY;
        }
        if self.player.phase() != Phase::Playing {
            return Duration::from_secs(1);
        }
        let audio_period = if self.audio.as_ref().is_some_and(|a| !a.drained) {
            AUDIO_TICK
        } else {
            Duration::from_millis(100)
        };
        let Some(video) = &self.video else {
            return audio_period;
        };
        if let Some(packet) = &video.packet {
            let clock = if self.audio.as_ref().is_none_or(|audio| audio.drained) {
                self.wall.position()
            } else {
                self.clock
            };
            let until = (packet.pts - clock - 0.005).clamp(0.0, 0.1);
            audio_period.min(Duration::from_secs_f64(until))
        } else if video.eos {
            audio_period
        } else {
            READ_RETRY
        }
    }

    fn input(&mut self, input: Input, sink: &mut Option<WasapiSink>) {
        if self.session.stopped.get().is_some() {
            return;
        }
        #[cfg(not(feature = "release"))]
        {
            let index = match input {
                Input::Pause => 0,
                Input::Seek(_) => 1,
                Input::Play => 2,
            };
            self.state.transport[index] += 1;
            self.dirty = true;
        }
        let command = match input {
            Input::Play => self.player.play(),
            Input::Pause => self.player.pause(),
            Input::Seek(time) => self.player.seek(time, self.state.duration),
        };
        match command {
            Some(Transport::Pause) => {
                let result = if self.audio.is_some() {
                    sink.as_mut().map_or(Ok(()), WasapiSink::stop)
                } else {
                    Ok(())
                };
                self.player.paused();
                self.state.phase = self.player.phase();
                self.state.position = self.position();
                self.wall.set(self.clock, false);
                self.dirty = true;
                if let Err(error) = result {
                    self.device_failed(sink, error);
                }
            }
            Some(Transport::Resume) => self.playing(),
            Some(Transport::Seek(time)) => {
                if self.audio.is_some() {
                    if let Some(error) = sink.as_mut().and_then(|sink| sink.reset().err()) {
                        self.device_failed(sink, error);
                    }
                }
                if self.player.phase() != Phase::Error {
                    self.begin_seek(time);
                }
            }
            _ => (),
        }
    }

    fn begin_seek(&mut self, time: f64) {
        if let Err(error) = self.engine.0.seek(time) {
            self.fail(Problem::from_code(error.code()));
            return;
        }
        if let Some(audio) = &mut self.audio {
            audio.seek(time);
        }
        if let Some(video) = &mut self.video {
            video.packet = None;
            video.eos = false;
        }
        self.wall.set(time, false);
        self.clock = time;
        self.state.position = time;
        self.seek = Some(Seek {
            time,
            started: Instant::now(),
            previous: None,
            video_ready: self.video.is_none(),
        });
        self.dirty = true;
    }

    fn tick(&mut self, sink: &mut Option<WasapiSink>) -> bool {
        if self.state.phase == Phase::Error {
            return false;
        }
        match self.step(sink) {
            Ok(frame) => frame,
            Err(Fault::Decode(error)) => {
                self.fail(Problem::decode(&error));
                false
            }
            Err(Fault::Device(error)) => {
                self.device_failed(sink, error);
                false
            }
        }
    }

    fn step(&mut self, sink: &mut Option<WasapiSink>) -> Result<bool, Fault> {
        if self.seek.is_some() {
            return self.step_seek();
        }
        if self.player.phase() == Phase::Paused {
            return Ok(false);
        }
        if self.player.phase() == Phase::Loading
            && self.started.elapsed() >= Duration::from_secs(15)
        {
            self.fail(Problem::Playback);
            return Ok(false);
        }
        // Deliver frame zero to the UI before configuring or draining the audio path.
        if self.state.frame.is_none() && self.video.is_some() && self.step_video(true)? {
            return Ok(true);
        }
        self.prepare_audio(sink)?;
        let padding = self.pump_audio(sink)?;
        let audio_clock = self
            .audio
            .as_ref()
            .zip(sink.as_ref())
            .and_then(|(audio, sink)| (sink.running && !audio.drained).then_some((audio, sink)))
            .zip(padding)
            .and_then(|((audio, sink), padding)| {
                audio.base.map(|base| {
                    base + sink.written.saturating_sub(u64::from(padding)) as f64
                        / f64::from(sink.format.rate)
                })
            });
        // Frame zero is already visible. Keep it in place while the first audio
        // packet is being prepared so switching clocks cannot rewind the picture.
        let waiting_for_audio = self.audio.as_ref().is_some_and(|audio| {
            !audio.drained && (self.sink_request.is_some() || audio.base.is_none())
        });
        self.clock = audio_clock
            .unwrap_or_else(|| {
                if waiting_for_audio {
                    self.clock
                } else {
                    self.wall.position()
                }
            })
            .max(0.0);

        if let Some(audio) = &mut self.audio {
            if audio.eos
                && audio.consumed == audio.bytes.len()
                && audio.packet.is_none()
                && padding == Some(0)
            {
                if !audio.drained {
                    audio.drained = true;
                    self.wall.set(self.clock, true);
                }
                if self.player.phase() == Phase::Loading && audio.base.is_none() {
                    return Err(Fault::Decode(Error::from_hresult(MF_E_INVALIDMEDIATYPE)));
                }
            }
        }
        let frame = self.step_video(false)?;
        if self
            .video
            .as_ref()
            .is_some_and(|v| v.eos && self.state.frame.is_none())
        {
            return Err(Fault::Decode(Error::from_hresult(MF_E_INVALIDMEDIATYPE)));
        }
        // Publish any frame from this pass before retiring an exhausted stream.
        if !frame
            && self.audio.as_ref().is_none_or(|audio| audio.drained)
            && self
                .video
                .as_ref()
                .is_none_or(|video| video.eos && video.packet.is_none())
        {
            self.player.ended();
            self.state.phase = self.player.phase();
            self.state.position = 0.0;
            self.state.frame = None;
        } else if self.player.sample_due(self.started.elapsed()) {
            self.state.position = self.position();
            self.dirty = true;
        }
        Ok(frame)
    }

    fn prepare_audio(&mut self, sink: &mut Option<WasapiSink>) -> Result<(), Fault> {
        let Some(audio) = &mut self.audio else {
            return Ok(());
        };
        // Audio decoder setup and the first packet overlap the WASAPI initialization.
        if let Err(error) = audio.read(&self.engine.0) {
            if self.video.is_none() {
                return Err(Fault::Decode(error));
            }
            self.disable_audio();
            return Ok(());
        }
        #[cfg(not(feature = "release"))]
        if audio.packet.is_some() {
            self.state.trace.times[16].get_or_insert_with(|| self.session.play_at.elapsed());
        }
        if let Some(request) = &self.sink_request {
            let ready = match request.try_recv() {
                Ok(ready) => ready.map_err(Fault::Device)?,
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => {
                    return Err(Fault::Device(Error::from_hresult(E_FAIL)))
                }
            };
            if let Some(ready) = ready {
                *sink = Some(WasapiSink::new(ready).map_err(Fault::Device)?);
            }
            self.sink_request = None;
            #[cfg(not(feature = "release"))]
            self.state.trace.times[17].get_or_insert_with(|| self.session.play_at.elapsed());
        }
        if sink.is_none() {
            return Err(Fault::Device(Error::from_hresult(E_FAIL)));
        }
        Ok(())
    }

    fn pump_audio(&mut self, sink: &mut Option<WasapiSink>) -> Result<Option<u32>, Fault> {
        if self.sink_request.is_some() {
            return Ok(None);
        }
        let (Some(audio), Some(sink)) = (&mut self.audio, sink.as_mut()) else {
            return Ok(None);
        };
        if audio.drained {
            return Ok(Some(0));
        }
        let mut padding = sink.padding().map_err(Fault::Device)?;
        let stride = sink.format.stride();
        for _ in 0..6 {
            if padding >= sink.frames || self.session.stopped.get().is_some() {
                break;
            }
            if audio.consumed == audio.bytes.len() {
                audio.read(&self.engine.0).map_err(Fault::Decode)?;
                audio.skip_early().map_err(Fault::Decode)?;
                audio.convert(sink.format).map_err(Fault::Decode)?;
                if audio.bytes.is_empty() {
                    if audio.eos {
                        break;
                    }
                    continue;
                }
            }
            let next =
                (audio.consumed + (sink.frames - padding) as usize * stride).min(audio.bytes.len());
            padding += sink
                .write(&audio.bytes[audio.consumed..next])
                .map_err(Fault::Device)?;
            audio.consumed = next;
        }
        let due = self.video.is_none()
            || audio
                .base
                .is_some_and(|base| base <= self.wall.position() + 0.050);
        if !sink.running && padding > 0 && due {
            sink.start().map_err(Fault::Device)?;
            #[cfg(not(feature = "release"))]
            if self.state.audio_started.is_none() {
                let at = self.session.play_at.elapsed();
                self.state.audio_started = Some(at);
                self.state.trace.times[10].get_or_insert(at);
                self.state.trace.memory[4] = working_set();
                self.dirty = true;
            }
            self.playing();
        }
        Ok(Some(padding))
    }

    fn step_video(&mut self, first: bool) -> Result<bool, Fault> {
        let Some(video) = &mut self.video else {
            return Ok(false);
        };
        // Keep catch-up bounded so audio and transport commands stay serviced.
        let slice = Instant::now();
        for _ in 0..3 {
            if self.session.stopped.get().is_some() || slice.elapsed() >= Duration::from_millis(8) {
                break;
            }
            video.read(&self.engine.0).map_err(Fault::Decode)?;
            let Some(packet) = &video.packet else {
                return Ok(false);
            };
            if !first && packet.pts > self.clock + 0.005 {
                return Ok(false);
            }
            let packet = video.packet.take().unwrap();
            if !first && !video.eos && packet.pts < self.clock - 0.100 {
                continue;
            }
            if first {
                self.wall.set(packet.pts.max(0.0), true);
                self.clock = self.wall.base;
            }
            self.show(packet)?;
            if first {
                self.playing();
            }
            return Ok(true);
        }
        Ok(false)
    }

    fn show(&mut self, packet: Packet) -> Result<(), Fault> {
        let Some(video) = &mut self.video else {
            return Ok(());
        };
        let before = self.state.frame.as_ref().map(Arc::as_ptr);
        video
            .format
            .publish(packet, &mut self.state.frame, &mut video.back, video.sample)
            .map_err(Fault::Decode)?;
        self.dirty |= before != self.state.frame.as_ref().map(Arc::as_ptr);
        #[cfg(not(feature = "release"))]
        if self.state.trace.times[11].is_none() {
            let at = self.session.play_at.elapsed();
            self.state.trace.times[10].get_or_insert(at);
            self.state.trace.times[11] = Some(at);
            self.state.trace.memory[4] = working_set();
            self.state.trace.frame_bytes = video.back.len() * 2;
        }
        Ok(())
    }

    fn step_seek(&mut self) -> Result<bool, Fault> {
        let Some(mut seek) = self.seek.take() else {
            return Ok(false);
        };
        let mut frame = false;
        let slice = Instant::now();
        let expired = seek.started.elapsed() >= Duration::from_millis(750);
        for _ in 0..4 {
            if self.session.stopped.get().is_some() || slice.elapsed() >= Duration::from_millis(8) {
                break;
            }
            if let Some(audio) = &mut self.audio {
                audio.read(&self.engine.0).map_err(Fault::Decode)?;
                if !expired {
                    audio.skip_early().map_err(Fault::Decode)?;
                }
            }
            if let Some(video) = self.video.as_mut().filter(|_| !seek.video_ready) {
                video.read(&self.engine.0).map_err(Fault::Decode)?;
                if let Some(packet) = video.packet.take() {
                    if expired || packet.pts >= seek.time - 0.050 {
                        self.show(packet)?;
                        seek.video_ready = true;
                        frame = true;
                    } else {
                        seek.previous = Some(packet);
                    }
                } else if video.eos || expired {
                    if let Some(packet) = seek.previous.take() {
                        self.show(packet)?;
                        frame = true;
                    }
                    seek.video_ready = true;
                }
            }
            let audio_ready = self
                .audio
                .as_ref()
                .is_none_or(|a| a.eos || a.packet.is_some());
            if expired || seek.video_ready && audio_ready {
                if expired {
                    if let Some(audio) = &mut self.audio {
                        audio.seek_to = None;
                    }
                }
                let command = self.player.seeked();
                #[cfg(not(feature = "release"))]
                {
                    self.state.transport[3] += 1;
                }
                self.dirty = true;
                self.wall
                    .set(seek.time, self.player.phase() == Phase::Playing);
                match command {
                    Some(Transport::Seek(time)) => self.begin_seek(time),
                    Some(Transport::Resume) => self.playing(),
                    _ => (),
                }
                return Ok(frame);
            }
        }
        self.seek = Some(seek);
        Ok(frame)
    }

    fn position(&self) -> f64 {
        if self.state.duration > 0.0 {
            self.clock.min(self.state.duration)
        } else {
            self.clock
        }
    }

    fn playing(&mut self) {
        if self.player.phase() == Phase::Playing {
            return;
        }
        self.player.playing();
        self.state.phase = self.player.phase();
        self.wall.set(self.clock, true);
        self.dirty = true;
        #[cfg(not(feature = "release"))]
        self.state.trace.times[13].get_or_insert_with(|| self.session.play_at.elapsed());
    }

    fn disable_audio(&mut self) {
        self.sink_request = None;
        self.audio = None;
        let _ = self.engine.0.select(AUDIO, false);
        self.wall.set(
            self.clock,
            self.player.phase() == Phase::Playing && self.seek.is_none(),
        );
    }

    fn device_failed(&mut self, sink: &mut Option<WasapiSink>, error: Error) {
        *sink = None;
        if audio::invalidated(&error)
            && !self.retried_device
            && self.seek.is_none()
            && self.state.duration > 0.0
        {
            self.retried_device = true;
            self.sink_request = audio::prepare(None).ok();
            if self.sink_request.is_some() {
                self.begin_seek(self.clock);
                return;
            }
        }
        if self.video.is_some() {
            self.disable_audio();
        } else {
            self.fail(Problem::AudioDevice);
        }
    }

    fn fail(&mut self, problem: Problem) {
        self.player.failed();
        self.state.phase = self.player.phase();
        self.state.problem = Some(problem);
        self.state.frame = None;
    }
}

enum Fault {
    Decode(Error),
    Device(Error),
}

impl Problem {
    fn decode(error: &Error) -> Self {
        match Self::from_code(error.code()) {
            Self::Playback => Self::Unsupported,
            problem => problem,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_media_components_have_a_dedicated_playback_message() {
        let problem = start_media(false, || panic!("must not call MFStartup")).unwrap_err();
        assert_eq!(problem, Problem::MissingComponents);
        assert_eq!(
            crate::strings::ZH.preview_media_error(problem),
            "系统缺少媒体组件"
        );
    }

    #[test]
    fn maps_file_device_and_codec_errors() {
        assert_eq!(
            Problem::from_code(ERROR_SHARING_VIOLATION.to_hresult()),
            Problem::File
        );
        assert_eq!(
            Problem::from_code(ERROR_FILE_NOT_FOUND.to_hresult()),
            Problem::File
        );
        assert_eq!(
            Problem::from_code(AUDCLNT_E_DEVICE_INVALIDATED),
            Problem::AudioDevice
        );
        assert_eq!(
            Problem::from_code(AUDCLNT_E_SERVICE_NOT_RUNNING),
            Problem::AudioDevice
        );
        assert_eq!(
            Problem::from_code(MF_E_TOPO_CODEC_NOT_FOUND),
            Problem::Unsupported
        );
        assert_eq!(
            Problem::from_code(MF_E_INVALID_FILE_FORMAT),
            Problem::Unsupported
        );
    }
}
