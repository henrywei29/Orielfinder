use super::*;
use crate::{pane::icons::IconStore, strings::Strings, theme};
use oriel_render::{TextLayout, TextStyle};
pub(super) const HEADER: f32 = 44.;
pub(super) const FOOT: f32 = 80.;
pub(super) const ROW: f32 = 41.;

#[derive(Clone, Copy, Hash, Eq, PartialEq)]
enum Face {
    BadgeIcon,
    Count,
    TitleIcon,
    Title,
    AutoCollapse,
    Clear,
    Close,
    Empty,
    PinBadge,
    Name(bool),
    Source(bool),
    Pin,
    Remove,
    Footer,
    Tooltip,
}
impl Face {
    fn format(self) -> (f32, f32, u8, TextStyle, bool) {
        use TextStyle::{Icon, Name, Secondary, Strong};
        match self {
            Self::BadgeIcon => (36., 22., 14, Icon, true),
            Self::Count => (36., 19., 11, Strong, true),
            Self::TitleIcon => (24., 28., 16, Icon, true),
            Self::Title => (130., 28., 13, Strong, false),
            Self::AutoCollapse => (28., 28., 14, Icon, true),
            Self::Clear => (28., 28., 14, Icon, true),
            Self::Close => (28., 28., 14, Name, true),
            Self::Empty => (254., 28., 12, Name, true),
            Self::PinBadge => (12., 12., 7, Icon, true),
            Self::Name(hot) => (if hot { 168. } else { 217. }, 19., 12, Name, false),
            Self::Source(hot) => (if hot { 168. } else { 217. }, 17., 10, Secondary, false),
            Self::Pin => (24., 28., 11, Icon, true),
            Self::Remove => (24., 28., 14, Name, true),
            Self::Footer => (254., 31., 12, Strong, true),
            Self::Tooltip => (200., 23., 11, Name, true),
        }
    }
}
const GLYPH: &str = "\u{e8f1}";
const CLEAR: &str = "\u{e74d}";
const PIN: &str = "\u{e718}";
const PIN_BADGE: &str = "\u{e840}";
#[derive(Default)]
pub(super) struct Panel {
    cache: HashMap<Face, HashMap<String, TextLayout>>,
    pub(super) icon_size: Option<oriel_shell::IconSize>,
    pub(super) writable: bool,
    auto_collapse: bool,
    strings: Option<&'static Strings>,
}
impl Panel {
    fn layout(&mut self, e: &TextEngine, face: Face, text: &str) {
        let cache = self.cache.entry(face).or_default();
        if cache.contains_key(text) {
            return;
        }
        let (w, h, size, style, center) = face.format();
        let Ok(layout) = e.layout_sized(
            &text.encode_utf16().collect::<Vec<_>>(),
            w,
            h,
            style,
            false,
            Some(size.into()),
        ) else {
            return;
        };
        if center {
            let _ = layout.center();
        }
        cache.insert(text.to_owned(), layout);
    }
}
impl ShelfState {
    pub(super) fn list_rect(&self) -> [f32; 4] {
        let [l, t, r, b] = self.rect;
        [l, t + HEADER, r, (b - FOOT).max(t + HEADER)]
    }
    pub(super) fn max_scroll(&self) -> f32 {
        let [_, t, _, b] = self.list_rect();
        (self.items.len() as f32 * ROW - (b - t)).max(0.)
    }
    pub(super) fn scroll_thumb(&self) -> Option<[f32; 4]> {
        let max = self.max_scroll();
        if max <= 0. {
            return None;
        }
        let [_, t, r, b] = self.list_rect();
        let h = b - t;
        let len = (h * h / (h + max)).max(16.).min(h);
        let y = t + self.scroll / max * (h - len);
        Some([r - 5., y, r - 1., y + len])
    }
    pub(in crate::window) fn draw(&self, f: &Frame<'_>, icons: &IconStore) {
        let Some(s) = self.paint.strings.filter(|_| self.width > 0.) else {
            return;
        };
        let [l, t, r, b] = self.rect;
        let a = self.opacity;
        let line = |face: Face, txt: &str, x: f32, y: f32, color: u32, alpha: f32| {
            if let Some(layout) = self.paint.cache.get(&face).and_then(|cache| cache.get(txt)) {
                let (w, h, ..) = face.format();
                f.text_layout(layout, [x, y, x + w, y + h], color, alpha);
            }
        };
        if !theme::palette().is_high_contrast {
            f.clip([0.0, t, r, b]);
            // Full card footprint slides under the viewport; opacity/position do
            // not rebuild the blur on every animation tick.
            f.soft_shadow(
                [l, t, l + Mode::Full.width(), b],
                12.0,
                24.0,
                theme::palette().soft_shadow_opacity * a,
            );
            f.unclip();
        }
        f.clip(self.rect);
        f.fill(self.rect, theme::palette().content.rgb);
        let border = if self.drag_over {
            (2., theme::palette().accent.rgb)
        } else {
            (
                1.,
                theme::palette()
                    .border_subtle
                    .blend_over(crate::theme::palette().content.rgb),
            )
        };
        f.fill([l, t, l + border.0, b], border.1);
        if self.mode == Mode::Collapsed && self.animation.is_none() {
            line(
                Face::BadgeIcon,
                GLYPH,
                l,
                (t + b) * 0.5 - 20.,
                theme::palette().accent.rgb,
                1.,
            );
            line(
                Face::Count,
                &self.items.len().to_string(),
                l,
                (t + b) * 0.5 + 3.,
                theme::palette().text_tertiary.rgb,
                1.,
            );
            f.unclip();
            return;
        }
        let title = format!("{} ({})", s.shelf(Label::Title), self.items.len());
        line(
            Face::TitleIcon,
            GLYPH,
            l + 10.,
            t + 8.,
            theme::palette().accent.rgb,
            a,
        );
        line(
            Face::Title,
            &title,
            l + 40.,
            t + 8.,
            theme::palette().text_primary.rgb,
            a,
        );
        let keep_open = !self.paint.auto_collapse;
        if keep_open {
            f.rounded_fill_alpha(
                [l + 176., t + 8., l + 204., t + 36.],
                4.,
                theme::palette().accent.rgb,
                a,
            );
        } else if self.hover == Some(input::Hit::AutoCollapse) {
            f.rounded_fill_alpha(
                [l + 176., t + 8., l + 204., t + 36.],
                4.,
                theme::palette()
                    .bg_hover
                    .blend_over(crate::theme::palette().content.rgb),
                a,
            );
        }
        line(
            Face::AutoCollapse,
            PIN,
            l + 176.,
            t + 8.,
            if keep_open {
                theme::palette().on_accent.rgb
            } else {
                theme::palette().text_tertiary.rgb
            },
            a,
        );
        line(
            Face::Clear,
            CLEAR,
            l + 206.,
            t + 8.,
            theme::palette().text_primary.rgb,
            a,
        );
        line(
            Face::Close,
            "×",
            l + 236.,
            t + 8.,
            theme::palette().text_primary.rgb,
            a,
        );
        let list = self.list_rect();
        f.clip(list);
        if self.items.is_empty() {
            line(
                Face::Empty,
                s.shelf(Label::Empty),
                l + 8.,
                (list[1] + list[3]) * 0.5 - 14.,
                theme::palette().text_tertiary.rgb,
                if theme::palette().is_high_contrast {
                    a
                } else {
                    a * 0.4
                },
            );
        }
        for (i, item) in self.items.iter().enumerate() {
            let y = list[1] + i as f32 * ROW - self.scroll;
            if y + ROW <= list[1] || y >= list[3] {
                continue;
            }
            let hot = self.hover.is_some_and(|hit| hit.row() == Some(i));
            let selected = self.selected.contains(&item.id);
            if selected || hot {
                f.rounded_fill_alpha(
                    [l + 5., y + 1., l + 264., y + ROW - 1.],
                    3.,
                    if selected {
                        theme::palette()
                            .list_selected
                            .blend_over(crate::theme::palette().content.rgb)
                    } else {
                        theme::palette()
                            .bg_hover
                            .blend_over(crate::theme::palette().content.rgb)
                    },
                    a,
                );
            }
            let icon_rect = [l + 12., y + 12., l + 28., y + 28.];
            let ink = theme::palette().row_text(selected, hot).rgb;
            let has_chosen_icon =
                item.is_dir && folder_icons::draw(f, &item.path, icon_rect, ink, a).is_some();
            let icon = self
                .icons
                .get(&item.path)
                .and_then(Option::as_ref)
                .or_else(|| icons.shelf_icon(&item.path, item.is_dir));
            if let Some(icon) = icon.filter(|_| !has_chosen_icon) {
                f.bitmap(
                    icon_rect,
                    icon.width,
                    icon.height,
                    icon.stride,
                    &icon.pixels,
                    a,
                );
            }
            if item.is_pinned {
                line(
                    Face::PinBadge,
                    PIN_BADGE,
                    l + 24.,
                    y + 6.,
                    theme::palette().accent.rgb,
                    a,
                );
            }
            line(
                Face::Name(hot),
                &item.name,
                l + 39.,
                y + 2.,
                theme::palette().row_text(selected, hot).rgb,
                a,
            );
            line(
                Face::Source(hot),
                &item.source_folder,
                l + 39.,
                y + 20.,
                if theme::palette().is_high_contrast {
                    theme::palette().row_text(selected, hot).rgb
                } else {
                    theme::palette().text_tertiary.rgb
                },
                a,
            );
            if hot {
                line(
                    Face::Pin,
                    PIN,
                    l + 208.,
                    y + 6.,
                    theme::palette().text_primary.rgb,
                    a,
                );
                line(
                    Face::Remove,
                    "×",
                    l + 234.,
                    y + 6.,
                    theme::palette().text_primary.rgb,
                    a,
                );
            }
        }
        if let Some(([x, y], [u, v])) = self.marquee {
            f.rounded_fill_alpha(
                [x.min(u), y.min(v), x.max(u), y.max(v)],
                0.,
                theme::palette().accent.rgb,
                0.18,
            );
        }
        if let Some(thumb) = self.scroll_thumb() {
            f.rounded_fill_alpha(thumb, 2., theme::palette().text_tertiary.rgb, a);
        }
        f.unclip();
        for (y, label, bg, fg) in [
            (
                b - 74.,
                Label::Move,
                theme::palette().accent.rgb,
                theme::palette().on_accent.rgb,
            ),
            (
                b - 38.,
                Label::Copy,
                theme::palette().bg_layer2.rgb,
                theme::palette().text_primary.rgb,
            ),
        ] {
            if theme::palette().is_high_contrast {
                let style = crate::controls::button_paint(
                    theme::palette(),
                    if matches!(label, Label::Move) {
                        crate::controls::ButtonStyle::Accent
                    } else {
                        crate::controls::ButtonStyle::Normal
                    },
                    self.paint.writable,
                    crate::controls::Visual::default(),
                );
                let rect = [l + 8., y, l + 262., y + 32.];
                f.rounded_fill(rect, 4., style.fill);
                f.rounded_outline(rect, 4., 1., style.border);
                line(
                    Face::Footer,
                    s.shelf(label),
                    l + 8.,
                    y,
                    style.foreground.rgb,
                    1.,
                );
                continue;
            }
            let alpha = if self.paint.writable { a } else { a * 0.42 };
            f.rounded_fill_alpha([l + 8., y, l + 262., y + 32.], 4., bg, alpha);
            line(Face::Footer, s.shelf(label), l + 8., y, fg, alpha);
        }
        if let Some(label) = self
            .hover
            .and_then(|hit| hit.tooltip(&self.items, self.paint.auto_collapse))
        {
            let y = match self.hover.and_then(|hit| hit.row()) {
                Some(i) => (list[1] + (i + 1) as f32 * ROW - self.scroll).min(b - 29.),
                None => t + HEADER,
            };
            f.rounded_fill(
                [r - 208., y, r - 8., y + 23.],
                3.,
                theme::palette().chrome.rgb,
            );
            line(
                Face::Tooltip,
                s.shelf(label),
                r - 208.,
                y,
                theme::palette().text_primary.rgb,
                1.,
            );
        }
        f.unclip();
    }
}
impl App {
    fn prepare_shelf_icons(&mut self, scale: f32) {
        let size = oriel_shell::IconSize::from_scale(scale.into());
        let shelf = &mut self.shelf;
        if shelf.paint.icon_size != Some(size) {
            shelf.icons.clear();
            shelf.paint.icon_size = Some(size);
        }
        if shelf.icons.len() == shelf.items.len()
            && shelf
                .items
                .iter()
                .all(|i| shelf.icons.contains_key(&i.path))
        {
            return;
        }
        shelf
            .icons
            .retain(|path, _| shelf.items.iter().any(|i| &i.path == path));
        if shelf.mode != Mode::Full || shelf.items.is_empty() {
            return;
        }
        let Some(assets) = self.win.services.shell.preview_assets() else {
            return;
        };
        let mut pending = vec![];
        for item in &shelf.items {
            if let std::collections::hash_map::Entry::Vacant(v) =
                shelf.icons.entry(item.path.clone())
            {
                v.insert(None);
                pending.push((item.path.clone(), item.is_dir));
            }
        }
        if pending.is_empty() {
            return;
        }
        self.shelf_worker(move || {
            let mut client = assets.open().ok();
            let results = pending
                .into_iter()
                .map(|(path, is_dir)| {
                    let source = oriel_shell::IconSource::Path {
                        path: path.clone(),
                        attributes: if is_dir { 0x10 } else { 0x80 },
                    };
                    let bitmap = client.as_mut().and_then(|c| c.icon(source, size).ok());
                    (path, bitmap)
                })
                .collect();
            Ready::Icons(size, results)
        });
    }

    pub(in crate::window) fn prepare_shelf(&mut self) {
        if !self.shelf.started {
            return;
        }
        let blocked = !self.shelf_allowed();
        if blocked != self.shelf.blocked {
            self.shelf.blocked = blocked;
            self.set_shelf_mode(
                if blocked {
                    Mode::Hidden
                } else {
                    self.shelf.resting()
                },
                false,
            );
        }
        if self.shelf.width <= 0. {
            return;
        }
        let scale = self.g.dpi() / 96.;
        self.prepare_shelf_icons(scale);
        let right = self.geometry.width as f32 / scale;
        let rect = [
            right - self.shelf.width,
            self.bar_layout().viewport[3],
            right,
            self.geometry.height as f32 / scale,
        ];
        if self.shelf.rect != rect {
            uia::chrome::invalidate_surface(uia::chrome::Surface::Shelf);
        }
        self.shelf.rect = rect;
        self.shelf.scroll = self.shelf.scroll.clamp(0., self.shelf.max_scroll());
        let writable = self.shelf_destination().is_some() && !self.shelf.items.is_empty();
        let auto_collapse = self.settings.shelf_auto_collapse();
        let Some(e) = self.text.as_ref() else { return };
        let s = self.win.active().model.strings;
        let shelf = &mut self.shelf;
        let p = &mut shelf.paint;
        p.strings = Some(s);
        p.writable = writable;
        p.auto_collapse = auto_collapse;
        if p.cache.values().map(HashMap::len).sum::<usize>() > 350 {
            p.cache.clear()
        }
        if shelf.mode == Mode::Collapsed && shelf.animation.is_none() {
            p.layout(e, Face::BadgeIcon, GLYPH);
            p.layout(e, Face::Count, &shelf.items.len().to_string());
            return;
        }
        for (face, v) in [
            (Face::TitleIcon, GLYPH),
            (Face::AutoCollapse, PIN),
            (Face::Clear, CLEAR),
            (Face::Close, "×"),
            (Face::PinBadge, PIN_BADGE),
            (Face::Pin, PIN),
            (Face::Remove, "×"),
            (Face::Empty, s.shelf(Label::Empty)),
            (Face::Footer, s.shelf(Label::Move)),
            (Face::Footer, s.shelf(Label::Copy)),
        ] {
            p.layout(e, face, v)
        }
        p.layout(
            e,
            Face::Title,
            &format!("{} ({})", s.shelf(Label::Title), shelf.items.len()),
        );
        let visible =
            ((shelf.rect[3] - shelf.rect[1] - HEADER - FOOT).max(0.) / ROW).ceil() as usize + 1;
        for (i, item) in shelf
            .items
            .iter()
            .enumerate()
            .skip((shelf.scroll / ROW) as usize)
            .take(visible)
        {
            let hot = shelf.hover.is_some_and(|h| h.row() == Some(i));
            p.layout(e, Face::Name(hot), &item.name);
            p.layout(e, Face::Source(hot), &item.source_folder);
        }
        if let Some(label) = shelf
            .hover
            .and_then(|h| h.tooltip(&shelf.items, auto_collapse))
        {
            p.layout(e, Face::Tooltip, s.shelf(label));
        }
    }
}
