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
fn imp072_only_home_adds_a_computer_search() {
    with_pane(|owned, ctx| {
        let mut pane = owned.as_pane();
        for path in [r"\\server\share", "ftp://host", "log://"] {
            pane.s.navigation.current = path.into();
            assert!(!pane.s.can_search());
        }
        pane.s.location = Location::DiskUsage;
        assert!(!pane.s.can_search());
        pane.s.location = Location::RecycleBin;
        pane.search_text(ctx, "report", false, Instant::now());
        assert!(pane.s.can_search());
        assert!(!pane.s.search.active());
        assert_eq!(pane.s.location, Location::RecycleBin);
        pane.s.location = Location::Home;
        assert_eq!(
            crate::strings::ZH.search_placeholder(true, false),
            "搜索此电脑"
        );
        assert_eq!(
            crate::strings::EN.search_placeholder(true, false),
            "Search this PC"
        );
        pane.search_text(ctx, "   ", false, Instant::now());
        assert_eq!(pane.s.location, Location::Home);
        assert!(!pane.s.search.active());
    });
}

#[test]
fn imp072_typing_on_home_keeps_the_pane_scroll_and_history() {
    with_pane(|owned, ctx| {
        let mut pane = owned.as_pane();
        pane.s.location = Location::Home;
        pane.s.home_page.data.favorites = (0..80)
            .map(|i| oriel_core::favorites::QuickFolder {
                path: format!("D:/test/{i}").into(),
                name: format!("Example {i}"),
            })
            .collect();
        pane.layout(ctx);
        assert!(pane.s.home_page.max_scroll() > 60.);
        pane.s.home_page.scroll = 60.;
        let id = pane.s.id;
        assert!(pane.s.can_search());
        pane.search_text(ctx, "report", false, Instant::now());
        assert!(pane.s.search.is_whole_computer());
        assert_eq!(pane.s.id, id);
        assert_eq!(pane.s.tab_snapshot_for_session().kind, TabKind::Home);
        let first = pane.s.search.generation;
        pane.search_text(ctx, "reports", false, Instant::now());
        assert!(!pane.s.search.accepts(first));
        assert!(pane.s.search.is_whole_computer());
        pane.search_text(ctx, "", false, Instant::now());
        assert_eq!(pane.s.location, Location::Home);
        assert_eq!(pane.s.home_page.scroll, 60.);
        assert_eq!(pane.s.navigation.current, Path::new(FOLDER_BELOW));
        assert!(pane.s.search.token.is_cancelled());
    });
}

#[test]
fn imp072_returning_home_closes_the_results_filter_bar() {
    with_pane(|owned, ctx| {
        let mut pane = owned.as_pane();
        pane.s.location = Location::Home;
        pane.search_text(ctx, "notes", false, Instant::now());
        pane.toggle_filter_bar(ctx);
        assert!(pane.s.filter_bar.open);
        pane.search_text(ctx, "", false, Instant::now());
        assert_eq!(pane.s.location, Location::Home);
        assert!(!pane.s.filter_bar.open);
        assert_eq!(pane.s.filter_bar.focus, Some(false));
    });
}

#[test]
fn imp072_returning_to_an_interrupted_pane_resumes_and_escape_restores_home() {
    with_pane(|owned, ctx| {
        let mut pane = owned.as_pane();
        pane.s.location = Location::Home;
        pane.s.home.from_bin = true;
        pane.search_text(ctx, "notes", false, Instant::now());
        let run = pane.s.search.run;
        // A completed index walk can still be filtering the next keystroke.
        pane.w.search.active = Some((pane.s.id, run, pane.s.search.token.clone()));
        pane.s.search.done = true;
        pane.search_text(ctx, "notes2", false, Instant::now());
        assert_eq!(pane.s.search.run, run);
        pane.w.search.cancel(pane.s.id);
        pane.pane_activated(ctx, crate::pane::split::PaneFocus::Content);
        assert_ne!(pane.s.search.run, run);
        assert_eq!(pane.s.search.text, "notes2");
        assert!(pane.s.search.is_whole_computer());
        assert!(pane.browse_key(ctx, "Esc".parse().unwrap()));
        assert_eq!(pane.s.location, Location::Home);
        assert!(pane.s.home.from_bin);
    });
}

#[test]
fn imp072_back_returns_to_home_and_forward_repeats_the_last_query() {
    use crate::{
        command::Command,
        demo::Slot,
        workspace::{PaneId, Side, Workspace},
    };
    with_pane(|owned, ctx| {
        let mut pane = owned.as_pane();
        pane.s.location = Location::Home;
        pane.s.visible = true;
        ctx.ui.set_workspace(&mut Workspace::Classic {
            left: PaneId(42),
            right: pane.s.id,
            ratio: 0.5,
            active: Side::Right,
        });
        ctx.ui.select(Slot::Left);
        ctx.ui.set_navigation(false, true, true, true);
        let left = ctx.ui.current();
        ctx.ui.select(Slot::Right);
        pane.search_text(ctx, "report", false, Instant::now());
        let run = pane.s.search.run;
        assert_eq!(ctx.ui.button_command(ctx.ui.back), Some(Command::Back));
        assert_eq!(ctx.ui.button_command(ctx.ui.forward), None);
        pane.execute(ctx, &Command::Back, false);
        assert_eq!(pane.s.location, Location::Home);
        assert!(!pane.s.search.active());
        assert_eq!(
            ctx.ui.button_command(ctx.ui.forward),
            Some(Command::Forward)
        );
        pane.execute(ctx, &Command::Forward, false);
        assert!(pane.s.search.is_whole_computer());
        assert_eq!(pane.s.search.text, "report");
        assert_ne!(pane.s.search.run, run);
        pane.cancel_search(ctx, true);
        pane.execute(ctx, &Command::Forward, false);
        assert!(!pane.s.search.active());
        assert_eq!(ctx.ui.button_command(ctx.ui.forward), None);
        assert!(!ctx.ui.tree.get(left.back).unwrap().enabled);
        assert!(ctx.ui.tree.get(left.forward).unwrap().enabled);
        assert!(ctx.ui.tree.get(left.up).unwrap().enabled);
    });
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
