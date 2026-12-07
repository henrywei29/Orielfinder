use super::*;
pub(super) fn apply_path(path: Vec<u16>, activate: bool) {
    let edit = with_app(|a| {
        if let Some(edit) = &a.edit {
            Some(edit.hwnd)
        } else {
            a.pending_path = Some(path.clone());
            a.pending_activate = activate;
            None
        }
    })
    .flatten();
    if edit.is_some() {
        let path = String::from_utf16_lossy(&path);
        execute(Command::NavigatePath(path.clone()));
        with_app(|a| {
            record(
                &a.diag,
                "forwarded_path_applied",
                &[("path", if path.contains("://") { "<URI>" } else { &path })],
            )
        });
        if activate {
            let special = oriel_core::location::parse_address(&path).is_some();
            execute(if special {
                Command::FocusContent
            } else {
                Command::FocusPath
            });
        }
    }
}

/// Requests the hub posted to this window (`WM_FORWARD`): owned payloads in
/// this window's inbox, applied outside any `APP` borrow (activation re-enters).
pub(super) fn drain_forwarded(hwnd: HWND) {
    let Some(no) = with_app(|a| a.no) else {
        return;
    };
    for delivery in hub::take_inbox(no) {
        let hub::Delivery { forward, received } = delivery;
        match forward {
            hub::Forward::Activate | hub::Forward::ActivateAllIfHidden => {
                if !matches!(forward, hub::Forward::ActivateAllIfHidden)
                    || !hub::show_if_all_hidden()
                {
                    bring_to_front(hwnd);
                }
                with_app(|a| record(&a.diag, "forward_activated", &[]));
            }
            // --new-window: only a new window; this one is not activated.
            hub::Forward::NewWindow => {
                with_app(|a| a.new_window(received));
            }
            hub::Forward::Folder(path) => {
                bring_to_front(hwnd);
                with_app(|a| a.forward_tab(Some(path), None, None, received));
            }
            hub::Forward::Select { parent, name } => {
                bring_to_front(hwnd);
                with_app(|a| a.forward_tab(Some(parent), Some(name), None, received));
            }
            hub::Forward::Special(location) => {
                bring_to_front(hwnd);
                with_app(|a| a.forward_tab(None, None, Some(location), received));
            }
            // The dragging thread already brought this window to the front.
            hub::Forward::Dock { tab, point } => {
                with_app(|a| a.receive_dock(tab, point));
            }
        }
    }
}

/// The second process already allowed us to take the foreground.
pub(super) fn bring_to_front(hwnd: HWND) {
    show_window(hwnd, true);
}

pub(super) fn show_window(hwnd: HWND, foreground: bool) {
    let number = if settings_window::THREAD.get() {
        settings_window::with(|s| s.number())
    } else {
        with_app(|a| {
            a.startup_pending = false;
            a.no
        })
    };
    let Some(no) = number else {
        return;
    };
    // SAFETY: own window; no APP borrow is held across these re-entrant calls.
    unsafe {
        if IsIconic(hwnd).as_bool() && foreground {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        } else if !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOWNA);
        }
        if IsWindowVisible(hwnd).as_bool() {
            with_app(|a| {
                a.tray_placement = None;
                a.shelf_tray(false);
            });
            hub::set_hidden(no, false);
        }
        if foreground {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

impl App {
    /// Folder / file / `--select` / bin from a second process: a new tab in
    /// this window (M5.2 tab requests); `forward_tab` = receipt → tab painted.
    fn forward_tab(
        &mut self,
        path: Option<std::path::PathBuf>,
        select: Option<String>,
        special: Option<crate::pane::special::Location>,
        received: std::time::Instant,
    ) {
        let label = path
            .as_deref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("{special:?}"));
        match (path, special) {
            (Some(path), _) => {
                // The active folder view (Home / bin → the default view).
                let view = Some(self.win.active().views.mode).filter(|v| v.is_folder_view());
                self.tab_request(tabs::TabRequest::OpenForwarded {
                    path: path.clone(),
                    view,
                });
                if let Some(name) = select {
                    let id = self.win.panes.active_id();
                    self.select_when_listed(id, path, &name);
                    self.with_pane(|p, ctx| p.apply_pending_select(ctx));
                }
            }
            (None, Some(crate::pane::special::Location::Home)) => {
                self.tab_request(tabs::TabRequest::NewHome)
            }
            (None, Some(location)) => self.tab_request(tabs::TabRequest::OpenSpecial(location)),
            (None, None) => return,
        }
        self.tabs.paint_events.push(("forward_tab", received));
        record(&self.diag, "forwarded_path_applied", &[("path", &label)]);
    }
    /// Select `name` in pane `pane` once `folder` is listed (≤ 2 s; 01 §重定向).
    pub(super) fn select_when_listed(
        &mut self,
        pane: crate::workspace::PaneId,
        folder: std::path::PathBuf,
        name: &str,
    ) {
        use crate::pane::edit_ops::{PendingSelect, Want};
        let path = folder.join(name);
        if let Some(state) = self.win.panes.get_mut(pane) {
            state.pending_select = Some(PendingSelect {
                pane,
                folder,
                want: Want::Path {
                    path,
                    rename: false,
                },
                generation: 0,
                deadline: std::time::Instant::now() + std::time::Duration::from_secs(2),
            });
        }
    }
    /// Ctrl+N / `--new-window` (01 §新建窗口, 02 §3.9): a secondary window with
    /// the active tab's active pane (path / view / icon size; Home stays Home),
    /// the source's size, offset 30 DIP, clamped to the work area.
    pub(super) fn new_window(&mut self, started: std::time::Instant) {
        // The whole active tab (M5.7: a classic split opens split in the new
        // window too); the source tab stays.
        let transfer = !matches!(
            self.win.panes.active_tab().workspace,
            crate::workspace::Workspace::Single(_)
        );
        let tab = if transfer {
            self.tab_transfer(self.win.panes.active_tab)
        } else {
            None
        }
        .unwrap_or_else(|| self.win.active().tab_snapshot());
        let rect = placement::new_window_bounds(self.hwnd);
        match hub::spawn_window(startup::WindowSpec {
            tab,
            rect,
            started,
            follow: None,
            transfer,
        }) {
            Ok(no) => record(
                &self.diag,
                "window_new_requested",
                &[("new_window", &no.to_string())],
            ),
            Err(e) => error(&self.diag, &format!("new window: {e}")),
        }
    }
    /// The tab strip's screen rect for the registry (M5.4 docking target).
    pub(super) fn publish_strip(&self) {
        let v = self.tabs.layout.viewport;
        let scale = self.g.dpi().max(96.0) / 96.0;
        let mut corners = [
            POINT {
                x: (v[0] * scale).round() as i32,
                y: (v[1] * scale).round() as i32,
            },
            POINT {
                x: (v[2] * scale).round() as i32,
                y: (v[3] * scale).round() as i32,
            },
        ];
        // SAFETY: own live HWND, stack points converted in place.
        unsafe {
            let _ = ClientToScreen(self.hwnd, &mut corners[0]);
            let _ = ClientToScreen(self.hwnd, &mut corners[1]);
        }
        hub::set_strip(
            self.no,
            [corners[0].x, corners[0].y, corners[1].x, corners[1].y],
        );
    }
}

pub(super) fn setup_listary(hwnd: HWND, diag: &SharedDiagnostics) {
    let mut messages = Vec::new();
    for name in CURRENT.registered_messages {
        let name = HSTRING::from(*name);
        // SAFETY: identity string lives through synchronous registration.
        let message = unsafe { RegisterWindowMessageW(&name) };
        if message == 0 {
            error(diag, &format!("register Listary: {}", Error::from_win32()));
            return;
        }
        messages.push(message);
    }
    // SAFETY: hidden zero-size child has no WS_VISIBLE/WS_TABSTOP, ID or focus;
    // parent owns its destruction. Created only after first_frame.
    match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!(""),
            WS_CHILD,
            0,
            0,
            0,
            0,
            hwnd,
            HMENU::default(),
            GetModuleHandleW(None).unwrap_or_default(),
            None,
        )
    } {
        Ok(text) => {
            with_app(|a| {
                a.listary_text = text;
                a.listary_last = Some(String::new());
                a.listary_messages = messages;
                a.with_pane(|p, ctx| p.post_path_display(ctx));
            });
        }
        Err(e) => error(diag, &format!("Listary text child: {e}")),
    }
}

pub(super) fn listary_reply(msg: u32) -> Option<LRESULT> {
    let snapshot = with_app(|a| {
        if !a.listary_messages.contains(&msg) {
            return None;
        }
        if a.closing || a.tool.is_some() {
            return Some(None);
        }
        let started = std::time::Instant::now();
        Some(Some((
            a.hwnd,
            a.listary_text,
            a.win.active_pane().listary_path(),
            a.listary_last.clone(),
            started,
        )))
    })
    .flatten()?;
    let Some((hwnd, child, path, last, started)) = snapshot else {
        return Some(LRESULT(0));
    };
    let path = path.to_string_lossy();
    let normalized = ipc::normalize(&path);
    let empty = normalized.is_empty();
    let replied = if last.as_deref() == Some(normalized) {
        true
    } else {
        let text: Vec<_> = normalized.encode_utf16().chain(Some(0)).collect();
        // SAFETY: same-thread own hidden child; no OLE/COM, no state borrow, no focus/layout.
        let replied = unsafe { SetWindowTextW(child, PCWSTR(text.as_ptr())) }.is_ok();
        with_app(|a| a.listary_last = replied.then(|| normalized.to_owned()));
        replied
    };
    let us = started.elapsed().as_micros().min(usize::MAX as u128) as usize;
    // SAFETY: scalar-only posted event to this window; no pointers or disk I/O.
    let _ = unsafe {
        PostMessageW(
            hwnd,
            WM_LISTARY_PERF,
            WPARAM(us),
            LPARAM(isize::from(empty)),
        )
    };
    Some(if replied {
        LRESULT(child.0 as isize)
    } else {
        LRESULT(0)
    })
}

// M8.10: rg -n 'WM_APP\s*\+' crates found the highest allocation at +85; +86 defers perf flushes.
pub(super) const WM_LISTARY_PERF: u32 = WM_APP + 86;

pub(super) fn listary_perf(wp: WPARAM, lp: LPARAM) {
    with_app(|a| {
        record(
            &a.diag,
            "listary_reply",
            &[
                ("us", &wp.0.to_string()),
                ("empty", &(lp.0 != 0).to_string()),
            ],
        )
    });
}

/// Dev-only: version-1 `WM_COPYDATA` sent directly to a main window navigates
/// its active pane (the M2 tests' navigation driver; no second process uses it).
#[cfg(not(feature = "release"))]
pub(super) mod test_navigate {
    use super::*;
    pub(in crate::window) const WM_TEST_NAVIGATE: u32 = WM_APP + 43;
    thread_local! {
        static QUEUE: RefCell<std::collections::VecDeque<Vec<u16>>> =
            const { RefCell::new(std::collections::VecDeque::new()) };
    }
    pub(in crate::window) fn receive(hwnd: HWND, lp: LPARAM) -> LRESULT {
        if lp.0 == 0 {
            return LRESULT(0);
        }
        // SAFETY: WM_COPYDATA supplies OS-marshalled storage for this call;
        // copied before returning, sender pointers are never retained.
        let data = unsafe {
            (lp.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT).read_unaligned()
        };
        if data.dwData != ipc::COPYDATA_MAGIC
            || data.cbData as usize > ipc::MAX_PAYLOAD
            || data.cbData < 4
            || data.lpData.is_null()
        {
            return LRESULT(0);
        }
        // SAFETY: validated bounded non-null buffer, valid during the callback.
        let bytes =
            unsafe { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) };
        let Ok(path) = ipc::decode(bytes) else {
            return LRESULT(0);
        };
        let queued = QUEUE.with(|q| {
            let Ok(mut q) = q.try_borrow_mut() else {
                return false;
            };
            if q.len() >= 32 {
                return false;
            }
            q.push_back(path);
            // SAFETY: payload-free deferred dispatch; only owned data is queued.
            if unsafe { PostMessageW(hwnd, WM_TEST_NAVIGATE, WPARAM(0), LPARAM(0)) }.is_err() {
                q.pop_back();
                return false;
            }
            true
        });
        LRESULT(isize::from(queued))
    }
    pub(in crate::window) fn drain(hwnd: HWND) {
        let paths = QUEUE
            .with(|q| q.try_borrow_mut().ok().map(|mut q| std::mem::take(&mut *q)))
            .unwrap_or_default();
        for path in paths {
            if !path.is_empty() {
                // Dev-only targeted settings hooks use the same deferred main-thread
                // path as --test-hook ops. The settings tool still receives +90/inbox.
                if let Some(op) = String::from_utf16_lossy(&path).strip_prefix("settings:") {
                    with_app(|a| a.test_settings(op));
                    if op.starts_with("run:") {
                        // Native hook actions run with the App borrow released;
                        // targeted IPC does not depend on the CLI's ops timer.
                        shortcuts::run_pending_test(hwnd);
                        multi::run_pending_test(hwnd);
                    }
                    continue;
                }
                apply_path(path, true);
            }
        }
    }
}
