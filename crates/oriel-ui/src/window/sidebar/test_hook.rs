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
                        ("show", &self.sidebar.show.favorites.to_string()),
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
                    .filter(|c| {
                        pane.location == Location::Home
                            && c.section() == crate::pane::home_page::SectionKind::Favorites
                    })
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
                                .filter(|(_, c)| {
                                    c.section() == crate::pane::home_page::SectionKind::Favorites
                                })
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
                    self.reorder_favorites(a, b);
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
    fn reorder_favorites(&self, from: usize, to: usize) {
        let rows = self.sidebar.favorites.rows.iter();
        let mut paths: Vec<_> = rows.map(|row| row.folder.path.clone()).collect();
        if from < paths.len() && to < paths.len() {
            let moved = paths.remove(from);
            paths.insert(to, moved);
            favorites::set_order(&paths);
        }
    }

    /// `favorites=favorites.0,drives.1|labels=…`: every group with what it lists.
    /// Indices expose the order without logging paths or connection details.
    fn arrangement_text(&self) -> String {
        let entry = |hit: SideHit| {
            let (section, index) = (hit.section()?, hit.index()?);
            Some(format!("{}.{index}", section.name()))
        };
        let groups = self.sidebar.groups();
        let texts: Vec<_> = groups
            .iter()
            .map(|group| {
                let rows: Vec<_> = group.rows.iter().filter_map(|row| entry(row.hit)).collect();
                format!("{}={}", group.section.name(), rows.join(","))
            })
            .collect();
        texts.join("|")
    }

    fn record_sidebar_order(&self, event: &str) {
        if !self.diag.try_borrow().is_ok_and(|d| d.perf.is_some()) {
            return;
        }
        let side = &self.sidebar;
        let groups = side.groups();
        let rows = || groups.iter().flat_map(|group| &group.rows);
        let drives: String = rows()
            .filter_map(|row| match row.hit {
                SideHit::Drive(i) => Some(side.drives.get(i)?.letter),
                _ => None,
            })
            .collect();
        let labels: Vec<_> = rows()
            .filter_map(|row| match row.hit {
                SideHit::ColorLabel(i) => Some(COLORS[i].as_str()),
                _ => None,
            })
            .collect();
        let sections: Vec<_> = side.arrangement.sections().map(Section::name).collect();
        let items = side
            .items()
            .map_or_else(|| "unknown".into(), |n| n.to_string());
        record(
            &self.diag,
            event,
            &[
                ("visible", &side.visible.to_string()),
                ("width", &side.width.to_string()),
                ("expanded", &side.show.drives_expanded.to_string()),
                ("scroll", &side.scroll.to_string()),
                ("drives", &drives),
                ("bin_items", &items),
                ("left_px", &SHELL_LEFT.get().to_string()),
                ("sections", &sections.join(",")),
                (
                    "visible_sections",
                    &self
                        .sidebar_layout()
                        .visible_sections()
                        .map(Section::name)
                        .collect::<Vec<_>>()
                        .join(","),
                ),
                ("labels", &labels.join(",")),
                ("rows", &self.arrangement_text()),
            ],
        );
    }

    pub(super) fn record_sidebar_change(&self) {
        self.record_sidebar_order("sidebar_order");
    }

    fn drag_point(&mut self, h: SideHit, fraction: f32) -> Option<POINT> {
        let l = self.sidebar_layout();
        let [_, top, _, bottom] = l.rect(h)?;
        self.scroll_sidebar((bottom - l.viewport[3]).max(0.) + (top - l.viewport[1]).min(0.));
        let [left, t, right, b] = self.sidebar_layout().visible_rect(h)?;
        let scale = self.sidebar_scale();
        Some(POINT {
            x: ((left + right) * 0.5 * scale).round() as i32,
            y: ((t + (b - t) * fraction) * scale).round() as i32,
        })
    }

    fn test_sidebar_drag(&mut self, arg: &str, verb: &str) -> Option<()> {
        let parse = |name: &str| {
            if let Some(s) = Section::ALL.into_iter().find(|s| s.name() == name) {
                return Some(SideHit::header(s));
            }
            if let Some(i) = COLORS.iter().position(|c| c.as_str() == name) {
                return Some(SideHit::ColorLabel(i));
            }
            if name == "bin" {
                return Some(SideHit::Bin);
            }
            let (group, index) = name.split_once('.')?;
            Some(SideHit::entry(
                Section::from_name(group)?,
                index.parse().ok()?,
            ))
        };
        let (start, end) = arg.split_once(':')?;
        let (source, destination) = (parse(start)?, parse(end)?);
        if self.sidebar.owns_pointer() {
            return None;
        }
        let l = self.sidebar_layout();
        let down = l.rect(source)?[1] < l.rect(destination)?[1];
        let from = self.drag_point(source, 0.5)?;
        self.sidebar_pointer(WM_LBUTTONDOWN, WPARAM(1), from, false)?;
        let to = self
            .drag_point(destination, if down { 0.85 } else { 0.15 })
            .unwrap_or(from);
        self.sidebar_pointer(WM_MOUSEMOVE, WPARAM(1), to, true);
        let valid = self
            .sidebar
            .drag
            .as_ref()
            .is_some_and(|d| d.target.is_some());
        if verb == "drag_esc" {
            if valid
                && self.sidebar.drag.as_ref().is_some_and(|d| d.timer_armed)
                && platform::post_with(self.hwnd, WM_KEYDOWN, VK_ESCAPE.0 as usize).is_ok()
            {
                // The queued key is dispatched only after this APP borrow ends.
                self.sidebar.test_esc_up = Some(to);
            } else {
                self.sidebar_pointer(WM_CAPTURECHANGED, WPARAM(0), to, false);
                record(&self.diag, "sidebar_drag", &[("result", "invalid")]);
            }
            return Some(());
        }
        let cancelled = verb == "drag_cancel"
            && self
                .sidebar_pointer(WM_CAPTURECHANGED, WPARAM(0), to, false)
                .is_some()
            && !self.sidebar.owns_pointer();
        let up = self.sidebar_pointer(WM_LBUTTONUP, WPARAM(0), to, true);
        let result = if !valid || up.is_some_and(|e| e.click.is_some()) {
            "invalid"
        } else if cancelled {
            "cancelled"
        } else {
            "dropped"
        };
        record(&self.diag, "sidebar_drag", &[("result", result)]);
        Some(())
    }

    // Only the message pump's successful Escape branch calls this hook.
    pub(in crate::window) fn finish_test_sidebar_esc(&mut self, hwnd: HWND) {
        if self.hwnd != hwnd {
            return;
        }
        let Some(point) = self.sidebar.test_esc_up.take() else {
            return;
        };
        let owns = self.sidebar.owns_pointer();
        // SAFETY: timer 60 is a window-local SetTimer, armed before posting Esc.
        // A successful second kill would reveal a timer leaked by cancellation.
        let stopped = unsafe { KillTimer(self.hwnd, reorder::TIMER) }.is_err();
        let up = self.sidebar_pointer(WM_LBUTTONUP, WPARAM(0), point, false);
        let clicked = up.as_ref().is_some_and(|effects| effects.click.is_some());
        let ok = !owns && stopped && !clicked && up.is_some() && !self.sidebar.owns_pointer();
        record(
            &self.diag,
            "sidebar_drag",
            &[
                ("result", if ok { "esc_cancelled" } else { "invalid" }),
                ("owns_pointer", &owns.to_string()),
                ("timer_stopped", &stopped.to_string()),
                ("clicked", &clicked.to_string()),
            ],
        );
    }

    pub(in crate::window) fn test_sidebar_step(&mut self, step: &str) {
        let (verb, arg) = step.split_once(':').unwrap_or((step, ""));
        match verb {
            "state" => self.record_sidebar_order("sidebar_state"),
            // Hover only: this verb can never perform a drop.
            "cell" => {
                let mut parts = arg.splitn(3, ':');
                let (stage, cell) = (parts.next(), parts.next());
                let hit = self
                    .rail_cells()
                    .into_iter()
                    .find(|h| Some(format!("{h:?}").as_str()) == cell);
                if let (Some(stage @ ("hover" | "over")), Some(hit), Some(path)) =
                    (stage, hit, parts.next())
                {
                    self.test_sidebar_drop(path, stage, hit);
                }
            }
            // Only says where the cursor is. The test sends the mouse messages.
            "cursor" => {
                let at = arg.split_once(',').and_then(|(x, y)| {
                    Some(POINT {
                        x: x.parse().ok()?,
                        y: y.parse().ok()?,
                    })
                });
                self.sidebar.reveal.test_cursor = match at {
                    Some(p) => Some(reveal::TestCursor::Over(p)),
                    None => Some(reveal::TestCursor::Elsewhere),
                };
                record(&self.diag, "sidebar_cursor", &[("at", arg)]);
            }
            "collapse" => {
                let state = self.sidebar.reveal.state;
                let layout = self.sidebar_layout();
                let [l, t, r, b] = layout.visible_rect(SideHit::Toggle).unwrap_or_default();
                let home = layout.visible_rect(SideHit::Home).unwrap_or_default();
                let rail: Vec<_> = layout
                    .visible_rows()
                    .map(|row| format!("{:?}", row.hit))
                    .collect();
                let scale = self.sidebar_scale();
                let px_rect = |rect: [f32; 4]| {
                    let [l, t, r, b] = rect.map(|v| (v * scale).round() as i32);
                    format!("{l},{t},{r},{b}")
                };
                let cells: Vec<_> = self
                    .rail_cells()
                    .into_iter()
                    .filter_map(|h| {
                        let [l, t, r, b] = layout.visible_rect(h)?;
                        let icon_center =
                            [crate::sidebar::RAIL * 0.5 * scale, (t + b) * 0.5 * scale];
                        let target = match self.sidebar_drop_hit(icon_center) {
                            Some(DropTarget::Favorites) => "favorites".into(),
                            Some(DropTarget::Drive(root)) => root.display().to_string(),
                            Some(DropTarget::Bin) => "bin".into(),
                            _ => "none".into(),
                        };
                        Some(format!("{h:?}={},{target}", px_rect([l, t, r, b])))
                    })
                    .collect();
                let mut drive = [0; 2];
                if let Some([_, t, _, b]) = layout.visible_rect(SideHit::Drive(0)) {
                    drive = [crate::sidebar::RAIL * 0.5, (t + b) * 0.5]
                        .map(|v| (v * scale).round() as i32);
                }
                let client = [
                    self.geometry.width as f32 / scale,
                    self.geometry.height as f32 / scale,
                ];
                let focus = self
                    .sidebar_elements()
                    .into_iter()
                    .find(|element| element.has_key_focus())
                    .and_then(|element| element.sidebar_hit)
                    .map(|hit| format!("{hit:?}"));
                let tooltip = self.sidebar.tooltip.as_ref();
                let tooltip_item = tooltip.map(|tip| format!("{:?}", tip.hit));
                let tooltip_box = self.sidebar.tooltip_box(client).map(px_rect);
                let body = self.win.active().views.active().body();
                record(
                    &self.diag,
                    "sidebar_collapse",
                    &[
                        ("pinned", &state.pinned().to_string()),
                        ("overlay", &state.open().to_string()),
                        (
                            "auto",
                            &self
                                .settings
                                .get_bool("SidebarAutoReveal")
                                .unwrap_or(true)
                                .to_string(),
                        ),
                        ("drive_x", &drive[0].to_string()),
                        ("drive_y", &drive[1].to_string()),
                        ("toggle", &px_rect([l, t, r, b])),
                        ("home", &px_rect(home)),
                        ("rail", &rail.join(",")),
                        ("cells", &cells.join("|")),
                        ("rail_scroll", &self.sidebar.rail_scroll.to_string()),
                        ("drop_hot", &self.sidebar.drop_hot.to_string()),
                        ("focus", &focus.unwrap_or_default()),
                        ("tooltip_item", &tooltip_item.unwrap_or_default()),
                        ("tooltip_box", &tooltip_box.unwrap_or_default()),
                        (
                            "files_scroll",
                            &format!("{:?}", self.win.active().views.active().scroll_offset()),
                        ),
                        ("current", &format!("{:?}", self.sidebar.current)),
                        ("active", &self.window_active.to_string()),
                        ("moving", &state.animating().to_string()),
                        ("x", &(((l + r) * 0.5 * scale).round() as i32).to_string()),
                        ("y", &(((t + b) * 0.5 * scale).round() as i32).to_string()),
                        ("body", &format!("{body:?}")),
                        (
                            "left",
                            &self
                                .ui
                                .rects
                                .get(self.ui.content)
                                .map_or(-1, |r| r.left)
                                .to_string(),
                        ),
                    ],
                );
            }
            "drag" | "drag_cancel" | "drag_esc" => {
                self.test_sidebar_drag(arg, verb);
            }
            "refresh" => self.signal_sidebar_device(),
            "width" => {
                if let Ok(width) = arg.parse::<f64>() {
                    if self.sidebar.shown() && !self.strip_blocked() && !self.sidebar.owns_pointer()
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
                    if scroll.is_finite() && self.sidebar.shown() {
                        let current = self.sidebar_layout().scroll;
                        self.scroll_sidebar(scroll - current);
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
                if let Some(hit) = self.test_menu_hit(arg) {
                    let popup = self.sidebar_popup(hit, [0, 0]);
                    let labels = popup.as_ref().map_or_else(String::new, menu_labels);
                    record(&self.diag, "sidebar_menu", &[("items", &labels)]);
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

    fn rail_cells(&self) -> Vec<SideHit> {
        self.sidebar_layout()
            .visible_rows()
            .map(|row| row.hit)
            .chain([SideHit::Bin, SideHit::Settings])
            .collect()
    }

    fn test_drive(&self, arg: &str) -> Option<SideHit> {
        let letter = arg.parse::<char>().ok()?.to_ascii_uppercase();
        self.sidebar
            .drives
            .iter()
            .position(|d| d.letter == letter)
            .map(SideHit::Drive)
    }

    fn test_menu_hit(&self, arg: &str) -> Option<Option<SideHit>> {
        use SideHit::*;
        if arg.is_empty() || arg == "blank" {
            return Some(None);
        }
        if let Some(hit) = self.test_drive(arg) {
            return Some(Some(hit));
        }
        for hit in [
            Toggle,
            Home,
            ColorLabelsToggle,
            FavoritesCaption,
            GroupToggle,
            CloudToggle,
            NetworkCaption,
            Bin,
            Help,
            Log,
            Workspace,
            Settings,
        ] {
            if format!("{hit:?}") == arg {
                return Some(Some(hit));
            }
        }
        let (kind, rest) = arg.split_once('(')?;
        let index: usize = rest.strip_suffix(')')?.parse().ok()?;
        let hit = match kind {
            "TagDot" => TagDot(index),
            "ColorLabel" => ColorLabel(index),
            "Favorite" => Favorite(index),
            "Drive" => Drive(index),
            "Cloud" => Cloud(index),
            "Network" => Network(index),
            _ => return None,
        };
        Some(Some(hit))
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
                &[("drop", "paths must be under oriel-tests")],
            );
            return;
        };
        let scale = self.sidebar_scale();
        let x = if self.sidebar.collapsed() {
            crate::sidebar::RAIL * 0.5
        } else {
            (left + right) * 0.5
        };
        self.win.services.drag.test = Some(TestDrop {
            paths,
            point: [x * scale, (top + bottom) * 0.5 * scale],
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
