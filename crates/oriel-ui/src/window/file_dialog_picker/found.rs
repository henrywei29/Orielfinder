//! A file or folder that the user has found with the search window. The dialog goes there
//! and fills in the name. Only the user confirms it.

use super::*;

pub(in crate::window) struct FoundItem {
    pub path: PathBuf,
    pub is_dir: bool,
}

impl FoundItem {
    /// The folder to go to, and the name for the box below the list.
    fn place(self, mode: PickerMode) -> (PathBuf, Option<String>) {
        let place = match (self.path.parent(), self.path.file_name()) {
            (Some(folder), Some(name)) if !self.is_dir => {
                let name = name.to_string_lossy().into_owned();
                Some((folder.to_owned(), name))
            }
            _ => None,
        };
        match place {
            Some((folder, name)) => (folder, (mode != PickerMode::PickFolders).then_some(name)),
            None => (self.path, None),
        }
    }
}

impl Picker {
    pub(super) fn go_to_found(&mut self, item: FoundItem) {
        if self.mode != Address::Crumbs {
            self.address(Address::Crumbs);
        }
        let (folder, name) = item.place(self.model.req.mode);
        self.load(folder, false);
        self.found_name = name;
    }

    /// Its folder is on the screen now. The list does not show it if it has another type
    /// than the chosen one. Then it is like a name that the user has typed.
    pub(super) fn choose_found(&mut self, name: &str) {
        match self.model.row_named(name) {
            Some(row) => {
                self.select(row, false, false);
                self.scroll_to_row(row);
            }
            None => self.set_name(name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::{file_dialog::FileTypeFilter, test_root::TestDir};
    use std::time::Duration;
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

    const MODES: [PickerMode; 4] = [
        PickerMode::Save,
        PickerMode::OpenSingle,
        PickerMode::OpenMulti,
        PickerMode::PickFolders,
    ];

    /// Belongs to the thread of every dialog. Without it, a test only works as long as
    /// another test has one.
    struct Ole;

    impl Ole {
        fn new() -> Self {
            // SAFETY: balanced by drop on the same thread.
            unsafe { OleInitialize(None) }.unwrap();
            Self
        }
    }

    impl Drop for Ole {
        fn drop(&mut self) {
            // SAFETY: balances the call in new.
            unsafe { OleUninitialize() };
        }
    }

    /// A dialog that is never shown. It starts in a folder with the folder `inside`, which
    /// has the file `report.txt`.
    struct Dialog {
        picker: Picker,
        folder: TestDir,
        bin: Arc<super::super::tests::FakeBin>,
        /// The last field, because fields are dropped in this order.
        _ole: Ole,
    }

    impl Dialog {
        fn new(mode: PickerMode, file_type: &str) -> Self {
            let ole = Ole::new();
            let folder = TestDir::new("picker-tests", "found");
            std::fs::create_dir(folder.path().join("inside")).unwrap();
            std::fs::write(folder.path().join("inside").join("report.txt"), b"").unwrap();
            let request = PickerRequest {
                mode,
                options: 0,
                title: None,
                ok_label: None,
                file_name_label: None,
                initial_folder: Some(folder.path().to_owned()),
                initial_file_name: "draft.txt".into(),
                default_ext: None,
                file_types: vec![FileTypeFilter {
                    label: file_type.into(),
                    spec: file_type.into(),
                }],
                file_type_index: 1,
                owner_hwnd: 0,
            };
            let hwnd = native::create(0, "Picker test").unwrap();
            let model = Model::new(request, PathBuf::new());
            let labels = PickerText::current();
            let mut picker = Picker::new(hwnd, model, labels, &Settings::default()).unwrap();
            let bin = Arc::new(super::super::tests::FakeBin::new());
            picker.shell_ops = bin.clone();
            Self {
                picker,
                folder,
                bin,
                _ole: ole,
            }
        }

        fn inside(&self) -> PathBuf {
            self.folder.path().join("inside")
        }

        fn found(&mut self, path: PathBuf) {
            let is_dir = path.is_dir();
            self.picker.go_to_found(FoundItem { path, is_dir });
        }

        fn wait_for_folder(&mut self) {
            let started = Instant::now();
            while self.picker.pending.is_some() {
                assert!(started.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(2));
                self.picker.receive();
            }
        }

        fn name(&self) -> String {
            edit::text(self.picker.name.hwnd)
        }

        fn selected(&self) -> Vec<PathBuf> {
            let rows = self.picker.model.selected.iter();
            rows.filter_map(|row| self.picker.model.entry_path(*row))
                .collect()
        }
    }

    fn click(picker: &mut Picker, rect: BoxDip) {
        let [x, y] =
            [rect[0] + 2., rect[1] + 2.].map(|v| (v * picker.dpi as f32 / 96.).round() as isize);
        let hwnd = picker.hwnd;
        let msg = |message| MSG {
            hwnd,
            message,
            lParam: LPARAM(x | y << 16),
            ..Default::default()
        };
        picker.pointer(&msg(WM_LBUTTONDOWN)).unwrap();
        picker.pointer(&msg(WM_LBUTTONUP)).unwrap();
    }

    fn key(picker: &mut Picker, hwnd: HWND, vk: VIRTUAL_KEY) {
        assert!(picker.key(&MSG {
            hwnd,
            message: WM_KEYDOWN,
            wParam: WPARAM(vk.0 as usize),
            ..Default::default()
        }));
    }

    fn paste(editor: HWND, text: &str) {
        // SAFETY: hidden, thread-owned EDIT and a terminated string. No clipboard access.
        unsafe { SetWindowTextW(editor, &HSTRING::from(text)) }.unwrap();
    }

    fn settle(picker: &mut Picker) {
        let start = Instant::now();
        while picker.pending.is_some() || picker.confirming.is_some() || picker.changing {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(2));
            picker.receive();
        }
    }

    #[test]
    fn picker_delete_only_recycles_from_list_and_leaves_next_item_unselected() {
        for (mode, delete_folder) in [
            (PickerMode::PickFolders, true),
            (PickerMode::OpenSingle, false),
            (PickerMode::Save, true),
            (PickerMode::Save, false),
        ] {
            let mut dialog = Dialog::new(mode, "*");
            let folder = dialog.folder.path().to_owned();
            let bin = dialog.bin.clone();
            let p = &mut dialog.picker;
            p.resize().unwrap();
            p.settings.set_bool("ConfirmDelete", false);
            let (first, next, after) = if mode == PickerMode::PickFolders {
                std::fs::create_dir(folder.join("next")).unwrap();
                std::fs::create_dir(folder.join("third")).unwrap();
                ("inside", "next", "third")
            } else {
                for file in ["a.txt", "b.txt", "c.txt"] {
                    std::fs::write(folder.join(file), b"sample").unwrap();
                }
                if delete_folder {
                    ("inside", "a.txt", "b.txt")
                } else {
                    ("a.txt", "b.txt", "c.txt")
                }
            };
            p.load(folder.clone(), false);
            settle(p);
            assert!(!p.can_delete() && !p.can_rename());
            let row = p.model.row_named(first).unwrap();
            p.select(row, false, false);
            let name_before = edit::text(p.name.hwnd);
            if mode == PickerMode::Save && delete_folder {
                assert_eq!(name_before, "draft.txt");
            }
            assert!(p.can_delete() && p.can_rename());
            for hwnd in [p.name.hwnd, p.address.hwnd] {
                assert!(!p.key(&MSG {
                    hwnd,
                    message: WM_KEYDOWN,
                    wParam: WPARAM(VK_DELETE.0 as usize),
                    ..Default::default()
                }));
                assert!(!p.changing);
            }
            let rename = p.geo.rename;
            click(p, rename);
            assert_eq!(p.renaming, Some(row));
            assert!(!p.can_delete() && !p.can_rename());
            assert!(!p.key(&MSG {
                hwnd: p.rename.hwnd,
                message: WM_KEYDOWN,
                wParam: WPARAM(VK_DELETE.0 as usize),
                ..Default::default()
            }));
            p.finish_rename(false);

            let hwnd = p.hwnd;
            key(p, hwnd, VK_DELETE);
            assert!(p.changing && !p.can_delete());
            settle(p);
            assert!(bin.contains(first));
            assert!(folder.join(next).exists());
            assert!(p.model.selected.is_empty());
            assert!(!p.can_delete() && !p.can_rename());
            assert_eq!(p.model.focus, Some(row));

            let expected_name = if mode == PickerMode::Save {
                name_before.as_str()
            } else {
                ""
            };
            assert_eq!(edit::text(p.name.hwnd), expected_name);
            if mode == PickerMode::PickFolders {
                assert_eq!(
                    p.model.folder_label(),
                    folder.file_name().unwrap().to_string_lossy()
                );
            }

            let ok = p.geo.ok;
            click(p, ok);
            settle(p);
            match mode {
                PickerMode::PickFolders => assert_eq!(
                    p.response,
                    Some(PickerResponse::Accepted {
                        paths: vec![folder.clone()],
                        file_type_index: 1,
                    })
                ),
                PickerMode::OpenSingle => assert!(p.response.is_none() && p.notice.is_none()),
                PickerMode::Save => assert_eq!(
                    p.response,
                    Some(PickerResponse::Accepted {
                        paths: vec![folder.join(expected_name)],
                        file_type_index: 1,
                    })
                ),
                PickerMode::OpenMulti => unreachable!(),
            }

            // Keyboard focus remained at `row`, so arrow keys continue from there.
            p.response = None;
            key(p, hwnd, VK_DOWN);
            assert_eq!(p.model.selected.len(), 1);
            assert_eq!(
                p.model.entry_path(*p.model.selected.first().unwrap()),
                Some(folder.join(after))
            );
            key(p, hwnd, VK_UP);
            assert_eq!(
                p.model.entry_path(*p.model.selected.first().unwrap()),
                Some(folder.join(next))
            );
        }
    }

    #[test]
    fn picker_delete_confirm_during_deletion_follows_mode_rules() {
        for (mode, delete_folder) in [
            (PickerMode::PickFolders, true),
            (PickerMode::OpenSingle, false),
            (PickerMode::Save, true),
            (PickerMode::Save, false),
        ] {
            let mut dialog = Dialog::new(mode, "*");
            let folder = dialog.folder.path().to_owned();
            let bin = dialog.bin.clone();
            let p = &mut dialog.picker;
            p.resize().unwrap();
            p.settings.set_bool("ConfirmDelete", false);
            let first = if mode == PickerMode::PickFolders {
                std::fs::create_dir(folder.join("next")).unwrap();
                "inside"
            } else {
                for file in ["a.txt", "b.txt"] {
                    std::fs::write(folder.join(file), b"sample").unwrap();
                }
                if delete_folder {
                    "inside"
                } else {
                    "a.txt"
                }
            };
            p.load(folder.clone(), false);
            settle(p);
            let row = p.model.row_named(first).unwrap();
            p.select(row, false, false);
            let name_before = edit::text(p.name.hwnd);
            let hwnd = p.hwnd;
            key(p, hwnd, VK_DELETE);
            assert!(p.changing);
            let ok = p.geo.ok;
            click(p, ok);
            assert!(p.confirm_after_load && p.response.is_none());
            settle(p);
            assert!(bin.contains(first));
            assert!(p.model.selected.is_empty());
            match mode {
                PickerMode::PickFolders => {
                    assert_eq!(edit::text(p.name.hwnd), "");
                    assert_eq!(
                        p.response,
                        Some(PickerResponse::Accepted {
                            paths: vec![folder],
                            file_type_index: 1,
                        })
                    );
                }
                PickerMode::OpenSingle => {
                    assert_eq!(edit::text(p.name.hwnd), "");
                    assert!(p.response.is_none() && p.notice.is_none());
                }
                PickerMode::Save => {
                    assert_eq!(edit::text(p.name.hwnd), name_before);
                    assert_eq!(
                        p.response,
                        Some(PickerResponse::Accepted {
                            paths: vec![folder.join(&name_before)],
                            file_type_index: 1,
                        })
                    );
                }
                PickerMode::OpenMulti => unreachable!(),
            }
        }
    }

    #[test]
    fn picker_delete_last_folder_confirms_current_folder() {
        let mut dialog = Dialog::new(PickerMode::PickFolders, "*");
        let bin = dialog.bin.clone();
        let p = &mut dialog.picker;
        p.resize().unwrap();
        p.settings.set_bool("ConfirmDelete", false);
        p.load(dialog.folder.path().to_owned(), false);
        settle(p);
        p.select(0, false, false);
        let delete = p.geo.delete;
        click(p, delete);
        let ok = p.geo.ok;
        click(p, ok);
        settle(p);
        assert!(bin.contains("inside"));
        assert!(p.model.selected.is_empty() && p.model.focus.is_none());
        assert_eq!(edit::text(p.name.hwnd), "");
        assert_eq!(
            p.response,
            Some(PickerResponse::Accepted {
                paths: vec![dialog.folder.path().to_owned()],
                file_type_index: 1,
            })
        );
    }

    #[test]
    fn picker_delete_partial_refusal_and_navigation() {
        for navigate in [false, true] {
            let mut dialog = Dialog::new(PickerMode::OpenMulti, "*");
            let folder = dialog.folder.path().to_owned();
            for file in ["a.txt", "keep.txt"] {
                std::fs::write(folder.join(file), b"sample").unwrap();
            }
            dialog.bin.refuse(folder.join("keep.txt"));
            let p = &mut dialog.picker;
            p.resize().unwrap();
            p.settings.set_bool("ConfirmDelete", false);
            p.load(folder.clone(), false);
            settle(p);
            p.select(1, false, false);
            p.select(2, true, false);
            assert!(p.can_delete() && !p.can_rename());
            let delete = p.geo.delete;
            click(p, delete);
            if navigate {
                p.load(folder.join("inside"), false);
            }
            settle(p);
            assert!(!folder.join("a.txt").exists());
            assert!(folder.join("keep.txt").is_file());
            assert!(p.notice.as_ref().unwrap().contains('1'));
            if navigate {
                assert_eq!(p.model.folder, folder.join("inside"));
            } else {
                assert!(p.model.selected.is_empty());
                assert_eq!(edit::text(p.name.hwnd), "");
                assert_eq!(p.model.focus, Some(1));
            }
        }
    }

    #[test]
    fn ctrl_click_selected_folder_returns_to_current_directory() {
        let mut dialog = Dialog::new(PickerMode::PickFolders, "*");
        let p = &mut dialog.picker;
        p.load(dialog.folder.path().to_owned(), false);
        settle(p);
        p.select(0, false, false);
        p.select(0, true, false);
        assert!(p.model.selected.is_empty());
        assert!(edit::text(p.name.hwnd).is_empty());
        assert_eq!(p.model.targets("").unwrap(), [dialog.folder.path()]);

        let mut save = Dialog::new(PickerMode::Save, "*");
        let p = &mut save.picker;
        std::fs::write(save.folder.path().join("a.txt"), b"sample").unwrap();
        p.load(save.folder.path().to_owned(), false);
        settle(p);
        p.select(0, false, false);
        p.select(0, true, false);
        assert!(p.model.selected.is_empty());
        assert_eq!(edit::text(p.name.hwnd), "draft.txt");
        p.select(1, false, false);
        assert_eq!(edit::text(p.name.hwnd), "a.txt");
        p.select(1, true, false);
        assert!(p.model.selected.is_empty());
        assert!(edit::text(p.name.hwnd).is_empty());
    }

    #[test]
    fn pasted_folder_takes_priority_over_old_selection_and_pending_listing() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN};
        for hidden in [false, true] {
            let mut dialog = Dialog::new(PickerMode::PickFolders, "*");
            let parent = dialog.folder.path().join("AppData");
            let target = parent.join("Local").join("browser-extension");
            std::fs::create_dir_all(&target).unwrap();
            if hidden {
                // SAFETY: confined to the synthetic fixture, path is terminated.
                unsafe {
                    SetFileAttributesW(&HSTRING::from(parent.as_os_str()), FILE_ATTRIBUTE_HIDDEN)
                }
                .unwrap();
            }
            let picker = &mut dialog.picker;
            picker.resize().unwrap();
            picker.model.req.options = 0x820;
            picker.folders = vec![parent.clone()];
            for selected in [false, true] {
                for address in [false, true] {
                    for action in ["enter", "jump", "ok"] {
                        picker.response = None;
                        picker.load(dialog.folder.path().to_owned(), false);
                        settle(picker);
                        picker.set_name("");
                        if selected {
                            picker.select(picker.model.row_named("inside").unwrap(), false, false);
                        }
                        let editor = if address {
                            picker.address(Address::Path);
                            picker.address.hwnd
                        } else {
                            picker.name.hwnd
                        };
                        paste(editor, target.to_str().unwrap());
                        picker.dispatch(&MSG::default());
                        let geo = &picker.geo;
                        match action {
                            "enter" => key(picker, editor, VK_RETURN),
                            "jump" => click(picker, geo.jump),
                            _ => click(picker, geo.ok),
                        }
                        if action == "jump" {
                            settle(picker);
                            assert!(picker.response.is_none());
                            assert_eq!(picker.model.folder, parent);
                            continue;
                        }
                        if address && action == "enter" {
                            assert!(picker.response.is_none());
                            let ok = picker.geo.ok;
                            click(picker, ok);
                        }
                        settle(picker);
                        assert_eq!(
                            picker.response,
                            Some(PickerResponse::Accepted {
                                paths: vec![target.clone()],
                                file_type_index: 1,
                            }),
                            "address={address}, selected={selected}, action={action}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn failed_address_confirmation_never_returns_the_previous_folder() {
        let mut dialog = Dialog::new(PickerMode::PickFolders, "*");
        let picker = &mut dialog.picker;
        picker.resize().unwrap();
        picker.load(dialog.folder.path().into(), false);
        settle(picker);
        picker.select(0, false, false);
        picker.address(Address::Path);
        paste(picker.address.hwnd, "missing");
        let ok = picker.geo.ok;
        click(picker, ok);
        settle(picker);
        assert!(picker.response.is_none());
        assert!(picker.notice.is_some());
        assert!(!picker.confirm_after_load);
    }

    #[test]
    fn new_folder_is_created_in_place_before_typing() {
        let mut dialog = Dialog::new(PickerMode::PickFolders, "*");
        let picker = &mut dialog.picker;
        picker.resize().unwrap();
        let button = picker.geo.new_folder;
        click(picker, button);
        assert!(picker.mode == Address::Crumbs);
        settle(picker);
        assert_eq!(picker.model.folder, dialog.folder.path());
        let path = dialog.folder.path().join(picker.labels.new_folder);
        assert!(path.is_dir());
        assert_eq!(dialog.selected(), [path]);
    }

    #[test]
    fn inline_folder_edit_esc_numbering_and_confirm_in_each_mode() {
        for mode in MODES {
            let mut dialog = Dialog::new(mode, "*");
            let p = &mut dialog.picker;
            p.resize().unwrap();
            let base = p.labels.new_folder;
            let first = dialog.folder.path().join(base);
            p.new_folder();
            settle(p);
            assert!(p.renaming.is_some());
            let editor = p.rename.hwnd;
            paste(editor, "discard");
            key(p, editor, VK_ESCAPE);
            assert!(first.is_dir());
            assert!(p.renaming.is_none() && p.response.is_none());
            p.new_folder();
            settle(p);
            let second = dialog.folder.path().join(format!("{base} (1)"));
            assert!(second.is_dir());
            paste(editor, "chosen");
            key(p, editor, VK_RETURN);
            settle(p);
            let hwnd = p.hwnd;
            key(p, hwnd, VK_RETURN);
            assert!(p.response.is_none() && p.confirming.is_none());
            p.enter.key_up(VK_RETURN.0);
            let renamed = dialog.folder.path().join("chosen");
            assert!(renamed.is_dir() && !second.exists());
            assert_eq!(
                p.model.focus.and_then(|r| p.model.entry_path(r)),
                Some(renamed.clone())
            );
            if mode == PickerMode::PickFolders {
                let ok = p.geo.ok;
                click(p, ok);
                settle(p);
                assert_eq!(
                    p.response,
                    Some(PickerResponse::Accepted {
                        paths: vec![renamed],
                        file_type_index: 1
                    })
                );
            } else if mode == PickerMode::Save {
                assert_eq!(dialog.name(), "draft.txt");
            }
        }
    }

    #[test]
    fn f2_selects_stem_and_click_commits_but_conflicts_and_invalid_names_do_not() {
        use windows::Win32::UI::Controls::EM_GETSEL;
        for mode in [
            PickerMode::OpenSingle,
            PickerMode::Save,
            PickerMode::OpenMulti,
        ] {
            let mut dialog = Dialog::new(mode, "*");
            let folder = dialog.inside();
            std::fs::write(folder.join("taken.txt"), b"old").unwrap();
            let p = &mut dialog.picker;
            p.resize().unwrap();
            p.load(folder.clone(), false);
            settle(p);
            p.select(p.model.row_named("report.txt").unwrap(), false, false);
            for name in ["taken.txt", "wrong?", "renamed.txt"] {
                let hwnd = p.hwnd;
                key(p, hwnd, VK_F2);
                let editor = p.rename.hwnd;
                assert!(p.renaming.is_some());
                // SAFETY: synchronous scalar query of this dialog's own EDIT.
                let range = unsafe { SendMessageW(editor, EM_GETSEL, WPARAM(0), LPARAM(0)) };
                assert_eq!(range.0, 6 << 16);
                paste(editor, name);
                click(p, [2., 2., 8., 8.]);
                settle(p);
                assert!(p.response.is_none());
                if name != "renamed.txt" {
                    assert!(p.notice.is_some());
                    assert!(folder.join("report.txt").is_file());
                    assert_eq!(std::fs::read(folder.join("taken.txt")).unwrap(), b"old");
                }
            }
            assert!(folder.join("renamed.txt").is_file());
            assert_eq!(dialog.name(), "renamed.txt");
        }
    }

    #[cfg(not(feature = "release"))]
    #[test]
    #[ignore = "Offscreen picker review with synthetic folders"]
    fn picker_review_images() {
        use folders::{Group, SideRow};
        use oriel_core::{catalogue::Key, favorites::QuickFolder};
        let dir = PathBuf::from(std::env::var_os("ORIEL_DOWNLOAD_SHOTS").unwrap());
        std::fs::create_dir_all(&dir).unwrap();
        let mut settings = Settings::default();
        settings.set_string("Language", "zh-Hans");
        language::initialize(&settings);
        for (theme, palette) in [
            ("light", crate::theme::Palette::light(None)),
            ("dark", crate::theme::Palette::dark(None)),
        ] {
            crate::theme::apply(palette, 1);
            let mut dialog = Dialog::new(PickerMode::PickFolders, "*");
            let p = &mut dialog.picker;
            p.resize().unwrap();
            p.model.folder = PathBuf::from(r"D:\工作区\资料");
            p.side.push(SideRow::Header(Key::Favorites));
            for name in ["桌面", "下载", "文档", "图片", "资料"] {
                p.side.push(SideRow::Link(
                    Group::Favorite,
                    QuickFolder {
                        name: name.into(),
                        path: PathBuf::from(r"D:\工作区").join(name),
                    },
                ));
            }
            p.model.replace(
                [
                    "参考资料",
                    "会议记录",
                    "设计稿",
                    "项目文档",
                    p.labels.new_folder,
                ]
                .into_iter()
                .enumerate()
                .map(|(index, name)| {
                    oriel_fs::Entry::unkeyed(
                        &name.encode_utf16().collect::<Vec<_>>(),
                        16,
                        0,
                        134430000000000000 - index as u64 * 864000000000,
                    )
                })
                .collect(),
            );
            p.set_name("");
            for state in ["idle", "selected"] {
                if state == "selected" {
                    p.select(1, false, false);
                }
                let (w, h) = p.client_px;
                p.capture = Some(dir.join(format!("zh-Hans-{theme}-toolbar-{state}-{w}x{h}.bgra")));
                p.paint().unwrap();
            }
            for (state, row) in [("new", 4), ("rename", 1)] {
                p.select(row, false, false);
                p.start_rename();
                assert_eq!(p.renaming, Some(row));
                let (w, h) = p.client_px;
                p.capture = Some(dir.join(format!("zh-Hans-{theme}-picker-{state}-{w}x{h}.bgra")));
                p.paint().unwrap();
                p.finish_rename(false);
            }
        }
    }

    impl Drop for Dialog {
        fn drop(&mut self) {
            self.picker.slot.store(0, Ordering::Release);
            self.picker.g.detach_window_target();
            native::destroy(self.picker.hwnd);
        }
    }

    #[cfg(not(feature = "release"))]
    #[test]
    fn device_loss_preserves_the_open_and_save_dialog_until_repeated_failure() {
        for mode in [PickerMode::OpenSingle, PickerMode::Save] {
            let mut dialog = Dialog::new(mode, "*.txt");
            let file = dialog.inside().join("report.txt");
            dialog.found(file.clone());
            dialog.wait_for_folder();
            let picker = &mut dialog.picker;
            picker.resize().unwrap();
            picker.set_name("edited.txt");
            // SAFETY: the hidden dialog belongs to this test thread.
            let monitor = unsafe { MonitorFromWindow(picker.hwnd, MONITOR_DEFAULTTONEAREST) };
            picker.g.recover(monitor).unwrap();
            picker.paint().unwrap();

            picker.inject_loss = true;
            picker.paint().unwrap();
            assert!(picker.recovery_pending && picker.dirty);
            picker.paint().unwrap();
            assert!(!picker.recovery_pending && !picker.dirty);
            assert!(picker.response.is_none());
            assert_eq!(dialog.picker.model.folder, dialog.inside());
            assert_eq!(dialog.selected(), [file]);
            assert_eq!(dialog.name(), "edited.txt");

            let picker = &mut dialog.picker;
            picker.inject_loss = true;
            picker.paint().unwrap();
            assert!(picker.recovery_pending && picker.response.is_none());
            picker.inject_loss = true;
            picker.paint().unwrap();
            assert_eq!(
                dialog.picker.response,
                Some(PickerResponse::FallbackToNative {
                    folder: Some(dialog.inside()),
                    file_name: "edited.txt".into(),
                    file_type_index: 1,
                })
            );
        }
    }

    #[test]
    fn a_file_is_selected_but_not_confirmed() {
        for mode in MODES {
            let mut dialog = Dialog::new(mode, "*.txt");
            let file = dialog.inside().join("report.txt");
            dialog.found(file.clone());
            dialog.wait_for_folder();

            assert_eq!(dialog.picker.model.folder, dialog.inside(), "{mode:?}");
            assert!(dialog.picker.response.is_none(), "{mode:?}");
            if mode == PickerMode::PickFolders {
                assert_eq!(dialog.name(), "");
                assert!(dialog.selected().is_empty());
            } else {
                assert_eq!(dialog.name(), "report.txt", "{mode:?}");
                assert_eq!(dialog.selected(), [file], "{mode:?}");
            }
        }
    }

    #[test]
    fn in_a_long_list_the_file_can_be_seen() {
        let mut dialog = Dialog::new(PickerMode::OpenSingle, "*.txt");
        for number in 0..100 {
            let name = format!("many {number}.txt");
            std::fs::write(dialog.inside().join(name), b"").unwrap();
        }
        dialog.picker.resize().unwrap();
        dialog.found(dialog.inside().join("report.txt"));
        dialog.wait_for_folder();

        let picker = &dialog.picker;
        let row = picker.model.row_named("report.txt").unwrap();
        let below_the_list_top = row as f32 * picker.geo.row - picker.list_axis.position;
        assert!((0. ..picker.page(false)).contains(&below_the_list_top));
    }

    #[test]
    fn in_a_folder_the_user_goes_on_choosing() {
        for mode in MODES {
            let mut dialog = Dialog::new(mode, "*.txt");
            dialog.found(dialog.inside());
            dialog.wait_for_folder();

            assert_eq!(dialog.picker.model.folder, dialog.inside(), "{mode:?}");
            assert!(dialog.picker.response.is_none() && dialog.selected().is_empty());
            // What is saved keeps the name that it already has.
            let name = if mode == PickerMode::Save {
                "draft.txt"
            } else {
                ""
            };
            assert_eq!(dialog.name(), name, "{mode:?}");
        }
    }

    #[test]
    fn a_drive_is_no_file_in_a_folder() {
        for is_dir in [true, false] {
            let path = PathBuf::from(r"D:\");
            let drive = FoundItem {
                path: path.clone(),
                is_dir,
            };
            assert_eq!(drive.place(PickerMode::OpenSingle), (path, None));
        }
    }

    #[test]
    fn a_file_of_another_type_is_filled_in_like_a_typed_name() {
        let mut dialog = Dialog::new(PickerMode::OpenSingle, "*.png");
        dialog.found(dialog.inside().join("report.txt"));
        dialog.wait_for_folder();
        assert_eq!(dialog.name(), "report.txt");
        assert!(dialog.selected().is_empty());
    }

    #[test]
    fn a_folder_that_is_gone_changes_nothing() {
        let mut dialog = Dialog::new(PickerMode::OpenSingle, "*.txt");
        dialog.found(dialog.folder.path().join("gone").join("report.txt"));
        dialog.wait_for_folder();
        assert_eq!(dialog.picker.model.folder, dialog.folder.path());
        assert_eq!(dialog.name(), "draft.txt");
        assert!(dialog.picker.notice.is_some());
    }

    #[test]
    fn who_goes_somewhere_else_meanwhile_gets_no_file_from_before() {
        let mut dialog = Dialog::new(PickerMode::OpenSingle, "*.txt");
        dialog.found(dialog.inside().join("report.txt"));
        dialog.picker.load(dialog.inside(), false);
        dialog.wait_for_folder();
        assert_eq!(dialog.name(), "");
        assert!(dialog.selected().is_empty());
    }

    /// The user has pressed Enter in the dialog right before.
    #[test]
    fn an_older_confirmation_no_longer_counts() {
        let mut dialog = Dialog::new(PickerMode::OpenSingle, "*.txt");
        let confirmation = dialog.picker.jobs.revision;
        dialog.picker.confirming = Some(confirmation);
        dialog.found(dialog.inside().join("report.txt"));
        let accept = model::Action::Accept(vec![dialog.folder.path().join("draft.txt")], false);
        let send = dialog.picker.jobs.sender();
        send(Update::Confirm(confirmation, accept));
        dialog.wait_for_folder();
        dialog.picker.receive();
        assert!(dialog.picker.response.is_none());
        assert_eq!(dialog.name(), "report.txt");
    }

    #[test]
    fn the_box_for_an_address_closes() {
        let mut dialog = Dialog::new(PickerMode::OpenSingle, "*.txt");
        dialog.picker.mode = Address::Path;
        dialog.found(dialog.inside());
        assert!(dialog.picker.mode == Address::Crumbs);
    }

    #[test]
    fn only_an_open_dialog_takes_what_was_found() {
        let dialog = Dialog::new(PickerMode::OpenSingle, "*.txt");
        let hwnd = dialog.picker.hwnd;
        let item = || FoundItem {
            path: dialog.inside(),
            is_dir: true,
        };
        assert!(!hub::give_to_file_dialog(hwnd, item()));

        // Other windows are in the same list, only to hear about changes.
        let registration = hub::register_picker(hwnd);
        assert!(!hub::is_file_dialog(hwnd));
        assert!(!hub::give_to_file_dialog(hwnd, item()));

        let (sender, taken) = mpsc::channel();
        registration.takes_found_items(move |item| sender.send(item.path).unwrap());
        assert!(hub::is_file_dialog(hwnd));
        assert!(!hub::is_file_dialog(HWND::default()));
        assert!(hub::give_to_file_dialog(hwnd, item()));
        assert_eq!(taken.try_recv().unwrap(), dialog.inside());

        drop(registration);
        assert!(!hub::is_file_dialog(hwnd));
        assert!(!hub::give_to_file_dialog(hwnd, item()));
    }
}
