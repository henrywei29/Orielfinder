use super::*;

#[cfg(not(feature = "release"))]
impl State {
    pub(in crate::window::settings_window) fn shortcuts_hook(&mut self, op: &str) -> bool {
        if let Some(chord) = op.strip_prefix("keys:record:") {
            if self.navigation.page == Page::Shortcuts {
                if let Ok(chord) = chord.parse() {
                    self.shortcuts_record(chord);
                }
            }
            return true;
        }
        if op == "keys:state" {
            if self.navigation.page == Page::Shortcuts {
                self.paint();
            }
            self.keys_state();
            return true;
        }
        if let Some(id) = op
            .strip_prefix("click:")
            .filter(|id| id.starts_with("shortcuts."))
        {
            if self.navigation.page == Page::Shortcuts {
                let index = self.shortcuts.as_ref().and_then(|v| {
                    let id = if matches!(v.editor.prompt, Some(Prompt::Leave(_))) {
                        match id {
                            "shortcuts.save" => "shortcuts.prompt.save",
                            "shortcuts.discard" => "shortcuts.confirm",
                            _ => id,
                        }
                    } else {
                        id
                    };
                    v.buttons
                        .iter()
                        .position(|b| b.control.id == id && b.visible && b.control.enabled)
                });
                if let Some(i) = index {
                    if let Some(v) = &self.shortcuts {
                        if v.editor.prompt.is_none() {
                            let rect = v.buttons[i].rect;
                            self.page_mut().scroll.reveal(rect[1], rect[3] + 30.);
                        }
                    }
                    self.shortcuts_action(i);
                }
            }
            return true;
        }
        if let Some(chord) = op.strip_prefix("key:") {
            if self
                .shortcuts
                .as_ref()
                .is_some_and(|v| v.editor.recording())
            {
                if let Ok(chord) = chord.parse() {
                    self.shortcuts_record(chord);
                }
                return true;
            }
        }
        false
    }
    fn keys_state(&self) {
        use oriel_core::json::json;
        let v = self.shortcuts.as_ref();
        let rows = v.map(|v|v.rows.iter().map(|r| {
            let a = &r.data;
            json!({"id":r.entry.id,"name":a.name,"keys":r.keys,"modified":r.modified,"remappable":r.entry.remappable,"category":v.categories[r.category].id})
        }).collect::<Vec<_>>()).unwrap_or_default();
        let controls = v.map(|v|v.buttons.iter().map(|b| {
            let a = b.control.data();
            json!({"id":b.control.id,"name":a.name,"role":format!("{:?}",a.role),"enabled":a.enabled,"visible":b.visible,"tooltip":b.control.tooltip})
        }).collect::<Vec<_>>()).unwrap_or_default();
        let collapsed = v
            .map(|v| {
                v.categories
                    .iter()
                    .filter(|c| c.collapse.collapsed)
                    .map(|c| c.id)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        record(
            &self.diag,
            "keys_state",
            &[
                (
                    "recording",
                    &v.is_some_and(|v| v.editor.recording()).to_string(),
                ),
                ("target", v.and_then(|v| v.editor.target).unwrap_or("")),
                (
                    "pending",
                    &v.and_then(|v| v.editor.pending)
                        .map(|k| k.to_string())
                        .unwrap_or_default(),
                ),
                (
                    "changed",
                    &v.is_some_and(|v| v.editor.bindings.changed()).to_string(),
                ),
                ("saving", &v.is_some_and(|v| v.editor.saving).to_string()),
                ("saved", &v.is_some_and(|v| v.editor.saved).to_string()),
                (
                    "conflict",
                    &v.map_or_else(String::new, |v| format!("{:?}", v.editor.conflict)),
                ),
                (
                    "prompt",
                    &v.and_then(|v| v.editor.prompt)
                        .map(|p| format!("{p:?}"))
                        .unwrap_or_default(),
                ),
                ("global_blocked", &hub::recording_shortcut().to_string()),
                ("rows", &json!(rows).to_string()),
                ("viewport", &json!(v.map(|v| v.frame)).to_string()),
                (
                    "recording_rect",
                    &json!(v.and_then(|v| v.recording_rect().map(|r| v.translated(r, false))))
                        .to_string(),
                ),
                (
                    "prompt_rect",
                    &json!(v
                        .filter(|v| v.editor.prompt.is_some())
                        .map(|v| v.translated(v.prompt_rect, true)))
                    .to_string(),
                ),
                ("controls", &json!(controls).to_string()),
                ("collapsed", &json!(collapsed).to_string()),
                ("anim_running", &v.is_some_and(View::running).to_string()),
            ],
        );
    }
}
