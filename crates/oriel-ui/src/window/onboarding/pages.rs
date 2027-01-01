//! Cached geometry/text; finite demo frames only change transforms and opacity.
use super::animation::{Demo, Group, Motion};
use super::*;
use crate::{
    controls::{self, ButtonStyle, Control, Kind, Radio, Visual},
    theme::{PaintColor, Palette},
};
use oriel_core::catalogue::{format_pattern, Key as TextKey};
use oriel_render::{TextLayout, TextStyle};

pub(super) const TITLES: [TextKey; PAGES] = [
    TextKey::Onboarding_WelcomeTitle,
    TextKey::Onboarding_MillerTitle,
    TextKey::Onboarding_TabsTitle,
    TextKey::Onboarding_ShelfTitle,
    TextKey::Onboarding_ThemeTitle,
    TextKey::Onboarding_ShortcutsTitle,
];
const BODIES: [Option<TextKey>; PAGES] = [
    Some(TextKey::Onboarding_WelcomeSubtitle),
    Some(TextKey::Onboarding_MillerBody),
    Some(TextKey::Onboarding_TabsBody),
    Some(TextKey::Onboarding_ShelfBody),
    Some(TextKey::Onboarding_ThemeBody),
    None,
];
pub(super) const SHORTCUTS: [(&[&str], TextKey); 8] = [
    (&["span.quickLook.toggle"], TextKey::Shortcuts_QuickLook),
    (&["span.window.settings"], TextKey::Text_OpenSettings),
    (&["span.tab.new"], TextKey::Help_NewTab),
    (&["span.view.splitView"], TextKey::Text_ToggleSplitView),
    (&["span.edit.rename"], TextKey::Rename),
    (&["span.navigate.search"], TextKey::Shortcut_Search),
    (
        &["span.navigate.back", "span.navigate.forward"],
        TextKey::Onboarding_BackForward,
    ),
    (&["span.help.open"], TextKey::Text_KeyboardShortcuts),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::window) enum Target {
    Theme(usize),
    DefaultFM,
    LegacyImport,
    Dot(usize),
    Next,
    Done,
}
impl Target {
    pub fn id(self) -> &'static str {
        match self {
            Self::Theme(0) => "theme.system",
            Self::Theme(1) => "theme.light",
            Self::Theme(_) => "theme.dark",
            Self::DefaultFM => "defaultFM",
            Self::Dot(0) => "dot.0",
            Self::Dot(1) => "dot.1",
            Self::Dot(2) => "dot.2",
            Self::Dot(3) => "dot.3",
            Self::Dot(4) => "dot.4",
            Self::Dot(_) => "dot.5",
            Self::Next => "next",
            Self::LegacyImport => "legacyImport",
            Self::Done => "done",
        }
    }
    #[cfg(not(feature = "release"))]
    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "theme.system" => Some(Self::Theme(0)),
            "theme.light" => Some(Self::Theme(1)),
            "theme.dark" => Some(Self::Theme(2)),
            "defaultFM" => Some(Self::DefaultFM),
            "next" => Some(Self::Next),
            "legacyImport" => Some(Self::LegacyImport),
            "done" => Some(Self::Done),
            _ => id
                .strip_prefix("dot.")
                .and_then(|s| s.parse::<usize>().ok())
                .filter(|i| *i < PAGES && id == Self::Dot(*i).id())
                .map(Self::Dot),
        }
    }
}

enum ItemKind {
    Box {
        fill: PaintColor,
        border: PaintColor,
        radius: f32,
    },
    Text {
        layout: TextLayout,
        color: PaintColor,
    },
    Artwork(TextLayout),
}
struct Item {
    rect: [f32; 4],
    kind: ItemKind,
    group: Group,
}
pub(super) struct Widget {
    pub target: Target,
    pub rect: [f32; 4],
    pub control: Control,
    text: TextLayout,
    tip: Option<TextLayout>,
    group: Group,
}
pub(super) struct Scene {
    items: Vec<Item>,
    pub widgets: Vec<Widget>,
    pub height: f32,
    pub origin: f32,
    group: Group,
    bounds: [Option<[f32; 4]>; Group::COUNT],
}
/// Shared, stack-only drawing state for all pages in one Present.
pub(super) struct Paint<'a> {
    pub palette: Palette,
    pub hover: Option<Target>,
    pub pressed: Option<Target>,
    pub focus: Option<Target>,
    pub image: Option<&'a controls::ControlImage>,
}
impl Default for Scene {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            widgets: Vec::new(),
            height: 0.,
            origin: 0.,
            group: Group::Still,
            bounds: [None; Group::COUNT],
        }
    }
}

pub(super) fn contains(r: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[2] && p[1] >= r[1] && p[1] < r[3]
}
fn shifted(mut r: [f32; 4], x: f32, y: f32) -> [f32; 4] {
    r[0] += x;
    r[2] += x;
    r[1] += y;
    r[3] += y;
    r
}
fn text_height(t: &TextLayout) -> f32 {
    let b = t.bounds();
    (b[3] - b[1]).max(1.)
}
fn wrapped(
    engine: &TextEngine,
    text: &str,
    width: f32,
    size: f32,
    center: bool,
) -> Result<TextLayout> {
    engine.layout_wrapped(
        &text.encode_utf16().collect::<Vec<_>>(),
        width.max(1.),
        size * 1.2 * 64.,
        size,
        64,
        center,
    )
}
fn tab_caption(engine: &TextEngine, text: &str, width: f32, size: f32) -> Result<TextLayout> {
    let layout = engine.layout_sized(
        &text.encode_utf16().collect::<Vec<_>>(),
        width.max(1.),
        size * 2.,
        TextStyle::Name,
        false,
        Some(size),
    )?;
    layout.center()?;
    Ok(layout)
}
impl Scene {
    fn panel(&mut self, rect: [f32; 4], fill: PaintColor, border: PaintColor, radius: f32) {
        self.items.push(Item {
            rect,
            group: self.group,
            kind: ItemKind::Box {
                fill,
                border,
                radius,
            },
        });
    }
    fn text(
        &mut self,
        engine: &TextEngine,
        text: &str,
        rect: [f32; 4],
        size: f32,
        color: PaintColor,
        center: bool,
    ) -> Result<f32> {
        let layout = wrapped(engine, text, rect[2] - rect[0], size, center)?;
        let height = text_height(&layout);
        let origin = rect[1] - layout.bounds()[1];
        self.items.push(Item {
            rect: [rect[0], origin, rect[2], origin + height],
            group: self.group,
            kind: ItemKind::Text { layout, color },
        });
        Ok(height)
    }
    fn label(
        &mut self,
        engine: &TextEngine,
        key: TextKey,
        rect: [f32; 4],
        size: f32,
        color: PaintColor,
        center: bool,
    ) -> Result<f32> {
        self.text(
            engine,
            language::strings().t(key),
            rect,
            size,
            color,
            center,
        )
    }
    fn tab_label(
        &mut self,
        engine: &TextEngine,
        key: TextKey,
        rect: [f32; 4],
        size: f32,
        color: PaintColor,
    ) -> Result<()> {
        let layout = tab_caption(engine, language::strings().t(key), rect[2] - rect[0], size)?;
        let height = text_height(&layout);
        let origin = rect[1] - layout.bounds()[1];
        self.items.push(Item {
            rect: [rect[0], origin, rect[2], origin + height],
            group: self.group,
            kind: ItemKind::Text { layout, color },
        });
        Ok(())
    }
    fn widget(
        &mut self,
        engine: &TextEngine,
        target: Target,
        name: &str,
        rect: [f32; 4],
        kind: Kind,
        size: f32,
    ) -> Result<()> {
        let control = Control::new(target.id(), name, kind);
        let text = wrapped(engine, name, (rect[2] - rect[0] - 32.).max(1.), size, true)?;
        self.widgets.push(Widget {
            target,
            rect,
            control,
            text,
            tip: None,
            group: self.group,
        });
        Ok(())
    }
    pub fn finish_layout(&mut self, viewport: f32) {
        self.origin = ((viewport - self.height) * 0.5).max(16.);
        self.bounds = [None; Group::COUNT];
        for (group, r) in self
            .items
            .iter()
            .map(|i| (i.group, i.rect))
            .chain(self.widgets.iter().map(|w| (w.group, w.rect)))
        {
            let b = &mut self.bounds[group.index()];
            *b = Some(b.map_or(r, |b| {
                [
                    b[0].min(r[0]),
                    b[1].min(r[1]),
                    b[2].max(r[2]),
                    b[3].max(r[3]),
                ]
            }));
        }
    }
    pub fn max_scroll(&self, viewport: f32) -> f32 {
        (self.height + self.origin + 16. - viewport).max(0.)
    }
    pub fn hit(&self, point: [f32; 2], scroll: f32, pose: model::Pose) -> Option<Target> {
        self.hit_animated(point, scroll, pose, &Demo::default())
    }
    pub fn hit_animated(
        &self,
        point: [f32; 2],
        scroll: f32,
        pose: model::Pose,
        demo: &Demo,
    ) -> Option<Target> {
        if pose.opacity <= 0. {
            return None;
        }
        let p = [point[0] - pose.x, point[1] - self.origin + scroll];
        self.widgets
            .iter()
            .find(|w| {
                let m = demo.motion(w.group);
                w.control.enabled
                    && m.opacity > 0.
                    && contains(shifted(w.rect, m.offset[0], m.offset[1]), p)
            })
            .map(|w| w.target)
    }
    fn motions(&self, demo: &Demo) -> [Motion; Group::COUNT] {
        // One stack table per scene/frame, not one easing calculation per item.
        let mut motions = [Motion::default(); Group::COUNT];
        for group in [
            Group::Icon,
            Group::Title,
            Group::Subtitle,
            Group::Column(0),
            Group::Column(1),
            Group::Column(2),
            Group::Rest,
            Group::DraggedTab,
            Group::Detached,
            Group::Shelf,
            Group::Option(0),
            Group::Option(1),
            Group::Option(2),
            Group::Shortcut(0),
            Group::Shortcut(1),
            Group::Shortcut(2),
            Group::Shortcut(3),
        ] {
            let mut m = demo.motion(group);
            if group == Group::Shelf {
                m.offset[0] *= self.bounds[group.index()].map_or(0., |b| b[2] - b[0]);
            }
            motions[group.index()] = m;
        }
        if let (Some(vacated), Some(following)) = (
            self.bounds[Group::DraggedTab.index()],
            self.bounds[Group::FollowingTab.index()],
        ) {
            // Reuse the new window's eased progress, including the instant end frame.
            let progress = motions[Group::Detached.index()].opacity;
            motions[Group::FollowingTab.index()].offset[0] = (vacated[0] - following[0]) * progress;
        }
        motions
    }
    pub fn draw(
        &self,
        frame: &Frame<'_>,
        paint: &Paint<'_>,
        pose: model::Pose,
        scroll: f32,
        demo: &Demo,
    ) {
        let &Paint {
            palette: p,
            hover,
            pressed,
            focus,
            image,
        } = paint;
        if pose.opacity <= 0. {
            return;
        }
        let y = self.origin - scroll;
        let motions = self.motions(demo);
        let alpha_for = |m: Motion| {
            let opacity = pose.opacity * m.opacity;
            if p.is_high_contrast && opacity > 0. {
                1.
            } else {
                opacity
            }
        };
        for w in &self.widgets {
            let m = motions[w.group.index()];
            let alpha = alpha_for(m);
            if alpha <= 0. {
                continue;
            }
            let r = shifted(w.rect, pose.x + m.offset[0], y + m.offset[1]);
            let v = Visual {
                hover: hover == Some(w.target),
                pressed: pressed == Some(w.target),
                focused: focus == Some(w.target),
            };
            match w.target {
                Target::Next | Target::Done => {
                    let bp = controls::button_paint(p, ButtonStyle::Accent, true, v);
                    frame.rounded_fill_alpha(
                        r,
                        crate::theme::metrics::CONTROL_RADIUS,
                        bp.fill,
                        alpha,
                    );
                }
                Target::Dot(_) => {
                    let selected = !w.control.badge.is_empty();
                    let cx = (r[0] + r[2]) * 0.5;
                    let cy = (r[1] + r[3]) * 0.5;
                    let half = if selected { 12. } else { 4. };
                    frame.rounded_fill_alpha(
                        [cx - half, cy - 4., cx + half, cy + 4.],
                        4.,
                        if selected {
                            p.accent
                        } else if v.hover {
                            p.text_secondary
                        } else {
                            p.border_control
                        },
                        alpha,
                    );
                }
                Target::Theme(_) | Target::DefaultFM | Target::LegacyImport => {
                    frame.rounded_fill_alpha(
                        r,
                        crate::theme::metrics::CARD_RADIUS,
                        if v.hover { p.bg_hover } else { p.card },
                        alpha,
                    );
                    let selected = matches!(&w.control.kind, Kind::Radio(r) if r.selected == 0);
                    frame.rounded_outline_alpha(
                        r,
                        crate::theme::metrics::CARD_RADIUS,
                        if selected { 2. } else { 1. },
                        if selected { p.accent } else { p.border_control },
                        alpha,
                    );
                }
            }
        }
        for items in self.items.chunk_by(|a, b| a.group == b.group) {
            let item = &items[0];
            let m = motions[item.group.index()];
            let alpha = alpha_for(m);
            if alpha <= 0. {
                continue;
            }
            let b = self.bounds[item.group.index()].unwrap_or(item.rect);
            let center = [
                (b[0] + b[2]) * 0.5 + pose.x + m.offset[0],
                (b[1] + b[3]) * 0.5 + y + m.offset[1],
            ];
            let (sin, cos) = m.angle.to_radians().sin_cos();
            let a = cos * m.scale;
            let b = sin * m.scale;
            frame.with_transform(
                [
                    a,
                    b,
                    -b,
                    a,
                    center[0] - a * center[0] + b * center[1],
                    center[1] - b * center[0] - a * center[1],
                ],
                |frame| {
                    for item in items {
                        let r = shifted(item.rect, pose.x + m.offset[0], y + m.offset[1]);
                        match &item.kind {
                            ItemKind::Box {
                                fill,
                                border,
                                radius,
                            } => {
                                frame.rounded_fill_alpha(r, *radius, *fill, alpha);
                                frame.rounded_outline_alpha(
                                    r,
                                    *radius,
                                    1.,
                                    if p.is_high_contrast {
                                        p.border_control
                                    } else {
                                        *border
                                    },
                                    alpha,
                                );
                            }
                            ItemKind::Text { layout, color } => {
                                frame.text_layout(layout, r, *color, alpha)
                            }
                            ItemKind::Artwork(fallback) => {
                                if let Some(image) = image {
                                    frame.bitmap_region(
                                        r,
                                        [image.size[0], image.size[1], image.stride],
                                        &image.pixels,
                                        alpha,
                                        None,
                                    );
                                } else {
                                    frame.text_layout(fallback, r, p.accent, alpha);
                                }
                            }
                        }
                    }
                },
            );
        }
        for w in &self.widgets {
            let m = motions[w.group.index()];
            let alpha = alpha_for(m);
            if alpha <= 0. {
                continue;
            }
            let r = shifted(w.rect, pose.x + m.offset[0], y + m.offset[1]);
            if w.target == Target::DefaultFM {
                let enabled = w.control.enabled;
                let opacity = alpha
                    * if enabled || p.is_high_contrast {
                        1.
                    } else {
                        0.3
                    };
                let on = matches!(&w.control.kind, Kind::Toggle(true));
                let style = controls::toggle_paint(p, on, enabled, Visual::default());
                let cy = (r[1] + r[3]) * 0.5;
                let toggle = [r[2] - 66., cy - 11., r[2] - 24., cy + 11.];
                if let Some(fill) = style.fill {
                    frame.rounded_fill_alpha(toggle, 11., fill, opacity);
                }
                frame.rounded_outline_alpha(toggle, 11., 1., style.border, opacity);
                let x = if on { toggle[2] - 18. } else { toggle[0] + 4. };
                frame.rounded_fill_alpha([x, cy - 7., x + 14., cy + 7.], 7., style.thumb, opacity);
            } else if !matches!(w.target, Target::Dot(_)) {
                let h = text_height(&w.text);
                let top = if matches!(w.target, Target::Theme(_)) {
                    r[3] - h - 14.
                } else {
                    (r[1] + r[3] - h) * 0.5
                };
                let color = if matches!(w.target, Target::Next | Target::Done) {
                    p.controls().accent_button_text
                } else {
                    p.text_primary
                };
                frame.text_layout(
                    &w.text,
                    [r[0] + 16., top - w.text.bounds()[1], r[2] - 16., r[3]],
                    color,
                    alpha,
                );
                if matches!(w.target, Target::Theme(_)) {
                    let selected = matches!(&w.control.kind, Kind::Radio(r) if r.selected == 0);
                    let cy = r[1] + 16.;
                    frame.rounded_outline_alpha(
                        [r[2] - 26., cy - 6., r[2] - 14., cy + 6.],
                        6.,
                        1.5,
                        p.text_secondary,
                        alpha,
                    );
                    if selected {
                        frame.rounded_fill_alpha(
                            [r[2] - 23., cy - 3., r[2] - 17., cy + 3.],
                            3.,
                            p.accent,
                            alpha,
                        );
                    }
                }
            }
            if focus == Some(w.target) && w.control.enabled {
                frame.rounded_outline_alpha(
                    [r[0] + 2., r[1] + 2., r[2] - 2., r[3] - 2.],
                    8.,
                    p.focus_stroke_width,
                    p.focus_visual,
                    alpha,
                );
            }
        }
    }
    pub fn draw_tip(&self, frame: &Frame<'_>, p: Palette, hover: Option<Target>) {
        if let Some(tip) = self
            .widgets
            .iter()
            .find(|w| Some(w.target) == hover)
            .and_then(|w| w.tip.as_ref())
        {
            let width = tip.max_width() + 24.;
            let height = text_height(tip) + 16.;
            let x = self.widgets.first().map_or(16., |w| w.rect[0]);
            let y = self.origin - height - 8.;
            frame.rounded_fill(
                [x, y, x + width, y + height],
                crate::theme::metrics::POPUP_RADIUS,
                p.flyout_background,
            );
            frame.rounded_outline(
                [x, y, x + width, y + height],
                crate::theme::metrics::POPUP_RADIUS,
                1.,
                p.border_control,
            );
            frame.text_layout(
                tip,
                [
                    x + 12.,
                    y + 8. - tip.bounds()[1],
                    x + width - 12.,
                    y + height,
                ],
                p.text_primary,
                1.,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build(
    engine: &TextEngine,
    page: usize,
    size: [f32; 2],
    level: f32,
    p: Palette,
    settings: &Settings,
    bindings: &crate::command::Bindings,
    legacy: bool,
) -> Result<Scene> {
    let [width, viewport] = size;
    let mut scene = Scene::default();
    let s = language::strings();
    let content = (width - 64.).clamp(1., 980.);
    let left = (width - content) * 0.5;
    let body_width = content.min(700.);
    let mut y = 0.;
    if page == 0 {
        let x = (width - 140.) * 0.5;
        let glyph =
            engine.layout_sized(&[0xE8B7], 140., 140., TextStyle::Icon, false, Some(110.))?;
        scene.items.push(Item {
            rect: [x, 0., x + 140., 140.],
            kind: ItemKind::Artwork(glyph),
            group: Group::Icon,
        });
        y = 168.;
    }
    scene.group = if page == 0 {
        Group::Title
    } else {
        Group::Still
    };
    y += scene.label(
        engine,
        TITLES[page],
        [left, y, left + content, 0.],
        if page == 0 { 44. + level } else { 28. + level },
        p.text_primary,
        true,
    )?;
    if let Some(body) = BODIES[page] {
        scene.group = match page {
            0 => Group::Subtitle,
            1 => Group::Rest,
            _ => Group::Still,
        };
        y += 12.;
        y += scene.label(
            engine,
            body,
            [
                (width - body_width) * 0.5,
                y,
                (width + body_width) * 0.5,
                0.,
            ],
            if page == 0 { 17. + level } else { 15. + level },
            p.text_secondary,
            true,
        )?;
    }
    y += 28.;
    scene.group = Group::Still;
    match page {
        0 => {}
        1 => {
            y += miller(&mut scene, engine, [left, y, left + content, y], level, p)?;
        }
        2 => {
            y += tabs(&mut scene, engine, [left, y, left + content, y], level, p)?;
        }
        3 => {
            y += shelf(&mut scene, engine, [left, y, left + content, y], level, p)?;
        }
        4 => {
            let card_width = ((content - 36.) / 3.).min(220.);
            let x = (width - card_width * 3. - 36.) * 0.5;
            let names = [
                TextKey::Settings_ThemeSystem,
                TextKey::Settings_ThemeLight,
                TextKey::Settings_ThemeDark,
            ];
            let label_height = names
                .iter()
                .map(|key| {
                    wrapped(engine, s.t(*key), card_width - 32., 14. + level, true)
                        .map(|t| text_height(&t))
                })
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .fold(0_f32, f32::max);
            let height = 148. + label_height;
            let selected = settings
                .get_string("Theme")
                .unwrap_or_else(|| "system".into());
            for (i, key) in names.into_iter().enumerate() {
                scene.group = Group::Option(i as u8);
                let l = x + i as f32 * (card_width + 18.);
                let mut radio = Radio::new(vec![s.t(key).into()], 0);
                if selected != ["system", "light", "dark"][i] {
                    radio.selected = usize::MAX;
                }
                scene.widget(
                    engine,
                    Target::Theme(i),
                    s.t(key),
                    [l, y, l + card_width, y + height],
                    Kind::Radio(radio),
                    14. + level,
                )?;
                let preview = [l + 14., y + 32., l + card_width - 14., y + 130.];
                let light = if p.is_high_contrast {
                    p
                } else {
                    Palette::light(None)
                };
                let dark = if p.is_high_contrast {
                    p
                } else {
                    Palette::dark(None)
                };
                mini_window(&mut scene, preview, if i == 2 { dark } else { light });
                if i == 0 {
                    mini_window(
                        &mut scene,
                        [
                            (preview[0] + preview[2]) * 0.5,
                            preview[1],
                            preview[2],
                            preview[3],
                        ],
                        dark,
                    );
                }
            }
            scene.group = Group::Still;
            y += height + 16.;
            y += scene.label(
                engine,
                TextKey::Onboarding_ThemeHint,
                [left, y, left + content, 0.],
                11. + level,
                p.text_secondary,
                true,
            )? + 20.;
            let label_width = content - 112.;
            let title = wrapped(
                engine,
                s.t(TextKey::Settings_ExplorerTakeover),
                label_width,
                14. + level,
                false,
            )?;
            let reason = if model::default_fm_enabled() {
                TextKey::Onboarding_DefaultFMNote
            } else {
                TextKey::Settings_DefaultFMDevDisabled
            };
            let description = wrapped(engine, s.t(reason), label_width, 12. + level, false)?;
            let h = (text_height(&title) + text_height(&description) + 40.).max(86.);
            scene.widget(
                engine,
                Target::DefaultFM,
                s.t(TextKey::Settings_ExplorerTakeover),
                [left, y, left + content, y + h],
                Kind::Toggle(false),
                14. + level,
            )?;
            if let Some(w) = scene.widgets.last_mut() {
                w.control.enabled = model::default_fm_enabled();
                w.control.description = s.t(reason).into();
            }
            scene.label(
                engine,
                TextKey::Settings_ExplorerTakeover,
                [left + 16., y + 16., left + 16. + label_width, 0.],
                14. + level,
                p.text_primary,
                false,
            )?;
            scene.label(
                engine,
                reason,
                [
                    left + 16.,
                    y + 24. + text_height(&title),
                    left + 16. + label_width,
                    0.,
                ],
                12. + level,
                p.settings_reason_text(),
                false,
            )?;
            y += h;
        }
        5 => {
            let cell_width = (content - 16.) * 0.5;
            let rows = SHORTCUTS
                .iter()
                .map(|(ids, key)| {
                    let label = wrapped(engine, s.t(*key), cell_width - 32., 13. + level, false)?;
                    let keys = model::shortcut_keys(bindings, ids);
                    let keys = if keys.is_empty() {
                        s.t(TextKey::Settings_ShortcutsNone).into()
                    } else {
                        keys
                    };
                    let len = keys.encode_utf16().count();
                    let mut keys = wrapped(engine, &keys, cell_width - 32., 11. + level, false)?;
                    keys.style_span(0..len, false, false, false, true, false)?;
                    keys.reflow(cell_width - 32., 1.)?;
                    Ok((label, keys))
                })
                .collect::<Result<Vec<_>>>()?;
            for (index, row) in rows.chunks(2).enumerate() {
                scene.group = Group::Shortcut(index as u8);
                let h = row
                    .iter()
                    .map(|(name, keys)| text_height(name) + text_height(keys) + 36.)
                    .fold(0_f32, f32::max);
                for (col, (name, keys)) in row.iter().enumerate() {
                    let x = left + col as f32 * (cell_width + 16.);
                    scene.panel([x, y, x + cell_width, y + h], p.card, p.border_subtle, 10.);
                    scene.items.push(Item {
                        group: scene.group,
                        rect: [
                            x + 16.,
                            y + 12. - name.bounds()[1],
                            x + cell_width - 16.,
                            y + h,
                        ],
                        kind: ItemKind::Text {
                            layout: name.clone(),
                            color: p.text_primary,
                        },
                    });
                    scene.items.push(Item {
                        group: scene.group,
                        rect: [
                            x + 16.,
                            y + 24. + text_height(name) - keys.bounds()[1],
                            x + cell_width - 16.,
                            y + h,
                        ],
                        kind: ItemKind::Text {
                            layout: keys.clone(),
                            color: p.text_secondary,
                        },
                    });
                }
                y += h + 10.;
            }
            scene.group = Group::Still;
            y += 14.;
            if legacy {
                y += scene.label(
                    engine,
                    TextKey::Onboarding_LegacyHint,
                    [left, y, left + content, 0.],
                    13. + level,
                    p.text_secondary,
                    true,
                )? + 8.;
                let title = s.t(TextKey::Onboarding_LegacyImport);
                let text = wrapped(engine, title, content - 32., 14. + level, true)?;
                let width = (text.width() + 64.).min(content);
                let height = (text_height(&text) + 20.).max(44.);
                let x = left + (content - width) * 0.5;
                scene.widget(
                    engine,
                    Target::LegacyImport,
                    title,
                    [x, y, x + width, y + height],
                    Kind::Button(ButtonStyle::Normal),
                    14. + level,
                )?;
                y += height + 16.;
            }
            let done = wrapped(
                engine,
                s.t(TextKey::Onboarding_Done),
                content - 32.,
                14. + level,
                true,
            )?;
            let w = (done.width() + 64.).min(content).max(180_f32.min(content));
            let h = (text_height(&done) + 24.).max(48.);
            scene.widget(
                engine,
                Target::Done,
                s.t(TextKey::Onboarding_Done),
                [(width - w) * 0.5, y, (width + w) * 0.5, y + h],
                Kind::Button(ButtonStyle::Accent),
                14. + level,
            )?;
            y += h;
        }
        _ => {}
    }
    scene.height = y;
    scene.finish_layout(viewport);
    Ok(scene)
}

fn miller(
    scene: &mut Scene,
    engine: &TextEngine,
    r: [f32; 4],
    level: f32,
    p: Palette,
) -> Result<f32> {
    let keys: [&[TextKey]; 3] = [
        &[
            TextKey::Onboarding_ThisPC,
            TextKey::KnownFolder_Documents,
            TextKey::KnownFolder_Downloads,
            TextKey::KnownFolder_Desktop,
        ],
        &[
            TextKey::Onboarding_Projects,
            TextKey::Onboarding_WelcomeTitle,
            TextKey::Onboarding_Notes,
        ],
        &[
            TextKey::Onboarding_Readme,
            TextKey::Onboarding_MainSource,
            TextKey::Onboarding_AppSource,
            TextKey::Onboarding_Assets,
        ],
    ];
    let col = (r[2] - r[0] - 40.) / 3.;
    let size = 13. + level;
    let row = keys
        .iter()
        .flat_map(|k| k.iter())
        .map(|key| {
            wrapped(engine, language::strings().t(*key), col - 52., size, false)
                .map(|t| text_height(&t))
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .fold(0_f32, f32::max)
        + 18.;
    let h = row * 4. + 24.;
    for (c, keys) in keys.into_iter().enumerate() {
        scene.group = Group::Column(c as u8);
        let x = r[0] + c as f32 * (col + 20.);
        scene.panel([x, r[1], x + col, r[1] + h], p.card, p.border_control, 10.);
        for (i, key) in keys.iter().enumerate() {
            let y = r[1] + 12. + i as f32 * row;
            if i == 1 {
                scene.panel(
                    [x + 6., y, x + col - 6., y + row - 2.],
                    p.bg_selected,
                    p.border_subtle,
                    6.,
                );
            }
            scene.panel(
                [x + 14., y + row * 0.5 - 6., x + 26., y + row * 0.5 + 6.],
                p.accent_dim,
                p.accent,
                2.,
            );
            scene.label(
                engine,
                *key,
                [x + 36., y + 8., x + col - 12., 0.],
                size,
                p.text_primary,
                false,
            )?;
        }
    }
    scene.group = Group::Still;
    Ok(h)
}
fn mini_window(scene: &mut Scene, r: [f32; 4], p: Palette) {
    scene.panel(r, p.content, p.border_control, 8.);
    let width = r[2] - r[0];
    let h = r[3] - r[1];
    scene.panel(
        [r[0] + 1., r[1] + 1., r[2] - 1., r[1] + h * 0.2],
        p.chrome,
        p.border_subtle,
        4.,
    );
    scene.panel(
        [r[0] + 1., r[1] + h * 0.2, r[0] + width * 0.25, r[3] - 1.],
        p.bg_layer2,
        p.border_subtle,
        2.,
    );
    for i in 0..3 {
        let y = r[1] + h * (0.32 + i as f32 * 0.19);
        scene.panel(
            [r[0] + width * 0.34, y, r[2] - width * 0.1, y + h * 0.08],
            if i == 1 {
                p.bg_selected
            } else {
                p.border_subtle
            },
            PaintColor::TRANSPARENT,
            2.,
        );
    }
}
fn tabs(
    scene: &mut Scene,
    engine: &TextEngine,
    r: [f32; 4],
    level: f32,
    p: Palette,
) -> Result<f32> {
    let w = r[2] - r[0];
    let h = 260.;
    let a = [r[0], r[1], r[0] + w * 0.72, r[1] + 210.];
    let b = [r[0] + w * 0.55, r[1] + 68., r[2], r[1] + h];
    mini_window(scene, a, p);
    // Compact, left-aligned chips like the real tab strip; the strip is the
    // top 20 % of the mini window (`mini_window`).
    let tab_width = ((a[2] - a[0] - 24.) / 3.).min(132. + level * 8.);
    let strip = (a[3] - a[1]) * 0.2;
    // Centre one text line (≈ 1.35 × font size) inside a chip spanning 6 → strip − 1.
    let line = (12. + level) * 1.35;
    let label_top = 6. + ((strip - 7.) - line).max(0.) * 0.5;
    let label_top_b = 6. + (((b[3] - b[1]) * 0.2 - 7.) - line).max(0.) * 0.5;
    for (i, key) in [
        TextKey::KnownFolder_Documents,
        TextKey::Onboarding_Projects,
        TextKey::KnownFolder_Downloads,
    ]
    .into_iter()
    .enumerate()
    {
        scene.group = match i {
            0 => Group::Still,
            1 => Group::DraggedTab,
            _ => Group::FollowingTab,
        };
        let x = a[0] + 8. + i as f32 * (tab_width + 4.);
        let (fill, border) = if i == 0 {
            (p.content, p.border_control)
        } else {
            (p.bg_layer2, p.border_subtle)
        };
        scene.panel(
            [x, a[1] + 6., x + tab_width, a[1] + strip - 1.],
            fill,
            border,
            6.,
        );
        scene.tab_label(
            engine,
            key,
            [
                x + 6.,
                a[1] + label_top,
                x + tab_width - 6.,
                a[1] + strip - 1.,
            ],
            12. + level,
            p.text_primary,
        )?;
    }
    scene.group = Group::Detached;
    mini_window(scene, b, p);
    let x = b[0] + 8.;
    scene.panel(
        [x, b[1] + 6., x + tab_width, b[1] + (b[3] - b[1]) * 0.2 - 1.],
        p.content,
        p.border_control,
        6.,
    );
    scene.tab_label(
        engine,
        TextKey::Onboarding_Projects,
        [
            x + 6.,
            b[1] + label_top_b,
            x + tab_width - 6.,
            b[1] + (b[3] - b[1]) * 0.2 - 1.,
        ],
        12. + level,
        p.text_primary,
    )?;
    Ok(h)
}
fn shelf(
    scene: &mut Scene,
    engine: &TextEngine,
    r: [f32; 4],
    level: f32,
    p: Palette,
) -> Result<f32> {
    let w = r[2] - r[0];
    let h = 260.;
    scene.panel([r[0], r[1], r[2], r[1] + h], p.card, p.border_control, 12.);
    let shelf_w = (w * 0.27).max(160.).min(w * 0.4);
    let divider = r[0] + w * 0.44;
    scene.panel(
        [divider, r[1], divider + 1., r[1] + h],
        p.border_subtle,
        PaintColor::TRANSPARENT,
        0.,
    );
    scene.label(
        engine,
        TextKey::Onboarding_Source,
        [r[0] + 16., r[1] + 14., divider - 12., 0.],
        11. + level,
        p.text_secondary,
        false,
    )?;
    scene.label(
        engine,
        TextKey::Onboarding_Destination,
        [divider + 16., r[1] + 14., r[2] - shelf_w - 8., 0.],
        11. + level,
        p.text_secondary,
        false,
    )?;
    for (i, key) in [
        TextKey::Onboarding_Readme,
        TextKey::Onboarding_MainSource,
        TextKey::Onboarding_AppSource,
    ]
    .into_iter()
    .enumerate()
    {
        let y = r[1] + 60. + i as f32 * 48.;
        scene.panel(
            [r[0] + 12., y, divider - 12., y + 38.],
            p.bg_layer2,
            p.border_subtle,
            6.,
        );
        scene.label(
            engine,
            key,
            [r[0] + 24., y + 8., divider - 18., 0.],
            13. + level,
            p.text_primary,
            false,
        )?;
    }
    let x = r[2] - shelf_w;
    scene.group = Group::Shelf;
    scene.panel(
        [x, r[1], r[2], r[1] + h],
        p.flyout_background,
        p.border_control,
        10.,
    );
    scene.label(
        engine,
        TextKey::Settings_KeysShelf,
        [x + 12., r[1] + 14., r[2] - 12., 0.],
        12. + level,
        p.text_primary,
        false,
    )?;
    for (i, key) in [
        TextKey::Onboarding_Notes,
        TextKey::Onboarding_Readme,
        TextKey::Onboarding_Assets,
    ]
    .into_iter()
    .enumerate()
    {
        let y = r[1] + 60. + i as f32 * 48.;
        scene.panel(
            [x + 10., y, r[2] - 10., y + 38.],
            p.bg_layer2,
            p.border_subtle,
            6.,
        );
        scene.label(
            engine,
            key,
            [x + 20., y + 8., r[2] - 20., 0.],
            12. + level,
            p.text_primary,
            false,
        )?;
    }
    Ok(h)
}

pub(super) fn navigation(
    engine: &TextEngine,
    width: f32,
    top: f32,
    page: usize,
    level: f32,
) -> Result<Scene> {
    let s = language::strings();
    let mut scene = Scene {
        origin: top,
        ..Default::default()
    };
    let next = wrapped(
        engine,
        s.t(TextKey::Onboarding_Next),
        width - 64.,
        14. + level,
        true,
    )?;
    let next_w = (next.width() + 56.).max(100.).min((width - 32.).max(1.));
    let dots_w = PAGES as f32 * 32.;
    let center = if page < PAGES - 1 {
        (width * 0.5).min(width - next_w - 48. - dots_w * 0.5)
    } else {
        width * 0.5
    };
    for (i, key) in TITLES.into_iter().enumerate() {
        let x = (center - dots_w * 0.5).max(16.) + i as f32 * 32.;
        let name = format_pattern(s.t(TextKey::Onboarding_PageDot), &[&(i + 1), &s.t(key)]);
        scene.widget(
            engine,
            Target::Dot(i),
            &name,
            [x, 14., x + 32., 58.],
            Kind::Toggle(i == page),
            12. + level,
        )?;
        if let Some(w) = scene.widgets.last_mut() {
            w.control.kind = Kind::Button(ButtonStyle::Normal);
            w.control.description = name.clone();
            w.control.tooltip = name.clone();
            // A dot exposes a button name; its selected state is kept separately in value.
            w.control.badge = if i == page {
                (i + 1).to_string()
            } else {
                String::new()
            };
            w.tip = Some(wrapped(
                engine,
                &name,
                (width - 64.).clamp(1., 600.),
                12. + level,
                false,
            )?);
        }
    }
    if page < PAGES - 1 {
        scene.widget(
            engine,
            Target::Next,
            s.t(TextKey::Onboarding_Next),
            [width - next_w - 32., 14., width - 32., 58.],
            Kind::Button(ButtonStyle::Accent),
            14. + level,
        )?;
    }
    Ok(scene)
}

#[cfg(test)]
pub(super) fn assert_fits(scene: &Scene, viewport: [f32; 2], scale: f32, context: &str) {
    assert_eq!(
        scene.max_scroll(viewport[1]),
        0.,
        "{context}: page requires scrolling at its specified size"
    );
    for item in &scene.items {
        let actual = match &item.kind {
            ItemKind::Text { layout, .. } => {
                let b = layout.bounds();
                [
                    item.rect[0] + b[0],
                    item.rect[1] + b[1] + scene.origin,
                    item.rect[0] + b[2],
                    item.rect[1] + b[3] + scene.origin,
                ]
            }
            _ => shifted(item.rect, 0., scene.origin),
        };
        assert!(
            actual[0] * scale >= -1.
                && actual[1] * scale >= -1.
                && actual[2] * scale <= viewport[0] * scale + 1.
                && actual[3] * scale <= viewport[1] * scale + 1.,
            "{context}: element {actual:?} outside {viewport:?}"
        );
    }
    for w in &scene.widgets {
        assert!(
            w.rect[0] >= 0. && w.rect[2] <= viewport[0] && w.rect[3] + scene.origin <= viewport[1],
            "{context}: control {} outside viewport",
            w.target.id()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remaining_tab_closes_the_gap_and_resets_on_reentry() {
        let engine = TextEngine::new().unwrap();
        let p = Palette::high_contrast(crate::theme::SysColors::DARK_HIGH_CONTRAST);
        for (width, level) in [(480., 0.), (980., 2.)] {
            let mut scene = Scene::default();
            tabs(&mut scene, &engine, [0., 0., width, 0.], level, p).unwrap();
            scene.finish_layout(300.);
            // Each caption immediately follows its panel in the source window.
            let mut chips = scene.items.windows(2).filter(|pair| {
                matches!(pair[1].kind, ItemKind::Text { .. }) && pair[1].group != Group::Detached
            });
            let first = chips.next().unwrap();
            let middle = chips.next().unwrap();
            let last = chips.next().unwrap();
            let start = last[0].rect[0];
            let target = middle[0].rect[0];
            let inset = last[1].rect[0] - start;
            let check = |demo: &Demo, progress: f32| {
                let motions = scene.motions(demo);
                let x = |item: &Item| item.rect[0] + motions[item.group.index()].offset[0];
                assert_eq!(x(&first[0]), first[0].rect[0]);
                let expected = start + (target - start) * progress;
                let actual = x(&last[0]);
                assert!((actual - expected).abs() < 0.01, "{actual} != {expected}");
                assert!((x(&last[1]) - actual - inset).abs() < 0.01);
                assert_eq!(motions[last[0].group.index()].opacity, 1.);
            };
            let mut demo = Demo::enter(2, 100, true);
            check(&demo, 0.);
            demo.tick(1000, true);
            check(&demo, 0.);
            demo.tick(1350, true);
            check(&demo, 0.68464);
            demo.reenter(2, 1350, true, true);
            check(&demo, 0.68464);
            demo.tick(1700, true);
            check(&demo, 1.);
            demo.reenter(2, 2200, true, false);
            check(&demo, 0.);
            check(&Demo::enter(2, 2000, false), 1.);
            let mut interrupted = Demo::enter(2, 2000, true);
            interrupted.tick(3100, true);
            interrupted.tick(3101, false);
            check(&interrupted, 1.);
        }
    }

    #[test]
    fn l10n_tab_captions_stay_on_one_line() {
        let layout = tab_caption(
            &TextEngine::new().unwrap(),
            "[!! Documents~~~~~~~~ !!]",
            58.,
            12.,
        )
        .unwrap();
        assert!(
            text_height(&layout) < 24.,
            "tab caption wrapped: {}",
            text_height(&layout)
        );
    }
    #[test]
    fn hc_scenes_keep_all_text_opaque_and_theme_previews_in_system_colors() {
        let engine = TextEngine::new().unwrap();
        let settings = Settings::default();
        let bindings = crate::command::Bindings::default();
        let sys = crate::theme::SysColors::DARK_HIGH_CONTRAST;
        let p = Palette::high_contrast(sys);
        let allowed = [
            sys.window,
            sys.window_text,
            sys.highlight,
            sys.highlight_text,
            sys.button_face,
            sys.button_text,
            sys.gray_text,
            sys.hot_light,
        ];
        for page in 0..PAGES {
            let scene = build(
                &engine,
                page,
                [1200., 708.],
                0.,
                p,
                &settings,
                &bindings,
                true,
            )
            .unwrap();
            for item in &scene.items {
                let check = |color: PaintColor| {
                    assert!(
                        color.alpha == 0 || (color.alpha == 255 && allowed.contains(&color.rgb)),
                        "page={page} color={color:?}"
                    );
                };
                match &item.kind {
                    ItemKind::Text { color, .. } => {
                        assert_eq!(color.alpha, 255);
                        check(*color);
                    }
                    ItemKind::Box { fill, border, .. } => {
                        check(*fill);
                        check(*border);
                    }
                    ItemKind::Artwork(_) => {}
                }
            }
        }
    }
    #[test]
    fn theme_hit_testing_tracks_the_demo_slide_and_ignores_hidden_options() {
        let scene = build(
            &TextEngine::new().unwrap(),
            4,
            [1200., 708.],
            0.,
            Palette::light(None),
            &Settings::default(),
            &crate::command::Bindings::default(),
            false,
        )
        .unwrap();
        let card = &scene.widgets[0];
        let pose = model::Pose { x: 0., opacity: 1. };
        let point = [
            (card.rect[0] + card.rect[2]) * 0.5,
            card.rect[3] + scene.origin + 5.,
        ];
        let mut demo = Demo::enter(4, 0, true);
        assert_eq!(scene.hit_animated(point, 0., pose, &demo), None);
        demo.tick(50, true);
        assert_eq!(scene.hit_animated(point, 0., pose, &demo), None);
        demo.tick(150, true);
        assert_eq!(
            scene.hit_animated(point, 0., pose, &demo),
            Some(Target::Theme(0))
        );
        demo.tick(700, true);
        assert_eq!(scene.hit_animated(point, 0., pose, &demo), None);
    }
}
