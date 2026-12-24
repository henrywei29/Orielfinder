//! M9.12 round 2. The window owns popup requests, edit choice and native actions.
//! Only `pane::subfolders::Service` performs directory/index I/O.
use super::*;
use crate::{
    pane::{
        nav_popup::{Kind, Move, Row, State as PopupState},
        subfolders::{self, Choice, ListKind, Reply, Request, Status},
    },
    workspace::PaneId,
};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

pub(super) struct Pending {
    generation: u64,
    pane: PaneId,
    prefix: String,
    short_input: Option<String>,
    child: Option<PathBuf>,
    kind: ListKind,
}
pub(super) struct EditSession {
    pane: PaneId,
    pub choice: Choice,
}
#[derive(Default)]
pub(super) struct State {
    service: Option<subfolders::Service>,
    pending: Option<Pending>,
    edit: Option<EditSession>,
    replacing: bool,
    #[cfg(not(feature = "release"))]
    hook: Option<String>,
    replacement: Option<String>,
    finish_edit: bool,
    pub source: &'static str,
    pub offline: bool,
    pub hold_ms: f64,
    loading_ms: Option<f64>,
    cancelled_before: usize,
    crumb_press: Option<(PaneId, PathBuf, [f32; 4], Instant)>,
}
impl State {
    pub(super) fn close_popup(&mut self) {
        self.crumb_press = None;
        if let Some(service) = &self.service {
            service.cancel();
        }
        self.pending = None;
        self.source = "";
        self.offline = false;
        self.loading_ms = None;
        self.hold_ms = 0.;
    }
    pub(super) fn cancel_pointer(&mut self) {
        self.crumb_press = None;
    }
    pub(super) fn painted(
        &mut self,
        popup: &crate::pane::nav_popup::Popup,
        diag: &SharedDiagnostics,
    ) {
        let Some(started) = popup.opened_at else {
            return;
        };
        if popup.state == PopupState::Loading && self.loading_ms.is_none() {
            self.loading_ms = Some(started.elapsed().as_secs_f64() * 1000.);
        }
        if !popup.painted && popup.kind == Some(Kind::Suggest) && popup.state != PopupState::Loading
        {
            record(
                diag,
                "nav_suggest",
                &[
                    (
                        "ms",
                        &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.),
                    ),
                    (
                        "rows",
                        &popup.rows.iter().filter(|r| r.enabled).count().to_string(),
                    ),
                    ("source", self.source),
                    ("cancelled_before", &self.cancelled_before.to_string()),
                ],
            );
        }
    }
    pub(super) fn popup_fields(&self) -> [(&'static str, String); 3] {
        [
            ("hold_ms", format!("{:.3}", self.hold_ms)),
            (
                "loading_ms",
                self.loading_ms
                    .map_or_else(|| "0".into(), |ms| format!("{ms:.3}")),
            ),
            ("source", self.source.into()),
        ]
    }
}

fn row(path: PathBuf, label: String, checked: bool) -> Row {
    Row {
        label,
        full_path: path,
        icon: Some(0xe8b7),
        checked,
        enabled: true,
        separator: false,
        history_index: None,
    }
}
impl App {
    fn folder_seed(&self, parent: &Path) -> Option<Arc<oriel_fs::FolderListing>> {
        for id in self.win.panes.ids() {
            let Some(p) = self.win.panes.get(id) else {
                continue;
            };
            if crate::pane::navigation::key(&p.model.root) == crate::pane::navigation::key(parent) {
                if let Some(list) = &p.model.listing {
                    return Some(list.clone());
                }
            }
            for i in 0..p.views.miller.column_count() {
                if let Some(model) = p.views.miller.model_at(&p.model, i) {
                    if crate::pane::navigation::key(&model.root)
                        == crate::pane::navigation::key(parent)
                    {
                        if let Some(list) = &model.listing {
                            return Some(list.clone());
                        }
                    }
                }
            }
        }
        None
    }
    fn start_folder_popup(
        &mut self,
        pane: PaneId,
        parent: PathBuf,
        prefix: String,
        short_input: Option<String>,
        anchor: [f32; 4],
        kind: ListKind,
    ) {
        let started = Instant::now();
        if !self.first_frame {
            return;
        }
        let cancelled = usize::from(self.nav_popup.completion.pending.is_some());
        let child = self.win.panes.get(pane).and_then(|p| {
            let crumbs = crate::pane::breadcrumb::segments(&p.navigation.current);
            crumbs
                .windows(2)
                .find(|pair| {
                    crate::pane::navigation::key(&pair[0].path)
                        == crate::pane::navigation::key(&parent)
                })
                .map(|pair| pair[1].path.clone())
        });
        self.nav_popup.close();
        let popup_kind = if kind == ListKind::Crumb {
            Kind::Crumb
        } else {
            Kind::Suggest
        };
        let generation =
            self.nav_popup
                .popup
                .open(popup_kind, pane, anchor, Vec::new(), PopupState::Loading);
        self.nav_popup.popup.opened_at = Some(started);
        self.nav_popup.completion.cancelled_before = cancelled;
        self.nav_popup.completion.pending = Some(Pending {
            generation,
            pane,
            prefix,
            short_input,
            child,
            kind,
        });
        if self.nav_popup.completion.service.is_none() {
            let (send, wake) = self.nav_popup.sender(self.win.services.window.clone());
            match subfolders::Service::new(move |reply| {
                if send.send(nav_popup::Delivery::Folders(reply)).is_ok() {
                    wake.post();
                }
            }) {
                Ok(service) => self.nav_popup.completion.service = Some(service),
                Err(e) => {
                    error(&self.diag, &format!("navigation listing worker: {e}"));
                    self.nav_popup.close();
                    changed(self, true);
                    return;
                }
            }
        }
        let cached = self
            .nav_popup
            .completion
            .service
            .as_ref()
            .and_then(|s| s.cached(&parent));
        if let Some(rows) = cached {
            self.accept_subfolders(Reply {
                pane,
                generation,
                kind,
                rows,
                status: Status::Ready,
                source: "cache",
                ms: 0.,
                cancelled: false,
            });
        } else {
            let seed = subfolders::offline(&parent)
                .then(|| self.folder_seed(&parent))
                .flatten();
            let result = self.nav_popup.completion.service.as_mut().map(|s| {
                s.request(Request {
                    pane,
                    generation,
                    parent,
                    kind,
                    seed,
                })
            });
            if let Some(Err(e)) = result {
                error(&self.diag, &format!("navigation query: {e}"));
                self.nav_popup.close();
            }
        }
        changed(self, true);
    }
    pub(super) fn accept_subfolders(&mut self, reply: Reply) {
        let stale = self.nav_popup.popup.generation != reply.generation
            || self.nav_popup.popup.pane != Some(reply.pane)
            || self.win.panes.get(reply.pane).is_none();
        record(
            &self.diag,
            "nav_list",
            &[
                ("kind", reply.kind.name()),
                ("source", reply.source),
                ("ms", &format!("{:.3}", reply.ms)),
                ("count", &reply.rows.len().to_string()),
                ("cancelled", &(reply.cancelled || stale).to_string()),
                (
                    "system",
                    &reply.rows.iter().filter(|r| r.system).count().to_string(),
                ),
                ("pane", &reply.pane.0.to_string()),
                ("generation", &reply.generation.to_string()),
            ],
        );
        if stale || reply.cancelled {
            return;
        }
        let Some(pending) = self
            .nav_popup
            .completion
            .pending
            .take()
            .filter(|p| p.generation == reply.generation && p.pane == reply.pane)
        else {
            return;
        };
        let suggestions = pending.kind == ListKind::Suggest;
        let mut rows: Vec<Row> = subfolders::filter(
            &reply.rows,
            &pending.prefix,
            suggestions,
            if suggestions { 10 } else { usize::MAX },
        )
        .into_iter()
        .map(|r| {
            let checked = !suggestions
                && pending.child.as_ref().is_some_and(|p| {
                    crate::pane::navigation::key(p) == crate::pane::navigation::key(&r.full_path)
                });
            row(
                r.full_path.clone(),
                if suggestions {
                    crate::pane::navigation::display(&r.full_path)
                } else {
                    r.name.clone()
                },
                checked,
            )
        })
        .collect();
        self.nav_popup.completion.source = reply.source;
        self.nav_popup.completion.offline = reply.status == Status::Offline;
        if reply.status == Status::Missing {
            if let Some(input) = pending.short_input {
                rows = subfolders::drive_matches(&self.sidebar.suggestion_drives(), &input)
                    .into_iter()
                    .map(|p| row(p.clone(), p.to_string_lossy().into_owned(), false))
                    .collect();
            }
        }
        if reply.status == Status::Offline {
            rows.push(Row {
                label: browse::strings()
                    .t(oriel_core::catalogue::Key::Nav_NotCached)
                    .into(),
                full_path: PathBuf::new(),
                icon: None,
                checked: false,
                enabled: false,
                separator: false,
                history_index: None,
            });
        } else if !suggestions && rows.is_empty() {
            self.nav_popup.close();
            changed(self, true);
            return;
        }
        self.nav_popup.popup.deliver(reply.generation, rows);
        changed(self, true);
    }
    pub(super) fn open_crumb(&mut self, pane: PaneId, parent: PathBuf, anchor: [f32; 4]) {
        self.activate_pane(pane, false);
        if self.win.panes.get(pane).is_none_or(|p| {
            p.location != crate::pane::special::Location::Folder || p.search.active()
        }) {
            return;
        }
        self.with_pane_id(pane, |p, ctx| p.execute(ctx, &Command::FocusContent, true));
        self.nav_popup.completion.finish_edit = true;
        let _ = platform::post(self.hwnd, nav_popup::WM_NAV_POPUP);
        self.start_folder_popup(pane, parent, String::new(), None, anchor, ListKind::Crumb);
    }
    fn suggestion_anchor(&self, pane: PaneId) -> Option<[f32; 4]> {
        let bank = self.ui.bank(self.slot_of(pane));
        self.ui.rects.get(bank.path).map(|r| self.ui.dip_rect(r))
    }
    pub(super) fn recent_suggestions(&mut self, pane: PaneId, text: String) {
        let Some(anchor) = self.suggestion_anchor(pane) else {
            return;
        };
        let paths = subfolders::recents(&self.store.recent_folders());
        self.nav_popup.close();
        self.nav_popup.completion.edit = Some(EditSession {
            pane,
            choice: Choice::new(text),
        });
        let rows = paths
            .into_iter()
            .map(|p| row(p.clone(), crate::pane::navigation::display(&p), false))
            .collect::<Vec<_>>();
        let state = if rows.is_empty() {
            PopupState::Empty
        } else {
            PopupState::Ready
        };
        self.nav_popup
            .popup
            .open(Kind::Suggest, pane, anchor, rows, state);
        self.nav_popup.completion.source = "recent";
        changed(self, true);
    }
    pub(super) fn suggest_changed(&mut self, text: String) {
        let Some(session) = self.nav_popup.completion.edit.as_mut() else {
            return;
        };
        session.choice.typed(text.clone());
        let pane = session.pane;
        if text.is_empty() {
            self.recent_suggestions(pane, text);
            return;
        }
        let Some(anchor) = self.suggestion_anchor(pane) else {
            return;
        };
        let expanded = subfolders::expand(&text, |name| std::env::var(name).ok());
        let (parent, prefix) = subfolders::split_input(&expanded);
        let current = self
            .win
            .panes
            .get(pane)
            .map(|p| p.navigation.current.as_path())
            .unwrap_or(Path::new(""));
        let parent = if parent.is_empty() {
            PathBuf::new()
        } else {
            crate::pane::navigation::address_input(&parent, current)
                .unwrap_or_else(|_| parent.into())
        };
        let short = (expanded.encode_utf16().count() <= 2).then_some(expanded);
        self.start_folder_popup(pane, parent, prefix, short, anchor, ListKind::Suggest);
    }
    pub(super) fn suggestion_commit(&self, fallback: &str) -> String {
        self.nav_popup
            .completion
            .edit
            .as_ref()
            .map_or_else(|| fallback.into(), |s| s.choice.commit())
    }
    pub(super) fn finish_suggestion(&mut self, path: PathBuf) {
        let Some(pane) = self.nav_popup.popup.pane else {
            return;
        };
        self.nav_popup.close();
        self.with_pane_id(pane, |p, ctx| {
            p.submit_path(ctx, &path.to_string_lossy());
            p.execute(ctx, &Command::FocusContent, true);
        });
        self.nav_popup.completion.finish_edit = true;
        let _ = platform::post(self.hwnd, nav_popup::WM_NAV_POPUP);
    }
    pub(super) fn crumb_pointer(&mut self, msg: u32, point: POINT) -> bool {
        if msg == WM_LBUTTONUP {
            if let Some((pane, parent, anchor, _)) = self.nav_popup.completion.crumb_press.take() {
                let s = self.g.dpi().max(96.) / 96.;
                if crate::views::scroll::contains(anchor, point.x as f32 / s, point.y as f32 / s) {
                    self.open_crumb(pane, parent, anchor);
                }
                return true;
            }
        }
        if msg != WM_LBUTTONDOWN {
            return false;
        }
        let pane = self
            .pointer_pane(point)
            .unwrap_or_else(|| self.win.panes.active_id());
        let bank = self.ui.bank(self.slot_of(pane));
        if self.ui.hit_test(point.x, point.y) != Some(bank.path) {
            return false;
        }
        let s = self.g.dpi().max(96.) / 96.;
        let target = self.win.panes.get(pane).and_then(|p| {
            match p.address.hit(point.x as f32 / s, point.y as f32 / s) {
                crate::pane::address::Hit::Chevron(i) => p.address.chevron(i),
                _ => None,
            }
        });
        if let Some((_, parent, anchor)) = target {
            self.press_activates(point);
            self.nav_popup.completion.crumb_press = Some((pane, parent, anchor, Instant::now()));
            return true;
        }
        false
    }
}

/// Native EDIT operations are always outside the App borrow (EN_CHANGE re-enters).
fn replace_text(text: &str) {
    let edit = with_app(|a| {
        a.nav_popup.completion.replacing = true;
        a.edit.as_ref().map(|e| e.hwnd)
    })
    .flatten();
    if let Some(edit) = edit {
        // SAFETY: owned EDIT and owned NUL-terminated text, no App borrow.
        unsafe {
            let _ = SetWindowTextW(edit, &HSTRING::from(text));
        }
        edit::select(edit, -1, -1);
    }
    with_app(|a| a.nav_popup.completion.replacing = false);
}
pub(super) fn changed_edit() {
    let edit = with_app(|a| {
        (!a.nav_popup.completion.replacing && a.nav_popup.completion.edit.is_some())
            .then(|| a.edit.as_ref().map(|e| e.hwnd))
            .flatten()
    })
    .flatten();
    if let Some(edit) = edit {
        let text = edit::text(edit);
        with_app(|a| a.suggest_changed(text));
    }
}
pub(super) fn edit_entered(pane: PaneId, text: String) {
    with_app(|a| {
        if a.first_frame {
            a.recent_suggestions(pane, text);
        }
    });
}
pub(super) fn edit_left() {
    with_app(|a| {
        if a.nav_popup.completion.edit.take().is_some()
            && a.nav_popup.popup.kind == Some(Kind::Suggest)
        {
            let open = a.nav_popup.close();
            changed(a, open);
        }
    });
}
pub(super) fn replacing(value: bool) {
    with_app(|a| a.nav_popup.completion.replacing = value);
}
pub(super) fn keep_edit_focus(point: POINT) -> bool {
    with_app(|a| {
        let s = a.g.dpi().max(96.) / 96.;
        a.nav_popup.popup.kind == Some(Kind::Suggest)
            && crate::views::scroll::contains(
                a.nav_popup.popup.rect,
                point.x as f32 / s,
                point.y as f32 / s,
            )
    })
    .unwrap_or(false)
}
pub(super) fn key(hwnd: HWND, chord: KeyChord) -> bool {
    let handled = with_app(|a| {
        if a.nav_popup.popup.kind != Some(Kind::Suggest) {
            return a.nav_popup_key(chord.vk);
        }
        if chord.ctrl || chord.alt {
            return false;
        }
        match chord.vk {
            38 | 40 | 36 | 35 => {
                a.nav_popup.popup.move_hot(match chord.vk {
                    38 => Move::Up,
                    40 => Move::Down,
                    36 => Move::Home,
                    _ => Move::End,
                });
                if let Some(path) = a
                    .nav_popup
                    .popup
                    .hot
                    .and_then(|i| a.nav_popup.popup.rows.get(i))
                    .map(|r| r.full_path.clone())
                {
                    if let Some(session) = &mut a.nav_popup.completion.edit {
                        session.choice.selected = Some(path.clone());
                    }
                    a.nav_popup.completion.replacement =
                        Some(crate::pane::navigation::display(&path));
                }
            }
            13 => {
                if let Some(session) = &a.nav_popup.completion.edit {
                    let pane = session.pane;
                    let text = session.choice.commit();
                    a.nav_popup.close();
                    a.with_pane_id(pane, |p, ctx| {
                        p.submit_path(ctx, &text);
                        p.execute(ctx, &Command::FocusContent, true);
                    });
                    a.nav_popup.completion.finish_edit = true;
                }
            }
            27 => {
                a.nav_popup.close();
                if let Some(session) = &mut a.nav_popup.completion.edit {
                    session.choice.selected = None;
                    a.nav_popup.completion.replacement = Some(session.choice.last_typed.clone());
                }
            }
            9 => {
                let path = a
                    .nav_popup
                    .popup
                    .hot
                    .or_else(|| a.nav_popup.popup.rows.iter().position(|r| r.enabled))
                    .and_then(|i| a.nav_popup.popup.rows.get(i))
                    .map(|r| r.full_path.clone());
                a.nav_popup.close();
                if let Some(path) = path {
                    if let Some(session) = &mut a.nav_popup.completion.edit {
                        session.choice.accept_tab(path);
                        a.nav_popup.completion.replacement =
                            Some(session.choice.last_typed.clone());
                    }
                }
            }
            _ => return false,
        }
        changed(a, true);
        true
    })
    .unwrap_or(false);
    if handled {
        flush_native(hwnd);
    }
    handled
}
pub(super) fn flush_native(_hwnd: HWND) {
    if let Some(text) = with_app(|a| a.nav_popup.completion.replacement.take()).flatten() {
        replace_text(&text);
    }
    if with_app(|a| std::mem::take(&mut a.nav_popup.completion.finish_edit)).unwrap_or(false) {
        sync_focus(false);
    }
    #[cfg(not(feature = "release"))]
    if let Some(text) = with_app(|a| a.nav_popup.completion.hook.take()).flatten() {
        execute(Command::FocusPath);
        replace_text(&text);
        with_app(|a| a.suggest_changed(text));
    }
}
#[cfg(not(feature = "release"))]
pub(super) fn test_hook(a: &mut App, step: &str) -> bool {
    if let Some(text) = step.strip_prefix("addr:suggest:") {
        a.nav_popup.completion.hook = Some(text.into());
        let _ = platform::post(a.hwnd, nav_popup::WM_NAV_POPUP);
        return true;
    }
    if let Some(index) = step
        .strip_prefix("crumb:menu:")
        .and_then(|s| s.parse::<usize>().ok())
    {
        let pane = a.win.panes.active_id();
        if let Some((path, anchor)) = a
            .win
            .panes
            .get(pane)
            .and_then(|p| p.address.segment_menu(index))
        {
            a.open_crumb(pane, path, anchor);
        }
        return true;
    }
    false
}
