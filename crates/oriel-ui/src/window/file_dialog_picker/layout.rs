use super::*;
use oriel_fs::SortColumn;

pub(super) type BoxDip = [f32; 4];
pub(super) const DEFAULT: (f32, f32) = (720., 460.);
pub(super) const MINIMUM: (f32, f32) = (560., 360.);
const TITLE: f32 = 30.;

pub(super) fn default_side_width(m: Metrics) -> f32 {
    168. + 4. * m.level() as f32
}

pub(in crate::window) fn frame_geometry(width: i32, height: i32, dpi: u32) -> CaptionGeometry {
    let mut g = caption_geometry(width, height, dpi, 0);
    g.caption.bottom = ((TITLE * dpi.max(96) as f32 / 96.).round() as i32).min(g.height);
    for r in &mut g.buttons {
        r.bottom = g.caption.bottom;
    }
    g
}

#[derive(Default)]
pub(super) struct Layout {
    pub width: f32,
    pub height: f32,
    pub row: f32,
    pub back: BoxDip,
    pub up: BoxDip,
    pub address: BoxDip,
    pub jump: BoxDip,
    pub arrow: BoxDip,
    pub new_folder: BoxDip,
    pub rename: BoxDip,
    pub delete: BoxDip,
    pub native: BoxDip,
    pub side: BoxDip,
    pub splitter: BoxDip,
    pub list: BoxDip,
    pub columns: [(SortColumn, BoxDip); 3],
    pub name: BoxDip,
    pub filter: BoxDip,
    pub status: BoxDip,
    pub ok: BoxDip,
    pub cancel: BoxDip,
}
pub(super) fn primary<'a>(req: &'a PickerRequest, labels: &PickerText) -> &'a str {
    req.ok_label.as_deref().unwrap_or(match req.mode {
        PickerMode::Save => labels.save,
        PickerMode::PickFolders => labels.select_folder,
        _ => labels.open,
    })
}

#[derive(Clone, Copy, Default)]
pub(super) struct LabelWidths {
    pub name: f32,
    pub ok: f32,
    pub cancel: f32,
    pub jump: f32,
    pub native: f32,
}
impl LabelWidths {
    // Measure localized labels at layout time, never during a scroll frame.
    pub fn measure(
        engine: &TextEngine,
        req: &PickerRequest,
        labels: &PickerText,
        font: f32,
    ) -> Self {
        let width = |text: &str| {
            engine
                .layout_sized(
                    &text.encode_utf16().collect::<Vec<_>>(),
                    32768.,
                    32.,
                    oriel_render::TextStyle::Name,
                    false,
                    Some(font),
                )
                .map_or(0., |l| l.width().ceil())
        };
        Self {
            name: width(req.file_name_label.as_deref().unwrap_or(labels.file_name)),
            ok: width(primary(req, labels)),
            cancel: width(labels.cancel),
            jump: width(labels.current_folder),
            native: width(labels.native_dialog),
        }
    }
}

impl Layout {
    pub fn new(
        (width, height): (i32, i32),
        dpi: u32,
        multiple: bool,
        filters: bool,
        m: Metrics,
        side_width: Option<f32>,
        labels: LabelWidths,
    ) -> Self {
        let scale = dpi.max(1) as f32 / 96.;
        let (w, h) = (width as f32 / scale, height as f32 / scale);
        let z = m.level() as f32;
        let control = 30. + z;
        let top = TITLE + control + 8.;
        let nav = |x: f32, end: f32| [x, TITLE + 4., end, top - 4.];
        let back = nav(8., 8. + control);
        let up = nav(back[2] + 4., back[2] + 4. + control);
        let new_folder = nav(up[2] + 4., up[2] + 4. + control);
        let rename = nav(new_folder[2] + 4., new_folder[2] + 4. + control);
        let delete = nav(rename[2] + 4., rename[2] + 4. + control);
        let min_side = (new_folder[2] + 8.).max(136.);
        let max_side = (w - 260.).clamp(min_side, 360.);
        let side_width = side_width
            .unwrap_or_else(|| default_side_width(m))
            .clamp(min_side, max_side);
        let address_left = side_width.max(delete[2] + 8.);
        // Keep at least 100 DIP of editable path even with a long native label.
        let native_w = (labels.native + 16.)
            .max(68.)
            .min((w - address_left - 114.).max(0.));
        let native = nav(w - 8. - native_w, w - 8.);
        let address = nav(address_left, native[0] - 6.);
        let bottom = h - 2. * control - 16.;
        let list_top = top + 26. + z;
        let col = |a, b| [a, top, b, list_top];
        let available = (w - side_width).max(0.);
        let size = w - (88. + 5. * z).min(available * 0.23);
        let date = size - (144. + 8. * z).min(available * 0.37);
        let input = |a, b| [a, bottom + 5., b, bottom + 5. + control];
        let filter_w = if filters {
            (w * 0.33).clamp(162., 260.)
        } else {
            0.
        };
        let filter = input(w - 10. - filter_w, w - 10.);
        let action = |a, b| [a, h - 5. - control, b, h - 5.];
        let split = if multiple { 24. + z } else { 0. };
        let cancel_w = (labels.cancel + 24.).clamp(84., 150.);
        // Reserve a readable status area and both gaps before sizing localized labels.
        let budget = w.max(MINIMUM.0) - (12. + 64. + 10.) - 16. - 10. - cancel_w - split;
        let ok_w = (labels.ok + 24.).clamp(84., (budget - 78.).min(w.max(MINIMUM.0) * 0.46));
        let jump_w = (labels.jump + 43.).clamp(78., budget - ok_w);
        let ok = action(w - 10. - ok_w, w - 10.);
        let cancel = action(ok[0] - 8. - cancel_w, ok[0] - 8.);
        let arrow = action(cancel[0] - 8. - split, cancel[0] - 8.);
        let jump = action(arrow[0] - jump_w, arrow[0]);
        Self {
            width: w,
            height: h,
            row: m.row,
            back,
            up,
            address,
            jump,
            arrow,
            new_folder,
            rename,
            delete,
            native,
            side: [0., top, side_width, bottom],
            splitter: [side_width - 4., top, side_width + 4., bottom],
            list: [side_width, list_top, w, bottom],
            columns: [
                (SortColumn::Name, col(side_width, date)),
                (SortColumn::Modified, col(date, size)),
                (SortColumn::Size, col(size, w)),
            ],
            name: input(
                (labels.name + 24.).clamp(64., w.max(MINIMUM.0) * 0.28),
                filter[0] - if filters { 8. } else { 0. },
            ),
            filter,
            status: action(12., jump[0] - 10.),
            ok,
            cancel,
        }
    }
}
