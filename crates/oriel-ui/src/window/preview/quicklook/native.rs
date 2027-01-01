use super::*;
use oriel_preview::panel::{Axis, Scroll};

/// Deferred `DestroyWindow` for an unparkable shell or a main window hidden to the tray.
pub(super) const WM_QUICK_LOOK_DESTROY: u32 = WM_APP + 65;

#[derive(Clone, Copy)]
pub(super) enum Drag {
    Text(usize),
    Pan([f32; 2]),
    Seek,
    Zoom,
    PdfPan([f32; 2]),
    PdfSelect(oriel_preview::pdf::Caret),
    PdfProbe {
        start: [f32; 2],
        last: [f32; 2],
    },
    /// Text selection on an image's OCR layer (M6.9).
    ImageSelect(oriel_preview::pdf::Caret),
}

thread_local! {
    static PLACING: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

/// The caller has already computed the size at the destination DPI. A synchronous
/// DPI message must not replace it with a second, scaled rectangle.
pub(super) fn set_bounds(hwnd: HWND, rect: rules::Rect) -> Result<()> {
    let previous = PLACING.replace(hwnd.0 as isize);
    // SAFETY: the main thread owns this preview and holds no App borrow here.
    let moved = unsafe {
        SetWindowPos(
            hwnd,
            None,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
    PLACING.set(previous);
    moved
}

fn geometry_rect(r: RECT) -> rules::Rect {
    rules::Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn shell_placement(main: HWND) -> (rules::Rect, u32) {
    let mut main_rect = RECT::default();
    // SAFETY: read-only queries on the live main HWND, with a local RECT.
    let (work, dpi, anchor) = unsafe {
        let monitor = MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST);
        let work = placement::work(monitor).rcWork;
        let dpi = GetDpiForWindow(main).max(96);
        let anchor = GetWindowRect(main, &mut main_rect)
            .ok()
            .map(|_| geometry_rect(main_rect));
        (work, dpi, anchor)
    };
    // Convert the opener's geometry to DIP before applying the pixel size rules.
    let scale = f64::from(dpi) / 96.0;
    let anchor = anchor.map(|mut rect| {
        let width = (f64::from(rect.right - rect.left) / scale).round() as i32;
        let height = (f64::from(rect.bottom - rect.top) / scale).round() as i32;
        rect.left += (rect.right - rect.left - width) / 2;
        rect.top += (rect.bottom - rect.top - height) / 2;
        rect.right = rect.left + width;
        rect.bottom = rect.top + height;
        rect
    });
    (rules::window_rect(anchor, geometry_rect(work), scale), dpi)
}

impl ParkedQuickLook {
    pub(super) fn new(main: HWND) -> Result<Self> {
        let text = TextEngine::new()?;
        let (rect, dpi) = shell_placement(main);
        // SAFETY: all pointers are live for the synchronous calls. No App
        // borrow is held; the tool is initially hidden and has no persistent placement.
        let hwnd = unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            let name = CURRENT.window_class.replace(".Main", ".QuickLook");
            let class: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
            let icon = HICON(GetClassLongPtrW(main, GCLP_HICON) as *mut _);
            let registered = RegisterClassW(&WNDCLASSW {
                hInstance: instance,
                lpszClassName: PCWSTR(class.as_ptr()),
                lpfnWndProc: Some(wndproc),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hIcon: icon,
                ..Default::default()
            });
            if registered == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(Error::from_win32());
            }
            CreateWindowExW(
                WS_EX_APPWINDOW,
                PCWSTR(class.as_ptr()),
                w!("Quick Look"),
                WS_POPUP | WS_THICKFRAME | WS_SYSMENU | WS_CLIPCHILDREN,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                None,
                None,
                instance,
                None,
            )?
        };
        // SAFETY: graphics creation and subsequent drawings stay on this UI thread.
        let gfx = match unsafe { Gfx::new_quick_look(hwnd, dpi) } {
            Ok(gfx) => gfx,
            Err(error) => {
                // SAFETY: this still-hidden window has no App state associated with it.
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return Err(error);
            }
        };
        Ok(Self {
            hwnd,
            gfx,
            gpu: None,
            gpu_slot: Arc::new(AtomicIsize::new(0)),
            text,
            product_icons: Default::default(),
        })
    }

    pub(super) fn reposition(&mut self, main: HWND) -> Result<()> {
        let (rect, _) = shell_placement(main);
        self.move_to(rect)
    }

    pub(super) fn move_to(&mut self, rect: rules::Rect) -> Result<()> {
        let before = client_size(self.hwnd);
        set_bounds(self.hwnd, rect)?;
        // SAFETY: the detached shell is still owned by this thread.
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        self.gfx.set_dpi(dpi);
        let (w, h) = client_size(self.hwnd);
        if (w, h) != before && w > 0 && h > 0 {
            self.gfx.resize(w as u32, h as u32)?;
        }
        Ok(())
    }

    pub(super) fn start_gpu(&mut self) {
        self.gpu_slot.store(self.hwnd.0 as isize, Ordering::Release);
        if self.gpu.is_none() && !self.gfx.is_gpu() {
            // SAFETY: read the monitor of the live tool after positioning it.
            let monitor = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
            self.gpu = spawn_gpu_init(monitor.0 as isize, self.gpu_slot.clone()).ok();
        }
    }
}

impl Window {
    pub(super) fn new(
        app: &App,
        selection: Selected,
        no: registry::WindowNo,
        shell: ParkedQuickLook,
    ) -> Self {
        let ParkedQuickLook {
            hwnd,
            gfx,
            gpu,
            gpu_slot,
            mut text,
            mut product_icons,
        } = shell;
        let assets = appearance_assets::snapshot();
        product_icons.apply(hwnd, assets.product);
        let font_generation = if let Some(config) = &assets.font {
            if text.apply_font_config(config).is_ok() {
                assets.font_generation
            } else {
                0
            }
        } else {
            0
        };
        let slot = Arc::new(AtomicIsize::new(hwnd.0 as isize));
        let dark = app.appearance.palette.is_dark;
        appearance::apply_window_dwm(hwnd, &app.appearance.palette);
        appearance::apply_native(hwnd, &app.appearance.palette, &app.diag);
        let mut state = State::new(&app.settings);
        state.dark = dark;
        Self {
            hwnd,
            no,
            slot,
            gfx,
            gpu,
            gpu_slot,
            text,
            strings: browse::strings(),
            language: app.language.clone(),
            lang_painted_generation: app.language.generation,
            appearance: app.appearance.clone(),
            theme_painted_generation: 0,
            product_icons,
            font_generation,
            state,
            diag: app.diag.clone(),
            theme: paint::Palette::new(dark),
            logo: Arc::from(&include_bytes!("logo.bgra")[..]),
            worker: Worker::default(),
            media_worker: media_engine::Worker::default(),
            generation: 0,
            document: paint::Document::default(),
            chrome: None,
            rotation: Rotation::default(),
            busy: false,
            closing: false,
            active: selection.source.is_main_window(),
            selection,
            hover: None,
            pressed: None,
            drag: None,
            pdf_edit: None,
            ink: ink::Ink::new(&app.settings),
            image_text: None,
            play_pending: false,
            recovering: false,
            toast: None,
            toast_reveal: None,
            saving: None,
            hold_until: None,
            tip: None,
            tip_target: (None, None),
            #[cfg(not(feature = "release"))]
            wait: false,
            #[cfg(not(feature = "release"))]
            first_content: true,
            #[cfg(not(feature = "release"))]
            paint_at: None,
            #[cfg(not(feature = "release"))]
            loaded_at: None,
            #[cfg(not(feature = "release"))]
            paint_split: (0.0, 0.0),
        }
    }

    fn gpu_ready(&mut self) {
        let Some(gpu) = self.gpu.take() else {
            return;
        };
        match gpu.try_recv() {
            Ok(Ok(device)) => {
                #[cfg(not(feature = "release"))]
                let started = Instant::now();
                if let Err(error) = self.gfx.upgrade(device) {
                    super::error(&self.diag, &format!("Quick Look GPU upgrade: {error}"));
                }
                #[cfg(not(feature = "release"))]
                record(
                    &self.diag,
                    "quicklook_gpu",
                    &[
                        (
                            "upgrade_ms",
                            &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.0),
                        ),
                        ("content", &self.state.result.is_some().to_string()),
                        ("pending", &self.paint_at.is_some().to_string()),
                    ],
                );
            }
            Ok(Err(error)) => super::error(&self.diag, &format!("Quick Look GPU: {error}")),
            Err(mpsc::TryRecvError::Empty) => {
                self.gpu = Some(gpu);
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => {}
        }
        if std::mem::take(&mut self.play_pending) {
            self.media_action(Action::Play);
        }
        invalidate(self.hwnd);
    }

    pub(super) fn pointer_down(&mut self, point: [f32; 2], middle: bool) -> bool {
        if !middle {
            // Floating controls own the gesture before ink, OCR or document panning.
            if let Some(button) = self.button_at(point) {
                self.pressed = self.enabled(button).then_some(button);
                invalidate(self.hwnd);
                return self.pressed.is_some();
            }
            if let Some(dock) = self.dock() {
                if dock.slider.is_some_and(|rect| panel::inside(rect, point)) {
                    self.drag = Some(Drag::Zoom);
                    self.drag_zoom(point[0]);
                    return true;
                }
                if panel::inside(dock.rect, point) {
                    return false;
                }
            }
            if self.over_arrow(point) {
                return false;
            }
            if let Some(capture) = self.ink_pointer_down(point) {
                return capture;
            }
            // Hand tool (panel open): left drag always pans, also over text.
            if self.ink.open && self.ink.tool == oriel_preview::annotate::Tool::Pan {
                let pan = match &self.state.pdf {
                    Some(reader) => (reader.contains(point) && reader.thumb_at(point).is_none())
                        .then_some(Drag::PdfPan(point)),
                    None => self.state.image_view.as_ref().map(|_| Drag::Pan(point)),
                };
                if pan.is_some() {
                    self.drag = pan;
                    self.pressed = None;
                    self.input(InputKind::Drag);
                    return true;
                }
            }
        }
        if let Some(capture) = self.pdf_pointer_down(point, middle) {
            return capture;
        }
        if !middle {
            if let Some(capture) = self.image_text_down(point) {
                return capture;
            }
        }
        if middle {
            self.drag = self.state.image_view.as_ref().map(|_| Drag::Pan(point));
            return self.drag.is_some();
        }
        self.pressed = None;
        if let Some(action) = self
            .state
            .player
            .as_ref()
            .and_then(|player| player.control_at(self.content(), point))
        {
            self.media_action(action);
            if matches!(action, Action::Seek(_)) {
                self.drag = Some(Drag::Seek);
            }
        } else if let Some(pos) = self.text_position(point) {
            self.state.viewport.selection = Some((pos, pos));
            self.drag = Some(Drag::Text(pos));
        }
        self.input(InputKind::Drag);
        invalidate(self.hwnd);
        self.drag.is_some()
    }

    pub(super) fn pointer_move(&mut self, point: [f32; 2]) {
        if matches!(self.drag, Some(Drag::Zoom)) {
            self.drag_zoom(point[0]);
            return;
        }
        if self.ink_pointer_move(point) {
            return;
        }
        if self.pdf_pointer_move(point) {
            return;
        }
        let hover = self.button_at(point);
        let mut dirty = hover != self.hover;
        self.hover = hover;
        match self.drag {
            Some(Drag::Text(start)) => {
                if let Some(end) = self.text_position(point) {
                    self.state.viewport.selection = Some((start, end));
                    dirty = true;
                }
            }
            Some(Drag::Pan(previous)) => {
                if let Some(view) = &mut self.state.image_view {
                    view.pan([point[0] - previous[0], point[1] - previous[1]]);
                    self.drag = Some(Drag::Pan(point));
                    dirty = true;
                }
            }
            Some(Drag::Seek) => {
                if let Some(action) = self
                    .state
                    .player
                    .as_ref()
                    .and_then(|player| player.seek_at(self.content(), point[0]))
                {
                    self.media_action(action);
                    dirty = true;
                }
            }
            Some(Drag::ImageSelect(start)) => self.image_text_drag(start, point),
            None
            | Some(Drag::Zoom | Drag::PdfPan(_) | Drag::PdfSelect(_) | Drag::PdfProbe { .. }) => {}
        }
        if dirty {
            self.input(InputKind::Drag);
            invalidate(self.hwnd);
        }
    }

    fn wheel(&mut self, point: [f32; 2], delta: f32, horizontal: bool, tilt: bool) {
        if !horizontal && self.ink_panel_wheel(point, delta) {
            return;
        }
        if self.pdf_wheel(point, delta, horizontal, tilt) {
            return;
        }
        if let Some(view) = &mut self.state.image_view {
            view.step(delta > 0.0, Some(point));
            self.input(InputKind::Scroll);
            invalidate(self.hwnd);
        } else {
            let (axis, delta, input) = if horizontal {
                (Axis::Horizontal, delta, InputKind::HScroll)
            } else {
                (Axis::Vertical, -delta, InputKind::Scroll)
            };
            self.scroll(axis, Scroll::Delta(delta * 48.0), input);
        }
    }

    fn text_position(&self, point: [f32; 2]) -> Option<usize> {
        let Payload::Text(text) = &self.state.result.as_ref()?.payload else {
            return None;
        };
        let rect = self.content();
        if self.drag.is_none() && !panel::inside(rect, point) {
            return None;
        }
        self.state
            .viewport
            .text_position(&text.document, rect, point)
    }

    fn text_key(&mut self, key: usize) {
        // PR-33: Ctrl+Z undoes the last annotation while the annotation panel is open.
        if key == 0x5A {
            if self.ink.open && self.ink.undo(self.state.pdf.as_deref_mut()) {
                invalidate(self.hwnd);
            }
            return;
        }
        if self.state.image_view.is_some() {
            let zoom = match key {
                0x6B | 0xBB => Some(pdf::Control::In),
                0x6D | 0xBD => Some(pdf::Control::Out),
                0x30 | 0x60 => Some(pdf::Control::Fit),
                _ => None,
            };
            if let Some(control) = zoom {
                self.reader_control(control);
                return;
            }
        }
        if self.pdf_ctrl_key(key) || self.image_text_key(key) {
            return;
        }
        let Some(Payload::Text(text)) = self.state.result.as_ref().map(|r| &r.payload) else {
            return;
        };
        match key {
            0x41 => {
                self.state.viewport.selection = Some((0, text.document.units.len()));
                invalidate(self.hwnd);
            }
            0x43 => {
                if let Some(text) = self.state.viewport.selected_text(&text.document) {
                    let _ = oriel_shell::clipboard::set_text(self.hwnd.0 as isize, &text);
                }
            }
            _ => {}
        }
    }
}

/// Crosshair over a page while a drawing tool is active, hand for the hand tool.
fn ink_cursor(hwnd: HWND) -> bool {
    let mut p = POINT::default();
    // SAFETY: cursor / client position query; only system cursors are loaded.
    unsafe {
        if GetCursorPos(&mut p).is_err() || !ScreenToClient(hwnd, &mut p).as_bool() {
            return false;
        }
        let cursor = window(hwnd, |view| {
            let point = [
                p.x as f32 * 96. / view.gfx.dpi(),
                p.y as f32 * 96. / view.gfx.dpi(),
            ];
            if let Some(dock) = view.dock().filter(|d| panel::inside(d.rect, point)) {
                return Some(if dock.hit(point) == Some(pdf::Control::Page) {
                    IDC_IBEAM
                } else {
                    IDC_HAND
                });
            }
            if view.over_arrow(point) {
                return Some(IDC_ARROW);
            }
            view.ink_cursor(point)
        })
        .flatten();
        if let Some(cursor) = cursor.and_then(|cursor| LoadCursorW(None, cursor).ok()) {
            SetCursor(cursor);
            return true;
        }
    }
    false
}

/// I-beam over an image's recognised text.
fn image_text_cursor(hwnd: HWND) -> bool {
    let mut p = POINT::default();
    // SAFETY: cursor / client position query; only system cursors are loaded.
    unsafe {
        if GetCursorPos(&mut p).is_err() || !ScreenToClient(hwnd, &mut p).as_bool() {
            return false;
        }
        let hit = window(hwnd, |view| {
            let dip = 96. / view.gfx.dpi();
            view.image_text_cursor([p.x as f32 * dip, p.y as f32 * dip])
        });
        if hit == Some(true) {
            if let Ok(cursor) = LoadCursorW(None, IDC_IBEAM) {
                SetCursor(cursor);
                return true;
            }
        }
    }
    false
}

pub(super) fn window<R>(hwnd: HWND, f: impl FnOnce(&mut Window) -> R) -> Option<R> {
    with_app(|app| {
        app.win
            .quick_look
            .as_mut()
            .filter(|window| window.hwnd == hwnd)
            .map(|window| f(window))
    })
    .flatten()
}

fn with_open_app(hwnd: HWND, f: impl FnOnce(&mut App)) {
    with_app(|app| {
        if app
            .win
            .quick_look
            .as_ref()
            .is_some_and(|window| window.hwnd == hwnd && !window.closing)
        {
            f(app);
        }
    });
}

fn key(vk: usize) -> Option<Key> {
    Some(match vk {
        0x25 => Key::Left,
        0x27 => Key::Right,
        0x26 => Key::Up,
        0x28 => Key::Down,
        0x21 => Key::PageUp,
        0x22 => Key::PageDown,
        0x24 => Key::Home,
        0x23 => Key::End,
        0x20 => Key::Space,
        0x1b => Key::Escape,
        _ => return None,
    })
}

fn point(hwnd: HWND, lp: LPARAM, screen: bool) -> [f32; 2] {
    let mut p = screen_point(lp);
    // SAFETY: conversion and DPI queries on this app-owned HWND.
    let dpi = unsafe {
        if screen {
            let _ = ScreenToClient(hwnd, &mut p);
        }
        GetDpiForWindow(hwnd).max(96)
    };
    [
        p.x as f32 * 96.0 / dpi as f32,
        p.y as f32 * 96.0 / dpi as f32,
    ]
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(result) =
        crate::window::uia::message_for(hwnd, msg, wp, lp, crate::window::uia::Owner::QuickLook)
    {
        return result;
    }
    if matches!(
        msg,
        WM_KEYDOWN
            | WM_LBUTTONUP
            | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
            | WM_SIZE
            | WM_DPICHANGED
            | WM_ACTIVATE
            | WM_PREVIEW_READY
            | WM_PREVIEW_MEDIA
            | WM_COMMAND
            | WM_SETTEXT
    ) || msg == pdf::WM_PDF_READY
        || msg == appearance::WM_PALETTE_CHANGED
        || msg == appearance_assets::WM_APPEARANCE_ASSET_READY
        || msg == crate::window::settings::WM_SETTINGS_CHANGED
        || msg == actions::WM_QUICK_LOOK_SAVED
    {
        crate::window::uia::auxiliary::changed(hwnd);
    }
    match msg {
        WM_DESTROY => {
            crate::window::uia::destroy(hwnd);
        }
        WM_NCDESTROY => {
            crate::window::uia::forget_hwnd(hwnd);
            return default_proc(hwnd, msg, wp, lp);
        }
        appearance_assets::WM_APPEARANCE_ASSET_READY => {
            let snapshot = appearance_assets::snapshot();
            let _ = window(hwnd, |w| {
                w.product_icons.apply(hwnd, snapshot.product);
                if snapshot.font_generation > w.font_generation {
                    if let Some(config) = &snapshot.font {
                        if w.text.apply_font_config(config).is_ok() {
                            w.font_generation = snapshot.font_generation;
                            w.chrome = None;
                            w.document.relocalize();
                            w.state.relocalize(w.strings);
                            w.state.viewport.retheme();
                        }
                    }
                }
                invalidate(hwnd);
            });
            return LRESULT(0);
        }
        crate::window::folder_icons::WM_FOLDER_ICONS => {
            invalidate(hwnd);
            return LRESULT(0);
        }
        appearance::WM_PALETTE_CHANGED => {
            if let Some(snapshot) = appearance::current() {
                if let Some(no) = window(hwnd, |w| {
                    if snapshot.generation <= w.appearance.generation {
                        return w.no;
                    }
                    appearance::note_rebuild();
                    crate::theme::apply(snapshot.palette, snapshot.generation);
                    w.appearance = snapshot.clone();
                    w.theme = paint::Palette::new(snapshot.palette.is_dark);
                    w.chrome = None;
                    w.state.retheme(snapshot.palette.is_dark, w.strings);
                    w.document.relocalize();
                    w.gfx.clear_bitmaps();
                    appearance::apply_window_dwm(hwnd, &snapshot.palette);
                    appearance::apply_native(hwnd, &snapshot.palette, &w.diag);
                    invalidate(hwnd);
                    w.no
                }) {
                    appearance::acknowledge(no, snapshot.generation);
                } else if with_app(|_| ()).is_none() {
                    let _ = platform::post(hwnd, appearance::WM_PALETTE_CHANGED);
                }
            }
            return LRESULT(0);
        }
        WM_CTLCOLOREDIT => return appearance::edit_brush(wp),
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
            appearance::debounce(hwnd)
        }
        WM_TIMER if wp.0 == appearance::TIMER_THEME_DEBOUNCE => {
            appearance::tick(hwnd);
            return LRESULT(0);
        }
        crate::window::settings::WM_SETTINGS_CHANGED => {
            super::settings_changed(hwnd);
            return LRESULT(0);
        }
        WM_QUICK_LOOK_DESTROY => {
            // Main closed to the tray: destroy now. Main exiting (`closing`, or the App is
            // already gone): skip — the process exit takes the window with it.
            if with_app(|app| !app.closing).unwrap_or(false) {
                // SAFETY: our own detached HWND; no App state refers to it any more.
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
        WM_CLOSE => {
            if window(hwnd, |_| ()).is_some() {
                close();
            }
        }
        WM_NCCALCSIZE => {}
        WM_NCHITTEST => {
            let mut point = screen_point(lp);
            // SAFETY: local point, HWND is valid for the callback.
            let dpi = unsafe {
                let _ = ScreenToClient(hwnd, &mut point);
                GetDpiForWindow(hwnd).max(96)
            };
            let (w, h) = client_size(hwnd);
            let geometry = tool::quick_look_caption(w, h, dpi);
            let hit = hit_test(&geometry, point.x, point.y, false, &[]);
            // Use client input for the painted close button.
            return LRESULT(native_hit(if hit == Hit::Close { Hit::Client } else { hit }) as isize);
        }
        WM_NCLBUTTONDBLCLK if wp.0 as u32 == HTCAPTION => {}
        // During a cross-screen move the old monitor's minimum can exceed the new work area.
        WM_GETMINMAXINFO if PLACING.get() == hwnd.0 as isize => {}
        WM_GETMINMAXINFO => {
            // SAFETY: lParam is the system-owned writable MINMAXINFO for this call.
            unsafe {
                let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let area = placement::work(monitor).rcWork;
                let dpi = GetDpiForWindow(hwnd).max(96) as i32;
                let info = &mut *(lp.0 as *mut MINMAXINFO);
                info.ptMinTrackSize.x = (500 * dpi / 96).min(area.right - area.left);
                info.ptMinTrackSize.y = (400 * dpi / 96).min(area.bottom - area.top);
            }
        }
        WM_DPICHANGED => {
            if window(hwnd, |window| {
                window.gfx.set_dpi((wp.0 & 0xffff) as u32);
                window
                    .product_icons
                    .apply(hwnd, appearance_assets::snapshot().product);
            })
            .is_none()
                || PLACING.get() == hwnd.0 as isize
            {
                // Repositioning a detached shell sets its DPI explicitly.
                return LRESULT(0);
            }
            // SAFETY: use the suggested screen rect outside the App borrow.
            unsafe {
                let r = *(lp.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        WM_SIZE if wp.0 as u32 != SIZE_MINIMIZED => {
            // The native EDIT stays at its old screen position when the panel shrinks.
            if let Some(child) =
                window(hwnd, |w| w.ink.label_edit.as_ref().map(|e| e.hwnd)).flatten()
            {
                ink::command(hwnd, ink::CMD_LABEL, child);
            }
            window(hwnd, |window| {
                window.cancel_pdf_edit();
                let (w, h) = client_size(hwnd);
                if w > 0 && h > 0 {
                    if let Err(error) = window.gfx.resize(w as u32, h as u32) {
                        window.draw_error(DrawError {
                            source: "resize",
                            error,
                        });
                    }
                    window.chrome = None;
                    invalidate(hwnd);
                }
            });
        }
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            // SAFETY: balanced paint validation, Gfx acquires its own drawing DC.
            unsafe {
                let _ = BeginPaint(hwnd, &mut paint);
                let _ = EndPaint(hwnd, &paint);
            }
            window(hwnd, Window::paint);
        }
        WM_ACTIVATE => {
            let active = (wp.0 & 0xffff) != WA_INACTIVE as usize;
            let source = window(hwnd, |window| {
                window.active = active;
                invalidate(hwnd);
                window.selection.source
            });
            if let (Some(Source::SearchWindow(caller)), false) = (source, active) {
                caller.answer(Answer::LostFront);
            }
        }
        WM_PREVIEW_READY => {
            with_open_app(hwnd, |app| {
                let Some(w) = app.win.quick_look.as_mut() else {
                    return;
                };
                w.receive();
                if !w.selection.source.is_main_window() {
                    return;
                }
                if let Some(r) = w.state.result.as_ref().filter(|r| r.locked_entry()) {
                    let id = r.request.pane;
                    let path = r.request.target.path.clone();
                    app.with_pane_id(id, |p, ctx| {
                        if crate::pane::password::same_archive(&p.s.navigation.current, &path) {
                            p.password_evicted(ctx);
                        }
                    });
                }
            });
        }
        pdf::WM_PDF_READY => {
            window(hwnd, Window::receive_pdf);
        }
        WM_COMMAND if wp.0 == usize::from(pdf_reader::CANCEL_EDIT) => {
            pdf_reader::finish_edit(hwnd, HWND(lp.0 as *mut _), false);
        }
        WM_COMMAND
            if [ink::CMD_LABEL, ink::CMD_PRESETS, ink::CMD_COLOR]
                .iter()
                .any(|cmd| wp.0 == usize::from(*cmd)) =>
        {
            ink::command(hwnd, wp.0 as u16, HWND(lp.0 as *mut _));
        }
        ink::WM_INK_READY => {
            window(hwnd, Window::ink_ready);
        }
        WM_PREVIEW_MEDIA => {
            window(hwnd, |window| {
                window.media_worker.acknowledge();
                invalidate(hwnd);
            });
        }
        WM_APP_GPU => {
            window(hwnd, Window::gpu_ready);
        }
        WM_KEYDOWN => {
            // SAFETY: only reads the native keyboard modifier state.
            let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };
            if ctrl {
                window(hwnd, |window| window.text_key(wp.0));
            } else if let Some(key) = key(wp.0) {
                let repeat = lp.0 & (1 << 30) != 0;
                if !repeat || !matches!(key, Key::Escape | Key::Space) {
                    with_open_app(hwnd, |app| app.quick_look_command(key));
                }
            } else if wp.0 == VK_DELETE.0 as usize && lp.0 & (1 << 30) == 0 {
                // SAFETY: only reads the native keyboard modifier state.
                let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
                with_open_app(hwnd, |app| app.quick_look_delete(shift));
            } else if wp.0 == b'R' as usize && lp.0 & (1 << 30) == 0 {
                with_open_app(hwnd, |app| app.quick_look_act(actions::Act::Rotate));
            }
        }
        WM_TIMER if wp.0 == actions::TIMER_TOAST => {
            window(hwnd, Window::toast_expired);
        }
        WM_TIMER if wp.0 == actions::TIMER_TIP => {
            window(hwnd, Window::tip_expired);
        }
        WM_TIMER if wp.0 == actions::TIMER_HOLD => {
            with_open_app(hwnd, App::quick_look_hold_expired);
        }
        actions::WM_QUICK_LOOK_SAVED => {
            with_open_app(hwnd, App::quick_look_saved);
        }
        WM_MOUSEMOVE => {
            window(hwnd, |window| {
                window.pointer_move(point(hwnd, lp, false));
                window.refresh_tip();
            });
            // SAFETY: request one client leave notification for this app-owned HWND.
            unsafe {
                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                });
            }
        }
        WM_MOUSELEAVE | WM_NCMOUSEMOVE => {
            window(hwnd, |window| {
                if window.hover.take().is_some() {
                    invalidate(hwnd);
                }
                window.ink.hover = None;
                window.refresh_tip();
            });
            return default_proc(hwnd, msg, wp, lp);
        }
        WM_LBUTTONDOWN | WM_MBUTTONDOWN => {
            if msg == WM_LBUTTONDOWN
                && (ink::try_start_label_edit(hwnd, point(hwnd, lp, false))
                    || pdf_reader::try_start_edit(hwnd, point(hwnd, lp, false)))
            {
                return LRESULT(0);
            }
            if window(hwnd, |window| {
                window.pointer_down(point(hwnd, lp, false), msg == WM_MBUTTONDOWN)
            }) == Some(true)
            {
                // SAFETY: capture/release outside the borrowed state.
                unsafe {
                    SetCapture(hwnd);
                }
            }
        }
        WM_LBUTTONUP | WM_MBUTTONUP => {
            let button = window(hwnd, |window| {
                window.pointer_move(point(hwnd, lp, false));
                if window.ink_pointer_up(point(hwnd, lp, false)) {
                    window.pressed = None;
                }
                window.drag = None;
                invalidate(hwnd);
                window
                    .pressed
                    .take()
                    .filter(|&button| Some(button) == window.hover && window.enabled(button))
            })
            .flatten();
            // SAFETY: release only our capture, which may send WM_CAPTURECHANGED.
            unsafe {
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            }
            with_open_app(hwnd, App::quick_look_ink_save);
            match button {
                Some(paint::Button::Close) => close(),
                Some(paint::Button::Previous | paint::Button::Next) => {
                    let key = if button == Some(paint::Button::Previous) {
                        Key::Left
                    } else {
                        Key::Right
                    };
                    with_open_app(hwnd, |app| app.quick_look_command(key));
                }
                Some(paint::Button::Reader(control)) => {
                    window(hwnd, |w| w.reader_control(control));
                }
                Some(paint::Button::Action(act)) => {
                    with_open_app(hwnd, |app| app.quick_look_act(act));
                }
                Some(paint::Button::RetryOffice) => {
                    with_open_app(hwnd, App::reload_quick_look);
                }
                Some(paint::Button::Reveal) => {
                    with_open_app(hwnd, App::quick_look_reveal_export);
                }
                None => {}
            }
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            window(hwnd, |window| {
                window.ink_cancel();
                window.drag = None;
                window.pressed = None;
                invalidate(hwnd);
            });
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let delta = ((wp.0 >> 16) as i16) as f32 / WHEEL_DELTA as f32;
            let shifted = wp.0 & 4 != 0;
            window(hwnd, |window| {
                window.wheel(
                    point(hwnd, lp, true),
                    delta,
                    shifted || msg == WM_MOUSEHWHEEL,
                    msg == WM_MOUSEHWHEEL,
                )
            });
        }
        WM_SETCURSOR if lp.0 as u16 == HTCLIENT as u16 => {
            if ink_cursor(hwnd) || pdf_reader::set_cursor(hwnd) || image_text_cursor(hwnd) {
                return LRESULT(1);
            }
            return default_proc(hwnd, msg, wp, lp);
        }
        WM_ERASEBKGND => return LRESULT(1),
        _ => return default_proc(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}
