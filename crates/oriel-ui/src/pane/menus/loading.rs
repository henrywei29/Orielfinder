//! The Windows menu that is still being built. Windows waits for every extension of a
//! file, and one that does not answer (seen with iCloud) can hold a menu up for half a
//! minute. A second copy of the same menu would only queue behind the first.
use super::ShellTarget;
use std::time::Duration;

/// Most menus are ready before this, so the notice only appears when one is slow.
pub(super) const NOTICE_AFTER: Duration = Duration::from_millis(1000);
/// Warming up more menus in a folder this slow would hold up the user's next menu.
const QUICK_BUILD: Duration = Duration::from_secs(2);

pub(super) struct LoadingMenu {
    pub id: u64,
    pub target: ShellTarget,
    pub extended: bool,
}

impl LoadingMenu {
    pub fn is_for(&self, target: &ShellTarget, extended: bool) -> bool {
        self.target == *target && self.extended == extended
    }
}

/// `build` is the time from the request until the menu was ready to appear.
pub(super) fn may_prewarm(build: Option<Duration>) -> bool {
    build.is_some_and(|build| build < QUICK_BUILD)
}

/// The user moved on, so a menu that is still loading must not pop up any more.
/// A right click and Shift may be another request for the same menu.
pub(crate) fn input_ends_loading(message: u32, key: usize) -> bool {
    use windows::Win32::UI::{
        Input::KeyboardAndMouse::{VK_APPS, VK_CONTROL, VK_F10, VK_MENU, VK_SHIFT},
        WindowsAndMessaging::{
            WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_SYSKEYDOWN, WM_XBUTTONDOWN,
        },
    };
    let asks_for_a_menu = [VK_SHIFT, VK_CONTROL, VK_MENU, VK_APPS, VK_F10]
        .iter()
        .any(|menu_key| menu_key.0 as usize == key);
    match message {
        WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => true,
        WM_KEYDOWN | WM_SYSKEYDOWN => !asks_for_a_menu,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pane::toast::ToastKind, window::marquee_tests::with_pane};
    use std::{path::PathBuf, time::Instant};
    use windows::Win32::UI::WindowsAndMessaging::{
        WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_RBUTTONDOWN,
    };

    const ESC: usize = 0x1B;
    const SHIFT: usize = 0x10;

    fn items(name: &str) -> ShellTarget {
        ShellTarget::Items(vec![PathBuf::from(name)])
    }

    #[test]
    fn only_the_very_same_menu_is_still_loading() {
        let loading = LoadingMenu {
            id: 1,
            target: items(r"C:\a.pdf"),
            extended: false,
        };
        assert!(loading.is_for(&items(r"C:\a.pdf"), false));
        assert!(!loading.is_for(&items(r"C:\a.pdf"), true));
        assert!(!loading.is_for(&items(r"C:\b.pdf"), false));
        assert!(!loading.is_for(&ShellTarget::Background(r"C:\a.pdf".into()), false));
    }

    #[test]
    fn a_click_or_key_ends_the_wait_but_asking_again_does_not() {
        assert!(input_ends_loading(WM_LBUTTONDOWN, 1));
        assert!(input_ends_loading(WM_KEYDOWN, ESC));
        assert!(!input_ends_loading(WM_RBUTTONDOWN, 2));
        assert!(!input_ends_loading(WM_KEYDOWN, SHIFT));
        assert!(!input_ends_loading(WM_MOUSEMOVE, 0));
    }

    fn wait_for_menu(pane: &mut crate::pane::Pane<'_>, id: u64) {
        pane.w.menus.loading = Some(LoadingMenu {
            id,
            target: items(r"C:\a.pdf"),
            extended: false,
        });
    }

    fn notice(pane: &crate::pane::Pane<'_>) -> Option<String> {
        let toast = &pane.w.ops.toast;
        toast.text().map(|(text, _)| text.to_owned())
    }

    fn finish_fading(pane: &mut crate::pane::Pane<'_>) {
        // Past the end of the fade-out, whether or not animations are on.
        let later = Instant::now() + Duration::from_secs(1);
        pane.w.ops.toast.frame(later);
    }

    #[test]
    fn the_notice_appears_only_while_waiting_and_leaves_with_the_menu() {
        with_pane(|owned, ctx| {
            let mut pane = owned.as_pane();
            let loading = pane.s.model.strings.shell_menu_loading();
            pane.shell_menu_notice_tick(ctx);
            assert_eq!(notice(&pane), None, "nothing is loading");

            wait_for_menu(&mut pane, 7);
            pane.shell_menu_notice_tick(ctx);
            assert_eq!(notice(&pane).as_deref(), Some(loading));

            assert!(
                !pane.shell_menu_arrived(ctx, 6),
                "an older menu was replaced"
            );
            assert!(pane.waits_for_shell_menu());
            assert!(pane.shell_menu_arrived(ctx, 7));
            assert!(!pane.waits_for_shell_menu());
            finish_fading(&mut pane);
            assert_eq!(notice(&pane), None);
        });
    }

    #[test]
    fn giving_up_takes_the_notice_away_but_not_another_message() {
        with_pane(|owned, ctx| {
            let mut pane = owned.as_pane();
            wait_for_menu(&mut pane, 7);
            pane.shell_menu_notice_tick(ctx);
            pane.give_up_loading_shell_menu(ctx);
            assert!(!pane.waits_for_shell_menu());
            finish_fading(&mut pane);
            assert_eq!(notice(&pane), None);

            wait_for_menu(&mut pane, 8);
            pane.toast(ctx, "copied", ToastKind::Success, None);
            pane.give_up_loading_shell_menu(ctx);
            finish_fading(&mut pane);
            assert_eq!(notice(&pane).as_deref(), Some("copied"));
        });
    }

    #[test]
    fn a_slow_or_unfinished_menu_does_not_start_a_warm_up() {
        assert!(may_prewarm(Some(Duration::from_millis(600))));
        assert!(!may_prewarm(Some(Duration::from_secs(30))));
        assert!(!may_prewarm(None));
    }
}
