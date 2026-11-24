use super::*;

impl App {
    pub(in crate::window) fn preview_waiting(&mut self) -> bool {
        if !self.win.preview_wait {
            return false;
        }
        self.refresh_preview_inputs();
        self.arm_preview_timer();
        self.win.preview_wait = self.win.active().preview.busy() && !self.closing;
        self.win.preview_wait
    }

    pub(in crate::window) fn test_preview_step(&mut self, step: &str) {
        let id = self.win.panes.active_id();
        let (verb, arg) = step.split_once(':').unwrap_or((step, ""));
        let key = match arg {
            "space" => "Space",
            "esc" => "Esc",
            _ => "",
        };
        match verb {
            "toggle" => self.toggle_preview(id),
            "header" => {
                let workspace = &self.win.panes.active_tab().workspace;
                if let Workspace::Classic { left, right, .. } = workspace {
                    match arg {
                        "left" => self.toggle_preview(*left),
                        "right" => self.toggle_preview(*right),
                        _ => (),
                    }
                }
            }
            "drag" if self.win.active().preview.visible() => {
                if let (Ok(dx), Some([left, _, right, _])) =
                    (arg.parse::<i32>(), self.win.active().preview.rect)
                {
                    let scale = self.g.dpi().max(96.0) / 96.0;
                    self.resize_preview(id, right - left - dx as f32 / scale);
                }
            }
            "copy" => {
                let row = self.win.active().preview.focused_row.or_else(|| {
                    // Dev steps cannot inject input; pick the first displayed value.
                    self.win.active().preview.result.as_ref().map(|_| 0)
                });
                if self.win.active().preview.visible() {
                    self.focus_preview(id, row);
                }
                let copied = self.copy_preview();
                record(
                    &self.diag,
                    "preview_copy",
                    &[("copied", &copied.to_string())],
                );
            }
            "key" if !key.is_empty() && self.win.active().preview.visible() => {
                let row = self.win.active().preview.focused_row;
                self.focus_preview(id, row);
                if let Ok(chord) = key.parse() {
                    let handled = self.preview_key(chord);
                    record(
                        &self.diag,
                        "preview_key",
                        &[
                            ("key", arg),
                            ("handled", &handled.to_string()),
                            (
                                "list_focus",
                                &(self.ui.input.focused == Some(self.ui.content)
                                    && !self.win.active().preview.focused)
                                    .to_string(),
                            ),
                        ],
                    );
                }
            }
            "wait" => {
                self.win.preview_wait = true;
                self.preview_waiting();
            }
            "state" => {
                self.refresh_preview_inputs();
                self.arm_preview_timer();
                self.log_preview_state();
            }
            _ => (),
        }
    }

    fn log_preview_state(&self) {
        for id in self.win.panes.visible() {
            let Some(pane) = self.win.panes.get(id) else {
                continue;
            };
            let p = &pane.preview;
            let slot = self.slot_of(id);
            let slot_name = match slot {
                Slot::Single => "single".into(),
                Slot::Left => "left".into(),
                Slot::Right => "right".into(),
                Slot::Multi(i) => format!("multi:{i}"),
            };
            let inert = match self.preview_surface(id) {
                Surface::Home => "home",
                Surface::Bin => "recycle_bin",
                Surface::Log => "log",
                Surface::Settings => "settings",
                Surface::Multi => "multi",
                _ => "",
            };
            let visible = inert.is_empty() && p.visible();
            let result = visible.then_some(p.result.as_ref()).flatten();
            let width = p.rect.filter(|_| visible).map_or(0.0, |r| r[2] - r[0]);
            let saved = oriel_preview::width(
                self.settings
                    .number_value(width_key(slot))
                    .map(|v| v as f32),
            );
            let generation = p.debounce.generation().to_string();
            let kind = result.map_or_else(|| "None".to_owned(), |r| format!("{:?}", r.kind()));
            let target = result.map_or_else(String::new, |r| r.path.to_string_lossy().into_owned());
            let empty = "";
            let mut fields = vec![
                ("slot", slot_name.as_str()),
                ("enabled", if p.enabled { "true" } else { "false" }),
                ("visible", if visible { "true" } else { "false" }),
                (
                    "collapsed",
                    if !visible && inert.is_empty() {
                        "true"
                    } else {
                        "false"
                    },
                ),
                ("inert_reason", inert),
                ("gen", &generation),
                ("type", &kind),
                ("display_name", result.map_or(empty, |r| r.name.as_str())),
                ("target_path", &target),
                (
                    "folder_info",
                    if result.is_some_and(|r| r.request.target.folder) {
                        "true"
                    } else {
                        "false"
                    },
                ),
                (
                    "show_folder_info",
                    if self
                        .settings
                        .bool_value("PreviewShowFolderInfo")
                        .unwrap_or(false)
                    {
                        "true"
                    } else {
                        "false"
                    },
                ),
                ("focused", if p.focused { "true" } else { "false" }),
            ];
            let width = width.to_string();
            let saved = saved.to_string();
            fields.extend([("width", width.as_str()), ("saved_width", saved.as_str())]);
            if result.is_some() {
                fields.extend(
                    pane.model
                        .strings
                        .preview_rows()
                        .into_iter()
                        .enumerate()
                        .filter_map(|(i, label)| p.value(i).map(|value| (label, value))),
                );
            }
            record(&self.diag, "preview_state", &fields);
        }
    }
}
