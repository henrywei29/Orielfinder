use super::*;
use crate::{demo::Slot, geometry::Rect, views::ViewMode, workspace::multi::Axis};

pub(in crate::window) const WM_TEST_CLICK_DONE: u32 = WM_APP + 54;

impl App {
    pub(in crate::window) fn dev_multi_start(&mut self, count: usize) {
        if self.win.active().location != Location::Folder {
            return;
        }
        let path = self.win.active().load.path.clone();
        if path.as_os_str().is_empty() {
            return;
        }
        let view = self.win.active().views.mode;
        let mut states = Vec::with_capacity(count - 1);
        for _ in 1..count {
            let Some(state) = self.create_pane(Some(path.clone()), Some(view)) else {
                return;
            };
            states.push(state);
        }
        let old = self.win.panes.active_id();
        let ids: Vec<_> = states
            .into_iter()
            .map(|state| self.win.panes.insert(state))
            .collect();
        let index = self.win.panes.active_tab;
        let tab = &mut self.win.panes.tabs[index];
        multi::enter(tab, Layout::Tiled, Arrangement::Grid, ids[0]);
        for &id in &ids[1..] {
            multi::add(&mut tab.workspace, id);
        }
        tab.workspace.activate(old);
        self.begin_multi_transition();
        self.apply_split_layout();
        for id in ids {
            self.start_pane(id, Location::Folder, Some(path.clone()));
            self.show_multi_pane(id);
        }
        self.finish_multi_transition(old);
        record(
            &self.diag,
            "dev_multi_start",
            &[("panes", &count.to_string())],
        );
    }

    fn pane_at_hook_index(&self, i: &str) -> Option<PaneId> {
        self.win
            .panes
            .active_tab()
            .workspace
            .pane_at_index(i.parse().ok()?)
    }

    fn test_multi_step(&mut self, verb: &str, rest: &str) {
        let (index, arg) = rest.split_once(':').unwrap_or((rest, ""));
        match verb {
            "mode" => {
                if let Ok(mode @ 0..=2) = rest.parse::<u8>() {
                    let old = self.stored_layout_mode();
                    self.split.layout_mode.get_or_insert(old);
                    self.save_workspace_number(MODE_KEY, mode);
                    self.apply_layout_setting(LayoutMode::from_setting(Some(f64::from(mode))));
                }
            }
            "toggle" => self.toggle_split(),
            "add" => self.add_multi_pane(),
            "close" => {
                if let Some(id) = self.pane_at_hook_index(index) {
                    self.close_multi_pane(id);
                }
            }
            "arrange" => {
                let value = match rest {
                    "h" => Arrangement::Horizontal,
                    "v" => Arrangement::Vertical,
                    "grid" => Arrangement::Grid,
                    _ => return,
                };
                self.arrange_multi(value);
            }
            "pane" => {
                if let Some(id) = self.pane_at_hook_index(index) {
                    self.activate_pane(id, false);
                    let dirty = self
                        .ui
                        .input
                        .focus(&self.ui.tree, Some(self.ui.content), false);
                    if dirty {
                        let _ = platform::post(self.hwnd, split::WM_PANE_SYNC);
                    }
                    changed(self, dirty);
                }
            }
            "f6" => {
                self.cycle_pane(rest == "back");
            }
            "go" => {
                if arg
                    .get(..9)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"D:\codex\"))
                    && arg.len() > 9
                    && !arg.contains("..")
                {
                    if let Some(id) = self.pane_at_hook_index(index) {
                        self.with_pane_id(id, |p, ctx| p.request_folder(ctx, arg.into(), None));
                    }
                }
            }
            "column" => {
                if let Ok(i) = rest.parse::<isize>() {
                    self.focus_test_miller_column(i);
                }
            }
            "view" => {
                let mode = match arg {
                    "miller" => ViewMode::MillerColumns,
                    "details" => ViewMode::Details,
                    "list" => ViewMode::List,
                    "icon" => ViewMode::IconMedium,
                    _ => return,
                };
                if let Some(id) = self.pane_at_hook_index(index) {
                    self.activate_pane(id, false);
                    self.with_pane(|p, ctx| p.switch_view(ctx, mode, "toolbar"));
                }
            }
            "header" => {
                if let Some(id) = self.pane_at_hook_index(index) {
                    self.activate_pane(id, false);
                    match arg {
                        "up" => self.with_pane(|p, ctx| p.execute(ctx, &Command::Up, false)),
                        "refresh" => {
                            self.with_pane(|p, ctx| p.execute(ctx, &Command::Refresh, false))
                        }
                        "close" => self.close_multi_pane(id),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    pub(in crate::window) fn log_multi_state(&self) {
        let tab = self.win.panes.active_tab();
        let workspace = &tab.workspace;
        let (shape, arrangement, columns, rows) = match workspace {
            Workspace::Pending(_) => return,
            Workspace::Single(_) => ("single", "-", &[][..], &[][..]),
            Workspace::Classic { .. } => ("classic", "-", &[][..], &[][..]),
            Workspace::Multi {
                layout,
                arrangement,
                col_weights,
                row_weights,
                ..
            } => (
                layout_name(*layout),
                arrangement_name(*arrangement),
                col_weights.as_slice(),
                row_weights.as_slice(),
            ),
        };
        let index = |id| {
            workspace
                .pane_ids()
                .position(|p| p == id)
                .map_or("-".into(), |i| i.to_string())
        };
        let focus = self
            .ui
            .input
            .focused
            .and_then(|id| self.ui.slot_of(id))
            .map_or_else(
                || "-".to_owned(),
                |s| match s {
                    Slot::Single | Slot::Left => "0".into(),
                    Slot::Right => "1".into(),
                    Slot::Multi(i) => i.to_string(),
                },
            );
        let parked_classic = usize::from(tab.parked.is_some());
        let parked_multi = tab
            .parked_multi
            .as_ref()
            .map_or(0, |w| w.pane_count().saturating_sub(1));
        let (edit_visible, edit_text) = self.edit.as_ref().map_or_else(
            || (false, String::new()),
            |edit| {
                // SAFETY: visibility query on our own live EDIT. Its native text
                // query does not dispatch any of the subclass's App handlers.
                (
                    unsafe { IsWindowVisible(edit.hwnd) }.as_bool(),
                    edit::text(edit.hwnd),
                )
            },
        );
        let mut fields = [
            ("shape", shape.to_owned()),
            ("mode", self.stored_layout_mode().setting().to_string()),
            ("arrangement", arrangement.to_owned()),
            ("col_weights", format!("{columns:?}")),
            ("row_weights", format!("{rows:?}")),
            (
                "add_enabled",
                (matches!(workspace, Workspace::Multi { .. }) && workspace.pane_count() < LIMIT)
                    .to_string(),
            ),
            ("parked", (parked_classic + parked_multi).to_string()),
            ("parked_classic", parked_classic.to_string()),
            ("parked_multi", parked_multi.to_string()),
            ("panes", workspace.pane_count().to_string()),
            ("active", index(workspace.active())),
            ("focused", focus),
            ("edit_visible", edit_visible.to_string()),
            ("edit_text", edit_text),
            (
                "edit_owner",
                self.edit_owner.map_or_else(|| "-".into(), index),
            ),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect::<Vec<_>>();
        for (i, id) in workspace.pane_ids().enumerate() {
            let Some(pane) = self.win.panes.get(id) else {
                continue;
            };
            let slot = self.slot_of(id);
            let rect = self
                .ui
                .column_rect(slot)
                .map(|r| self.ui.dip_rect(r))
                .map_or_else(
                    || "-".into(),
                    |[l, t, r, b]| format!("{l:.3},{t:.3},{:.3},{:.3}", r - l, b - t),
                );
            let z = match workspace {
                Workspace::Multi { panes, .. } => panes[i].z,
                _ => i as i32,
            };
            let view = pane.location.mode().unwrap_or(pane.views.mode);
            let miller = view == ViewMode::MillerColumns;
            let model = if miller {
                pane.views.miller.active_model(&pane.model)
            } else {
                &pane.model
            };
            let selection = model
                .selected_items()
                .filter_map(|id| model.entry(id).map(|e| e.name_string()))
                .collect::<Vec<_>>()
                .join("|");
            let count = if miller {
                pane.views.miller.column_count()
            } else {
                0
            };
            let column = if count == 0 {
                "-".into()
            } else {
                pane.views.miller.active_index().to_string()
            };
            for (name, value) in [
                ("index", i.to_string()),
                ("id", id.0.to_string()),
                ("rect", rect),
                ("z", z.to_string()),
                ("path", pane.navigation.current.display().to_string()),
                ("location", format!("{:?}", pane.location)),
                ("view", format!("{view:?}")),
                ("selection", selection),
                ("miller_columns", count.to_string()),
                ("active_column", column),
            ] {
                fields.push((format!("pane_{i}_{name}"), value));
            }
        }
        let fields: Vec<_> = fields
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        record(&self.diag, "multi_state", &fields);
    }
}

pub(in crate::window) fn run_pending_test(hwnd: HWND) {
    let Some(step) = with_app(|a| a.split.pending_multi_test.take()).flatten() else {
        return;
    };
    let (verb, rest) = step.split_once(':').unwrap_or((&step, ""));
    match verb {
        "click-path" | "click-content" => {
            let point = if verb == "click-path" {
                path_click_point(rest)
            } else {
                blank_content_point(rest)
            };
            if point.is_some_and(|point| post_click(hwnd, point)) {
                return; // Log after the posted mouse messages have run.
            }
        }
        "edit-text" => {
            if let Some(edit) = visible_edit() {
                set_test_edit_text(edit, rest);
            }
        }
        "edit-key" => {
            let key = match rest {
                "enter" => Some(VK_RETURN),
                "esc" => Some(VK_ESCAPE),
                _ => None,
            };
            if let Some((edit, key)) = visible_edit().zip(key) {
                // SAFETY: dispatch to our own EDIT subclass on its UI thread,
                // outside the App borrow, with the same key message as native input.
                unsafe {
                    SendMessageW(edit, WM_KEYDOWN, WPARAM(key.0 as usize), LPARAM(1));
                }
            }
        }
        "edit-chord" => test_edit_chord(rest),
        "edit-select" => {
            if let Some((start, end)) = rest.split_once(':') {
                if let (Some(edit), Ok(start), Ok(end)) =
                    (visible_edit(), start.parse(), end.parse())
                {
                    edit::select(edit, start, end);
                }
            }
        }
        "path" | "path-esc" => test_path(rest, verb == "path-esc"),
        "divider" | "divider-lost" => test_divider(hwnd, rest, verb == "divider-lost"),
        "float-move" | "float-resize" | "float-lost" | "grip" => test_pane_drag(hwnd, verb, rest),
        "press" => test_press(hwnd, rest),
        "host" => test_host(hwnd, rest),
        _ => {
            if matches!(verb, "toggle" | "mode" | "add" | "close" | "header") {
                rename::finish(false, false);
            }
            with_app(|a| a.test_multi_step(verb, rest));
            if verb == "f6" {
                sync_focus(false);
            }
        }
    }
    with_app(|a| a.log_multi_state());
}

fn visible_edit() -> Option<HWND> {
    let edit = with_app(|a| a.edit.as_ref().map(|e| e.hwnd)).flatten()?;
    // SAFETY: visibility query on our own live EDIT.
    unsafe { IsWindowVisible(edit) }.as_bool().then_some(edit)
}

fn test_edit_chord(chord: &str) {
    let key = match chord {
        "ctrl+c" => b'C',
        "ctrl+v" => b'V',
        "ctrl+x" => b'X',
        "ctrl+z" => b'Z',
        "ctrl+a" => b'A',
        _ => return,
    };
    let Some(edit) = visible_edit() else { return };
    let Some((passed, suppressed)) = edit::send_test_chord(edit, key) else {
        return;
    };
    let edit_text = edit::text(edit);
    with_app(|a| {
        record(
            &a.diag,
            "edit_chord",
            &[
                ("chord", chord),
                ("passed", if passed { "true" } else { "false" }),
                ("suppressed", if suppressed { "true" } else { "false" }),
                ("edit_text", &edit_text),
            ],
        );
    });
}

fn centre(rect: Rect) -> POINT {
    POINT {
        x: rect.left + (rect.right - rect.left) / 2,
        y: rect.top + (rect.bottom - rect.top) / 2,
    }
}

fn parse_edge(name: &str) -> Option<Edge> {
    [
        Edge::N,
        Edge::S,
        Edge::E,
        Edge::W,
        Edge::Ne,
        Edge::Nw,
        Edge::Se,
        Edge::Sw,
    ]
    .into_iter()
    .find(|edge| edge.name() == name)
}

/// Prefer the centre of an exposed grip or edge, then find an exposed pixel
/// along it. An occluded pane cannot be grabbed through an overlapping pane.
fn drag_start(a: &App, id: PaneId, edge: Option<Edge>) -> Option<POINT> {
    let slot @ Slot::Multi(_) = a.slot_of(id) else {
        return None;
    };
    let at = |x, y| (a.pane_drag_at(POINT { x, y }) == Some((id, edge))).then_some(POINT { x, y });
    if let Some(edge) = edge {
        let r = a.ui.column_rect(slot)?;
        let c = centre(r);
        let (l, t, rgt, b) = (r.left, r.top, r.right - 1, r.bottom - 1);
        match edge {
            Edge::Nw => at(l, t),
            Edge::Ne => at(rgt, t),
            Edge::Sw => at(l, b),
            Edge::Se => at(rgt, b),
            Edge::N | Edge::S => {
                let y = if edge == Edge::N { t } else { b };
                at(c.x, y).or_else(|| (l..=rgt).find_map(|x| at(x, y)))
            }
            Edge::E | Edge::W => {
                let x = if edge == Edge::E { rgt } else { l };
                at(x, c.y).or_else(|| (t..=b).find_map(|y| at(x, y)))
            }
        }
    } else {
        let rect = a.ui.rects.get(a.ui.bank(slot).multi?.grip)?;
        let c = centre(rect);
        at(c.x, c.y).or_else(|| {
            (rect.top..rect.bottom).find_map(|y| (rect.left..rect.right).find_map(|x| at(x, y)))
        })
    }
}

fn test_pane_drag(hwnd: HWND, verb: &str, rest: &str) {
    let mut parts = rest.split(':');
    let Some(index) = parts.next() else { return };
    let edge = if verb == "float-resize" {
        let Some(edge) = parts.next().and_then(parse_edge) else {
            return;
        };
        Some(edge)
    } else {
        None
    };
    let gesture = with_app(|a| {
        if a.ui.is_floating() == (verb == "grip") {
            return None;
        }
        let start = drag_start(a, a.pane_at_hook_index(index)?, edge)?;
        let delta = if verb == "grip" {
            let target = a.pane_at_hook_index(parts.next()?)?;
            let end = centre(a.ui.column_rect(a.slot_of(target))?);
            [end.x - start.x, end.y - start.y]
        } else {
            [parts.next()?.parse().ok()?, parts.next()?.parse().ok()?]
        };
        Some((start, delta))
    })
    .flatten();
    if let Some((start, delta)) = gesture {
        test_drag(hwnd, start, delta, verb == "float-lost");
    }
}

fn path_click_point(target: &str) -> Option<POINT> {
    with_app(|a| {
        let id = match (&a.win.panes.active_tab().workspace, target) {
            (Workspace::Classic { left, .. }, "left") => Some(*left),
            (Workspace::Classic { right, .. }, "right") => Some(*right),
            _ => a.pane_at_hook_index(target),
        }?;
        let bank = a.ui.bank(a.slot_of(id));
        let rect = a.ui.rects.get(bank.path)?;
        let point = centre(rect);
        let pane = a.win.panes.get(id)?;
        let scale = a.g.dpi().max(96.0) / 96.0;
        let hits_edit = |x| {
            a.ui.hit_test(x, point.y) == Some(bank.path)
                && a.ui.floating_edge_at(x, point.y).is_none()
                && (bank.multi.is_some()
                    || pane.address.hit(x as f32 / scale, point.y as f32 / scale)
                        == crate::pane::address::Hit::Empty)
        };
        if bank.multi.is_some() {
            return hits_edit(point.x).then_some(point);
        }
        // Classic breadcrumbs keep their own click actions. Use the centre if
        // blank, or the nearest exposed part of the box that enters editing.
        (rect.left..rect.right)
            .filter(|&x| hits_edit(x))
            .min_by_key(|&x| x.abs_diff(point.x))
            .map(|x| POINT { x, y: point.y })
    })
    .flatten()
}

fn blank_content_point(index: &str) -> Option<POINT> {
    with_app(|a| {
        let id = a.pane_at_hook_index(index)?;
        let slot @ Slot::Multi(_) = a.slot_of(id) else {
            return None;
        };
        let bank = a.ui.bank(slot);
        let r = a.ui.rects.get(bank.content)?;
        let c = centre(r);
        let pane = a.win.panes.get(id)?;
        let scale = a.g.dpi().max(96.0) / 96.0;
        let blank = |x, y| {
            a.ui.hit_test(x, y) == Some(bank.content)
                && a.ui.floating_edge_at(x, y).is_none()
                && match pane.location {
                    Location::Folder => pane
                        .views
                        .active()
                        .item_at(&pane.model, x as f32, y as f32)
                        .is_none(),
                    Location::Home => pane
                        .home_page
                        .hit(x as f32 / scale, y as f32 / scale)
                        .is_none(),
                    Location::RecycleBin => false,
                }
        };
        [r.bottom - 18, c.y, r.top + 38].into_iter().find_map(|y| {
            [c.x, r.right - 18, r.left + 18]
                .into_iter()
                .find(|&x| r.contains(x, y) && blank(x, y))
                .map(|x| POINT { x, y })
        })
    })
    .flatten()
}

fn test_press(hwnd: HWND, index: &str) {
    if let Some(point) = blank_content_point(index) {
        send_pointer(hwnd, WM_LBUTTONDOWN, point);
        send_pointer(hwnd, WM_LBUTTONUP, point);
    }
}

fn test_host(hwnd: HWND, rest: &str) {
    let Some((Ok(w @ 1..=16_000), Ok(h @ 1..=16_000))) = rest
        .split_once(':')
        .map(|(w, h)| (w.parse::<u32>(), h.parse::<u32>()))
    else {
        return;
    };
    // SAFETY: this Dev hook owns the live window on this thread; the
    // placement and WM_SIZE callbacks may re-enter without an APP borrow.
    unsafe {
        if IsZoomed(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let mut outer = RECT::default();
        let mut client = RECT::default();
        if GetWindowRect(hwnd, &mut outer).is_ok() && GetClientRect(hwnd, &mut client).is_ok() {
            let scale = f64::from(GetDpiForWindow(hwnd).max(96)) / 96.0;
            let width =
                (f64::from(w) * scale).round() as i32 + (outer.right - outer.left) - client.right;
            let height =
                (f64::from(h) * scale).round() as i32 + (outer.bottom - outer.top) - client.bottom;
            let _ = SetWindowPos(
                hwnd,
                HWND::default(),
                0,
                0,
                width,
                height,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

fn pointer_params(msg: u32, point: POINT) -> (WPARAM, LPARAM) {
    let word = |px: i32| px.clamp(i16::MIN as i32, i16::MAX as i32) as u16;
    let lp = LPARAM((usize::from(word(point.x)) | (usize::from(word(point.y)) << 16)) as isize);
    let wp = WPARAM(usize::from(matches!(msg, WM_LBUTTONDOWN | WM_MOUSEMOVE)));
    (wp, lp)
}

fn post_click(hwnd: HWND, point: POINT) -> bool {
    for msg in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
        let (wp, lp) = pointer_params(msg, point);
        if platform::post_params(hwnd, msg, wp.0, lp.0).is_err() {
            return false;
        }
    }
    platform::post(hwnd, WM_TEST_CLICK_DONE).is_ok()
}

fn send_pointer(hwnd: HWND, msg: u32, point: POINT) {
    let (wp, lp) = pointer_params(msg, point);
    // SAFETY: dispatches the real client handler on the owner thread, outside
    // the App borrow. All arguments are inline message values.
    unsafe {
        wndproc(hwnd, msg, wp, lp);
    }
}

fn test_drag(hwnd: HWND, start: POINT, [dx, dy]: [i32; 2], lost: bool) {
    send_pointer(hwnd, WM_LBUTTONDOWN, start);
    if !with_app(|a| a.split_dragging()).unwrap_or(false) {
        send_pointer(hwnd, WM_LBUTTONUP, start);
        return;
    }
    let offset = |dx, dy| POINT {
        x: start.x.saturating_add(dx),
        y: start.y.saturating_add(dy),
    };
    for step in 1..=3 {
        let part = |delta: i32| (i64::from(delta) * step / 3) as i32;
        send_pointer(hwnd, WM_MOUSEMOVE, offset(part(dx), part(dy)));
    }
    if lost {
        send_pointer(hwnd, WM_CAPTURECHANGED, POINT::default());
        // SAFETY: release only capture obtained by our real handler.
        unsafe {
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
        }
        send_pointer(
            hwnd,
            WM_MOUSEMOVE,
            offset(dx.saturating_add(40), dy.saturating_add(40)),
        );
    } else {
        send_pointer(hwnd, WM_LBUTTONUP, offset(dx, dy));
    }
}

fn test_path(rest: &str, escape: bool) {
    let Some((index, text)) = rest.split_once(':') else {
        return;
    };
    let edit = with_app(|a| {
        let id = a.pane_at_hook_index(index)?;
        let slot = a.slot_of(id);
        if !matches!(slot, Slot::Multi(_)) {
            return None;
        }
        let edit = a.edit.as_ref()?.hwnd;
        a.activate_pane(id, false);
        a.on_pane(id, |p, ctx| ctx.changed(p.s.address.clear_error()));
        a.ui.input.focus(&a.ui.tree, Some(a.ui.path), true);
        Some(edit)
    })
    .flatten();
    let Some(edit) = edit else { return };
    update_edit_layout();
    sync_focus(true);
    if set_test_edit_text(edit, text) {
        execute(if escape {
            Command::FocusContent
        } else {
            Command::SubmitPath
        });
    }
}

fn set_test_edit_text(edit: HWND, text: &str) -> bool {
    let text: Vec<_> = text.encode_utf16().chain(Some(0)).collect();
    // SAFETY: the Dev runner is on the owning UI thread; no APP borrow and a
    // NUL-terminated buffer for the synchronous EDIT update.
    unsafe { SetWindowTextW(edit, PCWSTR(text.as_ptr())) }.is_ok()
}

fn test_divider(hwnd: HWND, rest: &str, lost: bool) {
    let mut fields = rest.split(':');
    let axis = match fields.next() {
        Some("col") => Axis::Column,
        Some("row") => Axis::Row,
        _ => return,
    };
    let Some((Ok(index), Ok(delta))) = fields
        .next()
        .map(str::parse::<usize>)
        .zip(fields.next().map(str::parse::<i32>))
    else {
        return;
    };
    let start = with_app(|a| {
        let host = a.ui.rects.get(a.ui.host)?;
        let divider =
            a.ui.multi_dividers()
                .iter()
                .find(|d| d.axis == axis && d.index == index)?;
        let offset = (divider.at * f64::from(a.ui.dpi().max(96)) / 96.0).round() as i32;
        Some(match axis {
            Axis::Column => POINT {
                x: host.left + offset,
                y: host.top + 1,
            },
            Axis::Row => POINT {
                x: host.left + 1,
                y: host.top + offset,
            },
        })
    })
    .flatten();
    let Some(start) = start else { return };
    let point = |delta: i32| {
        let (x, y) = match axis {
            Axis::Column => (start.x.saturating_add(delta), start.y),
            Axis::Row => (start.x, start.y.saturating_add(delta)),
        };
        let word = |px: i32| px.clamp(i16::MIN as i32, i16::MAX as i32) as u16;
        LPARAM((usize::from(word(x)) | (usize::from(word(y)) << 16)) as isize)
    };
    if split::message(hwnd, WM_LBUTTONDOWN, WPARAM(1), point(0)).is_none() {
        return;
    }
    for step in 1..=3 {
        let part = (i64::from(delta) * step / 3) as i32;
        let _ = split::message(hwnd, WM_MOUSEMOVE, WPARAM(1), point(part));
    }
    if lost {
        let _ = split::message(hwnd, WM_CAPTURECHANGED, WPARAM(0), LPARAM(0));
        // SAFETY: release only capture obtained by our real divider handler.
        unsafe {
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
        }
        let _ = split::message(
            hwnd,
            WM_MOUSEMOVE,
            WPARAM(1),
            point(delta.saturating_add(40)),
        );
    } else {
        let _ = split::message(hwnd, WM_LBUTTONUP, WPARAM(0), point(delta));
    }
}
