//! A search of the whole computer in a pane. No request reaches the search thread here, because
//! the pane of these tests has no settings file.

use super::*;
use crate::{
    pane::{parts::OwnedPane, special::Location},
    views::ViewMode,
    window::marquee_tests::with_pane,
    workspace::tabs::TabKind,
};

/// What the pane of `with_pane` shows at first.
const FOLDER_BELOW: &str = "D:/test";

fn search_from_home(owned: &mut OwnedPane, ctx: &mut PaneContext<'_>) {
    owned.s.location = Location::Home;
    // Home would otherwise look for the drives of this computer when it comes back.
    ctx.first_frame = false;
    let mut pane = owned.as_pane();
    pane.search_computer(ctx, "report", Instant::now());
    let results = Arc::new(oriel_fs::FolderListing {
        entries: vec![
            oriel_fs::Entry::new("report.txt".encode_utf16().collect(), 0, 0, 0).unwrap(),
        ],
        directory_mtime: 0,
        timings: Default::default(),
    });
    pane.s.model.set_search_snapshot(
        results,
        vec![PathBuf::from(r"D:\work\report.txt")],
        vec![r"D:\work".into()],
        true,
        None,
    );
    ctx.ui.input.focused = Some(ctx.ui.content);
    ctx.first_frame = true;
}

fn select_the_result(pane: &mut Pane<'_>) {
    let model = &mut pane.s.model;
    model.selection.click(&model.indices, 0, false, false);
}

#[test]
fn the_page_replaces_home_and_searches_the_whole_computer() {
    with_pane(|owned, ctx| {
        search_from_home(owned, ctx);
        assert!(owned.s.search.is_whole_computer());
        assert!(owned.s.can_search());
        assert_eq!(owned.s.location, Location::Folder);
        assert_eq!(owned.s.search.text, "report");
    });
}

#[test]
fn another_text_is_also_searched_in_the_whole_computer() {
    with_pane(|owned, ctx| {
        search_from_home(owned, ctx);
        for from_root in [false, true] {
            let text = format!("notes {from_root}");
            owned
                .as_pane()
                .search_text(ctx, &text, from_root, Instant::now());
            assert!(owned.s.search.is_whole_computer());
            assert_eq!(owned.s.search.text, text);
        }
    });
}

#[test]
fn an_empty_box_and_escape_bring_home_back() {
    with_pane(|owned, ctx| {
        let end_with_empty_box: fn(&mut Pane<'_>, &mut PaneContext<'_>) =
            |pane, ctx| pane.search_text(ctx, " ", false, Instant::now());
        let end_with_escape: fn(&mut Pane<'_>, &mut PaneContext<'_>) =
            |pane, ctx| pane.cancel_search(ctx, true);
        for end in [end_with_empty_box, end_with_escape] {
            search_from_home(owned, ctx);
            end(&mut owned.as_pane(), ctx);
            assert!(!owned.s.search.active());
            assert_eq!(owned.s.location, Location::Home);
            assert_eq!(owned.s.navigation.current, Path::new(FOLDER_BELOW));
            assert_eq!(owned.s.model.indices.len(), 100, "the folder below Home");
        }
    });
}

#[test]
fn opening_a_folder_ends_the_search() {
    with_pane(|owned, ctx| {
        search_from_home(owned, ctx);
        owned
            .as_pane()
            .request_folder(ctx, PathBuf::from("D:/test/found"), None);
        assert!(!owned.s.search.active());
        assert_eq!(owned.s.location, Location::Folder);
        let next = owned.s.navigation.loading.as_deref();
        assert_eq!(next, Some(Path::new("D:/test/found")));
    });
}

#[test]
fn commands_for_the_current_folder_have_none() {
    with_pane(|owned, ctx| {
        search_from_home(owned, ctx);
        let mut pane = owned.as_pane();
        assert!(
            pane.file_target(ctx).is_some(),
            "the page can take commands"
        );
        assert!(pane.s.has_no_folder());
        assert!(pane.terminal_folder(ctx).is_none());
        assert!(pane.target_with_properties(ctx).is_none());
        assert!(pane.folder_for_commands().as_os_str().is_empty());
        assert!(pane.reported_folder_path().as_os_str().is_empty());
        assert!(pane.shelf_destination().is_none());
        assert_eq!(pane.s.edit_path(), [0]);

        select_the_result(&mut pane);
        let target = pane.target_with_properties(ctx).unwrap();
        assert_eq!(target.paths(), [PathBuf::from(r"D:\work\report.txt")]);
        assert!(pane.terminal_folder(ctx).is_none());
    });
}

#[test]
fn nothing_is_created_pasted_or_dropped_there() {
    with_pane(|owned, ctx| {
        search_from_home(owned, ctx);
        let mut pane = owned.as_pane();
        pane.new_folder(ctx);
        assert!(pane.w.edit.after_job.is_empty());

        // The pane knows what it has copied, so it does not have to read the real clipboard.
        pane.w.clip.sequence = Some(oriel_shell::clipboard::sequence());
        pane.w.clip.paths = vec![PathBuf::from(r"D:\work\report.txt")];
        pane.clip_paste(ctx);
        pane.paste_shortcut(ctx);
        assert!(pane.w.ops.manager().snapshots().is_empty());
        assert!(pane.w.ops.toast.text().is_none(), "nothing was refused");
        assert!(pane.drop_blocked(ctx));
    });
}

#[test]
fn the_free_space_of_the_tab_before_is_not_shown() {
    with_pane(|owned, ctx| {
        owned.s.visible = true;
        owned.w.shell.disk = Some(crate::pane::status::Disk {
            available: 1,
            total: 2,
        });
        search_from_home(owned, ctx);
        assert!(owned.w.shell.disk.is_none());
    });
}

#[test]
fn a_saved_tab_is_home_and_the_last_folder_stays() {
    with_pane(|owned, ctx| {
        ctx.settings.set_string("lastFolder", r"D:\before");
        search_from_home(owned, ctx);

        let shown = owned.s.tab_snapshot();
        assert_eq!((shown.kind, shown.path), (TabKind::Home, None));
        assert_eq!(shown.header, owned.s.model.strings.whole_computer());
        let saved = owned.s.tab_snapshot_for_session();
        assert_eq!((saved.kind, saved.path), (TabKind::Home, None));
        assert_eq!(
            saved.header,
            owned.s.model.strings.view_name(ViewMode::Home)
        );

        owned.as_pane().store_browse_settings(ctx.settings);
        assert_eq!(ctx.settings.string_value("lastFolder"), Some(r"D:\before"));
    });
}

#[test]
fn a_change_on_a_drive_or_share_restarts_the_computer_search() {
    with_pane(|owned, ctx| {
        search_from_home(owned, ctx);
        let before = owned.s.search.run;
        let mut pane = owned.as_pane();
        pane.refresh_folders(ctx, &[PathBuf::from(r"\\localhost")]);
        assert_eq!(pane.s.search.run, before);
        for folder in [r"\\localhost\D$", r"D:\work"] {
            let before = pane.s.search.run;
            pane.refresh_folders(ctx, &[PathBuf::from(folder)]);
            assert_ne!(pane.s.search.run, before);
        }
    });
}

#[test]
fn a_tab_that_becomes_active_again_keeps_its_results() {
    with_pane(|owned, ctx| {
        search_from_home(owned, ctx);
        owned.s.visible = true;
        let mut pane = owned.as_pane();
        pane.s.search.done = true;
        let run = pane.s.search.run;
        pane.revalidate_tab(ctx);
        assert!(pane.s.navigation.loading.is_none());
        assert_eq!(pane.s.search.run, run);

        // A search in another tab has stopped this one.
        pane.s.search.done = false;
        pane.revalidate_tab(ctx);
        assert!(pane.s.search.is_whole_computer());
        assert_ne!(pane.s.search.run, run);
    });
}
