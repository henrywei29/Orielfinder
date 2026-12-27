//! M9.12: one D2D navigation popup per window. WM_APP+94 is a wake only;
//! owned inbox carries rows / address-command outcomes. Timers 50 hold, 51 tip.
use super::*;
use crate::pane::nav_popup::{Kind, Move, Popup, Row, State as PopupState, PAD, ROW_HEIGHT};
use crate::theme;
use crate::workspace::PaneId;
use oriel_core::catalogue::Key;
use oriel_render::{TextLayout, TextStyle};
use std::{path::Path, time::Instant};

pub(crate) const WM_NAV_POPUP: u32 = WM_APP + 94;
pub(crate) const TIMER_HOLD: usize = 50;
pub(crate) const TIMER_TOOLTIP: usize = 51;
const HOLD_MS: u32 = 400;

pub(super) enum Delivery {
    Folders(crate::pane::subfolders::Reply),
    Address(super::address_commands::Result),
}
const FOLDER_ICON: f32 = 16.;
struct Inbox {
    send: mpsc::Sender<Delivery>,
    recv: mpsc::Receiver<Delivery>,
    wake: crate::pane::shell::Poster,
}
struct Hold {
    pane: PaneId,
    kind: Kind,
    anchor: [f32; 4],
    started: Instant,
    opened: bool,
}
struct Texts {
    revision: u64,
    labels: Vec<Option<TextLayout>>,
    check: TextLayout,
    icons: Vec<(u16, TextLayout)>,
    status: TextLayout,
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct AccessibilityKey {
    generation: u64,
    revision: u64,
    hot: Option<usize>,
    rect: [u32; 4],
    scroll: u32,
}
#[derive(Default)]
pub(crate) struct State {
    uia_key: Option<AccessibilityKey>,
    pub popup: Popup,
    pub(super) completion: super::nav_completion::State,
    inbox: Option<Inbox>,
    hold: Option<Hold>,
    right_started: Option<(PaneId, Kind, Instant)>,
    pressed: Option<usize>,
    texts: Option<Texts>,
    tip: Option<TextLayout>,
    tip_row: Option<usize>,
    tip_visible: bool,
    pub(super) command_serial: u64,
}
impl State {
    pub(super) fn sender(
        &mut self,
        window: Arc<AtomicIsize>,
    ) -> (mpsc::Sender<Delivery>, crate::pane::shell::Poster) {
        let inbox = self.inbox.get_or_insert_with(|| {
            let (send, recv) = mpsc::channel();
            Inbox {
                send,
                recv,
                wake: crate::pane::shell::Poster::new(window, WM_NAV_POPUP),
            }
        });
        (inbox.send.clone(), inbox.wake.clone())
    }
    pub(crate) fn close(&mut self) -> bool {
        if self.popup.is_open() {
            uia::chrome::invalidate_surface(uia::chrome::Surface::NavPopup);
            uia::chrome::invalidate_surface(uia::chrome::Surface::AddressBar);
        }
        self.completion.close_popup();
        self.hold = None;
        self.texts = None;
        self.tip = None;
        self.tip_row = None;
        self.tip_visible = false;
        self.pressed = None;
        self.popup.close()
    }
    pub(super) fn invalidate_text(&mut self) {
        self.texts = None;
        self.tip = None;
    }
    pub(super) fn prepare(
        &mut self,
        engine: &TextEngine,
        client: [f32; 2],
    ) -> windows::core::Result<()> {
        if !self.popup.is_open() {
            return Ok(());
        }
        self.popup.layout(client);
        if uia::active() {
            let key = AccessibilityKey {
                generation: self.popup.generation,
                revision: self.popup.revision,
                hot: self.popup.hot,
                rect: self.popup.rect.map(f32::to_bits),
                scroll: self.popup.scroll.to_bits(),
            };
            if self.uia_key != Some(key) {
                self.uia_key = Some(key);
                uia::chrome::invalidate_surface(uia::chrome::Surface::NavPopup);
                uia::chrome::invalidate_surface(uia::chrome::Surface::AddressBar);
            }
        }
        if self
            .texts
            .as_ref()
            .is_none_or(|t| t.revision != self.popup.revision)
        {
            let width = (self.popup.rect[2] - self.popup.rect[0] - 44.).max(1.);
            let layout = |s: &str, style| {
                engine.layout(
                    &s.encode_utf16().collect::<Vec<_>>(),
                    width,
                    ROW_HEIGHT,
                    style,
                    false,
                )
            };
            let labels = (0..self.popup.rows.len()).map(|_| None).collect();
            let key = if self.popup.state == PopupState::Loading {
                Key::Text_Loading
            } else if self.completion.offline {
                Key::Nav_NotCached
            } else {
                Key::Nav_PopupEmpty
            };
            let mut icons = Vec::new();
            for code in self.popup.rows.iter().filter_map(|r| r.icon) {
                if !icons.iter().any(|(c, _)| *c == code) {
                    icons.push((
                        code,
                        engine.layout(&[code], 24., ROW_HEIGHT, TextStyle::Icon, false)?,
                    ));
                }
            }
            self.texts = Some(Texts {
                revision: self.popup.revision,
                labels,
                check: engine.layout(&[0xe73e], 24., ROW_HEIGHT, TextStyle::Icon, false)?,
                icons,
                status: layout(browse::strings().t(key), TextStyle::Secondary)?,
            });
        }
        if let Some(texts) = &mut self.texts {
            let width = (self.popup.rect[2] - self.popup.rect[0] - 44.).max(1.);
            for (i, row, _) in self.popup.visible_rows() {
                if !row.separator && texts.labels[i].is_none() {
                    texts.labels[i] = Some(engine.layout(
                        &row.label.encode_utf16().collect::<Vec<_>>(),
                        width,
                        ROW_HEIGHT,
                        if row.checked {
                            TextStyle::Header
                        } else {
                            TextStyle::Name
                        },
                        false,
                    )?);
                }
            }
        }
        if self.tip_visible && self.tip.is_none() {
            if let Some(row) = self.tip_row.and_then(|i| self.popup.rows.get(i)) {
                self.tip = Some(
                    engine.layout_wrapped(
                        &row.full_path
                            .to_string_lossy()
                            .encode_utf16()
                            .collect::<Vec<_>>(),
                        (client[0] - 24.).clamp(1., 640.),
                        160.,
                        12.,
                        6,
                        false,
                    )?,
                );
            }
        }
        Ok(())
    }
    pub(super) fn draw(&self, frame: &Frame<'_>, client: [f32; 2]) {
        if !self.popup.is_open() {
            return;
        }
        let Some(texts) = &self.texts else { return };
        let p = &self.popup;
        let palette = theme::palette();
        frame.clip([0., 0., client[0], client[1]]);
        frame.rounded_fill(p.rect, theme::metrics::POPUP_RADIUS, palette.content.rgb);
        frame.rounded_outline(
            p.rect,
            theme::metrics::POPUP_RADIUS,
            1.,
            palette.border_subtle,
        );
        frame.clip([
            p.rect[0] + PAD,
            p.rect[1] + PAD,
            p.rect[2] - PAD,
            p.rect[3] - PAD,
        ]);
        if p.state != PopupState::Ready {
            frame.text_layout(
                &texts.status,
                [
                    p.rect[0] + 12.,
                    p.rect[1] + PAD,
                    p.rect[2] - PAD,
                    p.rect[3] - PAD,
                ],
                palette.text_secondary.rgb,
                1.,
            );
        } else {
            for (i, row, r) in p.visible_rows() {
                if row.separator {
                    frame.line(
                        [r[0] + 4., (r[1] + r[3]) / 2.],
                        [r[2] - 4., (r[1] + r[3]) / 2.],
                        palette.border_subtle,
                    );
                    continue;
                }
                if p.hot == Some(i) && row.enabled {
                    frame.rounded_fill(r, theme::metrics::ROW_RADIUS, palette.bg_hover.rgb);
                }
                let color = if row.enabled || row.checked {
                    palette.text_primary.rgb
                } else {
                    palette.text_disabled.rgb
                };
                let icon_rect = [r[0] + 4., r[1], r[0] + 28., r[3]];
                let square = folder_icons::centered(icon_rect, FOLDER_ICON);
                let has_chosen_icon = row.shows_folder()
                    && folder_icons::draw(frame, &row.full_path, square, color, 1.).is_some();
                let icon = if has_chosen_icon {
                    None
                } else if row.checked {
                    Some(&texts.check)
                } else {
                    row.icon.and_then(|code| {
                        texts
                            .icons
                            .iter()
                            .find(|(c, _)| *c == code)
                            .map(|(_, layout)| layout)
                    })
                };
                if let Some(icon) = icon {
                    frame.text_layout(icon, icon_rect, color, 1.);
                }
                if let Some(label) = texts.labels.get(i).and_then(Option::as_ref) {
                    frame.text_layout(label, [r[0] + 30., r[1], r[2] - 6., r[3]], color, 1.);
                }
            }
        }
        frame.unclip();
        let content = p.content_height();
        let visible = (p.rect[3] - p.rect[1] - 2. * PAD).max(0.);
        if content > visible && visible > 0. {
            let h = (visible * visible / content).max(12.).min(visible);
            let y = p.rect[1] + PAD + (visible - h) * p.scroll / (content - visible);
            frame.rounded_fill(
                [p.rect[2] - 4., y, p.rect[2] - 2., y + h],
                1.,
                palette.text_tertiary.rgb,
            );
        }
        if let Some((tip, anchor)) = self
            .tip
            .as_ref()
            .zip(self.tip_row.and_then(|i| p.row_rect(i)))
        {
            tooltip::draw(frame, tip, anchor, client, false);
        }
        frame.unclip();
    }
    pub(super) fn painted(&mut self, diag: &SharedDiagnostics) {
        self.completion.painted(&self.popup, diag);
        if self.popup.is_open()
            && self.popup.state != PopupState::Loading
            && !self.popup.painted
            && self.texts.is_some()
        {
            if let (Some(started), Some(kind)) = (self.popup.opened_at, self.popup.kind) {
                let name = match kind {
                    Kind::Crumb => "crumb".into(),
                    Kind::Suggest => "suggest".into(),
                    _ => format!("{kind:?}"),
                };
                let ms = format!("{:.3}", started.elapsed().as_secs_f64() * 1000.);
                let extra = self.completion.popup_fields();
                let mut fields = vec![
                    ("kind", name.as_str()),
                    ("ms", ms.as_str()),
                    ("rows_ms", ms.as_str()),
                ];
                fields.extend(extra.iter().map(|(key, value)| (*key, value.as_str())));
                record(diag, "nav_popup", &fields);
                self.popup.painted = true;
            }
        }
    }
}

fn label(path: &Path) -> String {
    if let Some(location) = oriel_core::location::parse_argument(&path.to_string_lossy()) {
        return browse::strings()
            .view_name(match location {
                oriel_core::location::SpecialLocation::Home => {
                    oriel_core::view_mode::ViewMode::Home
                }
                oriel_core::location::SpecialLocation::RecycleBin => {
                    oriel_core::view_mode::ViewMode::RecycleBin
                }
            })
            .into();
    }
    crate::pane::breadcrumb::segments(path)
        .last()
        .map(|s| s.label.clone())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}
impl App {
    pub(super) fn select_nav_popup_element(&mut self, index: usize) {
        if index > 0 && index <= self.nav_popup.popup.rows.len() {
            self.nav_popup.popup.hot = Some(index - 1);
            uia::chrome::invalidate_surface(uia::chrome::Surface::NavPopup);
            changed(self, true);
        }
    }
    pub(super) fn nav_popup_elements(&self) -> Vec<uia::chrome::ElementInfo> {
        use uia::chrome::{ElementInfo, Surface};
        use windows::Win32::UI::Accessibility::*;
        let p = &self.nav_popup.popup;
        if !p.is_open() {
            return Vec::new();
        }
        let mut root = ElementInfo::new(
            Surface::NavPopup,
            0,
            0,
            UIA_ListControlTypeId,
            self.win.active().model.strings.t(Key::Uia_Address),
            p.rect,
        )
        .scoped(PaneId::WINDOW, p.generation);
        root.selection = true;
        let mut out = vec![root];
        let mut y = p.rect[1] + PAD - p.scroll;
        for (i, row) in p.rows.iter().enumerate() {
            let top = y;
            y += row.height();
            if row.separator || y <= p.rect[1] || top >= p.rect[3] {
                continue;
            }
            let mut e = ElementInfo::new(
                Surface::NavPopup,
                i as u32 + 1,
                0,
                UIA_ListItemControlTypeId,
                row.label.clone(),
                [
                    p.rect[0] + PAD,
                    top.max(p.rect[1]),
                    p.rect[2] - PAD,
                    y.min(p.rect[3]),
                ],
            )
            .parent(Surface::NavPopup, 0, 0)
            .scoped(PaneId::WINDOW, p.generation);
            e.help = row.full_path.display().to_string();
            e.enabled = row.enabled;
            e.focusable = row.enabled;
            e.selected = Some(p.hot == Some(i));
            e.focused = p.hot == Some(i);
            e.invoke = row.enabled;
            out.push(e);
        }
        out
    }
    pub(super) fn activate_nav_popup_element(&mut self, index: usize) {
        if let Some(i) = index.checked_sub(1) {
            self.pick_nav_row(i);
        }
    }
    fn history_button(&self, point: POINT) -> Option<(PaneId, Kind, [f32; 4])> {
        let id = self
            .pointer_pane(point)
            .unwrap_or_else(|| self.win.panes.active_id());
        let bank = self.ui.bank(self.slot_of(id));
        for (button, kind) in [
            (bank.back, Kind::HistoryBack),
            (bank.forward, Kind::HistoryForward),
        ] {
            if self.ui.hit_test(point.x, point.y) == Some(button) {
                let r = self.ui.rects.get(button)?;
                return Some((id, kind, self.ui.dip_rect(r)));
            }
        }
        None
    }
    pub(super) fn open_history(
        &mut self,
        pane: PaneId,
        kind: Kind,
        anchor: [f32; 4],
        started: Instant,
    ) {
        let Some(state) = self.win.panes.get(pane) else {
            return;
        };
        let n = &state.navigation;
        let indices: Vec<_> = match kind {
            Kind::HistoryBack if state.location == crate::pane::special::Location::Home => {
                (0..=n.index()).rev().take(15).collect()
            }
            Kind::HistoryBack => (0..n.index()).rev().take(15).collect(),
            Kind::HistoryForward => (n.index() + 1..n.entries().len()).take(15).collect(),
            _ => return,
        };
        if indices.is_empty() {
            return;
        }
        let current_label = state
            .location
            .mode()
            .map(|mode| browse::strings().view_name(mode).to_owned())
            .or_else(|| {
                state
                    .search
                    .active()
                    .then(|| state.search.scope.search_title(browse::strings()))
            })
            .unwrap_or_else(|| label(&n.current));
        let current_path = state
            .location
            .address()
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| n.current.clone());
        let mut rows = vec![Row::current(current_label, current_path), Row::separator()];
        rows.extend(indices.into_iter().filter_map(|i| {
            n.entries()
                .get(i)
                .map(|e| Row::history(label(&e.path), e.path.clone(), i))
        }));
        self.activate_pane(pane, false);
        self.each_pane(|p, ctx| {
            p.s.menu.close();
            p.hide_tooltip(ctx);
        });
        let hold = self.nav_popup.hold.take();
        self.nav_popup.close();
        self.nav_popup.hold = hold;
        self.nav_popup
            .popup
            .open(kind, pane, anchor, rows, PopupState::Ready);
        self.nav_popup.popup.opened_at = Some(started);
        changed(self, true);
    }
    fn pick_nav_row(&mut self, index: usize) {
        if self.nav_popup.popup.kind == Some(Kind::Suggest) {
            if let Some(path) = self
                .nav_popup
                .popup
                .rows
                .get(index)
                .filter(|r| r.enabled)
                .map(|r| r.full_path.clone())
            {
                self.finish_suggestion(path);
            }
            return;
        }
        let target = self
            .nav_popup
            .popup
            .rows
            .get(index)
            .filter(|r| r.enabled)
            .and_then(|r| {
                self.nav_popup
                    .popup
                    .pane
                    .map(|pane| (r.history_index, r.full_path.clone(), pane))
            });
        if let Some((target, path, pane)) = target {
            self.nav_popup.close();
            self.with_pane_id(pane, |p, ctx| {
                if let Some(target) = target {
                    p.history_jump(ctx, target);
                } else {
                    p.request_folder(ctx, path, None);
                }
            });
            changed(self, true);
        }
    }
    pub(super) fn nav_popup_key(&mut self, key: u16) -> bool {
        if !self.nav_popup.popup.is_open() {
            return false;
        }
        uia::chrome::invalidate_surface(uia::chrome::Surface::NavPopup);
        match key {
            38 => self.nav_popup.popup.move_hot(Move::Up),
            40 => self.nav_popup.popup.move_hot(Move::Down),
            36 => self.nav_popup.popup.move_hot(Move::Home),
            35 => self.nav_popup.popup.move_hot(Move::End),
            13 => {
                if let Some(i) = self.nav_popup.popup.hot {
                    self.pick_nav_row(i);
                }
            }
            27 | 9 => {
                self.nav_popup.close();
            }
            _ => {
                self.nav_popup.close();
            }
        }
        changed(self, true);
        true
    }
}

pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    // Address EDIT id 101; EN_CHANGE = 0x0300 (no new native control id).
    if msg == WM_COMMAND && wp.0 & 0xffff == 101 && (wp.0 >> 16) & 0xffff == 0x0300 {
        nav_completion::changed_edit();
        return Some(LRESULT(0));
    }
    if msg == WM_RBUTTONDOWN {
        with_app(|a| {
            a.nav_popup.right_started = a
                .history_button(screen_point(lp))
                .map(|(pane, kind, _)| (pane, kind, Instant::now()));
        });
    }
    if msg == WM_NAV_POPUP {
        let delivered = with_app(|a| {
            let Some(inbox) = &a.nav_popup.inbox else {
                return;
            };
            inbox.wake.clear();
            let messages: Vec<_> = inbox.recv.try_iter().collect();
            for delivery in messages {
                match delivery {
                    Delivery::Folders(reply) => a.accept_subfolders(reply),
                    Delivery::Address(result) => a.address_command_result(result),
                }
            }
        })
        .is_some();
        if !delivered {
            let _ = platform::post(hwnd, WM_NAV_POPUP);
        }
        nav_completion::flush_native(hwnd);
        return Some(LRESULT(0));
    }
    if msg == WM_TIMER && wp.0 == TIMER_HOLD {
        platform::kill_timer(hwnd, TIMER_HOLD);
        with_app(|a| {
            let target = a
                .nav_popup
                .hold
                .as_ref()
                .map(|h| (h.pane, h.kind, h.anchor, h.started));
            if let Some((pane, kind, anchor, started)) = target {
                let hold_ms = started.elapsed().as_secs_f64() * 1000.;
                a.open_history(pane, kind, anchor, Instant::now());
                a.nav_popup.completion.hold_ms = hold_ms;
                if let Some(hold) = &mut a.nav_popup.hold {
                    hold.opened = a.nav_popup.popup.is_open();
                }
            }
        });
        return Some(LRESULT(0));
    }
    if msg == WM_TIMER
        && wp.0 == TIMER_TOOLTIP
        && with_app(|a| a.nav_popup.popup.is_open()).unwrap_or(false)
    {
        platform::kill_timer(hwnd, TIMER_TOOLTIP);
        with_app(|a| {
            a.nav_popup.tip_visible = true;
            changed(a, true);
        });
        return Some(LRESULT(0));
    }
    let to_address_edit = msg == WM_KILLFOCUS
        && with_app(|a| {
            a.nav_popup.popup.kind == Some(Kind::Suggest)
                && a.edit.as_ref().is_some_and(|e| e.hwnd.0 as usize == wp.0)
        })
        .unwrap_or(false);
    if (matches!(msg, WM_KILLFOCUS | WM_SIZE | WM_DPICHANGED) && !to_address_edit)
        || (msg == WM_ACTIVATE && wp.0 & 0xffff == WA_INACTIVE as usize)
    {
        with_app(|a| {
            a.nav_popup.hold = None;
            let open = a.nav_popup.close();
            changed(a, open);
            platform::kill_timer(hwnd, TIMER_HOLD);
            platform::kill_timer(hwnd, TIMER_TOOLTIP);
        });
    }
    if msg == WM_CAPTURECHANGED {
        with_app(|a| {
            a.nav_popup.completion.cancel_pointer();
            a.nav_popup.hold = None;
            platform::kill_timer(hwnd, TIMER_HOLD);
        });
    }
    if msg == WM_MOUSEMOVE {
        let point = screen_point(lp);
        let handled = with_app(|a| {
            if a.nav_popup.popup.is_open() {
                let s = a.g.dpi().max(96.) / 96.;
                let hot = a
                    .nav_popup
                    .popup
                    .hit([point.x as f32 / s, point.y as f32 / s]);
                if a.nav_popup.tip_row != hot {
                    a.nav_popup.popup.hot = hot.filter(|&i| a.nav_popup.popup.rows[i].enabled);
                    a.nav_popup.tip_row = hot;
                    a.nav_popup.tip = None;
                    a.nav_popup.tip_visible = false;
                    platform::kill_timer(hwnd, TIMER_TOOLTIP);
                    if hot.is_some() {
                        platform::set_timer(hwnd, TIMER_TOOLTIP, 500);
                    }
                    changed(a, true);
                }
                true
            } else {
                if a.nav_popup.hold.as_ref().is_some_and(|h| {
                    a.history_button(point)
                        .is_none_or(|(id, kind, _)| id != h.pane || kind != h.kind)
                }) {
                    a.nav_popup.hold = None;
                    a.ui.input.cancel_press();
                    platform::kill_timer(hwnd, TIMER_HOLD);
                }
                false
            }
        })
        .unwrap_or(false);
        if handled {
            return Some(LRESULT(0));
        }
    }
    if matches!(msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL)
        && with_app(|a| a.nav_popup.popup.is_open()).unwrap_or(false)
    {
        with_app(|a| {
            a.nav_popup
                .popup
                .scroll_by(-((wp.0 >> 16) as u16 as i16) as f32 / 120. * 3. * ROW_HEIGHT);
            a.nav_popup.tip = None;
            changed(a, true);
        });
        return Some(LRESULT(0));
    }
    if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP) {
        let point = screen_point(lp);
        let used = with_app(|a| {
            if msg == WM_LBUTTONUP {
                if let Some(hold) = a.nav_popup.hold.take() {
                    platform::kill_timer(hwnd, TIMER_HOLD);
                    a.ui.input.cancel_press();
                    if !hold.opened
                        && a.history_button(point)
                            .is_some_and(|(id, kind, _)| id == hold.pane && kind == hold.kind)
                    {
                        a.with_pane_id(hold.pane, |p, ctx| {
                            p.history_step(
                                ctx,
                                if hold.kind == Kind::HistoryBack {
                                    crate::pane::navigation::NavigationKind::Back
                                } else {
                                    crate::pane::navigation::NavigationKind::Forward
                                },
                            )
                        });
                    }
                    changed(a, true);
                    return true;
                }
            }
            if a.nav_popup.popup.is_open() {
                let s = a.g.dpi().max(96.) / 96.;
                let hit = a
                    .nav_popup
                    .popup
                    .hit([point.x as f32 / s, point.y as f32 / s]);
                if msg == WM_LBUTTONDOWN {
                    a.nav_popup.pressed = hit;
                    if !crate::views::scroll::contains(
                        a.nav_popup.popup.rect,
                        point.x as f32 / s,
                        point.y as f32 / s,
                    ) {
                        a.nav_popup.close();
                    }
                } else if msg == WM_LBUTTONUP {
                    if let Some(i) = a.nav_popup.pressed.take().filter(|i| Some(*i) == hit) {
                        a.pick_nav_row(i);
                    }
                } else {
                    a.nav_popup.close();
                }
                changed(a, true);
                return true;
            }
            if a.crumb_pointer(msg, point) {
                return true;
            }
            if let Some((pane, kind, anchor)) = a.history_button(point) {
                a.press_activates(point);
                if msg == WM_RBUTTONUP {
                    let started = a
                        .nav_popup
                        .right_started
                        .take()
                        .filter(|(id, k, _)| *id == pane && *k == kind)
                        .map_or_else(Instant::now, |(_, _, t)| t);
                    a.open_history(pane, kind, anchor, started);
                    return true;
                }
                if msg == WM_LBUTTONDOWN {
                    let bank = a.ui.bank(a.slot_of(pane));
                    let id = if kind == Kind::HistoryBack {
                        bank.back
                    } else {
                        bank.forward
                    };
                    a.ui.input.press(&a.ui.tree, Some(id));
                    a.ui.input.focus(&a.ui.tree, Some(bank.content), false);
                    a.nav_popup.hold = Some(Hold {
                        pane,
                        kind,
                        anchor,
                        started: Instant::now(),
                        opened: false,
                    });
                    platform::set_timer(hwnd, TIMER_HOLD, HOLD_MS);
                    changed(a, true);
                    return true;
                }
            }
            false
        })
        .unwrap_or(false);
        if used {
            // SAFETY: capture changes outside the App borrow; only this HWND's capture is released.
            unsafe {
                if msg == WM_LBUTTONDOWN {
                    let _ = SetCapture(hwnd);
                } else if msg == WM_LBUTTONUP && GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            }
            return Some(LRESULT(0));
        }
    }
    None
}

#[cfg(not(feature = "release"))]
pub(super) fn test_hook(a: &mut App, step: &str) -> bool {
    if nav_completion::test_hook(a, step) {
        return true;
    }
    if let Some(input) = step.strip_prefix("addr:submit:") {
        a.with_pane(|p, ctx| p.submit_path(ctx, input));
        return true;
    }
    let Some(step) = step.strip_prefix("nav:") else {
        return false;
    };
    if step == "address-state" {
        let pane = a.win.active();
        let (compact, segments, pieces) = pane.address.test_layout_state();
        record(
            &a.diag,
            "nav_address_state",
            &[
                ("compact", &compact.to_string()),
                ("segments", &segments.to_string()),
                ("pieces", &pieces.to_string()),
                ("pane", &pane.id.0.to_string()),
            ],
        );
    } else if step == "popup-state" {
        use oriel_core::json::json;
        let p = &a.nav_popup.popup;
        let rows: Vec<_> = p.rows.iter().map(|r| json!({"label":r.label,"path":r.full_path.to_string_lossy(),"enabled":r.enabled,"checked":r.checked,"separator":r.separator,"index":r.history_index})).collect();
        let data = json!({"open":p.is_open(),"kind":p.kind.map(|k|format!("{k:?}")),"rows":rows,"current":p.pane.and_then(|id|a.win.panes.get(id)).map(|s|s.navigation.index()),"hot":p.hot,"state":format!("{:?}",p.state),"pane":p.pane.map(|id|id.0)});
        record(&a.diag, "nav_popup_state", &[("data", &data.to_string())]);
    } else if let Some(direction) = step.strip_prefix("history:") {
        let kind = match direction {
            "back" => Kind::HistoryBack,
            "fwd" => Kind::HistoryForward,
            _ => return true,
        };
        let pane = a.win.panes.active_id();
        let bank = a.ui.bank(a.slot_of(pane));
        let button = if kind == Kind::HistoryBack {
            bank.back
        } else {
            bank.forward
        };
        if let Some(anchor) = a.ui.rects.get(button).map(|r| a.ui.dip_rect(r)) {
            a.open_history(pane, kind, anchor, Instant::now());
        }
    } else if let Some(i) = step
        .strip_prefix("popup-pick:")
        .and_then(|v| v.parse().ok())
    {
        a.pick_nav_row(i);
    } else if step == "popup-close" {
        a.nav_popup.close();
        changed(a, true);
    } else if step == "copy-path" {
        a.with_pane(|p, ctx| p.copy_path_command(ctx, true));
    } else if let Some(path) = step.strip_prefix("go:") {
        let path = std::path::PathBuf::from(path);
        // Lexical guard only: no filesystem probes on the UI thread.
        if oriel_core::test_root::is_run_path(&path) {
            a.with_pane(|p, ctx| p.request_folder(ctx, path, None));
        }
    }
    true
}
