//! Existing in-window conflict and batch-rename dialogs. Native EDITs remain HWND children.
use super::*;
use crate::pane::{batch, dialog};
use chrome::{ElementInfo, Surface};

fn conflict_control(sub: u32) -> Option<dialog::Control> {
    Some(match sub {
        10..=12 => dialog::Control::Option((sub - 10) as usize),
        20 => dialog::Control::ApplyAll,
        21 => dialog::Control::Ok,
        22 => dialog::Control::Cancel,
        _ => return None,
    })
}
fn batch_control(sub: u32) -> Option<batch::Control> {
    Some(match sub {
        10..=12 => batch::Control::Tab((sub - 10) as usize),
        20 => batch::Control::Case,
        21 => batch::Control::Regex,
        22 => batch::Control::Rename,
        23 => batch::Control::Cancel,
        40..=55 => {
            let field = batch::Field::from_index(((sub - 40) / 2) as usize)?;
            if !field.numeric() {
                return None;
            }
            batch::Control::Spin(field, sub.is_multiple_of(2))
        }
        _ => return None,
    })
}
pub(super) fn elements(app: &App) -> Vec<ElementInfo> {
    let ops = &app.win.services.ops;
    let s = app.win.active().model.strings;
    let mut out = Vec::new();
    if let Some(d) = &ops.dialog {
        let make = |sub, ty, name: String, rect| {
            let mut e = ElementInfo::new(Surface::Dialog, 1, sub, ty, name, rect)
                .parent(Surface::Dialog, 1, 0)
                .scoped(app.win.panes.active_id(), d.job);
            e.node.column = d.number as u32;
            e.parent.column = d.number as u32;
            e
        };
        let mut root = make(
            0,
            UIA_WindowControlTypeId,
            s.conflict_title().into(),
            d.card(),
        );
        root.parent = Node::ROOT;
        out.push(root);
        let mut group = make(
            1,
            UIA_GroupControlTypeId,
            s.conflict_message().into(),
            d.card(),
        );
        group.selection = true;
        group.selection_required = true;
        out.push(group);
        for sub in [10, 11, 12, 20, 21, 22] {
            let control = conflict_control(sub).unwrap();
            let (ty, label, help) = match control {
                dialog::Control::Option(i) => {
                    let (label, help) = s.conflict_options(d.conflict.can_merge)[i];
                    (UIA_RadioButtonControlTypeId, label, help)
                }
                dialog::Control::ApplyAll => {
                    (UIA_CheckBoxControlTypeId, s.conflict_apply_all(), "")
                }
                dialog::Control::Ok => (UIA_ButtonControlTypeId, s.dialog_ok(), ""),
                dialog::Control::Cancel => (UIA_ButtonControlTypeId, s.dialog_cancel(), ""),
            };
            let mut e = make(sub, ty, label.into(), d.control_rect(control));
            e.focusable = true;
            e.focused = d.keyboard && d.focus == control;
            e.invoke = true;
            e.help = help.into();
            if let dialog::Control::Option(i) = control {
                e.parent = make(1, UIA_GroupControlTypeId, String::new(), d.card()).node;
                e.selected = Some(
                    d.choice
                        == [
                            oriel_ops::planner::Resolution::Replace,
                            oriel_ops::planner::Resolution::KeepBoth,
                            oriel_ops::planner::Resolution::Skip,
                        ][i],
                );
            }
            if control == dialog::Control::ApplyAll {
                e.toggle = Some(d.apply_all);
            }
            out.push(e);
        }
        let card = d.card();
        let (left, right, y) = (card[0] + 24., card[2] - 24., card[1] + 24.);
        let mut texts = vec![
            (
                if d.total > 1 {
                    s.conflict_counter(d.number, d.total)
                } else {
                    String::new()
                },
                [right - 150., y, right, y + 22.],
            ),
            (s.conflict_message().into(), [left, y + 32., right, y + 50.]),
            (
                d.conflict.target.display().to_string(),
                [left, y + 50., right, y + 72.],
            ),
        ];
        let half = (right - left - 16.) / 2.;
        for (index, (title, path, stamp)) in [
            (
                s.conflict_source(),
                &d.conflict.source,
                &d.conflict.source_stamp,
            ),
            (
                s.conflict_existing(),
                &d.conflict.target,
                &d.conflict.target_stamp,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let x = left + index as f32 * (half + 16.);
            let top = y + 84.;
            texts.push((
                title.into(),
                [x + 12., top + 10., x + half - 12., top + 28.],
            ));
            for (line, value) in [
                path.display().to_string(),
                if stamp.is_dir {
                    String::new()
                } else {
                    crate::strings::file_size(stamp.size)
                },
                dialog::local_time(stamp.modified),
            ]
            .into_iter()
            .enumerate()
            {
                let top = top + 30. + line as f32 * 18.;
                texts.push((value, [x + 12., top, x + half - 12., top + 16.]));
            }
        }
        if d.conflict.permanent && !d.conflict.can_merge {
            let y = d.control_rect(dialog::Control::Option(0))[1] + 126.;
            texts.push((
                s.conflict_permanent().into(),
                [left, y + 2., right, y + 20.],
            ));
        }
        for (i, (text, rect)) in texts
            .into_iter()
            .enumerate()
            .filter(|(_, (s, _))| !s.is_empty())
        {
            out.push(make(30 + i as u32, UIA_TextControlTypeId, text, rect));
        }
    }
    if let Some(d) = &ops.batch {
        let make = |sub, ty, name: String, rect| {
            ElementInfo::new(Surface::Dialog, 2, sub, ty, name, rect)
                .parent(Surface::Dialog, 2, 0)
                .scoped(app.win.panes.active_id(), d.serial)
        };
        let mut root = make(0, UIA_WindowControlTypeId, s.batch_title().into(), d.card());
        root.parent = Node::ROOT;
        root.help = s.batch_hints()[d.tab].into();
        out.push(root);
        let mut tabs = make(1, UIA_TabControlTypeId, s.batch_title().into(), d.card());
        tabs.selection = true;
        tabs.selection_required = true;
        out.push(tabs);
        for sub in (10..=12).chain([20, 21, 22, 23]).chain(40..=55) {
            let Some(control) = batch_control(sub) else {
                continue;
            };
            if (matches!(control, batch::Control::Case | batch::Control::Regex) && d.tab != 0)
                || (matches!(control, batch::Control::Spin(_, _)) && d.tab != 2)
            {
                continue;
            }
            let (ty, label) = match control {
                batch::Control::Tab(i) => (UIA_TabItemControlTypeId, s.batch_tabs()[i].into()),
                batch::Control::Case => (UIA_CheckBoxControlTypeId, s.batch_case().into()),
                batch::Control::Regex => (UIA_CheckBoxControlTypeId, s.batch_regex().into()),
                batch::Control::Rename => (UIA_ButtonControlTypeId, s.batch_rename().into()),
                batch::Control::Cancel => (UIA_ButtonControlTypeId, s.dialog_cancel().into()),
                batch::Control::Spin(f, up) => (
                    UIA_ButtonControlTypeId,
                    s.fmt(
                        if up {
                            oriel_core::catalogue::Key::Uia_Increase
                        } else {
                            oriel_core::catalogue::Key::Uia_Decrease
                        },
                        &[&s.batch_fields()[f.index()]],
                    ),
                ),
                _ => continue,
            };
            let mut e = make(sub, ty, label, d.control_rect(control));
            e.focusable = true;
            e.focused = d.keyboard && d.focus == control;
            e.invoke = true;
            if let batch::Control::Tab(i) = control {
                e.parent = make(1, UIA_TabControlTypeId, String::new(), d.card()).node;
                e.selected = Some(i == d.tab);
            }
            if control == batch::Control::Case {
                e.toggle = Some(d.case_sensitive);
            }
            if control == batch::Control::Regex {
                e.toggle = Some(d.regex);
            }
            if control == batch::Control::Rename {
                e.enabled = d.can_rename();
                e.help = d.info_text(s).0;
            }
            out.push(e);
        }
        for field in batch::Field::ALL {
            if let Some(rect) = d.field_rect(field) {
                out.push(make(
                    100 + field.index() as u32,
                    UIA_TextControlTypeId,
                    s.batch_fields()[field.index()].into(),
                    rect,
                ));
            }
        }
        out.push(make(
            3,
            UIA_TextControlTypeId,
            d.info_text(s).0,
            d.info_rect(),
        ));
        let list = d.list_rect();
        out.push(make(
            2,
            UIA_ListControlTypeId,
            s.batch_preview().into(),
            list,
        ));
        for (i, row) in d.preview.rows.iter().enumerate() {
            let y = list[1] + i as f32 * 24. - d.scroll;
            if y + 24. <= list[1] || y >= list[3] {
                continue;
            }
            let mut e = make(
                200 + i as u32,
                UIA_ListItemControlTypeId,
                format!("{} → {}", row.old, row.new),
                [list[0], y.max(list[1]), list[2], (y + 24.).min(list[3])],
            );
            e.parent = make(2, UIA_ListControlTypeId, String::new(), list).node;
            e.help = d.reason(&row.state, &row.new, s).unwrap_or_default();
            out.push(e);
        }
    }
    out
}
pub(super) fn focus(app: &mut App, node: Node) {
    if let node::Kind::Chrome { index, sub, .. } = node.kind {
        if index == 1 {
            if let (Some(d), Some(control)) =
                (&mut app.win.services.ops.dialog, conflict_control(sub))
            {
                d.focus = control;
                d.keyboard = true;
            }
        } else if let (Some(d), Some(control)) =
            (&mut app.win.services.ops.batch, batch_control(sub))
        {
            d.focus = control;
            d.keyboard = true;
            d.focus_request = true;
        }
    }
}
pub(super) fn activate(app: &mut App, index: u32, sub: u32) {
    app.with_pane(|p, ctx| {
        if index == 1 {
            if let Some(control) = conflict_control(sub) {
                p.accessible_conflict_action(ctx, control);
            }
        } else if let Some(control) = batch_control(sub) {
            let outcome =
                p.w.ops
                    .batch
                    .as_mut()
                    .and_then(|d| d.activate(control, false));
            if let Some(outcome) = outcome {
                p.batch_outcome(ctx, outcome);
            } else {
                p.batch_sync(ctx);
            }
        }
    });
    chrome::invalidate_surface(Surface::Dialog);
    super::super::changed(app, true);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uia_dialog_control_ids_map_only_to_existing_actions() {
        assert_eq!(conflict_control(10), Some(dialog::Control::Option(0)));
        assert_eq!(conflict_control(20), Some(dialog::Control::ApplyAll));
        assert_eq!(conflict_control(30), None);
        assert_eq!(batch_control(10), Some(batch::Control::Tab(0)));
        assert_eq!(batch_control(22), Some(batch::Control::Rename));
        assert_eq!(batch_control(40), None);
        assert_eq!(
            batch_control(50),
            Some(batch::Control::Spin(batch::Field::Start, true))
        );
        assert_eq!(
            batch_control(55),
            Some(batch::Control::Spin(batch::Field::Digits, false))
        );
    }
}
