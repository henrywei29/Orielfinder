use super::{Key, Strings};
use oriel_preview::office::{App, Detail, FailureText, Stage};

impl Strings {
    pub(crate) fn office_progress(&self, stage: Stage) -> String {
        use Detail::*;
        let detail = match stage.detail() {
            Copy => self.t(Key::Ui_office_office_progress_1).into(),
            Copied(x, y) => self.fmt(Key::Ui_office_office_progress_2, &[&(x), &(y)]),
            Checking => self.t(Key::Ui_office_office_progress_3).into(),
            Queued => self.t(Key::Ui_office_office_progress_4).into(),
            Converting => self.t(Key::Ui_office_office_progress_5).into(),
            Opening => self.t(Key::Ui_office_office_progress_6).into(),
            Export => self.t(Key::Ui_office_office_progress_7).into(),
            Exported(n) => self.fmt(Key::Ui_office_office_progress_8, &[&(n)]),
            Ready => self.t(Key::Ui_office_office_progress_9).into(),
        };
        let n = stage.step();
        {
            self.fmt(Key::Ui_office_office_progress_10, &[&(n), &(detail)])
        }
    }

    pub(crate) fn office_failure(&self, failure: FailureText) -> &'static str {
        use FailureText::*;
        match failure {
            TooLarge => self.pdf_too_large(),
            UserAppRunning(App::Word) => self.t(Key::Ui_office_office_failure_1),
            UserAppRunning(App::Excel) => self.t(Key::Ui_office_office_failure_2),
            UserAppRunning(App::PowerPoint) => self.t(Key::Ui_office_office_failure_3),
            Modern => self.t(Key::Ui_office_office_failure_4),
            Legacy => self.t(Key::Ui_office_office_failure_5),
            Unsafe => self.t(Key::Ui_office_office_failure_6),
            Access => self.t(Key::Ui_office_office_failure_7),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strings::{EN, ZH};

    #[test]
    fn user_app_running_names_the_app() {
        assert_eq!(
            ZH.office_failure(FailureText::UserAppRunning(App::PowerPoint)),
            "PowerPoint 正在运行，请关闭后重试。"
        );
        assert_eq!(
            EN.office_failure(FailureText::UserAppRunning(App::Word)),
            "Word is running. Close it and try again."
        );
    }

    #[test]
    fn office_progress_uses_localized_steps_and_byte_details() {
        assert_eq!(
            ZH.office_progress(Stage::Copying(12, 80)),
            "文档准备：已完成 0/5 步 · 正在复制文档 12/80 字节"
        );
        assert_eq!(
            ZH.office_progress(Stage::Exporting(42)),
            "文档准备：已完成 4/5 步 · 正在生成 PDF，已写出 42 字节"
        );
        assert_eq!(
            EN.office_progress(Stage::Ready),
            "Preparing document: 5/5 steps complete · Preview file is ready. Displaying pages…"
        );
    }
}
