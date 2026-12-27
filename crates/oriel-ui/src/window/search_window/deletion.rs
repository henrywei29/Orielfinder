//! The index is a snapshot. Keep confirmed deletions out of later answers until close.

use super::{
    control::{self, Request},
    layout::Layout,
    list::List,
    rows::{FileTarget, Results, Row},
    thread::SearchWindow,
};
use crate::{
    pane::{
        edit_ops::{DeleteAnswer, SearchDelete},
        navigation::key,
    },
    strings::OpKind,
    window::{hub, platform::strings, recycle},
};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

#[derive(Default)]
pub(super) struct Deleted(Vec<Removed>);

struct Removed {
    ticket: u64,
    name: String,
    path: Vec<u16>,
    folder: bool,
}

impl Deleted {
    fn remember(&mut self, ticket: u64, name: &str, file: &FileTarget) {
        self.0.push(Removed {
            ticket,
            name: name.to_owned(),
            path: key(&file.path),
            folder: file.is_dir,
        });
    }

    fn hides(&self, row: &Row) -> bool {
        let Some(file) = row.file().filter(|_| !self.0.is_empty()) else {
            return false;
        };
        let path = key(&file.path);
        self.0.iter().any(|removed| {
            path == removed.path
                || (removed.folder
                    && path.starts_with(&removed.path)
                    && path.get(removed.path.len()) == Some(&(b'\\' as u16)))
        })
    }

    /// Takes the deleted files out of an answer that still contains them.
    pub fn remove_from(&self, results: &mut Results) {
        let first_is_deleted = results.rows.first().is_some_and(|row| self.hides(row));
        // Only that row was settled. A better one can still come before the next.
        results.first_is_settled &= !first_is_deleted;
        results.rows.retain(|row| !self.hides(row));
    }

    /// Takes the deleted files out of the list on the screen. The row after them is
    /// selected. Files of a deleted folder can also be above it, so only the rows that
    /// stay are counted.
    fn remove_rows(&self, rows: &mut Vec<Row>, list: &mut List, layout: &Layout) {
        let next = rows
            .iter()
            .take(list.selected)
            .filter(|row| !self.hides(row))
            .count();
        rows.retain(|row| !self.hides(row));
        list.show(rows, layout);
        list.select(next.min(rows.len().saturating_sub(1)), rows, layout);
    }

    /// The name of the file if it is still there, so it can be found again. `None` for a
    /// file that was removed before the window was closed and opened again.
    fn answered(&mut self, ticket: u64, answer: DeleteAnswer) -> Option<String> {
        if answer == DeleteAnswer::Deleted {
            return None;
        }
        let index = self.0.iter().position(|removed| removed.ticket == ticket)?;
        Some(self.0.remove(index).name)
    }
}

fn failure_text(name: &str) -> String {
    let strings = strings();
    let description = strings.op_description(OpKind::Recycle, 1, name);
    strings.toast_failed(&description, "").trim_end().to_owned()
}

fn request_delete(
    row: &Row,
    confirm: Option<bool>,
    ask: impl FnOnce(&[String; 5]) -> bool,
    submit: impl FnOnce(u64, &FileTarget) -> bool,
) -> Result<Option<u64>, String> {
    let Some(file) = row.file() else {
        return Ok(None);
    };
    if !file.is_local() || !file.in_folder() || !file.path.is_absolute() {
        return Ok(None);
    }
    if confirm.unwrap_or(true) && !ask(&strings().delete_prompt(false, false, 1, &row.name)) {
        return Ok(None);
    }
    // A job can outlive even the thread that requested it.
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let ticket = NEXT.fetch_add(1, Ordering::Relaxed);
    if !submit(ticket, file) {
        return Err(failure_text(&row.name));
    }
    Ok(Some(ticket))
}

fn send(ticket: u64, file: &FileTarget) -> bool {
    let delivery = delete_delivery(ticket, file, |ticket, answer| {
        control::submit(Request::DeleteAnswered { ticket, answer });
    });
    hub::submit_now(delivery)
}

fn delete_delivery(ticket: u64, file: &FileTarget, reply: fn(u64, DeleteAnswer)) -> hub::Delivery {
    let delete = SearchDelete::new(ticket, file.path.clone(), file.is_dir, reply);
    hub::Delivery {
        forward: hub::Forward::SearchDelete(delete),
        foreground: None,
        received: Instant::now(),
    }
}

impl SearchWindow {
    pub fn delete_result(&mut self, row: &Row) {
        // The menu and the confirmation both pump messages. A close request can
        // already be queued before the dialog appears or while it is returning.
        if control::closing() {
            return;
        }
        let confirm = self.store.snapshot().bool_value("ConfirmDelete");
        let ask =
            |texts: &[String; 5]| recycle::confirm_dialog(self.hwnd, texts) && !control::closing();
        let ticket = match request_delete(row, confirm, ask, send) {
            Ok(Some(ticket)) => ticket,
            Ok(None) => return,
            Err(text) => return self.show_failure(text),
        };
        let Some(file) = row.file() else {
            return;
        };
        self.deleted.remember(ticket, &row.name, file);
        if let Some(mut results) = self.results.take() {
            self.deleted
                .remove_rows(&mut results.rows, &mut self.list, &self.surface.layout);
            self.display_results(results);
        }
    }

    pub fn delete_answered(&mut self, ticket: u64, answer: DeleteAnswer) {
        let Some(name) = self.deleted.answered(ticket, answer) else {
            return;
        };
        // The main window says why. It can be in the tray or behind other windows.
        if answer == DeleteAnswer::Failed {
            self.show_failure(failure_text(&name));
        }
        self.query.generation = self.engine.search_locally(&self.query.text, Instant::now());
    }
}

#[cfg(test)]
mod tests;
