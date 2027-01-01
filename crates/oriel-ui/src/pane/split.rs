//! Pane side of the classic split (M5.7, spec 05 §活动窗格判定 / §经典分割窗格头部):
//! what a pane does when it gains / loses "active", focusing its content, and the
//! header's copy-path command.
use super::*;

/// Where the keyboard focus goes when a pane becomes active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaneFocus {
    /// Keep it (it is already in this pane, or on window chrome).
    Keep,
    /// The pane's content element only (a pointer press is about to land).
    Content,
    /// `FocusActivePane` (F6 / toggle): Miller → its last column.
    Pane,
}

impl Pane<'_> {
    pub(crate) fn copy_path_command(&mut self, ctx: &mut PaneContext<'_>, toolbar: bool) {
        if toolbar {
            self.copy_pane_path(ctx);
        } else {
            self.copy_as_path(ctx);
        }
    }
    /// Another pane of the tab became active: transient UI of this pane closes
    /// (view menu, tooltip, hover). The window's one filter EDIT follows the
    /// active pane, so this pane's filter bar closes like on a tab switch.
    pub(crate) fn pane_deactivated(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.home.cancel_recent();
        let closed = ctx.nav_popup.close();
        ctx.changed(closed);
        self.blur_password(ctx);
        self.s.preview.stop_media(ctx.g);
        self.s.preview.blur();
        self.hide_tooltip(ctx);
        self.s.address.clear_error();
        self.close_filter_bar(ctx);
        self.clear_home_hover(ctx);
        if self.s.menu.is_open() {
            self.s.menu.close();
        }
        self.s.address.hovered = None;
        self.s.address.pressed = None;
        let _ = self.s.views.active_mut().clear_hover();
        ctx.changed(true);
    }
    /// This pane became the tab's active pane: window-level chrome (status bar,
    /// disk space, title, nav buttons) now shows it.
    pub(crate) fn pane_activated(&mut self, ctx: &mut PaneContext<'_>, focus: PaneFocus) {
        self.w.shell.activate_pane();
        self.s.plan.icons = None;
        if self.s.location == special::Location::Folder {
            self.request_disk(ctx, self.s.navigation.current.clone());
        }
        self.sync_navigation_buttons(ctx);
        self.post_path_display(ctx);
        self.search_again_if_outdated(ctx);
        // The other pane can have taken the window's search worker.
        if self.s.search.is_whole_computer()
            && !self.s.search.done
            && self.s.search.token.is_cancelled()
        {
            self.restart_search(ctx);
        }
        match focus {
            PaneFocus::Keep => {}
            PaneFocus::Content => {
                let cues = ctx.ui.input.keyboard_cues;
                ctx.ui.input.focus(&ctx.ui.tree, Some(ctx.ui.content), cues);
            }
            PaneFocus::Pane => self.focus_pane_content(ctx),
        }
        ctx.changed(true);
    }
    /// `FocusActivePane` (05 §经典分割的活动窗格): Miller → the last column,
    /// without auto-selecting its first item; other views → the list.
    pub(crate) fn focus_pane_content(&mut self, ctx: &mut PaneContext<'_>) {
        if self.in_miller() {
            let count = self.s.views.miller.column_count();
            if count > 0 {
                self.s
                    .views
                    .miller
                    .focus_column(count - 1, &mut self.s.model, false);
            }
        }
        let cues = ctx.ui.input.keyboard_cues;
        ctx.ui.input.focus(&ctx.ui.tree, Some(ctx.ui.content), cues);
        ctx.changed(true);
    }
    /// After the pane's width changed (split on / off, divider): Miller keeps its
    /// active column in view.
    pub(crate) fn reveal_miller(&mut self) {
        if self.in_miller() && self.s.location == special::Location::Folder {
            let i = self.s.views.miller.active_index();
            self.s
                .views
                .miller
                .focus_column(i, &mut self.s.model, false);
        }
    }
    /// Pane header "copy path" (05 §经典分割窗格头部): this pane's folder, toast
    /// 2000 ms; nothing for Home / bin (no path).
    pub(crate) fn copy_pane_path(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.location != special::Location::Folder || self.s.search.is_whole_computer() {
            return;
        }
        let text = super::navigation::display(&self.s.navigation.current);
        if text.is_empty() {
            return;
        }
        let strings = self.edit_strings();
        match oriel_shell::clipboard::set_text(ctx.hwnd.0 as isize, &text) {
            Ok(_) => {
                self.clip_forget();
                self.toast(
                    ctx,
                    strings.path_copied(),
                    toast::ToastKind::Success,
                    Some(Duration::from_millis(2000)),
                );
                record(
                    ctx.diag,
                    "pane_path_copied",
                    &[
                        ("pane", &self.s.id.0.to_string()),
                        ("command", "CopyPath"),
                        ("path", &text),
                        ("toast", strings.path_copied()),
                    ],
                );
            }
            Err(e) => error(ctx.diag, &format!("copy pane path: {e}")),
        }
    }
    /// Enablement of this pane's header copy / sort / view buttons.
    pub(crate) fn sync_header_buttons(&mut self, ctx: &mut PaneContext<'_>) {
        let folder = self.s.location == special::Location::Folder;
        let view = self.s.location != special::Location::RecycleBin;
        ctx.ui.set_header(folder, folder, view);
    }
}
