//! OCR text layer texts (08 §8.2).
use super::{Key, Strings};
use oriel_preview::ocr::Notice;

impl Strings {
    /// Status while the current page / image is being recognised.
    pub(crate) fn ocr_running(&self) -> &'static str {
        self.t(Key::Ui_ocr_ocr_running_1)
    }

    /// Failure toast of the live text layer.
    pub(crate) fn ocr_notice(&self, notice: Notice) -> &'static str {
        match notice {
            Notice::NoLanguage => self.t(Key::Ui_ocr_ocr_notice_1),
            Notice::Failed => self.t(Key::Ui_ocr_ocr_notice_2),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strings::{EN, ZH};
    use oriel_preview::ocr::OcrError;

    #[test]
    fn errors_map_to_legacy_failure_texts() {
        let zh = &ZH;
        assert_eq!(
            zh.ocr_notice(OcrError::NoLanguage.notice()),
            "未安装可用的 OCR 识别语言。"
        );
        for error in [
            OcrError::InvalidSource,
            OcrError::InvalidPage,
            OcrError::FileTooLarge,
            OcrError::Failed,
        ] {
            assert_eq!(
                zh.ocr_notice(error.notice()),
                "当前页面的文字识别未能完成。"
            );
        }
        let en = &EN;
        assert!(en.ocr_notice(Notice::NoLanguage).contains("OCR"));
        assert_eq!(zh.ocr_running(), "正在识别文字…");
    }
}
