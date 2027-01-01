//! One STA per picker. The message loop owns all mutable state on its stack.
//! No references to it cross DispatchMessage, modal menus, prompts or teardown.
use super::*;
use crate::views::scroll;
use caller::Caller;
pub(in crate::window) use found::FoundItem;
pub(super) use layout::frame_geometry;
use layout::{BoxDip, Layout};
use live::Preferences;
use model::Model;
use oriel_core::{
    file_dialog::{PickerMode, PickerRequest, PickerResponse, PickerText},
    settings::SettingsStore,
};
use oriel_core::{product_icon::ProductIconId, view_mode::Metrics};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};
use worker::{Jobs, Update};

mod caller;
mod deletion;
mod file_icons;
mod folders;
mod found;
mod input;
pub(super) mod ipc;
mod layout;
mod live;
mod model;
mod native;
mod paint;
mod rename;
#[cfg(test)]
mod tests;
mod watch;
mod worker;

// These messages/timers belong exclusively to the picker class.
const WAKE: u32 = WM_APP + 1;
/// Nobody waits for the answer any more. Unlike `WAKE`, this also ends an open menu or prompt.
const CALLER_GONE: u32 = WM_APP + 120;
const SCROLL: usize = 1;
const NOTICE: usize = 2;
thread_local! {
    pub(super) static THREAD: Cell<bool> = const { Cell::new(false) };
    pub(super) static CAPTION: Cell<(Option<Hit>, Option<Hit>)> = const { Cell::new((None, None)) };
    static SYNC: Cell<bool> = const { Cell::new(false) };
    static SYSTEM: Cell<bool> = const { Cell::new(false) };
    static SIDEBAR: Cell<bool> = const { Cell::new(false) };
    static REPAINT: Cell<bool> = const { Cell::new(false) };
    static RESIZE: Cell<bool> = const { Cell::new(false) };
    static CLOSE: Cell<bool> = const { Cell::new(false) };
    static RENAME_BLUR: Cell<bool> = const { Cell::new(false) };
    static EDITED: Cell<bool> = const { Cell::new(false) };
    static REFRESH: Cell<bool> = const { Cell::new(false) };
    static NESTED_WAKE: Cell<bool> = const { Cell::new(false) };
    static CLEAR_HOVER: Cell<bool> = const { Cell::new(false) };
    static CAPTURE_LOST: Cell<bool> = const { Cell::new(false) };
}

pub fn run_file_dialog_picker(session_pipe: &str) -> io::Result<u8> {
    ipc::serve_session_pipe(session_pipe)?;
    Ok(0)
}

fn show(req: PickerRequest, caller: &Caller, reply: &mut ipc::Reply<'_>) -> io::Result<()> {
    // SAFETY: cold main thread or a fresh dedicated UI thread, no prior COM apartment.
    unsafe { OleInitialize(None) }.map_err(io::Error::other)?;
    THREAD.set(true);
    let result = run_initialized(req, caller, reply);
    THREAD.set(false);
    // SAFETY: the picker, native editors, HWND and graphics have already been released.
    unsafe { OleUninitialize() };
    result
}

fn run_initialized(
    req: PickerRequest,
    caller: &Caller,
    reply: &mut ipc::Reply<'_>,
) -> io::Result<()> {
    let (paths, store, diag) = if let Some(shared) = hub::shared() {
        (
            shared.paths,
            shared.store,
            Diagnostics::new(shared.log, shared.perf, shared.clock),
        )
    } else {
        let paths = AppPaths::new()?;
        let (settings, _) = Settings::from_load_result(Settings::load(&paths.settings()));
        let store = SettingsStore::new(&settings, paths.settings());
        let clock = ProcessClock::new()?;
        let diag = Diagnostics::new(Logger::open(&paths, clock)?, None, clock);
        (paths, store, diag)
    };
    let settings = store.snapshot();
    language::initialize(&settings);
    language::apply_native();
    let diag = Rc::new(RefCell::new(diag));
    let palette = appearance::current().unwrap_or_else(|| appearance::initialize(&settings, &diag));
    crate::theme::apply(palette.palette, palette.generation);
    if let Err(e) = folder_icons::start(&paths) {
        error(&diag, &format!("folder icons: {e}"));
    }
    let labels = PickerText::current();
    let title = live::title(&req, &labels);
    let default = std::env::current_dir()?;
    let caller_pid = caller.process_id();
    let target = native::ForegroundTarget::capture(req.owner_hwnd, caller_pid);
    let hwnd = native::create(req.owner_hwnd, title).map_err(io::Error::other)?;
    let registration = hub::register_picker(hwnd);
    appearance::apply_window_dwm(hwnd, &palette.palette);
    let result = Picker::new(hwnd, Model::new(req, default), labels, &settings);
    let mut picker = match result {
        Ok(p) => p,
        Err(e) => {
            native::destroy(hwnd);
            return Err(io::Error::other(e));
        }
    };
    picker.diag = Some(diag);
    let send = picker.jobs.sender();
    registration.takes_found_items(move |item| send(Update::Found(item)));
    let window = hwnd.0 as isize;
    let tell_dialog = move || {
        let _ = platform::post(HWND(window as _), CALLER_GONE);
    };
    // Without the watch, the dialog only stays open until the user closes it.
    let watch = caller.watch(tell_dialog).ok();
    let response = picker
        .run(store, paths)
        .unwrap_or_else(|_| picker.model.fallback(edit::text(picker.name.hwnd)));
    let native_dialog = matches!(response, PickerResponse::FallbackToNative { .. });
    if native_dialog {
        // The peer can open the system dialog as soon as it reads the reply.
        native::grant_foreground(hwnd, caller_pid);
    }
    let result = reply(response);
    if result.is_ok() {
        target.return_foreground(hwnd, native_dialog);
    }
    // It must not post to the window once that is destroyed.
    drop(watch);
    drop(registration);
    picker.icons.detach(hwnd);
    picker.stop();
    frame_pump::forget(hwnd);
    picker.slot.store(0, Ordering::Release);
    // The stack owns the renderer. Detach the HWND target before destroying
    // the parent and its EDIT children, then drop their fonts before OLE.
    picker.g.shutdown_quick_look(picker.gpu);
    native::destroy(hwnd);
    result
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Address {
    Crumbs,
    Path,
}

type IconMap = std::collections::HashMap<PathBuf, oriel_shell::IconBitmap>;
struct Picker {
    custom: IconMap,
    shell: Option<oriel_shell::quick_access::Worker>,
    tags: Option<Arc<oriel_core::tags::FolderTagStore>>,
    hwnd: HWND,
    model: Model,
    labels: PickerText,
    name: edit::EditHost,
    address: edit::EditHost,
    mode: Address,
    rename: edit::EditHost,
    renaming: Option<usize>,
    changing: bool,
    after_delete: Option<usize>,
    shell_ops: Arc<dyn oriel_ops::jobs::ShellOps>,
    reveal: Option<(String, bool)>,
    confirm_after_load: bool,
    enter: crate::pane::rename::EnterGuard,
    geo: Layout,
    label_widths: layout::LabelWidths,
    side_width: Option<f32>,
    dragging_splitter: Option<f32>,
    dpi: u32,
    client_px: (i32, i32),
    g: Gfx,
    gpu: Option<GpuReceiver>,
    diag: Option<SharedDiagnostics>,
    recovery_pending: bool,
    #[cfg(test)]
    inject_loss: bool,
    #[cfg(test)]
    capture: Option<PathBuf>,
    engine: TextEngine,
    fonts: u64,
    cache: paint::Cache,
    slot: Arc<AtomicIsize>,
    jobs: Jobs,
    history: Vec<PathBuf>,
    folders: Vec<PathBuf>,
    side: Vec<folders::SideRow>,
    icons: appearance_assets::ProductIcons,
    product: Option<ProductIconId>,
    preview: Option<crate::controls::ControlImage>,
    settings: Settings,
    prefs: Preferences,
    pressed: Option<BoxDip>,
    list_axis: scroll::Axis,
    side_axis: scroll::Axis,
    frames: frame_pump::Frames,
    started: Instant,
    lines: u32,
    hover: Option<[f32; 2]>,
    notice: Option<String>,
    dirty: bool,
    pending: Option<(PathBuf, bool)>,
    /// The file to select as soon as the pending folder is there.
    found_name: Option<String>,
    confirming: Option<u64>,
    response: Option<PickerResponse>,
}
impl Picker {
    fn new(hwnd: HWND, model: Model, labels: PickerText, settings: &Settings) -> Result<Self> {
        // SAFETY: live STA-owned HWND. Graphics never cross the UI thread.
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let engine = TextEngine::new()?;
        let slot = Arc::new(AtomicIsize::new(hwnd.0 as isize));
        let name = native::editor(
            hwnd,
            dpi,
            101,
            &model.req.initial_file_name,
            model
                .req
                .file_name_label
                .as_deref()
                .unwrap_or(labels.file_name),
        )?;
        if model.req.mode == PickerMode::PickFolders {
            edit::set_cue_banner(name.hwnd, &model.folder_label());
        }
        let address = native::editor(hwnd, dpi, 102, "", labels.current_folder)?;
        let rename = native::editor(
            hwnd,
            dpi,
            103,
            "",
            language::strings().t(oriel_core::catalogue::Key::Rename),
        )?;
        // SAFETY: software first, then upgrade on this same STA after first paint.
        let g = unsafe { Gfx::new_quick_look(hwnd, dpi) }?;
        Ok(Self {
            hwnd,
            model,
            labels,
            name,
            address,
            mode: Address::Crumbs,
            rename,
            renaming: None,
            changing: false,
            after_delete: None,
            shell_ops: Arc::new(crate::pane::ops::ShellBackend),
            reveal: None,
            confirm_after_load: false,
            enter: Default::default(),
            dpi,
            client_px: (0, 0),
            geo: Layout::default(),
            label_widths: Default::default(),
            side_width: None,
            dragging_splitter: None,
            engine,
            fonts: 0,
            g,
            gpu: None,
            diag: None,
            recovery_pending: false,
            #[cfg(test)]
            inject_loss: false,
            #[cfg(test)]
            capture: None,
            cache: Default::default(),
            jobs: Jobs::new(slot.clone()),
            slot,
            history: vec![],
            folders: vec![],
            side: vec![],
            list_axis: Default::default(),
            side_axis: Default::default(),
            frames: frame_pump::Frames::new(SCROLL),
            started: Instant::now(),
            icons: Default::default(),
            product: None,
            custom: Default::default(),
            shell: None,
            tags: None,
            preview: None,
            settings: settings.clone(),
            prefs: Preferences::read(settings),
            pressed: None,
            lines: platform::wheel_lines(),
            hover: None,
            notice: None,
            dirty: true,
            pending: None,
            found_name: None,
            confirming: None,
            response: None,
        })
    }

    fn run(&mut self, store: SettingsStore, paths: AppPaths) -> Result<PickerResponse> {
        let cold = hub::shared().is_none();
        let _watch = if cold {
            self.jobs.watch(paths.clone()).ok()
        } else {
            None
        };
        // Registration precedes this fresh snapshot, closing the startup race.
        self.settings = store.snapshot();
        // Apply the snapshot before loading the initial directory.
        self.sync(cold, false)?;
        SIDEBAR.set(false);
        self.reload_sidebar(&paths);
        if self.pending.is_none() {
            self.load(self.model.folder.clone(), false);
        }
        // SAFETY: both windows belong to this thread and have completed creation.
        let monitor = unsafe {
            let _ = ShowWindow(self.name.hwnd, SW_SHOWNA);
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
            MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST)
        };
        if self.model.req.mode == PickerMode::Save {
            let text = &self.model.req.initial_file_name;
            let stem = Path::new(text)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(text);
            edit::focus(self.name.hwnd, false);
            edit::select(self.name.hwnd, 0, stem.encode_utf16().count() as i32);
        } else {
            edit::focus(self.hwnd, false)
        }
        self.paint()?;
        self.start_file_icons(oriel_shell::IconService::start);
        REFRESH.set(false);
        self.discover(false);
        self.gpu = spawn_gpu_init(monitor.0 as isize, self.slot.clone()).ok();
        let mut msg = MSG::default();
        while self.response.is_none() && !CLOSE.get() {
            // SAFETY: thread-owned queue, MSG lives through dispatch and the shared input drain.
            match unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 {
                -1 => return Err(Error::from_win32()),
                0 => break,
                _ => {}
            }
            let frame = matches!(
                msg.message,
                frame_pump::WM_FRAME_PUMP | WM_MOUSEWHEEL | WM_POINTERWHEEL
            ) || (msg.message == WM_TIMER && msg.wParam.0 == SCROLL);
            if !self.dispatch(&msg) {
                break;
            }
            // Do not hold a second borrow in the paint closure. Paint immediately
            // after finish_turn drains input and dispatches at most one timer.
            if !startup::finish_turn(self.hwnd, frame, false, |msg| self.dispatch(msg), || {}) {
                break;
            }
            if CLOSE.get() {
                break;
            }
            if REFRESH.replace(false) {
                self.discover(false);
            }
            if NESTED_WAKE.replace(false) {
                self.receive();
                self.upgrade();
            }
            let system = SYSTEM.replace(false);
            if SYNC.replace(false) || system {
                if !cold {
                    self.settings = store.snapshot();
                }
                self.sync(cold, system)?;
            }
            if SIDEBAR.replace(false) {
                self.reload_sidebar(&paths);
            }
            if self.response.is_none() && RESIZE.replace(false) {
                self.resize()?;
            }
            if self.response.is_none() && (self.dirty || REPAINT.get()) {
                self.paint()?;
            }
        }
        Ok(self.response.take().unwrap_or(PickerResponse::Cancelled))
    }
    fn resize(&mut self) -> Result<()> {
        let mut rect = RECT::default();
        // SAFETY: query only, live HWND and stack RECT.
        unsafe {
            GetClientRect(self.hwnd, &mut rect)?;
            self.dpi = GetDpiForWindow(self.hwnd).max(96);
        }
        if rect.right <= 0 || rect.bottom <= 0 {
            return Ok(());
        }
        if let Some(id) = self.product {
            self.icons.apply(self.hwnd, id);
        }
        self.g.set_dpi(self.dpi);
        if self.client_px != (rect.right, rect.bottom) {
            if let Err(error) = self.g.resize(rect.right as u32, rect.bottom as u32) {
                self.handle_device_error(DrawError {
                    source: "resize_buffers",
                    error,
                });
                if self.response.is_some() {
                    return Ok(());
                }
                // The rebuilt swap chain already uses the current client size.
            }
            self.client_px = (rect.right, rect.bottom);
        }
        self.label_widths = layout::LabelWidths::measure(
            &self.engine,
            &self.model.req,
            &self.labels,
            self.prefs.metrics.item_font,
        );
        self.relayout()?;
        native::position(&mut self.name, self.geo.name, self.dpi)
    }
    fn relayout(&mut self) -> Result<()> {
        self.geo = Layout::new(
            self.client_px,
            self.dpi,
            self.folders.len() > 1,
            self.model.filters(),
            self.prefs.metrics,
            self.side_width,
            self.label_widths,
        );
        native::SPLITTER_PX.set(self.geo.splitter.map(|v| v * self.dpi as f32 / 96.));
        native::position(&mut self.address, self.geo.address, self.dpi)?;
        self.list_axis
            .clamp(self.model.rows.len() as f32 * self.geo.row - self.page(false));
        self.side_axis
            .clamp(self.side.len() as f32 * self.geo.row - self.page(true));
        self.dirty = true;
        self.position_rename()
    }
    fn page(&self, side: bool) -> f32 {
        let r = if side { self.geo.side } else { self.geo.list };
        (r[3] - r[1]).max(0.)
    }
    fn upgrade(&mut self) {
        if let Some(Ok(device)) = self.gpu.as_ref().and_then(|rx| rx.try_recv().ok()) {
            let _ = self.g.upgrade(device);
            self.dirty = true;
        }
    }
    fn dispatch(&mut self, msg: &MSG) -> bool {
        if msg.message == WM_QUIT {
            return false;
        }
        self.sync_pointer();
        match msg.message {
            WAKE if msg.hwnd == self.hwnd => self.receive(),
            WM_APP_GPU if msg.hwnd == self.hwnd => self.upgrade(),
            frame_pump::WM_FRAME_PUMP => {
                if frame_pump::due(self.hwnd).as_slice().contains(&SCROLL) {
                    self.tick()
                }
            }
            WM_TIMER if msg.hwnd == self.hwnd && msg.wParam.0 == SCROLL => self.tick(),
            WM_TIMER if msg.hwnd == self.hwnd && msg.wParam.0 == NOTICE => {
                // SAFETY: notice timer belongs to this picker, not to a main-window pane.
                let _ = unsafe { KillTimer(self.hwnd, NOTICE) };
                self.notice = None;
                self.dirty = true;
            }
            WM_MOUSEWHEEL | WM_POINTERWHEEL if self.renaming.is_some() => {}
            WM_MOUSEWHEEL | WM_POINTERWHEEL => self.scroll(msg),
            WM_KEYUP if self.enter.key_down(msg.wParam.0 as u16) => {
                self.enter.key_up(msg.wParam.0 as u16)
            }
            WM_CHAR if self.enter.character(msg.wParam.0) => {}
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP
                if msg.hwnd == self.hwnd =>
            {
                if self.pointer(msg).is_err() {
                    self.failure();
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN if self.key(msg) => {}
            _ => {
                // SAFETY: unhandled messages belong to this STA, including native EDIT/IME input.
                unsafe {
                    let _ = TranslateMessage(msg);
                    DispatchMessageW(msg);
                }
            }
        }
        self.sync_pointer();
        if RENAME_BLUR.replace(false) {
            self.finish_rename(true);
        }
        if EDITED.replace(false) {
            self.confirm_after_load = false;
            self.jobs.changed();
            self.model.clear_selection();
            self.dirty = true;
        }
        self.response.is_none() && !CLOSE.get()
    }

    fn elapsed(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.
    }
    fn scroll(&mut self, msg: &MSG) {
        let mut pt = msg.pt;
        // SAFETY: screen coordinates from the current input message, stack output.
        unsafe {
            let _ = ScreenToClient(self.hwnd, &mut pt);
        }
        let side = pt.x as f32 * 96. / (self.dpi as f32) < self.geo.side[2];
        let delta = (msg.wParam.0 >> 16) as i16;
        let now = self.elapsed();
        let page = self.page(side);
        let (axis, count) = if side {
            (&mut self.side_axis, self.side.len())
        } else {
            (&mut self.list_axis, self.model.rows.len())
        };
        model::wheel(
            axis,
            delta,
            self.lines,
            (page, self.geo.row),
            count,
            now,
            self.prefs.animate,
        );
        self.dirty = true;
        if axis.position != axis.target && !self.frames.start(self.hwnd) {
            axis.jump(axis.target, (count as f32 * self.geo.row - page).max(0.));
        }
    }
    fn tick(&mut self) {
        self.dirty = true;
        let now = self.elapsed();
        if !(self.list_axis.tick(now) | self.side_axis.tick(now)) {
            self.stop()
        }
    }
    fn stop(&mut self) {
        self.frames.stop(self.hwnd);
    }
}
