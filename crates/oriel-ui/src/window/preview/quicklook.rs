//! Quick Look is a lifetime tool of its main HWND, on the same UI thread.
use super::{image_text::ImageText, media::Action, payload::MediaDetails, worker::Target, *};
use crate::{pane::model::FolderModel, strings::Strings};
use oriel_preview::{
    quicklook::{self as rules, Key, KeyAction, Rotation, Siblings},
    zoom::View,
    PreviewType,
};

#[path = "../uia/quicklook.rs"]
mod accessibility;
mod actions;
mod dock;
mod for_search;
mod image_text;
mod ink;
mod native;
mod paint;
mod pdf_reader;
pub(in crate::window) use accessibility::{
    accessibility_access, accessibility_action, accessibility_ready,
};
pub(in crate::window) use for_search::{answer_search_window, Answer};
pub(crate) use for_search::{Ask, Caller, Item, SearchPreview};
#[cfg(not(feature = "release"))]
mod test_hook;

/// Main HWND: open outside the App borrow, including native creation and positioning.
pub(in crate::window) const WM_OPEN_QUICK_LOOK: u32 = WM_APP + 63;
pub(in crate::window) const TIMER_QUICK_LOOK_PREWARM: usize = 34;

/// The hidden native shell owns only resources that can be reused across opens.
pub(in crate::window) struct ParkedQuickLook {
    hwnd: HWND,
    gfx: Gfx,
    gpu: Option<GpuReceiver>,
    gpu_slot: Arc<AtomicIsize>,
    text: TextEngine,
    product_icons: appearance_assets::ProductIcons,
}

struct SelectionSource<'a> {
    pane: PaneId,
    column: Option<usize>,
    model: &'a FolderModel,
    row: u32,
}

impl<'a> SelectionSource<'a> {
    fn current(app: &'a App) -> Option<Self> {
        let state = app.win.active();
        if state.location != Location::Folder || state.navigation.loading.is_some() {
            return None;
        }
        let selected = |model: &FolderModel| {
            model
                .selection
                .focus
                .filter(|id| model.selection.selected.contains(id))
                .or_else(|| model.selected_items().next())
        };
        let (column, model, row) = if state.views.mode == ViewMode::MillerColumns {
            let miller = &state.views.miller;
            (0..miller.column_count()).rev().find_map(|column| {
                let model = miller.model_at(&state.model, column)?;
                Some((Some(column), model, selected(model)?))
            })?
        } else {
            (None, &state.model, selected(&state.model)?)
        };
        Some(Self {
            pane: state.id,
            column,
            model,
            row,
        })
    }

    fn stamp(&self) -> SelectionStamp {
        SelectionStamp {
            pane: self.pane,
            column: self.column,
            listing: self.model.listing_generation,
            text: self.model.text_generation,
            row: self.row,
            show_hidden: self.model.show_hidden,
        }
    }

    fn snapshot(&self) -> Option<Selected> {
        let model = self.model;
        if !can_show(&model.root) {
            return None;
        }
        Some(Selected {
            source: Source::MainWindow(self.stamp()),
            siblings: Siblings::new(model.position(self.row)?, model.indices.len())?,
            target: Target {
                path: model.path_of(self.row)?,
                entry_meta: model.entry(self.row).map(|e| (e.size, e.modified)),
                folder: model.entry(self.row)?.is_dir(),
                show_hidden: model.show_hidden,
            },
        })
    }
}

/// Folders of this computer and inside archives, but nothing that has to be downloaded.
pub(in crate::window) fn can_show(path: &std::path::Path) -> bool {
    use oriel_core::location::{LocationKind, VirtualLocation};
    VirtualLocation::from_path(path).is_none_or(|location| location.kind() == LocationKind::Archive)
}

/// Where the shown item comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    /// It is selected in the main window, and Quick Look follows that selection.
    MainWindow(SelectionStamp),
    /// The search window has asked for it. It has nothing to do with the panes of the
    /// main window, so they must stay as they are.
    SearchWindow(Caller),
}

impl Source {
    fn is_main_window(self) -> bool {
        matches!(self, Self::MainWindow(_))
    }

    fn pane(self) -> PaneId {
        match self {
            Self::MainWindow(stamp) => stamp.pane,
            Self::SearchWindow(_) => PaneId::WINDOW,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SelectionStamp {
    pane: PaneId,
    column: Option<usize>,
    listing: u64,
    text: u64,
    row: u32,
    show_hidden: bool,
}

struct Selected {
    source: Source,
    target: Target,
    siblings: Siblings,
}

pub(in crate::window) struct OpenRequest {
    selected: Selected,
    /// Where it goes if the search window has asked for it.
    beside_search: Option<rules::Rect>,
    started: Instant,
}

pub(in crate::window) struct Window {
    hwnd: HWND,
    no: registry::WindowNo,
    slot: Arc<AtomicIsize>,
    gfx: Gfx,
    gpu: Option<GpuReceiver>,
    gpu_slot: Arc<AtomicIsize>,
    diag: SharedDiagnostics,
    text: TextEngine,
    strings: &'static Strings,
    language: Arc<language::Snapshot>,
    lang_painted_generation: u64,
    appearance: Arc<crate::theme::PaletteSnapshot>,
    theme_painted_generation: u64,
    product_icons: appearance_assets::ProductIcons,
    font_generation: u64,
    theme: paint::Palette,
    logo: Arc<[u8]>,
    worker: Worker,
    media_worker: media_engine::Worker,
    selection: Selected,
    generation: u64,
    state: State,
    document: paint::Document,
    chrome: Option<paint::Chrome>,
    rotation: Rotation,
    busy: bool,
    closing: bool,
    active: bool,
    hover: Option<paint::Button>,
    pressed: Option<paint::Button>,
    drag: Option<native::Drag>,
    pdf_edit: Option<edit::EditHost>,
    ink: ink::Ink,
    /// OCR text layer of the shown image (M6.9).
    image_text: Option<ImageText>,
    play_pending: bool,
    recovering: bool,
    toast: Option<std::borrow::Cow<'static, str>>,
    /// Exported file behind the shown toast (PR-29 reveal button).
    toast_reveal: Option<std::path::PathBuf>,
    saving: Option<actions::Saving>,
    /// Delete in flight: keep showing the old item while nothing is selected.
    hold_until: Option<Instant>,
    tip: Option<(paint::Button, oriel_render::TextLayout)>,
    /// What the pending / shown tooltip belongs to (PR-13 hover delay).
    tip_target: (Option<paint::Button>, Option<ink::Hit>),
    #[cfg(not(feature = "release"))]
    wait: bool,
    #[cfg(not(feature = "release"))]
    first_content: bool,
    #[cfg(not(feature = "release"))]
    paint_at: Option<Instant>,
    /// Dev: worker result arrival, splitting Space → content into load / paint.
    #[cfg(not(feature = "release"))]
    loaded_at: Option<Instant>,
    /// Dev: last frame's (prepare, draw + present) ms.
    #[cfg(not(feature = "release"))]
    paint_split: (f64, f64),
}

impl App {
    pub(in crate::window) fn relocalize_quick_look(&mut self) {
        if let Some(window) = &mut self.win.quick_look {
            if window.language.generation == self.language.generation {
                return;
            }
            window.language = self.language.clone();
            window.strings = browse::strings();
            window.chrome = None;
            window.tip = None;
            window.state.relocalize(window.strings);
            window.document.relocalize();
            window.ink.relocalize();
            invalidate(window.hwnd);
        }
    }
    pub(in crate::window) fn quick_look_key(
        &mut self,
        hwnd: HWND,
        chord: KeyChord,
        repeat: bool,
        bound: bool,
    ) -> bool {
        if self.tool.is_some() {
            return false;
        }
        if !bound && chord.bare(VK_ESCAPE.0) {
            if let Some(window) = &mut self.win.quick_look {
                window.request_close();
                return true;
            }
            return self.quick_look_requested.take().is_some();
        }
        if !bound
            || hwnd != self.hwnd
            || chord.bare(VK_SPACE.0)
                && self.settings.bool_value("ShowCheckboxes").unwrap_or(false)
                && self.with_pane(|p, _| p.s.location == crate::pane::special::Location::Folder)
            || self.ui.input.focused != Some(self.ui.content)
            || !self.settings.bool_value("EnableQuickLook").unwrap_or(true)
            || edit::composing(hwnd)
            || self.with_pane(|p, _| p.overlay_modal() || p.s.menu.is_open())
        {
            return false;
        }
        if !repeat {
            if let Some(window) = &mut self.win.quick_look {
                window.request_close();
            } else if self.quick_look_requested.take().is_none() {
                self.open_quick_look(Instant::now());
            }
        }
        true
    }

    fn open_quick_look(&mut self, started: Instant) {
        if !self.can_open_quick_look() || self.quick_look_requested.is_some() {
            return;
        }
        let Some(selected) = SelectionSource::current(self).and_then(|source| source.snapshot())
        else {
            return;
        };
        if platform::post(self.hwnd, WM_OPEN_QUICK_LOOK).is_ok() {
            self.quick_look_requested = Some(OpenRequest {
                selected,
                beside_search: None,
                started,
            });
        }
    }

    fn can_open_quick_look(&self) -> bool {
        !self.closing
            && self.tool.is_none()
            && self.win.quick_look.is_none()
            && self.settings.bool_value("EnableQuickLook").unwrap_or(true)
    }

    pub(in crate::window) fn arm_quick_look_prewarm(&self) {
        if self.prewarm_quick_look && self.can_open_quick_look() && self.parked_quick_look.is_none()
        {
            // SAFETY: set a one-shot timer on this live main HWND. No shell is
            // made until the low-priority WM_TIMER arrives after the first GPU frame.
            unsafe { SetTimer(self.hwnd, TIMER_QUICK_LOOK_PREWARM, 1500, None) };
        }
    }

    pub(in crate::window) fn sync_quick_look(&mut self) {
        let Some(window) = self
            .win
            .quick_look
            .as_ref()
            .filter(|window| !window.closing)
        else {
            return;
        };
        let Source::MainWindow(shown) = window.selection.source else {
            return;
        };
        let source = SelectionSource::current(self);
        if source
            .as_ref()
            .is_some_and(|source| source.stamp() == shown)
        {
            return;
        }
        let selected = source.and_then(|source| source.snapshot());
        let window = self.win.quick_look.as_mut().unwrap();
        if selected.is_none() && window.holding() {
            return;
        }
        if let Some(selected) = selected {
            self.show_in_quick_look(selected);
        } else {
            window.request_close();
        }
    }

    /// In the window that is already open.
    fn show_in_quick_look(&mut self, selected: Selected) {
        let Some(window) = &mut self.win.quick_look else {
            return;
        };
        let changed = window.selection.source.pane() != selected.source.pane()
            || window.selection.target.path != selected.target.path
            || window.selection.target.folder != selected.target.folder
            || window.selection.target.show_hidden != selected.target.show_hidden;
        window.selection = selected;
        window.chrome = None;
        if changed {
            window.release_hold();
            window.load(
                self.win.services.shell.preview_assets(),
                self.settings.bool_value("ShowHexPreview").unwrap_or(false),
                Instant::now(),
            );
        }
        invalidate(window.hwnd);
    }

    pub(in crate::window) fn quick_look_theme(&mut self, dark: bool) {
        if let Some(window) = &mut self.win.quick_look {
            window.theme = paint::Palette::new(dark);
            window.state.retheme(dark, window.strings);
            window.document.relocalize();
            window.appearance = self.appearance.clone();
            window.chrome = None;
            window.gfx.clear_bitmaps();
            appearance::apply_window_dwm(window.hwnd, &self.appearance.palette);
            appearance::apply_native(window.hwnd, &self.appearance.palette, &self.diag);
            invalidate(window.hwnd);
        }
    }

    pub(in crate::window) fn refresh_unlocked_quick_look(&mut self, path: &std::path::Path) {
        if self.win.quick_look.as_ref().is_some_and(|w| {
            !w.closing && crate::pane::password::same_archive(&w.selection.target.path, path)
        }) {
            self.reload_quick_look();
        }
    }
    pub(in crate::window) fn reload_quick_look(&mut self) {
        if let Some(window) = &mut self.win.quick_look {
            window.load(
                self.win.services.shell.preview_assets(),
                self.settings.bool_value("ShowHexPreview").unwrap_or(false),
                Instant::now(),
            );
        }
    }

    fn quick_look_command(&mut self, key: Key) {
        self.sync_quick_look();
        let Some(window) = self
            .win
            .quick_look
            .as_mut()
            .filter(|window| !window.closing)
        else {
            return;
        };
        if key == Key::Escape && window.ink_cancel() {
            return;
        }
        let action = rules::key_action(key, window.kind());
        if window.pdf_key(key) {
            return;
        }
        match action {
            KeyAction::Close => window.request_close(),
            KeyAction::Scroll(scroll) => {
                window.scroll(oriel_preview::panel::Axis::Vertical, scroll, InputKind::Key)
            }
            KeyAction::Previous | KeyAction::Next => {
                let siblings = window.selection.siblings;
                let index = if action == KeyAction::Previous {
                    siblings.previous()
                } else {
                    siblings.next()
                };
                if let Some(index) = index {
                    self.quick_look_select(index);
                }
            }
        }
    }

    fn quick_look_select(&mut self, index: usize) {
        let Some(source) = SelectionSource::current(self) else {
            return;
        };
        let Some(&id) = source.model.indices.get(index) else {
            return;
        };
        let column = source.column;
        let state = self.win.active_mut();
        if let Some(column) = column {
            if let Some(model) = state.views.miller.model_at_mut(&mut state.model, column) {
                model.selection.click(&model.indices, id, false, false);
            }
        } else {
            let model = &mut state.model;
            model.selection.click(&model.indices, id, false, false);
            state.views.active_mut().selection_changed();
        }
        self.sync_quick_look();
        changed(self, true);
    }
}

pub(in crate::window) fn sync_language_title() {
    if let Some((hwnd, title)) = with_app(|app| {
        app.win
            .quick_look
            .as_ref()
            .map(|window| (window.hwnd, window.title()))
    })
    .flatten()
    {
        // SAFETY: own live Quick Look HWND, with the App borrow released.
        let _ = unsafe { SetWindowTextW(hwnd, &HSTRING::from(title)) };
    }
}

pub(in crate::window) fn settings_changed(hwnd: HWND) {
    match with_app(|app| {
        app.win
            .quick_look
            .as_ref()
            .filter(|window| window.hwnd == hwnd)
            .map(|window| window.no)
    }) {
        Some(Some(no)) => crate::window::settings::receive_owned(hwnd, no),
        None => {
            let _ = platform::post(hwnd, crate::window::settings::WM_SETTINGS_CHANGED);
        }
        Some(None) => {}
    }
}
pub(super) fn apply_zoom_preference(app: &mut App, modifier: u8) {
    if let Some(window) = &mut app.win.quick_look {
        window.state.zoom_modifier = modifier;
    }
}

pub(in crate::window) fn prewarm(hwnd: HWND) {
    // SAFETY: stop this window's own one-shot timer and query visibility.
    if !unsafe {
        let _ = KillTimer(hwnd, TIMER_QUICK_LOOK_PREWARM);
        IsWindowVisible(hwnd).as_bool()
    } {
        return;
    }
    let eligible = with_app(|app| {
        app.prewarm_quick_look
            && app.first_gpu_frame
            && app.can_open_quick_look()
            && app.quick_look_requested.is_none()
            && app.parked_quick_look.is_none()
    });
    if eligible == Some(true) {
        if let Ok(shell) = ParkedQuickLook::new(hwnd) {
            park(shell);
        }
    }
}

pub(in crate::window) fn open_requested(main: HWND) {
    let Some((request, parked, diag)) = with_app(|app| {
        let request = app.quick_look_requested.take()?;
        if !app.can_open_quick_look() {
            return None;
        }
        Some((request, app.parked_quick_look.take(), app.diag.clone()))
    })
    .flatten() else {
        return;
    };
    let OpenRequest {
        selected,
        beside_search,
        started,
    } = request;
    let shell = match parked {
        Some(mut shell) => match shell.reposition(main) {
            Ok(()) => Ok(shell),
            Err(failure) => {
                error(&diag, &format!("Quick Look reposition: {failure}"));
                shell.dispose(true);
                ParkedQuickLook::new(main)
            }
        },
        None => ParkedQuickLook::new(main),
    };
    let mut shell = match shell {
        Ok(shell) => shell,
        Err(failure) => {
            error(&diag, &format!("Quick Look open: {failure}"));
            return;
        }
    };
    if let Err(failure) = shell.take_role(beside_search) {
        error(&diag, &format!("Quick Look role: {failure}"));
        shell.dispose(true);
        return;
    }
    let hwnd = shell.hwnd;
    let no = hub::reserve();
    if !hub::register(
        no,
        hwnd,
        false,
        registry::Kind::Tool(registry::ToolKind::QuickLook),
    ) {
        shell.dispose(true);
        return;
    }
    shell.start_gpu();
    let mut shell = Some(shell);
    let Some((mut window, assets, show_hex)) = with_app(|app| {
        if !app.can_open_quick_look() {
            return None;
        }
        // PR-41: the panel's player stops when Quick Look opens.
        if beside_search.is_none() {
            app.stop_preview_media();
        }
        Some((
            Window::new(app, selected, no, shell.take()?),
            app.win.services.shell.preview_assets(),
            app.settings.bool_value("ShowHexPreview").unwrap_or(false),
        ))
    })
    .flatten() else {
        hub::closed(no);
        hub::unregister(no);
        if let Some(shell) = shell {
            shell.dispose(true);
        }
        return;
    };
    window.load(assets, show_hex, started);
    let mut window = Some(Box::new(window));
    with_app(|app| {
        if app.can_open_quick_look() {
            app.win.quick_look = window.take();
        }
    });
    if let Some(window) = window {
        close_window(*window, false, true);
        return;
    }
    // The user goes on typing in the search window.
    let show = match beside_search {
        Some(_) => SW_SHOWNA,
        None => SW_SHOWNORMAL,
    };
    // SAFETY: the open tool belongs to this thread. Drop the App borrow before
    // visibility and activation messages reach either window.
    unsafe {
        let _ = ShowWindow(hwnd, show);
    }
    // A GPU initialized while parked didn't have a live wake slot.
    let _ = platform::post(hwnd, WM_APP_GPU);
    invalidate(hwnd);
}

impl ParkedQuickLook {
    fn dispose(mut self, destroy: bool) {
        #[cfg(not(feature = "release"))]
        let mut step = crate::window::shutdown_trace(with_app(|a| a.diag.clone()));
        self.product_icons.detach(self.hwnd);
        self.gpu_slot.store(0, Ordering::Release);
        #[cfg(not(feature = "release"))]
        step("quicklook_icons");
        self.gfx.shutdown_quick_look(self.gpu);
        #[cfg(not(feature = "release"))]
        step("quicklook_gfx");
        #[cfg(not(feature = "release"))]
        {
            drop(self.text);
            step("quicklook_engine");
        }
        if destroy && platform::post(self.hwnd, native::WM_QUICK_LOOK_DESTROY).is_err() {
            // SAFETY: this detached HWND still belongs to the calling UI thread.
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

fn park(shell: ParkedQuickLook) {
    let mut shell = Some(shell);
    let exiting = with_app(|app| {
        if app.can_open_quick_look() && app.parked_quick_look.is_none() {
            app.parked_quick_look = shell.take();
        }
        app.closing
    })
    .unwrap_or(true);
    if let Some(shell) = shell {
        shell.dispose(!exiting);
    }
}

pub(in crate::window) fn close() {
    if let Some((window, closing)) = with_app(|app| {
        app.win
            .quick_look
            .take()
            .map(|window| (window, app.closing))
    })
    .flatten()
    {
        if let Source::SearchWindow(caller) = window.selection.source {
            caller.give_front_back(window.hwnd);
        }
        close_window(*window, !closing, !closing);
    }
}

/// The main UI thread is exiting or going to the tray. Only the tray path
/// needs deferred HWND destruction; thread exit removes any detached HWND.
pub(in crate::window) fn close_with_main(main: HWND, to_tray: bool) {
    // SAFETY: stop the timer on this thread's main HWND.
    unsafe {
        let _ = KillTimer(main, TIMER_QUICK_LOOK_PREWARM);
    }
    if let Some((window, parked)) = with_app(|app| {
        app.quick_look_requested = None;
        (app.win.quick_look.take(), app.parked_quick_look.take())
    }) {
        if let Some(window) = window {
            close_window(*window, false, to_tray);
        }
        if let Some(shell) = parked {
            shell.dispose(to_tray);
        }
    }
}

fn close_window(mut window: Window, reuse: bool, destroy: bool) {
    crate::window::uia::auxiliary::parked(window.hwnd);
    let started = Instant::now();
    let diag = window.diag.clone();
    #[cfg(not(feature = "release"))]
    let mut step = crate::window::shutdown_trace(Some(diag.clone()));
    window.slot.store(0, Ordering::Release);
    window.gpu_slot.store(0, Ordering::Release);
    window.retire();
    #[cfg(not(feature = "release"))]
    step("quicklook_retire");
    for edit in [window.pdf_edit.take(), window.ink.label_edit.take()]
        .into_iter()
        .flatten()
    {
        // SAFETY: the EDIT belongs to this window and no App borrow is held.
        unsafe {
            let _ = DestroyWindow(edit.hwnd);
        }
    }
    let retired = started.elapsed();
    #[cfg(not(feature = "release"))]
    step("quicklook_edits");
    window.worker.abandon();
    #[cfg(not(feature = "release"))]
    step("quicklook_worker");
    window.media_worker.abandon();
    #[cfg(not(feature = "release"))]
    step("quicklook_media");
    hub::closed(window.no);
    hub::unregister(window.no);
    let abandoned = started.elapsed();
    #[cfg(not(feature = "release"))]
    step("quicklook_unregister");
    let hwnd = window.hwnd;
    // SAFETY: the detached tool is owned by this thread. Release only its capture
    // and stop its timers before hiding it, with no borrow across re-entrancy.
    let normal = unsafe {
        for timer in [
            actions::TIMER_TOAST,
            actions::TIMER_TIP,
            actions::TIMER_HOLD,
        ] {
            let _ = KillTimer(hwnd, timer);
        }
        if GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
        let _ = ShowWindow(hwnd, SW_HIDE);
        !IsIconic(hwnd).as_bool() && !IsZoomed(hwnd).as_bool()
    };
    #[cfg(not(feature = "release"))]
    step("quicklook_hide");
    if let Source::SearchWindow(caller) = window.selection.source {
        caller.answer(Answer::Closed);
    }
    let drop_started = Instant::now();
    let recovering = window.recovering;
    let shell = window.into_shell();
    #[cfg(not(feature = "release"))]
    step("quicklook_state");
    if reuse && normal && !recovering {
        park(shell);
    } else {
        shell.dispose(destroy);
    }
    let ms = |d: Duration| format!("{:.3}", d.as_secs_f64() * 1000.0);
    record(
        &diag,
        "quicklook_closed",
        &[
            ("retire_ms", &ms(retired)),
            ("abandon_ms", &ms(abandoned)),
            ("drop_ms", &ms(drop_started.elapsed())),
            ("ms", &ms(started.elapsed())),
        ],
    );
}

fn thumbnail(state: &State) -> bool {
    matches!(state.result.as_ref().map(|r| &r.payload), Some(Payload::Image(image)) if image.source == payload::ImageSource::Thumbnail)
}

impl Window {
    fn into_shell(self) -> ParkedQuickLook {
        let Self {
            hwnd,
            mut gfx,
            gpu,
            gpu_slot,
            text,
            product_icons,
            ..
        } = self;
        gfx.clear_bitmaps();
        ParkedQuickLook {
            hwnd,
            gfx,
            gpu,
            gpu_slot,
            text,
            product_icons,
        }
    }

    fn request_close(&mut self) {
        if !self.closing {
            self.closing = true;
            let _ = platform::post(self.hwnd, WM_CLOSE);
        }
    }

    fn kind(&self) -> PreviewType {
        self.state.result.as_ref().map_or_else(
            || {
                oriel_preview::detect(
                    &self.selection.target.path,
                    self.selection.target.folder,
                    || false,
                )
            },
            worker::PreviewResult::kind,
        )
    }

    fn info_mode(&self) -> bool {
        matches!(
            self.kind(),
            PreviewType::Folder | PreviewType::Generic | PreviewType::None
        )
    }

    fn retire(&mut self) {
        self.cancel_pdf_edit();
        self.image_text = None;
        self.ink.retire(&self.gfx);
        self.state.stop_media(&self.gfx);
        if let Some(result) = &self.state.result {
            if let Some(icon) = &result.icon {
                self.gfx.release_bitmap(&icon.pixels);
            }
        }
        self.state.clear();
        for pixels in self.state.retired.drain(..) {
            self.gfx.release_bitmap(&pixels);
        }
        self.state.rect = None;
        self.document = paint::Document::default();
        self.chrome = None;
        self.rotation = Rotation::default();
        self.play_pending = false;
        self.drag = None;
        self.pressed = None;
    }

    fn load(
        &mut self,
        assets: Option<oriel_shell::PreviewAssets>,
        show_hex: bool,
        started: Instant,
    ) {
        self.retire();
        if oriel_core::location::archive_location(&self.selection.target.path).is_none()
            && !self.selection.target.folder
            && office::format(&self.selection.target.path).is_some()
        {
            self.state.office = Some(office::Status::pending());
            #[cfg(not(feature = "release"))]
            {
                self.state.office_paint_at = office::track_paint(&self.diag, started);
            }
        }
        self.generation = self.generation.wrapping_add(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let rect = self.content();
        let dpi = self.gfx.dpi() / 96.0;
        let image_box = [
            ((rect[2] - rect[0]) * dpi).ceil().max(1.0) as u32,
            ((rect[3] - rect[1]) * dpi).ceil().max(1.0) as u32,
        ];
        let request = worker::Request {
            pane: self.selection.source.pane(),
            generation: self.generation,
            target: self.selection.target.clone(),
            show_hex,
            show_hash: false,
            quick_look: true,
            icon_size: oriel_shell::IconSize::new((72.0 * dpi).round() as u32),
            image_box,
            pdf_dpi: dpi,
            strings: self.strings,
            cancel: cancel.clone(),
            started,
            #[cfg(not(feature = "release"))]
            selected_at: started,
        };
        self.busy = self.worker.send(&self.slot, assets, request);
        self.state.cancel = self.busy.then_some(cancel);
        #[cfg(not(feature = "release"))]
        {
            self.paint_at = Some(started);
        }
        let title = self.title();
        let title: Vec<_> = title.encode_utf16().chain(Some(0)).collect();
        // SAFETY: title is NUL-terminated; this class delegates WM_SETTEXT to
        // DefWindowProc and owns its title on this thread.
        unsafe {
            let _ = SetWindowTextW(self.hwnd, PCWSTR(title.as_ptr()));
        }
        invalidate(self.hwnd);
    }

    fn receive(&mut self) {
        while let Some(message) = self.worker.receive() {
            if self.closing
                || message.generation != self.generation
                || !self
                    .state
                    .cancel
                    .as_ref()
                    .is_some_and(|cancel| Arc::ptr_eq(cancel, &message.cancel))
            {
                continue;
            }
            match message.update {
                Update::Loaded(mut result) => {
                    result.relocalize(self.strings);
                    self.state.take_pdf(&mut result);
                    if !matches!(self.state.office, Some(office::Status::Failed(..))) {
                        self.state.office = None;
                    }
                    if let Payload::Image(image) = &result.payload {
                        self.state.image_view = Some(View::new(image.original));
                        if image.source == payload::ImageSource::Decoded {
                            self.start_image_text(image.path.clone(), image.original);
                        }
                    }
                    if matches!(result.payload, Payload::Media(_)) {
                        self.state.player =
                            Some(Box::new(media::PlayerView::new(media::Options {
                                seekable: true,
                                max_height: 2160.0,
                                frame_bound: [3840, 2160],
                            })));
                    }
                    self.state.result = Some(*result);
                    self.chrome = None;
                    #[cfg(not(feature = "release"))]
                    {
                        self.loaded_at = Some(Instant::now());
                    }
                }
                Update::MediaDetails(details) => self.media_details(*details),
                Update::Highlight(spans) => self.state.highlight(spans),
                Update::Finished => {
                    self.busy = false;
                    self.state.cancel = None;
                }
                Update::FolderSize(size) => {
                    if let Some(result) = &mut self.state.result {
                        result.folder_size = Some(size);
                        self.chrome = None;
                    }
                }
                Update::Hash(_) | Update::HiRes(_) => {}
                Update::PdfDrawing => {
                    self.state.pdf_drawing = true;
                    self.chrome = None;
                }
                Update::Office(notice) => {
                    if notice.apply(&mut self.state.office, &self.diag, "ql") {
                        self.chrome = None;
                    }
                }
            }
        }
        invalidate(self.hwnd);
    }

    fn receive_pdf(&mut self) {
        if self.closing {
            return;
        }
        self.receive();
        if let Some(reader) = &mut self.state.pdf {
            if reader.receive(&self.gfx) {
                reader.finish_copy(self.hwnd, &self.diag);
                self.resolve_pdf_drag();
                invalidate(self.hwnd);
            }
            if let Some(notice) = self.state.pdf.as_mut().and_then(|r| r.take_ocr(&self.diag)) {
                self.ocr_toast(notice);
            }
        }
        self.receive_image_text();
    }

    fn media_details(&mut self, details: MediaDetails) {
        if let Some(result) = &mut self.state.result {
            if let Payload::Media(media) = &mut result.payload {
                media.resolution = details.resolution;
                for (dest, value) in result.values[4..].iter_mut().zip(details.values) {
                    *dest = value;
                }
                self.chrome = None;
            }
        }
    }

    fn media_action(&mut self, action: Action) {
        if let (Some(player), Some(Payload::Media(media))) = (
            &mut self.state.player,
            self.state.result.as_ref().map(|result| &result.payload),
        ) {
            if matches!(action, Action::Play)
                && media.kind == oriel_preview::media::Kind::Video
                && !self.gfx.is_gpu()
                && self.gpu.is_some()
            {
                self.play_pending = true;
            } else {
                player.action(
                    action,
                    media,
                    &mut self.media_worker,
                    &self.gfx,
                    &self.slot,
                    false,
                );
            }
            invalidate(self.hwnd);
        }
    }

    fn input(&mut self, kind: InputKind) {
        let input = self.state.start_input(&self.diag, kind);
        self.state.queue_input(input);
    }

    fn rotate(&mut self) {
        let Some(Payload::Image(image)) = self.state.result.as_ref().map(|r| &r.payload) else {
            return;
        };
        let natural = image.original;
        self.input(InputKind::Key);
        self.rotation = Rotation::new(self.rotation.quarter_turns() + 1);
        self.state.image_view = Some(View::new(self.rotation.oriented_size(natural)));
        invalidate(self.hwnd);
    }
}
