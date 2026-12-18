use super::*;
use crate::pane::{context_menu::Node, drag::TestDrop};
use std::path::{Path, PathBuf};

fn menu_labels(popup: &Popup) -> String {
    popup
        .nodes
        .iter()
        .filter_map(|node| match node {
            Node::Item { label, .. } | Node::Sub { label, .. } | Node::Loading(label) => {
                Some(label.as_str())
            }
            Node::Separator => None,
        })
        .collect::<Vec<_>>()
        .join("|")
}

impl App {
    pub(super) fn tag_menu_event(&self, nodes: &[Node]) {
        let children = nodes.iter().find_map(|n| match n {
            Node::Sub {
                kind: crate::pane::context_menu::SubKind::ColorTag,
                children,
                ..
            } => Some(children),
            _ => None,
        });
        let items = children
            .into_iter()
            .flatten()
            .filter_map(|n| {
                if let Node::Item { label, .. } = n {
                    Some(label.as_str())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("|");
        record(
            &self.diag,
            "tags_menu",
            &[
                ("has_submenu", &children.is_some().to_string()),
                ("items", &items),
            ],
        );
    }
    pub(in crate::window) fn test_tag_step(&mut self, step: &str) {
        use crate::views::details::columns::Column;
        use oriel_core::tags::{normalize_path, parse_color};
        let (verb, arg) = step.split_once(':').unwrap_or((step, ""));
        match verb {
            "state" => {
                let p = self.win.active();
                let m = &p.model;
                let names = COLORS.map(|c| tags::display_name(m.strings, c));
                let visible = p
                    .views
                    .active()
                    .visible_range(m)
                    .filter_map(|i| {
                        let path = m.path_of(*m.indices.get(i)?)?;
                        let color = tags::get_cached_tag(&path)?;
                        Some(format!("{}={}", path.display(), color.as_str()))
                    })
                    .collect::<Vec<_>>()
                    .join("|");
                let error = tags::store()
                    .and_then(|s| s.load_error())
                    .unwrap_or_default();
                let labels = if self.sidebar.show.color_labels && self.sidebar.show.labels_expanded
                {
                    names.join("|")
                } else {
                    String::new()
                };
                record(
                    &self.diag,
                    "tags_state",
                    &[
                        ("enabled", &self.settings.folder_tags_enabled().to_string()),
                        ("expanded", &self.sidebar.show.labels_expanded.to_string()),
                        ("load_error", &error),
                        ("location", &p.navigation.current.to_string_lossy()),
                        ("view_mode", &format!("{:?}", p.views.mode)),
                        (
                            "location_col",
                            &p.views.details.columns.shows(Column::Location).to_string(),
                        ),
                        (
                            "color_tag_col",
                            &p.views.details.columns.shows(Column::ColorTag).to_string(),
                        ),
                        ("dots_enabled", &self.tag_dots_enabled().to_string()),
                        ("visible_tags", &visible),
                        ("names", &names.join("|")),
                        ("sidebar_labels", &labels),
                    ],
                );
            }
            "dot" | "category" => {
                if let Some(i) =
                    parse_color(arg).and_then(|c| DOT_COLORS.iter().position(|v| *v == c))
                {
                    let hit = if verb == "dot" {
                        SideHit::TagDot(i)
                    } else {
                        SideHit::ColorLabel(i)
                    };
                    self.sidebar_click(hit, false);
                }
            }
            "set" | "name" => {
                if let Some((c, value)) = arg
                    .split_once(':')
                    .and_then(|(c, v)| Some((parse_color(c)?, v)))
                {
                    if verb == "name" {
                        tags::set_name(self.hwnd, c, value.into());
                    } else if let Some(path) =
                        normalize_path(value).filter(|p| oriel_core::test_root::is_test_path(p))
                    {
                        tags::set_tags(self.hwnd, vec![path], c);
                    }
                }
            }
            "toggle_section" => {
                self.sidebar_click(SideHit::ColorLabelsToggle, false);
            }
            "enabled" if matches!(arg, "0" | "1") => {
                self.tag_preference("FolderTagsEnabled", arg == "1")
            }
            "menu_check" => tags::menu_check(
                self.hwnd,
                arg.into(),
                self.settings.folder_tags_enabled(),
                self.win.active().model.strings,
            ),
            _ => {}
        }
    }
    pub(in crate::window) fn test_favorite_step(&mut self, step: &str) {
        let (verb, arg) = step.split_once(':').unwrap_or((step, ""));
        let pair = || -> Option<(usize, usize)> {
            let (a, b) = arg.split_once(':')?;
            Some((a.parse().ok()?, b.parse().ok()?))
        };
        let root = |index: usize| {
            self.sidebar
                .favorites
                .rows
                .iter()
                .enumerate()
                .filter(|(_, r)| r.depth == 0)
                .nth(index)
                .map(|(i, _)| i)
        };
        match verb {
            "state" => {
                let f = &self.sidebar.favorites;
                record(
                    &self.diag,
                    "fav_state",
                    &[
                        (
                            "paths",
                            &f.view
                                .items
                                .iter()
                                .map(|r| r.path.to_string_lossy())
                                .collect::<Vec<_>>()
                                .join("|"),
                        ),
                        ("count", &f.view.items.len().to_string()),
                        ("rows", &f.rows.len().to_string()),
                        (
                            "children",
                            &f.rows
                                .iter()
                                .filter(|r| r.depth == 1)
                                .map(|r| r.folder.name.as_str())
                                .collect::<Vec<_>>()
                                .join("|"),
                        ),
                        (
                            "icons_ready",
                            &f.view
                                .icons
                                .values()
                                .filter(|icon| icon.is_some())
                                .count()
                                .to_string(),
                        ),
                        ("tree", &f.tree.to_string()),
                        ("show", &self.sidebar.show.favorites.is_some().to_string()),
                        ("custom_icons", &f.custom.to_string()),
                        ("edit_version", &f.view.version.to_string()),
                    ],
                );
            }
            "menu" => {
                if let Some(popup) = arg
                    .parse()
                    .ok()
                    .and_then(|i| self.sidebar_popup(Some(SideHit::Favorite(i)), [0, 0]))
                {
                    record(&self.diag, "fav_menu", &[("items", &menu_labels(&popup))]);
                }
            }
            "home_state" => {
                let pane = self.win.active();
                let page = &pane.home_page;
                let cards: Vec<_> = page
                    .cards
                    .iter()
                    .filter(|c| pane.location == Location::Home && c.drive().is_none())
                    .collect();
                let paths = cards
                    .iter()
                    .map(|c| c.path.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("|");
                let names = cards
                    .iter()
                    .map(|c| page.favorite_style(c, pane.model.strings).0)
                    .collect::<Vec<_>>()
                    .join("|");
                let ready = cards.iter().filter(|c| page.has_favorite_icon(c)).count();
                record(
                    &self.diag,
                    "home_fav_state",
                    &[
                        ("paths", &paths),
                        ("names", &names),
                        ("icons_ready", &ready.to_string()),
                    ],
                );
            }
            "home_menu" => {
                if let Ok(index) = arg.parse::<usize>() {
                    let popup = self.with_pane(|p, _| {
                        if p.s.location != Location::Home {
                            return None;
                        }
                        let (i, _) =
                            p.s.home_page
                                .cards
                                .iter()
                                .enumerate()
                                .filter(|(_, c)| c.drive().is_none())
                                .nth(index)?;
                        p.home_card_popup(i, [0, 0], false)
                    });
                    if let Some(popup) = popup {
                        record(
                            &self.diag,
                            "home_fav_menu",
                            &[("items", &menu_labels(&popup))],
                        );
                    }
                }
            }
            "add" | "remove" => {
                if let Some(paths) = test_drop_paths(arg) {
                    for path in paths {
                        favorites::edit(path, verb == "add");
                    }
                }
            }
            "reorder" if !self.sidebar.favorites.tree => {
                if let Some((a, b)) = pair() {
                    favorites::reorder(a, b);
                }
            }
            "tree" | "show" | "custom_icons" if matches!(arg, "0" | "1") => {
                let key = match verb {
                    "tree" => "ShowFavoritesTree",
                    "show" => "SidebarShowFavorites",
                    _ => "FolderCustomIconsEnabled",
                };
                let store = self.store.clone();
                self.settings.set_bool(key, arg == "1");
                store.edit_shortcut_preference(|s| s.set_bool(key, arg == "1"));
                hub::favorites_changed();
                let _ = std::thread::Builder::new()
                    .name("oriel-favorite-settings".into())
                    .spawn(move || {
                        let mut s = store.snapshot();
                        if let Err(e) = store.save_merged(&mut s, &[]) {
                            hub::hub_event(
                                "favorites_settings_error",
                                &[("error", &e.to_string())],
                            );
                        }
                    });
            }
            "click" | "expand" => {
                if let Some(i) = arg.parse().ok().and_then(root) {
                    if verb == "expand" {
                        self.expand_favorite(i);
                    } else {
                        self.sidebar_click(SideHit::Favorite(i), false);
                    }
                }
            }
            "child_click" => {
                if let Some((a, b)) = pair() {
                    if let Some(i) = root(a) {
                        let child = self
                            .sidebar
                            .favorites
                            .rows
                            .iter()
                            .enumerate()
                            .skip(i + 1)
                            .take_while(|(_, r)| r.depth > 0)
                            .filter(|(_, r)| r.depth == 1)
                            .nth(b)
                            .map(|(j, _)| j);
                        if let Some(j) = child {
                            self.sidebar_click(SideHit::Favorite(j), false);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    pub(in crate::window) fn test_sidebar_step(&mut self, step: &str) {
        let (verb, arg) = step.split_once(':').unwrap_or((step, ""));
        match verb {
            "state" => {
                let drives: String = self.sidebar.drives.iter().map(|d| d.letter).collect();
                let items = self
                    .sidebar
                    .items()
                    .map_or_else(|| "unknown".into(), |n| n.to_string());
                record(
                    &self.diag,
                    "sidebar_state",
                    &[
                        ("visible", &self.sidebar.visible.to_string()),
                        ("width", &self.sidebar.width.to_string()),
                        ("expanded", &self.sidebar.expanded.to_string()),
                        ("scroll", &self.sidebar.scroll.to_string()),
                        ("drives", &drives),
                        ("bin_items", &items),
                        ("left_px", &SHELL_LEFT.get().to_string()),
                    ],
                );
            }
            "refresh" => self.signal_sidebar_device(),
            "width" => {
                if let Ok(width) = arg.parse::<f64>() {
                    if self.sidebar.visible && !self.strip_blocked() && !self.sidebar.owns_pointer()
                    {
                        let x = self.sidebar.width;
                        self.start_sidebar_resize(x);
                        let resized = self.move_sidebar_resize(clamp_width(width));
                        self.finish_sidebar_resize();
                        if resized {
                            self.defer_sidebar_hosts();
                        }
                    }
                }
            }
            "scroll" => {
                if let Ok(scroll) = arg.parse::<f32>() {
                    if scroll.is_finite() && self.sidebar.visible {
                        self.scroll_sidebar(scroll - self.sidebar.scroll);
                    }
                }
            }
            "hoverfav" | "dropfav" => self.test_sidebar_drop(
                arg,
                if verb == "dropfav" { "drop" } else { "hover" },
                SideHit::FavoritesCaption,
            ),
            "drop" => self.test_sidebar_drop(arg, "drop", SideHit::Bin),
            // OLE hover only (enter + over, the session stays) over the bin row / the Home row.
            "hover" => self.test_sidebar_drop(arg, "hover", SideHit::Bin),
            "hoverhome" => self.test_sidebar_drop(arg, "hover", SideHit::Home),
            "leave" => {
                self.win.services.drag.test = Some(TestDrop {
                    paths: Vec::new(),
                    point: [0.0, 0.0],
                    keys: 1,
                    stage: "leave".into(),
                });
                let _ = platform::post(self.hwnd, crate::pane::drag::WM_DND_TEST);
            }
            "menu" => {
                if let Some(hit) = self.test_drive(arg) {
                    if let Some(popup) = self.sidebar_popup(Some(hit), [0, 0]) {
                        let labels = menu_labels(&popup);
                        record(&self.diag, "sidebar_menu", &[("items", &labels)]);
                    }
                }
            }
            "home" | "bin" | "toggle" | "help" | "log" | "drive" | "mid" => {
                let hit = match verb {
                    "home" => Some(SideHit::Home),
                    "bin" => Some(SideHit::Bin),
                    "toggle" => Some(SideHit::GroupToggle),
                    "log" => Some(SideHit::Log),
                    "help" => Some(SideHit::Help),
                    _ => self.test_drive(arg),
                };
                if let Some(hit) = hit.filter(|&hit| self.sidebar_layout().rect(hit).is_some()) {
                    if self.sidebar_click(hit, verb == "mid") {
                        let _ = platform::post(self.hwnd, navigate::WM_PATH_DISPLAY);
                    }
                }
            }
            _ => record(&self.diag, "sidebar_test", &[("verb", verb)]),
        }
    }

    fn test_drive(&self, arg: &str) -> Option<SideHit> {
        let letter = arg.parse::<char>().ok()?.to_ascii_uppercase();
        self.sidebar
            .drives
            .iter()
            .position(|d| d.letter == letter)
            .map(SideHit::Drive)
    }

    fn test_sidebar_drop(&mut self, arg: &str, stage: &str, target: SideHit) {
        let Some([left, top, right, bottom]) = self
            .sidebar_layout()
            .visible_rect(target)
            .filter(|_| self.sidebar.visible && !self.strip_blocked())
        else {
            record(
                &self.diag,
                "sidebar_test",
                &[("drop", "bin row not available")],
            );
            return;
        };
        let Some(paths) = test_drop_paths(arg) else {
            record(
                &self.diag,
                "sidebar_test",
                &[("drop", "paths must be under a test root")],
            );
            return;
        };
        let scale = self.sidebar_scale();
        self.win.services.drag.test = Some(TestDrop {
            paths,
            point: [(left + right) * 0.5 * scale, (top + bottom) * 0.5 * scale],
            keys: 1,
            stage: stage.into(),
        });
        let _ = platform::post(self.hwnd, crate::pane::drag::WM_DND_TEST);
    }
}

fn test_drop_paths(arg: &str) -> Option<Vec<PathBuf>> {
    arg.split(',')
        .map(|path| {
            let path = path.trim();
            if path.contains('/') || !oriel_core::test_root::is_test_path(Path::new(path)) {
                return None;
            }
            let path = PathBuf::from(path);
            let resolved = path.canonicalize().ok()?;
            oriel_core::test_root::is_test_path(&resolved).then_some(path)
        })
        .collect()
}

#[test]
fn drop_hook_requires_existing_children_of_test_roots() {
    let dir = oriel_core::test_root::TestDir::new("tmp", "drop-hook");
    let path = dir.path().to_str().unwrap();
    assert_eq!(test_drop_paths(path), Some(vec![dir.path().to_owned()]));
    assert!(test_drop_paths(&format!(r"{path}\..")).is_none());
    assert!(test_drop_paths(env!("CARGO_MANIFEST_DIR")).is_none());
}
