use super::{native::Drag, *};
use oriel_preview::{ocr::Notice, pdf::Caret};

pub(super) use super::super::image_text::shown_rect;

impl Window {
    pub(super) fn start_image_text(&mut self, path: std::path::PathBuf, original: [u32; 2]) {
        self.image_text = Some(ImageText::start(path, original, self.hwnd.0 as isize));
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
        let (changed, notice) = text.receive(&self.diag);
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

    fn image_text_masks(&mut self) {
        if let Some(text) = &mut self.image_text {
            text.set_masks(self.ink.page_masks(0));
        }
    }

    /// The pointer in box space (displayed-image pixels); drag allows points outside.
    fn image_text_point(&self, point: [f32; 2], drag: bool) -> Option<[f32; 2]> {
        let text = self.image_text.as_ref()?;
        let (_, [u, v]) = self.ink_surface(point, drag.then_some(0))?;
        Some([u * text.page[0], v * text.page[1]])
    }

    pub(super) fn image_text_down(&mut self, point: [f32; 2]) -> Option<bool> {
        self.image_text_masks();
        let point = self.image_text_point(point, false);
        let text = self.image_text.as_mut()?;
        let caret = text.begin(point);
        invalidate(self.hwnd);
        self.drag = Some(Drag::ImageSelect(caret?));
        self.pressed = None;
        self.input(InputKind::Drag);
        Some(true)
    }

    pub(super) fn image_text_drag(&mut self, start: Caret, point: [f32; 2]) {
        self.image_text_masks();
        let Some(point) = self.image_text_point(point, true) else {
            return;
        };
        if self
            .image_text
            .as_mut()
            .is_some_and(|text| text.drag(start, point))
        {
            self.input(InputKind::Drag);
            invalidate(self.hwnd);
        }
    }

    pub(super) fn image_text_key(&mut self, vk: usize) -> bool {
        if !matches!(vk, 0x41 | 0x43) {
            return false;
        }
        self.image_text_masks();
        let Some(text) = &mut self.image_text else {
            return false;
        };
        if vk == 0x41 {
            text.select_all();
            invalidate(self.hwnd);
            true
        } else {
            text.copy(self.hwnd, &self.diag)
        }
    }

    pub(super) fn image_text_cursor(&self, point: [f32; 2]) -> bool {
        !self.ink.drawing()
            && self
                .image_text_point(point, false)
                .is_some_and(|point| self.image_text.as_ref().is_some_and(|text| text.hit(point)))
    }

    pub(super) fn image_text_selection(&mut self) -> Vec<[f32; 4]> {
        self.image_text_masks();
        self.image_text
            .as_ref()
            .map_or_else(Vec::new, |text| text.selection_boxes().collect())
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn image_text_state(&self) -> Option<Vec<(&'static str, String)>> {
        let text = self.image_text.as_ref()?;
        let mut fields = Vec::from(text.fields());
        fields.push(("ocr_hidden", text.hidden().to_string()));
        Some(fields)
    }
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
