//! Seven native EDITs (312–318, Red..Gray). File writes use the existing tags worker.
use super::*;
use crate::controls::{ButtonStyle, TextBox};
use oriel_core::tags::{FolderTagColor, COLORS};

pub(super) fn color(id: &str) -> Option<FolderTagColor> {
    id.strip_prefix("appearance.tags.name.")
        .and_then(oriel_core::tags::parse_color)
        .filter(|c| *c != FolderTagColor::None)
}
pub(super) fn build() -> Vec<Control> {
    let strings = language::strings();
    let store = tags::store();
    let mut rows: Vec<_> = COLORS
        .into_iter()
        .map(|color| {
            let mut edit = TextBox::new(
                &store
                    .as_ref()
                    .and_then(|s| s.get_name(color))
                    .unwrap_or_default(),
            );
            edit.placeholder = strings.tag_name(color).into();
            let mut c = Control::new(
                &format!("appearance.tags.name.{}", color.as_str()),
                strings.tag_name(color),
                Kind::TextBox(edit),
            );
            c.tooltip = strings.t(TextKey::Settings_TagNamesNote).into();
            c
        })
        .collect();
    let mut view = Control::new(
        "appearance.tags.view",
        strings.t(TextKey::Settings_TagsView),
        Kind::Button(ButtonStyle::Normal),
    );
    view.row_label = Some(strings.t(TextKey::Settings_TagsCategoriesTitle).into());
    view.description = strings.t(TextKey::Settings_TagsCategoriesNote).into();
    rows.push(view);
    let mut status = Control::new(
        "appearance.tags.status",
        strings.t(TextKey::Settings_TagNameFailed),
        Kind::Info {
            warning: true,
            closable: false,
            closed: false,
        },
    );
    status.visible = false;
    rows.push(status);
    rows
}
impl State {
    pub(super) fn save_tag_name(&mut self, index: usize) {
        let Some(page) = self.pages[Page::Appearance as usize].as_mut() else {
            return;
        };
        let c = &mut page.controls[index];
        let Some(color) = color(&c.id) else {
            return;
        };
        let Kind::TextBox(edit) = &mut c.kind else {
            return;
        };
        match oriel_core::tags::editor_name(&edit.text) {
            Ok(name) => {
                edit.text.clone_from(&name);
                edit.committed.clone_from(&name);
                self.tag_error = None;
                tags::set_name(self.hwnd, color, name);
            }
            Err(_) => {
                self.tag_error = Some(TextKey::Settings_TagNameInvalid);
                let name = tags::store()
                    .and_then(|s| s.get_name(color))
                    .unwrap_or_default();
                edit.text.clone_from(&name);
                edit.committed = name;
            }
        }
        page.text.clear();
        self.refresh_tag_names(false);
    }
    pub(super) fn refresh_tag_names(&mut self, from_store: bool) {
        let Some(page) = self.pages[Page::Appearance as usize].as_mut() else {
            return;
        };
        let store = tags::store();
        let mut changed = false;
        for c in &mut page.controls {
            if from_store {
                if let (Some(color), Kind::TextBox(edit)) = (color(&c.id), &mut c.kind) {
                    let name = store
                        .as_ref()
                        .and_then(|s| s.get_name(color))
                        .unwrap_or_default();
                    if edit.text == edit.committed && edit.committed != name {
                        edit.text.clone_from(&name);
                        edit.committed = name;
                        changed = true;
                    }
                }
            }
            if c.id == "appearance.tags.status" {
                let visible = self.settings.folder_tags_enabled() && self.tag_error.is_some();
                changed |= c.visible != visible;
                c.visible = visible;
                if let Some(key) = self.tag_error {
                    c.name = language::strings().t(key).into();
                }
            }
        }
        if changed {
            page.text.clear();
        }
        self.edit_sync = true;
        if self.navigation.page == Page::Appearance {
            self.layout_scroll();
            self.dirty = true;
        }
    }
}
