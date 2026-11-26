//! OCR text layer of an image in Quick Look (08 §8.2, M6.9): recognised automatically
//! once the decoded image is shown (never for Shell-thumbnail / cloud sources), drag to
//! select, Ctrl+A / Ctrl+C. Words under the image's mosaic / redaction masks are blanked
//! before every hit test, highlight and copy, so hidden words are never copied.
//! Character boxes are in displayed-image pixels (EXIF-oriented original), before the
//! Quick Look rotation, like the image annotations.
use super::{native::Drag, *};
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
    client: super::super::ocr::Client,
    /// Displayed (oriented) original size: the "page" of the boxes.
    page: [f32; 2],
    raw: Vec<TextChar>,
    /// `raw` with masked characters blanked.
    chars: Vec<TextChar>,
    masks: Vec<Mask>,
    selection: Option<Selection>,
}

impl ImageText {
    fn busy(&self) -> bool {
        self.client.busy_on(0)
    }
}

impl Window {
    /// A decoded image was loaded: recognise it on the `oriel-ocr` worker.
    pub(super) fn start_image_text(&mut self, path: std::path::PathBuf, original: [u32; 2]) {
        let mut client = super::super::ocr::Client::new(self.hwnd.0 as isize);
        client.pages.flag(0);
        if let Some((job, _)) = client.pages.step(0, true).start {
            client.started(job);
            client.submit(job, Input::Image(path));
        }
        self.image_text = Some(ImageText {
            client,
            page: original.map(|v| v.max(1) as f32),
            raw: Vec::new(),
            chars: Vec::new(),
            masks: Vec::new(),
            selection: None,
        });
        self.chrome = None;
    }

    pub(super) fn image_text_busy(&self) -> bool {
        self.image_text.as_ref().is_some_and(ImageText::busy)
    }

    /// WM_PDF_READY: finished image OCR, failure toast, log lines.
    pub(super) fn receive_image_text(&mut self) {
        let Some(text) = &mut self.image_text else {
            return;
        };
        let done = text.client.drain();
        let changed = !done.is_empty();
        for done in done {
            text.raw = super::super::ocr::chars(&done, text.page);
        }
        text.client.flush_log(&self.diag, "image");
        let notice = text.client.take_notice();
        if changed {
            self.chrome = None;
            self.image_text_masks();
            invalidate(self.hwnd);
        }
        if let Some(notice) = notice {
            self.ocr_toast(notice);
        }
    }

    pub(super) fn ocr_toast(&mut self, notice: Notice) {
        let id = match notice {
            Notice::NoLanguage => "no_language",
            Notice::Failed => "failed",
        };
        record(&self.diag, "ocr_notice", &[("notice", id)]);
        self.ink_toast(self.strings.ocr_notice(notice).into(), actions::TOAST_MS);
    }

    /// Re-derives the selectable characters from the image's current masks.
    fn image_text_masks(&mut self) {
        let masks = self.ink.page_masks(0);
        let Some(text) = &mut self.image_text else {
            return;
        };
        if text.masks != masks || text.chars.len() != text.raw.len() {
            text.chars = masks::mask_chars(&text.raw, text.page, &masks);
            text.masks = masks;
        }
    }

    /// The pointer in box space (displayed-image pixels); `drag` allows points outside.
    fn image_text_point(&self, point: [f32; 2], drag: bool) -> Option<[f32; 2]> {
        let text = self.image_text.as_ref()?;
        let (_, [u, v]) = self.ink_surface(point, drag.then_some(0))?;
        Some([u * text.page[0], v * text.page[1]])
    }

    fn image_text_hit(&self, point: [f32; 2]) -> bool {
        let (Some(text), Some(p)) = (&self.image_text, self.image_text_point(point, false)) else {
            return false;
        };
        text.chars
            .iter()
            .any(|ch| ch.bounds.is_some_and(|b| panel::inside(b, p)))
    }

    /// Left press over recognised text starts a selection; elsewhere clears it.
    pub(super) fn image_text_down(&mut self, point: [f32; 2]) -> Option<bool> {
        self.image_text.as_ref()?;
        self.image_text_masks();
        let hit = self.image_text_hit(point);
        let p = self.image_text_point(point, false);
        let text = self.image_text.as_mut()?;
        if text.selection.take().is_some() {
            invalidate(self.hwnd);
        }
        let index = core::caret(&text.chars, p.filter(|_| hit)?)?;
        let caret = Caret { page: 0, index };
        text.selection = Some(Selection::new(caret, caret));
        self.drag = Some(Drag::ImageSelect(caret));
        self.pressed = None;
        self.input(InputKind::Drag);
        invalidate(self.hwnd);
        Some(true)
    }

    pub(super) fn image_text_drag(&mut self, start: Caret, point: [f32; 2]) {
        self.image_text_masks();
        let Some(p) = self.image_text_point(point, true) else {
            return;
        };
        let Some(text) = &mut self.image_text else {
            return;
        };
        if let Some(index) = core::caret(&text.chars, p) {
            text.selection = Some(Selection::new(start, Caret { page: 0, index }));
            self.input(InputKind::Drag);
            invalidate(self.hwnd);
        }
    }

    /// Ctrl+A / Ctrl+C on an image with a text layer.
    pub(super) fn image_text_key(&mut self, vk: usize) -> bool {
        if self.image_text.is_none() || !matches!(vk, 0x41 | 0x43) {
            return false;
        }
        self.image_text_masks();
        let Some(text) = &mut self.image_text else {
            return false;
        };
        let count = text.chars.len();
        if vk == 0x41 {
            text.selection = (count > 0).then(|| {
                Selection::new(
                    Caret { page: 0, index: 0 },
                    Caret {
                        page: 0,
                        index: count,
                    },
                )
            });
            invalidate(self.hwnd);
            return true;
        }
        let Some(selection) = text.selection else {
            return false;
        };
        let copy = core::copy_chars(&text.chars[selection.on_page(0, count)]);
        if !copy.is_empty() && oriel_shell::clipboard::set_text(self.hwnd.0 as isize, &copy).is_ok()
        {
            record(
                &self.diag,
                "image_text_copy",
                &[("chars", &copy.chars().count().to_string())],
            );
        }
        true
    }

    pub(super) fn image_text_cursor(&self, point: [f32; 2]) -> bool {
        !self.ink.drawing() && self.image_text_hit(point)
    }

    /// Selected character boxes as unrotated image fractions (for painting).
    pub(super) fn image_text_selection(&mut self) -> Vec<[f32; 4]> {
        self.image_text_masks();
        let Some(text) = &self.image_text else {
            return Vec::new();
        };
        let Some(selection) = text.selection else {
            return Vec::new();
        };
        let [w, h] = text.page;
        text.chars[selection.on_page(0, text.chars.len())]
            .iter()
            .filter_map(|ch| ch.bounds)
            .map(|[l, t, r, b]| [l / w, t / h, r / w, b / h])
            .collect()
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn image_text_state(&self) -> Option<Vec<(&'static str, String)>> {
        let text = self.image_text.as_ref()?;
        let selected = text
            .selection
            .map_or(0, |s| s.on_page(0, text.chars.len()).len());
        Some(vec![
            ("ocr_busy", u8::from(text.busy()).to_string()),
            ("ocr_chars", text.raw.len().to_string()),
            (
                "ocr_hidden",
                text.chars
                    .iter()
                    .zip(&text.raw)
                    .filter(|(c, r)| c.unicode.is_none() && r.unicode.is_some())
                    .count()
                    .to_string(),
            ),
            ("ocr_selected", selected.to_string()),
        ])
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
    use super::shown_rect;

    #[test]
    fn selection_boxes_follow_the_quick_look_rotation() {
        let dest = [10.0, 20.0, 110.0, 220.0];
        let fraction = [0.1, 0.2, 0.3, 0.4];
        assert_eq!(shown_rect(fraction, 0, dest), [20.0, 60.0, 40.0, 100.0]);
        // One clockwise turn: [u, v] → [1 - v, u].
        let r = shown_rect(fraction, 1, dest);
        let expect = [
            10.0 + 0.6 * 100.0,
            20.0 + 0.1 * 200.0,
            10.0 + 0.8 * 100.0,
            20.0 + 0.3 * 200.0,
        ];
        for (a, b) in r.iter().zip(expect) {
            assert!((a - b).abs() < 1e-4, "{r:?}");
        }
    }
}
