//! OCR text layer texts (08 §8.2).
use super::Strings;
use oriel_preview::ocr::Notice;

impl Strings {
    /// Status while the current page / image is being recognised.
    pub(crate) fn ocr_running(&self) -> &'static str {
        if self.zh {
            "正在识别文字…"
        } else {
            "Recognizing text…"
        }
    }

    /// Failure toast of the live text layer.
    pub(crate) fn ocr_notice(&self, notice: Notice) -> &'static str {
        match (self.zh, notice) {
            (true, Notice::NoLanguage) => "未安装可用的 OCR 识别语言。",
            (true, Notice::Failed) => "当前页面的文字识别未能完成。",
            (false, Notice::NoLanguage) => "No OCR recognition language is installed.",
            (false, Notice::Failed) => "Text recognition for this page could not be completed.",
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
