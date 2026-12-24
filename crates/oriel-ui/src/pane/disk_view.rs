//! One live scan per disk tab. The UI only consumes immutable snapshots.
use super::{
    context_menu::{self as cm, Cmd},
    disk_page::{Hit, Layout, Page},
    edit_ops::{Item, Target},
    menus::{Origin, Popup},
    selection::{self, Move},
    special::Location,
    Pane, PaneContext,
};
use crate::{
    command::{Command, KeyChord},
    strings::{file_size, Strings},
    views::scroll,
    window::tabs::TabRequest,
};
use oriel_core::catalogue::Key;
use oriel_fs::disk_usage::{DirView, DiskUsageScan, NodeId, Progress, Row, ScanState, ViewRequest};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub(crate) const WM_DISK_USAGE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 119;

pub(crate) fn local(path: &Path) -> bool {
    oriel_fs::is_local_drive_path(path)
        && oriel_core::location::VirtualLocation::from_path(path).is_none()
}

pub(crate) struct DiskView {
    pub root: PathBuf,
    pub scan: Option<DiskUsageScan>,
    pub progress: Progress,
    pub view: Option<Arc<DirView>>,
    pub request: ViewRequest,
    pub page: Page,
    pub offset: f32,
    pub selected: Option<usize>,
    pub hover: Option<Hit>,
    pub pointer: [f32; 2],
    pub revision: u64,
    pressed: Option<Hit>,
    double: bool,
    drag: Option<f32>,
    reveal: Option<NodeId>,
    /// The selected row by node, in the form the accessibility monitor compares.
    pub selection: selection::Selection,
}

impl DiskView {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            scan: None,
            progress: Progress::default(),
            view: None,
            request: ViewRequest::default(),
            page: Page::default(),
            offset: 0.,
            selected: None,
            hover: None,
            pointer: [0.; 2],
            revision: 0,
            pressed: None,
            double: false,
            drag: None,
            reveal: None,
            selection: Default::default(),
        }
    }
    fn sync_selection(&mut self) {
        let id = self.selected_row().map(|r| r.id.raw());
        if self.selection.focus == id {
            return;
        }
        self.selection.selected.clear();
        self.selection.focus = id;
        self.selection.anchor = id;
        if let Some(id) = id {
            self.selection.selected.insert(id);
        }
    }
    pub fn position(&self, key: u32) -> Option<usize> {
        self.rows().iter().position(|r| r.id.raw() == key)
    }
    /// Paths an operation touched: gone ones leave the totals, returned ones rejoin.
    pub fn changed(&self, paths: Vec<PathBuf>) {
        let paths: Vec<_> = paths
            .into_iter()
            .filter(|p| *p != self.root && p.starts_with(&self.root))
            .collect();
        if let Some(scan) = self.scan.as_ref().filter(|_| !paths.is_empty()) {
            scan.remove_paths(paths.clone());
            scan.refresh_paths(paths);
        }
    }
    pub fn leave(&mut self) -> bool {
        self.pointer = [-1.; 2];
        self.hover.take().is_some()
    }
    pub fn bench_scroll(&mut self, step: f32) {
        let max = self.max_scroll();
        self.offset = if self.offset + step > max {
            0.
        } else {
            self.offset + step
        };
    }
    /// The item under a point: its folder and row. A nested tile is its own target.
    fn target_at(&mut self, x: f32, y: f32) -> Option<(PathBuf, Row)> {
        let v = self.view.clone()?;
        match self.hit(x, y)? {
            Hit::Row(i) => {
                self.selected = Some(i);
                self.sync_selection();
                self.target()
            }
            Hit::Tile(i) => {
                let tile = v.tiles.get(i)?;
                let row = tile.item.clone()?;
                let Some(parent) = tile.parent else {
                    self.selected = v.rows.iter().position(|r| r.id == row.id);
                    self.sync_selection();
                    return self.target();
                };
                let folder = v.rows.iter().find(|r| r.id == parent)?;
                Some((v.row_path(folder), row))
            }
            _ => None,
        }
    }
    fn target(&self) -> Option<(PathBuf, Row)> {
        Some((
            self.view.as_ref()?.path.clone(),
            self.selected_row()?.clone(),
        ))
    }
    pub fn title(&self, s: &Strings) -> String {
        let name = self
            .root
            .file_name()
            .unwrap_or(self.root.as_os_str())
            .to_string_lossy();
        format!("{} – {}", s.t(Key::Disk_Title), name)
    }
    pub fn running(&self) -> bool {
        self.scan.is_some() && self.progress.state == ScanState::Scanning
    }
    pub fn rows(&self) -> &[Row] {
        self.view.as_ref().map_or(&[], |v| &v.rows)
    }
    pub fn selected_row(&self) -> Option<&Row> {
        self.rows().get(self.selected?)
    }
    pub fn hover_row(&self) -> Option<(Option<NodeId>, &Row)> {
        match self.hover? {
            Hit::Row(i) => Some((None, self.rows().get(i)?)),
            Hit::Tile(i) => {
                let tile = self.view.as_ref()?.tiles.get(i)?;
                Some((tile.parent, tile.item.as_ref()?))
            }
            _ => None,
        }
    }
    pub fn status(&self, s: &Strings) -> String {
        let Some(v) = &self.view else {
            return self.root.display().to_string();
        };
        let mut path = v.path.clone();
        let mut summary = v.summary;
        if let Some((parent, row)) = self
            .hover_row()
            .or_else(|| self.selected_row().map(|r| (None, r)))
        {
            if let Some(folder) = parent.and_then(|id| v.rows.iter().find(|r| r.id == id)) {
                path.push(&folder.name);
            }
            path.push(&row.name);
            summary = row.summary;
        }
        format!(
            "{}   {}   {}",
            file_size(summary.bytes(v.request.metric)),
            s.fmt(Key::Disk_Files, &[&summary.files]),
            path.display()
        )
    }
    pub fn layout(&mut self, rect: [f32; 4], row: f32) {
        let l = Layout::new(rect, row);
        let [w, h] = l.map_size();
        if self.page.layout.row != l.row {
            self.page = Page::default();
        }
        self.page.layout = l;
        self.offset = self.offset.min(self.max_scroll());
        if (w, h) != (self.request.width, self.request.height) {
            self.request.width = w;
            self.request.height = h;
            self.request();
        }
    }
    fn request(&mut self) {
        if let Some(scan) = &self.scan {
            self.request.generation = self.request.generation.wrapping_add(1);
            scan.request_view(self.request);
        }
    }
    fn navigate(&mut self, dir: NodeId, reveal: Option<NodeId>) {
        self.request.directory = dir;
        self.reveal = reveal;
        self.hover = None;
        self.request();
    }
    pub fn parent(&mut self) {
        if let Some(v) = &self.view {
            if let Some(parent) = v.parent {
                self.navigate(parent, Some(v.request.directory));
            }
        }
    }
    pub fn poll(&mut self) -> bool {
        if self.pressed.is_some() {
            return false;
        }
        let Some(scan) = &self.scan else { return false };
        let Some(v) = scan.take_view() else {
            return false;
        };
        if v.request.generation != self.request.generation {
            return false;
        }
        self.progress = scan.progress();
        self.accept(v);
        true
    }
    fn accept(&mut self, v: Arc<DirView>) {
        let same = self
            .view
            .as_ref()
            .is_some_and(|old| old.request.directory == v.request.directory);
        let row_h = self.page.layout.row.max(1.);
        let top = (self.offset / row_h) as usize;
        let anchor = self.rows().get(top).map(|r| r.id);
        let find = |id| v.rows.iter().position(|r| r.id == id);
        let reveal = self.reveal.take();
        let old = self.selected_row().map(|r| r.id);
        self.selected = if let Some(id) = reveal {
            find(id)
        } else if same {
            old.and_then(find).or_else(|| {
                self.selected
                    .zip(v.rows.len().checked_sub(1))
                    .map(|(i, last)| i.min(last))
            })
        } else {
            None
        };
        self.offset = if same {
            anchor
                .and_then(find)
                .map_or(self.offset, |i| i as f32 * row_h + self.offset % row_h)
        } else {
            0.
        };
        self.request.directory = v.request.directory;
        self.view = Some(v);
        self.offset = self.offset.min(self.max_scroll());
        if reveal.is_some() {
            self.ensure();
        }
        self.hover = self.hit(self.pointer[0], self.pointer[1]);
        self.revision = self.revision.wrapping_add(1);
        self.sync_selection();
    }
    fn ensure(&mut self) {
        if let Some(i) = self.selected {
            let l = self.page.layout;
            self.offset =
                scroll::keep_visible(self.offset, l.height(), l.row, i, self.rows().len())
                    .clamp(0., self.max_scroll());
        }
    }
    /// Scrolls a row into view without selecting it.
    pub fn show_row(&mut self, i: usize) {
        let l = self.page.layout;
        self.offset = scroll::keep_visible(self.offset, l.height(), l.row, i, self.rows().len())
            .clamp(0., self.max_scroll());
    }
    pub fn select(&mut self, i: usize) {
        self.selected = (i < self.rows().len()).then_some(i);
        self.hover = None;
        self.sync_selection();
        self.ensure();
    }
    pub fn wheel(&mut self, delta: i16, lines: u32) {
        let l = self.page.layout;
        self.offset = scroll::wheel_target(
            self.offset,
            delta,
            lines,
            l.row,
            l.height(),
            self.max_scroll(),
        );
        self.hover = None;
    }
    pub fn move_to(&mut self, x: f32, y: f32) -> bool {
        self.pointer = [x, y];
        if let (Some(grab), Some(bar)) = (self.drag, self.bar()) {
            self.offset = bar.drag_offset(y, grab, self.max_scroll());
            return true;
        }
        let hit = self.hit(x, y);
        let changed = self.hover != hit;
        self.hover = hit;
        changed
    }
    pub fn press(&mut self, x: f32, y: f32, double: bool) -> bool {
        self.pointer = [x, y];
        self.pressed = self.hit(x, y);
        self.double = double;
        match self.pressed {
            Some(Hit::Scroll) => {
                if let Some(bar) = self.bar() {
                    let grab = if scroll::contains(bar.thumb, x, y) {
                        y - bar.thumb[1]
                    } else {
                        (bar.thumb[3] - bar.thumb[1]) * 0.5
                    };
                    self.drag = Some(grab);
                    self.offset = bar.drag_offset(y, grab, self.max_scroll());
                }
            }
            Some(Hit::Row(i)) => {
                self.double = double && self.selected == Some(i);
                self.selected = Some(i);
            }
            None => self.selected = None,
            _ => {}
        }
        self.sync_selection();
        self.pressed.is_some()
    }
    /// Shown as cancelled at once: on a busy machine the low-priority scan threads
    /// may take longer to notice and send what they have.
    fn cancel(&mut self) {
        if let Some(scan) = &self.scan {
            scan.cancel();
            self.progress.state = ScanState::Cancelled;
        }
    }
    pub fn cancel_press(&mut self) {
        self.pressed = None;
        self.drag = None;
    }
    pub fn release(&mut self, x: f32, y: f32) -> Option<Hit> {
        self.drag = None;
        self.pressed
            .take()
            .filter(|h| Some(*h) == self.hit(x, y) && (!matches!(h, Hit::Row(_)) || self.double))
    }
}

impl Pane<'_> {
    pub(crate) fn enter_disk(&mut self, ctx: &mut PaneContext<'_>, root: PathBuf, start: bool) {
        self.s.disk = Some(Box::new(DiskView::new(root)));
        self.enter_special(ctx, Location::DiskUsage);
        self.layout(ctx);
        if start {
            self.start_disk(ctx);
        }
    }
    pub(crate) fn open_disk_tab(&mut self, path: PathBuf) {
        if local(&path) {
            self.w.tab_requests.push(TabRequest::DiskUsage(path));
        }
    }
    pub(crate) fn start_disk(&mut self, ctx: &mut PaneContext<'_>) {
        let Some(d) = &mut self.s.disk else { return };
        let wake = crate::workspace::Wake::new(self.s.load.wake.window.clone(), self.s.id);
        d.scan = Some(DiskUsageScan::start(d.root.clone(), move || {
            wake.post(WM_DISK_USAGE);
        }));
        d.view = None;
        d.progress = Progress::default();
        d.offset = 0.;
        d.selected = None;
        d.hover = None;
        d.reveal = None;
        d.cancel_press();
        d.request.directory = NodeId::ROOT;
        d.request();
        ctx.changed(true);
    }
    pub(crate) fn poll_disk(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.visible && self.s.disk.as_mut().is_some_and(|d| d.poll()) {
            #[cfg(not(feature = "release"))]
            self.log_disk(ctx);
            self.sync_navigation_buttons(ctx);
            ctx.changed(true);
        }
    }
    #[cfg(not(feature = "release"))]
    fn log_disk(&self, ctx: &PaneContext<'_>) {
        let Some(d) = &self.s.disk else { return };
        let Some(v) = &d.view else { return };
        let top = v
            .rows
            .first()
            .map_or(String::new(), |r| r.name.to_string_lossy().into_owned());
        let tile = v
            .tiles
            .iter()
            .find(|t| t.parent.is_none() && t.item.as_ref().is_some_and(|r| r.is_dir))
            .map_or(String::new(), |t| {
                let r = t.rect;
                let [x, y, ..] = d.page.layout.map;
                format!("{},{}", x as f64 + r.x + r.width / 2., y as f64 + r.y + 8.)
            });
        super::record(
            ctx.diag,
            "disk_view",
            &[
                ("path", &v.path.to_string_lossy()),
                ("state", &format!("{:?}", d.progress.state)),
                ("size", &v.summary.size.to_string()),
                ("files", &v.summary.files.to_string()),
                ("total", &d.progress.summary.files.to_string()),
                ("rows", &v.rows.len().to_string()),
                ("tiles", &v.tiles.len().to_string()),
                ("top", &top),
                ("tile", &tile),
                (
                    "selected",
                    &d.selected_row()
                        .map_or(String::new(), |r| r.name.to_string_lossy().into_owned()),
                ),
                ("elapsed_ms", &d.progress.elapsed.as_millis().to_string()),
                ("tree_bytes", &d.progress.tree_bytes.to_string()),
            ],
        );
    }
    #[cfg(not(feature = "release"))]
    pub(crate) fn test_disk_hover(&mut self, ctx: &PaneContext<'_>, at: &str) {
        let at = at
            .split_once(',')
            .and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
        if let (Some(d), Some((x, y))) = (&mut self.s.disk, at) {
            d.move_to(x, y);
            let status = d.status(self.s.model.strings);
            super::record(ctx.diag, "disk_hover", &[("status", &status)]);
        }
    }
    pub(crate) fn disk_parent(&mut self, ctx: &mut PaneContext<'_>) {
        if let Some(d) = &mut self.s.disk {
            d.parent();
            ctx.changed(true);
        }
    }
    /// The page was left for a folder view: list its root like a new folder tab.
    pub(crate) fn open_disk_root(&mut self, ctx: &mut PaneContext<'_>, root: PathBuf) {
        self.s.navigation.request(
            root.clone(),
            super::navigation::NavigationKind::Refresh,
            None,
        );
        self.load_requested(ctx, root, false);
    }
    pub(crate) fn disk_release(&mut self, ctx: &mut PaneContext<'_>, x: f32, y: f32) {
        let Some(d) = &mut self.s.disk else { return };
        let hit = d.release(x, y);
        if let Some(hit) = hit {
            self.disk_activate(ctx, hit);
        }
        // Results that arrived while the button was down were left waiting.
        self.poll_disk(ctx);
        ctx.changed(true);
    }
    /// The item menu at a point (None = the selected row, from the keyboard).
    pub(crate) fn disk_menu(
        &mut self,
        ctx: &mut PaneContext<'_>,
        point: Option<[f32; 2]>,
        at: [i32; 2],
    ) -> Option<Popup> {
        let scale = ctx.g.dpi().max(96.) / 96.;
        let d = self.s.disk.as_mut()?;
        d.cancel_press();
        let (target, at) = match point {
            Some([x, y]) => (d.target_at(x, y), at),
            None => {
                d.ensure();
                let r = d.page.layout.row_rect(d.selected?, d.offset);
                (d.target(), [(r[0] * scale) as i32, (r[3] * scale) as i32])
            }
        };
        let cues = ctx.ui.input.keyboard_cues;
        ctx.ui.input.focus(&ctx.ui.tree, Some(ctx.ui.content), cues);
        ctx.changed(true);
        let (folder, row) = target?;
        let nodes = cm::disk_item_menu(self.s.model.strings, row.is_dir);
        Some(self.popup(
            nodes,
            at,
            Origin::Disk {
                folder,
                row: Box::new(row),
            },
            "disk",
            point.is_none(),
        ))
    }
    pub(crate) fn disk_activate(&mut self, ctx: &mut PaneContext<'_>, hit: Hit) {
        let Some(d) = &mut self.s.disk else {
            return;
        };
        match hit {
            Hit::Run if d.running() => {
                d.cancel();
            }
            Hit::Run => self.start_disk(ctx),
            Hit::Up => d.parent(),
            Hit::Crumb(id) => d.navigate(id, None),
            Hit::Measure(metric) => {
                if d.request.metric != metric {
                    d.request.metric = metric;
                    d.request();
                }
            }
            Hit::Row(i) => {
                d.select(i);
                self.disk_command(ctx, Cmd::Open, false);
            }
            Hit::Tile(i) => {
                let Some(tile) = d.view.as_ref().and_then(|v| v.tiles.get(i)) else {
                    return;
                };
                let Some(row) = &tile.item else { return };
                if row.is_dir && !row.is_link && !row.cloud_only && !row.inaccessible {
                    d.navigate(row.id, None);
                } else if let Some(parent) = tile.parent {
                    d.navigate(parent, Some(row.id));
                } else if let Some(i) = d.rows().iter().position(|r| r.id == row.id) {
                    d.select(i);
                }
            }
            Hit::Scroll => {}
        }
        ctx.changed(true);
    }
    pub(crate) fn disk_command(&mut self, ctx: &mut PaneContext<'_>, cmd: Cmd, permanent: bool) {
        if let Some((folder, row)) = self.s.disk.as_ref().and_then(|d| d.target()) {
            self.disk_run(ctx, folder, row, cmd, permanent);
        }
    }
    /// Acts on a captured item: rows may have been re-sorted since the menu opened.
    pub(crate) fn disk_run(
        &mut self,
        ctx: &mut PaneContext<'_>,
        folder: PathBuf,
        row: Row,
        cmd: Cmd,
        permanent: bool,
    ) {
        let Some(d) = &mut self.s.disk else {
            return;
        };
        let path = folder.join(&row.name);
        match cmd {
            Cmd::Open if row.is_dir => {
                if !row.cloud_only && !row.inaccessible && !row.is_link {
                    d.navigate(row.id, None);
                }
            }
            // An archive opens like a folder: keep this page and its results.
            Cmd::Open if oriel_core::location::local_zip_root(&path, false).is_some() => {
                if let Some(root) = oriel_core::location::local_zip_root(&path, false) {
                    self.open_path_tab(root);
                }
            }
            Cmd::Open => self.open_file(ctx, row.name.to_string_lossy().into_owned(), path),
            Cmd::OpenContainingFolder => self.open_path_tab(folder),
            Cmd::Delete
                if path != d.root
                    && path.file_name().is_some()
                    && !oriel_fs::is_drive_root(&path) =>
            {
                let t = Target {
                    pane: self.s.id,
                    mode: self.s.views.mode,
                    column: None,
                    folder,
                    items: vec![Item {
                        id: 0,
                        path,
                        is_dir: row.is_dir,
                    }],
                    first_position: None,
                };
                self.confirm_delete_target(ctx, t, permanent);
            }
            Cmd::CopyPath | Cmd::Properties | Cmd::OpenInNewTab => {
                self.place_command(ctx, &path, cmd)
            }
            _ => {}
        }
        ctx.changed(true);
    }
    pub(crate) fn disk_shortcut(&mut self, ctx: &mut PaneContext<'_>, command: &Command) -> bool {
        if self.s.disk.is_none() {
            return false;
        }
        let cmd = match command {
            Command::Delete | Command::DeletePermanent => Cmd::Delete,
            Command::Properties => Cmd::Properties,
            Command::CopyPath => Cmd::CopyPath,
            Command::OpenSelectedTabs => Cmd::OpenInNewTab,
            _ => return false,
        };
        self.disk_command(ctx, cmd, *command == Command::DeletePermanent);
        true
    }
    pub(crate) fn disk_key(&mut self, ctx: &mut PaneContext<'_>, key: KeyChord) -> bool {
        let Some(d) = &mut self.s.disk else {
            return false;
        };
        if key.ctrl {
            return false;
        }
        ctx.ui.input.keyboard_cues = true;
        match key.vk {
            8 | 0x25 | 0x26 if key.alt || key.vk == 8 => d.parent(),
            13 if key.alt => self.disk_command(ctx, Cmd::Properties, false),
            13 if d.scan.is_none() => self.start_disk(ctx),
            13 => self.disk_command(ctx, Cmd::Open, false),
            0x74 => self.start_disk(ctx),
            // Left / Right switch between size and size on disk; Space has no preview here.
            0x25 | 0x27 if !key.alt => {
                let metric = if key.vk == 0x25 {
                    oriel_fs::disk_usage::Metric::Size
                } else {
                    oriel_fs::disk_usage::Metric::Allocated
                };
                self.disk_activate(ctx, Hit::Measure(metric));
            }
            0x20 if !key.alt => {}
            27 if d.running() => d.cancel(),
            0x2e => self.disk_command(ctx, Cmd::Delete, key.shift),
            vk => {
                let m = match vk {
                    0x26 => Move::Up,
                    0x28 => Move::Down,
                    0x24 => Move::Home,
                    0x23 => Move::End,
                    0x21 => Move::PageUp,
                    0x22 => Move::PageDown,
                    _ => return false,
                };
                let l = d.page.layout;
                if let Some(i) = selection::linear_target(
                    d.rows().len(),
                    d.selected,
                    m,
                    (l.height() / l.row.max(1.)) as usize,
                ) {
                    d.select(i);
                }
            }
        }
        ctx.changed(true);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::test_root::ROOT;
    #[test]
    fn disk_local_menu_scope() {
        assert!(local(Path::new(r"D:\dir")));
        for p in [
            r"\\server",
            r"\\wsl$\Ubuntu",
            r"ftp://server",
            "archive://host/x",
        ] {
            assert!(!local(Path::new(p)));
        }
    }
    #[test]
    fn disk_selection_and_hit_survive_reordering() {
        let root = PathBuf::from(ROOT).join(r"fixtures\disk-usage-demo");
        let scan = DiskUsageScan::start(root.clone(), || {});
        let start = std::time::Instant::now();
        while scan.progress().state == ScanState::Scanning {
            assert!(start.elapsed().as_secs() < 30);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let view = scan.latest_view().unwrap();
        assert_eq!(
            (view.summary.size, view.summary.files, view.summary.folders),
            (63193333, 258, 78)
        );
        let mut d = DiskView::new(root);
        d.layout([0., 0., 1000., 500.], 26.);
        d.accept(view.clone());
        d.select(0);
        let selected = d.selected_row().unwrap().id;
        let mut v = DirView {
            request: view.request,
            path: view.path.clone(),
            parent: None,
            breadcrumbs: view.breadcrumbs.clone(),
            summary: view.summary,
            rows: view.rows.clone(),
            tiles: vec![],
        };
        v.rows.reverse();
        d.accept(Arc::new(v));
        assert_eq!(d.selected_row().unwrap().id, selected);
        assert_eq!(d.hit(12., 80.), Some(Hit::Row(0)));
        assert!(d.press(12., 80., false));
        assert_eq!(d.release(12., 120.), None);
    }
}
