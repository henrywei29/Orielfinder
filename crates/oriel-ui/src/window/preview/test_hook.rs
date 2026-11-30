use super::*;

impl App {
    pub(in crate::window) fn test_pdf_step(&mut self, step: &str) {
        let id = self.win.panes.active_id();
        let (verb, arg) = step.split_once(':').unwrap_or((step, ""));
        let edit_action = match verb {
            "page-edit" => Some(0),
            "page-edit-cancel" => Some(1),
            "page-edit-commit" => arg
                .parse::<usize>()
                .ok()
                .filter(|&page| (1..=999_999).contains(&page))
                .map(|page| page + 1),
            _ => None,
        };
        if let Some(action) = edit_action {
            // SAFETY: defer this Dev-only native EDIT action beyond the App borrow.
            unsafe {
                let _ = PostMessageW(
                    self.hwnd,
                    pdf_edit::WM_TEST_PDF_PAGE_EDIT,
                    WPARAM(action),
                    LPARAM(id.0 as isize),
                );
            }
            return;
        }
        if verb != "state" {
            self.cancel_preview_pdf_edit();
        }
        let p = &mut self.win.active_mut().preview;
        let stamp = p.start_input(&self.diag, InputKind::Key);
        let Some(reader) = &mut p.pdf else {
            return;
        };
        match verb {
            "page" | "thumb-jump" if verb == "page" || reader.thumbs_open() => {
                let Some(page) = arg.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) else {
                    return;
                };
                reader.jump(page);
            }
            "zoom" if reader.zoom_arg(arg) => {}
            "thumbs" => reader.toggle_thumbs(),
            "select" => {
                let mut parts = arg.split(':').map(str::parse::<usize>);
                let (Some(Ok(page)), Some(Ok(from)), Some(Ok(to)), None) =
                    (parts.next(), parts.next(), parts.next(), parts.next())
                else {
                    return;
                };
                let Some(page) = page.checked_sub(1) else {
                    return;
                };
                reader.select(page, from, Some(to));
            }
            "select-all" => reader.select(reader.page(), 0, None),
            "copy" => reader.copy(self.hwnd, &self.diag),
            "state" => {
                reader.log_state(&self.diag, &id.0.to_string());
                return;
            }
            _ => return,
        }
        p.queue_input(stamp);
        changed(self, true);
    }

    pub(in crate::window) fn test_pdf_host_step(&mut self, step: &str) {
        let Some(host) = oriel_shell::pdf::PdfHost::existing() else {
            return;
        };
        match step {
            "crash" => {
                if let Err(error) = host.kill_host_for_test() {
                    record(&self.diag, "pdf_host", &[("error", &format!("{error:?}"))]);
                }
            }
            "state" => pdf::log_host(host, &self.diag, true),
            _ => {}
        }
    }

    pub(in crate::window) fn test_office_step(&mut self, step: &str) {
        if let Some(ms) = step.strip_prefix("delay:").and_then(|arg| arg.parse().ok()) {
            if let Ok(host) = oriel_shell::office::OfficeHost::global() {
                host.delay_next(ms);
            }
        }
    }

    pub(in crate::window) fn test_office_host_state(&mut self) {
        let Some(host) = oriel_shell::office::OfficeHost::existing() else {
            record(&self.diag, "office_host", &[("pid", "0"), ("owned", "[]")]);
            return;
        };
        host.state(|state| {
            let (pid, owned) = state.map_or((0, Vec::new()), |state| (state.pid, state.owned));
            let owned = owned
                .into_iter()
                .map(|(app, pid)| format!(r#"{{"app":"{}","pid":{pid}}}"#, app.label()))
                .collect::<Vec<_>>()
                .join(",");
            hub::hub_event(
                "office_host",
                &[("pid", &pid.to_string()), ("owned", &format!("[{owned}]"))],
            );
        });
    }
}
use oriel_preview::panel::Axis;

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

    pub(in crate::window) fn test_preview_theme(&mut self, arg: &str) {
        let dark = match arg {
            "light" => false,
            "dark" => true,
            _ => return,
        };
        self.win.preview_theme_override = true;
        self.set_preview_dark(dark);
    }

    pub(in crate::window) fn test_preview_step(&mut self, step: &str) {
        let id = self.win.panes.active_id();
        let (verb, arg) = step.split_once(':').unwrap_or((step, ""));
        match verb {
            "ocr-no-language" => {
                oriel_shell::ocr::force_no_language_for_test(arg != "0");
            }
            "ocr-select-all" => {
                let selected = self
                    .win
                    .active_mut()
                    .preview
                    .image_text
                    .as_mut()
                    .is_some_and(ImageText::select_all);
                changed(self, selected);
            }
            "ocr-copy" => {
                if let Some(text) = &self.win.active().preview.image_text {
                    text.copy(self.hwnd, &self.diag);
                }
            }
            "play" => self.preview_media_action(id, media::Action::Play),
            "pause" => self.preview_media_action(id, media::Action::Pause),
            "seek-to" => {
                if let Some(seconds) = arg.parse::<f64>().ok().filter(|time| time.is_finite()) {
                    self.preview_media_action(id, media::Action::Seek(seconds));
                }
            }
            "player-state" => self.test_player_state(),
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
                    self.resize_preview(
                        id,
                        (right - left - dx as f32 / scale).max(oriel_preview::panel::MIN_WIDTH),
                        InputKind::Drag,
                    );
                }
            }
            "width" => {
                if let Some(width) = arg.parse::<f32>().ok().filter(|n| n.is_finite()) {
                    self.resize_preview(id, width, InputKind::Width);
                    self.prepare_preview();
                }
            }
            "scroll" | "hscroll" => {
                if let Some(amount) = arg.parse::<f32>().ok().filter(|n| n.is_finite()) {
                    let axis = if verb == "hscroll" {
                        Axis::Horizontal
                    } else {
                        Axis::Vertical
                    };
                    self.preview_scroll_hook(id, axis, amount);
                }
            }
            "zoom" => {
                if let Some(action) = image::ZoomAction::parse(arg) {
                    let zoomed = self.preview_zoom(id, action, None);
                    record(
                        &self.diag,
                        "preview_zoom",
                        &[("action", arg), ("zoomed", &zoomed.to_string())],
                    );
                }
            }
            // wheel:<delta>:<mods>:<x>:<y>, mods = none | ctrl | alt | shift joined by ',' ('+' separates ops),
            // (x, y) in DIP relative to the image viewport's top-left corner.
            "wheel" => {
                let parts: Vec<_> = arg.split(':').collect();
                let viewport = self.win.active().preview.image_viewport();
                if let ([delta, mods, x, y], Some(viewport)) = (parts.as_slice(), viewport) {
                    let (Ok(delta), Ok(x), Ok(y)) =
                        (delta.parse::<i16>(), x.parse::<f32>(), y.parse::<f32>())
                    else {
                        return;
                    };
                    let modifiers =
                        ["ctrl", "alt", "shift"].map(|m| mods.split(',').any(|k| k == m));
                    let point = [viewport[0] + x, viewport[1] + y];
                    let zoomed = self.preview_wheel_zoom(id, point, delta, modifiers);
                    if !zoomed {
                        let axis = if modifiers[2] {
                            Axis::Horizontal
                        } else {
                            Axis::Vertical
                        };
                        self.scroll_preview_at(id, point, axis, -f32::from(delta) * 0.5);
                    }
                    record(
                        &self.diag,
                        "preview_wheel",
                        &[("mods", mods), ("zoomed", &zoomed.to_string())],
                    );
                }
            }
            "pan" => {
                if let Some((dx, dy)) = arg.split_once(':') {
                    if let (Ok(dx), Ok(dy)) = (dx.parse::<f32>(), dy.parse::<f32>()) {
                        self.preview_pan(id, [dx, dy]);
                    }
                }
            }
            "select-all" => {
                self.focus_preview(id, None);
                let selected = self.win.active_mut().preview.select_text_all();
                changed(self, selected);
            }
            "hash-copy" => {
                let copied = self.copy_preview_hash(id);
                record(
                    &self.diag,
                    "preview_hash_copy",
                    &[("copied", &copied.to_string())],
                );
            }
            "copy" => {
                if self.win.active().preview.text_focused {
                    let copied = self.copy_preview();
                    record(
                        &self.diag,
                        "preview_copy",
                        &[("copied", &copied.to_string())],
                    );
                    return;
                }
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
            "key" if self.win.active().preview.rect.is_some() => {
                if let Some(chord) = preview_test_key(arg) {
                    self.focus_preview_for_hook(id);
                    let entry = self.resolve_shortcut(chord, 0);
                    let handled = self.preview_key(chord, entry.map(|entry| &entry.command));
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

    fn test_player_state(&mut self) {
        self.refresh_preview_inputs();
        let pane = self.win.active_mut();
        let p = &mut pane.preview;
        let (started, live, created) = media_engine::diagnostics();
        let mut fields = vec![
            ("mf_started", started.to_string()),
            ("live_engines", live.to_string()),
            ("engines_created", created.to_string()),
        ];
        fields.extend(p.player.as_mut().map_or_else(
            || {
                vec![
                    ("player_state", "poster".into()),
                    ("frames_drawn", "0".into()),
                ]
            },
            |player| player.diagnostic_fields(pane.model.strings),
        ));
        fields.extend(p.result.iter().flat_map(|result| {
            [
                "file_type",
                "size",
                "created",
                "modified",
                "resolution",
                "duration",
                "artist",
                "album",
                "bitrate",
            ]
            .into_iter()
            .zip(result.values.iter().cloned())
        }));
        if let Some(media) = p.media() {
            fields.extend([
                ("media_kind", format!("{:?}", media.kind)),
                ("media_has_poster", media.poster.is_some().to_string()),
            ]);
        }
        let fields: Vec<_> = fields
            .iter()
            .map(|(key, value)| (*key, value.as_str()))
            .collect();
        record(&self.diag, "preview_media_state", &fields);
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
            let visible = inert.is_empty() && p.rect.is_some();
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
            let scale = p.scale().to_string();
            let width = width.to_string();
            let saved = saved.to_string();
            let scroll = p.scroll_fields();
            fields.extend([
                ("width", width.as_str()),
                ("saved_width", saved.as_str()),
                ("scale", scale.as_str()),
            ]);
            fields.extend(scroll.iter().map(|(key, value)| (*key, value.as_str())));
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
            let renderer = if id == self.win.panes.active_id() {
                renderer_fields(p, result)
            } else {
                Vec::new()
            };
            fields.extend(renderer.iter().map(|(key, value)| (*key, value.as_str())));
            let ocr = p.ocr_fields();
            fields.extend(ocr.iter().map(|(key, value)| (*key, value.as_str())));
            fields.push((
                "ocr_notice",
                p.ocr_notice
                    .filter(|(_, deadline)| *deadline > self.preview_now())
                    .map_or("", |(notice, _)| pane.model.strings.ocr_notice(notice)),
            ));
            record(&self.diag, "preview_state", &fields);
        }
    }
}

fn preview_test_key(name: &str) -> Option<KeyChord> {
    let name = name.to_ascii_lowercase();
    let (ctrl, name) = name
        .strip_prefix("ctrl+")
        .map_or((false, name.as_str()), |key| (true, key));
    let vk = match name {
        "esc" => 27,
        "space" => 32,
        "pageup" => 33,
        "pagedown" => 34,
        "end" => 35,
        "home" => 36,
        "left" => 37,
        "up" => 38,
        "right" => 39,
        "down" => 40,
        _ => return None,
    };
    (!ctrl || matches!(vk, 35 | 36)).then_some(KeyChord {
        ctrl,
        vk,
        alt: false,
        shift: false,
    })
}

fn renderer_fields(
    preview: &State,
    result: Option<&worker::PreviewResult>,
) -> Vec<(&'static str, String)> {
    let hash = result.map_or(&HashState::Off, |r| &r.hash);
    let (hash_state, hash_value) = match hash {
        HashState::Off => ("off", ""),
        HashState::Running => ("running", ""),
        HashState::Done(value) => ("done", value.as_str()),
        HashState::TooLarge => ("too_large", ""),
        HashState::Hidden => ("hidden", ""),
    };
    let mut fields = vec![
        (
            "payload",
            result.map_or("none", |r| r.payload.kind()).into(),
        ),
        (
            "type_name",
            result.map_or("", |r| r.values[0].as_str()).into(),
        ),
        (
            "header_icon",
            result.is_some_and(|r| r.icon.is_some()).to_string(),
        ),
        ("hash_state", hash_state.into()),
        ("hash_value", hash_value.into()),
        (
            "hash_copied",
            preview.hash_copied_until.is_some().to_string(),
        ),
        (
            "highlight_scheme",
            if preview.dark { "dark" } else { "light" }.into(),
        ),
        (
            "type_area_rect",
            preview
                .type_rect()
                .map_or_else(String::new, |rect| format!("{rect:?}")),
        ),
        ("zoom_modifier", preview.zoom_modifier.to_string()),
    ];
    match result.map(|r| &r.payload) {
        Some(Payload::Text(text)) => fields.extend([
            ("text_encoding", text.encoding.name().into()),
            ("text_code_page", text.encoding.code_page().to_string()),
            ("text_chars", text.chars.to_string()),
            ("text_truncated", text.truncated.to_string()),
            (
                "highlight_language",
                text.language.map_or("", |language| language.name()).into(),
            ),
            ("highlight_spans", text.spans.len().to_string()),
        ]),
        Some(Payload::Hex(hex)) => fields.push(("hex_lines", hex.lines.join("\n"))),
        Some(Payload::Archive(archive)) => {
            fields.push(("archive_file_size", archive.file_size.to_string()));
            if let Some(listing) = &archive.listing {
                fields.extend([
                    ("archive_files", listing.files.to_string()),
                    ("archive_folders", listing.folders.to_string()),
                    ("archive_compressed", listing.compressed.to_string()),
                    ("archive_original", listing.original.to_string()),
                    (
                        "archive_first_rows",
                        listing
                            .rows
                            .iter()
                            .take(8)
                            .map(|r| {
                                format!(
                                    "{}{} {}",
                                    "  ".repeat(r.depth),
                                    r.name,
                                    r.children
                                        .map_or_else(|| r.size.to_string(), |n| format!("({n})"))
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n"),
                    ),
                ]);
            }
        }
        Some(Payload::Font(font)) => {
            if let Some(info) = &font.info {
                fields.extend([
                    ("font_parsed_family", info.family.clone()),
                    ("font_parsed_faces", info.faces.to_string()),
                ]);
            }
            fields.push(("font_badge", font.badge.clone()));
        }
        Some(Payload::Media(media)) => fields.extend([
            ("media_kind", format!("{:?}", media.kind)),
            ("media_has_poster", media.poster.is_some().to_string()),
        ]),
        _ => (),
    }
    fields.extend(preview.image_fields());
    fields
}
