use super::*;
use registry::{CloseToTray, Kind, Registry, ToolKind};

#[test]
fn close_to_tray_only_hides_the_last_visible_main_window() {
    for setting in [false, true] {
        for available in [false, true] {
            for exiting in [false, true] {
                for kind in [Kind::Main, Kind::Tool(ToolKind::ActionLog)] {
                    for others in [0, 1, 2] {
                        let expected = if (setting, available, exiting, kind, others)
                            == (true, true, false, Kind::Main, 0)
                        {
                            CloseToTray::Hide
                        } else {
                            CloseToTray::Close
                        };
                        assert_eq!(
                            registry::close_to_tray(setting, available, exiting, kind, others),
                            expected
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn reserved_closes_and_hidden_tools_do_not_count_as_other_visible_mains() {
    let mut reg = Registry::<()>::default();
    reg.register(1, 10, 1, true, Kind::Main);
    reg.register(2, 20, 2, false, Kind::Main);
    reg.register(3, 30, 3, false, Kind::Tool(ToolKind::ActionLog));
    reg.register(4, 0, 0, false, Kind::Main);
    assert_eq!(reg.begin_close(2, true, true), CloseToTray::Close);
    assert_eq!(reg.begin_close(1, true, true), CloseToTray::Hide);
    assert!(reg.get(1).unwrap().hidden);
    assert!(reg.get(1).unwrap().primary);
    assert!(!reg.get(1).unwrap().closed);
    reg.set_hidden(1, false);
    assert!(!reg.get(1).unwrap().hidden);
    reg.exiting = true;
    assert_eq!(reg.begin_close(1, true, true), CloseToTray::Close);
}

#[test]
fn startup_mode_falls_back_to_minimized_until_icon_is_available() {
    use tray::{startup_mode, StartupMode::*};
    assert_eq!(startup_mode(true, true), Tray);
    assert_eq!(startup_mode(true, false), Minimized);
    assert_eq!(startup_mode(false, true), Minimized);
    assert_eq!(startup_mode(false, false), Minimized);
}

#[test]
fn version_four_tray_click_shows_once() {
    use windows::Win32::UI::Shell::{NINF_KEY, NIN_SELECT};

    let events = [WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT];
    assert_eq!(
        events
            .into_iter()
            .filter(|&event| tray::is_show_event(event))
            .count(),
        1
    );
    assert!(tray::is_show_event(NIN_SELECT));
    assert!(tray::is_show_event(NIN_SELECT | NINF_KEY));
}

#[test]
fn tray_menu_commands_map_to_show_and_exit() {
    use tray::{menu_action, MenuAction::*};
    assert_eq!(menu_action(1), Some(Show));
    assert_eq!(menu_action(2), Some(Exit));
    assert_eq!(menu_action(0), None);
    assert_eq!(menu_action(3), None);
}
