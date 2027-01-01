use super::*;

impl State {
    pub(in crate::window::settings_window) fn shortcuts_hidden(&mut self) {
        if let Some(v) = &mut self.shortcuts {
            v.editor.cancel_recording();
            v.settle();
        }
        if self.shortcuts.is_some() {
            self.shortcuts_updated();
        }
        self.shortcuts_timer();
    }
    pub(in crate::window::settings_window) fn shortcuts_tip(&mut self, index: usize) {
        if let Some(v) = &mut self.shortcuts {
            if v.buttons
                .get(index)
                .is_some_and(|b| !b.control.tooltip.is_empty())
            {
                v.tip = Some(index);
                // SAFETY: reuse the M9.6 one-shot tooltip timer; no callback or idle tick.
                unsafe {
                    SetTimer(self.hwnd, TIMER_TOOLTIP, TOOLTIP_MS, None);
                }
            }
        }
    }
    pub(in crate::window::settings_window) fn shortcuts_tip_tick(&mut self) -> bool {
        let Some(b) = self
            .shortcuts
            .as_ref()
            .and_then(|v| v.tip.and_then(|i| v.buttons.get(i)))
        else {
            return false;
        };
        self.tooltip = self
            .engine
            .layout_wrapped(
                &b.control.tooltip.encode_utf16().collect::<Vec<_>>(),
                400_f32.min((self.width - 32.).max(1.)),
                (12. + self.level) * 4.,
                12. + self.level,
                4,
                false,
            )
            .ok();
        self.dirty = true;
        true
    }
    pub(in crate::window::settings_window) fn shortcuts_animations_changed(&mut self) {
        if self.shortcuts.is_some() && !appearance::animations_enabled(&self.settings) {
            if let Some(v) = &mut self.shortcuts {
                v.settle();
            }
            if self.navigation.page == Page::Shortcuts {
                self.shortcuts_layout();
                self.dirty = true;
            }
            self.shortcuts_timer();
        }
    }
    pub(in crate::window::settings_window) fn shortcuts_layout(&mut self) {
        let width = (self.width - self.nav_width() - 44.).max(1.);
        if let Some(v) = &mut self.shortcuts {
            v.layout(width, self.level);
            if let Focus::Shortcut(i) = self.focus {
                if let Some(b) = v.buttons.get(i).filter(|b| !b.visible) {
                    if let Some(cat) = b.category {
                        self.focus = Focus::Shortcut(3 + cat);
                    }
                }
            }
            if uia::active() {
                uia::auxiliary::invalidate();
            }
        }
        let height = self.shortcuts.as_ref().map_or(0., |v| v.height);
        let view = (self.height - CAPTION_HEIGHT.get() - 80.).max(0.);
        self.page_mut().scroll.layout(height, view);
        self.sync_scroll_timer();
    }
    pub(in crate::window::settings_window) fn shortcuts_prepare(&mut self) -> Result<()> {
        let frame = [
            self.nav_width() + 20.,
            CAPTION_HEIGHT.get() + 80.,
            self.width - 24.,
            self.height,
        ];
        let rows = self.shortcuts.as_ref().map_or(0, |v| v.rows.len());
        let reveal = self.shortcuts.as_ref().is_some_and(|v| v.needs_reveal);
        for _ in 0..=rows {
            let offset = self.page().scroll.offset;
            if let Some(v) = &mut self.shortcuts {
                v.prepare(
                    &self.engine,
                    frame,
                    offset,
                    (
                        self.palette.generation,
                        self.font_generation,
                        self.g.dpi() as u32,
                    ),
                    self.level,
                )?;
            }
            let height = self.shortcuts.as_ref().map_or(0., |v| v.height);
            let view = (frame[3] - frame[1]).max(0.);
            self.page_mut().scroll.layout(height, view);
            if let Some(r) = self
                .shortcuts
                .as_ref()
                .filter(|_| reveal)
                .and_then(View::recording_rect)
            {
                self.page_mut().scroll.reveal(r[1], r[3].min(r[1] + view));
            }
            if (self.page().scroll.offset - offset).abs() < 0.01 {
                break;
            }
        }
        if let Some(v) = &mut self.shortcuts {
            v.needs_reveal = false;
        }
        Ok(())
    }
    fn shortcuts_updated(&mut self) {
        uia::auxiliary::invalidate();
        self.request_tooltip(None);
        if let Some(v) = &mut self.shortcuts {
            v.rebuild();
        }
        if self.navigation.page == Page::Shortcuts {
            self.shortcuts_layout();
            if let Some(r) = self.shortcuts.as_ref().and_then(View::recording_rect) {
                self.page_mut().scroll.reveal(r[1], r[3]);
            }
            self.focus = self
                .shortcuts
                .as_ref()
                .and_then(View::default_focus)
                .map_or(Focus::Nav, Focus::Shortcut);
            self.hover = None;
            self.pressed = None;
        }
        self.dirty = true;
    }
    pub(in crate::window::settings_window) fn shortcuts_visit(&mut self, page: Page) -> bool {
        if self.navigation.page != Page::Shortcuts || page == Page::Shortcuts {
            return true;
        }
        let was_recording = self
            .shortcuts
            .as_ref()
            .is_some_and(|v| v.editor.recording());
        let leave = self
            .shortcuts
            .as_mut()
            .is_none_or(|v| v.editor.leave(Destination::Page(page)));
        if let Some(v) = &mut self.shortcuts {
            v.settle();
        }
        self.shortcuts_timer();
        if !leave || was_recording {
            self.shortcuts_updated();
        }
        leave
    }
    pub(in crate::window::settings_window) fn shortcuts_close(&mut self) -> bool {
        if self.force_close {
            if let Some(v) = &mut self.shortcuts {
                v.editor.cancel_recording();
            }
            return true;
        }
        let leave = self
            .shortcuts
            .as_mut()
            .is_none_or(|v| v.editor.leave(Destination::Close));
        if !leave {
            if self.navigation.page != Page::Shortcuts {
                self.visit(Page::Shortcuts);
            }
            self.shortcuts_updated();
        }
        leave
    }
    fn shortcuts_destination(&mut self, destination: Option<Destination>) {
        match destination {
            Some(Destination::Page(page)) => self.visit(page),
            Some(Destination::Close) => post_close(self.hwnd),
            None => {}
        }
    }
    pub(in crate::window::settings_window) fn shortcuts_action(&mut self, index: usize) {
        let started = Instant::now();
        let Some(v) = &mut self.shortcuts else {
            return;
        };
        let Some(button) = v
            .buttons
            .get(index)
            .filter(|b| b.visible && b.control.enabled)
        else {
            return;
        };
        let action = button.action;
        let mut destination = None;
        let mut recorded = None;
        match action {
            Action::Category(i) => {
                v.categories[i]
                    .collapse
                    .toggle(now_ms(), appearance::animations_enabled(&self.settings));
                if v.editor
                    .target
                    .and_then(crate::command::entry)
                    .is_some_and(|e| e.category == v.categories[i].category)
                {
                    v.editor.cancel_recording();
                    v.rebuild();
                }
                self.shortcuts_layout();
                self.shortcuts_timer();
                self.dirty = true;
                return;
            }
            Action::Record(id) => {
                // A still-visible row can start recording during collapse.
                if let Some(cat) = button.category {
                    v.categories[cat].collapse = Collapse::default();
                }
                v.editor.start(id);
            }
            Action::Reset(id) => v.editor.reset(id),
            Action::Remove(id, n) => v.editor.remove(id, n),
            Action::Replace => {
                let chord = v.editor.pending;
                let outcome = v.editor.replace();
                recorded = Some((outcome, chord));
            }
            Action::Cancel => {
                v.editor.cancel_recording();
                v.editor.cancel_prompt();
            }
            Action::Save => {
                self.shortcuts_save();
                return;
            }
            Action::Discard => v.editor.ask(Prompt::Discard),
            Action::ResetAll => v.editor.ask(Prompt::ResetAll),
            Action::Confirm => destination = v.editor.confirm(),
        }
        self.shortcuts_updated();
        if let Some((outcome, chord)) = recorded {
            keys_record(
                &self.diag,
                &outcome,
                chord,
                started.elapsed().as_secs_f64() * 1000.,
            );
        }
        self.shortcuts_destination(destination);
    }
    fn shortcuts_save(&mut self) {
        let Some(bindings) = self.shortcuts.as_mut().and_then(|v| v.editor.begin_save()) else {
            return;
        };
        let no = self.no;
        let worker = bindings.clone();
        let started = Instant::now();
        if let Err(e) = std::thread::Builder::new()
            .name("oriel-keys-save".into())
            .spawn(move || {
                let result = hub::apply_and_save(&worker);
                if let Err(e) = &result {
                    hub::hub_event("keys_save_error", &[("error", &e.to_string())]);
                }
                hub::settings_message(Message::KeysSaved {
                    no,
                    bindings: worker,
                    success: result.is_ok(),
                    ms: started.elapsed().as_secs_f64() * 1000.,
                });
            })
        {
            error(&self.diag, &e.to_string());
            if let Some(v) = &mut self.shortcuts {
                v.editor.saved(bindings, false);
            }
        }
        record(
            &self.diag,
            "keys_save_ui",
            &[(
                "ms",
                &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.),
            )],
        );
        self.shortcuts_updated();
    }
    pub(in crate::window::settings_window) fn shortcuts_saved(
        &mut self,
        bindings: Bindings,
        success: bool,
        ms: f64,
    ) {
        let destination = self
            .shortcuts
            .as_mut()
            .and_then(|v| v.editor.saved(bindings, success));
        record(
            &self.diag,
            "keys_saved",
            &[
                ("ms", &format!("{ms:.3}")),
                (
                    "changed",
                    &self
                        .shortcuts
                        .as_ref()
                        .is_some_and(|v| v.editor.bindings.changed())
                        .to_string(),
                ),
                ("success", &success.to_string()),
            ],
        );
        self.shortcuts_updated();
        self.shortcuts_destination(destination);
    }
    pub(in crate::window::settings_window) fn shortcuts_record(&mut self, chord: KeyChord) -> bool {
        let started = Instant::now();
        let Some(v) = self.shortcuts.as_mut().filter(|v| v.editor.recording()) else {
            return false;
        };
        let outcome = v.editor.key(chord, language::strings());
        if outcome != RecordOutcome::Ignored {
            self.shortcuts_updated();
        }
        keys_record(
            &self.diag,
            &outcome,
            Some(chord),
            started.elapsed().as_secs_f64() * 1000.,
        );
        true
    }
    pub(in crate::window::settings_window) fn shortcuts_key(&mut self, key: Key) -> bool {
        if self.navigation.page != Page::Shortcuts {
            return false;
        }
        self.keyboard = true;
        self.dirty = true;
        if key == Key::Esc {
            if let Some(v) = &mut self.shortcuts {
                v.editor.cancel_recording();
                v.editor.cancel_prompt();
            }
            self.shortcuts_updated();
            return true;
        }
        if let Key::Tab(reverse) = key {
            let current = if let Focus::Shortcut(i) = self.focus {
                Some(i)
            } else {
                None
            };
            self.focus = self
                .shortcuts
                .as_ref()
                .and_then(|v| v.next_focus(current, reverse))
                .map_or(Focus::Nav, Focus::Shortcut);
        } else if let Focus::Shortcut(i) = self.focus {
            if matches!(key, Key::Enter | Key::Space) {
                self.shortcuts_action(i);
            } else {
                self.page_mut().scroll.key(key);
            }
        } else {
            return false;
        }
        if let (Some(v), Focus::Shortcut(i)) = (&self.shortcuts, self.focus) {
            if let Some(b) = v.buttons.get(i) {
                let r = v.button_rect(b);
                if v.editor.prompt.is_none() {
                    self.page_mut().scroll.reveal(r[1], r[3]);
                }
            }
        }
        self.sync_scroll_timer();
        true
    }
    pub(in crate::window::settings_window) fn shortcuts_timer(&mut self) {
        let active = self.navigation.page == Page::Shortcuts;
        let Some(v) = &mut self.shortcuts else {
            return;
        };
        let running = active && v.running();
        // SAFETY: no callback, one-shot renewal only while a category is animating.
        unsafe {
            if running && !v.timer {
                SetTimer(self.hwnd, TIMER, 16, None);
            } else if !running && v.timer {
                let _ = KillTimer(self.hwnd, TIMER);
            }
        }
        v.timer = running;
    }
    pub(in crate::window::settings_window) fn shortcuts_tick(&mut self) {
        let start = Instant::now();
        // SAFETY: the message consumes this one-shot frame before any renewal.
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER);
        }
        if let Some(v) = &mut self.shortcuts {
            v.timer = false;
            v.tick(appearance::animations_enabled(&self.settings));
        }
        if self.navigation.page == Page::Shortcuts {
            self.shortcuts_layout();
            self.dirty = true;
        }
        self.shortcuts_timer();
        record(
            &self.diag,
            "keys_anim",
            &[(
                "ms",
                &format!("{:.3}", start.elapsed().as_secs_f64() * 1000.),
            )],
        );
    }
    pub(in crate::window::settings_window) fn shortcuts_refresh(&mut self) {
        if let Some(v) = &mut self.shortcuts {
            let mut rebuild = v
                .rows
                .iter()
                .any(|r| r.name != r.entry.display_name(language::strings()));
            let json = self
                .settings
                .get_string("KeyBindingsJson")
                .unwrap_or_default();
            if let Ok(bindings) = Bindings::from_json(&json) {
                rebuild |= !v.editor.bindings.changed()
                    && !v.editor.saving
                    && v.editor.bindings.editing != bindings;
                v.editor.external(bindings);
            }
            if !appearance::animations_enabled(&self.settings) {
                v.settle();
            }
            if rebuild {
                v.rebuild();
            }
        }
        self.shortcuts_timer();
    }
}
fn keys_record(
    diag: &SharedDiagnostics,
    outcome: &RecordOutcome,
    chord: Option<KeyChord>,
    ms: f64,
) {
    let name = match outcome {
        RecordOutcome::Set => "set",
        RecordOutcome::Cancelled => "cancelled",
        RecordOutcome::Ignored => "ignored",
        RecordOutcome::Warning(Conflict::SystemReserved) => "reserved",
        RecordOutcome::Warning(_) => "structural",
        RecordOutcome::OfferReplace(_) => "replace",
    };
    record(
        diag,
        "keys_record",
        &[
            ("outcome", name),
            ("chord", &chord.map(|c| c.to_string()).unwrap_or_default()),
            ("ms", &format!("{ms:.3}")),
        ],
    );
}
