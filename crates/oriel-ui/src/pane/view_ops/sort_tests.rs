use super::*;

#[test]
fn user_sort_returns_each_file_view_to_top_even_with_a_selection() {
    crate::window::marquee_tests::with_pane(|owned, ctx| {
        for mode in [
            ViewMode::Details,
            ViewMode::List,
            ViewMode::IconSmall,
            ViewMode::IconMedium,
            ViewMode::IconLarge,
            ViewMode::IconExtraLarge,
            ViewMode::MillerColumns,
        ] {
            let mut pane = owned.as_pane();
            pane.s.views.set_mode(mode);
            pane.s.model.root = r"D:\synthetic".into();
            pane.s.model.set_listing(Arc::new(oriel_fs::FolderListing {
                entries: (0..100)
                    .map(|i| {
                        oriel_fs::Entry::new(format!("file{i}").encode_utf16().collect(), 0, i, 0)
                            .unwrap()
                    })
                    .collect(),
                directory_mtime: 0,
                timings: Default::default(),
            }));
            let root = pane.s.model.root.clone();
            if mode == ViewMode::MillerColumns {
                pane.s
                    .views
                    .miller
                    .show_path(&root, &mut pane.s.model, None, true, false);
            }
            for selected in [false, true] {
                let model = &mut pane.s.model;
                let first = model.indices[0];
                let second = model.indices[1];
                model.selection = Default::default();
                model.selection.focus = Some(first);
                if selected {
                    model.selection.click(&model.indices, first, false, false);
                    model.selection.click(&model.indices, second, false, true);
                }
                let view = pane.s.views.active_mut();
                view.layout(model, [0., 0., 365., 130.], 96, pane.s.metrics);
                view.set_scroll(model, 250.);
                assert!(view.scroll() > 0., "{mode:?}");
                view.wheel(model, 120, false, 3, 0.);
                if mode == ViewMode::Details {
                    view.wheel(model, -120, true, 3, 0.);
                }
                assert!(view.animating(), "{mode:?}");
                pane.apply_user_sort(ctx, UserSort::Header(SortColumn::Name));
                let model_now = &pane.s.model;
                assert_ne!(model_now.indices[0], first, "{mode:?}");
                assert_eq!(pane.s.views.active().scroll(), 0., "{mode:?}");
                assert!(!pane.s.views.active().animating(), "{mode:?}");
                assert_eq!(
                    model_now.selection.focus,
                    Some(if selected {
                        second
                    } else {
                        model_now.indices[0]
                    }),
                    "{mode:?}"
                );
                assert_eq!(model_now.selection.anchor, selected.then_some(first));
                assert_eq!(
                    model_now.selection.selected.len(),
                    if selected { 2 } else { 0 }
                );
                assert_eq!(model_now.selection.selected.contains(&first), selected);
                assert_eq!(model_now.selection.selected.contains(&second), selected);
            }
        }
    });
}

#[test]
fn choosing_a_different_sort_with_the_same_row_order_keeps_scroll() {
    use crate::pane::{context_menu::Cmd, menus::Origin};

    crate::window::marquee_tests::with_pane(|owned, ctx| {
        let mut pane = owned.as_pane();
        pane.s.views.details.set_scroll(&pane.s.model, 280.);
        let scroll = pane.s.views.details.scroll();
        assert!(scroll > 0.);
        let old_rows = pane.s.model.indices.clone();
        pane.menu_command(
            ctx,
            Origin::Toolbar {
                pane: pane.s.id,
                folder: None,
            },
            [0, 0],
            Some(Cmd::Sort(SortColumn::Type)),
        );
        assert_eq!(pane.s.model.effective_order().column, SortColumn::Type);
        assert_eq!(pane.s.model.indices, old_rows);
        assert_eq!(pane.s.views.details.scroll(), scroll);
        assert_eq!(pane.s.user_sort_revision, 0);
    });
}

#[test]
fn downloads_header_and_sort_menu_share_the_viewport_reset() {
    use crate::pane::context_menu::Cmd;
    use crate::views::details::columns::Column;
    use oriel_fs::SortDirection;

    crate::window::marquee_tests::with_pane(|owned, ctx| {
        let mut pane = owned.as_pane();
        let id = pane.s.id;
        let origin = || crate::pane::menus::Origin::Toolbar {
            pane: id,
            folder: None,
        };
        let slot = pane.s.views.sort_slot();
        let normal_order = pane.s.sort.get(slot);
        pane.s.model.root = r"D:\synthetic-downloads".into();
        pane.s.model.set_listing(Arc::new(oriel_fs::FolderListing {
            entries: (0..100)
                .map(|i| {
                    oriel_fs::Entry::new(format!("file{i}").encode_utf16().collect(), 0, 0, i)
                        .unwrap()
                })
                .collect(),
            directory_mtime: 0,
            timings: Default::default(),
        }));
        let root = pane.s.model.root.clone();
        assert!(pane.s.model.set_downloads(&root, Some(&root)));
        pane.s.views.details.set_scroll(&pane.s.model, 300.);

        let rect = pane.s.views.details.body();
        let prefs = pane.s.views.details.prefs();
        let layout = prefs
            .borrow()
            .prefs
            .layout(rect[2] - rect[0], 96, pane.s.metrics.row);
        let point = POINT {
            x: (rect[0] + layout.start(Column::Name) + 40.) as i32,
            y: (rect[1] - pane.s.metrics.row / 2.) as i32,
        };
        pane.pointer_down(ctx, point, 0, false);
        pane.pointer_up(ctx, point);
        assert_eq!(pane.s.model.effective_order().column, SortColumn::Name);
        assert_eq!(pane.s.views.details.scroll(), 0.);
        assert_eq!(pane.s.sort.get(slot), normal_order);

        pane.s.views.details.set_scroll(&pane.s.model, 300.);
        let before = pane.s.views.details.scroll();
        pane.menu_command(ctx, origin(), [0, 0], Some(Cmd::Sort(SortColumn::Name)));
        assert_eq!(pane.s.views.details.scroll(), before);

        pane.menu_command(
            ctx,
            origin(),
            [0, 0],
            Some(Cmd::Direction(SortDirection::Descending)),
        );
        assert_eq!(pane.s.views.details.scroll(), 0.);
        assert_eq!(pane.s.sort.get(slot), normal_order);
    });
}

#[test]
fn background_changes_keep_the_existing_scroll_behavior() {
    crate::window::marquee_tests::with_pane(|owned, ctx| {
        let mut pane = owned.as_pane();
        pane.s.model.root = r"D:\synthetic".into();
        let root = pane.s.model.root.clone();
        let mut entries = pane.s.model.listing.as_ref().unwrap().entries.clone();
        entries.push(oriel_fs::Entry::new("hidden".encode_utf16().collect(), 2, 0, 0).unwrap());
        pane.s.model.sync_listing(
            Arc::new(oriel_fs::FolderListing {
                entries,
                directory_mtime: 0,
                timings: Default::default(),
            }),
            &root,
            &root,
        );
        pane.s.model.set_order(SortOrder {
            column: SortColumn::Type,
            ..SortOrder::default()
        });
        pane.s.model.set_tree_enabled(true);
        pane.s.views.details.set_scroll(&pane.s.model, 300.);
        let scroll = pane.s.views.details.scroll();
        assert!(scroll > 0.);
        pane.s.model.selection.focus = Some(pane.s.model.indices[16]);
        let assert_scroll = |p: &Pane<'_>| {
            assert_eq!(p.s.views.details.scroll(), scroll);
            assert_eq!(p.s.user_sort_revision, 0);
        };

        pane.s.filter_bar.open = true;
        pane.apply_filter_text(ctx, "a");
        assert!(pane.s.model.filtered());
        assert_scroll(&pane);
        pane.apply_filter_text(ctx, "");

        assert!(pane.s.model.set_show_hidden(true));
        pane.ensure_focus_visible();
        assert_scroll(&pane);

        assert!(pane.s.model.type_names_changed());
        pane.s.views.details.refresh(&pane.s.model);
        assert_scroll(&pane);

        pane.s.model.set_folder_size(0, 2048, "2 KB".into());
        pane.s.views.details.refresh(&pane.s.model);
        assert_scroll(&pane);

        let path = pane.s.model.toggle_expanded(0).unwrap();
        let children = Arc::new(oriel_fs::FolderListing {
            entries: vec![oriel_fs::Entry::new(vec![b'x' as u16], 0, 0, 0).unwrap()],
            directory_mtime: 0,
            timings: Default::default(),
        });
        assert!(pane.s.model.tree_loaded(&path, Ok(children)));
        pane.s.views.details.refresh(&pane.s.model);
        assert_scroll(&pane);

        pane.set_grouping(ctx, crate::pane::group::GroupBy::Type);
        assert!(!pane.s.model.groups.is_empty());
        assert_scroll(&pane);

        pane.switch_view(ctx, ViewMode::IconExtraLarge, "test");
        pane.s.views.active_mut().set_scroll(&pane.s.model, 280.);
        let view = pane.s.views.active();
        let icon_scroll = view.scroll();
        assert!(icon_scroll > 0.);
        let visible = view.visible_range(&pane.s.model);
        pane.s.model.selection.focus =
            Some(pane.s.model.indices[visible.start + visible.len() / 2]);
        pane.switch_view(ctx, ViewMode::Details, "test");
        pane.switch_view(ctx, ViewMode::IconExtraLarge, "test");
        assert_eq!(pane.s.views.active().scroll(), icon_scroll);
        assert_eq!(pane.s.user_sort_revision, 0);
    });
}
