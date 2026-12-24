//! Dev hooks for the Quick Look smoke (`ql:` steps of the ops runner) and its timing events.
use super::*;

impl Window {
    pub(super) fn test_pdf_step(&mut self, verb: &str, arg: &str) {
        let Some(reader) = &mut self.state.pdf else {
            return;
        };
        match verb {
            "pdf-page" => {
                let Some(page) = arg.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) else {
                    return;
                };
                reader.jump(page);
            }
            "pdf-zoom" if reader.zoom_arg(arg) => {}
            "pdf-thumbs" => reader.toggle_thumbs(),
            "pdf-select" => {
                let mut parts = arg.split(':').map(str::parse::<usize>);
                if let (Some(Ok(page)), Some(Ok(from)), Some(Ok(to)), None) =
                    (parts.next(), parts.next(), parts.next(), parts.next())
                {
                    if let Some(page) = page.checked_sub(1) {
                        reader.select(page, from, Some(to));
                    }
                }
            }
            "pdf-select-all" => reader.select(reader.page(), 0, None),
            "pdf-copy" => reader.copy(self.hwnd, &self.diag),
            _ => return,
        }
        self.input(InputKind::Key);
        invalidate(self.hwnd);
    }
}

impl App {
    /// The ops runner holds its next step while a `ql:wait` load is in flight.
    pub(in crate::window) fn quick_look_waiting(&mut self) -> bool {
        let Some(window) = self.win.quick_look.as_mut() else {
            return self.quick_look_requested.is_some();
        };
        if window.wait {
            window.wait = !window.closing
                && (window.busy
                    || window.paint_at.is_some()
                    || window.ink_waiting()
                    || window.image_text_busy()
                    || window
                        .state
                        .pdf
                        .as_ref()
                        .is_some_and(|reader| reader.busy_for_hook()));
        }
        window.wait
    }

    pub(in crate::window) fn test_quick_look_step(&mut self, step: &str) {
        let (verb, arg) = step.split_once(':').unwrap_or((step, ""));
        if verb.starts_with("ink-") {
            let save = self
                .win
                .quick_look
                .as_mut()
                .is_some_and(|window| window.test_ink_step(verb, arg));
            if save {
                self.quick_look_ink_save();
            }
            return;
        }
        if verb.starts_with("pdf-") {
            if let Some(window) = &mut self.win.quick_look {
                window.test_pdf_step(verb, arg);
            }
            return;
        }
        match verb {
            "open" => self.open_quick_look(Instant::now()),
            "toggle" => match &mut self.win.quick_look {
                Some(window) => window.request_close(),
                None if self.quick_look_requested.take().is_none() => {
                    self.open_quick_look(Instant::now());
                }
                None => {}
            },
            "close" => {
                self.quick_look_requested = None;
                if let Some(window) = &mut self.win.quick_look {
                    window.request_close();
                }
            }
            "next" => self.quick_look_command(Key::Right),
            "prev" => self.quick_look_command(Key::Left),
            "key" => {
                let key = match arg {
                    "left" => Key::Left,
                    "right" => Key::Right,
                    "up" => Key::Up,
                    "down" => Key::Down,
                    "pgup" => Key::PageUp,
                    "pgdn" => Key::PageDown,
                    "home" => Key::Home,
                    "end" => Key::End,
                    "space" => Key::Space,
                    "esc" => Key::Escape,
                    _ => return,
                };
                self.quick_look_command(key);
            }
            "rotate" => {
                if let Some(window) = &mut self.win.quick_look {
                    window.rotate();
                }
            }
            "play" | "pause" | "seek-to" => {
                let action = match verb {
                    "play" => Action::Play,
                    "pause" => Action::Pause,
                    _ => match arg.parse::<f64>().ok().filter(|s| s.is_finite()) {
                        Some(seconds) => Action::Seek(seconds),
                        None => return,
                    },
                };
                if let Some(window) = &mut self.win.quick_look {
                    window.media_action(action);
                }
            }
            "act" => {
                use actions::Act;
                let act = match arg {
                    "extract-here"
                        if self.win.quick_look.as_ref().is_some_and(|w| {
                            crate::pane::ops::archive_test_path(&w.selection.target.path)
                        }) =>
                    {
                        Act::ExtractHere
                    }
                    "rotate" => Act::Rotate,
                    "save" => Act::SaveRotation,
                    "copy-text" => Act::CopyText,
                    "copy-path" => Act::CopyPath,
                    "open" => Act::Open,
                    "open-with" => Act::OpenWith,
                    "properties" => Act::Properties,
                    "new-tab" => Act::NewTab,
                    "terminal" => Act::Terminal,
                    _ => return,
                };
                self.quick_look_act(act);
            }
            "delete" => self.quick_look_delete(arg == "permanent"),
            "wait" => {
                if let Some(window) = &mut self.win.quick_look {
                    window.wait = true;
                }
                self.quick_look_waiting();
            }
            "state" => self.log_quick_look_state(),
            // M6.9: force the OCR language lookup to fail (Dev identity only).
            "ocr-no-language" => {
                oriel_shell::ocr::force_no_language_for_test(arg != "0");
            }
            "ocr-select-all" | "ocr-copy" => {
                if let Some(window) = &mut self.win.quick_look {
                    window.image_text_key(if verb == "ocr-copy" { 0x43 } else { 0x41 });
                }
            }
            _ => (),
        }
    }

    fn log_quick_look_state(&mut self) {
        self.sync_quick_look();
        let Some(window) = self.win.quick_look.as_mut() else {
            record(&self.diag, "quicklook_state", &[("open", "false")]);
            return;
        };
        if let Some(reader) = &window.state.pdf {
            reader.log_state(&window.diag, "quicklook");
        }
        let mut rect = RECT::default();
        // SAFETY: synchronous read of our own HWND's screen rectangle.
        unsafe {
            let _ = GetWindowRect(window.hwnd, &mut rect);
        }
        let mut main = RECT::default();
        // SAFETY: as above, for the owning main window.
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut main);
        }
        let siblings = window.selection.siblings;
        let kind = format!("{:?}", window.kind());
        let payload = window
            .state
            .result
            .as_ref()
            .map_or("none", |result| result.payload.kind());
        let scroll = match window.state.result.as_ref().map(|r| &r.payload) {
            Some(Payload::Markdown(_) | Payload::Csv(..)) => window.document.scroll[1],
            Some(payload) if payload.document().is_some() => {
                window.state.viewport.vertical_offset()
            }
            _ => window.state.scroll,
        };
        let size = window
            .state
            .result
            .as_ref()
            .and_then(|r| r.folder_size)
            .map_or_else(String::new, |size| format!("{size:?}"));
        let count = window
            .state
            .result
            .as_ref()
            .and_then(|r| r.folder_count)
            .map_or_else(String::new, |count| count.to_string());
        let (title, name) = (window.title(), window.name().into_owned());
        let image = window
            .state
            .image_view
            .as_ref()
            .map_or_else(String::new, |view| format!("{:?}", view.dest()));
        let mut fields = vec![
            ("lang", window.strings.lang().code().to_owned()),
            ("lang_generation", window.language.generation.to_string()),
            ("open", "true".to_owned()),
            ("index", siblings.index().to_string()),
            ("total", siblings.total().to_string()),
            ("kind", kind),
            ("payload", payload.to_owned()),
            ("name", name),
            ("title", title),
            (
                "display_path",
                crate::pane::navigation::display(&window.selection.target.path),
            ),
            (
                "render_path",
                window
                    .state
                    .result
                    .as_ref()
                    .map(|r| r.path.display().to_string())
                    .unwrap_or_default(),
            ),
            (
                "mode",
                if window.info_mode() {
                    "info"
                } else {
                    "content"
                }
                .to_owned(),
            ),
            ("scroll", format!("{scroll:.1}")),
            ("rotation", window.rotation.quarter_turns().to_string()),
            ("image_dest", image),
            ("folder_size", size),
            ("folder_count", count),
            (
                "rect",
                format!("{},{},{},{}", rect.left, rect.top, rect.right, rect.bottom),
            ),
            (
                "main_rect",
                format!("{},{},{},{}", main.left, main.top, main.right, main.bottom),
            ),
            ("dark", window.theme.dark.to_string()),
            ("gpu", window.gfx.is_gpu().to_string()),
            (
                "toast",
                window.toast.as_deref().unwrap_or_default().to_owned(),
            ),
            ("toast_reveal", window.toast_reveal.is_some().to_string()),
            ("saving", window.saving.is_some().to_string()),
            (
                "actions",
                window
                    .actions()
                    .iter()
                    .map(|a| format!("{a:?}"))
                    .collect::<Vec<_>>()
                    .join("|"),
            ),
        ];
        if let Some(player) = window.state.player.as_mut() {
            fields.extend(player.diagnostic_fields(window.strings));
        }
        if let Some(text) = window.image_text_state() {
            fields.extend(text);
        }
        let fields: Vec<_> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
        record(&self.diag, "quicklook_state", &fields);
    }
}

impl Window {
    /// After a presented frame: Space / ← / → → content timing, and input → frame.
    pub(super) fn painted(&mut self, content: bool, window_cpu: std::time::Duration) {
        if let Some(player) = &mut self.state.player {
            player.painted(&self.diag, window_cpu);
        }
        if content && self.state.result.is_some() {
            if let Some(started) = self.paint_at.take() {
                let ms = format!("{:.3}", started.elapsed().as_secs_f64() * 1000.0);
                let kind = self
                    .state
                    .result
                    .as_ref()
                    .map_or("none", |r| r.payload.kind());
                let event = if std::mem::take(&mut self.first_content) {
                    "quicklook_open"
                } else {
                    "quicklook_switch"
                };
                let load = self.loaded_at.take().map_or(String::new(), |at| {
                    format!("{:.3}", at.duration_since(started).as_secs_f64() * 1000.0)
                });
                let icon = self.state.result.as_ref().map_or(String::new(), |r| {
                    format!("{:.3}", r.icon_time.as_secs_f64() * 1000.0)
                });
                let (prepare, draw) = self.paint_split;
                record(
                    &self.diag,
                    event,
                    &[
                        ("ms", &ms),
                        ("kind", kind),
                        ("load_ms", &load),
                        ("icon_ms", &icon),
                        ("prepare_ms", &format!("{prepare:.3}")),
                        ("draw_ms", &format!("{draw:.3}")),
                    ],
                );
            }
        }
        if let Some(input) = self.state.input_frame.take() {
            let presented = self.diag.try_borrow().ok().map(|d| d.clock.elapsed());
            if let Some(elapsed) = presented.and_then(|p| p.checked_sub(input.started)) {
                record(
                    &self.diag,
                    "preview_input_frame",
                    &[
                        ("pane", "quicklook"),
                        ("kind", input.kind.label()),
                        ("ms", &format!("{:.3}", elapsed.as_secs_f64() * 1000.0)),
                        ("relayout", "false"),
                    ],
                );
            }
        }
    }
}
