//! Client input decisions for one pane; native focus/capture stays in window.
use super::*;
use crate::input;
impl Pane {
    pub(crate) fn mouse_move(&mut self, ctx: &mut PaneContext<'_>, point: POINT) -> bool {
        if self.overlay_move(ctx, point) {
            let dirty = ctx.ui.input.hover(None) | self.views.active_mut().clear_hover();
            ctx.changed(dirty);
            return !std::mem::replace(&mut self.tracking_client, true);
        }
        if self.menu.is_open() {
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            let dirty = self
                .menu
                .hover(point.x as f32 / scale, point.y as f32 / scale);
            ctx.changed(dirty);
            return !std::mem::replace(&mut self.tracking_client, true);
        }
        let hit = input::hit_test(&ctx.ui.tree, &ctx.ui.rects, point.x, point.y);
        if self.marquee_pending() {
            if self.marquee_cancel_generation != ctx.ui.input.cancel_generation {
                self.finish_marquee(ctx);
            } else {
                self.move_marquee(ctx, [point.x as f32, point.y as f32]);
                return !std::mem::replace(&mut self.tracking_client, true);
            }
        }
        self.navigation_hover(ctx, hit, point);
        if self.log_page.open {
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            let dirty = ctx.ui.input.hover(hit)
                | self
                    .log_page
                    .set_hover(point.x as f32 / scale, point.y as f32 / scale);
            ctx.changed(dirty);
            return !std::mem::replace(&mut self.tracking_client, true);
        }
        if self.location != special::Location::Folder {
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            let dirty = ctx.ui.input.hover(hit);
            if self.location == special::Location::Home {
                self.home_move(ctx, point.x as f32 / scale, point.y as f32 / scale);
            } else {
                self.bin_move(ctx, point.x as f32 / scale, point.y as f32 / scale);
            }
            ctx.changed(dirty);
            return !std::mem::replace(&mut self.tracking_client, true);
        }
        let model = &mut self.model;
        let dirty = ctx.ui.input.hover(hit)
            | self
                .views
                .active_mut()
                .pointer_move(model, point.x as f32, point.y as f32);
        ctx.changed(dirty);
        !std::mem::replace(&mut self.tracking_client, true)
    }
    pub(crate) fn tracking_failed(&mut self) {
        self.tracking_client = false;
    }
    pub(crate) fn mouse_leave(&mut self, ctx: &mut PaneContext<'_>) {
        self.clear_home_hover(ctx);
        if self.recycle.hover.take().is_some() {
            ctx.changed(true);
        }
        self.tracking_client = false;
        self.hide_tooltip(ctx);
        self.address.hovered = None;
        self.model.panel.hovered = false;
        let dirty = ctx.ui.input.hover(None)
            | self.views.active_mut().clear_hover()
            | self.menu.hover(-1.0, -1.0)
            | self.log_page.hover.take().is_some();
        ctx.changed(dirty);
    }
    pub(crate) fn pointer_down(
        &mut self,
        ctx: &mut PaneContext<'_>,
        point: POINT,
        keys: usize,
        double: bool,
    ) -> Option<bool> {
        if let Some(capture) = self.overlay_pointer_down(ctx, point) {
            return Some(capture);
        }
        let (x, y) = (point.x as f32, point.y as f32);
        if double
            && !self.menu.is_open()
            && !self.log_page.open
            && self.location == special::Location::Folder
            && self.views.mode == crate::views::ViewMode::Details
        {
            if let Some(column) = self.views.details.divider_hit(x, y) {
                self.views.details.request_autofit(column);
                ctx.changed(true);
                return Some(false);
            }
        }
        if double
            && (self.menu.is_open()
                || (self.location == special::Location::Folder && !self.view().in_body(x, y)))
        {
            return None;
        }
        Some(self.press(ctx, point, keys, double))
    }
    fn press(
        &mut self,
        ctx: &mut PaneContext<'_>,
        point: POINT,
        keys: usize,
        double: bool,
    ) -> bool {
        self.finish_marquee(ctx);
        self.hide_tooltip(ctx);
        if self.location == special::Location::Home {
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            if self
                .home_page
                .hit(point.x as f32 / scale, point.y as f32 / scale)
                .is_none()
            {
                self.clear_home_hover(ctx);
            }
        }
        if self.menu.is_open() {
            // An open view menu takes the press: an item activates, outside closes.
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            let action = self
                .menu
                .press(point.x as f32 / scale, point.y as f32 / scale);
            match action {
                Some(action) => self.menu_action(ctx, action),
                None => self.menu.close(),
            }
            ctx.changed(true);
            return false;
        }
        let hit = input::hit_test(&ctx.ui.tree, &ctx.ui.rects, point.x, point.y);
        if hit == Some(ctx.ui.path) {
            let scale = ctx.g.dpi() / 96.0;
            match self
                .address
                .hit(point.x as f32 / scale, point.y as f32 / scale)
            {
                crate::pane::address::Hit::Segment(i) => {
                    self.address.pressed = Some(i);
                    ctx.ui
                        .input
                        .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
                    ctx.changed(true);
                    return true;
                }
                crate::pane::address::Hit::Inert => return false,
                crate::pane::address::Hit::Empty => {}
            }
        }
        let mut dirty = ctx.ui.input.press(&ctx.ui.tree, hit);
        // Back / Forward / Up / Refresh do not keep the focus after a click (02 §5.1:
        // Back focuses the list, Refresh AllowFocusOnInteraction=False), so F2 and the
        // list keys keep working; `pressed` stays set for the release.
        if hit.is_some_and(|id| {
            [ctx.ui.back, ctx.ui.forward, ctx.ui.up, ctx.ui.refresh].contains(&id)
        }) {
            dirty |= ctx
                .ui
                .input
                .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
        }
        if self.log_page.open && (hit == Some(ctx.ui.content) || hit == Some(ctx.ui.status)) {
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            ctx.ui
                .input
                .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
            self.log_page_press(ctx, point.x as f32 / scale, point.y as f32 / scale);
            ctx.changed(dirty);
            return false;
        }
        if self.location != special::Location::Folder {
            if hit == Some(ctx.ui.content) {
                ctx.ui
                    .input
                    .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
                let scale = ctx.g.dpi().max(96.0) / 96.0;
                let (x, y) = (point.x as f32 / scale, point.y as f32 / scale);
                return if self.location == special::Location::Home {
                    self.home_press(ctx, x, y)
                } else {
                    self.bin_press(ctx, x, y, keys, double)
                };
            }
            ctx.changed(dirty);
            return ctx.ui.input.pressed.is_some();
        }
        if self.in_miller() && hit == Some(ctx.ui.content) {
            let p = [point.x as f32, point.y as f32];
            if self.miller_grip_press(ctx, p, keys & 8 != 0, double) {
                self.cancel_miller_open(ctx);
                return true;
            }
            self.miller_press_column(ctx, p);
            if let Some(index) = self.views.miller.retry_at(p) {
                if index == self.views.miller.current_index() {
                    self.refresh(ctx);
                } else {
                    self.views.miller.retry(index);
                    self.miller.work.invalidate_counts();
                }
                ctx.changed(true);
                return true;
            }
        }
        if hit == Some(ctx.ui.content) {
            let (x, y) = (point.x as f32, point.y as f32);
            let tree = match self.views.mode {
                crate::views::ViewMode::Details => {
                    self.views.details.tree_button_at(&self.model, x, y)
                }
                crate::views::ViewMode::List => self.views.list.tree_button_at(&self.model, x, y),
                _ => None,
            };
            if let Some(id) = tree {
                // The expand button never selects, drags or double-click opens.
                self.toggle_tree(ctx, id);
                return false;
            }
            if self.views.details.clear_tree_error() | self.views.list.clear_tree_error() {
                ctx.changed(true);
            }
        }
        let model = &mut self.model;
        let down = self
            .views
            .active_mut()
            .pointer_down(model, point.x as f32, point.y as f32);
        if let Some(column) = down.sort {
            self.sort_by(ctx, column);
        }
        let marquee = if down.capture && self.in_miller() {
            false
        } else {
            self.list_press(ctx, point, keys)
        };
        ctx.changed(dirty || hit == Some(ctx.ui.content));
        down.capture || marquee || ctx.ui.input.pressed.is_some()
    }
    pub(crate) fn pointer_up(
        &mut self,
        ctx: &mut PaneContext<'_>,
        point: POINT,
    ) -> Option<Command> {
        if self.overlay_pointer_up(ctx, point) {
            return None;
        }
        self.release_marquee(ctx);
        if let Some(pressed) = self.address.pressed.take() {
            let scale = ctx.g.dpi() / 96.0;
            if self
                .address
                .hit(point.x as f32 / scale, point.y as f32 / scale)
                == crate::pane::address::Hit::Segment(pressed)
            {
                if let Some(path) = self.address.target(pressed) {
                    self.request_folder(ctx, path, None);
                }
            }
            ctx.changed(true);
            return None;
        }
        let hit = input::hit_test(&ctx.ui.tree, &ctx.ui.rects, point.x, point.y);
        let dirty = ctx.ui.input.pressed.is_some();
        if self.location != special::Location::Folder || self.log_page.open {
            if self.location == special::Location::Home && !self.log_page.open {
                let scale = ctx.g.dpi().max(96.0) / 96.0;
                self.home_release(ctx, point.x as f32 / scale, point.y as f32 / scale);
            } else if self.location == special::Location::RecycleBin && !self.log_page.open {
                self.bin_release(ctx);
            }
            let activated = ctx.ui.input.release(hit);
            ctx.changed(dirty);
            return activated.and_then(|id| ctx.ui.button_command(id));
        }
        let retry = {
            let pressed = std::mem::take(&mut self.model.panel.pressed);
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            pressed
                && self
                    .model
                    .panel
                    .hit_retry(point.x as f32 / scale, point.y as f32 / scale)
        };
        if self.views.mode == crate::views::ViewMode::Details {
            let header = self
                .views
                .details
                .header_release(point.x as f32, point.y as f32);
            if let Some(column) = header.sort {
                self.sort_by(ctx, column);
            }
            if header.handled {
                self.persist_columns(ctx);
                ctx.changed(true);
            }
        }
        self.views.active_mut().release();
        let activated = ctx.ui.input.release(hit);
        ctx.changed(dirty);
        if retry {
            Some(Command::Refresh)
        } else {
            activated.and_then(|id| ctx.ui.button_command(id))
        }
    }
    pub(crate) fn capture_changed(&mut self, ctx: &mut PaneContext<'_>) {
        self.clear_home_hover(ctx);
        self.finish_marquee(ctx);
        let dirty = ctx.ui.input.cancel_press();
        let crumb = self.address.pressed.take().is_some();
        if self.location != special::Location::Folder || self.log_page.open {
            if self.location == special::Location::RecycleBin {
                self.bin_cancel_drag(ctx);
            }
            ctx.changed(dirty || crumb);
            return;
        }
        self.model.panel.pressed = false;
        self.views.active_mut().release();
        self.persist_columns(ctx);
        ctx.changed(dirty || crumb);
    }
    /// Right button released in the client: the Details header opens its menu
    /// (03 §5.5). Returns false when the click was elsewhere (default handling).
    pub(crate) fn right_up(&mut self, ctx: &mut PaneContext<'_>, point: POINT) -> bool {
        if self.overlay_modal() {
            return true;
        }
        let (x, y) = (point.x as f32, point.y as f32);
        if self.location != special::Location::Folder {
            if self.location == special::Location::RecycleBin && !self.log_page.open {
                let scale = ctx.g.dpi().max(96.0) / 96.0;
                let hit = input::hit_test(&ctx.ui.tree, &ctx.ui.rects, point.x, point.y);
                if hit == Some(ctx.ui.content) {
                    let client = [
                        ctx.ui
                            .rects
                            .get(ctx.ui.content)
                            .map_or(0.0, |r| r.right as f32 / scale),
                        ctx.ui
                            .rects
                            .get(ctx.ui.status)
                            .map_or(0.0, |r| r.bottom as f32 / scale),
                    ];
                    self.bin_context(ctx, x / scale, y / scale, client);
                }
            }
            return true;
        }
        if self.log_page.open
            || self.views.mode != crate::views::ViewMode::Details
            || !self.views.details.header_contains(x, y)
        {
            return false;
        }
        self.finish_marquee(ctx);
        self.hide_tooltip(ctx);
        let scale = ctx.g.dpi().max(96.0) / 96.0;
        let client = ctx
            .ui
            .rects
            .get(ctx.ui.content)
            .zip(ctx.ui.rects.get(ctx.ui.status))
            .map_or([x / scale, y / scale], |(content, status)| {
                [content.right as f32 / scale, status.bottom as f32 / scale]
            });
        let (columns, group) = {
            let shared = self.views.details.prefs().borrow();
            (shared.prefs.menu_columns(), shared.prefs.group_by)
        };
        self.menu
            .open_header([x / scale, y / scale], client, &columns, group);
        ctx.changed(true);
        true
    }
    /// Writes the shared Details column preferences into settings when they changed.
    pub(crate) fn persist_columns(&mut self, ctx: &mut PaneContext<'_>) {
        if self.views.details.take_prefs_dirty() {
            self.views.details.prefs().borrow().prefs.save(ctx.settings);
        }
    }
    pub(crate) fn set_active(&mut self, ctx: &mut PaneContext<'_>, active: bool) {
        if !active {
            self.finish_marquee(ctx);
            self.clear_home_hover(ctx);
        }
        if !active && self.menu.is_open() {
            self.menu.close();
            *ctx.dirty = true;
        }
        let dirty = ctx.ui.input.active != active
            && (ctx.ui.input.keyboard_cues || !self.model.selection.selected.is_empty());
        ctx.ui.input.active = active;
        ctx.changed(dirty);
    }
    pub(crate) fn edit_blur(&mut self, ctx: &mut PaneContext<'_>, focused: HWND) {
        ctx.ui.input.active = focused == ctx.hwnd;
        // Preserve deliberate toolbar focus; clear only stale address focus.
        if ctx.ui.input.focused == Some(ctx.ui.path) {
            ctx.ui
                .input
                .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
        }
        ctx.changed(true);
    }
    pub(crate) fn tooltip_tick(&mut self, ctx: &mut PaneContext<'_>) {
        platform::kill_timer(ctx.hwnd, TIMER_TOOLTIP);
        self.address.tooltip_visible = true;
        ctx.changed(true);
    }
    pub(crate) fn execute(&mut self, ctx: &mut PaneContext<'_>, command: &Command, focus: bool) {
        if focus {
            let dirty = ctx.ui.execute_focus(command);
            if ctx.ui.input.focused != Some(ctx.ui.content) {
                self.model.typeahead.clear();
                self.list_utf16 = Default::default();
            }
            ctx.changed(dirty);
        } else {
            if let Ok(mut d) = ctx.diag.try_borrow_mut() {
                if let Err(e) = d.log.info(&format!("command: {command:?}")) {
                    d.error(&format!("command log: {e}"));
                }
            }
            if self.log_page_command(ctx, command) {
                return;
            }
            if self.special_command(ctx, command) {
                return;
            }
            match command {
                Command::OpenActionLog => self.open_action_log(ctx),
                Command::OpenHome => self.enter_special(ctx, special::Location::Home),
                Command::OpenRecycleBin => self.enter_special(ctx, special::Location::RecycleBin),
                Command::NavigatePath(input) => {
                    record(ctx.diag, "navigate_requested", &[]);
                    let _ = self.navigate_input(ctx, input);
                }
                Command::Back => {
                    self.history_step(ctx, crate::pane::navigation::NavigationKind::Back)
                }
                Command::Forward => {
                    self.history_step(ctx, crate::pane::navigation::NavigationKind::Forward)
                }
                Command::Up => self.navigate_parent(ctx),
                Command::Refresh => self.refresh(ctx),
                Command::Rename => self.rename_command(ctx),
                Command::Undo => self.undo(ctx),
                Command::Redo => self.redo(ctx),
                Command::Copy => self.clip_copy(ctx, false),
                Command::Cut => self.clip_copy(ctx, true),
                Command::Paste => self.clip_paste(ctx),
                Command::PasteShortcut => self.paste_shortcut(ctx),
                Command::CopyPath => self.copy_as_path(ctx),
                Command::Delete => self.delete_selection(ctx, false),
                Command::DeletePermanent => self.delete_selection(ctx, true),
                Command::NewFolder => self.new_folder(ctx),
                Command::Duplicate => self.duplicate(ctx),
                Command::SelectNone => self.select_none(ctx),
                Command::InvertSelection => self.invert_selection(ctx),
                Command::Properties => self.properties(ctx),
                Command::ToggleHidden => self.toggle_hidden(ctx),
                Command::ToggleExtensions => self.toggle_extensions(ctx),
                Command::SwitchView(digit) => {
                    if let Some(mode) = self.prefs.shortcut(*digit) {
                        self.switch_view(ctx, mode, "key");
                    }
                }
                Command::ViewMenu => self.toggle_menu(ctx),
                Command::ToggleFilterBar => self.toggle_filter_bar(ctx),
                _ => {}
            }
        }
    }
    pub(crate) fn xbutton_command(wp: WPARAM) -> Option<Command> {
        match (wp.0 >> 16) & 0xffff {
            1 => Some(Command::Back),
            2 => Some(Command::Forward),
            _ => None,
        }
    }
    pub(crate) fn app_command(lp: LPARAM) -> Option<Command> {
        match ((lp.0 as usize >> 16) & 0xffff) & !0xf000 {
            1 => Some(Command::Back),
            2 => Some(Command::Forward),
            3 => Some(Command::Refresh),
            _ => None,
        }
    }
}
