//! The bubble under the icon of the browser extension: which downloads it lists, what its
//! buttons do, and what the icon tells while the bubble is closed. The extension asks for all
//! of it through `browser`. It only draws, so everything that needs words is decided here.

use super::{
    direct::{self, Action, Command, Row},
    presentation::{
        self, bubble_buttons, bubble_detail, bubble_progress, BubbleAction, BubbleDetail, Progress,
        Stage, Tone,
    },
};
use crate::{
    pane::{
        progress::download_file,
        shell::{local_open, LocalOpen},
    },
    strings::Strings,
    window::{
        hub::{self, Delivery, Forward},
        search_window::show_in_folder,
    },
};
use oriel_core::{
    json::{json, Value},
    settings::is_network_folder,
};
use oriel_downloader::Phase;
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

const MOST_ROWS: usize = 20;
const SHORTEST_WAIT: Duration = Duration::from_secs(1);
/// The browser stops an extension that has been idle for half a minute.
const LONGEST_WAIT: Duration = Duration::from_secs(20);
/// While something moves whose end is not known.
const USUAL_WAIT: Duration = Duration::from_secs(5);
/// An open bubble asks every second.
const BUBBLE_IS_OPEN: Duration = Duration::from_secs(3);
/// Longer than the extension ever waits before it asks again.
const LINGER: Duration = Duration::from_secs(25);

pub(super) static WATCH: Mutex<Watch> = Mutex::new(Watch::new());

/// What the user has already seen in the bubble.
pub(super) struct Watch {
    seen: Option<HashMap<u64, Stage>>,
    asked_at: Option<Instant>,
}

impl Watch {
    pub const fn new() -> Self {
        Self {
            seen: None,
            asked_at: None,
        }
    }

    fn see(&mut self, rows: &[Row], now: Instant) {
        self.asked_at = Some(now);
        self.seen = Some(
            rows.iter()
                .map(|row| (row.id, presentation::stage(row)))
                .collect(),
        );
    }

    fn has_seen(&self, id: u64, stage: Stage) -> bool {
        let seen = self.seen.as_ref().and_then(|seen| seen.get(&id));
        seen == Some(&stage)
    }

    /// How the downloads ended that the user has not looked at since. Failures count more.
    fn news(&self, rows: &[Row]) -> Option<&'static str> {
        let has_news = |stage| {
            rows.iter().any(|row| {
                presentation::stage(row) == stage
                    && !row.from_last_run
                    && !self.has_seen(row.id, stage)
            })
        };
        if has_news(Stage::Failed) {
            Some("failed")
        } else if has_news(Stage::Finished) {
            Some("done")
        } else {
            None
        }
    }

    fn is_bubble_open(&self, now: Instant) -> bool {
        self.asked_at
            .is_some_and(|asked_at| now < asked_at + BUBBLE_IS_OPEN)
    }
}

pub(super) fn is_open(now: Instant) -> bool {
    WATCH.lock().unwrap().is_bubble_open(now)
}

/// Without a window and without the tray, the program ends with its last download. It stays a
/// little longer, so that the extension can still ask how that download ended.
#[derive(Default)]
pub(super) struct Linger {
    last_work: Option<Instant>,
}

impl Linger {
    pub fn stays(&mut self, now: Instant, is_working: bool, is_bubble_open: bool) -> bool {
        if is_working {
            self.last_work = Some(now);
        }
        let has_just_ended = self
            .last_work
            .is_some_and(|last_work| now < last_work + LINGER);
        has_just_ended || is_bubble_open
    }
}

/// Everything for the open bubble. `rows` come with the oldest first.
pub(super) fn recent(
    watch: &Mutex<Watch>,
    mut rows: Vec<Row>,
    s: &'static Strings,
    now: Instant,
) -> Value {
    rows.retain(is_listed);
    watch.lock().unwrap().see(&rows, now);
    let feed = super::current();
    let list: Vec<Value> = newest_first(&rows)
        .into_iter()
        .map(|row| describe_row(row, &feed.tasks, s, |path| fs::metadata(path)))
        .collect();
    json!({
        "status": "ok",
        "rows": list,
        "working": working(&rows),
        "next": next_wait(&rows),
    })
}

fn describe_row(
    row: &Row,
    tasks: &[oriel_downloads::Snapshot],
    s: &'static Strings,
    read_metadata: impl FnOnce(&Path) -> io::Result<fs::Metadata>,
) -> Value {
    let (path, can_drag) = match drag_file(row, tasks) {
        Some(path) => (path, true),
        None if row.can_drag_download() => (file_of(row, tasks), false),
        None => return describe(row, false, false, s),
    };
    let status = file_status(&path, read_metadata);
    describe(
        row,
        status == FileStatus::Missing,
        can_drag && status == FileStatus::Available,
        s,
    )
}

/// What the icon tells while the bubble is closed. It names no file.
pub(super) fn progress(watch: &Mutex<Watch>, mut rows: Vec<Row>) -> Value {
    rows.retain(is_listed);
    json!({
        "status": "ok",
        "working": working(&rows),
        "news": watch.lock().unwrap().news(&rows),
        "next": next_wait(&rows),
    })
}

/// A cancelled download is gone for the user, even if the queue still cleans up.
fn is_listed(row: &Row) -> bool {
    row.phase != Phase::Cancelling
}

/// What is still going on is always in the list, however old it is.
fn newest_first(rows: &[Row]) -> Vec<&Row> {
    let is_working = |row: &&Row| presentation::stage(row) == Stage::Working;
    let mut places_for_others =
        MOST_ROWS.saturating_sub(rows.iter().filter(|row| is_working(row)).count());
    let mut list = Vec::new();
    for row in rows.iter().rev() {
        if !is_working(&row) {
            if places_for_others == 0 {
                continue;
            }
            places_for_others -= 1;
        }
        list.push(row);
    }
    list
}

/// It goes on by itself, so the icon has to follow it.
fn is_moving(row: &Row) -> bool {
    matches!(
        row.phase,
        Phase::Queued | Phase::Downloading | Phase::RetryAt(_)
    )
}

fn working(rows: &[Row]) -> usize {
    rows.iter().filter(|row| is_moving(row)).count()
}

/// In how many milliseconds the extension should ask again. `None` if nothing goes on.
fn next_wait(rows: &[Row]) -> Option<u64> {
    let until_the_end = |row: &Row| match row.total {
        Some(total) if row.speed > 0. => {
            let seconds = total.saturating_sub(row.bytes) as f64 / row.speed;
            Duration::try_from_secs_f64(seconds).unwrap_or(LONGEST_WAIT)
        }
        _ => USUAL_WAIT,
    };
    let soonest = rows
        .iter()
        .filter(|row| is_moving(row))
        .map(until_the_end)
        .min()?;
    Some(soonest.clamp(SHORTEST_WAIT, LONGEST_WAIT).as_millis() as u64)
}

fn describe(row: &Row, file_is_missing: bool, drag: bool, s: &'static Strings) -> Value {
    // The numbers have more digits than the extension can count with.
    let id = row.id.to_string();
    if file_is_missing {
        let text = presentation::file_missing(s);
        return json!({"id": id, "name": row.name, "text": text, "tone": "plain", "gone": true, "buttons": []});
    }
    let BubbleDetail { text, tone, size } = bubble_detail(row, s);
    let tone = match tone {
        Tone::Plain => "plain",
        Tone::Good => "good",
        Tone::Bad => "bad",
    };
    let bar = bubble_progress(row).map(|progress| match progress {
        Progress::Part(part) => json!(part),
        Progress::UnknownSize => json!("unknown"),
    });
    let buttons: Vec<Value> = bubble_buttons(row, s)
        .into_iter()
        .map(|button| {
            let icon = button
                .glyph
                .and_then(|glyph| char::from_u32(glyph.into()))
                .map(String::from);
            json!({"action": button.action.name(), "label": button.label, "icon": icon})
        })
        .collect();
    let mut description = json!({
        "id": id,
        "name": row.name,
        "text": text,
        "tone": tone,
        "size": size,
        "bar": bar,
        "buttons": buttons,
    });
    if drag {
        description["drag"] = json!(true);
    }
    description
}

#[derive(PartialEq, Eq)]
pub(super) enum FileStatus {
    Available,
    Missing,
    Unavailable,
}

/// The bubble refreshes every second. The drag worker checks network files before starting OLE.
pub(super) fn file_status(
    path: &Path,
    read_metadata: impl FnOnce(&Path) -> io::Result<fs::Metadata>,
) -> FileStatus {
    if is_network_folder(path) {
        return FileStatus::Available;
    }
    match read_metadata(path) {
        Ok(metadata) if metadata.is_file() => FileStatus::Available,
        Err(err) if err.kind() == io::ErrorKind::NotFound => FileStatus::Missing,
        _ => FileStatus::Unavailable,
    }
}

/// The bubble's advertised capability and its drag request use the same download state.
pub(super) fn drag_file(row: &Row, tasks: &[oriel_downloads::Snapshot]) -> Option<PathBuf> {
    if !row.can_drag_download()
        || row
            .organized(tasks)
            .is_some_and(|task| !crate::pane::progress::download_copy_done(task))
    {
        return None;
    }
    Some(file_of(row, tasks))
}

/// The button of this name that the download has now. The bubble may show an older state.
pub(super) fn offered(row: &Row, action: &str, s: &'static Strings) -> Option<BubbleAction> {
    let mut buttons = bubble_buttons(row, s).into_iter();
    buttons
        .find(|button| button.action.name() == action)
        .map(|button| button.action)
}

/// Whatever needs a main window is passed on to the one that was used last, even if it is
/// in the tray.
pub(super) fn run(row: &Row, action: BubbleAction) {
    match action {
        BubbleAction::Open => open_file(row),
        BubbleAction::Download(Action::Folder) => {
            let file = file_of(row, &super::current().tasks);
            if file.exists() {
                show_in_folder(&file);
            } else {
                hub::open_in_main(row.folder.clone());
            }
        }
        // The user has to enter an address or to answer a question.
        BubbleAction::Download(action @ (Action::Replace | Action::Restart)) => {
            forward(Forward::DownloadAction {
                id: row.id,
                action,
                folder: row.folder.clone(),
            });
        }
        BubbleAction::Download(action) => super::dispatch(Command::Control(row.id, action)),
    }
}

fn open_file(row: &Row) {
    let file = file_of(row, &super::current().tasks);
    if !file.is_file() {
        return;
    }
    match local_open(&file) {
        LocalOpen::Folder(archive) => hub::open_in_main(archive),
        LocalOpen::Shortcut | LocalOpen::Program => forward(Forward::OpenDownloadedFile(file)),
    }
}

/// The rules for websites may have moved the file since it was downloaded.
pub(super) fn file_of(row: &Row, tasks: &[oriel_downloads::Snapshot]) -> PathBuf {
    row.organized(tasks)
        .map_or_else(|| row.folder.join(&row.name), download_file)
}

fn forward(forward: Forward) {
    hub::submit_now(Delivery {
        forward,
        foreground: None,
        received: Instant::now(),
    });
}

/// All downloads of this program and of the browser, the oldest first.
pub(super) fn all_rows() -> Vec<Row> {
    super::browser_files::merge(&direct::rows())
}

#[cfg(test)]
mod tests;
