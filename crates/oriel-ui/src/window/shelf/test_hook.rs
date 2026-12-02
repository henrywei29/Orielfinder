use super::*;
use crate::pane::context_menu::Cmd;
use oriel_core::perf::json;
use oriel_core::settings::{KEY_ANIMATIONS_ENABLED, KEY_SHELF_ENABLED};
fn injected(raw: &str) -> Option<PathBuf> {
    let path = PathBuf::from(raw.trim());
    let key = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    (key.starts_with("d:\\codex\\")
        && key.len() > 9
        && !key.contains("..")
        && !key[3..].contains(':'))
    .then_some(path)
}
impl App {
    pub(in crate::window) fn test_shelf_step(&mut self, step: &str) {
        let (verb, arg) = step.split_once(':').unwrap_or((step, ""));
        let writable = self.shelf_destination().is_some();
        let s = &self.shelf;
        let idx = |raw: &str| {
            raw.parse::<usize>()
                .ok()
                .filter(|&i| i < s.items.len())
                .or_else(|| {
                    let path = injected(raw)?;
                    s.items.iter().position(|i| {
                        oriel_core::favorites::path_key(&i.path)
                            == oriel_core::favorites::path_key(&path)
                    })
                })
        };
        match verb {
            "state" => {
                let enabled = self.shelf_allowed() && !s.items.is_empty() && writable;
                let items = s
                    .items
                    .iter()
                    .map(|item| {
                        json!({
                            "path":item.path, "name":item.name, "source_folder":item.source_folder,
                            "is_pinned":item.is_pinned, "selected":s.selected.contains(&item.id)
                        })
                    })
                    .collect::<Vec<_>>();
                let state = json!({
                    "state":format!("{:?}",s.mode), "width":s.width, "opacity":s.opacity,
                    "item_count":items.len(), "items":items, "anim_active":s.animation.is_some(),
                    "anim_max_ms":s.anim_max_ms,"enabled":self.settings.shelf_enabled(),
                    "save_enabled":self.settings.shelf_save_enabled(),
                    "auto_collapse":self.settings.shelf_auto_collapse(),
                    "entered":s.entered,
                    "animations_enabled":self.settings.animations_enabled(),
                    "move_enabled":enabled,"copy_enabled":enabled,
                    "cooldown_active":s.cooling(Instant::now()),"is_drag_over":s.drag_over,
                    "last_toast":s.last_toast
                });
                record(
                    &self.diag,
                    "shelf_state",
                    &[("snapshot", &state.to_string())],
                );
            }
            "toggle" => self.shelf_command(ShelfAction::Toggle),
            "clear" => self.shelf_command(ShelfAction::Clear),
            "move_here" => self.shelf_command(ShelfAction::MoveHere),
            "copy_here" => self.shelf_command(ShelfAction::CopyHere),
            "add" if arg.is_empty() => self.shelf_command(ShelfAction::Add),
            "add" => {
                if let Some(p) = injected(arg) {
                    self.add_shelf_paths(vec![p], "add")
                }
            }
            "drop" => {
                if let Some(paths) = arg
                    .split([',', '|'])
                    .map(injected)
                    .collect::<Option<Vec<_>>>()
                {
                    self.add_shelf_paths(paths, "drop")
                }
            }
            "drag_hover" => self.shelf_drag_hover(arg == "1", false),
            "enabled" | "anim" if matches!(arg, "0" | "1") => {
                let key = if verb == "anim" {
                    KEY_ANIMATIONS_ENABLED
                } else {
                    KEY_SHELF_ENABLED
                };
                self.store
                    .edit_shortcut_preference(|s| s.set_bool(key, arg == "1"));
                if verb == "anim" {
                    hub::shelf_preference_changed(ANIMATIONS)
                } else {
                    hub::shelf_changed()
                }
            }
            "auto_collapse" => {
                let next = match arg {
                    "0" => false,
                    "1" => true,
                    "toggle" | "click" => !self.settings.shelf_auto_collapse(),
                    _ => return,
                };
                self.set_shelf_auto_collapse(next);
            }
            "pointer_enter" if self.shelf.mode == Mode::Full => {
                self.shelf.entered = true;
            }
            "pointer_leave" => {
                self.shelf.hover = None;
                if self.shelf.mode == Mode::Full {
                    self.shelf.entered = true;
                    if self
                        .shelf
                        .auto_collapse(self.settings.shelf_auto_collapse())
                    {
                        self.set_shelf_mode(Mode::Collapsed, true);
                    }
                }
            }
            "pointer_outside_click" => {
                self.shelf.focus = false;
                if self
                    .shelf
                    .auto_collapse(self.settings.shelf_auto_collapse())
                {
                    self.set_shelf_mode(Mode::Collapsed, true);
                }
            }
            "pin" | "remove" => {
                if let Some(i) = idx(arg) {
                    let item = &s.items[i];
                    let id = item.id.clone();
                    self.shelf_row_action(
                        &id,
                        if verb == "pin" {
                            Cmd::Favorite(!item.is_pinned)
                        } else {
                            Cmd::Delete
                        },
                    );
                }
            }
            "click" | "menu" => {
                let (raw, action) = arg.split_once(':').unwrap_or((arg, ""));
                let Some(i) = idx(raw) else { return };
                let id = s.items[i].id.clone();
                let pin = s.items[i].is_pinned;
                if verb == "click" {
                    self.shelf.click(i, action == "ctrl", action == "shift");
                    if action == "dbl" {
                        self.shelf_row_action(&id, Cmd::Open)
                    }
                } else {
                    let cmd = match action {
                        "open" => Cmd::Open,
                        "source" => Cmd::OpenContainingFolder,
                        "pin" | "unpin" => Cmd::Favorite(!pin),
                        "remove" => Cmd::Delete,
                        _ => {
                            let Some(popup) = self.shelf_menu(i, POINT::default()) else {
                                return;
                            };
                            let labels = popup
                                .nodes
                                .iter()
                                .filter_map(|node| match node {
                                    crate::pane::context_menu::Node::Item { label, .. } => {
                                        Some(label)
                                    }
                                    _ => None,
                                })
                                .collect::<Vec<_>>();
                            record(
                                &self.diag,
                                "shelf_menu",
                                &[("items", &json!(labels).to_string())],
                            );
                            return;
                        }
                    };
                    self.shelf_row_action(&id, cmd);
                }
                changed(self, true);
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::injected;
    #[test]
    fn hook_paths_stay_in_fixture_tree() {
        for s in [
            r"D:\codex-other\file",
            r"D:\codex\..\file",
            "C:/file",
            "relative",
        ] {
            assert!(injected(s).is_none())
        }
        assert!(injected("D:/codex/demo/file").is_some());
    }
}
