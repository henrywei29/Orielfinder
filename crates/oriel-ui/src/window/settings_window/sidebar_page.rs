//! Sidebar page: what the sidebar shows, and restoring its standard order.
use super::*;
use crate::controls::{ButtonStyle, Card, CardRow};
use oriel_core::{settings::Settings, sidebar_arrangement};

const SWITCHES: [(&str, &str, TextKey, TextKey); 8] = [
    (
        "sidebar.showHome",
        "SidebarShowHome",
        TextKey::Settings_SidebarHome,
        TextKey::Settings_SidebarHomeDescription,
    ),
    (
        "sidebar.showFavorites",
        "SidebarShowFavorites",
        TextKey::Settings_SidebarFavorites,
        TextKey::Settings_SidebarFavoritesDescription,
    ),
    (
        "sidebar.showLocalDrives",
        "SidebarShowLocalDrives",
        TextKey::Settings_SidebarDrives,
        TextKey::Settings_SidebarDrivesDescription,
    ),
    (
        "sidebar.showCloud",
        "SidebarShowCloud",
        TextKey::Settings_SidebarCloud,
        TextKey::Settings_SidebarCloudDescription,
    ),
    (
        "sidebar.showNetwork",
        "SidebarShowNetwork",
        TextKey::Settings_SidebarNetwork,
        TextKey::Settings_SidebarNetworkDescription,
    ),
    (
        "sidebar.showRecycleBin",
        "SidebarShowRecycleBin",
        TextKey::Settings_SidebarRecycleBin,
        TextKey::Settings_SidebarRecycleBinDescription,
    ),
    (
        "sidebar.showFavoritesTree",
        "ShowFavoritesTree",
        TextKey::Settings_SidebarFavoritesTree,
        TextKey::Settings_SidebarFavoritesTreeDescription,
    ),
    (
        "sidebar.autoReveal",
        "SidebarAutoReveal",
        TextKey::Settings_SidebarAutoReveal,
        TextKey::Settings_SidebarAutoRevealDescription,
    ),
];

const RESTORE: &str = "sidebar.restore";
const PROMPT: &str = "sidebar.restore.prompt";
const CONFIRM: &str = "sidebar.restore.confirm";
const CANCEL: &str = "sidebar.restore.cancel";

/// `confirming`: the user has asked to restore and not answered the prompt yet.
pub(super) fn build(settings: &Settings, confirming: bool) -> Vec<Control> {
    let strings = language::strings();
    let switches = SWITCHES.iter().map(|&(id, key, name, description)| {
        Control::toggle(id, strings.t(name), strings.t(description), key, false)
    });
    let mut controls: Vec<_> = switches.collect();
    let button = |id, caption, style| Control::new(id, strings.t(caption), Kind::Button(style));
    if confirming {
        let text = strings.t(TextKey::Settings_SidebarRestorePrompt);
        let mut prompt = Control::new(
            PROMPT,
            text,
            Kind::Info {
                warning: true,
                closable: false,
                closed: false,
            },
        );
        prompt.tooltip = text.into();
        let restore = TextKey::Settings_SidebarRestoreConfirm;
        controls.extend([
            prompt,
            button(CONFIRM, restore, ButtonStyle::Accent),
            button(CANCEL, TextKey::Cancel, ButtonStyle::Normal),
        ]);
    } else {
        let caption = TextKey::Settings_SidebarRestoreConfirm;
        let mut restore = button(RESTORE, caption, ButtonStyle::Normal);
        restore.row_label = Some(strings.t(TextKey::Settings_SidebarRestore).into());
        restore.enabled = sidebar_arrangement::is_customized(settings);
        controls.push(restore);
    }
    controls
}

pub(super) fn cards(controls: &[Control]) -> Vec<Card> {
    let index = |id: &str| controls.iter().position(|c| c.id == id);
    let prompt = (index(PROMPT), index(CONFIRM), index(CANCEL));
    let (Some(prompt), Some(confirm), Some(cancel)) = prompt else {
        return Vec::new();
    };
    vec![Card::new(prompt).row(CardRow::buttons(vec![confirm, cancel]))]
}

impl State {
    /// Returns whether `id` is one of the buttons for restoring.
    pub(super) fn sidebar_action(&mut self, id: &str) -> bool {
        // A keyboard user who presses Enter twice should not lose the order.
        let (confirming, focus) = match id {
            RESTORE => (true, CANCEL),
            CONFIRM | CANCEL => (false, RESTORE),
            _ => return false,
        };
        if id == CONFIRM {
            self.restore_sidebar_order();
        }
        self.sidebar_confirming = confirming;
        self.rebuild_sidebar_page();
        self.focus_control(focus);
        true
    }

    /// The page asks again after the user went to another one.
    pub(super) fn forget_sidebar_prompt(&mut self) {
        if std::mem::take(&mut self.sidebar_confirming) {
            self.rebuild_sidebar_page();
        }
    }

    fn restore_sidebar_order(&mut self) {
        if let Err(e) = sidebar_arrangement::restore(&self.store) {
            error(&self.diag, &format!("restore sidebar order: {e}"));
        }
        self.settings = self.store.snapshot();
    }

    fn rebuild_sidebar_page(&mut self) {
        let controls = build(&self.settings, self.sidebar_confirming);
        let Some(page) = self.pages[Page::Sidebar as usize].as_mut() else {
            return;
        };
        page.controls = controls;
        self.binding.load(&mut page.controls, &self.settings);
        page.text.clear();
        if self.navigation.page == Page::Sidebar {
            self.layout_scroll();
            self.dirty = true;
        }
    }

    /// Focuses a control of the current page, or the nearest usable one above it.
    pub(super) fn focus_control(&mut self, id: &str) {
        let controls = &self.page().controls;
        let Some(wanted) = controls.iter().position(|c| c.id == id) else {
            return;
        };
        let usable = controls[..=wanted].iter().rposition(Control::focusable);
        self.focus = usable.map_or(Focus::Nav, Focus::Control);
        // The prompt is taller than the button it replaces at the end of the page.
        self.reveal_control(wanted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(controls: &[Control]) -> Vec<&str> {
        let buttons = &controls[SWITCHES.len()..];
        buttons.iter().map(|c| c.id.as_str()).collect()
    }

    #[test]
    fn restoring_is_offered_only_when_the_order_was_changed() {
        let mut settings = Settings::default();
        let controls = build(&settings, false);
        assert_eq!(ids(&controls), [RESTORE]);
        assert!(!controls.last().unwrap().enabled);
        assert!(cards(&controls).is_empty());

        settings.set_string("SidebarDriveOrderJson", r#"["D:\\"]"#);
        assert!(build(&settings, false).last().unwrap().enabled);
    }

    #[test]
    fn the_prompt_replaces_the_button_and_both_answers_can_be_focused() {
        let controls = build(&Settings::default(), true);
        assert_eq!(ids(&controls), [PROMPT, CONFIRM, CANCEL]);
        let usable = controls[SWITCHES.len()..].iter().map(Control::focusable);
        assert_eq!(usable.collect::<Vec<_>>(), [false, true, true]);
        let card = &cards(&controls)[0];
        assert_eq!(controls[card.header].id, PROMPT);
        assert_eq!(card.rows.len(), 1);
    }

    #[test]
    fn every_switch_still_writes_its_own_setting() {
        let controls = build(&Settings::default(), false);
        for (control, (id, key, ..)) in controls.iter().zip(SWITCHES) {
            assert_eq!((control.id.as_str(), control.binding), (id, Some(key)));
        }
    }
}
