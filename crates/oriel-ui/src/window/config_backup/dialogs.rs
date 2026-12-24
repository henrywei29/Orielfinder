//! Native dialogs belong to the Settings STA, outside its TLS borrow.
//! M9.10 native button ids 350/351; no static comctl32 import or new timer.
use super::*;
use windows::{
    core::{s, w, Interface, HSTRING, PCWSTR},
    Win32::{
        System::{
            Com::*,
            LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW},
        },
        UI::{
            Controls::*,
            Shell::{Common::COMDLG_FILTERSPEC, *},
        },
    },
};

const IMPORT: i32 = 350;
const CANCEL: i32 = 351;
const CLIENT: windows::core::GUID =
    windows::core::GUID::from_u128(0x6feec249_384b_4841_898f_f58cd72fd910);

pub(super) fn pick(owner: HWND, op: Op) -> windows::core::Result<Option<PathBuf>> {
    #[cfg(not(feature = "release"))]
    {
        if op == Op::Import {
            hub::hub_event("backup_import_picker_show", &[]);
        }
        // Cancel before activating COM, including third-party dialog replacements.
        if std::env::var("ORIEL_TEST_CANCEL_BACKUP_PICKER").as_deref() == Ok("1") {
            return Ok(None);
        }
    }
    // SAFETY: the caller's STA owns every COM interface. Strings/filter items
    // outlive each synchronous call; the owner HWND belongs to this thread.
    unsafe {
        let save: Option<IFileSaveDialog> = if op == Op::Export {
            Some(CoCreateInstance(
                &FileSaveDialog,
                None,
                CLSCTX_INPROC_SERVER,
            )?)
        } else {
            None
        };
        let dialog: IFileDialog = if let Some(save) = &save {
            save.cast()?
        } else {
            let open: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            open.cast()?
        };
        dialog.SetClientGuid(&CLIENT)?;
        dialog.SetOptions(
            FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR
                | if save.is_some() {
                    FOS_OVERWRITEPROMPT
                } else {
                    FOS_FILEMUSTEXIST
                },
        )?;
        let computer: IShellItem =
            SHGetKnownFolderItem(&FOLDERID_ComputerFolder, KF_FLAG_DEFAULT, None)?;
        dialog.SetFolder(&computer)?;
        let filter = HSTRING::from(language::strings().t(TextKey::Backup_JsonFilter));
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: PCWSTR(filter.as_ptr()),
            pszSpec: w!("*.json"),
        }])?;
        dialog.SetDefaultExtension(w!("json"))?;
        if save.is_some() {
            dialog.SetFileName(&HSTRING::from(core::suggested_export_name()))?;
        }
        if let Err(e) = dialog.Show(owner) {
            if e.code() == windows::core::HRESULT::from_win32(ERROR_CANCELLED.0) {
                return Ok(None);
            }
            return Err(e);
        }
        let item = dialog.GetResult()?;
        let native = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = native.to_string();
        CoTaskMemFree(Some(native.0 as _));
        Ok(Some(PathBuf::from(path?)))
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
type TaskDialog = unsafe extern "system" fn(
    *const TASKDIALOGCONFIG,
    *mut i32,
    *mut i32,
    *mut BOOL,
) -> windows::core::HRESULT;
pub(super) fn confirm(owner: HWND, plan: &core::ImportPlan) -> windows::core::Result<bool> {
    let s = language::strings();
    let title = wide(s.t(TextKey::Backup_ConfirmTitle));
    let instruction = wide(s.t(TextKey::Backup_ConfirmHeading));
    let content = wide(&oriel_core::catalogue::format_pattern(
        s.t(TextKey::Backup_ConfirmBody),
        &[&plan.prefs.len(), &plan.workspaces.len()],
    ));
    let import = wide(s.t(TextKey::Backup_ConfirmImport));
    let cancel = wide(s.t(TextKey::Backup_ConfirmCancel));
    let mut details = Vec::new();
    if !plan.ignored.is_empty() {
        details.push(oriel_core::catalogue::format_pattern(
            s.t(TextKey::Backup_Ignored),
            &[&plan.ignored.join(", ")],
        ));
    }
    if !plan.adjusted.is_empty() {
        details.push(oriel_core::catalogue::format_pattern(
            s.t(TextKey::Backup_Adjusted),
            &[&plan
                .adjusted
                .iter()
                .map(|a| a.key.as_str())
                .collect::<Vec<_>>()
                .join(", ")],
        ));
    }
    let details = wide(&details.join("\n\n"));
    let show = wide(s.t(TextKey::Backup_ShowDetails));
    let hide = wide(s.t(TextKey::Backup_HideDetails));
    // SAFETY: resolve the v6 export exactly as recycle.rs does. Function type
    // matches the Win32 ABI; all config/button/string storage lives through the
    // modal call. Only this owner is disabled, not the other main-window threads.
    unsafe {
        let module =
            GetModuleHandleW(w!("comctl32.dll")).or_else(|_| LoadLibraryW(w!("comctl32.dll")))?;
        let address = GetProcAddress(module, s!("TaskDialogIndirect"))
            .ok_or_else(windows::core::Error::from_win32)?;
        let call: TaskDialog = std::mem::transmute(address);
        let buttons = [
            TASKDIALOG_BUTTON {
                nButtonID: IMPORT,
                pszButtonText: PCWSTR(import.as_ptr()),
            },
            TASKDIALOG_BUTTON {
                nButtonID: CANCEL,
                pszButtonText: PCWSTR(cancel.as_ptr()),
            },
        ];
        let config = TASKDIALOGCONFIG {
            cbSize: std::mem::size_of::<TASKDIALOGCONFIG>() as u32,
            hwndParent: owner,
            dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_POSITION_RELATIVE_TO_WINDOW,
            pszWindowTitle: PCWSTR(title.as_ptr()),
            pszMainInstruction: PCWSTR(instruction.as_ptr()),
            pszContent: PCWSTR(content.as_ptr()),
            cButtons: buttons.len() as u32,
            pButtons: buttons.as_ptr(),
            nDefaultButton: CANCEL,
            pszExpandedInformation: if details.len() > 1 {
                PCWSTR(details.as_ptr())
            } else {
                PCWSTR::null()
            },
            pszExpandedControlText: PCWSTR(hide.as_ptr()),
            pszCollapsedControlText: PCWSTR(show.as_ptr()),
            ..Default::default()
        };
        let mut selected = 0;
        call(
            &config,
            &mut selected,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
        .ok()?;
        Ok(selected == IMPORT)
    }
}
