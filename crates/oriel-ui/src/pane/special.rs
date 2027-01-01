//! Pure location transitions and special-page input policy.
use crate::command::Command;
#[cfg(test)]
use crate::command::KeyChord;
use oriel_core::{location::SpecialLocation, view_mode::ViewMode};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Location {
    #[default]
    Folder,
    Home,
    RecycleBin,
    DiskUsage,
}
impl From<SpecialLocation> for Location {
    fn from(value: SpecialLocation) -> Self {
        match value {
            SpecialLocation::Home => Self::Home,
            SpecialLocation::RecycleBin => Self::RecycleBin,
        }
    }
}
impl Location {
    pub fn mode(self) -> Option<ViewMode> {
        match self {
            Self::Folder | Self::DiskUsage => None,
            Self::Home => Some(ViewMode::Home),
            Self::RecycleBin => Some(ViewMode::RecycleBin),
        }
    }
    pub fn address(self) -> Option<&'static str> {
        match self {
            Self::Folder | Self::DiskUsage => None,
            Self::Home => Some(oriel_core::location::HOME_ADDRESS),
            Self::RecycleBin => Some(oriel_core::location::RECYCLE_BIN_ADDRESS),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaveTo {
    FolderView(ViewMode),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Enter(Location),
    Refresh,
    CardKey(u16),
    DiskParent,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Pass,
    Inert,
    Leave(LeaveTo),
    Special(Action),
}
pub fn route_command(location: Location, command: &Command) -> Route {
    if location == Location::Folder {
        return Route::Pass;
    }
    match command {
        // The bin's own filter uses the filter bar (04 § 选择、键盘与过滤).
        Command::ToggleFilterBar if location == Location::RecycleBin => Route::Pass,
        Command::Back if location == Location::Home => Route::Pass,
        Command::Back | Command::Up if location == Location::DiskUsage => {
            Route::Special(Action::DiskParent)
        }
        Command::QuickLook
        | Command::FocusSearch
        | Command::NewMenu
        | Command::SortMenu
        | Command::PaneSortMenu
            if location == Location::DiskUsage =>
        {
            Route::Inert
        }
        Command::Back
        | Command::Forward
        | Command::Up
        | Command::Rename
        | Command::ToggleHidden
        | Command::ToggleExtensions
        | Command::ToggleFilterBar
        | Command::SelectAll
        | Command::EqualizeColumns
        | Command::AutoFitColumns => Route::Inert,
        Command::Refresh => Route::Special(Action::Refresh),
        Command::OpenHome => Route::Special(Action::Enter(Location::Home)),
        Command::OpenRecycleBin => Route::Special(Action::Enter(Location::RecycleBin)),
        Command::SwitchView(digit) => match digit {
            1 => Route::Leave(LeaveTo::FolderView(ViewMode::MillerColumns)),
            2 => Route::Leave(LeaveTo::FolderView(ViewMode::Details)),
            3 => Route::Leave(LeaveTo::FolderView(ViewMode::List)),
            4 => Route::Leave(LeaveTo::FolderView(ViewMode::IconMedium)),
            _ => Route::Inert,
        },
        Command::FocusPath
        | Command::FocusSearch
        | Command::FocusContent
        | Command::Tab(_)
        | Command::CycleRegion(_)
        | Command::SubmitPath
        | Command::NavigatePath(_)
        | Command::OpenActionLog
        | Command::DownloadLink
        | Command::OpenSettings(_)
        | Command::Undo
        | Command::Redo
        | Command::ViewMenu
        | Command::NewMenu
        | Command::SortMenu
        | Command::ToggleFullscreen
        | Command::ToggleSplit
        | Command::PaneSortMenu
        | Command::PaneViewMenu
        | Command::ClosePane
        | Command::NewTab
        | Command::CloseTab
        | Command::CycleTab(_)
        | Command::OpenSelectedTabs
        | Command::NewWindow
        | Command::SaveWorkspace
        | Command::OpenWorkspace
        | Command::ToggleHelp
        | Command::ToggleCommandPalette
        | Command::QuickLook
        | Command::Shelf(_)
        | Command::Setting(_)
        | Command::Unavailable
        | Command::NoAction => Route::Pass,
        Command::PaneCopyPath | Command::TogglePreview | Command::ToggleSidebar => Route::Inert,
        // Edit commands act on folder views only.
        Command::Copy
        | Command::Cut
        | Command::Paste
        | Command::PasteShortcut
        | Command::CopyPath
        | Command::Delete
        | Command::DeletePermanent
        | Command::NewFolder
        | Command::CompressToZip
        | Command::ExtractHere
        | Command::ExtractToFolder
        | Command::Duplicate
        | Command::SelectNone
        | Command::InvertSelection
        | Command::Properties
        | Command::OpenTerminal => Route::Inert,
    }
}
#[cfg(test)]
pub fn route_key(location: Location, key: KeyChord) -> Route {
    if location == Location::Folder {
        return Route::Pass;
    }
    if key.ctrl && !key.alt && !key.shift && key.vk == 0x4c {
        return if location == Location::Home {
            Route::Leave(LeaveTo::FolderView(ViewMode::MillerColumns))
        } else {
            Route::Pass
        };
    }
    if (key.alt && key.vk == 0x44) || (!key.ctrl && !key.alt && key.vk == 0x73) {
        return if location == Location::Home {
            Route::Inert
        } else {
            Route::Pass
        };
    }
    if key.alt && key.vk == 0x25 && location == Location::Home {
        return Route::Pass;
    }
    if key.alt && matches!(key.vk, 0x25..=0x27) {
        return Route::Inert;
    }
    if key.ctrl && !key.alt && !key.shift && (0x31..=0x34).contains(&key.vk) {
        return route_command(location, &Command::SwitchView((key.vk - 0x30) as u8));
    }
    if !key.ctrl && !key.alt && key.vk == 0x74 {
        return Route::Special(Action::Refresh);
    }
    if !key.ctrl && !key.alt && matches!(key.vk, 0x0d | 0x20 | 0x21..=0x28) {
        return Route::Special(Action::CardKey(key.vk));
    }
    // Ctrl+Shift+F: the bin's filter bar (the keymap's ToggleFilterBar).
    if location == Location::RecycleBin && key.ctrl && key.shift && !key.alt && key.vk == 0x46 {
        return Route::Pass;
    }
    // Tab / F6 / Shift+F6 cycle focus regions; Alt combinations reach the keymap.
    if key.vk == 9 || (key.vk == 0x75 && !key.ctrl) || key.alt {
        Route::Pass
    } else {
        Route::Inert
    }
}
pub fn wheel_inert(location: Location, ctrl: bool) -> bool {
    ctrl && location != Location::Folder
}
#[cfg(test)]
pub fn route_focused_key(location: Location, key: KeyChord, content_focused: bool) -> Route {
    match route_key(location, key) {
        Route::Special(Action::CardKey(_)) if !content_focused => Route::Pass,
        route => route,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn chord(ctrl: bool, alt: bool, shift: bool, vk: u16) -> KeyChord {
        KeyChord {
            ctrl,
            alt,
            shift,
            vk,
        }
    }
    #[test]
    fn f6_and_tab_cycle_regions_and_the_bin_keeps_its_filter_bar() {
        for location in [Location::Home, Location::RecycleBin] {
            assert_eq!(
                route_key(location, chord(false, false, false, 0x75)),
                Route::Pass
            );
            assert_eq!(
                route_key(location, chord(false, false, true, 0x75)),
                Route::Pass
            );
            assert_eq!(
                route_key(location, chord(false, false, false, 9)),
                Route::Pass
            );
        }
        assert_eq!(
            route_key(Location::RecycleBin, chord(true, false, true, 0x46)),
            Route::Pass
        );
        assert_eq!(
            route_key(Location::Home, chord(true, false, true, 0x46)),
            Route::Inert
        );
        assert_eq!(
            route_command(Location::RecycleBin, &Command::ToggleFilterBar),
            Route::Pass
        );
        assert_eq!(
            route_command(Location::Home, &Command::ToggleFilterBar),
            Route::Inert
        );
    }
    use crate::command::Command;
    #[test]
    fn home_routes_back_to_the_underlying_location() {
        assert_eq!(route_command(Location::Home, &Command::Back), Route::Pass);
        assert_eq!(
            route_key(Location::Home, chord(false, true, false, 0x25)),
            Route::Pass
        );
        assert_eq!(
            route_command(Location::RecycleBin, &Command::Back),
            Route::Inert
        );
    }
    #[test]
    fn other_navigation_and_folder_operations_are_inert_in_both_locations() {
        for location in [Location::Home, Location::RecycleBin] {
            for command in [
                Command::Forward,
                Command::Up,
                Command::Rename,
                Command::ToggleHidden,
                Command::ToggleExtensions,
            ] {
                assert_eq!(route_command(location, &command), Route::Inert);
            }
            for digit in 1..=4 {
                assert!(matches!(
                    route_command(location, &Command::SwitchView(digit)),
                    Route::Leave(_)
                ));
            }
            assert_eq!(
                route_command(location, &Command::Refresh),
                Route::Special(Action::Refresh)
            );
            for command in [
                Command::ViewMenu,
                Command::OpenActionLog,
                Command::NavigatePath("home".into()),
                Command::FocusPath,
                Command::FocusContent,
                Command::SubmitPath,
                Command::Tab(false),
                Command::CycleRegion(true),
            ] {
                assert_eq!(route_command(location, &command), Route::Pass);
            }
            assert_eq!(
                route_command(location, &Command::OpenHome),
                Route::Special(Action::Enter(Location::Home))
            );
            assert_eq!(
                route_command(location, &Command::OpenRecycleBin),
                Route::Special(Action::Enter(Location::RecycleBin))
            );
        }
    }
    #[test]
    fn keys_address_edit_and_wheel_cannot_mutate_the_hidden_folder() {
        let key = |s: &str| s.parse().unwrap();
        assert_eq!(
            route_key(Location::Home, key("Ctrl+L")),
            Route::Leave(LeaveTo::FolderView(ViewMode::MillerColumns))
        );
        for s in ["Alt+D", "F4", "Alt+Right", "Alt+Up", "F2", "Ctrl+H", "A"] {
            assert_eq!(route_key(Location::Home, key(s)), Route::Inert, "{s}");
        }
        for s in ["Ctrl+L", "Alt+D", "F4"] {
            assert_eq!(route_key(Location::RecycleBin, key(s)), Route::Pass);
        }
        for l in [Location::Home, Location::RecycleBin] {
            assert!(wheel_inert(l, true));
            for (digit, mode) in [
                (1, ViewMode::MillerColumns),
                (2, ViewMode::Details),
                (3, ViewMode::List),
                (4, ViewMode::IconMedium),
            ] {
                let chord = KeyChord {
                    ctrl: true,
                    alt: false,
                    shift: false,
                    vk: 0x30 + digit,
                };
                assert_eq!(route_key(l, chord), Route::Leave(LeaveTo::FolderView(mode)));
                assert_eq!(
                    route_command(l, &Command::SwitchView(digit as u8)),
                    Route::Leave(LeaveTo::FolderView(mode))
                );
            }
            assert_eq!(route_command(l, &Command::SwitchView(9)), Route::Inert);
            assert_eq!(route_key(l, key("F5")), Route::Special(Action::Refresh));
        }
        assert!(!wheel_inert(Location::Folder, true));
    }
    #[test]
    fn card_keys_do_not_steal_toolbar_button_activation() {
        for location in [Location::Home, Location::RecycleBin] {
            for key in ["Enter", "Space", "Left", "Down"] {
                let chord = key.parse().unwrap();
                assert_eq!(route_focused_key(location, chord, false), Route::Pass);
                assert_eq!(
                    route_focused_key(location, chord, true),
                    Route::Special(Action::CardKey(chord.vk))
                );
            }
            assert_eq!(
                route_focused_key(location, "F2".parse().unwrap(), false),
                Route::Inert
            );
        }
    }
}
