//! One lazy, borderless password EDIT per main window. Child HWND operations
//! run after releasing APP, including SetWindowTextW (synchronous EN_CHANGE).
use super::*;
use crate::{
    pane::{ops::ExtractBatch, password::intersection},
    workspace::PaneId,
};
use oriel_core::catalogue::Key;
use oriel_fs::remote::Secret;
use std::{collections::VecDeque, path::PathBuf};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
const ID: usize = 109;
pub(crate) const WM_READY: u32 = WM_APP + 99;
pub(crate) const WM_SYNC: u32 = WM_APP + 100;
pub(crate) const WM_SUBMIT: u32 = WM_APP + 101;
pub(super) const WM_INBOX: u32 = WM_APP + 102;

pub(super) enum Message {
    Unlocked(PathBuf, usize),
    Fallback(ExtractBatch),
    #[cfg(not(feature = "release"))]
    Test(Test),
}

/// A spawn failure, including a secondary STA failing before its first
/// frame, returns the original batch to the source window.
pub(crate) struct Handoff {
    source: registry::WindowNo,
    jobs: VecDeque<oriel_ops::jobs::JobSpec>,
}
impl Handoff {
    pub(super) fn batch(&self) -> ExtractBatch {
        ExtractBatch {
            jobs: self.jobs.clone(),
            ..Default::default()
        }
    }
    fn fallback(&mut self) -> Option<ExtractBatch> {
        (!self.jobs.is_empty()).then(|| ExtractBatch {
            jobs: std::mem::take(&mut self.jobs),
            ..Default::default()
        })
    }
    pub(super) fn accept(mut self) {
        self.jobs.clear();
    }
}
impl Drop for Handoff {
    fn drop(&mut self) {
        if let Some(batch) = self.fallback() {
            hub::archive_message(self.source, Message::Fallback(batch));
        }
    }
}
pub(super) fn close() {
    let edit = with_app(|a| {
        a.each_pane(|p, ctx| p.leave_password(ctx));
        a.win.services.ops.cancel_extract_queue();
        a.password.owner = None;
        a.password.hwnd()
    })
    .flatten();
    if let Some(hwnd) = edit {
        // SAFETY: clear even on close-to-tray, outside the state borrow.
        unsafe {
            let _ = SetWindowTextW(hwnd, w!(""));
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}
pub(super) fn batch() -> LRESULT {
    with_app(|a| {
        while let Some(batch) = a.win.services.ops.locked.pop_front() {
            if let Some(id) = batch.owner {
                a.with_pane_id(id, |p, ctx| p.show_extract(ctx, batch));
            } else {
                a.new_window_with_extract(
                    std::time::Instant::now(),
                    Some(Handoff {
                        source: a.no,
                        jobs: batch.jobs,
                    }),
                );
            }
        }
    });
    LRESULT(0)
}
pub(super) fn inbox() -> LRESULT {
    let messages = with_app(|a| hub::take_archives(a.no)).unwrap_or_default();
    for message in messages {
        match message {
            Message::Fallback(batch) => {
                with_app(|a| a.with_pane(|p, ctx| p.show_extract(ctx, batch)));
            }
            Message::Unlocked(path, origin) => {
                with_app(|a| {
                    a.each_pane(|p, ctx| {
                        p.s.preview.archive_unlocked(&path);
                        p.s.views.miller.refresh_encrypted(&path);
                        p.refresh_unlocked_archive(ctx, &path, origin);
                    });
                    a.refresh_unlocked_quick_look(&path);
                    a.refresh_preview_inputs();
                    changed(a, true);
                });
            }
            #[cfg(not(feature = "release"))]
            Message::Test(test) => run_test(test),
        }
    }
    LRESULT(0)
}
pub(super) fn ready(wp: WPARAM) -> LRESULT {
    if let Some(path) = with_app(|a| a.with_wake(wp, |p, ctx| p.password_ready(ctx)))
        .flatten()
        .flatten()
    {
        for window in hub::archive_windows() {
            hub::archive_message(window.no, Message::Unlocked(path.clone(), wp.0));
        }
    }
    LRESULT(0)
}

#[derive(Default)]
pub(super) struct Host {
    pub(super) edit: Option<edit::EditHost>,
    owner: Option<(PaneId, u64)>,
    clip: Option<[i32; 4]>,
    resume: bool,
    cue: &'static str,
}
impl Host {
    pub(super) fn hwnd(&self) -> Option<HWND> {
        self.edit.as_ref().map(|e| e.hwnd)
    }
}
fn owner(a: &App) -> Option<(PaneId, u64)> {
    let p = a.win.active();
    (!a.closing
        && p.model.panel.encrypted()
        && p.navigation.loading.is_none()
        && p.location == crate::pane::special::Location::Folder
        && !p.search.active()
        && !p.log_page.open)
        .then_some((p.id, p.password.epoch))
}
fn covered(a: &App, field: [f32; 4]) -> bool {
    let ops = &a.win.services.ops;
    let scale = a.g.dpi().max(96.) / 96.;
    let overlaps = |r: [f32; 4]| intersection(field, r.map(|v| v * scale)).is_some();
    (a.sidebar.overlay() && field[0] < a.sidebar_columns().splitter.right as f32)
        || a.help.is_some()
        || a.palette.is_open()
        || a.nav_popup.popup.is_open()
        || a.win.active().menu.is_open()
        || a.tabs.ole_strip
        || a.win.services.edit.dialog_open
        || a.win.active().bin.dialog_open
        || ops.batch.is_some()
        || ops.dialog.is_some()
        || ops.panel.rect().is_some_and(overlaps)
        || ops.toast.accessibility().is_some_and(|(_, r)| overlaps(r))
        || popup::is_open()
        || workspaces::modal_open()
}

fn write_secret(hwnd: HWND, text: &str) {
    let mut wide = Vec::with_capacity(text.len() + 1);
    wide.extend(text.encode_utf16().chain(Some(0)));
    // SAFETY: owned UI child, the terminated buffer is copied before return.
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
    }
    wipe(&mut wide);
}
fn wipe(wide: &mut [u16]) {
    for unit in wide {
        // SAFETY: exclusive reference to a live element in the temporary buffer.
        unsafe {
            std::ptr::write_volatile(unit, 0);
        }
    }
}
fn read_secret(hwnd: HWND) -> Secret {
    // SAFETY: querying our own single-line EDIT outside APP, with space for NUL.
    unsafe {
        let mut wide = vec![0u16; GetWindowTextLengthW(hwnd).max(0) as usize + 1];
        let n = GetWindowTextW(hwnd, &mut wide).max(0) as usize;
        let value = Secret::new(String::from_utf16_lossy(wide.get(..n).unwrap_or_default()));
        wipe(&mut wide);
        let _ = SetWindowTextW(hwnd, w!(""));
        value
    }
}
fn set_clip(host: &mut Host, hwnd: HWND, clip: [i32; 4]) {
    if host.clip == Some(clip) {
        return;
    }
    let [l, t, r, b] = clip;
    // SAFETY: the region uses child-local coordinates. Windows owns the
    // HRGN on success; otherwise the caller must release it.
    unsafe {
        let region = CreateRectRgn(l, t, r, b);
        if !region.is_invalid() {
            if SetWindowRgn(hwnd, region, true) != 0 {
                host.clip = Some(clip);
            } else {
                let _ = DeleteObject(region);
            }
        }
    }
}
pub(super) fn sync() -> LRESULT {
    uia::chrome::invalidate_surface(uia::chrome::Surface::ArchivePassword);
    let Some((mut host, parent, current, geometry, focus, busy, restore, strings, dpi)) =
        with_app(|a| {
            let dpi = a.g.dpi().max(96.);
            let current = owner(a);
            let geometry = current
                .and_then(|_| a.win.active().password_boxes(dpi / 96.))
                .filter(|b| b.visible().is_some() && !covered(a, b.field));
            let pane = a.win.active_mut();
            let page = &mut pane.model.panel.password;
            let focus = geometry.is_some()
                && a.window_active
                && !page.busy
                && std::mem::take(&mut page.request_focus);
            let restore = if geometry.is_some() {
                pane.password.restore.take()
            } else {
                None
            };
            if focus {
                a.ui.input.focus(&a.ui.tree, Some(a.ui.content), false);
            }
            (
                std::mem::take(&mut a.password),
                a.hwnd,
                current,
                geometry,
                focus,
                page.busy,
                restore,
                pane.model.strings,
                dpi as u32,
            )
        })
    else {
        return LRESULT(0);
    };
    if current != host.owner {
        host.resume = false;
        if let Some(hwnd) = host.hwnd() {
            // SAFETY: this window owns the EDIT, and APP is released.
            unsafe {
                let _ = SetWindowTextW(hwnd, w!(""));
                if GetFocus() == hwnd {
                    edit::focus(parent, false);
                }
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        host.owner = current;
    }
    if let Some(b) = geometry {
        let [left, top, right, bottom] = b.field.map(|v| v.round() as i32);
        let rect = Rect {
            left,
            top,
            right,
            bottom,
        };
        let font = crate::demo::EDIT_FONT_DIP;
        let pad = crate::theme::metrics::FIELD_PADDING;
        if host.edit.is_none() {
            host.edit = edit::EditHost::create_with_border(
                parent,
                rect,
                dpi,
                &[0],
                ID,
                subclass,
                (WINDOW_STYLE((ES_AUTOHSCROLL | ES_PASSWORD) as u32), font),
                false,
            )
            .ok();
        }
        if let Some(e) = host.edit.as_mut() {
            let _ = e.set_accessible_name(strings.t(Key::ArchivePasswordName));
            let cue = strings.t(Key::AuthPassword);
            if cue != host.cue {
                edit::set_cue_banner(e.hwnd, cue);
                host.cue = cue;
            }
            let _ = e.update_line(rect, dpi, font, pad);
            let line = edit::line_rect(rect, dpi, e.line_height(), pad);
            let hwnd = e.hwnd;
            let [x, y, r, d] = b.clip.map(|v| v.round() as i32);
            set_clip(
                &mut host,
                hwnd,
                [
                    (x - line.left).max(0),
                    (y - line.top).max(0),
                    r.min(line.right) - line.left,
                    d.min(line.bottom) - line.top,
                ],
            );
            if let Some(value) = restore.as_ref().and_then(|s| s.text().ok()) {
                write_secret(hwnd, value);
            }
            // SAFETY: live native children, called on their owning thread outside APP.
            unsafe {
                if busy && GetFocus() == hwnd {
                    edit::focus(parent, false);
                }
                let _ = EnableWindow(hwnd, !busy);
                let _ = ShowWindow(hwnd, SW_SHOWNA);
            }
            let resume = std::mem::take(&mut host.resume);
            if !busy && (focus || resume) {
                edit::focus(hwnd, restore.is_some());
            }
        }
    } else if let Some(hwnd) = host.hwnd() {
        // SAFETY: transient occlusion retains text only for the same live page.
        unsafe {
            if GetFocus() == hwnd {
                host.resume = current.is_some();
                edit::focus(parent, false);
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
    let focused = host.hwnd().is_some_and(|h| {
        // SAFETY: current UI thread's focus only.
        unsafe { GetFocus() == h }
    });
    with_app(|a| {
        a.password = host;
        let page = &mut a.win.active_mut().model.panel.password;
        let repaint = page.focus != focused;
        page.focus = focused;
        if focused {
            page.button = false;
        }
        changed(a, repaint);
    });
    LRESULT(0)
}
pub(super) fn disabled_edit(lp: LPARAM) -> bool {
    // SAFETY: WM_CTLCOLORSTATIC supplies the painting child's HWND.
    unsafe { GetDlgCtrlID(HWND(lp.0 as _)) == ID as i32 }
}
pub(super) fn is_change(wp: WPARAM) -> bool {
    wp.0 & 0xffff == ID && wp.0 >> 16 == 0x0300
}
pub(super) fn changed_text() -> LRESULT {
    with_app(|a| {
        if a.password.hwnd().is_some() {
            let page = &mut a.win.active_mut().model.panel.password;
            let dirty = std::mem::take(&mut page.wrong);
            changed(a, dirty);
        }
    });
    LRESULT(0)
}
pub(super) fn submit() -> LRESULT {
    let Some((id, hwnd)) = with_app(|a| {
        let id = owner(a)?;
        (a.password.owner == Some(id) && !a.win.active().model.panel.password.busy)
            .then_some((id, a.password.hwnd()?))
    })
    .flatten() else {
        return LRESULT(0);
    };
    let value = read_secret(hwnd);
    with_app(|a| {
        if owner(a) == Some(id) {
            a.with_pane(|p, ctx| p.begin_password(ctx, Some(value)));
        }
    });
    sync()
}

/// The page's own Tab stops. `None` leaves it, so Tab goes on to the next region
/// of the window instead of circling here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    List,
    Field,
    Button,
}
fn tab_stop(from: Stop, reverse: bool) -> Option<Stop> {
    match (from, reverse) {
        (Stop::List, false) | (Stop::Button, true) => Some(Stop::Field),
        (Stop::Field, false) => Some(Stop::Button),
        (Stop::Field, true) => Some(Stop::List),
        (Stop::Button, false) | (Stop::List, true) => None,
    }
}

pub(super) fn key(hwnd: HWND, k: KeyChord) -> bool {
    if k.ctrl || k.alt || !matches!(k.vk, 9 | 13 | 27 | 32) {
        return false;
    }
    let Some((parent, in_edit, button, busy)) = with_app(|a| {
        let page = &a.win.active().model.panel.password;
        let in_edit = a.password.hwnd() == Some(hwnd);
        (owner(a).is_some()
            && (in_edit
                || (a.hwnd == hwnd
                    && (page.busy || page.button || a.ui.input.focused == Some(a.ui.content))))
            && !a.win.active().menu.is_open()
            && a.win.services.ops.dialog.is_none())
        .then_some((a.hwnd, in_edit, page.button, page.busy))
    })
    .flatten() else {
        return false;
    };
    if in_edit && edit::composing(hwnd) {
        return false;
    }
    match k.vk {
        27 if busy => {
            with_app(|a| a.with_pane(|p, ctx| p.cancel_password(ctx)));
        }
        13 if (in_edit || button) && !busy => {
            let _ = platform::post(parent, WM_SUBMIT);
        }
        32 if button && !busy => {
            let _ = platform::post(parent, WM_SUBMIT);
        }
        9 | 27 if !busy && (k.vk == 9 || in_edit || button) => {
            let from = if in_edit {
                Stop::Field
            } else if button {
                Stop::Button
            } else {
                Stop::List
            };
            let next = if k.vk == 27 {
                Some(Stop::List)
            } else {
                tab_stop(from, k.shift)
            };
            with_app(|a| {
                let page = &mut a.win.active_mut().model.panel.password;
                page.request_focus = next == Some(Stop::Field);
                page.button = next == Some(Stop::Button);
                a.ui.input.focus(&a.ui.tree, Some(a.ui.content), true);
                changed(a, true);
            });
            match next {
                Some(Stop::Field) => {
                    sync();
                }
                Some(_) => edit::focus(parent, false),
                None => return false,
            }
        }
        _ => return false,
    }
    true
}
unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN if handle_key(hwnd, msg, wp, lp) => return LRESULT(0),
        WM_CHAR | WM_SYSCHAR if suppress_char(hwnd, msg, wp, lp) => return LRESULT(0),
        WM_CHAR if matches!(wp.0, 9 | 13 | 27) => return LRESULT(0),
        WM_SETFOCUS | WM_KILLFOCUS => {
            with_app(|a| {
                if a.password.hwnd() == Some(hwnd) {
                    let page = &mut a.win.active_mut().model.panel.password;
                    page.focus = msg == WM_SETFOCUS;
                    if page.focus {
                        page.button = false;
                    }
                    changed(a, true);
                }
            });
        }
        WM_NCDESTROY => {
            // SAFETY: unregister this exact subclass before the EDIT is destroyed.
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(subclass), 1);
            }
        }
        _ => {}
    }
    // SAFETY: unchanged EDIT message on its owning UI thread.
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

#[cfg(not(feature = "release"))]
pub(super) enum Test {
    Password(Secret),
    Focus,
    Cancel,
    State,
}
#[cfg(not(feature = "release"))]
pub(crate) fn test_step(step: String) {
    let test = if step.starts_with("archive:password:") {
        Test::Password(Secret::new(step))
    } else {
        match step.as_str() {
            "archive:focus" => Test::Focus,
            "archive:cancel" => Test::Cancel,
            "archive:state" => Test::State,
            _ => return,
        }
    };
    if let Some(window) = hub::archive_windows().first() {
        hub::archive_message(window.no, Message::Test(test));
    }
}
#[cfg(not(feature = "release"))]
fn run_test(test: Test) {
    match test {
        Test::Focus => {
            with_app(|a| {
                a.win.active_mut().model.panel.password.request_focus = true;
                changed(a, true);
            });
            sync();
        }
        Test::Cancel => {
            with_app(|a| a.with_pane(|p, ctx| p.cancel_password(ctx)));
            sync();
        }
        Test::Password(value) => {
            sync();
            if let Some(hwnd) = with_app(|a| owner(a).and_then(|_| a.password.hwnd())).flatten() {
                if let Some(input) = value
                    .text()
                    .ok()
                    .and_then(|s| s.strip_prefix("archive:password:"))
                {
                    write_secret(hwnd, input);
                    submit();
                }
            }
        }
        Test::State => {
            with_app(|a| {
                let s = a.win.active();
                let page = &s.model.panel.password;
                let field = s.password_boxes(a.g.dpi().max(96.) / 96.).map(|b| b.field);
                let (visible, focus) = a.password.hwnd().map_or((false, false), |h| {
                    // SAFETY: focus and visibility queries only. Never read the EDIT.
                    unsafe { (IsWindowVisible(h).as_bool(), GetFocus() == h) }
                });
                let hint = if field.is_some() {
                    format!("{:?}", page.hint())
                } else {
                    String::new()
                };
                record(
                    &a.diag,
                    "archive_state",
                    &[
                        ("page", &field.is_some().to_string()),
                        ("visible", &visible.to_string()),
                        ("focus", &focus.to_string()),
                        ("rect", &format!("{field:?}")),
                        ("verifying", &page.busy.to_string()),
                        ("hint", &hint),
                        ("pending_extract", &s.password.pending.is_some().to_string()),
                    ],
                );
            });
        }
    }
}

#[test]
fn archive_password_tab_visits_each_stop_then_leaves_the_page() {
    let walk = |mut at: Stop, reverse: bool| {
        let mut seen = vec![at];
        while let Some(next) = tab_stop(at, reverse) {
            assert!(!seen.contains(&next), "Tab is trapped on the page");
            seen.push(next);
            at = next;
        }
        seen
    };
    assert_eq!(
        walk(Stop::List, false),
        [Stop::List, Stop::Field, Stop::Button]
    );
    assert_eq!(
        walk(Stop::Button, true),
        [Stop::Button, Stop::Field, Stop::List]
    );
}

#[test]
fn archive_password_window_failure_returns_exact_batch_once() {
    use oriel_ops::jobs::JobSpec;
    let jobs = VecDeque::from(["one.zip", "two.rar"].map(|name| JobSpec::Extract {
        source: name.into(),
        parent: Some("dest".into()),
        code_page: 936,
    }));
    let mut handoff = Handoff {
        source: 1,
        jobs: jobs.clone(),
    };
    assert_eq!(handoff.batch().jobs, jobs);
    assert_eq!(handoff.fallback().unwrap().jobs, jobs);
    assert!(handoff.fallback().is_none());
}

#[cfg(all(test, not(feature = "release")))]
#[test]
fn archive_password_dev_cli_never_formats_ops() {
    let hook = oriel_core::cli::TestHook {
        ops: vec!["archive:password:sentinel".into()],
        ..Default::default()
    };
    assert!(!format!("{hook:?}").contains("sentinel"));
}
