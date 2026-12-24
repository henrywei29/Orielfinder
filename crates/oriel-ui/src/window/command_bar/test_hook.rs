use super::*;
use crate::{
    command_bar::{BarMode, ViewHighlight},
    pane::context_menu::{Check, Node},
};

fn log_items(nodes: &[Node]) -> String {
    nodes
        .iter()
        .filter_map(|node| match node {
            Node::Item { label, check, .. } => Some(format!(
                "{label}{}",
                if *check == Check::Radio {
                    ":checked"
                } else {
                    ""
                }
            )),
            Node::Sub {
                label, children, ..
            } => Some(format!("{label}>[{}]", log_items(children))),
            Node::Loading(label) => Some(label.clone()),
            Node::Separator => None,
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn test_button(name: &str) -> Option<BarHit> {
    // Empty is never available through the Dev hook.
    BarHit::ALL.into_iter().find(|&hit| {
        !is_dropdown(hit)
            && !matches!(hit, BarHit::BinEmpty | BarHit::Overflow)
            && super::name(hit) == name
    })
}

impl App {
    fn log_bar_state(&self) {
        let s = self.command_bar.state;
        let bar = self.bar_layout();
        // Client pixels, so a test can post real mouse messages.
        let scale = self.bar_scale();
        let px = |r: Option<[f32; 4]>| {
            r.map_or_else(String::new, |r| {
                r.map(|v| (v * scale).round().to_string()).join(",")
            })
        };
        // SAFETY: read-only focus query on this test window's UI thread.
        let focused = unsafe { GetFocus() };
        let focused_search = self
            .search
            .edit_hwnd()
            .filter(|&h| h == focused)
            .map_or_else(String::new, |h| (h.0 as isize).to_string());
        let panel = self.overflow_panel();
        let cells = panel.as_ref().map_or_else(String::new, |p| {
            p.cells
                .iter()
                .map(|&(h, r)| format!("{}={}", super::name(h), px(Some(r))))
                .collect::<Vec<_>>()
                .join(";")
        });
        let mode = match s.mode {
            BarMode::FolderOrHome => "folder",
            BarMode::RecycleBin => "bin",
            BarMode::DiskUsage => "disk",
        };
        let view = match s.active_view {
            Some(ViewHighlight::Miller) => "miller",
            Some(ViewHighlight::Details) => "details",
            Some(ViewHighlight::List) => "list",
            Some(ViewHighlight::Icons) => "icons",
            None => "none",
        };
        let checked = s
            .checked_view
            .map_or_else(|| "none".to_owned(), |v| format!("{v:?}"));
        record(
            &self.diag,
            "toolbar_state",
            &[
                (
                    "visible",
                    &self.ui.rects.get(self.ui.command_bar).is_some().to_string(),
                ),
                ("mode", mode),
                ("active_view", view),
                ("checked_view", &checked),
                ("cut", &s.cut.to_string()),
                ("copy", &s.copy.to_string()),
                ("paste", &s.paste.to_string()),
                ("rename", &s.rename.to_string()),
                ("delete", &s.delete.to_string()),
                ("new_folder", &s.new_folder.to_string()),
                ("new_dropdown", &s.new_dropdown.to_string()),
                ("sort_enabled", &s.sort_enabled.to_string()),
                ("sort_col", &format!("{:?}", s.sort.column)),
                ("sort_dir", &format!("{:?}", s.sort.direction)),
                ("group", &format!("{:?}", s.group_by)),
                ("bin_restore", &s.bin_restore.to_string()),
                ("bin_delete", &s.bin_delete.to_string()),
                ("bin_empty", &s.bin_empty.to_string()),
                ("bin_refresh", &s.bin_refresh.to_string()),
                (
                    "folded",
                    &bar.overflow
                        .iter()
                        .map(|&h| super::name(h))
                        .collect::<Vec<_>>()
                        .join(","),
                ),
                ("search", &px(Some(self.search.rect))),
                ("focused_search", &focused_search),
                ("arrow", &px(bar.rect(BarHit::Overflow))),
                ("panel", &px(panel.as_ref().map(|p| p.rect))),
                ("cells", &cells),
                ("panel_focus", self.overflow_focus().map_or("", super::name)),
                ("fullscreen", &self.fullscreen.is_active().to_string()),
            ],
        );
    }
}

pub(in crate::window) fn run_pending_test(hwnd: HWND) {
    let Some(step) = with_app(|a| a.command_bar.pending_test.take()).flatten() else {
        return;
    };
    test_bar_step(hwnd, &step);
}

pub(in crate::window) fn test_bar_step(hwnd: HWND, step: &str) {
    let (verb, arg) = step.split_once(':').unwrap_or((step, ""));
    match verb {
        "state" => {
            with_app(|a| a.log_bar_state());
        }
        "click" => {
            if let Some(hit) = test_button(arg) {
                activate(hwnd, hit, false);
            }
        }
        "menu" => {
            let hit = match arg {
                "view" => BarHit::ViewDropdown,
                "new" => BarHit::NewDropdown,
                "sort" => BarHit::SortDropdown,
                _ => return,
            };
            let started = Instant::now();
            let popup = with_app(|a| {
                let popup = a.bar_popup(hit, false)?;
                record(
                    &a.diag,
                    "toolbar_menu",
                    &[("kind", arg), ("items", &log_items(&popup.nodes))],
                );
                a.win.services.menus.test_pick.is_some().then_some(popup)
            })
            .flatten();
            if let Some(popup) = popup {
                rename::finish(false, false);
                with_app(|a| a.focus_bar_target(false));
                sync_focus(false);
                client::show_menu(hwnd, popup, started);
            }
        }
        // The arrow from the keyboard, then keys by virtual-key code.
        "overflow" => activate(hwnd, BarHit::Overflow, true),
        "key" => {
            if let Ok(vk) = arg.parse() {
                overflow_key(
                    hwnd,
                    crate::command::KeyChord {
                        vk,
                        ctrl: false,
                        alt: false,
                        shift: false,
                    },
                );
            }
        }
        "f11" => {
            rename::finish(false, false);
            fullscreen::toggle_fullscreen(hwnd);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{command_bar::view_dropdown_nodes, strings::EN};

    #[test]
    fn toolbar_smoke_does_not_expose_empty_bin_and_preserves_nested_checks() {
        assert_eq!(test_button("empty"), None);
        assert_eq!(test_button("restore"), Some(BarHit::BinRestore));
        assert_eq!(test_button("deleteperm"), Some(BarHit::BinDeletePermanent));
        assert_eq!(test_button("new"), None);
        let items = log_items(&view_dropdown_nodes(&EN, Some(ViewMode::IconSmall)));
        assert!(items.contains("Icons>["));
        assert!(items.contains("Small icons:checked]"), "{items}");
        assert_eq!(items.matches(":checked").count(), 1);
    }
}
