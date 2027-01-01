//! List Win32 input wiring; policies stay in pure details modules.
use super::*;
use crate::pane::selection::Move;
use crate::window::platform::equal_prefix;

impl Pane<'_> {
    #[cfg(not(feature = "release"))]
    pub(crate) fn hold_select_first(&mut self, ctx: &mut PaneContext<'_>) -> bool {
        let model = self.interaction_model_mut();
        let Some(&first) = model.indices.first() else {
            return false;
        };
        model.selection.click(&model.indices, first, false, false);
        self.s.views.active_mut().selection_changed();
        self.ensure_focus_visible();
        ctx.ui.input.focus(&ctx.ui.tree, Some(ctx.ui.content), true);
        ctx.changed(true);
        true
    }

    #[cfg(not(feature = "release"))]
    pub(crate) fn hold_selected_index(&self) -> Option<usize> {
        self.interaction_model().focus_position()
    }

    pub(crate) fn select_all_shortcut(&mut self, ctx: &mut PaneContext<'_>) {
        if self.in_miller() {
            let model = self.s.views.miller.active_model_mut(&mut self.s.model);
            model.selection.select_all(&model.indices);
            self.cancel_miller_open(ctx);
            self.cancel_miller_load(ctx, None);
        } else {
            self.s.views.active_mut().select_all(&mut self.s.model);
        }
        ctx.ui.input.keyboard_cues = true;
        ctx.changed(true);
    }
    pub(crate) fn browse_key(&mut self, ctx: &mut PaneContext<'_>, chord: KeyChord) -> bool {
        if self.overlay_key(ctx, chord) {
            return true;
        }
        if chord.vk == 27
            && !chord.ctrl
            && !chord.alt
            && !chord.shift
            && ctx.ui.input.focused == Some(ctx.ui.content)
            && self.clear_cut(ctx)
        {
            return true;
        }
        if self.s.menu.is_open() && self.menu_key(ctx, chord) {
            return true;
        }
        if self.s.location != special::Location::Folder {
            return self.special_key(ctx, chord);
        }
        if ctx.ui.input.focused != Some(ctx.ui.content) {
            return false;
        }
        if chord.bare(27) && self.s.search.is_whole_computer() {
            self.cancel_search(ctx, true);
            return true;
        }
        if !self.in_miller() && self.s.model.panel.loading {
            return false;
        }
        if (!self.in_miller()
            || self.s.views.miller.active_index() == self.s.views.miller.current_index())
            && self.s.model.load_error
            && !chord.ctrl
            && !chord.alt
            && matches!(chord.vk, 13 | 32)
        {
            // "Retry" is the password field on an encrypted archive. Reloading
            // would cancel a running check and drop what was typed.
            if self.s.model.panel.encrypted() {
                self.s.model.panel.password.request_focus = true;
                ctx.changed(true);
            } else {
                self.refresh(ctx);
            }
            return true;
        }
        if chord.vk == 0x5d || (chord.vk == 0x79 && chord.shift) {
            return true;
        }
        // Keep navigation/Enter/Space with the IME while composition is active.
        if !chord.ctrl && !chord.alt && edit::composing(ctx.hwnd) {
            return false;
        }
        if chord.alt {
            return false;
        }
        if self.in_miller() {
            return self.miller_key(ctx, chord);
        }
        let movement = match chord.vk {
            0x26 => Some(Move::Up),
            0x28 => Some(Move::Down),
            0x24 => Some(Move::Home),
            0x23 => Some(Move::End),
            0x21 => Some(Move::PageUp),
            0x22 => Some(Move::PageDown),
            0x25 => Some(Move::Left),
            0x27 => Some(Move::Right),
            _ => None,
        };
        let model = &mut self.s.model;
        let view = self.s.views.active_mut();
        if let Some(movement) = movement {
            if !view.key_move(model, movement, chord.ctrl, chord.shift) {
                return false;
            }
        } else if chord.vk == 0x20 && (chord.ctrl || view.checkboxes_enabled()) {
            model.typeahead.clear();
            if !view.checkboxes_enabled()
                || matches!(view.focused_item(model), Some(crate::views::Item::Entry(_)))
            {
                model.selection.space(true);
                view.selection_changed();
                view.ensure_focus_visible(model);
            }
        } else if !chord.ctrl && chord.vk == 0x0d {
            match view.focused_item(model) {
                Some(crate::views::Item::Up) => self.navigate_parent(ctx),
                Some(crate::views::Item::Entry(id)) => self.open_row(ctx, id),
                None => {}
            }
        } else if !chord.ctrl && chord.vk == 0x08 {
            self.navigate_parent(ctx);
        } else {
            return false;
        }
        ctx.ui.input.keyboard_cues = true;
        ctx.changed(true);
        true
    }
    pub(crate) fn list_press(
        &mut self,
        ctx: &mut PaneContext<'_>,
        point: POINT,
        keys: usize,
    ) -> bool {
        if self.in_miller() {
            return self.miller_list_press(ctx, point, keys);
        }
        if self.s.model.panel.page(self.s.model.indices.len()) != crate::pane::state::Page::Rows {
            return false;
        }
        let (x, y) = (point.x as f32, point.y as f32);
        let model = &mut self.s.model;
        let view = self.s.views.active_mut();
        let starting =
            self.s
                .marquee
                .press_in_view(view, model, [x, y], keys & 8 != 0, keys & 4 != 0);
        if starting {
            model.typeahead.clear();
            self.s.marquee_cancel_generation = ctx.ui.input.cancel_generation;
        }
        let mut deferred = None;
        let item = if starting {
            view.item_at(model, x, y)
        } else if view.in_body(x, y) {
            // A press on an already selected item keeps the selection until the
            // release, so the whole selection can be dragged (M4.6, Explorer).
            let under = view.item_at(model, x, y);
            if Self::defer_click(model, under, keys) {
                model.typeahead.clear();
                deferred = under
                    .and_then(crate::views::Item::entry)
                    .map(|id| (id, keys & 8 != 0));
                under
            } else {
                view.select_pointer(model, x, y, keys & 8 != 0, keys & 4 != 0)
            }
        } else {
            None
        };
        // SAFETY: query native double-click preferences and current message time;
        // all positions are physical client pixels, no cursor/input is changed.
        let (time, config) = platform::click_config(ctx.g.dpi() as u32);
        if self.s.model.double_click.press(
            item.map(|i| i.click_key()),
            time,
            [point.x, point.y],
            config,
        ) {
            self.drag_cancel_press();
            match item {
                Some(crate::views::Item::Up) => self.navigate_parent(ctx),
                Some(crate::views::Item::Entry(id)) => self.open_row(ctx, id),
                None => {}
            }
        } else if !starting {
            self.arm_drag(point, item, deferred);
        }
        starting
    }
    pub(crate) fn list_character(&mut self, ctx: &mut PaneContext<'_>, unit: usize) -> bool {
        if self.overlay_modal() {
            return true;
        }
        if self.s.location != special::Location::Folder {
            return ctx.ui.input.focused == Some(ctx.ui.content);
        }
        if ctx.ui.input.focused != Some(ctx.ui.content) {
            return false;
        }
        // SAFETY: inspect only modifiers; Ctrl/Alt chords never become search text.
        if platform::search_modifiers() {
            return true;
        }
        let Some(c) = u16::try_from(unit)
            .ok()
            .and_then(|unit| self.w.list_utf16.feed(unit))
        else {
            return true;
        };
        let now = ctx
            .diag
            .try_borrow()
            .map_or(0, |d| d.clock.elapsed().as_millis() as u64);
        let model = if self.in_miller() {
            self.s.views.miller.active_model_mut(&mut self.s.model)
        } else {
            &mut self.s.model
        };
        match model.character(c, now, equal_prefix) {
            crate::pane::model::CharResult::Ignored => {}
            crate::pane::model::CharResult::Consumed => {
                ctx.ui.input.keyboard_cues = true;
                ctx.changed(true);
            }
            crate::pane::model::CharResult::Moved => {
                self.s.views.active_mut().selection_changed();
                self.ensure_focus_visible();
                if self.in_miller() && c != ' ' {
                    self.miller_selection_changed(ctx);
                }
                ctx.ui.input.keyboard_cues = true;
                ctx.changed(true);
            }
        }
        true
    }
}
