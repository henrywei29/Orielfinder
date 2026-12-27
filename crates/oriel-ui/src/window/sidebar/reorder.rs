//! Window timer 60 runs only during a sidebar reorder (same 16 ms cadence as marquee).
use super::*;
use crate::sidebar::EntrySlot;
use oriel_core::sidebar_arrangement::EntryId;

pub(super) const TIMER: usize = 60;
pub(super) const RELEASE: usize = 2;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Target {
    /// In front of another group, or at the end without one.
    Group {
        before: Option<Section>,
        line: f32,
    },
    Entry(EntrySlot),
}
impl Target {
    pub fn line(self) -> f32 {
        match self {
            Self::Group { line, .. } => line,
            Self::Entry(slot) => slot.line,
        }
    }
}

pub(super) struct Drag {
    pub source: SideHit,
    point: [f32; 2],
    pub target: Option<Target>,
    #[cfg(not(feature = "release"))]
    pub timer_armed: bool,
}

impl Drag {
    fn landing(&self, layout: &SidebarLayout) -> Option<Target> {
        if !layout.in_viewport(self.point) {
            return None;
        }
        let y = self.point[1];
        if self.source.index().is_some() {
            return layout.entry_slot(self.source, y).map(Target::Entry);
        }
        let (before, line) = layout.section_slot(self.source.section()?, y)?;
        Some(Target::Group { before, line })
    }
}

/// What the pressed row meant when the button went down.
#[derive(PartialEq)]
pub(super) enum SourceSnapshot {
    Header {
        groups: Vec<Section>,
        expanded: bool,
    },
    Entry {
        id: EntryId,
        nested: bool,
    },
    Fixed(SideHit),
}

impl SidebarState {
    // Only collect identities while a button is held. Geometry, captions and
    // free space may change without changing the meaning of the source index.
    pub(super) fn source_snapshot(&self) -> Option<SourceSnapshot> {
        let hit = self
            .drag
            .as_ref()
            .map(|d| d.source)
            .or_else(|| self.press.as_ref()?.hit)?;
        if !self.visible {
            return None;
        }
        let layout = self.layout(0.);
        layout.rect(hit)?;
        let Some(section) = hit.section() else {
            return Some(SourceSnapshot::Fixed(hit));
        };
        if hit.index().is_some() {
            return Some(SourceSnapshot::Entry {
                id: self.entry_id(hit)?,
                nested: self.is_nested(hit),
            });
        }
        Some(SourceSnapshot::Header {
            groups: layout.visible_sections().collect(),
            expanded: self.show.expanded(section),
        })
    }

    pub(super) fn source_changed(&self, before: &Option<SourceSnapshot>) -> bool {
        let Some(before) = before else { return false };
        let Some(after) = self.source_snapshot() else {
            return true;
        };
        match (before, &after) {
            // Expanding a group does not disturb a press on its caption.
            (
                SourceSnapshot::Header { groups, expanded },
                SourceSnapshot::Header {
                    groups: new_groups,
                    expanded: now,
                },
            ) => groups != new_groups || (*expanded && !*now),
            _ => *before != after,
        }
    }

    fn begin_reorder(
        &mut self,
        point: [i32; 2],
        threshold: (i32, i32),
        hit: Option<SideHit>,
    ) -> bool {
        let Some(p) = &self.press else { return false };
        let Some(source) = p.hit else { return false };
        if p.middle
            || source.section().is_none()
            || hit == Some(source)
            || ((point[0] - p.start[0]).abs() <= threshold.0
                && (point[1] - p.start[1]).abs() <= threshold.1)
        {
            return false;
        }
        if self.is_nested(source) {
            return false;
        }
        self.press = None;
        self.drag = Some(Drag {
            source,
            point: [0.; 2],
            target: None,
            #[cfg(not(feature = "release"))]
            timer_armed: false,
        });
        true
    }
    fn finish_reorder(&mut self, commit: bool) -> Option<(SideHit, Option<Target>)> {
        let drag = self.drag.take()?;
        Some((drag.source, drag.target.filter(|_| commit)))
    }

    /// The arrangement after `source` was dropped at `target`.
    fn rearranged(&self, source: SideHit, target: Target) -> Option<Arrangement> {
        let mut arrangement = self.arrangement.clone();
        match target {
            Target::Group { before, .. } => arrangement.move_section(source.section()?, before),
            Target::Entry(slot) => {
                let after = slot.after.and_then(|hit| self.entry_id(hit));
                arrangement.move_entry(
                    &self.entry_id(source)?,
                    slot.section,
                    after.as_ref(),
                    &self.present_ids(),
                );
            }
        }
        Some(arrangement)
    }

    /// Rows the arrow keys move through: the listed favorites and color labels.
    pub(super) fn keyboard_rows(&self) -> Vec<SideHit> {
        let rows = self.layout(0.);
        rows.rows()
            .filter(|hit| matches!(hit, SideHit::Favorite(_) | SideHit::ColorLabel(_)))
            .collect()
    }
    pub(super) fn focused_row(&self) -> Option<SideHit> {
        self.label_focus
            .map(SideHit::ColorLabel)
            .or_else(|| self.favorites.focus.map(SideHit::Favorite))
    }
    pub(super) fn focus_row(&mut self, hit: Option<SideHit>) {
        self.label_focus = if let Some(SideHit::ColorLabel(i)) = hit {
            Some(i)
        } else {
            None
        };
        self.favorites.focus = if let Some(SideHit::Favorite(i)) = hit {
            Some(i)
        } else {
            None
        };
    }
}

impl App {
    pub(super) fn move_reorder(&mut self, point: POINT, hit: Option<SideHit>) -> bool {
        if self.sidebar.drag.is_none() {
            if self.sidebar.press.is_none()
                || self.sidebar.collapsed()
                || !self.sidebar.begin_reorder(
                    [point.x, point.y],
                    platform::drag_threshold(self.ui.dpi()),
                    hit,
                )
            {
                return false;
            }
            self.clear_sidebar_hover();
            let _timer = platform::set_timer(self.hwnd, TIMER, 16);
            #[cfg(not(feature = "release"))]
            if let Some(drag) = self.sidebar.drag.as_mut() {
                drag.timer_armed = _timer != 0;
            }
            changed(self, true);
        }
        self.update_reorder([
            point.x as f32 / self.sidebar_scale(),
            point.y as f32 / self.sidebar_scale(),
        ]);
        true
    }
    pub(super) fn update_reorder(&mut self, point: [f32; 2]) {
        let Some(mut drag) = self.sidebar.drag.take() else {
            return;
        };
        drag.point = point;
        let target = drag.landing(&self.sidebar_layout());
        let dirty = drag.target != target;
        drag.target = target;
        self.sidebar.drag = Some(drag);
        if dirty {
            changed(self, true);
        }
    }
    pub(super) fn end_reorder(&mut self, commit: bool) -> bool {
        let Some((source, target)) = self.sidebar.finish_reorder(commit) else {
            return false;
        };
        platform::kill_timer(self.hwnd, TIMER);
        let arrangement = target.and_then(|target| self.sidebar.rearranged(source, target));
        if let Some(arrangement) = arrangement {
            self.save_arrangement(&arrangement);
        }
        changed(self, true);
        true
    }
    pub(super) fn check_sidebar_source(&mut self, before: Option<SourceSnapshot>) {
        if self.sidebar.source_changed(&before) {
            self.invalidate_sidebar_press();
        }
    }

    // ReleaseCapture can reenter APP. Defer only the native call, and keep
    // ownership until then so another controller cannot inherit this press.
    pub(super) fn invalidate_sidebar_press(&mut self) {
        let pressed = self.sidebar.press.take().is_some();
        if self.end_reorder(false) || pressed {
            self.sidebar.release_pending = true;
            let _ = platform::post_with(self.hwnd, WM_SIDEBAR, RELEASE);
            self.clear_sidebar_hover();
        }
    }
    pub(super) fn reorder_tick(&mut self) {
        let Some(point) = self.sidebar.drag.as_ref().map(|d| d.point) else {
            return;
        };
        if !self.sidebar.shown() || self.strip_blocked() {
            self.invalidate_sidebar_press();
            return;
        }
        let layout = self.sidebar_layout();
        if layout.in_viewport(point) {
            let delta = crate::views::marquee::edge_step(
                point[1],
                layout.viewport[1],
                layout.viewport[3],
                1.,
            );
            if delta != 0. {
                self.scroll_sidebar(delta);
            }
        }
        self.update_reorder(point);
    }
}

pub(super) fn release(hwnd: HWND) {
    // SAFETY: outside APP, release only this window's own capture.
    unsafe {
        if GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
    }
}

#[cfg(test)]
mod tests;
