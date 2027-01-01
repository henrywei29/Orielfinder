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
            Some(oriel_shell::file_dialog_reg::create_dialog()?)
        } else {
            None
        };
        let dialog: IFileDialog = if let Some(save) = &save {
            save.cast()?
        } else {
            let open: IFileOpenDialog = oriel_shell::file_dialog_reg::create_dialog()?;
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

// Use static captions only. Live control text can include paths or commands.
fn setting_name(s: &crate::strings::Strings, key: &str) -> String {
    let caption = match key {
        "DownloadRulesJson" => TextKey::Downloads_Sites,
        "DownloadRulesEnabled" => TextKey::Downloads_Organize,
        "DownloadTakeover" => TextKey::Downloads_Takeover,
        "DownloadTakeoverExcludedJson" => TextKey::Downloads_LeftToBrowser,
        "DownloadHistoryDays" => TextKey::Downloads_Retention,
        "DownloaderMaxActive" => TextKey::Downloader_Concurrent,
        "DownloaderSpeedLimit" => TextKey::Downloader_Limit,
        "Language" => TextKey::Settings_Language,
        "DefaultViewMode" => TextKey::Settings_DefaultView,
        "autoFitColumnWidth" => TextKey::Settings_AutoFit,
        "millerFolderOpenAlignment" => TextKey::Settings_FolderAlignment,
        "MultiPaneLayoutMode" => TextKey::Settings_Layout,
        "Tab1StartupBehavior" => TextKey::Settings_LeftStartup,
        "Tab2StartupBehavior" => TextKey::Settings_RightStartup,
        "DefaultPreviewEnabled" => TextKey::Settings_DefaultPreview,
        "PreviewZoomModifier" => TextKey::Settings_PreviewZoom,
        "ShelfSaveEnabled" => TextKey::Settings_ShelfSave,
        "SkipOfficeTemporaryFilesDuringCopy" => TextKey::Settings_SkipOfficeTemporary,
        "VerifyAfterCopy" => TextKey::Settings_VerifyAfterCopy,
        "MinimizeToTray" => TextKey::Text_MinimizeToTray,
        "StartupShowWindow" => TextKey::Settings_AutostartShow,
        "RememberWindowPosition" => TextKey::Settings_WindowPosition,
        "ProductIcon" => TextKey::Settings_ProductIcon,
        "Theme" => TextKey::Settings_Theme,
        "UseCustomAccent" => TextKey::Settings_CustomAccent,
        "CustomAccentColor" => TextKey::Text_CustomColour,
        "density" => TextKey::Settings_Density,
        "iconFontScale" => TextKey::Settings_IconFontScale,
        "listColumnWidth" => TextKey::Settings_ListColumnWidth,
        "IconPack" => TextKey::Settings_IconPack,
        "FolderCustomIconsEnabled" => TextKey::Settings_FolderCustomIcons,
        "FolderTagsEnabled" => TextKey::Settings_FolderTags,
        "AnimationsEnabled" => TextKey::Settings_Animations,
        "FontFamily" => TextKey::Settings_Font,
        "showHiddenFiles" => TextKey::Settings_ShowHiddenFiles,
        "showFileExtensions" => TextKey::Settings_ShowExtensions,
        "ShowCheckboxes" => TextKey::Settings_Checkboxes,
        "millerClickBehavior" => TextKey::Settings_MillerClick,
        "ZipLegacyCodePage" => TextKey::Settings_ZipEncoding,
        "showThumbnails" => TextKey::Settings_ShowThumbnails,
        "EnableQuickLook" => TextKey::Settings_QuickLook,
        "PreviewShowFolderInfo" => TextKey::Text_PreviewFolderInfo,
        "ConfirmDelete" => TextKey::Settings_ConfirmDelete,
        "UndoHistorySize" => TextKey::Settings_UndoHistory,
        "SidebarCollapsed" => TextKey::Text_CollapseSidebar,
        "SidebarAutoReveal" => TextKey::Settings_SidebarAutoReveal,
        "SidebarShowHome" => TextKey::Settings_SidebarHome,
        "SidebarShowFavorites" => TextKey::Settings_SidebarFavorites,
        "SidebarShowLocalDrives" => TextKey::Settings_SidebarDrives,
        "SidebarShowCloud" => TextKey::Settings_SidebarCloud,
        "SidebarShowNetwork" => TextKey::Settings_SidebarNetwork,
        "SidebarShowRecycleBin" => TextKey::Settings_SidebarRecycleBin,
        "ShowFavoritesTree" => TextKey::Settings_SidebarFavoritesTree,
        "ShelfEnabled" => TextKey::Settings_Shelf,
        "ShowCopilotMenu" => TextKey::Settings_CopilotMenu,
        "ShowContextMenu" => TextKey::Settings_AppContextMenus,
        "KeyBindingsJson" => TextKey::Settings_NavShortcuts,
        "DefaultTerminal" => TextKey::Settings_DefaultTerminal,
        "ShowGitIntegration" => TextKey::Settings_GitIntegration,
        "ShowHexPreview" => TextKey::Settings_HexPreview,
        "ShowFileHash" => TextKey::Settings_FileHash,
        "UseIsolatedThumbnails" => TextKey::Settings_IsolatedThumbs,
        "OnboardingDisabled" => TextKey::Settings_OnboardingDisabled,
        "lastUsedFolderViewMode" => TextKey::Settings_FollowLastView,
        "SearchWindowEnabled" => TextKey::Settings_SearchWindow,
        "SearchWindowShortcut" => TextKey::Settings_SearchWindowShortcut,
        "SearchWindowShortcutMode" => TextKey::Settings_SearchWindowDoubleCtrl,
        "SearchWindowIgnoreFullscreen" => TextKey::Settings_SearchWindowFullScreen,
        "SearchWindowIgnoredProgramsJson" => TextKey::Settings_SearchWindowIgnoredPrograms,
        "SearchWindowWebEnabled" => TextKey::Settings_WebSearch,
        "SearchWindowSuggestions" => TextKey::Settings_SearchSuggestions,
        "SearchWindowCommandsJson" => TextKey::Settings_Commands,
        "SearchWindowActionsJson" => TextKey::Settings_Actions,
        "SearchFiltersJson" => TextKey::Settings_Filters,
        "ExplicitViewGroupBy" => TextKey::GroupBy,
        "UpdateAutoCheck" => TextKey::Settings_UpdateAutoCheck,
        "Tab1StartupPath" | "Tab2StartupPath" | "Tab1StartupViewMode" | "Tab2StartupViewMode" => {
            let panel = if key.starts_with("Tab1") {
                TextKey::Settings_LeftStartup
            } else {
                TextKey::Settings_RightStartup
            };
            let field = if key.ends_with("Path") {
                TextKey::Settings_StartupPathLabel
            } else {
                TextKey::Settings_StartupView
            };
            return format!("{} · {}", s.t(panel), s.t(field));
        }
        "SearchWindowWebJson" => {
            return format!(
                "{} · {}",
                s.t(TextKey::Settings_WebSearch),
                s.t(TextKey::Settings_WebSearchUrl)
            );
        }
        _ => return key.to_owned(),
    };
    s.t(caption).to_owned()
}

pub(super) fn confirmation(
    s: &crate::strings::Strings,
    plan: &core::ImportPlan,
    preview: &ImportPreview,
) -> (String, String) {
    let mut body = s.fmt(
        TextKey::Backup_ConfirmBody,
        &[&preview.keys.len(), &preview.added(), &preview.updated()],
    );
    let mut details = Vec::new();
    if preview.keys.is_empty() && preview.added() + preview.updated() == 0 {
        body = format!("{}\n{body}", s.t(TextKey::Backup_NoChanges));
    } else if !preview.keys.is_empty() {
        let names = preview
            .keys
            .iter()
            .map(|k| setting_name(s, k))
            .collect::<Vec<_>>()
            .join(", ");
        if preview.keys.len() <= 3 {
            body.push_str("\n\n");
            body.push_str(&names);
        } else {
            details.push(names);
        }
    }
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
    (body, details.join("\n\n"))
}

pub(super) fn confirm(owner: HWND, pending: &PendingImport) -> windows::core::Result<bool> {
    let s = language::strings();
    let title = wide(s.t(TextKey::Backup_ConfirmTitle));
    let instruction = wide(s.t(TextKey::Backup_ConfirmHeading));
    let (body, details) = confirmation(s, &pending.plan, &pending.preview);
    let content = wide(&body);
    let details = wide(&details);
    let import = wide(s.t(TextKey::Backup_ConfirmImport));
    let cancel = wide(s.t(TextKey::Backup_ConfirmCancel));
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
