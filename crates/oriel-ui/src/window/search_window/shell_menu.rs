//! Windows builds the menu on another thread. Its owner temporarily has the focus.

use super::{native, opening::Closing, rows::Row, thread::SearchWindow};
use crate::window::{
    explorer::allow_explicit_explorer,
    platform::{client_to_screen, strings},
    popup,
};
use oriel_core::location::local_zip_root;
use oriel_shell::context_menu::{Outcome, Request, Target};
use std::time::Instant;

fn menu_request(
    row: &Row,
    point: [i32; 2],
    extended: bool,
    caller: isize,
    id: u64,
) -> Option<Request> {
    let file = row.file().filter(|file| file.is_local())?;
    let archive = local_zip_root(&file.path, file.is_dir).is_some();
    Some(Request {
        id,
        target: Target::Items(vec![file.path.clone()]),
        point: (point[0], point[1]),
        extended,
        can_rename: false,
        return_focus: Some(caller),
        requested: Instant::now(),
        pick: None,
        before_invoke: archive.then_some(allow_explicit_explorer),
    })
}

fn keep_open(in_front: bool, popup: bool, confirming: bool, shell_menu: bool) -> bool {
    in_front || popup || confirming || shell_menu
}

fn after_menu(outcome: &Outcome, in_front: bool) -> Option<Closing> {
    match outcome {
        Outcome::Invoked(_) | Outcome::Rename => Some(Closing::ResultOpened),
        _ if !in_front => Some(Closing::ClickedElsewhere),
        Outcome::Cancelled | Outcome::Busy | Outcome::Failed(_) => None,
    }
}

impl SearchWindow {
    pub fn should_stay_open(&self) -> bool {
        keep_open(
            self.is_in_front(),
            popup::is_open(),
            native::confirmation(self.hwnd).is_some(),
            self.actions.menu_open(),
        )
    }

    /// Shift on a non-file keeps the usual menu.
    pub fn show_shell_menu(&mut self, row: &Row, point: [i32; 2], extended: bool) -> bool {
        let point = client_to_screen(self.hwnd, point);
        let caller = self.hwnd.0 as isize;
        self.actions
            .show_menu(|id| menu_request(row, point, extended, caller, id))
    }

    pub fn menu_closed(&mut self, outcome: Outcome) {
        if let Some(reason) = after_menu(&outcome, self.is_in_front()) {
            self.close(reason);
            return;
        }
        match outcome {
            Outcome::Busy => self.show_failure(strings().shell_menu_busy().into()),
            Outcome::Failed(_) => self.show_failure(strings().shell_menu_failed().into()),
            Outcome::Cancelled if native::is_foreground(self.hwnd) => self.search_box.focus(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
