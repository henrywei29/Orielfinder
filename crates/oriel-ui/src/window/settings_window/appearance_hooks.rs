//! Dev input follows the same picker, Radio and native EDIT paths as real input.
use super::*;
use oriel_core::json::json;
impl State {
    pub(super) fn appearance_hook(&mut self, op: &str) -> bool {
        if op == "accent-drag-end" {
            self.dragging = false;
            self.dirty = true;
            return true;
        }
        if let Some((part, coords)) = op
            .strip_prefix("accent-drag:")
            .and_then(|s| s.split_once(':'))
        {
            if let Some((x, y)) = coords
                .split_once(',')
                .and_then(|(x, y)| Some((x.parse::<f64>().ok()?, y.parse::<f64>().ok()?)))
            {
                self.accent_step(part, x, y);
            }
            return true;
        }
        if let Some(name) = op.strip_prefix("click:appearance.theme.") {
            if self.navigation.page != Page::Appearance {
                return true;
            }
            let Some(index) = self
                .page()
                .controls
                .iter()
                .position(|c| c.id == "appearance.theme")
            else {
                return true;
            };
            let Some(card) = appearance_page::THEMES
                .iter()
                .position(|(key, _)| *key == name)
            else {
                return true;
            };
            self.focus = Focus::Control(index);
            self.reveal_control(index);
            let r = controls::Radio::card_rect(card, self.card_rect(index));
            let bounds = self.card_rect(index);
            let start = Instant::now();
            if self.page_mut().controls[index].click(
                [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5],
                bounds,
                now_ms(),
            ) {
                self.changed(index, start);
            }
            return true;
        }
        if let Some(key) = op.strip_prefix("key:Shift+") {
            let key = match key {
                "Left" => Key::Left,
                "Right" => Key::Right,
                "Up" => Key::Up,
                "Down" => Key::Down,
                _ => return false,
            };
            return self.accent_key(key, true);
        }
        false
    }
    pub(super) fn accent_state(&self) -> Value {
        let hsv = self.pages[Page::Appearance as usize]
            .as_ref()
            .and_then(|p| {
                p.controls.iter().find_map(|c| {
                    if let Kind::ColorBox(h) = c.kind {
                        Some(h)
                    } else {
                        None
                    }
                })
            })
            .unwrap_or_else(|| accent_picker::initial_hsv(&self.settings));
        json!({"open": self.settings.get_bool("UseCustomAccent").unwrap_or(false), "hsv": {"h":hsv.h,"s":hsv.s,"v":hsv.v}, "hex":controls::color::format_hex(hsv.rgb())})
    }
    pub(super) fn tag_names_state(&self) -> Value {
        let store = tags::store();
        Value::Object(oriel_core::tags::COLORS.into_iter().map(|color| {
            let name = store.as_ref().and_then(|s| s.get_name(color)).unwrap_or_default();
            (color.as_str().into(), json!({"custom":name,"display":tags::display_name(language::strings(),color)}))
        }).collect())
    }
}
