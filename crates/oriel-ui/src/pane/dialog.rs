//! In-window modal dialogs (prd decision 11): dimmed backdrop, centred card, focus
//! trapped, Tab order, Enter / Esc, mouse. M4.2 ships the conflict dialog
//! (06 §冲突预检与对话框); M4.4 adds batch rename on the same pieces.
use crate::strings::{file_size, Strings};
use oriel_ops::{
    jobs::Stamp,
    manager::JobId,
    planner::{Answer, Conflict, Resolution},
};
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};

const WIDTH: f32 = 560.0;
const PAD: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Option(usize),
    ApplyAll,
    Ok,
    Cancel,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Answer(JobId, Answer),
    Cancel(JobId),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Tab { back: bool },
    Up,
    Down,
    Space,
    Enter,
    Esc,
}

pub struct ConflictDialog {
    pub job: JobId,
    pub conflict: Conflict,
    pub number: usize,
    pub total: usize,
    pub choice: Resolution,
    pub apply_all: bool,
    pub focus: Control,
    /// Focus ring only after keyboard use (like the rest of the UI).
    pub keyboard: bool,
    pub hover: Option<Control>,
    pub pressed: Option<Control>,
    /// Client area (DIP) the card centres in.
    pub area: [f32; 4],
    texts: Vec<TextLayout>,
    texts_key: String,
}
const CHOICES: [Resolution; 3] = [Resolution::Replace, Resolution::KeepBoth, Resolution::Skip];

impl ConflictDialog {
    pub(crate) fn relocalize(&mut self) {
        self.texts_key.clear();
    }
    pub fn new(job: JobId, conflict: Conflict, number: usize, total: usize) -> Self {
        crate::window::uia::dialogs_changed();
        Self {
            job,
            conflict,
            number,
            total,
            choice: Resolution::KeepBoth,
            apply_all: false,
            focus: Control::Option(1),
            keyboard: false,
            hover: None,
            pressed: None,
            area: [0.0; 4],
            texts: vec![],
            texts_key: String::new(),
        }
    }
    fn choice_index(&self) -> usize {
        CHOICES.iter().position(|c| *c == self.choice).unwrap_or(1)
    }
    fn answer(&self) -> Outcome {
        Outcome::Answer(
            self.job,
            Answer {
                resolution: self.choice,
                apply_to_rest: self.apply_all,
            },
        )
    }
    /// Tab stops: the radio group (its checked option), the check box, OK, Cancel.
    fn stops(&self) -> [Control; 4] {
        [
            Control::Option(self.choice_index()),
            Control::ApplyAll,
            Control::Ok,
            Control::Cancel,
        ]
    }
    pub fn key(&mut self, key: Key) -> Option<Outcome> {
        crate::window::uia::dialogs_changed();
        self.keyboard = true;
        match key {
            Key::Esc => return Some(Outcome::Cancel(self.job)),
            Key::Enter => {
                return Some(if self.focus == Control::Cancel {
                    Outcome::Cancel(self.job)
                } else {
                    self.answer()
                })
            }
            Key::Tab { back } => {
                let stops = self.stops();
                let at = stops
                    .iter()
                    .position(|c| match (c, self.focus) {
                        (Control::Option(_), Control::Option(_)) => true,
                        (a, b) => *a == b,
                    })
                    .unwrap_or(0);
                let next = if back { (at + 3) % 4 } else { (at + 1) % 4 };
                self.focus = stops[next];
            }
            Key::Up | Key::Down => {
                if let Control::Option(i) = self.focus {
                    let i = if key == Key::Up {
                        (i + 2) % 3
                    } else {
                        (i + 1) % 3
                    };
                    self.choice = CHOICES[i];
                    self.focus = Control::Option(i);
                }
            }
            Key::Space => return self.activate(self.focus),
        }
        None
    }
    pub fn activate(&mut self, control: Control) -> Option<Outcome> {
        crate::window::uia::dialogs_changed();
        self.focus = control;
        match control {
            Control::Option(i) => self.choice = CHOICES[i.min(2)],
            Control::ApplyAll => self.apply_all = !self.apply_all,
            Control::Ok => return Some(self.answer()),
            Control::Cancel => return Some(Outcome::Cancel(self.job)),
        }
        None
    }
    fn height(&self) -> f32 {
        let note = if self.conflict.permanent && !self.conflict.can_merge {
            24.0
        } else {
            0.0
        };
        PAD + 22.0
            + 10.0
            + 18.0
            + 22.0
            + 12.0
            + 96.0
            + 16.0
            + 3.0 * 42.0
            + note
            + 8.0
            + 28.0
            + 20.0
            + 32.0
            + PAD
    }
    pub fn card(&self) -> [f32; 4] {
        let h = self.height();
        let cx = (self.area[0] + self.area[2]) / 2.0;
        let cy = (self.area[1] + self.area[3]) / 2.0;
        let top = (cy - h / 2.0).max(self.area[1] + 8.0);
        [cx - WIDTH / 2.0, top, cx + WIDTH / 2.0, top + h]
    }
    fn options_top(&self) -> f32 {
        self.card()[1] + PAD + 22.0 + 10.0 + 18.0 + 22.0 + 12.0 + 96.0 + 16.0
    }
    pub(crate) fn control_rect(&self, c: Control) -> [f32; 4] {
        let card = self.card();
        let left = card[0] + PAD;
        let right = card[2] - PAD;
        let options = self.options_top();
        let note = if self.conflict.permanent && !self.conflict.can_merge {
            24.0
        } else {
            0.0
        };
        let check_top = options + 3.0 * 42.0 + note + 8.0;
        let buttons_top = card[3] - PAD - 32.0;
        match c {
            Control::Option(i) => {
                let top = options + i as f32 * 42.0;
                [left - 6.0, top, right, top + 40.0]
            }
            Control::ApplyAll => [left - 6.0, check_top, left + 320.0, check_top + 28.0],
            Control::Cancel => [right - 96.0, buttons_top, right, buttons_top + 32.0],
            Control::Ok => [
                right - 200.0,
                buttons_top,
                right - 104.0,
                buttons_top + 32.0,
            ],
        }
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<Control> {
        let inside = |r: [f32; 4]| x >= r[0] && x < r[2] && y >= r[1] && y < r[3];
        [
            Control::Option(0),
            Control::Option(1),
            Control::Option(2),
            Control::ApplyAll,
            Control::Ok,
            Control::Cancel,
        ]
        .into_iter()
        .find(|c| inside(self.control_rect(*c)))
    }
    pub fn prepare(&mut self, engine: &TextEngine, strings: &Strings) -> windows::core::Result<()> {
        let key = format!(
            "{}|{}|{}|{}",
            self.job,
            self.number,
            self.conflict.target.display(),
            strings.dialog_ok()
        );
        if key == self.texts_key {
            return Ok(());
        }
        let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let inner = WIDTH - 2.0 * PAD;
        let card_w = (inner - 16.0) / 2.0 - 24.0;
        let c = &self.conflict;
        let describe = |stamp: &Stamp| {
            let size = if stamp.is_dir {
                String::new()
            } else {
                file_size(stamp.size)
            };
            (size, local_time(stamp.modified))
        };
        let (src_size, src_time) = describe(&c.source_stamp);
        let (dst_size, dst_time) = describe(&c.target_stamp);
        let options = strings.conflict_options(c.can_merge);
        let counter = if self.total > 1 {
            strings.conflict_counter(self.number, self.total)
        } else {
            String::new()
        };
        let mut t = vec![
            engine.layout(
                &w(strings.conflict_title()),
                inner - 150.0,
                22.0,
                TextStyle::Title,
                false,
            )?,
            engine.layout(&w(&counter), 150.0, 22.0, TextStyle::Secondary, true)?,
            engine.layout(
                &w(strings.conflict_message()),
                inner,
                18.0,
                TextStyle::Secondary,
                false,
            )?,
            engine.layout(
                &w(&c.target.to_string_lossy()),
                inner,
                22.0,
                TextStyle::Strong,
                false,
            )?,
            engine.layout(
                &w(strings.conflict_source()),
                card_w,
                18.0,
                TextStyle::Strong,
                false,
            )?,
            engine.layout(
                &w(&c.source.to_string_lossy()),
                card_w,
                16.0,
                TextStyle::Secondary,
                false,
            )?,
            engine.layout(&w(&src_size), card_w, 16.0, TextStyle::Secondary, false)?,
            engine.layout(&w(&src_time), card_w, 16.0, TextStyle::Secondary, false)?,
            engine.layout(
                &w(strings.conflict_existing()),
                card_w,
                18.0,
                TextStyle::Strong,
                false,
            )?,
            engine.layout(
                &w(&c.target.to_string_lossy()),
                card_w,
                16.0,
                TextStyle::Secondary,
                false,
            )?,
            engine.layout(&w(&dst_size), card_w, 16.0, TextStyle::Secondary, false)?,
            engine.layout(&w(&dst_time), card_w, 16.0, TextStyle::Secondary, false)?,
        ];
        for (label, desc) in options {
            t.push(engine.layout(&w(label), inner - 40.0, 20.0, TextStyle::Name, false)?);
            t.push(engine.layout(&w(desc), inner - 40.0, 16.0, TextStyle::Secondary, false)?);
        }
        t.push(engine.layout(
            &w(strings.conflict_permanent()),
            inner,
            18.0,
            TextStyle::Secondary,
            false,
        )?);
        t.push(engine.layout(
            &w(strings.conflict_apply_all()),
            300.0,
            20.0,
            TextStyle::Name,
            false,
        )?);
        t.push(engine.layout(&w(strings.dialog_ok()), 96.0, 32.0, TextStyle::Name, false)?);
        t.push(engine.layout(
            &w(strings.dialog_cancel()),
            96.0,
            32.0,
            TextStyle::Name,
            false,
        )?);
        t.push(engine.layout_sized(&[0xE73E], 16.0, 16.0, TextStyle::Icon, false, Some(11.0))?);
        // Centre the button captions.
        for i in [t.len() - 3, t.len() - 2] {
            let _ = t[i].center();
        }
        self.texts = t;
        self.texts_key = key;
        Ok(())
    }
    pub fn draw(&self, frame: &Frame<'_>, client: [f32; 4]) {
        let contrast = crate::theme::marquee_highlight();
        let accent = contrast.unwrap_or(crate::theme::palette().accent.rgb);
        frame.fill(client, crate::theme::palette().scrim_modal);
        let card = self.card();
        if contrast.is_none() {
            frame.rounded_shadow(card, crate::theme::metrics::CARD_RADIUS, 24.0, 0.3);
        }
        frame.rounded_fill(
            card,
            crate::theme::metrics::CARD_RADIUS,
            crate::theme::palette().content.rgb,
        );
        frame.rounded_outline(
            card,
            crate::theme::metrics::CARD_RADIUS,
            1.0,
            if contrast.is_some() {
                crate::theme::palette().text_primary
            } else {
                crate::theme::palette().border_subtle
            },
        );
        let t = &self.texts;
        if t.len() < 23 {
            return;
        }
        let left = card[0] + PAD;
        let right = card[2] - PAD;
        let mut y = card[1] + PAD;
        frame.text_layout(
            &t[0],
            [left, y, right - 150.0, y + 22.0],
            crate::theme::palette().text_primary.rgb,
            1.0,
        );
        frame.text_layout(
            &t[1],
            [right - 150.0, y, right, y + 22.0],
            crate::theme::palette().text_secondary.rgb,
            1.0,
        );
        y += 32.0;
        frame.text_layout(
            &t[2],
            [left, y, right, y + 18.0],
            crate::theme::palette().text_secondary.rgb,
            1.0,
        );
        y += 18.0;
        frame.text_layout(
            &t[3],
            [left, y, right, y + 22.0],
            crate::theme::palette().text_primary.rgb,
            1.0,
        );
        y += 34.0;
        let half = (right - left - 16.0) / 2.0;
        for (i, (x, color)) in [
            (left, accent),
            (
                left + half + 16.0,
                if contrast.is_some() {
                    crate::theme::palette().text_primary.rgb
                } else {
                    crate::theme::palette().danger_caption_close.rgb
                },
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let r = [x, y, x + half, y + 96.0];
            frame.rounded_fill(r, 8.0, crate::theme::palette().chrome.rgb);
            frame.rounded_outline(r, 8.0, 1.0, crate::theme::palette().border_subtle);
            let base = 4 + i * 4;
            frame.text_layout(
                &t[base],
                [x + 12.0, y + 10.0, x + half - 12.0, y + 28.0],
                color,
                1.0,
            );
            for line in 1..4 {
                let top = y + 12.0 + 18.0 * line as f32;
                frame.text_layout(
                    &t[base + line],
                    [x + 12.0, top, x + half - 12.0, top + 16.0],
                    crate::theme::palette().text_secondary.rgb,
                    1.0,
                );
            }
        }
        for i in 0..3 {
            let r = self.control_rect(Control::Option(i));
            let hovered = self.hover == Some(Control::Option(i));
            if hovered {
                frame.rounded_fill(
                    r,
                    crate::theme::metrics::CONTROL_RADIUS,
                    crate::theme::palette().bg_hover,
                );
            }
            let circle = [r[0] + 6.0, r[1] + 4.0, r[0] + 22.0, r[1] + 20.0];
            frame.rounded_outline(
                circle,
                8.0,
                1.5,
                if CHOICES[i] == self.choice {
                    accent
                } else {
                    crate::theme::palette().text_secondary.rgb
                },
            );
            if CHOICES[i] == self.choice {
                frame.rounded_fill(
                    [
                        circle[0] + 4.0,
                        circle[1] + 4.0,
                        circle[2] - 4.0,
                        circle[3] - 4.0,
                    ],
                    4.0,
                    accent,
                );
            }
            frame.text_layout(
                &t[12 + 2 * i],
                [r[0] + 32.0, r[1] + 2.0, r[2], r[1] + 22.0],
                crate::theme::palette().text_primary.rgb,
                1.0,
            );
            frame.text_layout(
                &t[13 + 2 * i],
                [r[0] + 32.0, r[1] + 22.0, r[2], r[1] + 38.0],
                crate::theme::palette().text_secondary.rgb,
                1.0,
            );
        }
        if self.conflict.permanent && !self.conflict.can_merge {
            let top = self.options_top() + 3.0 * 42.0;
            frame.text_layout(
                &t[18],
                [left, top + 2.0, right, top + 20.0],
                crate::theme::palette().danger_caption_close.rgb,
                1.0,
            );
        }
        let check = self.control_rect(Control::ApplyAll);
        let box_ = [
            check[0] + 6.0,
            check[1] + 6.0,
            check[0] + 22.0,
            check[1] + 22.0,
        ];
        if self.hover == Some(Control::ApplyAll) {
            frame.rounded_fill(
                check,
                crate::theme::metrics::CONTROL_RADIUS,
                crate::theme::palette().bg_hover,
            );
        }
        if self.apply_all {
            frame.rounded_fill(box_, crate::theme::metrics::CONTROL_RADIUS, accent);
            frame.text_layout(&t[22], box_, crate::theme::palette().content.rgb, 1.0);
        } else {
            frame.rounded_outline(
                box_,
                crate::theme::metrics::CONTROL_RADIUS,
                1.5,
                crate::theme::palette().text_secondary.rgb,
            );
        }
        frame.text_layout(
            &t[19],
            [check[0] + 32.0, check[1] + 4.0, check[2], check[1] + 24.0],
            crate::theme::palette().text_primary.rgb,
            1.0,
        );
        for (control, text, primary) in [
            (Control::Ok, &t[20], true),
            (Control::Cancel, &t[21], false),
        ] {
            let r = self.control_rect(control);
            let pressed = self.pressed == Some(control);
            let hovered = self.hover == Some(control);
            if crate::theme::palette().is_high_contrast {
                let p = crate::controls::button_paint(
                    crate::theme::palette(),
                    if primary {
                        crate::controls::ButtonStyle::Accent
                    } else {
                        crate::controls::ButtonStyle::Normal
                    },
                    true,
                    crate::controls::Visual {
                        hover: hovered,
                        pressed,
                        focused: false,
                    },
                );
                frame.rounded_fill(r, crate::theme::metrics::CONTROL_RADIUS, p.fill);
                frame.rounded_outline(r, crate::theme::metrics::CONTROL_RADIUS, 1., p.border);
                frame.text_layout(text, r, p.foreground, 1.);
                continue;
            }
            let (fill, ink) = if primary {
                (accent, crate::theme::palette().content.rgb)
            } else if pressed {
                (
                    crate::theme::palette()
                        .bg_active
                        .blend_over(crate::theme::palette().content.rgb),
                    crate::theme::palette().text_primary.rgb,
                )
            } else if hovered {
                (
                    crate::theme::palette()
                        .bg_hover
                        .blend_over(crate::theme::palette().content.rgb),
                    crate::theme::palette().text_primary.rgb,
                )
            } else {
                (
                    crate::theme::palette().bg_layer3.rgb,
                    crate::theme::palette().text_primary.rgb,
                )
            };
            frame.rounded_fill(r, crate::theme::metrics::CONTROL_RADIUS, fill);
            if primary && (hovered || pressed) {
                frame.rounded_fill_alpha(
                    r,
                    crate::theme::metrics::CONTROL_RADIUS,
                    crate::theme::badges::BLACK,
                    if pressed { 0.2 } else { 0.1 },
                );
            }
            frame.text_layout(text, r, ink, 1.0);
        }
        if self.keyboard {
            let r = self.control_rect(self.focus);
            frame.rounded_outline(
                [r[0] - 2.0, r[1] - 2.0, r[2] + 2.0, r[3] + 2.0],
                5.0,
                2.0,
                crate::theme::palette().text_primary.rgb,
            );
        }
    }
}

/// `yyyy-MM-dd HH:mm:ss` local time (legacy dialog format); empty when unknown.
pub fn local_time(time: std::time::SystemTime) -> String {
    use windows::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
    };
    let Ok(since) = time.duration_since(std::time::UNIX_EPOCH) else {
        return String::new();
    };
    let ticks = since.as_nanos() / 100 + 116_444_736_000_000_000;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: plain value conversions into stack outputs.
    let ok = unsafe {
        FileTimeToSystemTime(&ft, &mut utc).is_ok()
            && SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_ok()
    };
    if !ok {
        return String::new();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute, local.wSecond
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;
    fn dialog() -> ConflictDialog {
        let stamp = Stamp {
            size: 2048,
            modified: SystemTime::UNIX_EPOCH,
            is_dir: false,
        };
        let mut d = ConflictDialog::new(
            7,
            Conflict {
                node: 0,
                source: "D:\\s\\a.txt".into(),
                target: "D:\\d\\a.txt".into(),
                source_stamp: stamp.clone(),
                target_stamp: stamp,
                can_merge: false,
                permanent: false,
            },
            1,
            3,
        );
        d.area = [0.0, 0.0, 1200.0, 800.0];
        d
    }
    #[test]
    fn keep_both_is_default_and_enter_answers_esc_cancels() {
        let mut d = dialog();
        assert_eq!(d.choice, Resolution::KeepBoth);
        assert_eq!(
            d.key(Key::Enter),
            Some(Outcome::Answer(
                7,
                Answer {
                    resolution: Resolution::KeepBoth,
                    apply_to_rest: false
                }
            ))
        );
        assert_eq!(d.key(Key::Esc), Some(Outcome::Cancel(7)));
    }
    #[test]
    fn arrows_move_the_radio_and_tab_cycles_the_four_stops() {
        let mut d = dialog();
        d.key(Key::Up);
        assert_eq!(d.choice, Resolution::Replace);
        d.key(Key::Up);
        assert_eq!(d.choice, Resolution::Skip, "wraps");
        d.key(Key::Tab { back: false });
        assert_eq!(d.focus, Control::ApplyAll);
        assert_eq!(d.key(Key::Space), None);
        assert!(d.apply_all);
        d.key(Key::Tab { back: false });
        d.key(Key::Tab { back: false });
        assert_eq!(d.focus, Control::Cancel);
        assert_eq!(
            d.key(Key::Enter),
            Some(Outcome::Cancel(7)),
            "Enter on Cancel cancels"
        );
        d.key(Key::Tab { back: false });
        assert_eq!(d.focus, Control::Option(2), "back to the checked option");
        d.key(Key::Tab { back: true });
        assert_eq!(d.focus, Control::Cancel);
        d.focus = Control::Ok;
        assert_eq!(
            d.key(Key::Space),
            Some(Outcome::Answer(
                7,
                Answer {
                    resolution: Resolution::Skip,
                    apply_to_rest: true
                }
            ))
        );
    }
    #[test]
    fn mouse_hits_every_control_inside_the_centred_card() {
        let d = dialog();
        let card = d.card();
        assert_eq!((card[0] + card[2]) / 2.0, 600.0);
        assert_eq!(card[2] - card[0], WIDTH);
        for c in [
            Control::Option(0),
            Control::Option(1),
            Control::Option(2),
            Control::ApplyAll,
            Control::Ok,
            Control::Cancel,
        ] {
            let r = d.control_rect(c);
            assert!(
                r[0] >= card[0] && r[2] <= card[2] && r[1] >= card[1] && r[3] <= card[3],
                "{c:?}"
            );
            assert_eq!(d.hit((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0), Some(c));
        }
        assert_eq!(d.hit(card[0] + 30.0, card[1] + 5.0), None);
    }
    #[test]
    fn local_time_format() {
        let t = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400 * 365);
        let s = local_time(t);
        assert_eq!(s.len(), 19);
        assert!(
            s.starts_with("1970-12-31") || s.starts_with("1971-01-01"),
            "{s}"
        );
    }
}
