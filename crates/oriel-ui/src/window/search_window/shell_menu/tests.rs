use super::*;
use crate::window::search_window::rows::Row;

#[test]
fn shift_opens_an_extended_menu_without_rename_at_the_same_point() {
    let row = Row::at(r"D:\notes.txt", 0);
    let request = menu_request(&row, [19, 21], true, 7, 1).unwrap();
    assert!(request.extended);
    assert!(!request.can_rename);
    assert_eq!(request.point, (19, 21));
    assert!(request.before_invoke.is_none());
}

#[test]
fn opening_an_archive_can_pass_through_to_explorer() {
    let row = Row::at(r"D:\notes.zip", 0);
    let request = menu_request(&row, [0, 0], false, 7, 1).unwrap();
    assert!(request.before_invoke.is_some());
}

#[test]
fn a_drive_can_open_the_regular_windows_menu() {
    let row = Row::at(r"D:\", 0x10);
    let request = menu_request(&row, [0, 0], false, 7, 1).unwrap();
    assert!(!request.extended);
    assert!(!request.can_rename);
}

#[test]
fn virtual_files_never_reach_windows() {
    for path in [r"archive://D:\notes.zip\item", "sftp://host/file"] {
        assert!(menu_request(&Row::at(path, 0), [0, 0], true, 7, 1).is_none());
    }
}

#[test]
fn an_open_menu_or_confirmation_keeps_search_alive() {
    assert!(keep_open(false, true, false, false));
    assert!(keep_open(false, false, true, false));
    assert!(keep_open(false, false, false, true));
}

#[test]
fn another_program_in_front_dismisses_search() {
    assert!(!keep_open(false, false, false, false));
}

#[test]
fn escape_returns_to_search() {
    assert_eq!(after_menu(&Outcome::Cancelled, true), None);
}

#[test]
fn cancelling_with_an_outside_click_does_not_take_focus_back() {
    assert_eq!(
        after_menu(&Outcome::Cancelled, false),
        Some(Closing::ClickedElsewhere)
    );
}

#[test]
fn a_chosen_verb_closes_search() {
    assert_eq!(
        after_menu(&Outcome::Invoked(None), true),
        Some(Closing::ResultOpened)
    );
}

#[test]
fn a_menu_failure_leaves_search_open_for_the_message() {
    assert_eq!(after_menu(&Outcome::Busy, true), None);
    assert_eq!(after_menu(&Outcome::Failed(String::new()), true), None);
}
