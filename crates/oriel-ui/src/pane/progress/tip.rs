//! The name of the icon button under the mouse. It shows next to the button once the
//! mouse has stayed there for a while, like everywhere else in the window.

use super::{Hit, Panel};
use crate::{strings::Strings, window::tooltip};
use oriel_ops::manager::Status;
use oriel_render::{Frame, TextEngine, TextLayout};

type Rect = [f32; 4];

const MAX_WIDTH: f32 = 320.;

#[derive(Default)]
pub(super) struct Tip {
    is_due: bool,
    shown: Option<(TextLayout, Rect)>,
}

impl Panel {
    /// False if the mouse is still on the same part of the panel.
    pub(crate) fn point_at(&mut self, hit: Option<Hit>) -> bool {
        if self.hover == hit {
            return false;
        }
        self.hover = hit;
        self.hide_tip();
        true
    }

    pub(crate) fn has_tip(&self, strings: &Strings) -> bool {
        self.icon_button_under_the_mouse(strings).is_some()
    }

    pub(crate) fn show_tip(&mut self) {
        self.tip.is_due = true;
    }

    /// False if there was none.
    pub(crate) fn hide_tip(&mut self) -> bool {
        std::mem::take(&mut self.tip).is_due
    }

    #[cfg(test)]
    pub(crate) fn tip_is_due(&self) -> bool {
        self.tip.is_due
    }

    fn icon_button_under_the_mouse(&self, strings: &Strings) -> Option<(String, Rect)> {
        let hover = self.hover?;
        let is_icon = |part: &&super::downloads::Part| part.is_icon() && part.hit == Some(hover);
        if let Some(part) = self.download_parts().iter().find(is_icon) {
            return Some((part.name.clone(), part.rect));
        }
        let card = self.rect()?;
        self.rows.iter().enumerate().find_map(|(index, row)| {
            let (pause, cancel) = self.buttons(card, index);
            if hover == Hit::Cancel(row.id) {
                return Some((strings.panel_cancel().into(), cancel));
            }
            let name = if row.status == Status::Paused {
                strings.panel_resume()
            } else {
                strings.panel_pause()
            };
            (hover == Hit::Pause(row.id)).then(|| (name.into(), pause))
        })
    }

    pub(super) fn prepare_tip(
        &mut self,
        engine: &TextEngine,
        strings: &Strings,
    ) -> windows::core::Result<()> {
        self.tip.shown = None;
        if !self.tip.is_due {
            return Ok(());
        }
        if let Some((name, button)) = self.icon_button_under_the_mouse(strings) {
            let name: Vec<u16> = name.encode_utf16().collect();
            let text = engine.preview_layout(&name, MAX_WIDTH, false, true)?;
            self.tip.shown = Some((text, button));
        }
        Ok(())
    }

    pub(super) fn draw_tip(&self, frame: &Frame<'_>) {
        if let Some((text, button)) = &self.tip.shown {
            let [_, _, right, bottom] = self.area;
            tooltip::draw(frame, text, *button, [right, bottom], true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pane::progress::Row, strings::EN};

    fn paused_job() -> Row {
        Row {
            id: 7,
            status: Status::Paused,
            show_pause: true,
            pausable: true,
            indeterminate: false,
            ..Row::empty_bin(&EN)
        }
    }

    fn shown_name(panel: &mut Panel, hit: Hit) -> Option<String> {
        panel.point_at(Some(hit));
        panel.icon_button_under_the_mouse(&EN).map(|(name, _)| name)
    }

    #[test]
    fn a_tip_waits_until_the_mouse_has_stayed_and_leaves_with_it() {
        let engine = TextEngine::new().unwrap();
        let mut panel = Panel {
            area: [0., 0., 600., 400.],
            rows: vec![paused_job()],
            ..Panel::default()
        };
        assert!(panel.point_at(Some(Hit::Cancel(7))));
        panel.prepare(&engine, &EN).unwrap();
        assert!(panel.tip.shown.is_none(), "the mouse has only just arrived");

        panel.show_tip();
        panel.prepare(&engine, &EN).unwrap();
        let (text, _) = panel.tip.shown.as_ref().unwrap();
        assert!(text.width() < 80., "only as wide as the word");

        assert!(!panel.point_at(Some(Hit::Cancel(7))));
        panel.prepare(&engine, &EN).unwrap();
        assert!(panel.tip.shown.is_some(), "the mouse has not left");

        assert!(panel.point_at(Some(Hit::Pause(7))));
        panel.prepare(&engine, &EN).unwrap();
        assert!(panel.tip.shown.is_none(), "another button starts anew");
    }

    #[test]
    fn only_icons_have_tips() {
        let mut panel = Panel {
            area: [0., 0., 600., 400.],
            rows: vec![paused_job()],
            ..Panel::default()
        };
        assert_eq!(
            shown_name(&mut panel, Hit::Pause(7)).as_deref(),
            Some(EN.panel_resume())
        );
        assert_eq!(
            shown_name(&mut panel, Hit::Cancel(7)).as_deref(),
            Some(EN.panel_cancel())
        );
        assert_eq!(shown_name(&mut panel, Hit::CancelAll), None);
        assert_eq!(shown_name(&mut panel, Hit::Card), None);
    }
}
