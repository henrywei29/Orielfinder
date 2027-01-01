use super::*;

impl CategoryRow {
    pub(super) fn clip(&self, mut rect: [f32; 4]) -> [f32; 4] {
        rect[3] = rect[3].min(self.bottom);
        rect
    }
}

impl View {
    pub fn layout(&mut self, width: f32, level: f32) {
        for b in &mut self.buttons {
            b.visible = false;
        }
        let enabled = self.editor.prompt.is_none();
        let (mut x, mut top) = (0., 0.);
        for b in self.buttons.iter_mut().take(3) {
            let w = b.width.max(92.);
            if x > 0. && x + w > width {
                x = 0.;
                top += 40. + level;
            }
            b.rect = [x, top, x + w, top + 32. + level];
            b.visible = enabled;
            x += w + 8.;
        }
        let mut y = top + 48. + level;
        if self.editor.saved || self.editor.failed || self.editor.saving {
            y = y.max(self.status_rect(width, level)[3] + 12.);
        }
        let edit_width = self
            .buttons
            .iter()
            .filter(|b| matches!(b.action, Action::Record(_)))
            .map(|b| b.width)
            .fold(64_f32, f32::max);
        for cat in 0..self.categories.len() {
            let c = &mut self.categories[cat];
            c.rect = [0., y, width, y + 40. + level];
            self.buttons[3 + cat].rect = c.rect;
            self.buttons[3 + cat].visible = enabled;
            y += 42. + level;
            let top = y;
            for row in self.rows.iter_mut().filter(|r| r.category == cat) {
                row.rect = [0., y, width, y + 36. + level];
                if !c.collapse.visible() {
                    continue;
                }
                let recording = self.editor.target == Some(row.entry.id);
                let name_width = name_width(width);
                let right = (width - edit_width - 44.).max(name_width + 1.);
                let mut x = name_width;
                let mut ky = y + 5.;
                if !recording {
                    for (i, measured) in row.key_widths.iter().enumerate() {
                        let w = geometry::badge_width(*measured, right - name_width);
                        if x + w > right && x > name_width {
                            x = name_width;
                            ky += 30. + level;
                        }
                        row.badges[i] = [x, ky, x + w, ky + 26. + level];
                        let b = &mut self.buttons[row.remove[i]];
                        b.rect = geometry::badge_parts(row.badges[i]).1;
                        b.visible = enabled && !self.editor.recording();
                        x += w + 6.;
                    }
                }
                let main_bottom = (ky + 31. + level).max(y + 36. + level);
                row.main_rect = [0., y, width, main_bottom];
                let cy = (y + main_bottom) * 0.5;
                self.buttons[row.record].rect = [
                    width - 36. - edit_width,
                    cy - 14. - level * 0.5,
                    width - 36.,
                    cy + 14. + level * 0.5,
                ];
                self.buttons[row.reset].rect = [
                    width - 30.,
                    cy - 14. - level * 0.5,
                    width - 2.,
                    cy + 14. + level * 0.5,
                ];
                self.buttons[row.record].visible = enabled && !recording;
                self.buttons[row.reset].visible = enabled;
                let mut bottom = main_bottom;
                if row.notice.is_some() {
                    let text_height = row
                        .notice_text
                        .as_ref()
                        .map_or(18. + level, |t| t.bounds()[3] - t.bounds()[1]);
                    row.notice_text_rect = [
                        28.,
                        main_bottom + 10.,
                        width - 20.,
                        main_bottom + 10. + text_height,
                    ];
                    bottom = row.notice_text_rect[3] + 8.;
                    if recording {
                        let mut right = width - 20.;
                        for b in self
                            .buttons
                            .iter_mut()
                            .rev()
                            .filter(|b| matches!(b.action, Action::Replace | Action::Cancel))
                        {
                            let w = b.width.max(66.);
                            if right - w < 20. && right < width - 20. {
                                bottom += 36. + level;
                                right = width - 20.;
                            }
                            b.rect = [right - w, bottom, right, bottom + 28. + level];
                            b.visible = true;
                            right -= w + 8.;
                        }
                        bottom += 36. + level;
                    }
                    row.notice_rect = [20., main_bottom + 2., width - 12., bottom];
                    bottom += 6.;
                }
                row.rect[3] = bottom;
                y = bottom;
            }
            // Keep full row geometry so labels never recenter during clipping.
            c.bottom = top + (y - top) * c.collapse.fraction();
            y = c.bottom + 12.;
        }
        for b in &mut self.buttons {
            if let Some(cat) = b.category {
                b.visible &= b.rect[1] < self.categories[cat].bottom;
            }
        }
        self.height = y;
        if self.editor.prompt.is_some() {
            let text_height = self
                .prompt_text
                .as_ref()
                .map_or(20. + level, |t| t.bounds()[3] - t.bounds()[1]);
            let (panel, mut buttons_y) = geometry::confirmation(width, text_height, level);
            self.prompt_rect = panel;
            let mut x = 12.;
            for b in self.buttons.iter_mut().filter(|b| {
                matches!(b.action, Action::Confirm | Action::Cancel)
                    || b.control.id == "shortcuts.prompt.save"
            }) {
                let w = b.width.max(100.);
                if x > 12. && x + w > width - 12. {
                    x = 12.;
                    buttons_y += 40. + level;
                }
                b.rect = [x, buttons_y, x + w, buttons_y + 32. + level];
                b.visible = true;
                x += w + 10.;
            }
            self.prompt_rect[3] = buttons_y + 32. + level + 12.;
        }
    }

    pub(super) fn status_rect(&self, width: f32, level: f32) -> [f32; 4] {
        let last = self.buttons.get(2).map_or([0.; 4], |b| b.rect);
        if width - last[2] > 126. {
            [last[2] + 8., last[1] + 2., width, last[3]]
        } else {
            [0., last[3] + 6., width, last[3] + 38. + level]
        }
    }

    pub fn prepare(
        &mut self,
        engine: &TextEngine,
        frame: [f32; 4],
        offset: f32,
        generation: (u64, u64, u32),
        level: f32,
    ) -> Result<()> {
        let width = frame[2] - frame[0];
        let cache = (
            generation.0,
            generation.1,
            generation.2,
            width.to_bits(),
            level.to_bits(),
        );
        if self.cache != Some(cache) {
            uia::auxiliary::invalidate();
            self.clear_text();
            self.cache = Some(cache);
            self.tokens = crate::theme::palette().shortcut_tokens();
        }
        if uia::active() && (self.frame != frame || self.offset != offset) {
            uia::auxiliary::invalidate();
        }
        self.frame = frame;
        self.offset = offset;
        let strings = language::strings();
        for b in &mut self.buttons {
            if b.width == 0.
                && !matches!(
                    b.action,
                    Action::Category(_) | Action::Remove(..) | Action::Reset(_)
                )
            {
                let minimum = match b.action {
                    Action::Record(_) => 64.,
                    Action::ResetAll | Action::Save | Action::Discard => 92.,
                    Action::Confirm => 100.,
                    _ => 66.,
                };
                b.width = (shape(engine, &b.label, 10000., 11. + level)?.width() + 24.)
                    .ceil()
                    .max(minimum);
            }
        }
        if let Some(prompt) = self.editor.prompt {
            if self.prompt_text.is_none() {
                let key = match prompt {
                    Prompt::ResetAll => TextKey::Settings_KeysResetPrompt,
                    Prompt::Discard => TextKey::Settings_KeysDiscardPrompt,
                    Prompt::Leave(_) => TextKey::Settings_KeysLeavePrompt,
                };
                self.prompt_text = Some(engine.layout_wrapped(
                    &strings.t(key).encode_utf16().collect::<Vec<_>>(),
                    (width - 24.).max(1.),
                    (14. + level) * 1.5 * 3.,
                    14. + level,
                    3,
                    false,
                )?);
            }
        }
        self.layout(width, level);
        // Only newly visible rows are shaped. Reflow after measuring badge widths,
        // then fill any newly exposed rows; steady paint performs no allocations.
        loop {
            let mut measured = false;
            for c in &mut self.categories {
                if c.rect[3] >= offset
                    && c.rect[1] < offset + frame[3] - frame[1]
                    && c.text.is_none()
                {
                    c.text = Some(shape(
                        engine,
                        strings.t(c.name),
                        (width - 80.).max(1.),
                        14. + level,
                    )?);
                    let mut icon = engine.layout_sized(
                        &[c.glyph],
                        24.,
                        48.,
                        TextStyle::Icon,
                        false,
                        Some(16. + level),
                    )?;
                    icon.set_monochrome();
                    c.icon = Some(icon);
                }
            }
            for row in &mut self.rows {
                let target = self.editor.target == Some(row.entry.id);
                if !self.categories[row.category].collapse.visible()
                    || (!target
                        && (row.rect[3] < offset || row.rect[1] > offset + frame[3] - frame[1]))
                    || row.name_text.is_some()
                {
                    continue;
                }
                row.name_text = Some(shape(
                    engine,
                    &row.name,
                    (name_width(width) - 32.).max(1.),
                    13. + level,
                )?);
                row.key_text = row
                    .keys
                    .iter()
                    .map(|s| {
                        let mut text = shape(engine, s, 1000., 11. + level)?;
                        text.style_span(
                            0..s.encode_utf16().count(),
                            false,
                            false,
                            false,
                            true,
                            false,
                        )?;
                        text.untrimmed(48.)?; // remeasure after switching to Consolas
                        text.set_monochrome();
                        Ok(text)
                    })
                    .collect::<Result<_>>()?;
                for (w, t) in row.key_widths.iter_mut().zip(&row.key_text) {
                    *w = t.width();
                }
                if row.keys.is_empty() {
                    row.key_text.push(shape(
                        engine,
                        strings.t(TextKey::Settings_ShortcutsNone),
                        180.,
                        11. + level,
                    )?);
                }
                row.notice_text = row
                    .notice
                    .as_deref()
                    .map(|s| -> Result<TextLayout> {
                        let mut text = engine.layout_wrapped(
                            &s.encode_utf16().collect::<Vec<_>>(),
                            (width - 48.).max(1.),
                            (11. + level) * 1.5 * 3.,
                            11. + level,
                            3,
                            false,
                        )?;
                        text.set_monochrome();
                        Ok(text)
                    })
                    .transpose()?;
                measured = true;
            }
            if !measured {
                break;
            }
            self.layout(width, level);
        }
        for b in &mut self.buttons {
            let fixed = self.editor.prompt.is_some();
            if !b.visible
                || b.text.is_some()
                || matches!(b.action, Action::Category(_) | Action::Remove(..))
                || (!fixed && (b.rect[3] < offset || b.rect[1] > offset + frame[3] - frame[1]))
            {
                continue;
            }
            b.text = Some(if matches!(b.action, Action::Reset(_)) {
                let mut icon = engine.layout_sized(
                    &[0xe777],
                    24.,
                    48.,
                    TextStyle::Icon,
                    false,
                    Some(16. + level),
                )?;
                icon.set_monochrome();
                icon
            } else {
                shape(
                    engine,
                    &b.label,
                    (b.rect[2] - b.rect[0] - 8.).max(1.),
                    11. + level,
                )?
            });
        }
        if (self.editor.saved || self.editor.failed || self.editor.saving)
            && self.status_text.is_none()
        {
            let key = if self.editor.failed {
                TextKey::Settings_KeysSaveFailed
            } else if self.editor.saving {
                TextKey::Settings_KeysSaving
            } else {
                TextKey::Settings_ShortcutsSaved
            };
            self.status_text = Some(shape(
                engine,
                strings.t(key),
                (self.status_rect(width, level)[2] - self.status_rect(width, level)[0]).max(1.),
                12. + level,
            )?);
        }
        Ok(())
    }
}
pub(super) fn name_width(width: f32) -> f32 {
    (width * 0.31)
        .clamp(100., 220.)
        .min((width - 180.).max(40.))
}
