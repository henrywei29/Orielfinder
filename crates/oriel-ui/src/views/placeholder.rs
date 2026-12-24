//! Stand-in for future special views: the
//! mode switch, persistence, model, selection and status bar all work; the content
//! area shows a neutral note. Keyboard movement and pointer selection do nothing.
use crate::pane::{model::FolderModel, selection::Move};
use crate::strings::Strings;
use crate::views::{scroll, Item, Metrics, PointerDown, View, ViewMode};
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};

pub struct Placeholder {
    strings: &'static Strings,
    mode: ViewMode,
    rect: [f32; 4],
    dpi: u32,
    text: Option<(ViewMode, [u32; 2], TextLayout)>,
    layouts_created: usize,
}
impl Placeholder {
    pub fn new(strings: &'static Strings, mode: ViewMode) -> Self {
        Self {
            strings,
            mode,
            rect: [0.0; 4],
            dpi: 96,
            text: None,
            layouts_created: 0,
        }
    }
    pub fn set_mode(&mut self, mode: ViewMode) {
        self.mode = mode;
    }
    pub(crate) fn set_strings(&mut self, strings: &'static Strings) {
        self.strings = strings;
        self.text = None;
    }
    fn scale(&self) -> f32 {
        self.dpi.max(96) as f32 / 96.0
    }
}
impl View for Placeholder {
    fn layout(&mut self, _model: &FolderModel, rect: [f32; 4], dpi: u32, _metrics: Metrics) {
        self.rect = rect;
        self.dpi = dpi;
    }
    fn refresh(&mut self, _model: &FolderModel) {}
    fn body(&self) -> [f32; 4] {
        self.rect
    }
    fn visible_range(&self, _model: &FolderModel) -> std::ops::Range<usize> {
        0..0
    }
    fn wheel(&mut self, _: &FolderModel, _: i16, _: bool, _: u32, _: f64) {}
    fn animating(&self) -> bool {
        false
    }
    fn tick(&mut self, _now: f64) -> bool {
        false
    }
    fn bench_scroll(&mut self, _model: &FolderModel, _step_dip: f32) {}
    fn scroll(&self) -> f32 {
        0.0
    }
    fn set_scroll(&mut self, _model: &FolderModel, _dip: f32) {}
    fn ensure_focus_visible(&mut self, _model: &FolderModel) {}
    fn key_move(&mut self, _: &mut FolderModel, _: Move, _: bool, _: bool) -> bool {
        false
    }
    /// Nothing is visibly focused here, so Enter opens nothing.
    fn focused_item(&self, _model: &FolderModel) -> Option<Item> {
        None
    }
    fn select_all(&mut self, _model: &mut FolderModel) {}
    fn in_body(&self, x: f32, y: f32) -> bool {
        scroll::contains(self.rect, x, y)
    }
    fn item_at(&self, _model: &FolderModel, _x: f32, _y: f32) -> Option<Item> {
        None
    }
    fn select_pointer(
        &mut self,
        _model: &mut FolderModel,
        _x: f32,
        _y: f32,
        _ctrl: bool,
        _shift: bool,
    ) -> Option<Item> {
        None
    }
    fn pointer_move(&mut self, model: &mut FolderModel, x: f32, y: f32) -> bool {
        let scale = self.scale();
        let hover = model.panel.hit_retry(x / scale, y / scale);
        std::mem::replace(&mut model.panel.hovered, hover) != hover
    }
    fn pointer_down(&mut self, model: &mut FolderModel, x: f32, y: f32) -> PointerDown {
        let scale = self.scale();
        model.panel.pressed = model.panel.hit_retry(x / scale, y / scale);
        PointerDown {
            capture: model.panel.pressed,
            sort: None,
        }
    }
    fn release(&mut self) {}
    fn clear_hover(&mut self) -> bool {
        false
    }
    fn prepare(
        &mut self,
        _model: &FolderModel,
        engine: &TextEngine,
        _date: &dyn Fn(u64) -> String,
        _separator: &str,
    ) -> windows::core::Result<()> {
        self.layouts_created = 0;
        let width = ((self.rect[2] - self.rect[0]) / self.scale() - 48.0).max(1.0);
        let key = [width.to_bits(), self.dpi];
        if self.text.as_ref().map(|t| (t.0, t.1)) != Some((self.mode, key)) {
            let text: Vec<u16> = self.strings.view_coming(self.mode).encode_utf16().collect();
            let layout = engine.layout(&text, width, 60.0, TextStyle::Message, false)?;
            self.text = Some((self.mode, key, layout));
            self.layouts_created += 1;
        }
        Ok(())
    }
    fn layouts_created(&self) -> usize {
        self.layouts_created
    }
    fn draw(&self, model: &FolderModel, frame: &Frame<'_>, focus: bool, _active: bool) {
        let scale = self.scale();
        let r = self.rect.map(|v| v / scale);
        frame.fill(r, crate::theme::palette().content.rgb);
        frame.clip(r);
        if model.panel.page(model.indices.len()) != crate::pane::state::Page::Rows {
            model.panel.draw(frame, focus);
        } else if let Some((_, _, layout)) = &self.text {
            let cy = (r[1] + r[3]) * 0.5;
            frame.text_layout(
                layout,
                [r[0] + 24.0, cy - 30.0, r[2] - 24.0, cy + 30.0],
                crate::theme::palette().text_secondary.rgb,
                1.0,
            );
        }
        frame.unclip();
        if focus {
            frame.rounded_outline(
                [r[0] + 2.0, r[1] + 2.0, r[2] - 2.0, r[3] - 2.0],
                crate::theme::metrics::ROW_RADIUS,
                1.,
                crate::theme::palette().accent.rgb,
            );
        }
    }
}
