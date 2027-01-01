use super::{Downloads, Hit, Panel, Part, Rect, Strings, BUTTON, HEADER};
use crate::window::downloads::{
    direct::Row,
    presentation::{buttons, external_issue, status},
};
use oriel_core::catalogue::Key;
use oriel_downloader::Phase;
use std::{path::PathBuf, sync::Arc};

const BLOCK: f32 = 72.;
const COMPACT: f32 = 36.;

#[derive(Default)]
pub(super) struct Transfers {
    rows: Arc<Vec<Row>>,
    lines: Vec<(Option<usize>, f32, f32)>,
    expanded: bool,
    queued: usize,
}

impl Downloads {
    pub(in crate::pane::progress) fn limit(&self) -> f32 {
        if self.transfers.lines.is_empty() {
            f32::INFINITY
        } else {
            HEADER + 4. * BLOCK
        }
    }

    pub(super) fn transfer_height(&self) -> f32 {
        self.transfers.lines.last().map_or(0., |line| line.2)
    }

    pub(super) fn index_transfers(&mut self) {
        let t = &mut self.transfers;
        t.lines.clear();
        let mut top = 0.;
        let mut push = |index, h| {
            t.lines.push((index, top, top + h));
            top += h;
        };
        t.queued = 0;
        for (i, row) in t.rows.iter().enumerate() {
            if row.handoff_receipt {
                continue;
            }
            match row.phase {
                Phase::Queued => t.queued += 1,
                Phase::Complete => {
                    if row.pending_copy && row.organized(&self.feed.tasks).is_none() {
                        push(Some(i), BLOCK);
                    }
                }
                _ => push(Some(i), BLOCK),
            }
        }
        if t.queued > 0 {
            push(None, COMPACT);
            if t.expanded {
                for (i, row) in t.rows.iter().enumerate() {
                    if row.phase == Phase::Queued {
                        push(Some(i), COMPACT);
                    }
                }
            }
        }
        // The organizer owns the card as soon as it has accepted this original.
        for (i, row) in t.rows.iter().enumerate().rev() {
            let finished =
                row.handoff_receipt || (row.phase == Phase::Complete && !row.pending_copy);
            if finished && self.pinned && row.organized(&self.feed.tasks).is_none() {
                push(Some(i), BLOCK);
            }
        }
    }

    pub(super) fn prepare_transfers(
        &mut self,
        [left, top, right, bottom]: Rect,
        start: f32,
        s: &Strings,
    ) {
        let t = &self.transfers;
        let first = t
            .lines
            .partition_point(|line| start + line.2 <= top + HEADER);
        for &(index, offset, _) in &t.lines[first..] {
            let y = start + offset;
            if y >= bottom {
                break;
            }
            let mut x = right - 10.;
            let mut button = |hit, label: &str, glyph| {
                let rect = [x - BUTTON, y + 4., x, y + 4. + BUTTON];
                self.parts.push(Part::icon(rect, hit, label, glyph));
                x -= BUTTON + 2.;
            };
            let Some(index) = index else {
                let label = s.fmt(Key::Downloader_Queued, &[&t.queued]);
                let (key, icon) = if t.expanded {
                    (Key::Downloads_Collapse, 0xe70e)
                } else {
                    (Key::Downloads_Expand, 0xe70d)
                };
                button(Hit::ToggleQueue, s.t(key), icon);
                self.parts
                    .push(Part::new([left + 16., y, x, y + COMPACT], None, label));
                continue;
            };
            let row = &t.rows[index];
            let issue = external_issue(row).is_some();
            // Some languages need the whole title line for the switch button.
            // Use the foot of the existing card.
            let button_y = y + if issue { 43. } else { 4. };
            for (action, label, icon) in buttons(row, s) {
                let hit = Hit::Transfer(row.id, action);
                if icon != 0 {
                    let rect = [x - BUTTON, button_y, x, button_y + BUTTON];
                    self.parts.push(Part::icon(rect, hit, label, icon));
                    x -= BUTTON + 2.;
                    continue;
                }
                let width = (label.chars().count() as f32 * 8. + 20.).clamp(66., 150.);
                let mut part = Part::new(
                    [x - width, button_y, x, button_y + BUTTON],
                    Some(hit),
                    label.into(),
                );
                part.strong = true;
                self.parts.push(part);
                x -= width + 4.;
            }
            let title_right = if issue { right - 16. } else { x };
            let mut title = Part::new(
                [left + 16., y + 2., title_right, y + 34.],
                row.can_drag_download().then_some(Hit::TransferFile(row.id)),
                row.name.clone(),
            );
            title.strong = true;
            title.accessible = Some(format!(
                "{} · {}",
                row.name,
                match row.phase {
                    Phase::Downloading if external_issue(row).is_none() =>
                        s.t(Key::Downloader_Active).into(),
                    _ => status(row, s),
                }
            ));
            self.parts.push(title);
            if row.phase == Phase::Queued {
                continue;
            }
            let mut detail = Part::new(
                if issue {
                    [left + 16., y + 26., right - 16., y + 44.]
                } else {
                    [left + 16., y + 33., right - 16., y + 53.]
                },
                None,
                status(row, s),
            );
            detail.danger = matches!(row.phase, Phase::Failed(_)) || external_issue(row).is_some();
            detail.paused = matches!(row.phase, Phase::Paused | Phase::WaitingForBrowser);
            if row.capabilities.progress
                && external_issue(row).is_none()
                && matches!(
                    row.phase,
                    Phase::Paused
                        | Phase::WaitingForBrowser
                        | Phase::Downloading
                        | Phase::RetryAt(_)
                )
            {
                detail.indeterminate = row.total.is_none() && row.phase == Phase::Downloading;
                detail.bar = Some(
                    row.total
                        .map_or(0., |n| (row.bytes as f64 / n.max(1) as f64).min(1.) as f32),
                );
            }
            self.parts.push(detail);
        }
    }
}

impl Panel {
    pub(super) fn transfer_drag_path(&self, id: u64) -> Option<PathBuf> {
        let row = self
            .downloads
            .transfers
            .rows
            .iter()
            .find(|row| row.id == id)?;
        (row.can_drag_download() && row.organized(&self.downloads.feed.tasks).is_none())
            .then(|| row.folder.join(&row.name))
    }

    pub(crate) fn transfer_folder(&self, id: u64) -> Option<PathBuf> {
        self.downloads
            .transfers
            .rows
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.folder.clone())
    }

    pub(crate) fn toggle_queue(&mut self) {
        let d = &mut self.downloads;
        d.transfers.expanded = !d.transfers.expanded;
        d.index_transfers();
        self.clamp_scroll();
    }

    pub(crate) fn transfers(&mut self, rows: Arc<Vec<Row>>, structural: bool) -> bool {
        let old = std::mem::replace(&mut self.downloads.transfers.rows, rows.clone());
        if structural || old.len() != rows.len() {
            if rows
                .iter()
                .any(|r| r.phase != Phase::Complete && !old.iter().any(|o| o.id == r.id))
            {
                self.downloads.hidden = false;
            }
            self.downloads.index_transfers();
            self.clamp_scroll();
            return true;
        }
        let Some(card) = self.rect().filter(|_| self.downloads.visible()) else {
            return false;
        };
        let start = self.row_top(card, self.rows.len());
        self.downloads
            .transfers
            .lines
            .iter()
            .any(|&(index, y, bottom)| {
                start + bottom > card[1] + HEADER
                    && start + y < card[3]
                    && index.is_some_and(|i| old.get(i) != rows.get(i))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::downloads::{direct::Action, presentation::primary};
    use oriel_downloader::Failure;

    #[test]
    fn only_the_finished_transfer_title_can_arm_a_drag_and_it_keeps_no_click_action() {
        let mut panel = Panel::default();
        let complete = row(1, Phase::Complete);
        let pending = Row {
            id: 2,
            pending_copy: true,
            ..complete.clone()
        };
        let failed = row(3, Phase::Failed(Failure::Network));
        panel.downloads.pinned = true;
        panel.transfers(Arc::new(vec![complete.clone(), pending, failed]), true);
        panel
            .downloads
            .prepare_transfers([0., 0., 400., 400.], HEADER, &crate::strings::EN);
        let part = panel
            .downloads
            .parts
            .iter()
            .find(|part| part.hit == Some(Hit::TransferFile(1)))
            .unwrap();
        assert!(part.action().is_none());
        assert_eq!(
            panel.transfer_drag_path(1),
            Some(complete.folder.join(&complete.name))
        );
        assert_eq!(panel.transfer_drag_path(2), None);
        assert_eq!(panel.transfer_drag_path(3), None);
        assert_eq!(panel.transfer_drag_path(4), None);
    }

    fn row(id: u64, phase: Phase) -> Row {
        Row {
            id,
            phase,
            form: false,
            pending_copy: false,
            name: "Atlas.pdf".into(),
            folder: r"D:\Inbox".into(),
            bytes: 100,
            total: Some(500),
            speed: 10.,
            backend: "OrielFolder".into(),
            capabilities: oriel_downloader::Backend::capabilities(
                &oriel_downloader::BuiltIn::default(),
            ),
            backend_wait: None,
            handoff_receipt: false,
            action_pending: false,
            file_not_found: false,
            from_last_run: false,
            adopted: None,
            browser_file: None,
        }
    }

    #[test]
    fn external_handoff_and_rpc_failure_show_only_available_actions() {
        let action_hits = |item| {
            let mut d = Downloads {
                pinned: true,
                ..Default::default()
            };
            d.transfers.rows = Arc::new(vec![item]);
            d.index_transfers();
            let strings = crate::strings::for_language(oriel_core::language::Lang::En);
            d.prepare_transfers([0., 0., 320., 300.], HEADER, strings);
            d.parts
                .iter()
                .filter_map(|p| match p.hit {
                    Some(Hit::Transfer(_, action)) => Some(action),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let idm = oriel_downloader::Backend::capabilities(
            &oriel_downloader::Idm::new(r"D:\Apps\Manager.exe".into(), false).unwrap(),
        );
        let mut handoff = row(
            1,
            Phase::HandedOff {
                likely_complete: false,
            },
        );
        handoff.backend = "IDM".into();
        handoff.capabilities = idm;
        handoff.handoff_receipt = true;
        assert_eq!(action_hits(handoff.clone()), [Action::Folder]);
        // It stays in the list for days, so it must not open the panel by itself.
        let mut closed = Downloads::default();
        closed.transfers.rows = Arc::new(vec![handoff.clone()]);
        closed.index_transfers();
        assert!(!closed.visible());
        handoff.handoff_receipt = false;
        assert_eq!(
            action_hits(handoff),
            [Action::Folder, Action::ConfirmComplete]
        );

        let mut rpc = row(2, Phase::RetryAt(10));
        rpc.backend = "aria2".into();
        rpc.backend_wait = Some(Failure::ExternalAuthentication);
        assert_eq!(
            action_hits(rpc.clone()),
            [
                Action::Folder,
                Action::Cancel,
                Action::Resume,
                Action::UseBuiltIn
            ]
        );
        rpc.action_pending = true;
        assert_eq!(action_hits(rpc), [Action::Folder]);

        let mut uncertain = row(3, Phase::Failed(Failure::ExternalUncertain));
        uncertain.backend = "IDM".into();
        uncertain.capabilities = idm;
        assert_eq!(action_hits(uncertain), [Action::Folder, Action::UseBuiltIn]);
    }

    #[test]
    fn external_transfer_uses_localized_handoff_status_and_visible_retry() {
        let s = crate::strings::for_language(oriel_core::language::Lang::En);
        let mut item = row(
            1,
            Phase::HandedOff {
                likely_complete: true,
            },
        );
        item.backend = "IDM".into();
        let handed = s.fmt(Key::Downloader_HandedOff, &[&item.backend]);
        assert_eq!(
            status(&item, s),
            format!("{handed} · {}", s.t(Key::Downloader_LikelyComplete))
        );
        item.file_not_found = true;
        assert_eq!(
            status(&item, s),
            format!("{handed} · {}", s.t(Key::Downloader_FileNotFound))
        );

        item.phase = Phase::RetryAt(10);
        item.backend_wait = Some(Failure::ExternalAuthentication);
        assert!(buttons(&item, s).any(|button| button == (Action::Resume, s.t(Key::Retry), 0xe72c)));
    }

    #[test]
    fn downloader_queue_expansion_scroll_and_close() {
        let mut panel = Panel {
            area: [0., 0., 320., 800.],
            ..Default::default()
        };
        let items = Arc::new((1..=12).map(|id| row(id, Phase::Queued)).collect());
        panel.transfers(items, true);
        assert_eq!(panel.downloads.height(), COMPACT);
        panel.toggle_queue();
        assert_eq!(panel.downloads.height(), COMPACT * 13.);
        let rect = panel.rect().unwrap();
        assert!(rect[0] >= 0. && rect[3] - rect[1] <= HEADER + 4. * BLOCK);
        panel.wheel(-1000.);
        assert!(panel.scroll > 0.);
        panel.close_downloads();
        assert!(!panel.visible());
    }

    #[test]
    fn downloader_failed_links_and_ordinary_failures_have_distinct_actions() {
        assert_eq!(
            primary(Phase::Failed(Failure::Expired)),
            Some(Action::Replace)
        );
        assert_eq!(
            primary(Phase::Failed(Failure::DiskFull)),
            Some(Action::Resume)
        );
        assert_eq!(
            primary(Phase::Failed(Failure::Changed)),
            Some(Action::Restart)
        );
        assert_eq!(
            primary(Phase::Failed(Failure::ClickAgain)),
            Some(Action::Resume),
            "the user may have signed in again"
        );
        assert_eq!(primary(Phase::WaitingForBrowser), None);
        assert_eq!(primary(Phase::Paused), Some(Action::Resume));
        assert_eq!(primary(Phase::Downloading), Some(Action::Pause));
    }

    #[test]
    fn downloader_only_schedules_paint_for_visible_changes() {
        let mut panel = Panel {
            area: [0., 0., 400., 600.],
            ..Default::default()
        };
        let mut rows = (0..8)
            .map(|i| row(i, Phase::Downloading))
            .collect::<Vec<_>>();
        panel.transfers(Arc::new(rows.clone()), true);
        rows[7].bytes += 1;
        assert!(!panel.transfers(Arc::new(rows.clone()), false));
        rows[0].bytes += 1;
        assert!(panel.transfers(Arc::new(rows), false));
    }

    #[test]
    fn downloader_completed_handoff_stays_single_card_across_copy() {
        let mut panel = Panel {
            area: [0., 0., 400., 600.],
            ..Default::default()
        };
        panel.transfers(Arc::new(vec![row(1, Phase::Downloading)]), true);
        assert_eq!(panel.downloads.height(), BLOCK);

        let mut completed = row(1, Phase::Complete);
        completed.pending_copy = true;
        panel.transfers(Arc::new(vec![completed]), true);
        assert!(panel.visible());
        assert_eq!(panel.downloads.height(), BLOCK);

        let feed = organized_feed();
        panel.update_downloads(Arc::new(feed), false);
        assert_eq!(panel.downloads.transfer_height(), 0.);
        assert_eq!(panel.downloads.height(), 36. + 58.);
    }

    #[test]
    fn adopted_download_has_one_card_in_either_order() {
        for adopt_first in [true, false] {
            let mut panel = Panel::default();
            panel.downloads.pinned = true;
            let rows = Arc::new(vec![row(1, Phase::Complete)]);
            if adopt_first {
                panel.transfers(rows.clone(), true);
                assert_eq!(panel.downloads.transfer_height(), BLOCK);
            }
            let mut feed = organized_feed();
            let task = &mut feed.tasks[0];
            task.finished = true;
            task.moved = true;
            task.targets[0].phase = oriel_downloads::Phase::Done;
            task.targets[0].path = Some(r"E:\Backup\Atlas.pdf".into());
            assert_eq!(
                crate::pane::progress::download_file(task),
                std::path::Path::new(r"E:\Backup\Atlas.pdf")
            );
            feed.index();
            panel.update_downloads(Arc::new(feed), false);
            if !adopt_first {
                panel.transfers(rows, true);
            }
            assert_eq!(panel.downloads.transfer_height(), 0.);
            assert_eq!(panel.downloads.feed.tasks.len(), 1);
        }
    }

    #[test]
    fn adopted_same_name_opens_each_file_and_shows_two_cards() {
        for moved in [false, true] {
            let mut feed = organized_feed();
            let first = &mut feed.tasks[0];
            first.finished = true;
            first.moved = true;
            first.targets[0].phase = oriel_downloads::Phase::Done;
            first.targets[0].path = Some(r"E:\Backup\Atlas.pdf".into());
            let mut second = first.clone();
            second.id.number = [2; 16];
            second.targets[0].path = Some(r"E:\Backup\Atlas (1).pdf".into());
            let mut one = row(1, Phase::Complete);
            one.adopted = Some(first.id);
            let mut two = row(2, Phase::Complete);
            two.adopted = Some(second.id);
            if moved {
                feed.tasks.push(second.clone());
            }
            feed.index();
            let mut panel = Panel::default();
            panel.downloads.pinned = true;
            panel.update_downloads(Arc::new(feed), false);
            panel.transfers(Arc::new(vec![one.clone(), two.clone()]), true);
            let d = &panel.downloads;
            assert_eq!(d.transfers.lines.len() + d.feed.tasks.len(), 2);
            assert_eq!(one.organized(&d.feed.tasks).unwrap().id, d.feed.tasks[0].id);
            assert_eq!(
                two.organized(&d.feed.tasks).map(|t| t.id),
                moved.then_some(second.id)
            );
        }
    }

    fn organized_feed() -> crate::window::downloads::Feed {
        let mut feed = crate::window::downloads::Feed {
            tasks: vec![oriel_downloads::Snapshot {
                id: oriel_downloads::FileId {
                    volume: 1,
                    number: [1; 16],
                },
                name: "Atlas.pdf".into(),
                original: r"D:\Inbox\Atlas.pdf".into(),
                size: 500,
                targets: vec![oriel_downloads::Destination {
                    folder: r"E:\Backup".into(),
                    phase: oriel_downloads::Phase::Copying,
                    issue: None,
                    path: None,
                    marked: Some(true),
                    bytes: 250,
                    sampled: std::time::Instant::now(),
                }],
                moved: false,
                retained: None,
                restore: None,
                finished: false,
            }],
            expanded: true,
            ..Default::default()
        };
        feed.index();
        feed
    }
}
