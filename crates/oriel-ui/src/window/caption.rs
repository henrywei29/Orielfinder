//! Extra main-window caption areas. WM_NCHITTEST can re-enter while APP is
//! borrowed, so it reads painted geometry and separate interaction flags.
use super::*;
use crate::{
    command_bar::{contains, BarLayout},
    sidebar::{ShellColumns, SidebarLayout},
};

thread_local! {
    static ROWS: RefCell<Option<Box<Rows>>> = const { RefCell::new(None) };
    pub(super) static IN_MENU: Cell<bool> = const { Cell::new(false) };
    static UPDATING: Cell<bool> = const { Cell::new(false) };
}

#[derive(Default)]
pub(super) struct Rows {
    scale: f32,
    blocked: bool,
    painted_expanded: bool,
    search_changing: bool,
    sidebar: Option<(ShellColumns, SidebarLayout)>,
    address: Option<Rect>,
    controls: Vec<Rect>,
    command: Option<(Rect, BarLayout)>,
}

pub(super) fn publish(app: &App, bar: BarLayout) {
    if app.tool.is_some() {
        return;
    }
    ROWS.with_borrow_mut(|slot| {
        let rows = slot.get_or_insert_with(Box::default);
        rows.painted_expanded = app.search.expanded(&app.win.active().search.text);
        rows.update(&app.ui, bar);
        rows.update_sidebar(&app.sidebar, app.sidebar_columns());
    });
}

// Synchronous messages can arrive halfway through a state change.
pub(super) fn begin_update() {
    UPDATING.set(true);
}

// A popup can take input immediately, before WM_PAINT. Read the flags while
// with_app still owns the borrow, without rebuilding either layout.
pub(super) fn sync(app: &App) {
    ROWS.with_borrow_mut(|slot| {
        let Some(rows) = slot else { return };
        if app.closing {
            rows.blocked = true;
            return;
        }
        let pane = app.win.active();
        rows.blocked = app.command_bar.overflow
            || app.chrome_blocked(pane)
            || app.overlay_open()
            || app.nav_popup.popup.is_open()
            || pane.menu.is_open()
            || pane.model.panel.encrypted()
            || app.win.services.ops.panel.visible();
        // Ctrl+F moves the native EDIT before paint. During that move the
        // focus request is already consumed but focus has not yet arrived.
        rows.search_changing =
            app.search.syncing || rows.painted_expanded != app.search.expanded(&pane.search.text);
    });
    UPDATING.set(false);
}

pub(super) fn resolve(hit: Hit, x: i32, y: i32) -> Hit {
    ROWS.with_borrow(|slot| {
        let Some(rows) = slot else { return hit };
        let blocked =
            UPDATING.get() || FULLSCREEN.get() || IN_MENU.get() || workspaces::modal_open();
        rows.hit(hit, x, y, blocked)
    })
}

impl Rows {
    pub(super) fn update(&mut self, ui: &Demo, bar: BarLayout) {
        self.command = ui.rects.get(ui.command_bar).map(|rect| (rect, bar));
        // The single-pane row disappears in split mode. Keep every child,
        // including disabled buttons and the editable padding after the path.
        let scale = ui.dpi().max(96) as f32 / 96.;
        let address = ui.rects.get(ui.toolbar);
        if self.address == address && self.scale == scale {
            return;
        }
        self.scale = scale;
        self.address = address;
        self.controls.clear();
        if let Some(row) = ui.tree.get(ui.toolbar).filter(|_| self.address.is_some()) {
            self.controls
                .extend(row.children().iter().filter_map(|&id| ui.rects.get(id)));
        }
    }

    pub(super) fn update_sidebar(&mut self, side: &sidebar::SidebarState, columns: ShellColumns) {
        self.sidebar = side.visible.then(|| {
            let header = side.header_layout(columns.sidebar.bottom as f32 / self.scale);
            (columns, header)
        });
    }

    pub(super) fn hit(&self, base: Hit, x: i32, y: i32, blocked: bool) -> Hit {
        if !matches!(base, Hit::Client | Hit::Caption) {
            return base;
        }
        let blocked = blocked || self.blocked;
        // The sliding sidebar can cover tabs and either row. Its splitter
        // remains a client target even above the original title bar.
        if let Some((columns, header)) = &self.sidebar {
            if columns.splitter.contains(x, y) {
                return Hit::Client;
            }
            if columns.sidebar.contains(x, y) {
                let dy = y as f32 / self.scale;
                if !blocked
                    && dy < header.viewport[1]
                    && header.hit(x as f32 / self.scale, dy).is_none()
                {
                    return Hit::Caption;
                }
                return Hit::Client;
            }
        }
        if blocked {
            return base;
        }
        if self.address.is_some_and(|r| r.contains(x, y))
            && !self.controls.iter().any(|r| r.contains(x, y))
        {
            return Hit::Caption;
        }
        if self.search_changing {
            return base;
        }
        if let Some((_, bar)) = self.command.as_ref().filter(|(r, _)| r.contains(x, y)) {
            let (dx, dy) = (x as f32 / self.scale, y as f32 / self.scale);
            if !contains(bar.search, dx, dy) && bar.hit(dx, dy).is_none() {
                return Hit::Caption;
            }
        }
        base
    }
}

#[cfg(test)]
mod tests;
