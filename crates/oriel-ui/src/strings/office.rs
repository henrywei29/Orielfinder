use super::Strings;
use oriel_preview::office::{App, Detail, FailureText, Stage};

impl Strings {
    pub(crate) fn office_progress(&self, stage: Stage) -> String {
        use Detail::*;
        let detail = match (self.zh, stage.detail()) {
            (true, Copy) => "正在复制文档…".into(),
            (true, Copied(x, y)) => format!("正在复制文档 {x}/{y} 字节"),
            (true, Checking) => "正在检查文档链接…".into(),
            (true, Queued) => "正在等待上一项 Office 预览完成…".into(),
            (true, Converting) => "正在启动 Office…".into(),
            (true, Opening) => "正在用 Office 打开文档…".into(),
            (true, Export) => "文档已打开，正在生成 PDF…".into(),
            (true, Exported(n)) => format!("正在生成 PDF，已写出 {n} 字节"),
            (true, Ready) => "预览文件已准备好，正在显示页面…".into(),
            (false, Copy) => "Copying document…".into(),
            (false, Copied(x, y)) => format!("Copying document, {x}/{y} bytes"),
            (false, Checking) => "Checking document links…".into(),
            (false, Queued) => "Waiting for the previous Office preview to finish…".into(),
            (false, Converting) => "Starting Office…".into(),
            (false, Opening) => "Opening document in Office…".into(),
            (false, Export) => "Document opened. Generating PDF…".into(),
            (false, Exported(n)) => format!("Generating PDF, {n} bytes written"),
            (false, Ready) => "Preview file is ready. Displaying pages…".into(),
        };
        let n = stage.step();
        if self.zh {
            format!("文档准备：已完成 {n}/5 步 · {detail}")
        } else {
            format!("Preparing document: {n}/5 steps complete · {detail}")
        }
    }

    pub(crate) fn office_failure(&self, failure: FailureText) -> &'static str {
        use FailureText::*;
        match (self.zh, failure) {
            (_, TooLarge) => self.pdf_too_large(),
            (true, UserAppRunning(App::Word)) => "Word 正在运行，请关闭后重试。",
            (true, UserAppRunning(App::Excel)) => "Excel 正在运行，请关闭后重试。",
            (true, UserAppRunning(App::PowerPoint)) => "PowerPoint 正在运行，请关闭后重试。",
            (false, UserAppRunning(App::Word)) => "Word is running. Close it and try again.",
            (false, UserAppRunning(App::Excel)) => "Excel is running. Close it and try again.",
            (false, UserAppRunning(App::PowerPoint)) => {
                "PowerPoint is running. Close it and try again."
            }
            (true, Modern) => "Office 版式预览暂不可用。请确认已安装对应 Office 应用，或将文档副本另存为 PDF 后预览。",
            (true, Legacy) => "此旧版 Office 文档暂时无法安全转换。请关闭对应 Office 应用后重试，或将副本另存为 DOCX/XLSX/PPTX。",
            (true, Unsafe) => "文档包含外部资源或无法安全处理的链接，版式预览暂不可用。请将文档副本另存为 PDF 后预览。",
            (true, Access) => "无法预览此文档。文件可能无法访问、受密码保护或已损坏。",
            (false, Modern) => "Office layout preview is unavailable. Make sure the corresponding Office app is installed, or save a copy as PDF to preview it.",
            (false, Legacy) => "This older Office document could not be converted safely. Close the corresponding Office app and try again, or save a copy as DOCX/XLSX/PPTX.",
            (false, Unsafe) => "This document contains external resources or links that could not be processed safely. Save a copy as PDF to preview it.",
            (false, Access) => "This document could not be previewed. It may be inaccessible, password protected, or damaged.",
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
