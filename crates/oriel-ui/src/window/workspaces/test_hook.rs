use super::*;

thread_local! { static CONFIRM: Cell<bool> = const { Cell::new(false) }; }

pub(in crate::window) fn run_pending_test(hwnd: HWND) {
    let Some(step) = with_app(|a| a.tabs.workspace_test.take()).flatten() else {
        return;
    };
    run(hwnd, |ui| ui.test_step(&step));
}

impl WorkspaceUi {
    fn test_step(&self, step: &str) {
        let (verb, rest) = step.split_once(':').unwrap_or((step, ""));
        match verb {
            "confirm" => CONFIRM.set(rest == "yes"),
            "save" => self.save(rest, |_| CONFIRM.replace(false)),
            "state" => self.test_state(),
            "restore" | "delete" | "rename" => {
                let (name, new_name) = if verb == "rename" {
                    let Some(pair) = rest.split_once(':') else {
                        return;
                    };
                    pair
                } else {
                    (rest, "")
                };
                let Some(entry) = self.store.find(name) else {
                    self.missing();
                    return;
                };
                match verb {
                    "restore" => self.restore(entry),
                    "delete" => self.delete(&entry, CONFIRM.replace(false)),
                    _ => self.rename(&entry, new_name),
                }
            }
            "show-menu" => {
                let Some(preview) = self.preview("menu", rest) else {
                    return;
                };
                let anchor =
                    with_app(|a| a.ui.rects.get(a.ui.content).map(|r| [r.left, r.top])).flatten();
                if let Some(anchor) = anchor {
                    native::menu(self.hwnd, anchor, &self.menu_model(), Some(preview));
                }
            }
            "show-save" => {
                let (ms, name) = rest.split_once(':').unwrap_or((rest, ""));
                if let Some(preview) = self.preview("save", ms) {
                    self.name_dialog(false, name, Some(preview));
                }
            }
            "show-overwrite" | "show-delete" => {
                let Some((name, ms)) = rest.rsplit_once(':') else {
                    return;
                };
                let delete = verb == "show-delete";
                let what = if delete { "delete" } else { "overwrite" };
                if let Some(preview) = self.preview(what, ms) {
                    self.confirm(delete, name, Some(preview));
                }
            }
            _ => {}
        }
    }

    fn preview(&self, what: &'static str, ms: &str) -> Option<native::Preview> {
        // Keep the delay within Win32's USER_TIMER_MAXIMUM.
        let ms = ms.parse::<u32>().ok()?.clamp(1, i32::MAX as u32);
        Some(native::Preview {
            what,
            ms,
            diag: self.diag.clone(),
        })
    }

    fn test_state(&self) {
        let entries = self.store.list();
        let mut fields = vec![("count".to_owned(), entries.len().to_string())];
        for (index, entry) in entries.into_iter().enumerate() {
            for (key, value) in [
                ("name", entry.name),
                ("id", entry.id),
                ("tabs", entry.session.tabs.len().to_string()),
                ("active", entry.session.active.to_string()),
                ("created", entry.created_at),
                ("last_used", entry.last_used_at),
            ] {
                fields.push((format!("ws_{index}_{key}"), value));
            }
        }
        let fields: Vec<_> = fields
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        self.event("ws_state", &fields);
    }
}
