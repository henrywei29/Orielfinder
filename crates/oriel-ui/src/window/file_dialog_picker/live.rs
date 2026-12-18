use super::*;

pub(super) fn title<'a>(req: &'a PickerRequest, labels: &PickerText) -> &'a str {
    req.title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(match req.mode {
            PickerMode::Save => labels.title_save,
            PickerMode::PickFolders => labels.title_pick_folder,
            _ => labels.title_open,
        })
}

pub(super) struct Preferences {
    pub metrics: Metrics,
    pub hidden: bool,
    pub show_extensions: bool,
    pub animate: bool,
    pub sidebar: folders::Options,
}
impl Preferences {
    pub fn read(s: &Settings) -> Self {
        Self {
            metrics: Metrics::from_settings(s),
            hidden: s.get_bool("showHiddenFiles").unwrap_or(false),
            show_extensions: s.get_bool("showFileExtensions").unwrap_or(true),
            animate: appearance::animations_enabled(s),
            sidebar: folders::Options::read(s),
        }
    }
    pub fn reload(&mut self, s: &Settings) -> bool {
        let old = self.hidden;
        *self = Self::read(s);
        old != self.hidden
    }
}

impl Picker {
    pub(super) fn sync(&mut self, cold: bool, system: bool) -> Result<()> {
        if system {
            self.lines = platform::wheel_lines();
        }
        let s = &self.settings;
        language::initialize(s);
        language::apply_native();
        self.labels = PickerText::current();
        // Warm palette changes already pass through the main window's generation
        // and accent coalescing. A standalone STA owns its palette outright.
        if cold {
            let theme = s.get_string("Theme");
            appearance::refresh(
                theme.as_deref(),
                Some((
                    s.get_bool("UseCustomAccent").unwrap_or(false),
                    s.get_string("CustomAccentColor").unwrap_or_default(),
                )),
                system,
            );
        } else if system {
            appearance::refresh(None, None, true);
        }
        if let Some(snapshot) = appearance::current() {
            crate::theme::apply(snapshot.palette, snapshot.generation);
            appearance::apply_window_dwm(self.hwnd, &snapshot.palette);
        }
        let assets = appearance_assets::prepare_tool(s, &mut self.engine, self.fonts)?;
        self.fonts = assets.font_generation;
        let product = assets.product;
        if self.product != Some(product) {
            self.product = Some(product);
            self.preview = None;
            let _ = self.jobs.spawn(move || {
                Update::Product(
                    product,
                    settings_window::appearance_page::product_preview(product),
                )
            });
        }
        let family = settings_window::edit_faces::resolve(
            self.hwnd,
            s.string_value("FontFamily").unwrap_or("Segoe UI Variable"),
            language::strings().lang().code(),
        );
        for host in [&mut self.name, &mut self.address] {
            host.configure_font(self.dpi, appearance_assets::chrome_font(14.), &family)?;
        }
        let req = &self.model.req;
        let _ = self.name.set_accessible_name(
            req.file_name_label
                .as_deref()
                .unwrap_or(self.labels.file_name),
        );
        let _ = self.address.set_accessible_name(self.labels.current_folder);
        // SAFETY: a live, owned HWND copies the terminated title synchronously.
        let _ = unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(title(req, &self.labels))) };
        appearance::refresh_edits(self.hwnd);
        let sidebar = self.prefs.sidebar.clone();
        let reload = self.prefs.reload(s);
        if self.prefs.sidebar != sidebar {
            SIDEBAR.set(true);
        }
        self.cache = Default::default();
        self.resize()?;
        if !self.prefs.animate {
            self.stop();
            self.list_axis.jump(
                self.list_axis.target,
                self.model.rows.len() as f32 * self.geo.row - self.page(false),
            );
            self.side_axis.jump(
                self.side_axis.target,
                self.side.len() as f32 * self.geo.row - self.page(true),
            );
        }
        if reload {
            let (folder, back) = self
                .pending
                .clone()
                .unwrap_or_else(|| (self.model.folder.clone(), false));
            self.load(folder, back);
        }
        self.dirty = true;
        Ok(())
    }
    pub(super) fn load_custom_icons(&mut self) {
        if !self.prefs.sidebar.custom {
            return;
        }
        let paths: Vec<_> = self
            .side
            .iter()
            .filter_map(|r| match r {
                folders::SideRow::Link(folders::Group::Favorite, item) => Some(item.path.clone()),
                _ => None,
            })
            .collect();
        if paths.is_empty() {
            return;
        }
        if self.shell.is_none() {
            self.shell = oriel_shell::quick_access::Worker::start().ok();
        }
        if let Some(shell) = &self.shell {
            self.jobs.load_icons(shell, paths);
        }
    }
    pub(super) fn reload_sidebar(&mut self, paths: &AppPaths) {
        self.jobs.sidebar = self.jobs.sidebar.wrapping_add(1);
        let id = self.jobs.sidebar;
        self.custom.clear();
        if !self.prefs.sidebar.custom {
            self.shell = None;
        }
        self.tags = None;
        if self.prefs.sidebar.tags {
            let path = paths.folder_tags();
            let _ = self.jobs.spawn(move || {
                Update::Tags(
                    id,
                    tags::store()
                        .unwrap_or_else(|| Arc::new(oriel_core::tags::FolderTagStore::load(path))),
                )
            });
        }
        let paths = paths.clone();
        let prefs = self.prefs.sidebar.clone();
        let s = self.settings.clone();
        let _ = self
            .jobs
            .spawn(move || Update::Sidebar(id, folders::sidebar(&prefs, &s, &paths)));
    }
}
