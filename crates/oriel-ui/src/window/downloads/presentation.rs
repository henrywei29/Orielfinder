//! What a download shows and which buttons it has. The panel in the main window and the
//! bubble of the browser extension both use these rules.

use super::direct::{Action, BrowserFile, Row};
use crate::strings::{file_size, speed, Strings};
use oriel_core::catalogue::Key;
use oriel_downloader::{Failure, Phase};

const GLYPH_CANCEL: u16 = 0xe711;

/// How far a download has come.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Stage {
    Working,
    /// Downloaded, or handed to another download program.
    Finished,
    /// It does not go on unless the user does something.
    Failed,
}

pub(crate) fn stage(row: &Row) -> Stage {
    if external_issue(row).is_some() {
        return Stage::Failed;
    }
    match row.phase {
        Phase::Failed(_) => Stage::Failed,
        Phase::Complete | Phase::HandedOff { .. } => Stage::Finished,
        _ => Stage::Working,
    }
}

pub(crate) fn primary(phase: Phase) -> Option<Action> {
    match phase {
        Phase::Failed(Failure::Expired) => Some(Action::Replace),
        Phase::Failed(Failure::Changed) => Some(Action::Restart),
        Phase::Failed(_) | Phase::Paused => Some(Action::Resume),
        Phase::Downloading | Phase::RetryAt(_) => Some(Action::Pause),
        _ => None,
    }
}

pub(crate) fn external_issue(row: &Row) -> Option<Failure> {
    row.backend_wait.or(match row.phase {
        Phase::Failed(
            reason @ (Failure::ExternalUnavailable
            | Failure::ExternalAuthentication
            | Failure::ExternalUncertain),
        ) => Some(reason),
        Phase::Failed(Failure::Missing) if !row.capabilities.progress => Some(Failure::Missing),
        _ => None,
    })
}

pub(crate) fn failure(f: Failure, row: &Row, s: &Strings) -> String {
    let key = match f {
        Failure::Expired => Key::Downloader_Expired,
        Failure::Changed => Key::Downloader_Changed,
        Failure::DiskFull => Key::Downloads_Space,
        Failure::Denied => Key::Op_ArchivePermissionDenied,
        Failure::AttachmentBlocked => Key::Downloader_AttachmentBlocked,
        Failure::Network => Key::Settings_UpdateErrNetwork,
        Failure::Missing => Key::Downloads_Absent,
        Failure::Browser => Key::Downloader_Browser,
        Failure::ClickAgain => Key::Downloader_ClickAgain,
        Failure::Io => Key::Downloads_Write,
        Failure::Stale => Key::Downloads_Source,
        Failure::Response => Key::Downloader_Response,
        Failure::Http(code) => return format!("HTTP {code}"),
        Failure::Retry(_) => Key::Downloads_Waiting,
        Failure::Stopped => Key::Downloads_Cancelled,
        Failure::ExternalUnavailable => return s.fmt(Key::Downloader_NotRunning, &[&row.backend]),
        Failure::ExternalAuthentication => Key::Downloader_WrongSecret,
        Failure::ExternalUncertain => return s.fmt(Key::Downloader_Uncertain, &[&row.backend]),
    };
    s.t(key).into()
}

fn size_text(row: &Row) -> String {
    let mut text = file_size(row.bytes);
    if let Some(total) = row.total {
        text.push_str(" / ");
        text.push_str(&file_size(total));
    }
    text
}

pub(crate) fn status(row: &Row, s: &Strings) -> String {
    if let Some(reason) = external_issue(row) {
        return if reason == Failure::Missing {
            s.t(Key::Downloader_ProgramMissing).into()
        } else {
            failure(reason, row, s)
        };
    }
    let mut text = size_text(row);
    match row.phase {
        Phase::Failed(reason) => failure(reason, row, s),
        Phase::Paused => format!("{} · {text}", s.t(Key::Downloads_Paused)),
        Phase::Complete => format!("{} · {text}", s.t(Key::Downloads_Done)),
        Phase::RetryAt(_) => format!("{} · {text}", s.t(Key::Downloads_Waiting)),
        Phase::Cancelling => s.t(Key::Downloads_Cancelled).into(),
        Phase::Queued => s.t(Key::Downloads_Waiting).into(),
        Phase::HandedOff { likely_complete } => {
            let handed = s.fmt(Key::Downloader_HandedOff, &[&row.backend]);
            let note = if row.file_not_found {
                Some(Key::Downloader_FileNotFound)
            } else {
                likely_complete.then_some(Key::Downloader_LikelyComplete)
            };
            match note {
                Some(key) => format!("{handed} · {}", s.t(key)),
                None => handed,
            }
        }
        Phase::WaitingForBrowser => s.t(Key::Downloader_BrowserWait).into(),
        Phase::Downloading => {
            if row.speed > 0. {
                text.push_str(" · ");
                text.push_str(&speed(row.speed));
                if let Some(total) = row.total.filter(|n| *n > row.bytes) {
                    text.push_str(" · ");
                    text.push_str(&s.remaining((total - row.bytes) as f64 / row.speed));
                }
            }
            text
        }
    }
}

/// The one action that brings this download forward, if there is one now.
fn main_action(row: &Row) -> Option<Action> {
    if row.action_pending || row.form {
        return None;
    }
    match external_issue(row) {
        // Resubmitting an uncertain handoff could start a second download.
        Some(Failure::ExternalUncertain) => return None,
        Some(_) => return Some(Action::Resume),
        None => {}
    }
    if matches!(row.phase, Phase::HandedOff { .. }) && !row.handoff_receipt {
        return Some(Action::ConfirmComplete);
    }
    primary(row.phase).filter(|action| match action {
        Action::Pause => row.capabilities.pause,
        Action::Resume if row.phase == Phase::Paused => row.capabilities.resume,
        _ => true,
    })
}

fn can_cancel(row: &Row) -> bool {
    !row.action_pending
        && (row.capabilities.cancel || row.phase == Phase::Queued)
        && !matches!(row.phase, Phase::Complete | Phase::Cancelling)
}

/// The glyph is 0 for a button with text.
pub(crate) fn buttons<'a>(
    row: &Row,
    s: &'a Strings,
) -> impl Iterator<Item = (Action, &'a str, u16)> {
    let external_issue = external_issue(row).is_some();
    [
        (row.phase != Phase::Queued)
            .then(|| (Action::Folder, s.t(Key::Label_OpenContainingFolder), 0xe8b7)),
        can_cancel(row).then(|| (Action::Cancel, s.panel_cancel(), GLYPH_CANCEL)),
        main_action(row).map(|action| {
            let (label, icon) = match action {
                Action::Pause => (s.panel_pause(), 0xe769),
                Action::Replace => (s.t(Key::Downloader_Replace), 0),
                Action::ConfirmComplete => (s.t(Key::Downloader_MarkDone), 0),
                Action::Resume if row.phase == Phase::Paused && !external_issue => {
                    (s.panel_resume(), 0xe768)
                }
                _ => (s.t(Key::Retry), 0xe72c),
            };
            (action, label, icon)
        }),
        (external_issue && !row.action_pending)
            .then(|| (Action::UseBuiltIn, s.t(Key::Downloader_UseBuiltIn), 0)),
    ]
    .into_iter()
    .flatten()
}

/// Nothing is known about the file yet, so there is nothing to show but that it waits.
pub(crate) fn is_just_started(row: &Row) -> bool {
    let nothing_yet = row.bytes == 0 && row.speed == 0. && row.total.is_none();
    row.phase == Phase::Queued || (row.phase == Phase::Downloading && nothing_yet)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BubbleAction {
    Download(Action),
    Open,
}

impl BubbleAction {
    /// What the browser extension calls it.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Download(action) => match action {
                Action::Pause => "pause",
                Action::Resume => "resume",
                Action::Cancel => "cancel",
                Action::Replace => "replace",
                Action::Restart => "restart",
                Action::Folder => "folder",
                Action::ConfirmComplete => "confirm",
                Action::UseBuiltIn => "builtin",
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct BubbleButton {
    pub action: BubbleAction,
    pub label: &'static str,
    /// `None` for a button with text.
    pub glyph: Option<u16>,
}

/// From left to right.
pub(crate) fn bubble_buttons(row: &Row, s: &'static Strings) -> Vec<BubbleButton> {
    if row.action_pending || row.phase == Phase::Cancelling {
        return Vec::new();
    }
    let icon = |action, label, glyph| BubbleButton {
        action,
        label,
        glyph: Some(glyph),
    };
    let cancel = can_cancel(row).then(|| {
        icon(
            BubbleAction::Download(Action::Cancel),
            s.panel_cancel(),
            GLYPH_CANCEL,
        )
    });
    let folder = || {
        icon(
            BubbleAction::Download(Action::Folder),
            s.t(Key::Label_OpenContainingFolder),
            0xe838,
        )
    };
    match stage(row) {
        Stage::Working => pause_or_resume(row, s).into_iter().chain(cancel).collect(),
        Stage::Finished => {
            // Where another program puts the file is not known. And a file that was there
            // before is the one that the user is looking at.
            let is_new = !matches!(row.browser_file, Some(BrowserFile::AlreadyThere { .. }));
            let open = (row.phase == Phase::Complete && is_new)
                .then(|| icon(BubbleAction::Open, s.t(Key::Open), 0xe8e5));
            open.into_iter().chain([folder()]).collect()
        }
        Stage::Failed => {
            if row.form {
                return [folder()].into_iter().chain(cancel).collect();
            }
            let again = main_action(row).map(|action| BubbleButton {
                action: BubbleAction::Download(action),
                label: match action {
                    Action::Replace => s.t(Key::Downloader_Replace),
                    _ => s.t(Key::Retry),
                },
                glyph: None,
            });
            again.into_iter().chain(cancel).collect()
        }
    }
}

fn pause_or_resume(row: &Row, s: &'static Strings) -> Option<BubbleButton> {
    let action = match row.phase {
        // Waiting already looks like a pause, so the user can only shorten it.
        Phase::RetryAt(_) => row.capabilities.resume.then_some(Action::Resume),
        _ if is_just_started(row) => None,
        _ => main_action(row),
    }?;
    let (label, glyph) = match action {
        Action::Pause => (s.panel_pause(), 0xe769),
        _ => (s.panel_resume(), 0xe768),
    };
    Some(BubbleButton {
        action: BubbleAction::Download(action),
        label,
        glyph: Some(glyph),
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Tone {
    Plain,
    Good,
    Bad,
}

pub(crate) fn file_missing(s: &Strings) -> &str {
    s.t(Key::Downloader_FileMissing)
}

/// The second line of a row in the bubble: how it stands in color, then the size.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BubbleDetail {
    pub text: String,
    pub tone: Tone,
    pub size: Option<String>,
}

pub(crate) fn bubble_detail(row: &Row, s: &Strings) -> BubbleDetail {
    let file_size = || file_size(row.total.unwrap_or(row.bytes));
    if let Some(BrowserFile::AlreadyThere { in_downloads }) = row.browser_file {
        let folder = if in_downloads {
            s.t(Key::KnownFolder_Downloads).into()
        } else {
            // The root of a drive has no name.
            let name = row.folder.file_name().unwrap_or(row.folder.as_os_str());
            name.to_string_lossy()
        };
        return BubbleDetail {
            text: s.fmt(Key::Downloader_AlreadyThere, &[&folder]),
            tone: Tone::Plain,
            size: None,
        };
    }
    let stage = stage(row);
    let (text, size) = match stage {
        Stage::Failed => {
            let known_size = row.bytes > 0 || row.total.is_some();
            // Some of the reasons are sentences, but here the size follows on the same line.
            let reason = status(row, s);
            let reason = reason.trim_end_matches(['.', '。']);
            (reason.into(), known_size.then(|| size_text(row)))
        }
        Stage::Finished if row.phase == Phase::Complete => {
            (s.t(Key::Downloader_Downloaded).into(), Some(file_size()))
        }
        Stage::Working if is_just_started(row) => (s.t(Key::Downloads_Waiting).into(), None),
        _ => (status(row, s), None),
    };
    let tone = match stage {
        Stage::Working => Tone::Plain,
        Stage::Finished => Tone::Good,
        Stage::Failed => Tone::Bad,
    };
    BubbleDetail { text, tone, size }
}

/// How much of the progress bar is filled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Progress {
    Part(f32),
    UnknownSize,
}

/// `None` if the bubble shows no bar for this download.
pub(crate) fn bubble_progress(row: &Row) -> Option<Progress> {
    let has_bar = matches!(
        row.phase,
        Phase::Downloading | Phase::Paused | Phase::RetryAt(_) | Phase::WaitingForBrowser
    );
    if !has_bar
        || !row.capabilities.progress
        || stage(row) != Stage::Working
        || is_just_started(row)
    {
        return None;
    }
    Some(match row.total {
        None if row.phase == Phase::Downloading => Progress::UnknownSize,
        total => {
            let part = total.map_or(0., |total| row.bytes as f64 / total.max(1) as f64);
            Progress::Part(part.min(1.) as f32)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::language::Lang;

    const PAUSE: BubbleAction = BubbleAction::Download(Action::Pause);
    const RESUME: BubbleAction = BubbleAction::Download(Action::Resume);
    const CANCEL: BubbleAction = BubbleAction::Download(Action::Cancel);
    const FOLDER: BubbleAction = BubbleAction::Download(Action::Folder);
    const HANDED_OFF: Phase = Phase::HandedOff {
        likely_complete: false,
    };

    fn row(phase: Phase) -> Row {
        Row::sample(1, phase)
    }

    fn just_started() -> Row {
        Row {
            bytes: 0,
            total: None,
            speed: 0.,
            ..row(Phase::Downloading)
        }
    }

    fn strings() -> &'static Strings {
        crate::strings::for_language(Lang::ZhHans)
    }

    fn actions(row: &Row) -> Vec<BubbleAction> {
        let buttons = bubble_buttons(row, strings());
        buttons.iter().map(|button| button.action).collect()
    }

    #[test]
    fn the_bubble_has_the_buttons_that_fit_each_phase() {
        use BubbleAction::{Download, Open};
        let failed = |reason| row(Phase::Failed(reason));
        for (row, expected) in [
            (row(Phase::Queued), vec![CANCEL]),
            (just_started(), vec![CANCEL]),
            (row(Phase::Downloading), vec![PAUSE, CANCEL]),
            (row(Phase::Paused), vec![RESUME, CANCEL]),
            (row(Phase::RetryAt(100)), vec![RESUME, CANCEL]),
            (row(Phase::WaitingForBrowser), vec![CANCEL]),
            (row(Phase::Cancelling), vec![]),
            (row(Phase::Complete), vec![Open, FOLDER]),
            (row(HANDED_OFF), vec![FOLDER]),
            (failed(Failure::Network), vec![RESUME, CANCEL]),
            (
                failed(Failure::Expired),
                vec![Download(Action::Replace), CANCEL],
            ),
            (
                failed(Failure::Changed),
                vec![Download(Action::Restart), CANCEL],
            ),
            (failed(Failure::ExternalUnavailable), vec![RESUME, CANCEL]),
            (failed(Failure::ExternalUncertain), vec![CANCEL]),
        ] {
            assert_eq!(actions(&row), expected, "{:?}", row.phase);
        }
    }

    #[test]
    fn the_bubble_offers_nothing_that_the_download_program_cannot_do() {
        for phase in [Phase::Downloading, Phase::Paused, Phase::RetryAt(100)] {
            let mut row = row(phase);
            row.capabilities.pause = false;
            row.capabilities.resume = false;
            assert_eq!(actions(&row), [CANCEL], "{phase:?}");
            row.capabilities.cancel = false;
            assert_eq!(actions(&row), [], "{phase:?}");
        }
    }

    #[test]
    fn failed_forms_only_offer_folder_and_cancel() {
        for reason in [
            Failure::ClickAgain,
            Failure::DiskFull,
            Failure::Denied,
            Failure::AttachmentBlocked,
            Failure::Expired,
            Failure::Changed,
        ] {
            let mut row = row(Phase::Failed(reason));
            row.form = true;
            row.capabilities.pause = false;
            row.capabilities.resume = false;
            let panel: Vec<_> = buttons(&row, strings())
                .map(|(action, ..)| action)
                .collect();
            assert_eq!(panel, [Action::Folder, Action::Cancel], "{reason:?}");
            assert_eq!(actions(&row), [FOLDER, CANCEL], "{reason:?}");
        }
    }

    #[test]
    fn a_row_has_no_buttons_while_an_action_runs() {
        for phase in [
            Phase::Downloading,
            Phase::Paused,
            Phase::Failed(Failure::Network),
            HANDED_OFF,
        ] {
            let mut row = row(phase);
            row.action_pending = true;
            assert_eq!(actions(&row), [], "{phase:?}");
        }
    }

    #[test]
    fn the_bubble_tells_how_a_download_stands() {
        let detail = |row: &Row| {
            let detail = bubble_detail(row, strings());
            (detail.text, detail.tone, detail.size)
        };
        assert_eq!(
            detail(&row(Phase::Complete)),
            ("已下载".into(), Tone::Good, Some("500 B".into()))
        );
        let failed = row(Phase::Failed(Failure::Http(404)));
        assert_eq!(
            detail(&failed),
            ("HTTP 404".into(), Tone::Bad, Some("100 B / 500 B".into()))
        );
        assert_eq!(
            detail(&just_started()),
            ("等待中".into(), Tone::Plain, None)
        );
    }

    #[test]
    fn a_file_that_was_there_before_is_not_called_downloaded() {
        let file = |file, folder: &str| {
            let name = "Atlas.pdf".into();
            Row::of_browser(file, folder.into(), name, None)
        };
        for (in_downloads, folder, text) in [
            (true, r"D:\Inbox", "已在「下载」文件夹里"),
            (false, r"D:\Inbox", "已在「Inbox」文件夹里"),
            (false, r"D:\", r"已在「D:\」文件夹里"),
        ] {
            let row = file(BrowserFile::AlreadyThere { in_downloads }, folder);
            let detail = bubble_detail(&row, strings());
            assert_eq!(detail.text, text);
            assert_eq!((detail.tone, detail.size), (Tone::Plain, None));
            assert_eq!(actions(&row), [FOLDER]);
        }
        let finished = file(BrowserFile::Finished, r"D:\Inbox");
        assert_eq!(bubble_detail(&finished, strings()).text, "已下载");
        assert_eq!(actions(&finished)[0], BubbleAction::Open);
    }

    #[test]
    fn the_bubble_has_a_bar_only_where_something_moves_or_waits() {
        for phase in [
            Phase::Downloading,
            Phase::Paused,
            Phase::RetryAt(100),
            Phase::WaitingForBrowser,
        ] {
            let progress = bubble_progress(&row(phase));
            assert_eq!(progress, Some(Progress::Part(0.2)), "{phase:?}");
        }
        for phase in [
            Phase::Queued,
            Phase::Complete,
            HANDED_OFF,
            Phase::Failed(Failure::Network),
        ] {
            assert_eq!(bubble_progress(&row(phase)), None, "{phase:?}");
        }
        assert_eq!(bubble_progress(&just_started()), None);

        let mut unknown_size = row(Phase::Downloading);
        unknown_size.total = None;
        assert_eq!(bubble_progress(&unknown_size), Some(Progress::UnknownSize));

        let mut no_progress = row(Phase::Downloading);
        no_progress.capabilities.progress = false;
        assert_eq!(bubble_progress(&no_progress), None);
    }
}
