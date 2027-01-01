//! Client input decisions for one pane; native focus/capture stays in window.
use super::*;
impl Pane<'_> {
    pub(crate) fn mouse_move(&mut self, ctx: &mut PaneContext<'_>, point: POINT) -> bool {
        if self.overlay_move(ctx, point) {
            let dirty = ctx.ui.input.hover(None) | self.s.views.active_mut().clear_hover();
            ctx.changed(dirty);
            return !std::mem::replace(&mut self.w.tracking_client, true);
        }
        if self.s.menu.is_open() {
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            let dirty = self
                .s
                .menu
                .hover(point.x as f32 / scale, point.y as f32 / scale);
            ctx.changed(dirty);
            return !std::mem::replace(&mut self.w.tracking_client, true);
        }
        if self.w.drag.press.is_some() && self.drag_move(ctx, point) {
            return !std::mem::replace(&mut self.w.tracking_client, true);
        }
        let hit = ctx.ui.hover_test(point.x, point.y);
        if self.marquee_pending() {
            if self.s.marquee_cancel_generation != ctx.ui.input.cancel_generation {
                self.finish_marquee(ctx);
            } else {
                self.move_marquee(ctx, [point.x as f32, point.y as f32]);
                return !std::mem::replace(&mut self.w.tracking_client, true);
            }
        }
        self.navigation_hover(ctx, hit, point);
        if self.s.log_page.open {
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            let dirty = ctx.ui.input.hover(hit)
                | self
                    .s
                    .log_page
                    .set_hover(point.x as f32 / scale, point.y as f32 / scale);
            ctx.changed(dirty);
            return !std::mem::replace(&mut self.w.tracking_client, true);
        }
        if self.s.location != special::Location::Folder {
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            let dirty = ctx.ui.input.hover(hit);
            if self.s.location == special::Location::Home {
                self.home_move(ctx, point.x as f32 / scale, point.y as f32 / scale);
            } else if let Some(disk) = &mut self.s.disk {
                let moved = disk.move_to(point.x as f32 / scale, point.y as f32 / scale);
                ctx.changed(moved);
            } else {
                self.bin_move(ctx, point.x as f32 / scale, point.y as f32 / scale);
            }
            ctx.changed(dirty);
            return !std::mem::replace(&mut self.w.tracking_client, true);
        }
        let model = &mut self.s.model;
        let dirty = ctx.ui.input.hover(hit)
            | self
                .s
                .views
                .active_mut()
                .pointer_move(model, point.x as f32, point.y as f32);
        self.update_cloud_hover(ctx, point);
        ctx.changed(dirty);
        !std::mem::replace(&mut self.w.tracking_client, true)
    }
    pub(crate) fn tracking_failed(&mut self) {
        self.w.tracking_client = false;
    }
    pub(crate) fn mouse_leave(&mut self, ctx: &mut PaneContext<'_>) {
        self.clear_home_hover(ctx);
        if self.s.recycle.hover.take().is_some() {
            ctx.changed(true);
        }
        if self.s.disk.as_mut().is_some_and(|d| d.leave()) {
            ctx.changed(true);
        }
        self.w.tracking_client = false;
        self.hide_tooltip(ctx);
        ctx.changed(self.w.ops.panel.point_at(None));
        self.s.address.hovered = None;
        self.s.model.panel.hovered = false;
        let dirty = ctx.ui.input.hover(None)
            | self.s.views.active_mut().clear_hover()
            | self.s.menu.hover(-1.0, -1.0)
            | self.s.log_page.hover.take().is_some();
        ctx.changed(dirty);
    }
    pub(crate) fn pointer_down(
        &mut self,
        ctx: &mut PaneContext<'_>,
        point: POINT,
        keys: usize,
        double: bool,
    ) -> Option<bool> {
        let scale = ctx.g.dpi().max(96.) / 96.;
        let git_open = self.s.git_bar.open;
        let dip = [point.x as f32 / scale, point.y as f32 / scale];
        if self.w.ops.panel.hit(dip[0], dip[1]).is_none() && self.s.git_bar.click(dip) {
            ctx.changed(true);
            return Some(false);
        }
        ctx.changed(git_open);
        if self.s.log_page.open {
            if !double && ctx.ui.hit_test(point.x, point.y) == Some(ctx.ui.content) {
                let scale = ctx.g.dpi().max(96.0) / 96.0;
                ctx.ui
                    .input
                    .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
                self.log_page_press(ctx, point.x as f32 / scale, point.y as f32 / scale);
            }
            return Some(false);
        }
        if let Some(capture) = self.overlay_pointer_down(ctx, point) {
            return Some(capture);
        }
        let (x, y) = (point.x as f32, point.y as f32);
        if double
            && !self.s.menu.is_open()
            && self.s.location == special::Location::Folder
            && self.s.views.mode == crate::views::ViewMode::Details
        {
            if let Some(column) = self.s.views.details.divider_hit(x, y) {
                self.s.views.details.request_autofit(column);
                ctx.changed(true);
                return Some(false);
            }
            // CS_DBLCLKS replaces the second down. Let the matching up
            // commit a normal header click, including the select-all hit test.
            if self.s.views.details.header_contains(x, y) {
                return Some(self.press(ctx, point, keys, false));
            }
        }
        if double
            && (self.s.menu.is_open()
                || (self.s.location == special::Location::Folder && !self.view().in_body(x, y)))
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
        if self.s.location == special::Location::Home {
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            if self
                .s
                .home_page
                .hit(point.x as f32 / scale, point.y as f32 / scale)
                .is_none()
            {
                self.clear_home_hover(ctx);
            }
        }
        if self.s.menu.is_open() {
            // An open view menu takes the press: an item activates, outside closes.
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            let action = self
                .s
                .menu
                .press(point.x as f32 / scale, point.y as f32 / scale);
            match action {
                Some(action) => self.menu_action(ctx, action),
                None => self.s.menu.close(),
            }
            ctx.changed(true);
            return false;
        }
        let hit = ctx.ui.hit_test(point.x, point.y);
        if hit == Some(ctx.ui.path) {
            let scale = ctx.g.dpi() / 96.0;
            match self
                .s
                .address
                .hit(point.x as f32 / scale, point.y as f32 / scale)
            {
                crate::pane::address::Hit::Segment(i) => {
                    self.s.address.pressed = Some(i);
                    ctx.ui
                        .input
                        .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
                    ctx.changed(true);
                    return true;
                }
                crate::pane::address::Hit::Inert => return false,
                crate::pane::address::Hit::Chevron(_) => return false,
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
        if self.s.location != special::Location::Folder {
            if hit == Some(ctx.ui.content) {
                ctx.ui
                    .input
                    .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
                let scale = ctx.g.dpi().max(96.0) / 96.0;
                let (x, y) = (point.x as f32 / scale, point.y as f32 / scale);
                return if self.s.location == special::Location::Home {
                    self.home_press(ctx, x, y)
                } else if let Some(disk) = &mut self.s.disk {
                    let pressed = disk.press(x, y, double);
                    ctx.changed(true);
                    pressed
                } else {
                    self.bin_press(ctx, x, y, keys, double)
                };
            }
            ctx.changed(dirty);
            return ctx.ui.input.pressed.is_some();
        }
        if hit == Some(ctx.ui.content) {
            let scale = ctx.g.dpi().max(96.) / 96.;
            if let Some(b) = self.s.password_boxes(scale) {
                let (x, y) = (point.x as f32, point.y as f32);
                if crate::views::scroll::contains(b.clip, x, y) {
                    let field = crate::views::scroll::contains(b.field, x, y);
                    let button = crate::views::scroll::contains(b.button, x, y);
                    if field || button {
                        ctx.ui
                            .input
                            .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
                        if self.in_miller() {
                            self.miller_press_column(ctx, [x, y]);
                        }
                        if !self.s.model.panel.password.busy {
                            self.s.model.panel.password.request_focus = field;
                            let _ = platform::post(
                                ctx.hwnd,
                                if field {
                                    crate::window::password::WM_SYNC
                                } else {
                                    crate::window::password::WM_SUBMIT
                                },
                            );
                        }
                        ctx.changed(true);
                        return false;
                    }
                }
            }
        }
        if self.in_miller() && hit == Some(ctx.ui.content) {
            let p = [point.x as f32, point.y as f32];
            if self.miller_grip_press(ctx, p, keys & 8 != 0, double) {
                self.cancel_miller_open(ctx);
                return true;
            }
            self.miller_press_column(ctx, p);
            let view = &self.s.views.miller;
            if let Some(i) = view.column_at(p).filter(|i| *i != view.current_index()) {
                if view.password_boxes(i).is_some_and(|boxes| {
                    boxes
                        .into_iter()
                        .any(|r| crate::views::scroll::contains(r, p[0], p[1]))
                }) {
                    if let Some(path) = view.path(i).map(std::path::Path::to_owned) {
                        self.request_folder(ctx, path, None);
                    }
                    return true;
                }
            }
            if let Some(index) = self.s.views.miller.retry_at(p) {
                if index == self.s.views.miller.current_index() {
                    self.refresh(ctx);
                } else {
                    self.s.views.miller.retry(index);
                    self.s.miller.work.invalidate_counts();
                }
                ctx.changed(true);
                return true;
            }
        }
        if hit == Some(ctx.ui.content) {
            let (x, y) = (point.x as f32, point.y as f32);
            if self
                .s
                .views
                .active_mut()
                .checkbox_press(&mut self.s.model, x, y)
            {
                self.drag_cancel_press();
                self.cancel_miller_open(ctx);
                if self.in_miller() {
                    self.cancel_miller_load(ctx, None);
                }
                ctx.changed(true);
                return false;
            }
            let tree = match self.s.views.mode {
                crate::views::ViewMode::Details => {
                    self.s.views.details.tree_button_at(&self.s.model, x, y)
                }
                crate::views::ViewMode::List => {
                    self.s.views.list.tree_button_at(&self.s.model, x, y)
                }
                _ => None,
            };
            if let Some(id) = tree {
                // The expand button never selects, drags or double-click opens.
                self.toggle_tree(ctx, id);
                return false;
            }
            if self.s.views.details.clear_tree_error() | self.s.views.list.clear_tree_error() {
                ctx.changed(true);
            }
        }
        if let Some(index) = self
            .s
            .views
            .active()
            .group_header_at(point.x as f32, point.y as f32)
        {
            self.toggle_group(ctx, index);
            return false;
        }
        let model = &mut self.s.model;
        let down = self
            .s
            .views
            .active_mut()
            .pointer_down(model, point.x as f32, point.y as f32);
        if let Some(column) = down.sort {
            self.apply_user_sort(ctx, super::view_ops::UserSort::Header(column));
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
        self.drag_release(ctx);
        self.release_marquee(ctx);
        if let Some(pressed) = self.s.address.pressed.take() {
            let scale = ctx.g.dpi() / 96.0;
            if self
                .s
                .address
                .hit(point.x as f32 / scale, point.y as f32 / scale)
                == crate::pane::address::Hit::Segment(pressed)
            {
                if let Some(path) = self.s.address.target(pressed) {
                    self.request_folder(ctx, path, None);
                }
            }
            ctx.changed(true);
            return None;
        }
        let hit = ctx.ui.hit_test(point.x, point.y);
        let dirty = ctx.ui.input.pressed.is_some();
        if self.s.location != special::Location::Folder {
            if self.s.location == special::Location::Home {
                let scale = ctx.g.dpi().max(96.0) / 96.0;
                self.home_release(ctx, point.x as f32 / scale, point.y as f32 / scale);
            } else if self.s.location == special::Location::RecycleBin {
                self.bin_release(ctx);
            } else {
                let scale = ctx.g.dpi().max(96.0) / 96.0;
                self.disk_release(ctx, point.x as f32 / scale, point.y as f32 / scale);
            }
            let activated = ctx.ui.input.release(hit);
            ctx.changed(dirty);
            return activated.and_then(|id| ctx.ui.button_command(id));
        }
        let retry = {
            let pressed = std::mem::take(&mut self.s.model.panel.pressed);
            let scale = ctx.g.dpi().max(96.0) / 96.0;
            pressed
                && self
                    .s
                    .model
                    .panel
                    .hit_retry(point.x as f32 / scale, point.y as f32 / scale)
        };
        if self.s.views.mode == crate::views::ViewMode::Details {
            let header = self
                .s
                .views
                .details
                .header_release(point.x as f32, point.y as f32);
            if let Some(column) = header.sort {
                self.apply_user_sort(ctx, super::view_ops::UserSort::Header(column));
            }
            if header.location_sort && self.s.search.active() {
                self.apply_user_sort(ctx, super::view_ops::UserSort::SearchLocation);
            }
            if header.handled {
                self.persist_columns(ctx);
                ctx.changed(true);
            }
        }
        self.s.views.active_mut().release();
        let activated = ctx.ui.input.release(hit);
        ctx.changed(dirty);
        if retry {
            let path = &self.s.navigation.current;
            if !self.s.search.active()
                && crate::window::remote::request_address(ctx.hwnd, self.s, path)
            {
                return None;
            }
            Some(Command::Refresh)
        } else {
            activated.and_then(|id| ctx.ui.button_command(id))
        }
    }
    pub(crate) fn capture_changed(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.log_page.open {
            return;
        }
        self.drag_cancel_press();
        self.w.ops.panel.cancel_download_press();
        self.clear_home_hover(ctx);
        self.finish_marquee(ctx);
        let dirty = ctx.ui.input.cancel_press();
        let crumb = self.s.address.pressed.take().is_some();
        if self.s.location != special::Location::Folder {
            if self.s.location == special::Location::RecycleBin {
                self.bin_cancel_drag(ctx);
            }
            if let Some(disk) = &mut self.s.disk {
                disk.cancel_press();
            }
            ctx.changed(dirty || crumb);
            return;
        }
        self.s.model.panel.pressed = false;
        let header_pressed = self.s.views.mode == crate::views::ViewMode::Details
            && (self.s.views.details.pressed_column().is_some()
                || self.s.views.details.is_resizing_column());
        self.s.views.active_mut().release();
        self.persist_columns(ctx);
        ctx.changed(dirty || crumb || header_pressed);
    }
    /// Writes the shared Details column preferences into settings when they changed.
    pub(crate) fn persist_columns(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.views.details.take_prefs_dirty() {
            self.s
                .views
                .details
                .prefs()
                .borrow()
                .prefs
                .save(ctx.settings);
        }
    }
    pub(crate) fn set_active(&mut self, ctx: &mut PaneContext<'_>, active: bool) {
        if !active {
            self.finish_marquee(ctx);
            self.clear_home_hover(ctx);
        }
        if !active && self.s.menu.is_open() {
            self.s.menu.close();
            *ctx.dirty = true;
        }
        let dirty = ctx.ui.input.active != active
            && (ctx.ui.input.keyboard_cues || !self.s.model.selection.selected.is_empty());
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
        platform::kill_timer(ctx.hwnd, crate::window::nav_popup::TIMER_TOOLTIP);
        if self.w.ops.panel.hover.is_some() {
            self.w.ops.panel.show_tip();
        } else if std::mem::take(&mut self.s.home_page.hover.tip_pending) {
            let page = &mut self.s.home_page;
            if let (Some(_), Some(engine)) = (page.hover.disk, ctx.text.as_ref()) {
                let text = self
                    .s
                    .model
                    .strings
                    .t(oriel_core::catalogue::Key::Disk_Show)
                    .encode_utf16()
                    .collect::<Vec<_>>();
                page.hover.path_tip = engine.preview_layout(&text, 320., false, true).ok();
            } else if let (Some(card), Some(engine)) = (page.recent_hover(), ctx.text.as_ref()) {
                let path = card
                    .path
                    .to_string_lossy()
                    .encode_utf16()
                    .collect::<Vec<_>>();
                let width = (page.rect[2] - page.rect[0] - 16.).clamp(1., 520.);
                page.hover.path_tip = engine.preview_layout(&path, width, false, true).ok();
            }
        } else if let Some(tip) = self.s.cloud_tip.as_mut() {
            tip.show();
        } else {
            self.s.address.tooltip_visible = true;
        }
        ctx.changed(true);
    }
    pub(crate) fn execute(&mut self, ctx: &mut PaneContext<'_>, command: &Command, focus: bool) {
        if focus {
            let dirty = ctx.ui.execute_focus(command);
            if ctx.ui.input.focused != Some(ctx.ui.content) {
                self.s.model.typeahead.clear();
                self.w.list_utf16 = Default::default();
            }
            ctx.changed(dirty);
        } else {
            if let Ok(mut d) = ctx.diag.try_borrow_mut() {
                if let Err(e) = d.log.info(&format!("command: {command:?}")) {
                    d.error(&format!("command log: {e}"));
                }
            }
            if self.bin_shortcut(ctx, command)
                || self.disk_shortcut(ctx, command)
                || self.special_command(ctx, command)
            {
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
                Command::CopyPath => self.copy_path_command(ctx, false),
                Command::Delete => self.delete_selection(ctx, false),
                Command::DeletePermanent => self.delete_selection(ctx, true),
                Command::CompressToZip | Command::ExtractHere | Command::ExtractToFolder => {
                    self.archive_command(ctx, command)
                }
                Command::NewFolder => self.new_folder(ctx),
                Command::Duplicate => self.duplicate(ctx),
                Command::SelectAll => self.select_all_shortcut(ctx),
                Command::EqualizeColumns => self.width_shortcut(ctx, true),
                Command::AutoFitColumns => self.width_shortcut(ctx, false),
                Command::SelectNone => self.select_none(ctx),
                Command::InvertSelection => self.invert_selection(ctx),
                Command::Properties => self.properties(ctx),
                Command::ToggleHidden => self.toggle_hidden(ctx),
                Command::ToggleExtensions => self.toggle_extensions(ctx),
                Command::SwitchView(digit) => {
                    if let Some(mode) = self.s.prefs.shortcut(*digit) {
                        self.switch_view(ctx, mode, "key");
                    }
                }
                Command::ToggleFilterBar => self.toggle_filter_bar(ctx),
                Command::OpenTerminal => self.terminal_command(ctx),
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
