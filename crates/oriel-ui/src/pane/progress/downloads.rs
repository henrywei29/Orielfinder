use super::*;
mod transfers;
use crate::window::downloads::Feed;
use oriel_core::catalogue::Key;
use oriel_downloads::{Action, Destination, FileId, Issue, Phase, Snapshot};
use std::{path::PathBuf, sync::Arc};

const LINE: f32 = 58.;
type Rect = [f32; 4];

#[derive(Default)]
pub(super) struct Downloads {
    feed: Arc<Feed>,
    transfers: transfers::Transfers,
    pinned: bool,
    hidden: bool,
    next: u32,
    parts: Vec<Part>,
}

pub(crate) struct Part {
    pub rect: Rect,
    pub hit: Option<Hit>,
    pub name: String,
    pub index: u32,
    glyph: Option<u16>,
    layout: Option<TextLayout>,
    bar: Option<f32>,
    strong: bool,
    danger: bool,
    pub(super) indeterminate: bool,
    paused: bool,
    pub(crate) accessible: Option<String>,
}

impl Part {
    fn new(rect: Rect, hit: Option<Hit>, name: String) -> Self {
        Self {
            rect,
            hit,
            name,
            index: 0,
            glyph: None,
            layout: None,
            bar: None,
            strong: false,
            danger: false,
            indeterminate: false,
            paused: false,
            accessible: None,
        }
    }
    pub(crate) fn is_icon(&self) -> bool {
        self.glyph.is_some()
    }
    pub(crate) fn action(&self) -> Option<Hit> {
        self.hit
            .filter(|hit| !matches!(hit, Hit::Mark(..) | Hit::TransferFile(_)))
    }

    fn icon(rect: Rect, hit: Hit, name: &str, glyph: u16) -> Self {
        Self {
            glyph: Some(glyph),
            ..Self::new(rect, Some(hit), name.into())
        }
    }
}

fn issue_key(issue: Issue) -> Key {
    match issue {
        Issue::Busy => Key::Downloads_Busy,
        Issue::Disconnected => Key::Downloads_Offline,
        Issue::WrongVolume | Issue::UnknownVolume | Issue::AmbiguousVolume => Key::Downloads_Drive,
        Issue::Folder => Key::Downloads_Folder,
        Issue::SourceChanged => Key::Downloads_Source,
        Issue::NoSpace => Key::Downloads_Space,
        Issue::Copy | Issue::Cleanup => Key::Downloads_Write,
        Issue::Unmarked => Key::Downloads_Unmarked,
        Issue::Verification => Key::Downloads_Verify,
        Issue::Restore => Key::Downloads_Restore,
        Issue::Recycle => Key::Downloads_Recycle,
        Issue::ChangedCopy => Key::Downloads_Changed,
        Issue::Journal => Key::Downloads_Storage,
    }
}

fn status(p: &Destination, retained: Option<Issue>, s: &Strings) -> String {
    let key = match p.phase {
        Phase::Waiting => Key::Downloads_Waiting,
        Phase::Copying => Key::Downloads_Copy,
        Phase::Paused => Key::Downloads_Paused,
        Phase::Done => Key::Downloads_Done,
        Phase::Offline => Key::Downloads_Offline,
        Phase::Failed => Key::Downloads_Failed,
        Phase::Cancelled => Key::Downloads_Cancelled,
        Phase::Kept => Key::Downloads_Kept,
        Phase::Returned => Key::Downloads_Returned,
        Phase::Recycling => Key::Downloads_Recycling,
        Phase::Recycled => Key::Downloads_Recycled,
    };
    let mut label = s.t(key).to_string();
    if retained.is_some() {
        label.push_str(" · ");
        label.push_str(s.t(Key::Downloads_Original));
    }
    if let Some(reason) = p
        .issue
        .or(retained)
        .filter(|i| !matches!(i, Issue::Disconnected | Issue::Unmarked))
    {
        label.push_str(" · ");
        label.push_str(s.t(issue_key(reason)));
    }
    label
}

pub(crate) fn file(task: &Snapshot) -> PathBuf {
    if let Some(path) = task.restore.as_ref().and_then(|d| d.path.as_ref()) {
        return path.clone();
    }
    if task.moved {
        if let Some(path) = task.targets.first().and_then(|d| d.path.as_ref()) {
            return path.clone();
        }
    }
    task.original.clone()
}

pub(crate) fn download_copy_done(task: &Snapshot) -> bool {
    task.finished
        && task.targets.iter().chain(&task.restore).all(|place| {
            !matches!(
                place.phase,
                Phase::Failed | Phase::Cancelled | Phase::Recycling | Phase::Recycled
            )
        })
}

fn place(task: &Snapshot, slot: usize) -> Option<&Destination> {
    if slot == task.targets.len() {
        task.restore.as_ref()
    } else {
        task.targets.get(slot)
    }
}

impl Downloads {
    fn visible(&self) -> bool {
        self.pinned || ((self.feed.expanded || self.transfer_height() > 0.) && !self.hidden)
    }
    pub(super) fn height(&self) -> f32 {
        if !self.visible() {
            return 0.;
        }
        let height = self.transfer_height() + self.feed.lines.last().map_or(0., |line| line.bottom);
        if height == 0. {
            LINE
        } else {
            height
        }
    }
    fn row(&mut self, rect: Rect, s: &Strings, i: usize, slot: Option<usize>) {
        let task = &self.feed.tasks[i];
        let [left, top, right, _] = rect;
        let mut x = right - 10.;
        let mut button = |hit, label: &str, glyph| {
            let rect = [x - BUTTON, top + 6., x, top + 6. + BUTTON];
            self.parts.push(Part::icon(rect, hit, label, glyph));
            x -= BUTTON + 2.;
        };
        let Some(slot) = slot else {
            if task.allows(Action::Undo) {
                button(
                    Hit::Download(task.id, None, Action::Undo),
                    s.t(Key::Ui_menu_cmd_11),
                    0xe7a7,
                );
            } else if task.allows(Action::Retry) {
                button(
                    Hit::Download(task.id, None, Action::Retry),
                    s.t(Key::Retry),
                    0xe72c,
                );
            }
            let mut title = Part::new(
                [left + 16., top + 4., x, top + 36.],
                Some(Hit::File(task.id)),
                task.name.to_string_lossy().into_owned(),
            );
            title.strong = true;
            self.parts.push(title);
            return;
        };
        let Some(p) = place(task, slot) else { return };
        button(
            Hit::Folder(task.id, slot),
            s.t(Key::Label_OpenContainingFolder),
            0xe8b7,
        );
        let retained = (slot == 0).then_some(task.retained).flatten();
        if task.restore.is_none() {
            for (action, label, glyph) in [
                (Action::Cancel, s.panel_cancel(), 0xe711),
                (Action::Pause, s.panel_pause(), 0xe769),
                (Action::Resume, s.panel_resume(), 0xe768),
                (Action::Retry, s.t(Key::Retry), 0xe72c),
            ] {
                if p.phase.allows(action)
                    || (action == Action::Retry && retained == Some(Issue::Busy))
                {
                    button(Hit::Download(task.id, Some(slot), action), label, glyph);
                }
            }
        }
        if p.marked == Some(false) || retained == Some(Issue::Unmarked) {
            button(
                Hit::Mark(task.id, slot),
                s.t(Key::Downloads_Unmarked),
                0xe7ba,
            );
        }
        let folder = p
            .path
            .as_ref()
            .and_then(|path| path.parent())
            .unwrap_or(&p.folder);
        self.parts.push(Part::new(
            [left + 20., top, x, top + 24.],
            None,
            folder.display().to_string(),
        ));
        let copying = p.phase == Phase::Copying;
        let fraction = (p.bytes as f64 / task.size.max(1) as f64).min(1.) as f32;
        let mut name = status(p, retained, s);
        if copying {
            name.push_str(&format!("  {:.0}%", fraction * 100.));
        }
        let mut part = Part::new([left + 20., top + 27., right - 16., top + 47.], None, name);
        part.bar = copying.then_some(fraction);
        part.danger = p.phase == Phase::Failed;
        self.parts.push(part);
    }
}

impl Panel {
    pub(crate) fn update_downloads(&mut self, feed: Arc<Feed>, open: bool) {
        if open || !feed.expanded {
            self.downloads.hidden = false;
        }
        if open {
            self.downloads.pinned = true;
            self.scroll = self.rows.len() as f32 * ROW;
        }
        self.downloads.feed = feed;
        self.downloads.index_transfers();
        self.clamp_scroll();
    }
    pub(crate) fn download_parts(&self) -> &[Part] {
        if self.visible() {
            &self.downloads.parts
        } else {
            &[]
        }
    }
    pub(crate) fn download_path(&self, id: FileId, slot: Option<usize>) -> Option<PathBuf> {
        let task = self
            .downloads
            .feed
            .tasks
            .iter()
            .find(|task| task.id == id)?;
        let Some(slot) = slot else {
            return Some(file(task));
        };
        let p = place(task, slot)?;
        Some(
            p.path
                .as_ref()
                .and_then(|path| path.parent())
                .unwrap_or(&p.folder)
                .to_owned(),
        )
    }
    pub(super) fn download_drag_path(&self, hit: Hit) -> Option<PathBuf> {
        match hit {
            Hit::File(id) => {
                let task = self
                    .downloads
                    .feed
                    .tasks
                    .iter()
                    .find(|task| task.id == id)?;
                download_copy_done(task)
                    .then(|| self.download_path(id, None))
                    .flatten()
            }
            Hit::TransferFile(id) => self.transfer_drag_path(id),
            _ => None,
        }
    }
    pub(crate) fn close_downloads(&mut self) {
        self.downloads.pinned = false;
        self.downloads.hidden = true;
        self.scroll = 0.;
        self.downloads.parts.clear();
    }

    pub(super) fn prepare_downloads(
        &mut self,
        engine: &TextEngine,
        s: &Strings,
    ) -> windows::core::Result<()> {
        let Some(card) = self.rect() else {
            return Ok(());
        };
        let start = self.row_top(card, self.rows.len());
        let [left, top, right, bottom] = card;
        let end = if self.downloads.visible() {
            right - 42.
        } else if self.show_cancel_all() {
            // Keep the existing file-only Cancel All target at the right edge.
            self.cancel_all_rect(card)[0] - 4.
        } else {
            right - 10.
        };
        let d = &mut self.downloads;
        let mut old = std::mem::take(&mut d.parts);
        d.parts.push(Part::icon(
            [end - 28., top + 4., end, top + 32.],
            Hit::AddDownload,
            s.t(Key::Downloader_Link),
            0xe710,
        ));
        if d.visible() {
            d.parts.push(Part::icon(
                [right - 38., top + 4., right - 10., top + 32.],
                Hit::CloseDownloads,
                s.t(Key::Icon_Close),
                0xe711,
            ));
            d.prepare_transfers(card, start, s);
            let start = start + d.transfer_height();
            if d.feed.lines.is_empty() && d.transfer_height() == 0. {
                d.parts.push(Part::new(
                    [left + 16., start, right - 12., start + LINE],
                    None,
                    s.t(d.feed.problem.unwrap_or(Key::Downloads_Empty)).into(),
                ));
            }
            let first = d
                .feed
                .lines
                .partition_point(|line| start + line.bottom <= top + HEADER);
            for n in first..d.feed.lines.len() {
                let line = d.feed.lines[n];
                if start + line.top >= bottom {
                    break;
                }
                d.row(
                    [left, start + line.top, right, start + line.bottom],
                    s,
                    line.task,
                    line.slot,
                );
            }
        }
        for part in &mut d.parts {
            let previous = old.iter_mut().find(|item| {
                item.index != 0
                    && item.hit == part.hit
                    && (part.hit.is_some() || item.name == part.name)
            });
            d.next = d.next.wrapping_add(1).max(1);
            part.index = d.next;
            let [x, y, r, b] = part.rect;
            if let Some(item) = previous {
                part.index = std::mem::take(&mut item.index);
                if item.name == part.name && item.glyph == part.glyph && item.rect == part.rect {
                    part.layout = item.layout.take();
                    continue;
                }
            }
            let chars: Vec<_> = part
                .glyph
                .map_or_else(|| part.name.encode_utf16().collect(), |icon| vec![icon]);
            let style = if part.glyph.is_some() {
                TextStyle::Icon
            } else if part.strong {
                TextStyle::Strong
            } else {
                TextStyle::Secondary
            };
            let layout = engine.layout_sized(
                &chars,
                r - x,
                b - y,
                style,
                false,
                Some(if part.glyph.is_some() { 14. } else { 12. }),
            )?;
            part.layout = Some(layout);
        }
        Ok(())
    }

    pub(super) fn draw_downloads(&self, frame: &Frame<'_>, header: bool, phase: f32) {
        let palette = crate::theme::palette();
        for part in self.download_parts() {
            if matches!(part.hit, Some(Hit::CloseDownloads | Hit::AddDownload)) != header {
                continue;
            }
            let Some(layout) = &part.layout else { continue };
            let mut rect = part.rect;
            let hover = part.hit.is_some() && self.hover == part.hit;
            if hover {
                frame.rounded_fill(rect, 4., palette.bg_hover);
            }
            // The layout of an icon already puts it in the middle.
            if !part.is_icon() && matches!(part.hit, Some(Hit::Transfer(..))) {
                frame.rounded_outline(rect, 4., 1., palette.border_subtle);
                rect[0] += ((rect[2] - rect[0] - layout.width()) / 2.).max(0.);
            }
            let color = if part.danger || matches!(part.hit, Some(Hit::Mark(..))) {
                palette.danger_toast
            } else if part.hit.is_some() || part.strong {
                palette.text_primary
            } else {
                palette.text_secondary
            };
            frame.text_layout(layout, rect, color.rgb, 1.);
            if let Some(fraction) = part.bar {
                let bar = [rect[0], rect[3] + 3., rect[2], rect[3] + 6.];
                frame.rounded_fill(bar, 1.5, palette.border_subtle);
                let width = bar[2] - bar[0];
                let (left, right) = if part.indeterminate {
                    let x = bar[0] + width * (1.3 * phase - 0.3);
                    (bar[0].max(x), bar[2].min(x + 0.3 * width))
                } else {
                    (bar[0], bar[0] + width * fraction)
                };
                if right > left {
                    let color = if part.paused {
                        palette.text_disabled
                    } else {
                        palette.accent
                    };
                    frame.rounded_fill([left, bar[1], right, bar[3]], 1.5, color);
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::{downloads::direct, icon_position::right_of_the_middle};
    use oriel_downloader::Phase as TransferPhase;

    fn panel_with_a_download() -> Panel {
        let mut panel = Panel {
            area: [0., 0., 432., 362.],
            ..Panel::default()
        };
        let row = direct::Row::sample(1, TransferPhase::Downloading);
        panel.transfers(Arc::new(vec![row]), true);
        panel
    }

    #[test]
    fn icons_stand_in_the_middle_of_their_buttons() {
        let engine = TextEngine::new().unwrap();
        let mut panel = panel_with_a_download();
        panel.prepare(&engine, &crate::strings::EN).unwrap();
        let buttons = panel.download_parts().iter();
        let buttons: Vec<_> = buttons
            .filter(|part| part.glyph.is_some())
            .map(|part| (part.name.clone(), part.hit, part.rect))
            .collect();
        assert_eq!(buttons.len(), 5, "add, close, folder, cancel and pause");
        for (name, hit, rect) in buttons {
            panel.hover = hit;
            let offset = right_of_the_middle([432, 362], rect, |frame| panel.draw(frame, 0.));
            assert!(offset.abs() <= 1.5, "{name}: {offset}");
        }
    }

    #[test]
    fn security_mark_is_descriptive_only() {
        let id = FileId {
            volume: 1,
            number: [1; 16],
        };
        let mark = Part::icon([0.; 4], Hit::Mark(id, 0), "warning", 0xe7ba);
        assert!(mark.action().is_none());
        assert!(!mark.name.is_empty());
    }

    #[test]
    fn download_press_keeps_the_click_and_only_drags_a_finished_copy_past_four_pixels() {
        let mut panel = Panel {
            area: [0., 0., 800., 600.],
            ..Panel::default()
        };
        let id = FileId {
            volume: 1,
            number: [1; 16],
        };
        let mut task = Snapshot {
            id,
            name: "file.zip".into(),
            original: r"D:\inbox\file.zip".into(),
            size: 1,
            targets: vec![Destination {
                folder: r"D:\sorted".into(),
                phase: Phase::Done,
                issue: None,
                path: Some(r"D:\sorted\file.zip".into()),
                marked: Some(true),
                bytes: 1,
                sampled: std::time::Instant::now(),
            }],
            moved: true,
            retained: None,
            restore: None,
            finished: true,
        };
        panel.downloads.pinned = true;
        let file = Hit::File(id);
        let button = Hit::Folder(id, 0);
        panel.downloads.parts = vec![
            Part::new([500., 550., 530., 582.], Some(file), "file.zip".into()),
            Part::new([535., 550., 560., 582.], Some(button), "Folder".into()),
        ];
        let set_task = |panel: &mut Panel, task| {
            panel.downloads.feed = Arc::new(Feed {
                tasks: vec![task],
                ..Feed::default()
            });
        };
        set_task(&mut panel, task.clone());
        let at = POINT { x: 510, y: 570 };
        let far = POINT { x: 515, ..at };
        assert_eq!(panel.press_with_pointer(510., 570., at), Some(file));
        assert_eq!(panel.download_drag_move(POINT { x: 514, ..at }), None);
        assert_eq!(panel.release(510., 570.), Some(file));
        assert_eq!(
            panel.press_with_pointer(545., 570., POINT { x: 545, ..at }),
            Some(button)
        );
        assert_eq!(panel.download_drag_move(far), None);
        assert_eq!(panel.release(545., 570.), Some(button));
        panel.press_with_pointer(510., 570., at);
        assert_eq!(panel.download_drag_move(far), panel.download_path(id, None));
        assert_eq!(panel.download_drag_move(far), None);
        assert_eq!(panel.release(510., 570.), None);
        panel.press_with_pointer(510., 570., at);
        panel.cancel_download_press();
        assert_eq!(panel.download_drag_move(far), None);
        for phase in [
            Phase::Waiting,
            Phase::Copying,
            Phase::Failed,
            Phase::Cancelled,
        ] {
            panel.press_with_pointer(510., 570., at);
            let mut unfinished = task.clone();
            unfinished.targets[0].phase = phase;
            unfinished.finished = phase == Phase::Cancelled;
            set_task(&mut panel, unfinished);
            assert_eq!(panel.download_drag_move(far), None, "{phase:?}");
            set_task(&mut panel, task.clone());
        }
        task.finished = false;
        task.targets[0].phase = Phase::Copying;
        set_task(&mut panel, task);
        panel.press_with_pointer(510., 570., at);
        assert_eq!(panel.download_drag_move(far), None);
        assert_eq!(panel.release(510., 570.), Some(file));
    }
    #[test]
    fn a_release_after_reorder_never_controls_the_replacement_or_another_slot() {
        let id = FileId {
            volume: 1,
            number: [1; 16],
        };
        let next = FileId {
            volume: 1,
            number: [2; 16],
        };
        let pause = |id, i| Hit::Download(id, Some(i), Action::Pause);
        let mut panel = Panel {
            area: [0., 0., 800., 600.],
            ..Panel::default()
        };
        panel.downloads.pinned = true;
        let change = |panel: &mut Panel, id, i| {
            panel.downloads.parts.clear();
            panel.downloads.parts.push(Part::new(
                [500., 550., 530., 582.],
                Some(pause(id, i)),
                "Pause".into(),
            ));
        };
        change(&mut panel, id, 1);
        assert_eq!(panel.press(510., 570.), Some(pause(id, 1)));
        change(&mut panel, next, 1);
        assert_eq!(panel.release(510., 570.), None);
        panel.press(510., 570.);
        change(&mut panel, next, 0);
        assert_eq!(panel.release(510., 570.), None);
        panel.press(510., 570.);
        assert_eq!(panel.release(510., 570.), Some(pause(next, 0)));
    }
}
