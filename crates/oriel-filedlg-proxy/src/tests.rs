use super::*;
use std::rc::Rc;

#[implement(IFileDialogEvents)]
struct Sink(Rc<Cell<bool>>);
impl IFileDialogEvents_Impl for Sink_Impl {
    fn OnFileOk(&self, _pfd: Option<&IFileDialog>) -> Result<()> {
        let dialog = _pfd.ok_or(E_POINTER)?;
        // SAFETY: callback is running on the dialog STA and the result is already published.
        let _ = unsafe { dialog.GetResult() }?;
        self.0.set(true);
        Ok(())
    }
    fn OnFolderChanging(
        &self,
        _pfd: Option<&IFileDialog>,
        _psifolder: Option<&IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn OnFolderChange(&self, _pfd: Option<&IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnSelectionChange(&self, _pfd: Option<&IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnShareViolation(
        &self,
        _pfd: Option<&IFileDialog>,
        _psi: Option<&IShellItem>,
    ) -> Result<FDE_SHAREVIOLATION_RESPONSE> {
        Ok(FDESVR_DEFAULT)
    }
    fn OnTypeChange(&self, _pfd: Option<&IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnOverwrite(
        &self,
        _pfd: Option<&IFileDialog>,
        _psi: Option<&IShellItem>,
    ) -> Result<FDE_OVERWRITE_RESPONSE> {
        Ok(FDEOR_DEFAULT)
    }
}

/// Replies to `OnFileOk` with a fixed code, like Chromium's second sink that returns E_NOTIMPL.
#[implement(IFileDialogEvents)]
struct Reply {
    code: HRESULT,
    calls: Rc<Cell<u32>>,
}
impl IFileDialogEvents_Impl for Reply_Impl {
    fn OnFileOk(&self, _pfd: Option<&IFileDialog>) -> Result<()> {
        self.calls.set(self.calls.get() + 1);
        // HRESULT::ok() would turn S_FALSE into S_OK before the COM stub sees it.
        if self.code == S_OK {
            Ok(())
        } else {
            Err(Error::from_hresult(self.code))
        }
    }
    fn OnFolderChanging(
        &self,
        _pfd: Option<&IFileDialog>,
        _psifolder: Option<&IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn OnFolderChange(&self, _pfd: Option<&IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnSelectionChange(&self, _pfd: Option<&IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnShareViolation(
        &self,
        _pfd: Option<&IFileDialog>,
        _psi: Option<&IShellItem>,
    ) -> Result<FDE_SHAREVIOLATION_RESPONSE> {
        Ok(FDESVR_DEFAULT)
    }
    fn OnTypeChange(&self, _pfd: Option<&IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnOverwrite(
        &self,
        _pfd: Option<&IFileDialog>,
        _psi: Option<&IShellItem>,
    ) -> Result<FDE_OVERWRITE_RESPONSE> {
        Ok(FDEOR_DEFAULT)
    }
}
fn reply(code: HRESULT) -> (IFileDialogEvents, Rc<Cell<u32>>) {
    let calls = Rc::new(Cell::new(0));
    let sink = Reply {
        code,
        calls: calls.clone(),
    };
    (sink.into(), calls)
}

struct Sta;
impl Sta {
    fn init() -> Self {
        // SAFETY: each test uses COM on its own test thread and balances successful init.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .unwrap();
        Self
    }
}
impl Drop for Sta {
    fn drop(&mut self) {
        // SAFETY: scoped to this thread, after all COM references drop.
        unsafe { CoUninitialize() }
    }
}
fn create<T: Interface>(clsid: &GUID) -> Result<T> {
    let mut raw = std::ptr::null_mut();
    // SAFETY: output is writable and the returned factory owns one reference on this STA.
    unsafe {
        DllGetClassObject(clsid, &IClassFactory::IID, &mut raw).ok()?;
        IClassFactory::from_raw(raw).CreateInstance(None)
    }
}
fn answer(reply: PickerResponse) {
    transport::REPLY.with(|v| v.set(Some(reply)));
}
fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn nonexistent_save_result_and_callback() -> Result<()> {
    let _sta = Sta::init();
    let path = fixture().join("未创建 📄.pdf");
    assert!(!path.exists());
    let dialog: IFileSaveDialog = create(&ORIEL_SAVE)?;
    let called = Rc::new(Cell::new(false));
    let sink: IFileDialogEvents = Sink(called.clone()).into();
    // SAFETY: live STA objects and static wide strings, no GUI launched by test transport.
    unsafe {
        dialog.SetFileTypes(&[
            Common::COMDLG_FILTERSPEC {
                pszName: w!("Text"),
                pszSpec: w!("*.txt"),
            },
            Common::COMDLG_FILTERSPEC {
                pszName: w!("PDF"),
                pszSpec: w!("*.pdf"),
            },
        ])?;
        dialog.SetTitle(w!("Save report"))?;
        dialog.SetFileName(w!("report"))?;
        dialog.SetDefaultExtension(w!("txt"))?;
        let cookie = dialog.Advise(&sink)?;
        answer(PickerResponse::Accepted {
            paths: vec![path.clone()],
            file_type_index: 2,
        });
        dialog.Show(None)?;
        assert!(called.get());
        let request = transport::REQUEST.with(Cell::take).unwrap();
        assert_eq!(request.mode, PickerMode::Save);
        assert_eq!(request.file_types[1].spec, "*.pdf");
        assert_eq!(request.title.as_deref(), Some("Save report"));
        assert_eq!(request.default_ext.as_deref(), Some("txt"));
        assert_eq!(request.initial_file_name, "report");
        assert_eq!(items::path(&dialog.GetResult()?)?, path);
        assert_eq!(
            items::take_string(dialog.GetFileName()?),
            OsString::from("未创建 📄.pdf")
        );
        assert_eq!(dialog.GetFileTypeIndex()?, 2);
        assert_eq!(items::path(&dialog.GetFolder()?)?, fixture());
        dialog.Unadvise(cookie)?;
        assert!(!path.exists());
    }
    Ok(())
}

#[test]
fn single_and_folder_requests_preserve_labels_and_initial_location() -> Result<()> {
    let _sta = Sta::init();
    let dir = items::item(&fixture(), false)?;
    #[cfg(not(feature = "release"))]
    let root = oriel_core::test_root::TestDir::new("picker-tests", "proxy");
    #[cfg(not(feature = "release"))]
    let hidden = {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN};
        let parent = root.path().join("AppData");
        let target = parent.join("Local").join("browser-extension");
        std::fs::create_dir_all(&target).unwrap();
        // SAFETY: a terminated path inside our synthetic fixture.
        unsafe { SetFileAttributesW(&HSTRING::from(parent.as_os_str()), FILE_ATTRIBUTE_HIDDEN) }?;
        target
    };
    for (mode, path) in [
        (PickerMode::OpenSingle, fixture().join("Cargo.toml")),
        (PickerMode::PickFolders, fixture()),
        #[cfg(not(feature = "release"))]
        (PickerMode::PickFolders, hidden),
    ] {
        let dialog: IFileOpenDialog = create(&ORIEL_OPEN)?;
        // SAFETY: native objects never leave this STA and label strings have static storage.
        unsafe {
            if mode == PickerMode::PickFolders {
                dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS)?;
            }
            dialog.SetFolder(&dir)?;
            dialog.SetOkButtonLabel(w!("Choose"))?;
            dialog.SetFileNameLabel(w!("Target"))?;
            answer(PickerResponse::Accepted {
                paths: vec![path.clone()],
                file_type_index: 1,
            });
            dialog.Show(None)?;
            let request = transport::REQUEST.with(Cell::take).unwrap();
            assert_eq!(request.mode, mode);
            assert_eq!(request.initial_folder, Some(fixture()));
            assert_eq!(request.ok_label.as_deref(), Some("Choose"));
            assert_eq!(request.file_name_label.as_deref(), Some("Target"));
            assert_eq!(items::path(&dialog.GetResult()?)?, path);
            assert_eq!(items::path(&dialog.GetCurrentSelection()?)?, path);
            assert_eq!(dialog.GetSelectedItems()?.GetCount()?, 1);
            if mode == PickerMode::PickFolders {
                assert_ne!(request.options & FOS_PICKFOLDERS.0, 0);
                assert_eq!(items::path(&dialog.GetFolder()?)?, path.parent().unwrap());
                assert_eq!(
                    items::take_string(dialog.GetFileName()?),
                    path.file_name().unwrap()
                );
                for array in [dialog.GetResults()?, dialog.GetSelectedItems()?] {
                    assert_eq!(array.GetCount()?, 1);
                    let item = array.GetItemAt(0)?;
                    let display = items::take_string(item.GetDisplayName(SIGDN_FILESYSPATH)?);
                    assert_eq!(PathBuf::from(display), path);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn failed_transport_or_invalid_selection_delegates() -> Result<()> {
    let _sta = Sta::init();
    let dialog: IFileOpenDialog = create(&ORIEL_OPEN)?;
    // SAFETY: test transport never invokes a GUI and fallback returns a distinct sentinel.
    unsafe {
        assert_eq!(dialog.Show(None).unwrap_err().code(), E_NOTIMPL);
        answer(PickerResponse::Accepted {
            paths: vec![],
            file_type_index: 1,
        });
        assert_eq!(dialog.Show(None).unwrap_err().code(), E_NOTIMPL);
        assert!(dialog.GetResult().is_err());
    }
    Ok(())
}

/// Shows one dialog of `mode` with the given `OnFileOk` replies registered in this order.
/// Check both the return code and the results visible to the caller.
fn show_with_replies(
    mode: PickerMode,
    codes: &[HRESULT],
    path: &Path,
    expected: HRESULT,
) -> Result<()> {
    let sinks: Vec<_> = codes.iter().map(|&code| reply(code)).collect();
    // SAFETY: all shell objects stay on the test STA. The test transport opens no window.
    unsafe {
        let (dialog, open): (IFileDialog, Option<IFileOpenDialog>) = if mode == PickerMode::Save {
            (create::<IFileSaveDialog>(&ORIEL_SAVE)?.cast()?, None)
        } else {
            let open: IFileOpenDialog = create(&ORIEL_OPEN)?;
            if mode == PickerMode::PickFolders {
                open.SetOptions(open.GetOptions()? | FOS_PICKFOLDERS)?;
            }
            (open.cast()?, Some(open))
        };
        for (sink, _) in &sinks {
            dialog.Advise(sink)?;
        }
        answer(PickerResponse::Accepted {
            paths: vec![path.to_owned()],
            file_type_index: 1,
        });
        let shown = dialog.Show(None);
        let request = transport::REQUEST.with(Cell::take).unwrap();
        assert_eq!(request.mode, mode);
        assert_eq!(shown, expected.ok(), "{mode:?} {codes:?}");
        if shown.is_err() {
            assert!(dialog.GetResult().is_err());
            if let Some(open) = &open {
                assert!(open.GetResults().is_err());
            }
            return Ok(());
        }
        for (_, calls) in sinks {
            assert_eq!(calls.get(), 1, "every sink is asked once");
        }
        assert_eq!(items::path(&dialog.GetResult()?)?, path);
        if let Some(open) = &open {
            let array = open.GetResults()?;
            assert_eq!(array.GetCount()?, 1);
            assert_eq!(items::path(&array.GetItemAt(0)?)?, path);
        }
        Ok(())
    }
}

#[test]
fn not_implemented_on_file_ok_accepts_like_the_system_dialog() -> Result<()> {
    let _sta = Sta::init();
    for (mode, path) in [
        (PickerMode::PickFolders, fixture()),
        (PickerMode::OpenSingle, fixture().join("Cargo.toml")),
        (PickerMode::Save, fixture().join("未创建.txt")),
    ] {
        for codes in [[E_NOTIMPL, S_OK], [S_OK, E_NOTIMPL]] {
            show_with_replies(mode, &codes, &path, S_OK)?;
        }
    }
    Ok(())
}

#[test]
fn other_on_file_ok_replies_still_reject_the_result() -> Result<()> {
    let _sta = Sta::init();
    for (mode, path) in [
        (PickerMode::PickFolders, fixture()),
        (PickerMode::OpenSingle, fixture().join("Cargo.toml")),
        (PickerMode::Save, fixture().join("未创建.txt")),
    ] {
        for (code, error) in [(S_FALSE, ERROR_CANCELLED.to_hresult()), (E_FAIL, E_FAIL)] {
            for codes in [&[code][..], &[S_OK, code], &[E_NOTIMPL, code]] {
                show_with_replies(mode, codes, &path, error)?;
            }
        }
    }
    Ok(())
}

#[test]
fn open_multi_results_and_cancel_reset_state() -> Result<()> {
    let _sta = Sta::init();
    let dialog: IFileOpenDialog = create(&ORIEL_OPEN)?;
    let paths = vec![fixture().join("Cargo.toml"), fixture().join(r"src\lib.rs")];
    // SAFETY: all returned shell objects remain on the test STA.
    unsafe {
        dialog.SetOptions(dialog.GetOptions()? | FOS_ALLOWMULTISELECT)?;
        answer(PickerResponse::Accepted {
            paths: paths.clone(),
            file_type_index: 1,
        });
        dialog.Show(None)?;
        let results = dialog.GetResults()?;
        assert_eq!(results.GetCount()?, 2);
        for (i, p) in paths.iter().enumerate() {
            assert_eq!(&items::path(&results.GetItemAt(i as u32)?)?, p);
        }
        answer(PickerResponse::Cancelled);
        assert_eq!(
            dialog.Show(None).unwrap_err().code(),
            ERROR_CANCELLED.to_hresult()
        );
        assert!(dialog.GetResults().is_err());
    }
    Ok(())
}

#[test]
fn customize_and_native_handoff() -> Result<()> {
    let _sta = Sta::init();
    let dialog: IFileOpenDialog = create(&ORIEL_OPEN)?;
    let controls: IFileDialogCustomize = dialog.cast()?;
    // SAFETY: all controls are accessed on their creating STA and native Show is stubbed.
    unsafe {
        controls.AddCheckButton(101, w!("Check"), true)?;
        assert!(controls.GetCheckButtonState(101)?.as_bool());
        dialog.SetFileTypes(&[
            Common::COMDLG_FILTERSPEC {
                pszName: w!("Text"),
                pszSpec: w!("*.txt"),
            },
            Common::COMDLG_FILTERSPEC {
                pszName: w!("Rust"),
                pszSpec: w!("*.rs"),
            },
        ])?;
        answer(PickerResponse::FallbackToNative {
            folder: Some(fixture()),
            file_name: "test.rs".into(),
            file_type_index: 2,
        });
        assert_eq!(dialog.Show(None).unwrap_err().code(), E_NOTIMPL);
        assert_eq!(dialog.GetFileTypeIndex()?, 2);
        assert_eq!(
            items::take_string(dialog.GetFileName()?),
            OsString::from("test.rs")
        );
        assert_eq!(items::path(&dialog.GetFolder()?)?, fixture());
    }
    Ok(())
}
#[test]
fn system_clsids_create_direct_comdlg32_proxies_and_reject_unrelated_classes() -> Result<()> {
    let _sta = Sta::init();
    let save: IFileSaveDialog = create(&FileSaveDialog)?;
    let open: IFileOpenDialog = create(&FileOpenDialog)?;
    // SAFETY: created on this STA via direct comdlg32.dll!DllGetClassObject without recursion.
    unsafe {
        save.SetFileName(w!("direct.txt"))?;
        let _ = open.GetOptions()?;
    }
    let unrelated = GUID::from_u128(0xdeadbeef_0000_4000_8000_000000000001);
    let mut out = std::ptr::null_mut();
    // SAFETY: output is initialized and null pointers are explicitly checked by the export.
    unsafe {
        assert_eq!(
            DllGetClassObject(&unrelated, &IClassFactory::IID, &mut out),
            CLASS_E_CLASSNOTAVAILABLE
        );
        assert!(out.is_null());
        assert_eq!(
            DllGetClassObject(&ORIEL_OPEN, &IClassFactory::IID, std::ptr::null_mut()),
            E_POINTER
        );
    }
    Ok(())
}

#[test]
fn self_heal_removes_only_owned_clsid_keys_in_isolated_root() {
    use windows::Win32::System::Registry::*;
    let root = format!(
        r"Software\OrielFolderDevTest\proxy-heal-{}",
        std::process::id()
    );
    let save_leaf = HSTRING::from(format!(
        r"{root}\CLSID\{CLSID_FILE_SAVE_DIALOG_STR}\InProcServer32"
    ));
    let open_leaf = HSTRING::from(format!(
        r"{root}\CLSID\{CLSID_FILE_OPEN_DIALOG_STR}\InProcServer32"
    ));
    let owned_dll = format!(r"D:\apps\{}", transport::ipc::proxy_name());
    // SAFETY: isolated HKCU\Software\OrielFolderDevTest subkeys only.
    unsafe {
        let mut hk = HKEY::default();
        assert_eq!(
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &save_leaf,
                0,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut hk,
                None,
            ),
            ERROR_SUCCESS
        );
        let bytes: Vec<u8> = owned_dll
            .encode_utf16()
            .chain(Some(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(
            RegSetValueExW(hk, PCWSTR::null(), 0, REG_SZ, Some(&bytes)),
            ERROR_SUCCESS
        );
        let _ = RegCloseKey(hk);

        // Foreign second slot must NOT be deleted by self-heal!
        let mut hk2 = HKEY::default();
        assert_eq!(
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &open_leaf,
                0,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut hk2,
                None,
            ),
            ERROR_SUCCESS
        );
        let foreign: Vec<u8> = r"D:\other\foreign.dll"
            .encode_utf16()
            .chain(Some(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(
            RegSetValueExW(hk2, PCWSTR::null(), 0, REG_SZ, Some(&foreign)),
            ERROR_SUCCESS
        );
        let _ = RegCloseKey(hk2);

        assert!(!transport::ipc::self_heal_clsid_under(r"Software\Classes"));
        assert!(transport::ipc::self_heal_clsid_under(&root));

        let mut probe = HKEY::default();
        assert_ne!(
            RegOpenKeyExW(HKEY_CURRENT_USER, &save_leaf, 0, KEY_READ, &mut probe),
            ERROR_SUCCESS
        );
        assert_eq!(
            RegOpenKeyExW(HKEY_CURRENT_USER, &open_leaf, 0, KEY_READ, &mut probe),
            ERROR_SUCCESS
        );
        let _ = RegCloseKey(probe);

        // Cleanup isolated test keys.
        let _ = RegDeleteKeyW(HKEY_CURRENT_USER, &open_leaf);
        let _ = RegDeleteKeyW(
            HKEY_CURRENT_USER,
            &HSTRING::from(format!(r"{root}\CLSID\{CLSID_FILE_OPEN_DIALOG_STR}")),
        );
        let _ = RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(format!(r"{root}\CLSID")));
        let _ = RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(&root));
    }
}
