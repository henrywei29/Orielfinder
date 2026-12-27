use super::*;
use model::Action;

fn down(vk: VIRTUAL_KEY) -> bool {
    // SAFETY: read modifier state for this input queue.
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}
pub(super) fn filter_name(f: &oriel_core::file_dialog::FileTypeFilter) -> String {
    let suffix = format!("({})", f.spec);
    if f.label.trim_end().ends_with(&suffix) {
        f.label.clone()
    } else {
        format!("{} {suffix}", f.label)
    }
}
impl Picker {
    pub(super) fn point(&self, lp: LPARAM) -> [f32; 2] {
        [lp.0 as i16, (lp.0 >> 16) as i16].map(|v| v as f32 * 96. / self.dpi as f32)
    }
    fn notice(&mut self, text: impl Into<String>) {
        self.notice = Some(text.into());
        self.dirty = true;
        // SAFETY: one-shot status notice on this window only.
        unsafe {
            SetTimer(self.hwnd, NOTICE, 2600, None);
        }
    }
    pub(super) fn failure(&mut self) {
        self.response = Some(self.model.fallback(edit::text(self.name.hwnd)));
    }
    pub(super) fn set_name(&mut self, text: &str) {
        self.jobs.changed();
        // SAFETY: synchronous update of our native child, HSTRING is terminated.
        let _ = unsafe { SetWindowTextW(self.name.hwnd, &HSTRING::from(text)) };
        // An explicit selection/filter write must preserve that selection.
        EDITED.set(false);
    }
    pub(super) fn load(&mut self, folder: PathBuf, back: bool) {
        self.notice = None;
        self.found_name = None;
        self.pending = Some((folder.clone(), back));
        self.dirty = true;
        if self.jobs.load(folder, back, self.prefs.hidden).is_err() {
            self.failure()
        }
    }
    fn parent(&mut self) {
        if let Some(folder) = oriel_fs::parent(&self.model.folder) {
            self.load(folder, false)
        }
    }
    pub(super) fn discover(&mut self, jump: bool) {
        self.jobs.discovery = self.jobs.discovery.wrapping_add(1);
        let id = self.jobs.discovery;
        let jump_from = jump.then_some(self.jobs.generation);
        if self
            .jobs
            .spawn(move || Update::Folders(id, folders::collect_open_oriel_folders(), jump_from))
            .is_err()
        {
            self.notice(self.labels.no_active_window)
        }
    }
    pub(super) fn receive(&mut self) {
        while let Ok(update) = self.jobs.rx.try_recv() {
            self.dirty = true;
            match update {
                Update::Sidebar(id, side) if id == self.jobs.sidebar => {
                    self.side = side;
                    self.side_axis
                        .clamp(self.side.len() as f32 * self.geo.row - self.page(true));
                    self.load_custom_icons();
                }
                Update::Icons(id, icons) if id == self.jobs.sidebar => self.custom = icons,
                Update::Tags(id, store) if id == self.jobs.sidebar => self.tags = Some(store),
                Update::Settings(s, sidebar) => {
                    self.settings = *s;
                    SYNC.set(true);
                    if sidebar {
                        SIDEBAR.set(true);
                    }
                }
                Update::Product(id, image) if Some(id) == self.product => self.preview = image,
                Update::Folders(id, paths, jump_from) if id == self.jobs.discovery => {
                    if (paths.len() > 1) != (self.folders.len() > 1) {
                        RESIZE.set(true)
                    }
                    self.folders = paths;
                    // A slow UNC check must not supersede intervening navigation.
                    if jump_from == Some(self.jobs.generation) {
                        if let Some(path) = self.folders.first() {
                            self.load(path.clone(), false)
                        } else {
                            self.notice(self.labels.no_active_window)
                        }
                    }
                }
                Update::Listing(id, folder, entries, back) if id == self.jobs.generation => {
                    self.pending = None;
                    let found_name = self.found_name.take();
                    if let Some(entries) = entries {
                        if back {
                            self.history.pop();
                        } else if folder != self.model.folder {
                            self.history.push(self.model.folder.clone())
                        }
                        if self.model.req.mode != PickerMode::Save && folder != self.model.folder {
                            self.set_name("")
                        }
                        if folder != self.model.folder {
                            self.jobs.changed();
                        }
                        self.model.folder = folder;
                        self.model.replace(entries);
                        self.list_axis = Default::default();
                        if let Some(name) = found_name {
                            self.choose_found(&name);
                        }
                    } else {
                        self.notice(
                            self.labels
                                .path_not_found
                                .replace("{0}", &folder.to_string_lossy()),
                        )
                    }
                }
                Update::Confirm(id, action) if id == self.jobs.revision => {
                    self.confirming = None;
                    match action {
                        Action::Navigate(path) => {
                            self.set_name("");
                            self.load(path, false)
                        }
                        Action::Error(label, path) => {
                            self.notice(label.replace("{0}", &path.to_string_lossy()))
                        }
                        Action::Accept(paths, ask) => {
                            if ask {
                                let Some(first) = paths.first() else { continue };
                                let body = self
                                    .labels
                                    .overwrite_body
                                    .replace("{0}", &first.to_string_lossy());
                                // SAFETY: modal warning owned by this picker. Strings live until dismissal.
                                let answer = unsafe {
                                    MessageBoxW(
                                        self.hwnd,
                                        &HSTRING::from(body),
                                        &HSTRING::from(self.labels.overwrite_title),
                                        MB_ICONWARNING | MB_YESNO | MB_DEFBUTTON2,
                                    )
                                };
                                if answer != IDYES || CLOSE.get() {
                                    continue;
                                }
                            }
                            self.response = Some(PickerResponse::Accepted {
                                paths,
                                file_type_index: self.model.req.file_type_index,
                            });
                        }
                    }
                }
                Update::Created(id, path, result) if id == self.jobs.generation => match result {
                    Ok(()) => self.load(path, false),
                    Err(e) => self.notice(e.to_string()),
                },
                Update::Found(item) => self.go_to_found(item),
                _ => {}
            }
            if self.response.is_some() {
                break;
            }
        }
    }
    pub(super) fn address(&mut self, mode: Address) {
        self.mode = mode;
        self.dirty = true;
        // SAFETY: the address EDIT is private to this STA, shown only for inline input.
        unsafe {
            if mode == Address::Crumbs {
                let _ = ShowWindow(self.address.hwnd, SW_HIDE);
                edit::focus(self.hwnd, false);
            } else {
                let text = if mode == Address::Path {
                    self.model.folder.to_string_lossy().into_owned()
                } else {
                    self.labels.new_folder.into()
                };
                let _ = SetWindowTextW(self.address.hwnd, &HSTRING::from(text));
                let _ = ShowWindow(self.address.hwnd, SW_SHOWNA);
                edit::focus(self.address.hwnd, true);
            }
        }
    }
    fn submit_address(&mut self) {
        let text = edit::text(self.address.hwnd);
        let name = text.trim();
        if self.mode == Address::NewFolder {
            if name.contains(['\\', '/', ':', '"'])
                || oriel_core::file_dialog::resolve_save_file_name(name, None, &[], 1).is_err()
            {
                self.notice(self.labels.invalid_file_name);
                return;
            }
            let path = self.model.folder.join(name);
            let id = self.jobs.generation;
            if self
                .jobs
                .spawn(move || {
                    let result = std::fs::create_dir(&path);
                    Update::Created(id, path, result)
                })
                .is_err()
            {
                self.failure()
            }
        } else if let Ok(path) = oriel_fs::resolve_path(name, &self.model.folder) {
            self.load(path, false)
        } else {
            self.notice(self.labels.path_not_found.replace("{0}", name));
            return;
        }
        self.address(Address::Crumbs);
    }
    fn confirm(&mut self, list: bool) {
        if list && self.model.req.mode != PickerMode::PickFolders {
            if let Some(path) = self.focused_dir() {
                self.load(path, false);
                return;
            }
        }
        let text = edit::text(self.name.hwnd);
        let Some(paths) = self.model.targets(&text) else {
            self.notice(self.labels.invalid_file_name);
            return;
        };
        let id = self.jobs.revision;
        if self.confirming == Some(id) {
            return;
        }
        self.confirming = Some(id);
        let req = self.model.req.clone();
        let folder = self.model.folder.clone();
        let labels = PickerText::current();
        if self
            .jobs
            .spawn(move || {
                Update::Confirm(id, model::validate(&req, &folder, &text, paths, &labels))
            })
            .is_err()
        {
            self.failure()
        }
    }
    fn focused_dir(&self) -> Option<PathBuf> {
        let row = self.model.focus?;
        if !self.model.entry(row)?.is_dir() {
            return None;
        }
        self.model.entry_path(row)
    }
    pub(super) fn select(&mut self, row: usize, ctrl: bool, shift: bool) {
        self.jobs.changed();
        if let Some(name) = self.model.select(row, ctrl, shift) {
            self.set_name(&name)
        }
        self.dirty = true;
    }
    /// Not further than needed.
    pub(super) fn scroll_to_row(&mut self, row: usize) {
        let (page, count) = (self.page(false), self.model.rows.len());
        let offset = scroll::keep_visible(self.list_axis.position, page, self.geo.row, row, count);
        self.list_axis
            .jump(offset, (count as f32 * self.geo.row - page).max(0.));
    }
    fn filter_menu(&mut self) {
        let req = &self.model.req;
        let index = req.file_type_index as usize - 1;
        if let Some(i) = native::menu(
            self.hwnd,
            self.geo.filter,
            self.dpi,
            req.file_types.iter().map(filter_name),
            Some(index),
            TPM_TOPALIGN,
        ) {
            let text = self
                .model
                .change_filter(i as u32 + 1, &edit::text(self.name.hwnd));
            self.set_name(&text);
            self.list_axis = Default::default();
            self.dirty = true;
        }
    }
    // Capture changes can be sent synchronously, including inside a modal loop.
    pub(super) fn sync_pointer(&mut self) {
        if CAPTURE_LOST.replace(false)
            && (self.dragging_splitter.is_some() || self.pressed.is_some())
        {
            self.dragging_splitter = None;
            self.pressed = None;
            self.hover = None;
            self.dirty = true;
        }
        if CLEAR_HOVER.replace(false) && self.hover.take().is_some() {
            self.dirty = true;
        }
    }
    fn resize_sidebar(&mut self, width: Option<f32>) -> Result<()> {
        self.side_width = width;
        self.relayout()?;
        // Keep the clamped value, so dragging back from a limit starts there.
        self.side_width = width.map(|_| self.geo.side[2]);
        Ok(())
    }
    pub(super) fn pointer(&mut self, msg: &MSG) -> Result<()> {
        let [x, y] = self.point(msg.lParam);
        let g = &self.geo;
        let on_splitter = scroll::contains(g.splitter, x, y);
        match msg.message {
            WM_MOUSEMOVE => {
                // SAFETY: Windows copies the tracking request for our live client HWND.
                unsafe {
                    let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        ..Default::default()
                    });
                }
                self.hover = Some([x, y]);
                self.dirty = true;
                if let Some(offset) = self.dragging_splitter {
                    self.resize_sidebar(Some(x - offset))?;
                }
            }
            WM_LBUTTONDBLCLK if on_splitter => self.resize_sidebar(None)?,
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                if on_splitter {
                    self.dragging_splitter = Some(x - g.side[2]);
                } else {
                    self.pressed = [
                        g.ok,
                        g.cancel,
                        g.back,
                        g.up,
                        g.jump,
                        g.arrow,
                        g.native,
                        g.new_folder,
                        g.filter,
                    ]
                    .into_iter()
                    .find(|&r| scroll::contains(r, x, y));
                }
                if on_splitter || self.pressed.is_some() {
                    self.hover = Some([x, y]);
                    self.dirty = true;
                    // SAFETY: capture mouse input for the matching release on this STA.
                    unsafe { SetCapture(self.hwnd) };
                    if on_splitter {
                        native::start_resize();
                    }
                } else {
                    self.click(msg);
                }
            }
            WM_LBUTTONUP if self.dragging_splitter.is_some() || self.pressed.is_some() => {
                let pressed = self.pressed.take();
                self.dragging_splitter = None;
                self.dirty = true;
                // SAFETY: only release capture owned by this picker, before any modal menu.
                unsafe {
                    if GetCapture() == self.hwnd {
                        let _ = ReleaseCapture();
                    }
                }
                if pressed.is_some_and(|r| scroll::contains(r, x, y)) {
                    self.click(msg);
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn click(&mut self, msg: &MSG) {
        let [x, y] = self.point(msg.lParam);
        let hit = |r| scroll::contains(r, x, y);
        if self.mode != Address::Crumbs {
            self.address(Address::Crumbs)
        }
        edit::focus(self.hwnd, false);
        let g = &self.geo;
        if hit(g.cancel) {
            self.response = Some(PickerResponse::Cancelled)
        } else if hit(g.native) {
            self.failure()
        } else if hit(g.ok) {
            self.confirm(true)
        } else if hit(g.back) {
            if let Some(path) = self.history.last() {
                self.load(path.clone(), true)
            }
        } else if hit(g.up) {
            self.parent()
        } else if hit(g.jump) {
            if let Some(path) = self.folders.first() {
                self.load(path.clone(), false)
            } else {
                self.discover(true)
            }
        } else if self.folders.len() > 1 && hit(g.arrow) {
            let labels = self.folders.iter().map(|path| {
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy();
                format!("{name}  —  {}", path.display())
            });
            if let Some(path) =
                native::menu(self.hwnd, g.jump, self.dpi, labels, None, TPM_BOTTOMALIGN)
                    .and_then(|i| self.folders.get(i))
            {
                self.load(path.clone(), false)
            }
        } else if hit(g.new_folder) {
            self.address(Address::NewFolder)
        } else if hit(g.address) {
            if let Some((_, path)) = self.cache.crumbs.iter().find(|(r, _)| hit(*r)) {
                self.load(path.clone(), false)
            } else {
                self.address(Address::Path)
            }
        } else if hit(g.side) {
            let row = ((y - g.side[1] + self.side_axis.position) / g.row) as usize;
            if let Some(folders::SideRow::Link(_, item)) = self.side.get(row) {
                self.load(item.path.clone(), false)
            }
        } else if let Some(&(col, _)) = g.columns.iter().find(|(_, r)| hit(*r)) {
            self.model.sort_by(col);
            self.list_axis = Default::default();
            self.dirty = true;
        } else if hit(g.list) {
            let row = ((y - g.list[1] + self.list_axis.position) / g.row) as usize;
            if row < self.model.rows.len() {
                self.select(row, down(VK_CONTROL), down(VK_SHIFT));
                if msg.message == WM_LBUTTONDBLCLK {
                    if let Some(path) = self.focused_dir() {
                        self.load(path, false)
                    } else {
                        self.confirm(true)
                    }
                }
            } else {
                self.model.clear_selection();
                if self.model.req.mode == PickerMode::PickFolders {
                    self.set_name("")
                }
                self.dirty = true;
            }
        } else if hit(g.filter) && self.model.filters() {
            self.filter_menu()
        } else if hit(g.name) {
            edit::focus(self.name.hwnd, false)
        }
    }
    pub(super) fn key(&mut self, msg: &MSG) -> bool {
        let vk = VIRTUAL_KEY(msg.wParam.0 as u16);
        let (ctrl, alt, shift) = (down(VK_CONTROL), down(VK_MENU), down(VK_SHIFT));
        let editor = msg.hwnd == self.name.hwnd || msg.hwnd == self.address.hwnd;
        if editor && edit::composing(msg.hwnd) {
            return false;
        }
        if (ctrl && vk == VK_L) || (alt && vk == VK_D) {
            self.address(Address::Path)
        } else if ctrl && shift && vk == VK_N {
            self.address(Address::NewFolder)
        } else if alt && vk == VK_N {
            self.address(Address::Crumbs);
            edit::focus(self.name.hwnd, true)
        } else if vk == VK_ESCAPE {
            if self.mode != Address::Crumbs {
                self.address(Address::Crumbs)
            } else {
                self.response = Some(PickerResponse::Cancelled)
            }
        } else if vk == VK_RETURN {
            if msg.hwnd == self.address.hwnd {
                self.submit_address()
            } else if !editor && self.focused_dir().is_some() {
                if let Some(p) = self.focused_dir() {
                    self.load(p, false)
                }
            } else {
                self.confirm(!editor)
            }
        } else if vk == VK_TAB {
            self.address(Address::Crumbs);
            if !editor {
                edit::focus(self.name.hwnd, true)
            }
        } else if editor {
            if ctrl && vk == VK_A {
                edit::select(msg.hwnd, 0, -1);
                return true;
            }
            return false;
        } else if vk == VK_BACK {
            self.parent()
        } else if matches!(vk, VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT | VK_HOME | VK_END) {
            let count = self.model.rows.len();
            if count == 0 {
                return true;
            }
            let page = self.page(false);
            let rows = (page / self.geo.row).floor().max(1.) as usize;
            let row = self.model.focus.unwrap_or(0);
            let next = match vk {
                VK_HOME => 0,
                VK_END => count - 1,
                VK_UP => row.saturating_sub(1),
                VK_DOWN => self.model.focus.map_or(0, |r| r + 1),
                VK_PRIOR => row.saturating_sub(rows),
                _ => row.saturating_add(rows),
            }
            .min(count - 1);
            self.select(next, false, shift);
            self.scroll_to_row(next);
        } else {
            return false;
        }
        true
    }
}
