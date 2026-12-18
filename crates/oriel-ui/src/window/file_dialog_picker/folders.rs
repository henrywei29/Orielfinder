use super::*;
use oriel_core::{
    favorites::{apply_saved_order, parse_snapshot, QuickFolder},
    identity::{instance_scope, scoped},
};
use std::{ffi::OsString, os::windows::ffi::OsStringExt};

struct Windows {
    scoped: String,
    handles: Vec<HWND>,
}
unsafe extern "system" fn collect(hwnd: HWND, param: LPARAM) -> BOOL {
    let mut class = [0u16; 256];
    // SAFETY: EnumWindows invokes synchronously with the exclusive stack context. Buffer length is supplied by the slice.
    unsafe {
        let windows = &mut *(param.0 as *mut Windows);
        if IsWindowVisible(hwnd).as_bool() {
            let len = GetClassNameW(hwnd, &mut class);
            if let Some(name) = class.get(..len as usize) {
                if name.iter().copied().eq(CURRENT.window_class.encode_utf16())
                    || name.iter().copied().eq(windows.scoped.encode_utf16())
                {
                    windows.handles.push(hwnd);
                }
            }
        }
    }
    TRUE
}

// Query both in-process and peer windows through their existing Listary provider.
// Do not send messages inside EnumWindows or on the picker's STA.
pub(super) fn collect_open_oriel_folders() -> Vec<PathBuf> {
    let Some(name) = CURRENT.registered_messages.first() else {
        return vec![];
    };
    let mut windows = Windows {
        scoped: scoped(CURRENT.window_class, instance_scope().as_deref()),
        handles: vec![],
    };
    // SAFETY: the enum context and the registered message name outlive their calls.
    let (msg, fg) = unsafe {
        let _ = EnumWindows(
            Some(collect),
            LPARAM((&mut windows as *mut Windows) as isize),
        );
        (
            RegisterWindowMessageW(&HSTRING::from(*name)),
            GetForegroundWindow(),
        )
    };
    if msg == 0 {
        return vec![];
    }
    windows.handles.sort_by_key(|&h| h != fg);
    let paths = windows.handles.into_iter().filter_map(|hwnd| {
        let mut child = 0;
        let mut len = 0;
        let mut buffer = vec![0u16; 32768];
        // SAFETY: registered query has no pointers. WM_GETTEXT is system-marshalled,
        // bounded by the supplied slice, and sent only to a verified child.
        unsafe {
            if SendMessageTimeoutW(
                hwnd,
                msg,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                150,
                Some(&mut child),
            )
            .0 == 0
            {
                return None;
            }
            let text = HWND(child as *mut _);
            if !IsChild(hwnd, text).as_bool()
                || SendMessageTimeoutW(
                    text,
                    WM_GETTEXT,
                    WPARAM(buffer.len()),
                    LPARAM(buffer.as_mut_ptr() as isize),
                    SMTO_ABORTIFHUNG,
                    150,
                    Some(&mut len),
                )
                .0 == 0
                || len == 0
            {
                return None;
            }
        }
        Some(PathBuf::from(OsString::from_wide(buffer.get(..len)?)))
    });
    model::unique_dirs(paths, Path::is_dir)
}

#[derive(Clone, PartialEq)]
pub(super) struct Options {
    favorites: bool,
    drives: bool,
    cloud: bool,
    network: bool,
    pub custom: bool,
    pub tags: bool,
    order: String,
}
impl Options {
    pub fn read(s: &Settings) -> Self {
        Self {
            favorites: s.sidebar_show_favorites(),
            drives: s
                .bool_value("SidebarShowLocalDrives")
                .or_else(|| s.bool_value("SidebarShowDrives"))
                .unwrap_or(true),
            cloud: s.get_bool("SidebarShowCloud").unwrap_or(true),
            network: s.get_bool("SidebarShowNetwork").unwrap_or(true),
            custom: s.folder_custom_icons_enabled(),
            tags: s.folder_tags_enabled(),
            order: s.get_string("FavoritesOrderJson").unwrap_or_default(),
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Group {
    Favorite,
    Drive,
    Cloud,
    Network,
}
pub(super) enum SideRow {
    Header(oriel_core::catalogue::Key),
    Link(Group, QuickFolder),
}

fn shortcut(path: PathBuf) -> QuickFolder {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned();
    QuickFolder { path, name }
}

pub(super) fn sidebar(options: &Options, s: &Settings, paths: &AppPaths) -> Vec<SideRow> {
    use oriel_core::catalogue::Key;
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    let mut rows = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut section = |key, kind, items: Vec<QuickFolder>| {
        let mut first = true;
        for item in items {
            if !item.path.is_absolute() || !seen.insert(oriel_core::favorites::path_key(&item.path))
            {
                continue;
            }
            if first {
                rows.push(SideRow::Header(key));
                first = false;
            }
            rows.push(SideRow::Link(kind, item));
        }
    };
    if options.favorites {
        let mut items = favorites::view().items.as_ref().clone();
        if items.is_empty() {
            items = std::fs::read_to_string(paths.favorites_snapshot())
                .ok()
                .and_then(|s| parse_snapshot(&s))
                .unwrap_or_default();
        }
        let order = SettingsStore::new(s, paths.settings()).favorites_order();
        items.extend(order.iter().cloned().map(shortcut));
        items.extend(
            [
                "shell:desktop",
                "shell:downloads",
                "shell:documents",
                "shell:pictures",
            ]
            .into_iter()
            .filter_map(instance::shell_folder)
            .map(shortcut),
        );
        apply_saved_order(&mut items, &order);
        section(Key::Favorites, Group::Favorite, items);
    }
    // SAFETY: read-only mask on the sidebar worker, no handles retained.
    let mask = unsafe { GetLogicalDrives() };
    let roots: Vec<_> = oriel_shell::home::letters_from_mask(mask)
        .into_iter()
        .map(|c| PathBuf::from(format!("{c}:\\")))
        .collect();
    if options.drives || options.network {
        let (network, local): (Vec<_>, Vec<_>) =
            roots.iter().cloned().map(shortcut).partition(|item| {
                // SAFETY: terminated drive root, on the worker. DRIVE_REMOTE is 4.
                unsafe { GetDriveTypeW(&HSTRING::from(item.path.as_os_str())) == 4 }
            });
        if options.drives {
            section(Key::Text_LocalDrives, Group::Drive, local);
        }
        if options.network {
            section(Key::Network, Group::Network, network);
        }
    }
    if options.cloud {
        let cloud = oriel_fs::cloud::detect(&roots, &mut |_, _| {});
        let items = cloud
            .roots
            .iter()
            .map(|root| QuickFolder {
                name: root.label.clone(),
                path: root.path.clone(),
            })
            .collect();
        section(Key::CloudStorage, Group::Cloud, items);
    }
    rows
}
