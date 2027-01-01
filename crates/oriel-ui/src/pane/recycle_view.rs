//! Pane side of the Recycle Bin view (04 § 回收站视图, M3.7): the lazily started
//! `RecycleService`, its results, keys / pointer / context menu routing, the
//! permanent-delete / empty confirmations (shown by the window layer outside the
//! App borrow), "open original location", properties and the status bar.
//! Restore / delete / empty are never logged and never pushed to undo (spec).
use super::{
    menu::BinAction,
    recycle_page::{Column, Hit},
    shell::Poster,
    special::Location,
    status, Pane, PaneContext,
};
use crate::command::Command;
use crate::{
    command::KeyChord,
    window::{platform, record},
};
use oriel_shell::recycle::BinFactory;
use oriel_shell::{BinBackend, BinError, BinEvent, BinItemId, RecycleService};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{mpsc, Arc},
    time::Duration,
};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::WM_APP};

mod empty;
pub(crate) use empty::{emptying, EmptyCheck, Emptying};
#[cfg(test)]
mod tests;

/// Service wake (coalesced, payload-free).
pub(crate) const WM_RECYCLE: u32 = WM_APP + 28;
/// Pane → window: show the pending confirmation (WPARAM = its serial).
pub(crate) const WM_RECYCLE_CONFIRM: u32 = WM_APP + 29;
/// Marquee auto-scroll while the pointer is outside the list.
pub(crate) const TIMER_BIN_SCROLL: usize = 18;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ConfirmKind {
    /// The selection captured when Delete was pressed.
    Delete(Vec<BinItemId>),
    Empty,
}
#[derive(Clone, Debug)]
pub(crate) struct Confirm {
    pub serial: u64,
    pub kind: ConfirmKind,
    /// Title, main instruction, content, primary button, cancel button.
    pub texts: [String; 5],
}

pub(crate) struct Bin {
    worker: Option<Arc<empty::Worker>>,
    confirm_epoch: u64,
    poster: Poster,
    /// Backend factory for the first start (tests inject a fake); None = native.
    pub(crate) factory: Option<BinFactory>,
    pub(crate) confirm: Option<Confirm>,
    serial: u64,
    /// A dialog is on screen (window layer); repeated Delete presses are ignored.
    pub(crate) dialog_open: bool,
    /// Transient result message for the status bar; cleared by the next action.
    pub(crate) message: Option<String>,
    /// `message` reports full success (neutral colour) rather than a failure.
    pub(crate) notice: bool,
    /// `SHQueryRecycleBin` totals for the sidebar milestone.
    pub(crate) totals: Option<oriel_shell::BinTotals>,
    /// Names of the ids of in-flight restore / delete requests (failure messages).
    names: HashMap<BinItemId, String>,
    open_tx: mpsc::Sender<(u64, PathBuf, bool)>,
    open_rx: mpsc::Receiver<(u64, PathBuf, bool)>,
    open_serial: u64,
    open_new_tab: bool,
}
impl Bin {
    pub(crate) fn new(wake: crate::workspace::Wake) -> Self {
        let (open_tx, open_rx) = mpsc::channel();
        Self {
            worker: None,
            confirm_epoch: 0,
            poster: Poster::for_pane(wake, WM_RECYCLE),
            factory: None,
            confirm: None,
            serial: 0,
            dialog_open: false,
            message: None,
            notice: false,
            totals: None,
            names: HashMap::new(),
            open_tx,
            open_rx,
            open_serial: 0,
            open_new_tab: false,
        }
    }
    /// The window layer's answer: OK for the current serial while still in the bin
    /// yields the captured request; Cancel, a stale serial or having left the bin
    /// yields nothing (and forgets the request's names).
    pub(crate) fn resolve_confirm(
        &mut self,
        serial: u64,
        in_bin: bool,
        ok: bool,
    ) -> Option<ConfirmKind> {
        self.dialog_open = false;
        let confirm = self.confirm.take()?;
        if confirm.serial == serial && in_bin && ok {
            return Some(confirm.kind);
        }
        if let ConfirmKind::Delete(ids) = &confirm.kind {
            for id in ids {
                self.names.remove(id);
            }
        }
        None
    }
    fn after_empty(
        &mut self,
        page: &mut super::recycle_page::RecyclePage,
        success: bool,
        reload: bool,
    ) {
        if success {
            page.cancel_drag();
            page.set_items(Vec::new(), Vec::new());
        }
        if reload {
            // A new generation discards listings queued before the Shell returned.
            // Always re-read, even on success, to pick up concurrent arrivals.
            self.service().enumerate();
        }
    }
    pub(crate) fn shutdown(&mut self) {
        if let Some(worker) = self.worker.take().and_then(Arc::into_inner) {
            worker.service.shutdown(Duration::from_millis(50));
        }
    }
}

/// Bin keys with the list focused (04 key table).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BinKey {
    /// Enter: properties of the single selected item.
    Properties,
    /// Delete / Shift+Delete: permanent delete (confirmed).
    Delete,
    Restore,
    SelectAll,
    /// Ctrl+C / X / V, Left / Right, the menu keys: nothing.
    Swallow,
    /// Esc: clear the filter only.
    ClearFilter,
    Space,
    /// Up / Down / Home / End / PgUp / PgDn.
    Move,
}
/// None = not a bin key (Ctrl+1–4, Ctrl+L, F5, F6, Tab, Alt… reach the routing).
pub(crate) fn key_action(chord: KeyChord) -> Option<BinKey> {
    let plain = !chord.ctrl && !chord.alt;
    #[cfg(test)]
    let ctrl_only = chord.ctrl && !chord.alt && !chord.shift;
    Some(match chord.vk {
        0x0D if plain && !chord.shift => BinKey::Properties,
        #[cfg(test)]
        0x2E if plain => BinKey::Delete,
        #[cfg(test)]
        0x5A if ctrl_only => BinKey::Restore,
        #[cfg(test)]
        0x41 if ctrl_only => BinKey::SelectAll,
        #[cfg(test)]
        0x43 | 0x58 | 0x56 if chord.ctrl && !chord.alt => BinKey::Swallow,
        0x1B if plain && !chord.shift => BinKey::ClearFilter,
        0x20 if !chord.alt => BinKey::Space,
        0x21..=0x24 | 0x26 | 0x28 if !chord.alt => BinKey::Move,
        0x25 | 0x27 if !chord.alt => BinKey::Swallow,
        0x5D => BinKey::Swallow,
        0x79 if chord.shift && !chord.ctrl && !chord.alt => BinKey::Swallow,
        _ => return None,
    })
}

/// FILETIME (UTC) → local `[y, mo, d, h, mi]`.
fn local_parts(ticks: u64) -> Option<[u16; 5]> {
    use windows::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
    };
    if ticks == 0 {
        return None;
    }
    let filetime = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // SAFETY: initialized local inputs / outputs only; system time-zone rules.
    unsafe {
        FileTimeToSystemTime(&filetime, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some([
        local.wYear,
        local.wMonth,
        local.wDay,
        local.wHour,
        local.wMinute,
    ])
}

impl Pane<'_> {
    fn bin_dirty(&mut self, ctx: &mut PaneContext<'_>) {
        ctx.changed(true);
    }
    /// Entering the bin (from `enter_special`): fresh columns / sort / filter and a
    /// new enumeration (the previous listing stays until it arrives).
    pub(crate) fn enter_bin(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.recycle.reset();
        self.s.recycle.set_decimal(&self.w.decimal);
        self.s.bin.message = None;
        self.s.bin.confirm = None;
        self.reload_bin(ctx);
    }
    /// Leaving the bin: the strip and the filter belong to this visit only; a
    /// confirmation still pending is stale.
    pub(crate) fn leave_bin(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.filter_bar.open {
            self.s.filter_bar.open = false;
            self.s.filter_bar.rect = None;
            platform::kill_timer(ctx.hwnd, super::filter_bar::TIMER_FILTER);
            self.s.filter_bar.focus = Some(false);
            let _ = platform::post(ctx.hwnd, super::filter_bar::WM_FILTER_SYNC);
        }
        self.s.recycle.set_filter("");
        self.s.recycle.cancel_drag();
        platform::kill_timer(ctx.hwnd, TIMER_BIN_SCROLL);
        self.s.bin.confirm = None;
        self.s.bin.message = None;
    }
    pub(crate) fn reload_bin(&mut self, ctx: &mut PaneContext<'_>) {
        let service = self.s.bin.service();
        service.enumerate();
        service.totals();
        record(ctx.diag, "recycle_enumerate", &[]);
    }
    /// `WM_RECYCLE`: service results.
    pub(crate) fn poll_recycle(
        &mut self,
        ctx: &mut PaneContext<'_>,
    ) -> Option<Result<(), BinError>> {
        let mut emptied = None;
        self.s.bin.poster.clear();
        let strings = self.s.model.strings;
        let events = self
            .s
            .bin
            .worker
            .as_ref()
            .map(|worker| worker.service.take_results())
            .unwrap_or_default();
        let mut reload = false;
        for event in events {
            if let Some(complete) = self
                .w
                .empty_check
                .as_ref()
                .filter(|check| check.pane == self.s.id)
                .and_then(|check| check.outcome(&event))
            {
                self.w.empty_check = None;
                self.empty_notice(ctx, (!complete).then_some(-1));
            }
            match event {
                BinEvent::Listing { items, skipped, .. } => {
                    if self.s.location != Location::RecycleBin {
                        continue;
                    }
                    let dates = items
                        .iter()
                        .map(|i| i.deleted.and_then(local_parts))
                        .collect();
                    let count = items.len().to_string();
                    self.s.recycle.set_items(items, dates);
                    #[cfg(not(feature = "release"))]
                    self.bin_test_act(ctx);
                    record(
                        ctx.diag,
                        "recycle_listing",
                        &[("count", &count), ("skipped", &skipped.to_string())],
                    );
                }
                BinEvent::ListingFailed { error, .. } => {
                    if self.s.location == Location::RecycleBin && error != BinError::Cancelled {
                        self.s.recycle.set_failed();
                        record(
                            ctx.diag,
                            "recycle_listing_failed",
                            &[("error", &format!("{error:?}"))],
                        );
                    }
                }
                BinEvent::Restored(results) => {
                    self.w.bin_changed = true;
                    self.bin_results(ctx, &results, true);
                    reload = true;
                }
                BinEvent::Deleted(results) => {
                    self.w.bin_changed = true;
                    self.bin_results(ctx, &results, false);
                    reload = true;
                }
                BinEvent::Emptied(result) => emptied = Some(result),
                BinEvent::Totals(result) => {
                    self.w.bin_changed = true;
                    self.s.bin.totals = result.ok();
                }
                BinEvent::PropertiesFailed(_) => {
                    self.s.bin.notice = false;
                    self.s.bin.message = Some(strings.bin_properties_failed().into());
                }
            }
        }
        while let Ok((serial, folder, exists)) = self.s.bin.open_rx.try_recv() {
            if serial != self.s.bin.open_serial || self.s.location != Location::RecycleBin {
                continue;
            }
            if exists {
                record(ctx.diag, "recycle_open_location", &[]);
                if self.s.bin.open_new_tab {
                    self.open_path_tab(folder);
                } else {
                    self.request_folder(ctx, folder, None);
                }
                return emptied;
            }
            self.s.bin.notice = false;
            self.s.bin.message = Some(strings.bin_location_missing(&folder.to_string_lossy()));
        }
        if reload && self.s.location == Location::RecycleBin {
            self.reload_bin(ctx);
        }
        self.bin_dirty(ctx);
        emptied
    }
    pub(crate) fn empty_notice(&mut self, ctx: &mut PaneContext<'_>, error: Option<i32>) {
        let kind = if error.is_none() {
            super::toast::ToastKind::Success
        } else {
            super::toast::ToastKind::Error
        };
        self.toast(ctx, self.s.model.strings.bin_emptied(error), kind, None);
    }
    pub(crate) fn refresh_after_empty(&mut self, ctx: &mut PaneContext<'_>, success: bool) {
        let in_bin = self.s.location == Location::RecycleBin;
        if in_bin || !self.s.recycle.items.is_empty() {
            // The owner's verification supplies its fresh listing as well.
            let checking = self
                .w
                .empty_check
                .as_ref()
                .is_some_and(|c| c.pane == self.s.id);
            self.s
                .bin
                .after_empty(&mut self.s.recycle, success, in_bin && !checking);
        }
        if in_bin {
            self.bin_dirty(ctx);
        }
    }
    fn bin_results(
        &mut self,
        ctx: &mut PaneContext<'_>,
        results: &[oriel_shell::ItemResult],
        restore: bool,
    ) {
        let strings = self.s.model.strings;
        let mut ok = 0;
        let mut failed = Vec::new();
        for r in results {
            let name = self.s.bin.names.remove(&r.id).unwrap_or_default();
            match &r.result {
                Ok(_) => ok += 1,
                Err(_) => failed.push(name),
            }
        }
        let text = if restore {
            strings.bin_restored(ok, &failed)
        } else {
            strings.bin_deleted(ok, &failed)
        };
        let kind = if failed.is_empty() {
            super::toast::ToastKind::Success
        } else {
            super::toast::ToastKind::Error
        };
        self.toast(ctx, text, kind, None);
        record(
            ctx.diag,
            "recycle_mutation",
            &[
                ("kind", if restore { "restore" } else { "delete" }),
                ("ok", &ok.to_string()),
                ("failed", &failed.len().to_string()),
            ],
        );
    }
    fn bin_selected_names(&self) -> Vec<(BinItemId, String)> {
        self.s
            .recycle
            .selected_items()
            .into_iter()
            .map(|i| (i.id.clone(), i.name.clone()))
            .collect()
    }
    pub(crate) fn bin_restore(&mut self, ctx: &mut PaneContext<'_>) {
        if emptying() {
            return;
        }
        let selected = self.bin_selected_names();
        if selected.is_empty() {
            return;
        }
        let ids: Vec<BinItemId> = selected.iter().map(|(id, _)| id.clone()).collect();
        self.s.bin.names.extend(selected);
        record(
            ctx.diag,
            "recycle_restore",
            &[("count", &ids.len().to_string())],
        );
        self.s.bin.service().restore(ids);
    }
    /// Delete / Shift+Delete / menu: confirmation first (default button = Cancel).
    pub(crate) fn bin_request_delete(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.bin.dialog_open || self.s.bin.confirm.is_some() {
            return;
        }
        let selected = self.bin_selected_names();
        if selected.is_empty() {
            return;
        }
        let names: Vec<&str> = selected.iter().map(|(_, n)| n.as_str()).collect();
        let texts = self.s.model.strings.bin_delete_dialog(&names);
        let ids = selected.iter().map(|(id, _)| id.clone()).collect();
        self.s.bin.names.extend(selected);
        self.bin_post_confirm(ctx, ConfirmKind::Delete(ids), texts);
    }
    pub(crate) fn bin_request_empty(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.bin.dialog_open
            || self.s.bin.confirm.is_some()
            || self.s.recycle.items.is_empty()
            || !self.s.bin.remember_epoch()
        {
            return;
        }
        let texts = self.s.model.strings.bin_empty_dialog();
        self.bin_post_confirm(ctx, ConfirmKind::Empty, texts);
    }
    fn bin_post_confirm(
        &mut self,
        ctx: &mut PaneContext<'_>,
        kind: ConfirmKind,
        texts: [String; 5],
    ) {
        self.s.bin.serial += 1;
        let serial = self.s.bin.serial;
        self.s.bin.confirm = Some(Confirm {
            serial,
            kind,
            texts,
        });
        // SAFETY (window layer): the dialog runs modally outside the App borrow.
        // SAFETY: payload-only post to our own window; no pointers in the message.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                ctx.hwnd,
                WM_RECYCLE_CONFIRM,
                windows::Win32::Foundation::WPARAM(serial as usize),
                windows::Win32::Foundation::LPARAM(0),
            );
        }
    }
    /// The window layer's answer. Stale serials (left the bin, another dialog) and
    /// Cancel do nothing; OK runs on the ids captured when the dialog was requested.
    pub(crate) fn bin_confirmed(&mut self, ctx: &mut PaneContext<'_>, serial: u64, ok: bool) {
        let in_bin = self.s.location == Location::RecycleBin;
        let Some(kind) = self.s.bin.resolve_confirm(serial, in_bin, ok) else {
            record(ctx.diag, "recycle_confirm", &[("result", "cancel")]);
            ctx.changed(true);
            return;
        };
        record(ctx.diag, "recycle_confirm", &[("result", "ok")]);
        match kind {
            ConfirmKind::Delete(ids) => self.s.bin.service().delete(ids),
            ConfirmKind::Empty => {
                let Some(job) = Emptying::begin(&mut self.s.bin, self.s.id, &self.s.recycle.items)
                else {
                    return;
                };
                self.w.empty_check = None;
                self.w.emptying = Some(job);
                self.sync_panel();
                self.w.ops.panel.reveal_job(super::progress::EMPTY_BIN);
                self.schedule_feedback(ctx);
                ctx.changed(true);
                if let Some(job) = &self.w.emptying {
                    job.submit(ctx.hwnd.0 as isize);
                }
            }
        }
        ctx.changed(true);
    }
    pub(crate) fn bin_properties(&mut self, _ctx: &mut PaneContext<'_>) {
        let selected = self.s.recycle.selected_ids();
        if let [id] = selected.as_slice() {
            let owner = _ctx.hwnd.0 as isize;
            self.s.bin.service().properties(id.clone(), owner);
        }
    }
    /// Single item: navigate this pane to its original folder when it exists
    /// (checked off the UI thread — it may be a slow network path).
    pub(crate) fn bin_open_location(&mut self, _ctx: &mut PaneContext<'_>) {
        self.s.bin.open_new_tab = platform::control_pressed();
        let items = self.s.recycle.selected_items();
        let [item] = items.as_slice() else {
            return;
        };
        let folder = item.original_folder.clone();
        if folder.as_os_str().is_empty() {
            return;
        }
        self.s.bin.open_serial += 1;
        let serial = self.s.bin.open_serial;
        let tx = self.s.bin.open_tx.clone();
        let poster = self.s.bin.poster.clone();
        let spawned = std::thread::Builder::new()
            .name("oriel-bin-location".into())
            .spawn(move || {
                let exists = folder.is_dir();
                if tx.send((serial, folder, exists)).is_ok() {
                    poster.post();
                }
            });
        if spawned.is_err() {
            self.s.bin.notice = false;
            self.s.bin.message = Some(self.s.model.strings.bin_unavailable().into());
        }
    }
    pub(crate) fn bin_action(&mut self, ctx: &mut PaneContext<'_>, action: BinAction) {
        match action {
            BinAction::Restore => self.bin_restore(ctx),
            BinAction::Delete => self.bin_request_delete(ctx),
            BinAction::OpenLocation => self.bin_open_location(ctx),
            BinAction::Properties => self.bin_properties(ctx),
            BinAction::Empty => self.bin_request_empty(ctx),
            BinAction::Refresh => self.reload_bin(ctx),
        }
        ctx.changed(true);
    }
    /// Keys with the list focused (04 key table). None = not a bin key (the
    /// special-location routing decides: Ctrl+1–4, Ctrl+L, F5, F6, Tab, Alt…).
    pub(crate) fn bin_key(&mut self, ctx: &mut PaneContext<'_>, chord: KeyChord) -> Option<bool> {
        self.handle_bin_key(ctx, key_action(chord)?, chord)
    }

    pub(crate) fn bin_shortcut(&mut self, ctx: &mut PaneContext<'_>, command: &Command) -> bool {
        if !self.in_bin() {
            return false;
        }
        let action = match command {
            Command::Delete | Command::DeletePermanent => BinKey::Delete,
            Command::Undo => BinKey::Restore,
            Command::SelectAll => BinKey::SelectAll,
            Command::Copy | Command::Cut | Command::Paste => BinKey::Swallow,
            _ => return false,
        };
        self.handle_bin_key(
            ctx,
            action,
            KeyChord {
                vk: 0,
                ctrl: false,
                shift: false,
                alt: false,
            },
        )
        .unwrap_or(false)
    }

    fn handle_bin_key(
        &mut self,
        ctx: &mut PaneContext<'_>,
        action: BinKey,
        chord: KeyChord,
    ) -> Option<bool> {
        let handled = match action {
            BinKey::Properties => {
                self.bin_properties(ctx);
                true
            }
            BinKey::Delete => {
                self.bin_request_delete(ctx);
                true
            }
            BinKey::Restore => {
                self.bin_restore(ctx);
                true
            }
            BinKey::SelectAll => {
                self.s.recycle.select_all();
                true
            }
            BinKey::Swallow => true,
            BinKey::ClearFilter => {
                // Clears the filter only; never leaves the bin.
                if self.s.recycle.filter_active() || self.s.filter_bar.open {
                    self.close_filter_bar(ctx);
                    self.s.recycle.set_filter("");
                }
                true
            }
            BinKey::Space => {
                self.s.recycle.space(chord.ctrl);
                true
            }
            BinKey::Move => self.s.recycle.move_key(chord.vk, chord.ctrl, chord.shift),
        };
        if handled {
            self.s.bin.message = None;
            ctx.ui.input.keyboard_cues = true;
            ctx.changed(true);
        }
        Some(handled)
    }
    /// A press in the bin content (DIP); returns true to capture the pointer.
    pub(crate) fn bin_press(
        &mut self,
        ctx: &mut PaneContext<'_>,
        x: f32,
        y: f32,
        keys: usize,
        double: bool,
    ) -> bool {
        self.s.bin.message = None;
        let (ctrl, shift) = (keys & 8 != 0, keys & 4 != 0);
        if let Hit::Header(column) = self.s.recycle.hit(x, y) {
            if column != Column::Icon {
                if self.s.recycle.sort_by(column) {
                    self.s.user_sort_revision += 1;
                    self.bin_cancel_drag(ctx);
                }
                record(
                    ctx.diag,
                    "recycle_sort",
                    &[("column", &format!("{column:?}"))],
                );
            }
            ctx.changed(true);
            return false;
        }
        let row = matches!(self.s.recycle.hit(x, y), Hit::Row(_));
        let capture = self.s.recycle.press(x, y, ctrl, shift);
        if double && row && !ctrl && !shift && self.s.recycle.selection.selected.len() == 1 {
            // Double-click = properties (never restore, never open the file).
            self.bin_properties(ctx);
        }
        ctx.changed(true);
        capture
    }
    pub(crate) fn bin_move(&mut self, ctx: &mut PaneContext<'_>, x: f32, y: f32) {
        let dirty = self.s.recycle.pointer(x, y);
        if self.s.recycle.marquee_active() {
            let r = self.s.recycle.body();
            let outside = y < r[1] || y >= r[3];
            if outside {
                platform::set_timer(ctx.hwnd, TIMER_BIN_SCROLL, 16);
                self.s.bin_scroll_y = y;
            } else {
                platform::kill_timer(ctx.hwnd, TIMER_BIN_SCROLL);
            }
        }
        ctx.changed(dirty);
    }
    pub(crate) fn bin_scroll_tick(&mut self, ctx: &mut PaneContext<'_>) {
        let r = self.s.recycle.body();
        let step = crate::views::marquee::edge_step(self.s.bin_scroll_y, r[1], r[3], 1.0)
            .clamp(-12.0, 12.0);
        let step = if self.s.bin_scroll_y < r[1] {
            -step.abs().max(2.0)
        } else {
            step.abs().max(2.0)
        };
        if !self.s.recycle.marquee_scroll(step) {
            platform::kill_timer(ctx.hwnd, TIMER_BIN_SCROLL);
        }
        ctx.changed(true);
    }
    pub(crate) fn bin_release(&mut self, ctx: &mut PaneContext<'_>) {
        platform::kill_timer(ctx.hwnd, TIMER_BIN_SCROLL);
        self.s.recycle.release();
        ctx.changed(true);
    }
    pub(crate) fn bin_cancel_drag(&mut self, ctx: &mut PaneContext<'_>) {
        platform::kill_timer(ctx.hwnd, TIMER_BIN_SCROLL);
        ctx.changed(self.s.recycle.release());
    }
    /// Right button released in the bin content (DIP point): the clicked row joins
    /// the selection rule (an unselected row becomes the only selection, blank clears).
    /// False on the header / a divider (no menu there).
    pub(crate) fn bin_select_for_menu(&mut self, x: f32, y: f32) -> bool {
        if !crate::views::scroll::contains(self.s.recycle.body(), x, y) {
            return false;
        }
        if let Hit::Row(position) = self.s.recycle.hit(x, y) {
            if let Some(&id) = self.s.recycle.view.get(position) {
                if !self.s.recycle.selection.selected.contains(&id) {
                    let view = self.s.recycle.view.clone();
                    self.s.recycle.selection.click(&view, id, false, false);
                }
            }
        } else {
            self.s.recycle.selection.selected.clear();
        }
        true
    }
    pub(crate) fn bin_wheel(&mut self, ctx: &mut PaneContext<'_>, delta: i16, horizontal: bool) {
        let moved = self
            .s
            .recycle
            .wheel_axis(delta, platform::wheel_lines(), horizontal);
        ctx.changed(moved);
    }
    pub(crate) fn bin_status(&self) -> status::Info {
        let s = self.s.recycle.status();
        status::Info {
            view: Some(
                self.s
                    .model
                    .strings
                    .view_name(oriel_core::view_mode::ViewMode::RecycleBin),
            ),
            message: self.s.bin.message.clone(),
            notice: self.s.bin.notice,
            bin: self.s.recycle.loaded.then_some(s),
            ..Default::default()
        }
    }
    /// Dev smoke (`--test-hook bin_act=…`): see `oriel_core::cli::TestHook::bin_act`.
    /// The selection is built here from a hard filter, never from Ctrl+A.
    #[cfg(not(feature = "release"))]
    fn bin_test_act(&mut self, ctx: &mut PaneContext<'_>) {
        let Some(spec) = self.w.test_hook.as_mut().and_then(|h| h.bin_act.take()) else {
            return;
        };
        let Some((token, action)) = spec.split_once(':') else {
            return;
        };
        if token.chars().count() < 8 {
            return;
        }
        let root =
            std::path::Path::new(r"D:\project\Orielfolder\oriel-tests\runs\cargo\m37-ui-smoke");
        let safe: std::collections::BTreeSet<u32> = self
            .s
            .recycle
            .view
            .iter()
            .copied()
            .filter(|&i| {
                self.s.recycle.items.get(i as usize).is_some_and(|it| {
                    it.name.contains(token)
                        && it.original_folder.starts_with(root)
                        && it.original_folder != root
                })
            })
            .collect();
        record(
            ctx.diag,
            "bin_test_act",
            &[("matched", &safe.len().to_string()), ("action", action)],
        );
        if safe.is_empty() {
            return;
        }
        let first = safe.iter().next().copied();
        self.s.recycle.selection = super::selection::Selection {
            selected: safe.into(),
            focus: first,
            anchor: first,
        };
        match action {
            "restore" => self.bin_restore(ctx),
            "delete" => self.bin_request_delete(ctx),
            _ => {}
        }
    }
    /// Shutdown within the pane's close budget.
    pub(crate) fn shutdown_bin(&mut self, hwnd: HWND) {
        platform::kill_timer(hwnd, TIMER_BIN_SCROLL);
        self.s.bin.shutdown();
    }
}

/// Synthetic backend (tests and the Dev `--test-hook bin_fake=N`): deterministic
/// items, mutations remove them, nothing touches the system Recycle Bin.
#[cfg(any(test, not(feature = "release")))]
pub(crate) mod fake {
    use oriel_shell::{BinBackend, BinError, BinItem, BinItemId, BinTotals, ItemResult};
    use std::path::PathBuf;
    pub(crate) struct FakeBin {
        pub items: Vec<BinItem>,
    }
    /// 2026-11-14 12:00 UTC as FILETIME.
    const BASE: u64 = 134_391_312_000_000_000;
    pub(crate) fn items(count: usize) -> Vec<BinItem> {
        (0..count)
            .map(|i| {
                let folder = i % 10 == 9;
                BinItem {
                    id: BinItemId::from_bytes(&(i as u64).to_le_bytes()),
                    name: if folder {
                        format!("folder {i:05}")
                    } else {
                        format!("file {i:05}.{}", ["txt", "png", "pdf", "rs"][i % 4])
                    },
                    original_folder: PathBuf::from(format!(r"D:\fake\dir {:02}", i % 37)),
                    deleted: Some(BASE - i as u64 * 600_000_000),
                    size: (!folder).then_some((i as u64 * 7919) % 50_000_000),
                    type_text: if folder {
                        "File folder".into()
                    } else {
                        format!("{} File", ["TXT", "PNG", "PDF", "RS"][i % 4])
                    },
                    modified: Some(BASE - i as u64 * 900_000_000),
                    is_folder: folder,
                }
            })
            .collect()
    }
    impl BinBackend for FakeBin {
        fn enumerate(&mut self, _cancel: &dyn Fn() -> bool) -> Result<Vec<BinItem>, BinError> {
            Ok(self.items.clone())
        }
        fn restore(&mut self, ids: &[BinItemId]) -> Vec<ItemResult> {
            self.remove(ids, true)
        }
        fn delete(&mut self, ids: &[BinItemId]) -> Vec<ItemResult> {
            self.remove(ids, false)
        }
        fn empty(&mut self, _owner: isize) -> Result<(), BinError> {
            self.items.clear();
            Ok(())
        }
        fn totals(&mut self) -> Result<BinTotals, BinError> {
            Ok(BinTotals {
                bytes: self.items.iter().filter_map(|i| i.size).sum(),
                items: self.items.len() as u64,
            })
        }
        fn properties(&mut self, _id: &BinItemId, _owner: isize) -> Result<(), BinError> {
            Ok(())
        }
    }
    impl FakeBin {
        fn remove(&mut self, ids: &[BinItemId], restore: bool) -> Vec<ItemResult> {
            ids.iter()
                .map(|id| {
                    let result = match self.items.iter().position(|i| &i.id == id) {
                        Some(p) => {
                            let item = self.items.remove(p);
                            Ok(restore.then(|| item.original_path()))
                        }
                        None => Err(BinError::Stale),
                    };
                    ItemResult {
                        id: id.clone(),
                        result,
                    }
                })
                .collect()
        }
    }
}
#[cfg(not(feature = "release"))]
pub(crate) fn fake_factory(count: usize) -> BinFactory {
    Box::new(move || {
        Ok(Box::new(fake::FakeBin {
            items: fake::items(count),
        }) as Box<dyn BinBackend>)
    })
}
