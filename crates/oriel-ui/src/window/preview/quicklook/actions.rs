//! Quick Look actions (08 §9.5), lossless rotation save (§9.7, fixes #10 / #11), Delete /
//! Shift+Delete through the pane's M4 pipeline, and the 1200 ms toast.
use super::*;
use crate::pane::menus::QuickLookCommand;
use oriel_preview::quicklook::{rotation_save, RotationSave};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// Rotation save outcome (error text for the log).
type Outcome = std::result::Result<(), String>;

/// Rotation save finished (posted by the save thread through the window slot).
pub(super) const WM_QUICK_LOOK_SAVED: u32 = WM_APP + 64;
/// Timers on the Quick Look HWND (its own id space): toast expiry, delete hold.
pub(super) const TIMER_TOAST: usize = 1;
pub(super) const TIMER_HOLD: usize = 2;
/// PR-13: tooltip hover delay (same 600 ms as the main window's command bar).
pub(super) const TIMER_TIP: usize = 3;
const TIP_MS: u32 = 600;
pub(super) const TOAST_MS: u32 = 1200;
/// After Delete the item is gone before the pane re-selects the next one; keep the
/// window open (showing the old item) for at most this long while nothing is selected.
const DELETE_HOLD: Duration = Duration::from_secs(3);
const ROTATE_MAX_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Act {
    Rotate,
    SaveRotation,
    CopyText,
    CopyPath,
    Open,
    OpenWith,
    Properties,
    NewTab,
    Terminal,
    ExtractHere,
    ExtractToFolder,
}

impl Act {
    pub(super) fn glyph(self) -> &'static str {
        match self {
            Self::Rotate => "\u{E7AD}",
            Self::SaveRotation => "\u{E74E}",
            Self::CopyText => "\u{E8C8}",
            Self::CopyPath => "\u{E71B}",
            Self::Open => "\u{E8E5}",
            Self::OpenWith => "\u{E7AC}",
            Self::Properties => "\u{E946}",
            Self::NewTab => "\u{E8A7}",
            Self::ExtractHere => "\u{E8B7}",
            Self::ExtractToFolder => "\u{E8DE}",
            Self::Terminal => "\u{E756}",
        }
    }

    pub(super) fn tip(self, strings: &Strings) -> &'static str {
        strings.quick_look_tips()[self as usize]
    }
}

pub(super) enum Toast {
    Saved,
    SaveFailed,
    TextCopied,
    PathCopied,
    CopyFailed,
}

pub(super) struct Saving {
    path: PathBuf,
    result: mpsc::Receiver<Outcome>,
}

impl Window {
    /// The item's file for rotation (the `.lnk` target when the item is a shortcut).
    fn image_path(&self) -> Option<&Path> {
        if oriel_core::location::archive_location(&self.selection.target.path).is_some() {
            return None;
        }
        let result = self.state.result.as_ref()?;
        matches!(result.payload, Payload::Image(_)).then_some(result.path.as_path())
    }

    fn can_save_rotation(&self) -> bool {
        let single_frame = self.state.result.as_ref().is_some_and(
            |result| matches!(&result.payload, Payload::Image(image) if image.single_frame),
        );
        single_frame
            && self.image_path().is_some_and(|path| {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default();
                rotation_save(ext) != RotationSave::Hidden
            })
    }

    /// Buttons for the current item, in display order.
    pub(super) fn actions(&self) -> Vec<Act> {
        let Some(result) = self.state.result.as_ref() else {
            return Vec::new();
        };
        let mut actions = Vec::with_capacity(7);
        match result.payload {
            Payload::Image(_) => {
                actions.push(Act::Rotate);
                if self.can_save_rotation() {
                    actions.push(Act::SaveRotation);
                }
            }
            Payload::Text(_) | Payload::Markdown(_) | Payload::Csv(..) => {
                actions.push(Act::CopyText)
            }
            _ => (),
        }
        if oriel_fs::archive::local_archive(
            &self.selection.target.path,
            self.selection.target.folder,
        ) {
            actions.extend([Act::ExtractHere, Act::ExtractToFolder]);
        }
        let info = self.info_mode();
        actions.extend([Act::CopyPath, Act::Open]);
        if !info {
            actions.push(Act::OpenWith);
        }
        actions.push(Act::Properties);
        if info && self.selection.target.folder {
            actions.extend([Act::NewTab, Act::Terminal]);
        }
        if oriel_core::location::archive_location(&self.selection.target.path).is_some() {
            actions.retain(|a| !matches!(a, Act::OpenWith | Act::Terminal | Act::SaveRotation));
        }
        if !self.selection.source.is_main_window() {
            actions.retain(|act| act.is_for_search(&self.selection.target.path));
        }
        actions
    }

    pub(super) fn act_enabled(&self, act: Act) -> bool {
        match act {
            Act::SaveRotation => self.rotation.quarter_turns() != 0 && self.saving.is_none(),
            Act::Rotate => self.state.image_view.is_some(),
            _ => true,
        }
    }

    pub(super) fn toast(&mut self, toast: Toast) {
        let texts = self.strings.quick_look_toasts();
        let text = match toast {
            Toast::Saved => texts[0],
            Toast::SaveFailed => texts[1],
            Toast::TextCopied => texts[2],
            Toast::PathCopied => texts[3],
            Toast::CopyFailed => texts[4],
        };
        self.toast = Some(text.into());
        self.toast_reveal = None;
        self.chrome = None;
        // SAFETY: a plain window timer on this UI thread's own HWND.
        unsafe {
            SetTimer(self.hwnd, TIMER_TOAST, TOAST_MS, None);
        }
        invalidate(self.hwnd);
    }

    /// Restarts the hover delay whenever the hovered button / panel control changes.
    pub(super) fn refresh_tip(&mut self) {
        let target = (
            match self.hover {
                Some(paint::Button::Action(act)) => Some(act),
                _ => None,
            },
            self.ink.hover,
        );
        if target == self.tip_target {
            return;
        }
        self.tip_target = target;
        let shown = std::mem::take(&mut self.ink.tip_ready);
        // SAFETY: own HWND, own timer id.
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_TIP);
            if target.0.is_some() || target.1.is_some() {
                SetTimer(self.hwnd, TIMER_TIP, TIP_MS, None);
            }
        }
        if shown {
            invalidate(self.hwnd);
        }
    }

    pub(super) fn tip_expired(&mut self) {
        // SAFETY: own HWND, own timer id.
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_TIP);
        }
        self.ink.tip_ready = true;
        invalidate(self.hwnd);
    }

    pub(super) fn toast_expired(&mut self) {
        // PR-29: the export toast stays while the pointer is on its reveal button
        // (the timer keeps running and re-checks).
        if self.toast_reveal.is_some() && self.hover == Some(paint::Button::Reveal) {
            return;
        }
        // SAFETY: own HWND, own timer id.
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_TOAST);
        }
        self.toast_reveal = None;
        if self.toast.take().is_some() {
            self.chrome = None;
            invalidate(self.hwnd);
        }
    }

    fn copy(&mut self, text: &str, ok: Toast) {
        let toast = match oriel_shell::clipboard::set_text(self.hwnd.0 as isize, text) {
            Ok(_) => ok,
            Err(e) => {
                error(&self.diag, &format!("Quick Look copy: {e}"));
                Toast::CopyFailed
            }
        };
        self.toast(toast);
    }

    fn copy_text(&mut self) {
        // PR-12: Markdown / CSV copy their source text.
        let text = match self.state.result.as_ref().map(|r| &r.payload) {
            Some(Payload::Text(text)) => String::from_utf16_lossy(&text.document.units),
            Some(Payload::Markdown(markdown)) => markdown.raw.clone(),
            Some(Payload::Csv(_, _, raw)) => raw.clone(),
            _ => return,
        };
        self.copy(&text, Toast::TextCopied);
    }

    fn copy_path(&mut self) {
        let path = crate::pane::navigation::display(&self.selection.target.path);
        self.copy(&path, Toast::PathCopied);
    }

    /// §9.7: JPEG → EXIF orientation patch; PNG / BMP / TIFF / GIF → lossless WIC
    /// re-encode; written next to the original, then `ReplaceFileW`. Off the UI thread.
    fn save_rotation(&mut self) {
        if !self.act_enabled(Act::SaveRotation) || !self.can_save_rotation() {
            return;
        }
        let Some(path) = self.image_path().map(Path::to_path_buf) else {
            return;
        };
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let method = rotation_save(ext);
        let turns = self.rotation.quarter_turns();
        let (tx, rx) = mpsc::channel();
        let slot = self.slot.clone();
        let file = path.clone();
        let spawned = std::thread::Builder::new()
            .name("quicklook-rotate".into())
            .spawn(move || {
                let _ = tx.send(save_rotated(&file, turns, method));
                let raw = slot.load(Ordering::Acquire);
                if raw != 0 {
                    let _ = platform::post(HWND(raw as *mut _), WM_QUICK_LOOK_SAVED);
                }
            });
        match spawned {
            Ok(_) => {
                self.saving = Some(Saving { path, result: rx });
                self.chrome = None;
                invalidate(self.hwnd);
            }
            Err(e) => {
                error(&self.diag, &format!("Quick Look rotate thread: {e}"));
                self.toast(Toast::SaveFailed);
            }
        }
    }

    /// The save thread finished: `Some(path)` = reload that (rotated) file.
    pub(super) fn saved(&mut self) -> Option<PathBuf> {
        let saving = self.saving.as_ref()?;
        let result = saving.result.try_recv().ok()?;
        let saving = self.saving.take()?;
        self.chrome = None;
        match result {
            Ok(()) => {
                record(&self.diag, "quicklook_rotation_saved", &[]);
                self.toast(Toast::Saved);
                let current = self.image_path() == Some(saving.path.as_path());
                current.then_some(saving.path)
            }
            Err(e) => {
                error(&self.diag, &format!("Quick Look save rotation: {e}"));
                self.toast(Toast::SaveFailed);
                None
            }
        }
    }

    pub(super) fn holding(&self) -> bool {
        self.hold_until.is_some_and(|until| Instant::now() < until)
    }

    pub(super) fn release_hold(&mut self) {
        if self.hold_until.take().is_some() {
            // SAFETY: own HWND, own timer id.
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_HOLD);
            }
        }
    }
}

impl App {
    /// PR-29: Explorer with the exported PDF selected; Quick Look stays open.
    pub(super) fn quick_look_reveal_export(&mut self) {
        let Some(window) = self.win.quick_look.as_ref().filter(|w| !w.closing) else {
            return;
        };
        let Some(path) = window.toast_reveal.clone() else {
            return;
        };
        let source = window.selection.source;
        record(
            &self.diag,
            "quicklook_action",
            &[("action", "RevealExport")],
        );
        if source.is_main_window() {
            self.with_pane(|p, _| p.reveal_paths(vec![path]));
        } else {
            crate::window::search_window::show_in_folder(&path);
        }
    }

    pub(super) fn quick_look_act(&mut self, act: Act) {
        self.sync_quick_look();
        let Some(window) = self.win.quick_look.as_mut().filter(|w| !w.closing) else {
            return;
        };
        if !window.actions().contains(&act) || !window.act_enabled(act) {
            return;
        }
        let leave = match act {
            Act::Rotate => {
                window.rotate();
                return;
            }
            Act::SaveRotation => {
                window.save_rotation();
                return;
            }
            Act::CopyText => {
                window.copy_text();
                return;
            }
            Act::CopyPath => {
                window.copy_path();
                return;
            }
            Act::Open => QuickLookCommand::Open,
            Act::OpenWith => QuickLookCommand::OpenWith,
            Act::Properties => QuickLookCommand::Properties,
            Act::NewTab => QuickLookCommand::NewTab,
            Act::ExtractHere => QuickLookCommand::ExtractHere,
            Act::ExtractToFolder => QuickLookCommand::ExtractToFolder,
            Act::Terminal => QuickLookCommand::Terminal,
        };
        let (path, folder) = (
            window.selection.target.path.clone(),
            window.selection.target.folder,
        );
        record(
            &self.diag,
            "quicklook_action",
            &[("action", &format!("{act:?}"))],
        );
        if !window.selection.source.is_main_window() {
            // The dialog comes to the front, so this window closes by itself.
            for_search::show_properties(&path, &self.diag);
            return;
        }
        window.request_close();
        self.with_pane(|p, ctx| p.quick_look_command(ctx, leave, &path, folder));
    }

    /// Delete / Shift+Delete in Quick Look: the main selection is the shown item, so the
    /// pane's pipeline (confirm per `ConfirmDelete`, undo, re-select the same index) runs
    /// unchanged; the confirm dialog is owned by Quick Look (`recycle::confirm_delete`).
    pub(in crate::window) fn quick_look_delete(&mut self, permanent: bool) {
        self.sync_quick_look();
        let Some(window) = self.win.quick_look.as_mut().filter(|w| !w.closing) else {
            return;
        };
        if !window.selection.source.is_main_window() {
            return; // the file that is selected in the main window is another one
        }
        if window.selection.target.folder
            || oriel_core::location::archive_location(&window.selection.target.path).is_some()
        {
            return; // folders are not deleted from Quick Look
        }
        window.hold_until = Some(Instant::now() + DELETE_HOLD);
        // SAFETY: plain window timer on our own HWND.
        unsafe {
            SetTimer(
                window.hwnd,
                TIMER_HOLD,
                DELETE_HOLD.as_millis() as u32,
                None,
            );
        }
        record(
            &self.diag,
            "quicklook_delete",
            &[("permanent", if permanent { "true" } else { "false" })],
        );
        self.with_pane(|p, ctx| p.delete_selection(ctx, permanent));
    }

    pub(in crate::window) fn quick_look_saved(&mut self) {
        let Some(window) = self.win.quick_look.as_mut() else {
            return;
        };
        if window.saved().is_some() {
            window.load(
                self.win.services.shell.preview_assets(),
                self.settings.bool_value("ShowHexPreview").unwrap_or(false),
                Instant::now(),
            );
        }
    }

    pub(in crate::window) fn quick_look_hold_expired(&mut self) {
        if let Some(window) = self.win.quick_look.as_mut() {
            window.release_hold();
        }
        self.sync_quick_look();
    }

    /// Owner for the delete confirmation while Quick Look is open.
    pub(in crate::window) fn quick_look_owner(&self) -> Option<HWND> {
        self.win
            .quick_look
            .as_ref()
            .filter(|w| !w.closing && w.selection.source.is_main_window())
            .map(|w| w.hwnd)
    }
}

fn save_rotated(path: &Path, turns: u8, method: RotationSave) -> Outcome {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > ROTATE_MAX_BYTES {
        return Err("file too large".into());
    }
    if meta.permissions().readonly() {
        return Err("read-only file".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let name = path
        .file_name()
        .ok_or("no file name")?
        .to_string_lossy()
        .into_owned();
    let temp = path.with_file_name(format!("{name}.oriel-rotate-{}.tmp", std::process::id()));
    // A stale temp of ours (crash mid-save) would block `create_new`.
    let _ = std::fs::remove_file(&temp);
    let written = match method {
        RotationSave::ExifOrientation => {
            oriel_preview::exif::rotate_jpeg(&bytes, Rotation::new(turns))
                .map_err(|e| format!("{e:?}"))
                .and_then(|out| write_new(&temp, &out))
        }
        RotationSave::LosslessReencode => {
            oriel_shell::rotate::reencode_rotated(&bytes, turns, &temp).map_err(|e| e.to_string())
        }
        RotationSave::Hidden => Err("format cannot be saved".into()),
    };
    let result = written
        .and_then(|()| match std::fs::metadata(&temp) {
            Ok(m) if m.len() > 0 => Ok(()),
            _ => Err("empty output".into()),
        })
        .and_then(|()| oriel_shell::rotate::replace(path, &temp).map_err(|e| e.to_string()));
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

fn write_new(path: &Path, bytes: &[u8]) -> Outcome {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())
}
