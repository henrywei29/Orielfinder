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
            let picker = Picker::new(hwnd, model, labels, &Settings::default()).unwrap();
            Self {
                picker,
                folder,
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
