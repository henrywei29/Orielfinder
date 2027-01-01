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
        let hub::Delivery {
            forward,
            foreground,
            received,
        } = delivery;
        match forward {
            hub::Forward::DownloadSite(host) => downloads::open_for_site(hwnd, host),
            hub::Forward::OpenDownloads => {
                show_main(hwnd, true);
                downloads::open(hwnd);
            }
            hub::Forward::DownloadAction { id, action, folder } => {
                show_main(hwnd, true);
                downloads::transfer(hwnd, id, action, folder);
            }
            // The program that opens the file comes to the front, not this window.
            hub::Forward::OpenDownloadedFile(path) => {
                let name = path.file_name().unwrap_or_default();
                let name = name.to_string_lossy().into_owned();
                with_app(|a| a.with_pane(|p, ctx| p.open_file(ctx, name, path)));
            }
            hub::Forward::Activate | hub::Forward::ActivateAllIfHidden => {
                if matches!(forward, hub::Forward::Activate) {
                    bring_to_front(hwnd);
                } else if !hub::show_if_all_hidden() {
                    show_main(hwnd, true);
                }
                with_app(|a| record(&a.diag, "forward_activated", &[]));
            }
            // --new-window: only a new window; this one is not activated.
            hub::Forward::NewWindow => {
                with_app(|a| a.new_window(received));
            }
            hub::Forward::Explorer(mut request) => {
                // Dropping the request without a receipt restores Explorer.
                if !request.live() {
                    continue;
                }
                if let Some(activated) = present_open(hwnd, foreground) {
                    request.visual_from = foreground.filter(|&source| !activated && source != 0);
                    with_app(|a| a.open_explorer_target(request));
                }
            }
            hub::Forward::ExplorerClosed(receipt) => {
                let current = || receipt.current(hwnd);
                after_quit(
                    || current().then(|| window_order(hwnd)).flatten(),
                    |after, flags| {
                        (after == HWND_NOTOPMOST || current()) && position_main(hwnd, after, flags)
                    },
                );
                check_unpin(hwnd);
            }
            hub::Forward::Folder(path) => {
                present_open(hwnd, foreground);
                with_app(|a| a.forward_tab(Some(path), None, None, received));
            }
            hub::Forward::Reveal { folder, names } => {
                present_open(hwnd, foreground);
                with_app(|a| a.reveal(folder, names, received));
            }
            hub::Forward::Select { parent, name } => {
                present_open(hwnd, foreground);
                with_app(|a| a.forward_tab(Some(parent), Some(name), None, received));
            }
            hub::Forward::Special(location) => {
                bring_to_front(hwnd);
                with_app(|a| a.forward_tab(None, None, Some(location), received));
            }
            hub::Forward::SearchComputer(text) => {
                bring_to_front(hwnd);
                with_app(|a| a.search_computer(&text, received));
            }
            hub::Forward::ShortcutTaken(text) => search_window::notice::show_toast(text),
            hub::Forward::SearchPreview(preview) => {
                preview::quicklook::answer_search_window(hwnd, preview);
            }
            hub::Forward::SearchDelete(request) => {
                with_app(|a| a.with_pane(|p, ctx| p.delete_from_search(ctx, request)));
            }
            // The dragging thread already brought this window to the front.
            hub::Forward::Dock { tab, point } => {
                with_app(|a| a.receive_dock(tab, point));
            }
        }
    }
}

pub(super) fn foreground_id() -> isize {
    // SAFETY: comparison only, never used as the target of a window operation.
    unsafe { GetForegroundWindow().0 as isize }
}

fn still_current(source: isize, current: isize, target: isize) -> bool {
    current == source || current == target || current == 0
}

// None means the open was cancelled. Some(false) means visual presentation only.
fn present_open(hwnd: HWND, foreground: Option<isize>) -> Option<bool> {
    let Some(source) = foreground else {
        bring_to_front(hwnd);
        return Some(true);
    };
    let target = hwnd.0 as isize;
    let expected = Cell::new(source);
    let current = || {
        let active = foreground_id();
        if active == target {
            expected.set(target);
        }
        still_current(expected.get(), active, target)
            && with_app(|a| a.hwnd == hwnd && !a.closing && a.tool.is_none()) == Some(true)
    };
    if !current() || RESTORING.get().is_some() {
        return None;
    }
    // ShowWindow can re-enter. Never activate a newly hidden or switched-away window.
    show_window(hwnd, false);
    if !current() || !visible_main(hwnd) {
        return None;
    }
    let result = request_front(
        || {
            // SAFETY: our own main window, outside APP borrows and hub locks.
            if foreground_id() != target {
                unsafe {
                    let _ = SetForegroundWindow(hwnd);
                }
            }
            if foreground_id() == target {
                expected.set(target);
            }
        },
        || {
            let order = window_order(hwnd)?;
            current().then_some(order)
        },
        |after, flags| (after == HWND_NOTOPMOST || current()) && position_main(hwnd, after, flags),
    );
    check_unpin(hwnd);
    // Some(false) can settle during navigation. Only a verified frame earns a receipt.
    result.map(|_| expected.get() == target)
}

fn check_unpin(hwnd: HWND) {
    if RESTORING.get() == Some((hwnd, false)) {
        RESTORING.set(Some((hwnd, true)));
        with_app(|a| error(&a.diag, "Window order restoration failed, retrying"));
    }
}

#[derive(Clone, Copy)]
struct Order {
    front: bool,
    topmost: bool,
    protected_owner: bool,
}

fn visible_main(hwnd: HWND) -> bool {
    // SAFETY: read-only queries.
    unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() }
}

fn topmost(hwnd: HWND) -> Option<bool> {
    // SAFETY: zero is also a valid extended style.
    unsafe {
        SetLastError(ERROR_SUCCESS);
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        (style != 0 || GetLastError() == ERROR_SUCCESS)
            .then_some(style & WS_EX_TOPMOST.0 as isize != 0)
    }
}

fn window_order(hwnd: HWND) -> Option<Order> {
    struct Scan {
        target: HWND,
        found: bool,
        order: Order,
    }
    unsafe extern "system" fn above(other: HWND, data: LPARAM) -> BOOL {
        // SAFETY: synchronous EnumWindows with exclusive stack context. No messages.
        unsafe {
            let scan = &mut *(data.0 as *mut Scan);
            if other == scan.target {
                scan.found = true;
                return FALSE;
            }
            if GetAncestor(other, GA_ROOTOWNER) == scan.target {
                // Windows propagates both band changes to owned popups, even hidden ones.
                // Never demote a pinned popup or touch a foreign owner's window group.
                if topmost(other) != Some(false)
                    || GetWindowThreadProcessId(other, None)
                        != GetWindowThreadProcessId(scan.target, None)
                {
                    scan.order.protected_owner = true;
                }
            } else if scan.order.front
                && visible_main(other)
                && (scan.order.topmost || topmost(other) != Some(true))
            {
                let mut cloaked = 0u32;
                let _ = DwmGetWindowAttribute(
                    other,
                    DWMWA_CLOAKED,
                    (&mut cloaked as *mut u32).cast(),
                    size_of::<u32>() as u32,
                );
                if cloaked == 0 {
                    scan.order.front = false;
                }
            }
            TRUE
        }
    }
    if !visible_main(hwnd) {
        return None;
    }
    let mut scan = Scan {
        target: hwnd,
        found: false,
        order: Order {
            front: true,
            topmost: topmost(hwnd)?,
            protected_owner: false,
        },
    };
    // SAFETY: only inspect the current desktop's order down to our own window.
    unsafe {
        scan.order.protected_owner = GetAncestor(hwnd, GA_ROOTOWNER) != hwnd;
        let _ = EnumWindows(Some(above), LPARAM((&mut scan as *mut Scan) as isize));
    }
    (scan.found && visible_main(hwnd)).then_some(scan.order)
}

pub(super) fn presented_in_front(hwnd: HWND) -> bool {
    RESTORING.get().is_none() && window_order(hwnd).is_some_and(|order| order.front)
}

const FRONT_FLAGS: SET_WINDOW_POS_FLAGS =
    SET_WINDOW_POS_FLAGS(SWP_NOMOVE.0 | SWP_NOSIZE.0 | SWP_NOACTIVATE.0 | SWP_NOOWNERZORDER.0);

fn request_front(
    activate: impl FnOnce(),
    inspect: impl Fn() -> Option<Order>,
    mut position: impl FnMut(HWND, SET_WINDOW_POS_FLAGS) -> bool,
) -> Option<bool> {
    activate();
    let initial = inspect()?;
    if initial.front || initial.topmost {
        return Some(initial.front);
    }
    position(HWND_TOP, FRONT_FLAGS);
    promote_if_covered(inspect, position)
}

fn promote_if_covered(
    inspect: impl Fn() -> Option<Order>,
    mut position: impl FnMut(HWND, SET_WINDOW_POS_FLAGS) -> bool,
) -> Option<bool> {
    let order = inspect()?;
    if order.front || order.topmost || order.protected_owner {
        return Some(order.front);
    }
    // No message pump, I/O, foreground checks or early exit between these calls.
    // Even a failed promotion may have changed the style.
    position(HWND_TOPMOST, FRONT_FLAGS);
    if !position(HWND_NOTOPMOST, FRONT_FLAGS)
        && !position(HWND_NOTOPMOST, FRONT_FLAGS | SWP_NOSENDCHANGING)
    {
        return None;
    }
    let final_order = inspect()?;
    (!final_order.topmost).then_some(final_order.front)
}

fn after_quit(
    inspect: impl Fn() -> Option<Order>,
    position: impl FnMut(HWND, SET_WINDOW_POS_FLAGS) -> bool,
) -> Option<bool> {
    if RESTORING.get().is_some() {
        return None;
    }
    promote_if_covered(inspect, position)
}

const TIMER_UNPIN: usize = 55;
thread_local! {
    // The timer may dispatch reentrantly. Enable it only after both synchronous attempts.
    static RESTORING: Cell<Option<(HWND, bool)>> = const { Cell::new(None) };
}

unsafe extern "system" fn retry_unpin(hwnd: HWND, _: u32, _: usize, _: u32) {
    if RESTORING.get() == Some((hwnd, true)) {
        position_main(hwnd, HWND_NOTOPMOST, FRONT_FLAGS | SWP_NOSENDCHANGING);
    }
}

fn position_main(hwnd: HWND, after: HWND, flags: SET_WINDOW_POS_FLAGS) -> bool {
    // SAFETY: UI thread only. Arm cleanup before promotion. It is independent of
    // request cancellation, a foreground switch, and any reentrant APP borrow.
    unsafe {
        if after == HWND_TOPMOST {
            if RESTORING.get().is_some()
                || topmost(hwnd) != Some(false)
                || SetTimer(hwnd, TIMER_UNPIN, 32, Some(retry_unpin)) == 0
            {
                return false;
            }
            RESTORING.set(Some((hwnd, false)));
        }
        if after != HWND_NOTOPMOST {
            return SetWindowPos(hwnd, after, 0, 0, 0, 0, flags).is_ok();
        }
        if !matches!(RESTORING.get(), Some((owner, _)) if owner == hwnd)
            || GetWindowThreadProcessId(hwnd, None)
                != windows::Win32::System::Threading::GetCurrentThreadId()
        {
            return false;
        }
        let _ = SetWindowPos(hwnd, after, 0, 0, 0, 0, flags);
        if topmost(hwnd) != Some(false) {
            return false;
        }
        RESTORING.set(None);
        let _ = KillTimer(hwnd, TIMER_UNPIN);
        true
    }
}

pub(super) fn bring_to_front(hwnd: HWND) {
    if show_window(hwnd, true) {
        platform::try_front(hwnd);
    }
}

/// Explicit activation (including Win+E) may arrive via WM_TRAY_SHOW.
/// Wait until the window is restored: releasing Win can change the last input.
pub(super) fn show_main(hwnd: HWND, foreground: bool) {
    if show_window(hwnd, foreground) && foreground {
        platform::take_front(hwnd);
    }
}

fn show_window(hwnd: HWND, foreground: bool) -> bool {
    let number = if settings_window::THREAD.get() {
        settings_window::with(|s| s.number())
    } else {
        with_app(|a| {
            a.startup_pending = false;
            a.no
        })
    };
    let Some(no) = number else {
        return false;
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
        if !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
    }
    with_app(|a| {
        a.tray_placement = None;
        a.shelf_tray(false);
    });
    hub::set_hidden(no, false);
    true
}

pub(super) fn reveal_tab(
    panes: &crate::workspace::Workspaces<crate::pane::PaneState>,
    folder: &std::path::Path,
) -> Option<usize> {
    std::iter::once(panes.active_tab)
        .chain(0..panes.tabs.len())
        .find(|&i| {
            panes
                .get(panes.tabs[i].workspace.active())
                .is_some_and(|s| {
                    s.location == crate::pane::special::Location::Folder
                        && !s.log_page.open
                        && !s.search.active()
                        && crate::pane::model::same_folder(
                            s.navigation
                                .loading
                                .as_ref()
                                .unwrap_or(&s.navigation.current),
                            folder,
                        )
                })
        })
}

impl App {
    fn reveal(
        &mut self,
        folder: std::path::PathBuf,
        names: Vec<String>,
        received: std::time::Instant,
    ) {
        if self.closing || names.is_empty() {
            return;
        }
        if let Some(index) = reveal_tab(&self.win.panes, &folder) {
            self.switch_tab(index, true);
            if self.win.panes.active_tab != index {
                return;
            }
            self.with_pane(|p, ctx| {
                // A pending navigation is already fetching this folder. Refreshing
                // navigation.current here would navigate back to the previous one.
                if p.s.navigation.loading.is_none() {
                    if p.in_miller() {
                        let s = &mut *p.s;
                        let current = s.views.miller.current_index();
                        s.views.miller.focus_column(current, &mut s.model, false);
                    }
                    p.request_refresh(ctx, true);
                }
            });
        } else {
            let old = self.win.panes.active_id();
            let view = Some(self.win.active().views.mode).filter(|v| v.is_folder_view());
            self.tab_request(tabs::TabRequest::OpenForwarded {
                path: folder.clone(),
                view,
            });
            if self.win.panes.active_id() == old {
                return;
            }
        }
        self.with_pane(|p, ctx| {
            let pending = crate::pane::edit_ops::PendingSelect::reveal(p.s.id, folder, names);
            p.accept_select(ctx, pending);
        });
        self.tabs.paint_events.push(("forward_tab", received));
    }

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
    /// Ctrl+N and --new-window open Home. Tear-offs keep their own transfer path.
    pub(super) fn new_window(&mut self, started: std::time::Instant) {
        self.new_window_with_extract(started, None);
    }
    pub(super) fn new_window_with_extract(
        &mut self,
        started: std::time::Instant,
        extract: Option<password::Handoff>,
    ) {
        let tab = crate::workspace::tabs::TabSnapshot::from_record(
            &oriel_core::session::TabRecord::home(),
        );
        let rect = placement::new_window_bounds(self.hwnd);
        match hub::spawn_window(startup::WindowSpec {
            tab,
            rect,
            started,
            follow: None,
            transfer: false,
            extract,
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

pub(super) fn setup_current_folder_query(hwnd: HWND, diag: &SharedDiagnostics) {
    let name = HSTRING::from(CURRENT.current_folder_message);
    // SAFETY: identity string lives through synchronous registration.
    let message = unsafe { RegisterWindowMessageW(&name) };
    if message == 0 {
        error(
            diag,
            &format!("register current-folder query: {}", Error::from_win32()),
        );
        return;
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
                a.folder_text = text;
                a.folder_text_last = Some(String::new());
                a.folder_message = message;
                a.with_pane(|p, ctx| p.post_path_display(ctx));
            });
        }
        Err(e) => error(diag, &format!("current-folder text child: {e}")),
    }
}

impl App {
    /// Other threads of this process start the commands of the user in this folder.
    pub(super) fn publish_folder(&mut self) {
        let folder = self.win.active_pane().folder_for_commands();
        let folder = ipc::normalize(&folder.to_string_lossy()).to_owned();
        hub::set_folder(self.no, folder.into());
    }
}

pub(super) fn current_folder_reply(msg: u32) -> Option<LRESULT> {
    let snapshot = with_app(|a| {
        if a.folder_message == 0 || a.folder_message != msg {
            return None;
        }
        if a.closing || a.tool.is_some() {
            return Some(None);
        }
        let started = std::time::Instant::now();
        Some(Some((
            a.hwnd,
            a.folder_text,
            a.win.active_pane().reported_folder_path(),
            a.folder_text_last.clone(),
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
        with_app(|a| a.folder_text_last = replied.then(|| normalized.to_owned()));
        replied
    };
    let us = started.elapsed().as_micros().min(usize::MAX as u128) as usize;
    // SAFETY: scalar-only posted event to this window; no pointers or disk I/O.
    let _ = unsafe {
        PostMessageW(
            hwnd,
            WM_CURRENT_FOLDER_PERF,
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
pub(super) const WM_CURRENT_FOLDER_PERF: u32 = WM_APP + 86;

pub(super) fn current_folder_perf(wp: WPARAM, lp: LPARAM) {
    with_app(|a| {
        record(
            &a.diag,
            "current_folder_reply",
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
                if let Some(step) = String::from_utf16_lossy(&path).strip_prefix("bar:") {
                    command_bar::test_bar_step(hwnd, step);
                    continue;
                }
                // Dev-only targeted settings hooks use the same deferred main-thread
                // path as --test-hook ops. The settings tool still receives +90/inbox.
                if let Some(op) = String::from_utf16_lossy(&path).strip_prefix("settings:") {
                    with_app(|a| a.test_settings(op));
                    if op.starts_with("run:") {
                        // Native hook actions run with the App borrow released;
                        // targeted IPC does not depend on the CLI's ops timer.
                        shortcuts::run_pending_test(hwnd);
                        search::run_pending_test();
                        multi::run_pending_test(hwnd);
                    }
                    continue;
                }
                apply_path(path, true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COVERED: Order = Order {
        front: false,
        topmost: false,
        protected_owner: false,
    };
    const FRONT: Order = Order {
        front: true,
        ..COVERED
    };

    #[test]
    fn bug054_quit_reorders_the_original_foreground_after_a_visual_receipt() {
        let state = Cell::new(COVERED);
        let inspect = || Some(state.get());
        let mut calls = Vec::new();
        let mut position = |after, flags: SET_WINDOW_POS_FLAGS| {
            assert!(flags.contains(SWP_NOACTIVATE | SWP_NOOWNERZORDER));
            calls.push(after);
            if after == HWND_NOTOPMOST {
                state.set(FRONT);
            }
            true
        };
        assert_eq!(request_front(|| (), inspect, &mut position), Some(true));
        // The frame was acknowledged. Destroying Explorer reorders its predecessor.
        state.set(COVERED);
        assert_eq!(after_quit(inspect, position), Some(true));
        assert!(state.get().front && !state.get().topmost);
        assert_eq!(
            calls,
            [
                HWND_TOP,
                HWND_TOPMOST,
                HWND_NOTOPMOST,
                HWND_TOPMOST,
                HWND_NOTOPMOST
            ]
        );
    }

    #[test]
    fn bug054_after_quit_skips_stale_already_front_and_protected_windows() {
        for order in [
            None,
            Some(FRONT),
            Some(Order {
                topmost: true,
                ..COVERED
            }),
            Some(Order {
                protected_owner: true,
                ..COVERED
            }),
        ] {
            assert_eq!(
                after_quit(|| order, |_, _| panic!("unexpected position")),
                order.map(|o| o.front)
            );
        }
    }

    #[test]
    fn bug054_after_quit_cancellation_during_raise_still_unpins() {
        let valid = Cell::new(true);
        let mut calls = Vec::new();
        let front = after_quit(
            || valid.get().then_some(COVERED),
            |after, _| {
                calls.push(after);
                valid.set(false);
                true
            },
        );
        assert_eq!(calls, [HWND_TOPMOST, HWND_NOTOPMOST]);
        assert_eq!(front, None);
    }

    #[test]
    fn bug054_successful_top_can_still_leave_the_target_covered() {
        let mut calls = Vec::new();
        let state = Cell::new(COVERED);
        let ok = request_front(
            || (),
            || Some(state.get()),
            |after, flags| {
                assert!(flags.contains(SWP_NOACTIVATE | SWP_NOOWNERZORDER));
                calls.push(after);
                if after == HWND_NOTOPMOST {
                    state.set(FRONT);
                }
                true
            },
        );
        assert_eq!(calls, [HWND_TOP, HWND_TOPMOST, HWND_NOTOPMOST]);
        assert_eq!(ok, Some(true));
    }

    #[test]
    fn bug054_position_success_is_not_proof_of_visual_order() {
        assert_eq!(
            request_front(|| (), || Some(COVERED), |_, _| true),
            Some(false)
        );
    }

    #[test]
    fn bug054_denied_activation_raises_once_in_the_existing_z_band() {
        let mut raised = Vec::new();
        let state = Cell::new(COVERED);
        assert_eq!(
            request_front(
                || (),
                || Some(state.get()),
                |after, flags| {
                    raised.push((after, flags));
                    state.set(FRONT);
                    true
                }
            ),
            Some(true)
        );
        assert_eq!(
            raised,
            [(
                HWND_TOP,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER
            )]
        );
    }

    #[test]
    fn bug054_visible_window_is_not_enough_if_both_requests_fail() {
        assert_eq!(request_front(|| (), || Some(COVERED), |_, _| false), None);
    }

    #[test]
    fn bug054_foreground_needs_no_second_raise() {
        for order in [
            FRONT,
            Order {
                topmost: true,
                ..COVERED
            },
        ] {
            assert_eq!(
                request_front(|| (), || Some(order), |_, _| panic!("unexpected raise")),
                Some(order.front)
            );
        }
    }

    #[test]
    fn bug054_protected_popup_or_user_switch_prevents_promotion() {
        for next in [
            Some(Order {
                protected_owner: true,
                ..COVERED
            }),
            None,
        ] {
            let state = Cell::new(Some(COVERED));
            let result = request_front(
                || (),
                || state.get(),
                |after, _| {
                    assert_eq!(after, HWND_TOP);
                    state.set(next);
                    true
                },
            );
            assert_eq!(result, next.map(|_| false));
        }
    }

    #[test]
    fn bug054_promotion_failure_or_user_switch_cannot_skip_cleanup() {
        let valid = Cell::new(true);
        let mut calls = Vec::new();
        let result = request_front(
            || (),
            || valid.get().then_some(COVERED),
            |after, _| {
                calls.push(after);
                if after == HWND_TOPMOST {
                    valid.set(false);
                    return false;
                }
                true
            },
        );
        assert_eq!(result, None);
        assert_eq!(calls, [HWND_TOP, HWND_TOPMOST, HWND_NOTOPMOST]);
    }

    #[test]
    fn bug054_unverified_demotion_never_earns_a_receipt() {
        let state = Cell::new(COVERED);
        assert_eq!(
            request_front(
                || (),
                || Some(state.get()),
                |after, _| {
                    if after == HWND_TOPMOST {
                        state.set(Order {
                            topmost: true,
                            ..FRONT
                        });
                    }
                    true
                }
            ),
            None
        );
    }

    #[test]
    fn bug054_demotion_failure_retries_only_cleanup() {
        let state = Cell::new(COVERED);
        let mut calls = Vec::new();
        let result = request_front(
            || (),
            || Some(state.get()),
            |after, flags| {
                calls.push(after);
                if after == HWND_NOTOPMOST {
                    if !flags.contains(SWP_NOSENDCHANGING) {
                        return false;
                    }
                    assert!(flags.contains(SWP_NOACTIVATE));
                    state.set(FRONT);
                }
                true
            },
        );
        assert_eq!(
            calls,
            [HWND_TOP, HWND_TOPMOST, HWND_NOTOPMOST, HWND_NOTOPMOST]
        );
        assert_eq!(result, Some(true));
    }

    #[test]
    fn bug054_switch_during_resolution_or_restore_cancels_activation() {
        assert!(still_current(1, 1, 2));
        assert!(still_current(1, 2, 2));
        assert!(!still_current(1, 3, 2));
    }
}
