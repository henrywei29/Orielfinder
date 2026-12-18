//! File-backed inventory, virtual list and worker text loading. No web actions.
use super::*;
use oriel_core::third_party::Manifest;
use oriel_render::Frame;
use std::{ops::Range, path::PathBuf};
mod text_view;
pub(super) use text_view::sync;

pub(in crate::window) enum Update {
    Loaded {
        result: std::io::Result<(PathBuf, Manifest)>,
        ms: f64,
    },
    Text {
        request: u64,
        result: std::io::Result<(Arc<[u16]>, usize)>,
        ms: f64,
    },
}
struct Row {
    entry: Option<usize>,
    label: String,
}
#[derive(Default)]
pub(super) struct View {
    pub(super) requested: bool,
    manifest: Option<Arc<Manifest>>,
    root: PathBuf,
    rows: Vec<Row>,
    selected: Option<usize>,
    frame: [f32; 4],
    row_height: f32,
    cached: Vec<(usize, TextLayout)>,
    cache_key: Option<(usize, usize, u32, u32, u64)>,
    status: Option<TextLayout>,
    failed: bool,
    request: u64,
    text_len: usize,
    text_ready: bool,
    text: Arc<[u16]>,
    text_revision: u64,
    pub(super) native: Option<text_view::Editor>,
    pub(super) native_sync: bool,
    focus_text: bool,
}
/// Only these rows are shaped/painted. Overscan is one row; cost is independent
/// of inventory length, including a synthetic 300-row list.
fn visible_range(count: usize, offset: f32, viewport: f32, height: f32) -> Range<usize> {
    let start = ((offset.max(0.) / height.max(1.)).floor() as usize).min(count);
    start..(start + (viewport.max(0.) / height.max(1.)).ceil() as usize + 1).min(count)
}
impl View {
    fn list_rect(&self) -> [f32; 4] {
        [
            self.frame[0],
            self.frame[1],
            self.frame[0] + ((self.frame[2] - self.frame[0]) * 0.36).clamp(190., 300.),
            self.frame[3],
        ]
    }
    fn text_rect(&self) -> [f32; 4] {
        let r = self.list_rect();
        [r[2] + 12., r[1], self.frame[2], r[3]]
    }
    fn layout_scroll(&self, scroll: &mut Scroll) {
        scroll.layout(
            self.rows.len() as f32 * self.row_height,
            self.frame[3] - self.frame[1],
        );
    }
    fn rebuild(&mut self) {
        self.rows.clear();
        if let Some(manifest) = &self.manifest {
            for (category, key) in [
                ("crate", TextKey::Settings_LicensesCrates),
                ("native", TextKey::Settings_LicensesNative),
                ("font", TextKey::Settings_LicensesFonts),
                ("icon pack", TextKey::Settings_LicensesIcons),
                ("data", TextKey::Settings_LicensesData),
            ] {
                let label = if category == "crate" {
                    oriel_core::catalogue::format_pattern(
                        language::strings().t(key),
                        &[&manifest.crates()],
                    )
                } else {
                    language::strings().t(key).into()
                };
                self.rows.push(Row { entry: None, label });
                for (index, entry) in manifest
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.category == category)
                {
                    self.rows.push(Row {
                        entry: Some(index),
                        label: format!("{}  {}", entry.component, entry.version),
                    });
                }
            }
        }
        self.invalidate();
    }
    pub(super) fn invalidate(&mut self) {
        self.cached.clear();
        self.cache_key = None;
        self.status = None;
        self.native_sync = true;
    }
    pub(super) fn relocalize(&mut self) {
        self.rebuild();
    }
    fn hit(&self, point: [f32; 2], offset: f32) -> Option<usize> {
        let r = self.list_rect();
        if point[0] < r[0] || point[0] >= r[2] || point[1] < r[1] || point[1] >= r[3] {
            return None;
        }
        let row = ((point[1] - r[1] + offset) / self.row_height.max(1.)).floor() as usize;
        self.rows.get(row)?.entry
    }
    pub(super) fn draw(
        &self,
        frame: &Frame<'_>,
        p: crate::theme::Palette,
        focus: bool,
        scroll: &Scroll,
    ) {
        let r = self.list_rect();
        frame.rounded_fill(r, 8., p.card);
        frame.rounded_outline(r, 8., 1., p.border_subtle);
        frame.clip(r);
        for (index, text) in &self.cached {
            let y = r[1] + *index as f32 * self.row_height - scroll.offset;
            let row = &self.rows[*index];
            let rect = [r[0] + 4., y + 2., r[2] - 4., y + self.row_height - 2.];
            if row.entry.is_some() && row.entry == self.selected {
                frame.rounded_fill(rect, 6., p.toolbar_pressed);
                if focus {
                    frame.rounded_outline(rect, 6., p.focus_stroke_width, p.focus_visual);
                }
            }
            frame.text_layout(
                text,
                controls::nav_text_rect(
                    [r[0] + 12., y, r[2] - 12., y + self.row_height],
                    text.bounds(),
                ),
                if row.entry.is_none() {
                    p.accent.rgb
                } else {
                    p.text_primary.rgb
                },
                1.,
            );
        }
        if let Some(status) = &self.status {
            frame.text_layout(
                status,
                [r[0] + 12., r[1] + 12., r[2] - 12., r[3]],
                p.text_secondary.rgb,
                1.,
            );
        }
        frame.unclip();
        if scroll.max > 0. {
            let h = r[3] - r[1];
            let thumb = (h * h / (self.rows.len() as f32 * self.row_height)).max(20.);
            let y = r[1] + scroll.offset / scroll.max * (h - thumb);
            frame.rounded_fill([r[2] - 5., y, r[2] - 2., y + thumb], 2., p.scrollbar_thumb);
        }
    }
}
impl State {
    pub(super) fn opensource_uia(&self, epoch: u32) -> Vec<uia::chrome::ElementInfo> {
        use uia::chrome::{ElementInfo, Surface};
        use windows::Win32::UI::Accessibility::*;
        let v = &self.opensource;
        let offset = self.page().scroll.offset;
        let pane = crate::workspace::PaneId(epoch);
        let mut list = ElementInfo::new(
            Surface::Settings,
            131072,
            0,
            UIA_ListControlTypeId,
            language::strings().t(Page::OpenSource.title()),
            v.list_rect(),
        )
        .parent(Surface::Settings, 3, 0)
        .scoped(pane, 0);
        list.selection = true;
        list.selection_required = true;
        let mut out = vec![list];
        for i in visible_range(v.rows.len(), offset, v.frame[3] - v.frame[1], v.row_height) {
            let row = &v.rows[i];
            let y = v.frame[1] + i as f32 * v.row_height - offset;
            let mut e = ElementInfo::new(
                Surface::Settings,
                131072,
                i as u32 + 1,
                if row.entry.is_some() {
                    UIA_ListItemControlTypeId
                } else {
                    UIA_HeaderControlTypeId
                },
                row.label.clone(),
                [
                    v.list_rect()[0],
                    y.max(v.frame[1]),
                    v.list_rect()[2],
                    (y + v.row_height).min(v.frame[3]),
                ],
            )
            .parent(Surface::Settings, 131072, 0)
            .scoped(pane, 0);
            e.set_generation(uia::auxiliary::identity(&row.label));
            e.set_parent_generation(0);
            if let Some(entry) = row.entry {
                e.selected = Some(v.selected == Some(entry));
                e.focusable = true;
                e.invoke = true;
                e.focused = self.active && !v.focus_text && self.focus == Focus::Control(entry);
            }
            out.push(e);
        }
        // The read-only licence EDIT stays native; this Document supplies its context/name.
        let name = v
            .selected
            .and_then(|i| v.manifest.as_ref()?.entries.get(i))
            .map(|entry| entry.component.clone())
            .unwrap_or_else(|| language::strings().t(Page::OpenSource.title()).into());
        out.push(
            ElementInfo::new(
                Surface::Settings,
                131073,
                0,
                UIA_DocumentControlTypeId,
                name,
                v.text_rect(),
            )
            .parent(Surface::Settings, 3, 0)
            .scoped(pane, v.text_revision),
        );
        out
    }
    pub(super) fn opensource_uia_action(&mut self, sub: u32) -> windows::core::Result<()> {
        let row = sub
            .checked_sub(1)
            .and_then(|i| self.opensource.rows.get(i as usize))
            .and_then(|row| row.entry)
            .ok_or_else(|| {
                windows::core::Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG)
            })?;
        self.focus = Focus::Control(row);
        self.keyboard = true;
        self.opensource.focus_text = false;
        self.opensource_select(row);
        self.dirty = true;
        Ok(())
    }
    pub(super) fn opensource_tab(&mut self, reverse: bool) {
        self.focus = if reverse {
            Focus::Control(self.opensource.selected.unwrap_or(0))
        } else {
            Focus::Nav
        };
        self.keyboard = true;
        self.dirty = true;
    }
    pub(super) fn visit_opensource(&mut self) {
        if self.opensource.requested {
            return;
        }
        self.opensource.requested = true;
        let no = self.no;
        if let Err(e) = std::thread::Builder::new()
            .name("oriel-licenses-list".into())
            .spawn(move || {
                let start = Instant::now();
                let result = (|| {
                    let installed = std::env::current_exe()?
                        .parent()
                        .unwrap_or(std::path::Path::new("."))
                        .join("Licenses");
                    let root = if installed.join("third-party.json").is_file() {
                        installed
                    } else {
                        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/licenses")
                    };
                    Manifest::load(&root).map(|manifest| (root, manifest))
                })();
                hub::settings_message(Message::OpenSource {
                    no,
                    update: Update::Loaded {
                        result,
                        ms: start.elapsed().as_secs_f64() * 1000.,
                    },
                });
            })
        {
            self.opensource.failed = true;
            error(&self.diag, &format!("licence list: {e}"));
        }
    }
    pub(super) fn opensource_result(&mut self, update: Update) {
        match update {
            Update::Loaded { result, ms } => {
                match result {
                    Ok((root, manifest)) => {
                        record(
                            &self.diag,
                            "opensource_loaded",
                            &[
                                ("ms", &format!("{ms:.3}")),
                                ("count", &manifest.entries.len().to_string()),
                            ],
                        );
                        self.opensource.root = root;
                        self.opensource.manifest = Some(Arc::new(manifest));
                        self.opensource.rebuild();
                        self.opensource_select(0);
                    }
                    Err(e) => {
                        self.opensource.failed = true;
                        error(&self.diag, &format!("licence list: {e}"));
                    }
                }
                self.opensource.invalidate();
            }
            Update::Text {
                request,
                result,
                ms,
            } if request == self.opensource.request => {
                let (text, len) = match result {
                    Ok(text) => text,
                    Err(e) => {
                        error(&self.diag, &format!("licence text: {e}"));
                        let text = language::strings().t(TextKey::Settings_LicenseTextFailed);
                        (
                            text.encode_utf16()
                                .chain(Some(0))
                                .collect::<Vec<_>>()
                                .into(),
                            text.len(),
                        )
                    }
                };
                self.opensource.text_len = len;
                self.opensource.text_ready = true;
                self.opensource.text = text;
                self.opensource.text_revision += 1;
                self.opensource.native_sync = true;
                record(
                    &self.diag,
                    "opensource_text",
                    &[("ms", &format!("{ms:.3}")), ("len", &len.to_string())],
                );
            }
            Update::Text { .. } => return,
        }
        self.opensource_layout();
        if self.navigation.page != Page::OpenSource {
            if let Err(e) = self.opensource_prepare() {
                error(&self.diag, &format!("licence prepare: {e}"));
            }
        }
        self.dirty = true;
    }
    pub(super) fn opensource_select(&mut self, index: usize) {
        let Some(manifest) = self
            .opensource
            .manifest
            .clone()
            .filter(|m| index < m.entries.len())
        else {
            return;
        };
        self.opensource.selected = Some(index);
        self.opensource.request += 1;
        self.opensource.text_len = 0;
        self.opensource.text_ready = false;
        self.opensource.text = language::strings()
            .t(TextKey::Settings_LicenseTextLoading)
            .encode_utf16()
            .chain(Some(0))
            .collect::<Vec<_>>()
            .into();
        self.opensource.text_revision += 1;
        self.opensource.native_sync = true;
        self.opensource_layout();
        if let Some(row) = self
            .opensource
            .rows
            .iter()
            .position(|r| r.entry == Some(index))
        {
            let top = row as f32 * self.opensource.row_height;
            if let Some(page) = &mut self.pages[Page::OpenSource as usize] {
                page.scroll.reveal(top, top + self.opensource.row_height);
                self.sync_scroll_timer();
            }
        }
        let no = self.no;
        let request = self.opensource.request;
        let root = self.opensource.root.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("oriel-license-text".into())
            .spawn(move || {
                let start = Instant::now();
                let result = manifest.text(&root, index).map(|text| {
                    (
                        text.encode_utf16()
                            .chain(Some(0))
                            .collect::<Vec<_>>()
                            .into(),
                        text.len(),
                    )
                });
                hub::settings_message(Message::OpenSource {
                    no,
                    update: Update::Text {
                        request,
                        result,
                        ms: start.elapsed().as_secs_f64() * 1000.,
                    },
                });
            })
        {
            error(&self.diag, &format!("licence text: {e}"));
        }
        self.dirty = true;
    }
    pub(super) fn opensource_layout(&mut self) {
        self.opensource.frame = [
            self.nav_width() + 20.,
            CAPTION_HEIGHT.get() + 80.,
            self.width - 24.,
            self.height - 16.,
        ];
        self.opensource.row_height = 36. + self.level * 2.;
        // Prefetch can finish before the first visit creates the page.
        if let Some(page) = &mut self.pages[Page::OpenSource as usize] {
            self.opensource.layout_scroll(&mut page.scroll);
        }
        self.opensource.native_sync = true;
    }
    pub(super) fn opensource_prepare(&mut self) -> Result<()> {
        let view = &mut self.opensource;
        let r = view.list_rect();
        let offset = self.pages[Page::OpenSource as usize]
            .as_ref()
            .map_or(0., |page| page.scroll.offset);
        let range = visible_range(view.rows.len(), offset, r[3] - r[1], view.row_height);
        let key = (
            range.start,
            range.end,
            (r[2] - r[0]).to_bits(),
            self.level.to_bits(),
            self.font_generation,
        );
        if view.cache_key == Some(key) {
            return Ok(());
        }
        view.cached.clear();
        let shape = |text: &str| {
            self.engine.layout_sized(
                &text.encode_utf16().collect::<Vec<_>>(),
                (r[2] - r[0] - 24.).max(1.),
                view.row_height,
                TextStyle::Name,
                false,
                Some(13. + self.level),
            )
        };
        for index in range {
            view.cached.push((index, shape(&view.rows[index].label)?));
        }
        view.status = if view.manifest.is_none() {
            Some(shape(language::strings().t(if view.failed {
                TextKey::Settings_LicensesFailed
            } else {
                TextKey::Settings_LicensesLoading
            }))?)
        } else {
            None
        };
        view.cache_key = Some(key);
        Ok(())
    }
    pub(super) fn opensource_hit(&self, point: [f32; 2]) -> Option<Target> {
        self.opensource
            .hit(point, self.page().scroll.offset)
            .map(Target::License)
    }
    pub(super) fn opensource_key(&mut self, key: Key) -> bool {
        if self.navigation.page != Page::OpenSource {
            return false;
        }
        if self.focus == Focus::Nav && !matches!(key, Key::Tab(_)) {
            return false;
        }
        self.keyboard = true;
        self.dirty = true;
        if let Key::Tab(reverse) = key {
            if (self.focus == Focus::Nav && reverse) || (self.focus != Focus::Nav && !reverse) {
                self.opensource.focus_text = true;
                self.opensource.native_sync = true;
            } else {
                self.focus = if self.focus == Focus::Nav {
                    Focus::Control(self.opensource.selected.unwrap_or(0))
                } else {
                    Focus::Nav
                };
            }
            return true;
        }
        let count = self
            .opensource
            .manifest
            .as_ref()
            .map_or(0, |m| m.entries.len());
        if count == 0 {
            return true;
        }
        let old = self.opensource.selected.unwrap_or(0);
        let next = match key {
            Key::Up => old.saturating_sub(1),
            Key::Down => (old + 1).min(count - 1),
            Key::Home => 0,
            Key::End => count - 1,
            Key::PageUp => old.saturating_sub(10),
            Key::PageDown => (old + 10).min(count - 1),
            Key::Esc => {
                self.focus = Focus::Nav;
                return true;
            }
            _ => return true,
        };
        self.focus = Focus::Control(next);
        self.opensource_select(next);
        true
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn opensource_hook(&mut self, op: &str) -> bool {
        let Some(id) = op.strip_prefix("click:opensource.entry:") else {
            return false;
        };
        if self.navigation.page != Page::OpenSource {
            self.visit(Page::OpenSource);
        }
        let index = id.parse::<usize>().ok().or_else(|| {
            self.opensource
                .manifest
                .as_ref()?
                .entries
                .iter()
                .position(|e| e.component.eq_ignore_ascii_case(id))
        });
        if let Some(index) = index {
            self.focus = Focus::Control(index);
            self.opensource_select(index);
        }
        true
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn opensource_state(&self) -> Value {
        oriel_core::json::json!({"loaded":self.opensource.manifest.is_some(),"count":self.opensource.manifest.as_ref().map_or(0,|m|m.entries.len()),"crates":self.opensource.manifest.as_ref().map_or(0,|m|m.crates()),"selected":self.opensource.selected.and_then(|i|self.opensource.manifest.as_ref()?.entries.get(i)).map(|e|e.component.as_str()),"text_len":self.opensource.text_len})
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn opensource_accessibility(&self) -> Vec<String> {
        self.opensource
            .rows
            .iter()
            .map(|row| match row.entry {
                Some(i) => format!(
                    "opensource.entry:{i}|Button|{}|{}|true",
                    row.label,
                    self.opensource.selected == Some(i)
                ),
                None => format!("opensource.group|Group|{}||true", row.label),
            })
            .collect()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn synthetic_three_hundred_rows_are_virtualized_at_start_middle_and_end() {
        let v = View {
            rows: (0..300)
                .map(|i| Row {
                    entry: Some(i),
                    label: format!("component {i}"),
                })
                .collect(),
            row_height: 36.,
            frame: [0., 0., 800., 360.],
            ..Default::default()
        };
        let mut scroll = Scroll::default();
        v.layout_scroll(&mut scroll);
        assert!(!scroll.wheel_at(120, true, 0.));
        assert!(scroll.wheel_at(-120, true, 0.));
        assert_eq!((scroll.offset, scroll.target), (0., 96.));
        assert!(scroll.tick_at(90.));
        assert!(scroll.offset > 0. && scroll.offset < 96.);
        assert_eq!(v.hit([20., 1.], scroll.offset), Some(2));
        assert!(scroll.tick_at(180.));
        assert_eq!(scroll.offset, 96.);
        scroll.jump(scroll.max);
        assert!(!scroll.wheel_at(-120, true, 200.));
        for (offset, first, last) in [(0., 0, 11), (3600., 100, 111), (10440., 290, 300)] {
            scroll.jump(offset);
            let visible = visible_range(v.rows.len(), scroll.offset, 360., v.row_height);
            assert_eq!(visible, first..last);
            assert!(visible.len() <= 11);
            assert_eq!(v.hit([20., 1.], scroll.offset), Some(first));
        }
        assert_eq!(visible_range(300, 20000., 360., 36.), 300..300);
    }
}
