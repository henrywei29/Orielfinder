use super::*;
use std::sync::atomic::Ordering;

fn fixture() -> (FolderModel, RenameTarget) {
    let mut m = FolderModel::new(&crate::strings::EN);
    m.root = r"C:\rename-test".into();
    m.set_listing(Arc::new(oriel_fs::FolderListing {
        entries: vec![oriel_fs::Entry::new("a.txt".encode_utf16().collect(), 0, 3, 0).unwrap()],
        directory_mtime: 0,
        timings: Default::default(),
    }));
    let t = capture_target(ViewMode::Details, None, &m, false).unwrap();
    (m, t)
}

fn editing() -> State {
    let (_, target) = fixture();
    let mut s = State::new(crate::workspace::test_wake());
    s.editor = Some(Editor {
        serial: 1,
        target,
        generation: 1,
        text: "new.txt".into(),
        cycle: 0,
        box_: RenameBox {
            rect: [0., 0., 100., 28.],
            font: 13.,
            padding: 6.,
            centred: false,
            multiline: false,
        },
        initial: true,
        select: true,
        keyboard_cues: true,
    });
    s
}

#[test]
fn watch_during_edit_keeps_draft_and_catches_up_once_after_close() {
    let mut s = editing();
    assert!(s.defer_watch(1500));
    assert!(s.defer_watch(3000));
    assert_eq!(s.take_editor().unwrap().text, "new.txt");
    s.quiet.begin(3200);
    assert!(!s.quiet.finish(3699));
    assert!(s.quiet.finish(3700));
    assert!(!s.quiet.finish(3701));
}

#[test]
fn commit_once_takes_editor_before_focus_loss_and_does_not_start_services() {
    let mut s = editing();
    assert!(s.take_editor().is_some());
    assert!(s.take_editor().is_none(), "focus loss cannot commit twice");
    assert!(
        !s.window.post(0),
        "an unpublished window never receives a wake"
    );
    assert_eq!(s.worker.active.load(Ordering::Acquire), 0);
}

#[test]
fn late_result_checks_folder_generation_and_selection_snapshot() {
    let (mut m, t) = fixture();
    let gen = m.listing_generation;
    let selection = m.selection.clone();
    assert!(!runtime::apply_model(
        &mut m,
        &t,
        gen + 1,
        "bad.txt",
        Some(&selection)
    ));
    assert_eq!(m.entry(0).unwrap().name_string(), "a.txt");
    m.root = r"C:\another".into();
    assert!(!runtime::apply_model(
        &mut m,
        &t,
        gen,
        "bad.txt",
        Some(&selection)
    ));
    m.root = t.folder.clone();
    assert!(runtime::apply_model(
        &mut m,
        &t,
        gen,
        "b.txt",
        Some(&selection)
    ));
    assert_eq!(m.entry(0).unwrap().name_string(), "b.txt");
}

#[test]
fn localized_failure_entry_has_rename_schema_and_no_destination() {
    let (_, t) = fixture();
    let err = oriel_ops::rename::RenameError::Invalid(oriel_ops::name::NameError::Reserved);
    for strings in [&crate::strings::EN, &crate::strings::ZH] {
        let e = worker::entry(&t, "CON", Err(&err), strings);
        assert_eq!(e.operation, "Rename");
        assert!(!e.success);
        assert_eq!(e.destination, None);
        assert_eq!(e.item_count, 1);
        assert!(e.error.unwrap().contains("CON"));
        assert_eq!(e.description, strings.rename_description("a.txt", "CON"));
    }
}

#[test]
fn committing_enter_release_before_posted_commit_stays_released() {
    let mut guard = EnterGuard::default();
    guard.committed(); // native keydown, before posting commit
    guard.key_up(13); // already queued before the posted key reaches the parent
    assert!(!guard.key_down(13)); // taking editor does not re-arm it
}
