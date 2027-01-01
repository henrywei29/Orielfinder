//! Badge status tooltip. Shares the existing pane tooltip timer; no polling.
use super::*;
use crate::views::{Item, ViewMode};
use oriel_fs::cloud::CloudState;

pub(super) struct Tooltip {
    key: (usize, u32, u64),
    state: CloudState,
    anchor: [f32; 4],
    visible: bool,
    text: Option<oriel_render::TextLayout>,
}
impl Tooltip {
    pub(super) fn show(&mut self) {
        self.visible = true;
    }
    pub(super) fn draw(&self, frame: &oriel_render::Frame<'_>, client: [f32; 2]) {
        if self.visible {
            if let Some(text) = &self.text {
                crate::window::tooltip::draw(frame, text, self.anchor, client, false);
            }
        }
    }
}
impl Pane<'_> {
    #[cfg(not(feature = "release"))]
    pub(crate) fn take_cloud_roots_hook(&mut self) -> Option<String> {
        take_launch_roots(&mut self.w.test_hook.as_mut()?.ops)
    }
    pub(super) fn update_cloud_hover(&mut self, ctx: &mut PaneContext<'_>, point: POINT) {
        let at = [point.x as f32, point.y as f32];
        let hit = if self.s.views.mode == ViewMode::MillerColumns {
            self.s.views.miller.cloud_hover(&self.s.model, at)
        } else {
            self.s
                .views
                .active()
                .item_at(&self.s.model, at[0], at[1])
                .and_then(|item| {
                    let Item::Entry(id) = item else {
                        return None;
                    };
                    Some((
                        usize::MAX,
                        id,
                        self.s.model.text_generation,
                        self.s.model.cloud_state(id)?,
                    ))
                })
        };
        let key = hit.map(|(column, id, generation, _)| (column, id, generation));
        if self.s.cloud_tip.as_ref().map(|t| t.key) == key {
            return;
        }
        self.hide_tooltip(ctx);
        if let Some((column, id, generation, state)) = hit {
            let scale = ctx.g.dpi().max(96.) / 96.;
            self.s.cloud_tip = Some(Tooltip {
                key: (column, id, generation),
                state,
                anchor: [
                    at[0] / scale,
                    at[1] / scale,
                    at[0] / scale,
                    at[1] / scale + 12.,
                ],
                visible: false,
                text: None,
            });
            platform::set_timer(ctx.hwnd, TIMER_TOOLTIP, crate::window::tooltip::DELAY_MS);
        }
        ctx.changed(true);
    }
    pub(super) fn prepare_cloud_tip(&mut self, ctx: &PaneContext<'_>) {
        let Some(tip) = self.s.cloud_tip.as_mut() else {
            return;
        };
        let model = if tip.key.0 == usize::MAX {
            Some(&self.s.model)
        } else {
            self.s.views.miller.model_at(&self.s.model, tip.key.0)
        };
        let Some(model) = model else {
            self.s.cloud_tip = None;
            return;
        };
        if model.text_generation != tip.key.2 || model.cloud_state(tip.key.1) != Some(tip.state) {
            self.s.cloud_tip = None;
            return;
        }
        if tip.visible && tip.text.is_none() {
            if let Some(engine) = ctx.text.as_ref() {
                tip.text = engine
                    .layout(
                        &self
                            .s
                            .model
                            .strings
                            .cloud_status(tip.state)
                            .encode_utf16()
                            .collect::<Vec<_>>(),
                        340.,
                        20.,
                        oriel_render::TextStyle::Secondary,
                        false,
                    )
                    .ok();
            }
        }
    }
}
#[cfg(not(feature = "release"))]
fn take_launch_roots(steps: &mut Vec<String>) -> Option<String> {
    steps.first()?.strip_prefix("cloud:roots:")?;
    Some(steps.remove(0)["cloud:".len()..].to_owned())
}
#[cfg(all(test, not(feature = "release")))]
#[test]
fn launch_hook_extracts_roots_before_discovery_and_leaves_follow_up_actions() {
    let cli = oriel_core::cli::Cli::parse([
        "--test-hook".into(),
        r#"ops=cloud:roots:[{"path":"D:\\project\\Orielfolder\\oriel-tests\\runs\\cargo\\m8-cloud\\root","label":"FakeCloud"}]+cloud:state"#
            .into(),
    ])
    .unwrap();
    let mut steps = cli.test_hook.unwrap().ops;
    assert!(take_launch_roots(&mut steps)
        .unwrap()
        .starts_with("roots:["));
    assert_eq!(steps, ["cloud:state"]);
}

#[cfg(all(test, not(feature = "release")))]
#[test]
fn launch_roots_json_keeps_plus_and_semicolon_in_paths_and_labels() {
    let json = r#"[{"path":"D:\\cloud+folder;local","label":"Fake+Cloud;Local"}]"#;
    let cli = oriel_core::cli::Cli::parse([
        "--test-hook".into(),
        format!("ops=cloud:roots:{json}+cloud:state;no_watch").into(),
    ])
    .unwrap();
    let mut hook = cli.test_hook.unwrap();
    assert_eq!(
        take_launch_roots(&mut hook.ops),
        Some(format!("roots:{json}"))
    );
    assert_eq!(hook.ops, ["cloud:state"]);
    assert!(hook.no_watch);
}

#[cfg(all(test, not(feature = "release")))]
#[test]
fn launch_extraction_preserves_mid_queue_roots_and_actual_dequeue_order() {
    let root = r#"cloud:roots:[{"path":"D:\\project\\Orielfolder\\oriel-tests\\runs\\cargo\\m8-cloud\\root","label":"FakeCloud"}]"#;
    for (actions, expected_start, expected_steps) in [
        (
            format!("{root}+cloud:state+cloud:state"),
            true,
            vec!["cloud:state", "cloud:state"],
        ),
        (
            format!("cloud:state+{root}+cloud:state"),
            false,
            vec!["cloud:state", root, "cloud:state"],
        ),
    ] {
        let cli =
            oriel_core::cli::Cli::parse(["--test-hook".into(), format!("ops={actions}").into()])
                .unwrap();
        let mut steps = cli.test_hook.unwrap().ops;
        assert_eq!(take_launch_roots(&mut steps).is_some(), expected_start);
        for expected in expected_steps {
            assert_eq!(
                super::ops::take_test_op(&mut steps).as_deref(),
                Some(expected)
            );
        }
        assert_eq!(super::ops::take_test_op(&mut steps), None);
    }
}
