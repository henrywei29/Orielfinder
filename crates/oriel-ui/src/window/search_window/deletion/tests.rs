use super::*;
use crate::window::search_window::{
    layout::{Layout, Sizes},
    rows::IndexStatus,
};
use oriel_core::view_mode::Metrics;

fn file(path: &str) -> Row {
    Row::at(path, 0)
}

fn folder(path: &str) -> Row {
    Row::at(path, 0x10)
}

fn removed(row: &Row) -> Deleted {
    let mut deleted = Deleted::default();
    deleted.remember(1, &row.name, row.file().unwrap());
    deleted
}

#[test]
fn a_deleted_folder_hides_every_descendant() {
    let deleted = removed(&folder(r"D:\a"));
    assert!(deleted.hides(&file(r"D:\a\b\c")));
}

#[test]
fn a_shared_prefix_does_not_make_a_descendant() {
    let deleted = removed(&folder(r"D:\a"));
    assert!(!deleted.hides(&file(r"D:\ab")));
}

#[test]
fn deleted_paths_ignore_case() {
    let deleted = removed(&file(r"D:\Résumé"));
    assert!(deleted.hides(&file(r"d:\RÉSUMÉ")));
}

#[test]
fn failure_restores_only_the_failed_request() {
    let row = folder(r"D:\a");
    let mut deleted = removed(&row);
    deleted.remember(2, "b", file(r"D:\a\b").file().unwrap());
    let restored = deleted.answered(1, DeleteAnswer::Failed);
    assert_eq!(restored.as_deref(), Some("a"));
    assert!(!deleted.hides(&row));
    assert!(deleted.hides(&file(r"D:\a\b")));
}

#[test]
fn a_cancelled_request_restores_the_path() {
    let row = file(r"D:\a");
    let mut deleted = removed(&row);
    assert!(deleted.answered(1, DeleteAnswer::Cancelled).is_some());
    assert!(!deleted.hides(&row));
}

#[test]
fn success_keeps_the_path_hidden_for_later_queries() {
    let row = file(r"D:\a");
    let mut deleted = removed(&row);
    assert_eq!(deleted.answered(1, DeleteAnswer::Deleted), None);
    assert!(deleted.hides(&row));
}

#[test]
fn a_late_failure_from_a_previous_opening_is_ignored() {
    let answer = Deleted::default().answered(1, DeleteAnswer::Failed);
    assert_eq!(answer, None);
}

fn answer_after_deleting(deleted: &Row, rows: Vec<Row>) -> Results {
    let mut results = Results {
        generation: 1,
        text: "a".into(),
        total_matches: rows.len(),
        rows,
        status: IndexStatus::Ready,
        complete: false,
        first_is_settled: true,
        elapsed_ms: 0.0,
    };
    removed(deleted).remove_from(&mut results);
    results
}

#[test]
fn what_follows_a_deleted_first_row_is_not_settled() {
    let results = answer_after_deleting(&file(r"D:\a"), vec![file(r"D:\a"), file(r"D:\b")]);
    assert_eq!(results.rows, [file(r"D:\b")]);
    assert!(!results.first_is_settled);
}

#[test]
fn a_first_row_that_stays_is_still_settled() {
    let results = answer_after_deleting(&file(r"D:\b"), vec![file(r"D:\a"), file(r"D:\b")]);
    assert_eq!(results.rows, [file(r"D:\a")]);
    assert!(results.first_is_settled);
}

fn after_removal(mut rows: Vec<Row>, selected: usize) -> Option<String> {
    let sizes = Sizes::new(Metrics::default());
    let layout = Layout::new([680.0, sizes.window_height(9)], sizes);
    let mut list = List::default();
    list.show(&rows, &layout);
    list.select(selected, &rows, &layout);
    let deleted = removed(&rows[selected]);
    deleted.remove_rows(&mut rows, &mut list, &layout);
    assert_eq!(list.count(), rows.len());
    rows.get(list.selected).map(|row| row.name.clone())
}

#[test]
fn deleting_the_middle_selects_the_next_row() {
    let rows = vec![file(r"D:\a"), file(r"D:\b"), file(r"D:\c")];
    assert_eq!(after_removal(rows, 1).as_deref(), Some("c"));
}

#[test]
fn deleting_the_last_selects_the_previous_row() {
    let rows = vec![file(r"D:\a"), file(r"D:\b")];
    assert_eq!(after_removal(rows, 1).as_deref(), Some("a"));
}

#[test]
fn deleting_the_only_row_clears_the_selection() {
    assert_eq!(after_removal(vec![file(r"D:\a")], 0), None);
}

#[test]
fn deleting_a_folder_skips_children_on_both_sides() {
    let rows = vec![
        file(r"D:\a\b"),
        folder(r"D:\a"),
        file(r"D:\a\c"),
        file(r"D:\d"),
        file(r"D:\e"),
    ];
    assert_eq!(after_removal(rows, 1).as_deref(), Some("d"));
}

#[test]
fn confirmation_is_on_by_default() {
    for setting in [None, Some(true)] {
        let mut asked = false;
        let result = request_delete(
            &file(r"D:\a"),
            setting,
            |_| {
                asked = true;
                true
            },
            |_, _| true,
        );
        assert!(asked);
        assert!(result.unwrap().is_some());
    }
}

#[test]
fn disabling_confirmation_sends_without_asking() {
    let result = request_delete(&file(r"D:\a"), Some(false), |_| panic!(), |_, _| true);
    assert!(result.unwrap().is_some());
}

#[test]
fn cancelling_never_submits_a_job() {
    let result = request_delete(&file(r"D:\a"), None, |_| false, |_, _| panic!());
    assert_eq!(result, Ok(None));
}

#[test]
fn a_new_result_during_confirmation_cannot_replace_the_target() {
    let mut selected = file(r"D:\a");
    let captured = selected.clone();
    let mut sent = None;
    request_delete(
        &captured,
        None,
        |_| {
            selected = file(r"D:\b");
            true
        },
        |_, file| {
            sent = Some(file.path.clone());
            true
        },
    )
    .unwrap();
    assert_ne!(captured, selected);
    assert_eq!(sent, Some(r"D:\a".into()));
}

#[test]
fn search_deletion_requests_neither_navigation_nor_activation() {
    let row = file(r"D:\a");
    let delivery = delete_delivery(9, row.file().unwrap(), |_, _| {});
    assert!(matches!(delivery.forward, hub::Forward::SearchDelete(_)));
    assert!(delivery.foreground.is_none());
}

#[test]
fn no_main_window_returns_a_message_instead_of_a_removal_ticket() {
    let result = request_delete(&file(r"D:\a"), None, |_| true, |_, _| false);
    assert!(!result.unwrap_err().is_empty());
}

#[test]
fn no_drive_or_virtual_item_is_sent_even_without_confirmation() {
    for row in [
        folder(r"D:\"),
        file("sftp://host/item"),
        file(r"archive://D:\a.zip\b"),
    ] {
        let result = request_delete(&row, Some(false), |_| panic!(), |_, _| panic!());
        assert_eq!(result, Ok(None));
    }
}
