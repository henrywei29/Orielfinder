//! OCR characters in EXIF-oriented image coordinates, before any viewer rotation.
use super::{ocr, panel::inside, *};
use oriel_preview::{
    annotate::{
        geometry,
        masks::{self, Mask},
    },
    ocr::Notice,
    pdf::{self as core, Caret, Selection, TextChar},
};
use oriel_shell::ocr::Input;

pub(super) struct ImageText {
    client: ocr::Client,
    pub(super) page: [f32; 2],
    raw: Vec<TextChar>,
    chars: Vec<TextChar>,
    masks: Vec<Mask>,
    selection: Option<Selection>,
}

impl ImageText {
    pub(super) fn start(path: PathBuf, original: [u32; 2], wake_hwnd: isize) -> Self {
        let mut client = ocr::Client::new(wake_hwnd);
        client.pages.flag(0);
        if let Some((job, _)) = client.pages.step(0, true).start {
            client.started(job);
            client.submit(job, Input::Image(path));
        }
        Self::new(client, original)
    }

    fn new(client: ocr::Client, original: [u32; 2]) -> Self {
        Self {
            client,
            page: original.map(|v| v.max(1) as f32),
            raw: Vec::new(),
            chars: Vec::new(),
            masks: Vec::new(),
            selection: None,
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.client.busy_on(0)
    }

    pub(super) fn receive(&mut self, diag: &SharedDiagnostics) -> (bool, Option<Notice>) {
        let done = self.client.drain();
        let changed = !done.is_empty();
        for done in done {
            self.raw = ocr::chars(&done, self.page);
            self.chars = masks::mask_chars(&self.raw, self.page, &self.masks);
        }
        self.client.flush_log(diag, "image");
        (changed, self.client.take_notice())
    }

    pub(super) fn set_masks(&mut self, masks: Vec<Mask>) {
        if self.masks != masks {
            self.chars = masks::mask_chars(&self.raw, self.page, &masks);
            self.masks = masks;
        }
    }

    pub(super) fn point_at(
        &self,
        point: [f32; 2],
        dest: [f32; 4],
        viewport: [f32; 4],
        drag: bool,
    ) -> Option<[f32; 2]> {
        let [l, t, r, b] = dest;
        (r > l && b > t && (drag || (inside(viewport, point) && inside(dest, point)))).then(|| {
            [
                (point[0] - l) / (r - l) * self.page[0],
                (point[1] - t) / (b - t) * self.page[1],
            ]
        })
    }

    pub(super) fn hit(&self, point: [f32; 2]) -> bool {
        self.chars
            .iter()
            .any(|ch| ch.bounds.is_some_and(|bounds| inside(bounds, point)))
    }

    pub(super) fn begin(&mut self, point: Option<[f32; 2]>) -> Option<Caret> {
        self.selection = None;
        let point = point.filter(|&point| self.hit(point))?;
        let caret = Caret {
            page: 0,
            index: core::caret(&self.chars, point)?,
        };
        self.selection = Some(Selection::new(caret, caret));
        Some(caret)
    }

    pub(super) fn drag(&mut self, start: Caret, point: [f32; 2]) -> bool {
        let Some(index) = core::caret(&self.chars, point) else {
            return false;
        };
        self.selection = Some(Selection::new(start, Caret { page: 0, index }));
        true
    }

    pub(super) fn select_all(&mut self) -> bool {
        let count = self.chars.len();
        self.selection = (count > 0).then(|| {
            Selection::new(
                Caret { page: 0, index: 0 },
                Caret {
                    page: 0,
                    index: count,
                },
            )
        });
        self.selection.is_some()
    }

    fn selected(&self) -> Option<&[TextChar]> {
        let selection = self.selection?;
        Some(&self.chars[selection.on_page(0, self.chars.len())])
    }

    pub(super) fn has_selection(&self) -> bool {
        self.selected().is_some_and(|chars| !chars.is_empty())
    }

    pub(super) fn copy(&self, hwnd: HWND, diag: &SharedDiagnostics) -> bool {
        let Some(selected) = self.selected() else {
            return false;
        };
        let copy = core::copy_chars(selected);
        if !copy.is_empty() && oriel_shell::clipboard::set_text(hwnd.0 as isize, &copy).is_ok() {
            record(
                diag,
                "image_text_copy",
                &[("chars", &copy.chars().count().to_string())],
            );
        }
        true
    }

    pub(super) fn selection_boxes(&self) -> impl Iterator<Item = [f32; 4]> + '_ {
        let [w, h] = self.page;
        self.selected()
            .unwrap_or_default()
            .iter()
            .filter_map(|ch| ch.bounds)
            .map(move |[l, t, r, b]| [l / w, t / h, r / w, b / h])
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn fields(&self) -> [(&'static str, String); 3] {
        [
            ("ocr_busy", u8::from(self.busy()).to_string()),
            ("ocr_chars", self.raw.len().to_string()),
            (
                "ocr_selected",
                self.selected().map_or(0, <[TextChar]>::len).to_string(),
            ),
        ]
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn hidden(&self) -> usize {
        self.chars
            .iter()
            .zip(&self.raw)
            .filter(|(c, r)| c.unicode.is_none() && r.unicode.is_some())
            .count()
    }
}

/// An unrotated fraction box → the shown rectangle in `dest` after `turns`.
pub(super) fn shown_rect(fraction: [f32; 4], turns: u8, dest: [f32; 4]) -> [f32; 4] {
    let a = geometry::rotate_point([fraction[0], fraction[1]], turns);
    let b = geometry::rotate_point([fraction[2], fraction[3]], turns);
    let [l, t, r, bottom] = dest;
    let (w, h) = (r - l, bottom - t);
    [
        l + a[0].min(b[0]) * w,
        t + a[1].min(b[1]) * h,
        l + a[0].max(b[0]) * w,
        t + a[1].max(b[1]) * h,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_image_text_and_maps_boxes_in_an_unrotated_viewport() {
        let mut text = ImageText::new(ocr::Client::new(0), [100, 200]);
        text.chars = vec![TextChar {
            unicode: Some('A'),
            bounds: Some([10., 40., 30., 80.]),
            generated: false,
            unicode_error: false,
        }];
        let dest = [10., 20., 110., 220.];
        let viewport = [24., 50., 90., 120.];
        assert!(text.point_at([21., 70.], dest, viewport, false).is_none());
        let caret = text
            .begin(text.point_at([25., 70.], dest, viewport, false))
            .unwrap();
        assert!(text.drag(
            caret,
            text.point_at([39., 70.], dest, viewport, true).unwrap()
        ));
        assert!(text.has_selection());
        let mut boxes = text.selection_boxes();
        assert_eq!(
            shown_rect(boxes.next().unwrap(), 0, dest),
            [20., 60., 40., 100.]
        );
        assert!(boxes.next().is_none());
    }
}
