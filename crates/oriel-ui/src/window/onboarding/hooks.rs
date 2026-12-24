//! Dev-only owned messages. Keys and clicks call the real input handlers.
use super::*;
use oriel_core::json::json;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::window) enum Op {
    Open,
    State,
    Key(Key),
    Click(Target),
}
fn parse(op: &str) -> Option<Op> {
    match op {
        "open" => Some(Op::Open),
        "state" => Some(Op::State),
        "key:Left" => Some(Op::Key(Key::Left)),
        "key:Right" => Some(Op::Key(Key::Right)),
        "key:Enter" => Some(Op::Key(Key::Enter)),
        "key:Esc" => Some(Op::Key(Key::Esc)),
        _ => op
            .strip_prefix("click:")
            .and_then(Target::parse)
            .map(Op::Click),
    }
}
fn rejected(diag: &SharedDiagnostics, reason: &str) {
    record(diag, "onboarding_hook_rejected", &[("reason", reason)]);
}
pub(in crate::window) fn test_hook(a: &mut App, step: &str) -> bool {
    let Some(op) = step.strip_prefix("onboarding:") else {
        return false;
    };
    let Some(op) = parse(op) else {
        rejected(&a.diag, "malformed_op");
        return true;
    };
    match op {
        Op::Open => {
            if let Some(main) = hub::first_main().filter(|e| e.hwnd != 0) {
                hub::open_onboarding(HWND(main.hwnd as _), Reason::Hook, Instant::now());
            } else {
                rejected(&a.diag, "first_main_unavailable");
            }
        }
        Op::State if hub::tool_entry(registry::ToolKind::Onboarding).is_none() => {
            let s = a.store.snapshot();
            emit(
                &a.diag,
                json!({"open":false,"page":0,"pages":PAGES,"transitioning":false,
                "theme":s.get_string("Theme").unwrap_or_else(||"system".into()),
                "completed":s.get_bool("OnboardingCompleted").unwrap_or(false),"disabled":s.get_bool("OnboardingDisabled").unwrap_or(false),
                "dfm_enabled":model::default_fm_enabled(),"anim":appearance::animations_enabled(&s),
                "hwnd_rect":null,"owner":0,"thread_id_differs_from_main":false}),
            );
        }
        op => {
            if let Some(entry) = hub::tool_entry(registry::ToolKind::Onboarding) {
                if !hub::onboarding_message(entry.no, Message::Hook(op)) {
                    rejected(&a.diag, "window_unavailable");
                }
            } else {
                rejected(&a.diag, "window_closed");
            }
        }
    }
    true
}
fn emit(diag: &SharedDiagnostics, value: Value) {
    let mut owned: Vec<(String, String)> = value
        .as_object()
        .into_iter()
        .flat_map(|o| o.iter())
        .map(|(key, value)| {
            (
                key.clone(),
                value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string()),
            )
        })
        .collect();
    owned.push(("data".into(), value.to_string()));
    let fields: Vec<_> = owned
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    record(diag, "onboarding_state", &fields);
}
impl State {
    pub(super) fn hook(&mut self, op: Op) {
        match op {
            Op::Key(key) => self.key(key),
            Op::Click(target) => {
                if !self.activate(target) {
                    rejected(&self.diag, "inactive_or_disabled_control");
                }
            }
            Op::State => {
                let s = self.store.snapshot();
                let mut rect = RECT::default();
                // SAFETY: read-only geometry of this UI thread's live popup.
                unsafe {
                    let _ = GetWindowRect(self.hwnd, &mut rect);
                }
                // SAFETY: reads this UI thread's identifier only.
                let thread = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
                let scale = self.g.dpi().max(96.) / 96.;
                let controls:Vec<_>=self.widgets().map(|w|json!({"id":w.target.id(),"name":w.control.name,
                    "enabled":w.control.enabled,"role":format!("{:?}",w.control.data().role),
                    "checked":match &w.control.kind {crate::controls::Kind::Radio(r)=>r.selected==0,crate::controls::Kind::Toggle(v)=>*v,_=>!w.control.badge.is_empty()},
                    "focused":self.focus==Some(w.target)})).collect();
                emit(
                    &self.diag,
                    json!({"open":!self.closing,"page":self.nav.page,"pages":PAGES,"transitioning":self.transition.running,
                    "theme":s.get_string("Theme").unwrap_or_else(||"system".into()),
                    "completed":s.get_bool("OnboardingCompleted").unwrap_or(false),"disabled":s.get_bool("OnboardingDisabled").unwrap_or(false),
                    "dfm_enabled":model::default_fm_enabled(),"dfm_checked":self.default_fm,"anim":appearance::animations_enabled(&s),
                    "hwnd":self.hwnd.0 as isize,"hwnd_rect":{"physical":[rect.left,rect.top,rect.right,rect.bottom],"dip":[(rect.right-rect.left) as f32/scale,(rect.bottom-rect.top) as f32/scale]},
                    "owner":0,"requested_by":self.requested_by,"thread_id":thread,"main_thread_id":self.main_thread,"thread_id_differs_from_main":thread!=self.main_thread,
                    "timer_running":self.timer_running,"demo_running":self.demos[self.nav.page].running,
                    "demo_elapsed_ms":self.demos[self.nav.page].elapsed,
                    "palette":self.palette.name,"high_contrast":self.palette.palette.is_high_contrast,
                    "prepared_pages":self.prepared,"controls":controls}),
                );
            }
            Op::Open => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hooks_accept_only_supported_keys_and_exact_control_ids() {
        assert_eq!(parse("open"), Some(Op::Open));
        assert_eq!(parse("state"), Some(Op::State));
        assert_eq!(parse("key:Right"), Some(Op::Key(Key::Right)));
        assert_eq!(parse("key:Esc"), Some(Op::Key(Key::Esc)));
        assert_eq!(parse("click:theme.dark"), Some(Op::Click(Target::Theme(2))));
        assert_eq!(parse("click:dot.5"), Some(Op::Click(Target::Dot(5))));
        for op in [
            "open:extra",
            "state:extra",
            "key:right",
            "key:Right:extra",
            "key:Escape",
            "click:dot.6",
            "click:dot.01",
            "click:theme.custom",
            "click:",
            "",
        ] {
            assert_eq!(parse(op), None, "{op}");
        }
    }
}
