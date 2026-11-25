//! One lazy MTA per window. It owns every Media Engine call, including Shutdown.

use super::WM_PREVIEW_MEDIA;
use oriel_preview::media::{self, Kind, Phase, Player, Transport};
use oriel_render::video::{RenderDevice, VideoProducer, VideoSurface};
use std::{
    ffi::c_void,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
        Arc, OnceLock, Weak,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{IUnknown, IUnknown_Vtbl, Interface, BSTR, GUID, HRESULT, PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        Graphics::{Direct3D11::ID3D11Device, Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM},
        Media::MediaFoundation::*,
        System::{Com::*, Threading::SetEvent},
        UI::{Shell::UrlCreateFromPathW, WindowsAndMessaging::PostMessageW},
    },
};

static MF_STARTED: OnceLock<Result<(), HRESULT>> = OnceLock::new();
#[cfg(not(feature = "release"))]
static LIVE_ENGINES: AtomicU32 = AtomicU32::new(0);
#[cfg(not(feature = "release"))]
static CREATED_ENGINES: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Problem {
    Unsupported,
    AudioDevice,
    File,
    Empty,
    Graphics,
    Playback,
}

impl Problem {
    fn from_code(code: HRESULT) -> Self {
        match code {
            MF_E_NO_AUDIO_PLAYBACK_DEVICE
            | MF_E_AUDIO_PLAYBACK_DEVICE_INVALIDATED
            | MF_E_AUDIO_PLAYBACK_DEVICE_IN_USE
            | MF_E_AUDIO_SERVICE_NOT_RUNNING => Self::AudioDevice,
            MF_E_UNSUPPORTED_BYTESTREAM_TYPE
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
    pub times: [Option<Duration>; 16],
    pub memory: [usize; 5],
    pub frame_bytes: usize,
}

#[cfg(not(feature = "release"))]
impl PlayTrace {
    pub const TIMES: [&str; 16] = [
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
    pub render: Option<RenderDevice>,
    pub frame_bound: [u32; 2],
    pub sample: bool,
}

enum Command {
    Open(Arc<Session>, Source),
    Input(Arc<Session>, Input),
    Event {
        session: Weak<Session>,
        event: u32,
        status: u32,
        #[cfg(not(feature = "release"))]
        at: Duration,
    },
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
                tx: tx.clone(),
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
    tx: Sender<Command>,
    wake: Arc<Wake>,
    quitting: Arc<AtomicBool>,
    #[cfg(not(feature = "release"))]
    released: Sender<ReleaseTrace>,
}

impl PlayerThread {
    fn run(self, rx: Receiver<Command>) {
        #[cfg(not(feature = "release"))]
        let entered = Instant::now();
        // SAFETY: fresh thread; the apartment guard balances a successful init.
        let apartment = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }
            .ok()
            .map(|_| Apartment);
        #[cfg(not(feature = "release"))]
        let coinit = entered.elapsed();
        let mut active: Option<Active> = None;
        while !self.quitting.load(Ordering::Acquire) {
            if active
                .as_ref()
                .is_some_and(|a| a.session.stopped.get().is_some())
            {
                self.retire(active.take().unwrap());
            }
            let command = if let Some(a) = &active {
                let period = a.period();
                match rx.recv_timeout(period) {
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
                        self.retire(previous);
                    }
                    let result = if apartment.is_some() {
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
                        Active::open(
                            session.clone(),
                            source,
                            self.tx.clone(),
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
                        a.input(input);
                    }
                }
                Command::Event {
                    session,
                    event,
                    status,
                    #[cfg(not(feature = "release"))]
                    at,
                } => {
                    if let Some(a) = active
                        .as_mut()
                        .filter(|a| Weak::ptr_eq(&session, &Arc::downgrade(&a.session)))
                    {
                        a.event(
                            event,
                            status,
                            #[cfg(not(feature = "release"))]
                            at,
                        );
                    }
                }
                Command::Wake => (),
            }
            if let Some(a) = &mut active {
                if a.session.stopped.get().is_some() || self.quitting.load(Ordering::Acquire) {
                    continue;
                }
                let frame_ready = a.tick();
                if matches!(a.state.phase, Phase::Error | Phase::Ended) {
                    let done = active.take().unwrap();
                    let session = done.session.clone();
                    let state = done.state.clone();
                    self.retire(done);
                    self.publish(&session, state);
                } else if std::mem::take(&mut a.dirty) {
                    self.publish(&a.session, a.state.clone());
                } else if frame_ready {
                    self.wake.post();
                }
            }
        }
        // Drop runs Shutdown before COM teardown, on this thread only.
        drop(active);
    }

    fn publish(&self, session: &Session, state: Snapshot) {
        if session.updates.send(state).is_ok() {
            self.wake.post();
        }
    }

    fn retire(&self, active: Active) {
        let Active {
            engine,
            video,
            session,
            state,
            ..
        } = active;
        #[cfg(not(feature = "release"))]
        let stopped = session.stopped.get().copied();
        #[cfg(feature = "release")]
        let _ = session;
        #[cfg(not(feature = "release"))]
        let before = stopped.map(|_| working_set()).unwrap_or_default();
        drop(state);
        drop(engine);
        #[cfg(not(feature = "release"))]
        let after_engine = stopped.map(|_| working_set()).unwrap_or_default();
        if let Some(mut video) = video {
            video.producer = None;
            if !self.quitting.load(Ordering::Acquire) {
                RenderDevice::trim_media_device(&video.media);
            }
        }
        #[cfg(not(feature = "release"))]
        let after_device = stopped.map(|_| working_set()).unwrap_or_default();
        #[cfg(not(feature = "release"))]
        if let Some(stopped) = stopped {
            let _ = self.released.send(ReleaseTrace {
                elapsed: stopped.elapsed(),
                working_set: [before, after_engine, after_device],
            });
            self.wake.post();
        }
    }

    fn released_without_engine(&self, session: &Session) {
        #[cfg(not(feature = "release"))]
        if let Some(stopped) = session.stopped.get() {
            let _ = self.released.send(ReleaseTrace {
                elapsed: stopped.elapsed(),
                working_set: [working_set(); 3],
            });
            self.wake.post();
        }
        #[cfg(feature = "release")]
        let _ = session;
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: paired with this thread's successful CoInitializeEx.
        unsafe { CoUninitialize() };
    }
}

struct Engine(IMFMediaEngine);

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: apartment-local engine, shutdown exactly once after creation.
        unsafe {
            let _ = self.0.Shutdown();
        }
        #[cfg(not(feature = "release"))]
        LIVE_ENGINES.fetch_sub(1, Ordering::AcqRel);
    }
}

struct Video {
    media: ID3D11Device,
    render: RenderDevice,
    bound: [u32; 2],
    sample: bool,
    producer: Option<VideoProducer>,
    dimensions: [u32; 2],
}

struct Active {
    engine: Engine,
    session: Arc<Session>,
    player: Player,
    state: Snapshot,
    video: Option<Video>,
    started: Instant,
    next_video_tick: Instant,
    refresh_frame: Option<Instant>,
    dirty: bool,
}

impl Active {
    fn open(
        session: Arc<Session>,
        source: Source,
        commands: Sender<Command>,
        #[cfg(not(feature = "release"))] mut trace: PlayTrace,
    ) -> Result<Self, Problem> {
        let started = Instant::now();
        // An explicit Play may open and hydrate the file. Selection never uses this path.
        let file = std::fs::File::open(&source.path).map_err(|_| Problem::File)?;
        if file.metadata().map_err(|_| Problem::File)?.len() == 0 {
            return Err(Problem::Empty);
        }
        drop(file);
        if session.stopped.get().is_some() {
            return Err(Problem::Playback);
        }
        #[cfg(not(feature = "release"))]
        let phase = {
            trace.times[2] = Some(started.elapsed());
            trace.memory[0] = working_set();
            Instant::now()
        };
        // SAFETY: worker MTA; one successful startup is held for process lifetime.
        // This never pairs with a blocking MFShutdown on a UI/exit path.
        MF_STARTED
            .get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.map_err(|e| e.code()))
            .map_err(Problem::from_code)?;
        #[cfg(not(feature = "release"))]
        {
            trace.times[3] = Some(phase.elapsed());
            trace.memory[1] = working_set();
        }
        #[cfg(not(feature = "release"))]
        let phase = Instant::now();
        let video = if source.kind == Kind::Video {
            let render = source.render.ok_or(Problem::Graphics)?;
            let media = render
                .create_media_device()
                .map_err(|_| Problem::Graphics)?;
            Some(Video {
                media,
                render,
                bound: source.frame_bound,
                sample: source.sample,
                producer: None,
                dimensions: [0; 2],
            })
        } else {
            None
        };
        #[cfg(not(feature = "release"))]
        {
            trace.times[4] = video.as_ref().map(|_| phase.elapsed());
        }
        let url = file_url(&source.path).map_err(|_| Problem::File)?;
        let engine = Self::create_engine(
            &session,
            commands,
            video.as_ref(),
            #[cfg(not(feature = "release"))]
            &mut trace,
        )?;
        // SAFETY: configure this source solely on the owning player MTA.
        unsafe {
            if session.stopped.get().is_none() {
                #[cfg(not(feature = "release"))]
                let autoplay = Instant::now();
                engine
                    .0
                    .SetAutoPlay(true)
                    .map_err(|e| Problem::from_code(e.code()))?;
                #[cfg(not(feature = "release"))]
                let set_source = {
                    trace.times[8] = Some(autoplay.elapsed());
                    Instant::now()
                };
                #[cfg(not(feature = "release"))]
                {
                    trace.times[12] = Some(set_source.saturating_duration_since(session.play_at));
                }
                engine
                    .0
                    .SetSource(&url)
                    .map_err(|e| Problem::from_code(e.code()))?;
                #[cfg(not(feature = "release"))]
                {
                    trace.times[7] = Some(set_source.elapsed());
                }
            }
        }
        let mut player = Player::default();
        player.play();
        Ok(Self {
            engine,
            session,
            player,
            state: Snapshot {
                phase: Phase::Loading,
                #[cfg(not(feature = "release"))]
                trace,
                ..Snapshot::default()
            },
            video,
            started,
            next_video_tick: started,
            refresh_frame: None,
            dirty: false,
        })
    }

    fn create_engine(
        session: &Arc<Session>,
        commands: Sender<Command>,
        video: Option<&Video>,
        #[cfg(not(feature = "release"))] trace: &mut PlayTrace,
    ) -> Result<Engine, Problem> {
        let callback = Notify::create(Arc::downgrade(session), commands);
        // SAFETY: create/configure the engine solely on the initialized owning MTA.
        unsafe {
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 3).map_err(|e| Problem::from_code(e.code()))?;
            let attrs = attrs.ok_or(Problem::Playback)?;
            attrs
                .SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &callback)
                .map_err(|_| Problem::Playback)?;
            #[cfg(not(feature = "release"))]
            let phase = Instant::now();
            let mut flags = MF_MEDIA_ENGINE_REAL_TIME_MODE.0 as u32;
            if let Some(v) = video {
                let mut manager = None;
                let mut token = 0;
                MFCreateDXGIDeviceManager(&mut token, &mut manager)
                    .map_err(|_| Problem::Graphics)?;
                let manager = manager.ok_or(Problem::Graphics)?;
                manager
                    .ResetDevice(&v.media, token)
                    .map_err(|_| Problem::Graphics)?;
                attrs
                    .SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)
                    .map_err(|_| Problem::Graphics)?;
                attrs
                    .SetUINT32(
                        &MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
                        DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32,
                    )
                    .map_err(|_| Problem::Graphics)?;
            } else {
                flags |= MF_MEDIA_ENGINE_AUDIOONLY.0 as u32;
            }
            #[cfg(not(feature = "release"))]
            {
                trace.times[5] = video.map(|_| phase.elapsed());
                trace.memory[2] = working_set();
            }
            #[cfg(not(feature = "release"))]
            let phase = Instant::now();
            let factory: IMFMediaEngineClassFactory = CoCreateInstance(
                &CLSID_MFMediaEngineClassFactory,
                None::<&IUnknown>,
                CLSCTX_INPROC_SERVER,
            )
            .map_err(|e| Problem::from_code(e.code()))?;
            if session.stopped.get().is_some() {
                return Err(Problem::Playback);
            }
            let engine = Engine(
                factory
                    .CreateInstance(flags, &attrs)
                    .map_err(|e| Problem::from_code(e.code()))?,
            );
            #[cfg(not(feature = "release"))]
            {
                trace.times[6] = Some(phase.elapsed());
                trace.memory[3] = working_set();
                LIVE_ENGINES.fetch_add(1, Ordering::AcqRel);
                CREATED_ENGINES.fetch_add(1, Ordering::Relaxed);
            }
            Ok(engine)
        }
    }

    fn period(&self) -> Duration {
        if self.video.is_some()
            && (self.state.phase == Phase::Playing || self.refresh_frame.is_some())
        {
            self.next_video_tick
                .saturating_duration_since(Instant::now())
        } else if matches!(self.state.phase, Phase::Playing | Phase::Loading) {
            Duration::from_millis(50)
        } else {
            Duration::from_secs(1)
        }
    }

    fn input(&mut self, input: Input) {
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
        self.transport(command);
    }

    fn transport(&mut self, command: Option<Transport>) {
        // SAFETY: all transport calls use this thread's own engine.
        let result = unsafe {
            match command {
                Some(Transport::Resume) => self.engine.0.Play(),
                Some(Transport::Pause) => self.engine.0.Pause(),
                Some(Transport::Seek(time)) => {
                    self.request_frame();
                    self.engine.0.SetCurrentTime(time)
                }
                _ => return,
            }
        };
        match result {
            Err(e) => self.fail(Problem::from_code(e.code())),
            Ok(()) if command == Some(Transport::Pause) => self.paused(),
            Ok(()) => (),
        }
    }

    fn request_frame(&mut self) {
        let now = Instant::now();
        self.refresh_frame = self.video.is_some().then(|| now + Duration::from_secs(2));
        self.next_video_tick = now;
    }

    fn paused(&mut self) {
        self.sample_time();
        // SAFETY: owner-thread query on the live engine.
        if unsafe { self.engine.0.IsEnded().as_bool() }
            || media::is_ended(true, self.state.position, self.state.duration)
        {
            self.end();
        } else {
            self.player.paused();
            self.state.phase = self.player.phase();
        }
    }

    fn event(&mut self, event: u32, status: u32, #[cfg(not(feature = "release"))] at: Duration) {
        #[cfg(not(feature = "release"))]
        {
            let index = match MF_MEDIA_ENGINE_EVENT(event as i32) {
                MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA => Some(9),
                MF_MEDIA_ENGINE_EVENT_CANPLAY => Some(10),
                MF_MEDIA_ENGINE_EVENT_LOADSTART => Some(14),
                MF_MEDIA_ENGINE_EVENT_DURATIONCHANGE => Some(15),
                _ => None,
            };
            if let Some(index) = index {
                self.state.trace.times[index].get_or_insert(at);
                self.dirty = true;
            }
        }
        // SAFETY: event forwarding never calls MF; all queries use the owner here.
        unsafe {
            match MF_MEDIA_ENGINE_EVENT(event as i32) {
                MF_MEDIA_ENGINE_EVENT_ERROR => {
                    let code = self
                        .engine
                        .0
                        .GetError()
                        .ok()
                        .and_then(|e| e.GetExtendedErrorCode().err())
                        .map_or(HRESULT(status as i32), |e| e.code());
                    let problem = Problem::from_code(code);
                    self.fail(if problem == Problem::Playback {
                        Problem::Unsupported
                    } else {
                        problem
                    });
                }
                MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA | MF_MEDIA_ENGINE_EVENT_DURATIONCHANGE => {
                    self.sample_time()
                }
                MF_MEDIA_ENGINE_EVENT_CANPLAY if self.player.phase() == Phase::Loading => {
                    self.request_frame();
                }
                MF_MEDIA_ENGINE_EVENT_PLAYING if !self.engine.0.IsPaused().as_bool() => {
                    self.player.playing();
                    self.state.phase = self.player.phase();
                    #[cfg(not(feature = "release"))]
                    self.state.trace.times[13].get_or_insert(at);
                    #[cfg(not(feature = "release"))]
                    if self.state.audio_started.is_none() && self.engine.0.HasAudio().as_bool() {
                        self.state.audio_started = Some(at);
                        self.state.trace.memory[4] = working_set();
                    }
                    self.dirty = true;
                }
                MF_MEDIA_ENGINE_EVENT_PAUSE
                    if self.player.phase() == Phase::Playing
                        && self.engine.0.IsPaused().as_bool() =>
                {
                    self.paused();
                }
                MF_MEDIA_ENGINE_EVENT_ENDED => self.end(),
                MF_MEDIA_ENGINE_EVENT_SEEKED => {
                    #[cfg(not(feature = "release"))]
                    {
                        self.state.transport[3] += 1;
                    }
                    self.sample_time();
                    self.request_frame();
                    let command = self.player.seeked();
                    self.transport(command);
                }
                _ => (),
            }
        }
    }

    fn tick(&mut self) -> bool {
        if self.player.phase() == Phase::Loading
            && self.started.elapsed() >= Duration::from_secs(15)
        {
            self.fail(Problem::Playback);
        }
        if self.player.sample_due(self.started.elapsed()) {
            self.sample_time();
            // SAFETY: engine is live on this MTA.
            if unsafe {
                self.engine.0.IsEnded().as_bool()
                    || media::is_ended(
                        self.engine.0.IsPaused().as_bool(),
                        self.state.position,
                        self.state.duration,
                    )
            } {
                self.end();
            }
        }
        let now = Instant::now();
        if self.refresh_frame.is_some_and(|until| now >= until) {
            self.refresh_frame = None;
        }
        if (self.player.phase() == Phase::Playing || self.refresh_frame.is_some())
            && now >= self.next_video_tick
        {
            self.next_video_tick = now + Duration::from_millis(8);
            if let Some(video) = &mut self.video {
                match video.tick(&self.engine.0) {
                    Ok(Some(surface)) => {
                        #[cfg(not(feature = "release"))]
                        if self.state.trace.times[11].is_none() {
                            self.state.trace.times[11] = Some(self.session.play_at.elapsed());
                            self.state.trace.memory[4] = working_set();
                            self.state.trace.frame_bytes =
                                surface.size[0] as usize * surface.size[1] as usize * 4 * 2;
                        }
                        if self
                            .state
                            .frame
                            .as_ref()
                            .is_none_or(|old| !Arc::ptr_eq(old, &surface))
                        {
                            // Publish the surface once; later frames update its sequence.
                            self.state.frame = Some(surface);
                            self.dirty = true;
                        }
                        self.refresh_frame = None;
                        return true;
                    }
                    Ok(None) => (),
                    Err(_) => self.fail(Problem::Graphics),
                }
            }
        }
        false
    }

    fn sample_time(&mut self) {
        // SAFETY: reads from the engine on the owning MTA only.
        let (position, duration) =
            unsafe { (self.engine.0.GetCurrentTime(), self.engine.0.GetDuration()) };
        self.state.position = if position.is_finite() {
            position.max(0.0)
        } else {
            0.0
        };
        self.state.duration = if duration.is_finite() {
            duration.max(0.0)
        } else {
            0.0
        };
        self.dirty = true;
    }

    fn end(&mut self) {
        self.player.ended();
        self.state.phase = self.player.phase();
        self.state.position = 0.0;
        self.state.frame = None;
        self.refresh_frame = None;
    }

    fn fail(&mut self, problem: Problem) {
        self.player.failed();
        self.state.phase = self.player.phase();
        self.state.problem = Some(problem);
        self.state.frame = None;
        self.refresh_frame = None;
    }
}

impl Video {
    fn tick(
        &mut self,
        engine: &IMFMediaEngine,
    ) -> windows::core::Result<Option<Arc<VideoSurface>>> {
        // SAFETY: engine owned by this thread. Test S_OK explicitly because
        // OnVideoStreamTick returns S_FALSE when there is no fresh frame.
        unsafe {
            if !engine.HasVideo().as_bool() {
                return Ok(None);
            }
            let mut pts = 0;
            let hr = (engine.vtable().OnVideoStreamTick)(engine.as_raw(), &mut pts);
            if hr == S_FALSE {
                return Ok(None);
            }
            hr.ok()?;
            let (mut w, mut h) = (0, 0);
            engine.GetNativeVideoSize(Some(&mut w), Some(&mut h))?;
            if w == 0 || h == 0 {
                return Ok(None);
            }
            if self.dimensions != [w, h] {
                self.dimensions = [w, h];
                // Use the display aspect ratio for anamorphic content when supplied.
                let (mut x, mut y) = (0, 0);
                if engine
                    .GetVideoAspectRatio(Some(&mut x), Some(&mut y))
                    .is_ok()
                    && x > 0
                    && y > 0
                {
                    w = ((f64::from(h) * f64::from(x) / f64::from(y)).round() as u32).max(1);
                }
                let scale = (f64::from(self.bound[0]) / f64::from(w))
                    .min(f64::from(self.bound[1]) / f64::from(h))
                    .min(1.0);
                let size = [w, h].map(|n| ((f64::from(n) * scale).round() as u32).max(1));
                self.producer = Some(VideoProducer::new(
                    self.render.clone(),
                    &self.media,
                    size,
                    self.sample,
                )?);
            }
            let producer = self.producer.as_ref().unwrap();
            let [w, h] = producer.surface.size;
            let dst = RECT {
                left: 0,
                top: 0,
                right: w as i32,
                bottom: h as i32,
            };
            let border = MFARGB {
                rgbAlpha: 255,
                ..Default::default()
            };
            let transferred = producer.transfer(|texture| {
                engine.TransferVideoFrame(texture, None, &dst, Some(&border))?;
                Ok(true)
            })?;
            Ok(transferred.then(|| producer.surface.clone()))
        }
    }
}

fn file_url(path: &Path) -> windows::core::Result<BSTR> {
    let path: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut url = vec![0; 32_768];
    let mut len = url.len() as u32;
    // SAFETY: NUL-terminated source and writable UTF-16 output of the supplied size.
    unsafe {
        UrlCreateFromPathW(PCWSTR(path.as_ptr()), PWSTR(url.as_mut_ptr()), &mut len, 0)?;
    }
    BSTR::from_wide(&url[..len as usize])
}

/// The two-interface COM callback owns only thread-safe message data. A small
/// explicit vtable keeps windows-core a transitive dependency of this crate.
#[repr(C)]
struct Notify {
    vtable: *const IMFMediaEngineNotify_Vtbl,
    refs: AtomicU32,
    session: Weak<Session>,
    tx: Sender<Command>,
}

impl Notify {
    const VTABLE: IMFMediaEngineNotify_Vtbl = IMFMediaEngineNotify_Vtbl {
        base__: IUnknown_Vtbl {
            QueryInterface: Self::query,
            AddRef: Self::add_ref,
            Release: Self::release,
        },
        EventNotify: Self::event,
    };

    fn create(session: Weak<Session>, tx: Sender<Command>) -> IMFMediaEngineNotify {
        let object = Box::new(Self {
            vtable: &Self::VTABLE,
            refs: AtomicU32::new(1),
            session,
            tx,
        });
        // SAFETY: repr(C) vtable at offset zero and one owned initial reference.
        unsafe { IMFMediaEngineNotify::from_raw(Box::into_raw(object).cast()) }
    }

    fn forward(&self, event: u32, status: u32) {
        #[cfg(not(feature = "release"))]
        let Some(live) = self.session.upgrade() else {
            return;
        };
        let _ = self.tx.send(Command::Event {
            session: self.session.clone(),
            event,
            status,
            #[cfg(not(feature = "release"))]
            at: live.play_at.elapsed(),
        });
    }

    unsafe extern "system" fn query(
        this: *mut c_void,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> HRESULT {
        if out.is_null() || iid.is_null() {
            return E_POINTER;
        }
        // SAFETY: COM provides readable IID and writable interface output.
        unsafe {
            *out = std::ptr::null_mut();
            if *iid != IUnknown::IID && *iid != IMFMediaEngineNotify::IID {
                return E_NOINTERFACE;
            }
            Self::add_ref(this);
            *out = this;
        }
        S_OK
    }

    unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
        // SAFETY: COM calls through a live interface reference.
        unsafe { &*this.cast::<Self>() }
            .refs
            .fetch_add(1, Ordering::Relaxed)
            + 1
    }

    unsafe extern "system" fn release(this: *mut c_void) -> u32 {
        // SAFETY: COM transfers one live reference back. Only the final release frees it.
        let left = unsafe { &*this.cast::<Self>() }
            .refs
            .fetch_sub(1, Ordering::AcqRel)
            - 1;
        if left == 0 {
            // SAFETY: the final reference was just released; reconstruct the original Box.
            drop(unsafe { Box::from_raw(this.cast::<Self>()) });
        }
        left
    }

    unsafe extern "system" fn event(
        this: *mut c_void,
        event: u32,
        param1: usize,
        param2: u32,
    ) -> HRESULT {
        match MF_MEDIA_ENGINE_EVENT(event as i32) {
            MF_MEDIA_ENGINE_EVENT_NOTIFYSTABLESTATE => {
                // SAFETY: this event supplies an MF-owned event handle to signal synchronously.
                let _ = unsafe { SetEvent(HANDLE(param1 as *mut _)) };
            }
            #[cfg(not(feature = "release"))]
            MF_MEDIA_ENGINE_EVENT_LOADSTART => {
                // SAFETY: COM holds a live reference for this callback.
                unsafe { &*this.cast::<Self>() }.forward(event, param2);
            }
            MF_MEDIA_ENGINE_EVENT_ERROR
            | MF_MEDIA_ENGINE_EVENT_PLAYING
            | MF_MEDIA_ENGINE_EVENT_PAUSE
            | MF_MEDIA_ENGINE_EVENT_ENDED
            | MF_MEDIA_ENGINE_EVENT_SEEKED
            | MF_MEDIA_ENGINE_EVENT_CANPLAY
            | MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA
            | MF_MEDIA_ENGINE_EVENT_DURATIONCHANGE => {
                // SAFETY: callbacks hold a live reference; fields are immutable and thread-safe.
                let this = unsafe { &*this.cast::<Self>() };
                this.forward(event, param2);
            }
            _ => (),
        }
        S_OK
    }
}
