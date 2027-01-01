use super::*;
use crate::views::scroll::Bar;
use crate::{strings::Strings, theme};
use oriel_preview::{
    panel::{key_scroll, overflow, scale, text_scale, Axis, Scroll, SPLITTER},
    pdf::Caret,
    PreviewType,
};
use oriel_render::{TextLayout, TextStyle};

const PAD: f32 = 12.0;
const CARD: f32 = 76.0;
const ROW: f32 = 24.0;
const LABEL: f32 = 72.0;
const COMMIT_ROW: usize = 9;
fn label_column_width(measured: f32, inner: f32) -> f32 {
    (measured + 12.).min(inner * 0.45)
}

#[cfg(test)]
mod localisation_tests {
    use super::*;

    #[test]
    fn git_display_preview_matches_path_and_current_language() {
        let mut state = State::new(&Settings::default());
        state.git_commit_path = Some("current".into());
        state.git_commit = Some(oriel_fs::git::LastCommit {
            when: "4102444800".into(),
            subject: "a|b".into(),
            author: "fixture".into(),
        });
        let current = std::path::Path::new("current");
        assert_eq!(
            state.commit_value(current, &crate::strings::EN),
            "just now · a|b · fixture"
        );
        assert_eq!(
            state.commit_value(current, &crate::strings::ZH),
            "刚刚 · a|b · fixture"
        );
        assert!(state
            .commit_value(std::path::Path::new("old"), &crate::strings::ZH)
            .is_empty());
    }

    #[test]
    fn git_display_only_overflowing_commit_values_get_a_wrapped_tip() {
        let engine = TextEngine::new().unwrap();
        let mut state = State::new(&Settings::default());
        state.rect = Some([100., 0., 260., 500.]);
        state.prepare(&engine, &crate::strings::EN);
        state.scroll = 10.;
        let y = state.rows_top() - state.scroll + 2.;
        let text = "3 days ago · a|b · fixture ".repeat(20);
        let layout = |s: &str| {
            engine
                .layout(
                    &s.encode_utf16().collect::<Vec<_>>(),
                    32767.,
                    ROW,
                    TextStyle::Name,
                    false,
                )
                .unwrap()
        };
        let layouts = state.layouts.as_mut().unwrap();
        layouts.label_width = 60.;
        layouts.rows[0] = Some((layout("Type"), layout(&text)));
        layouts.rows[COMMIT_ROW] = Some((layout("Last commit"), layout(&text)));
        let width = layouts.rows[COMMIT_ROW].as_ref().unwrap().1.width();
        layouts.prepare_commit_tip(&engine, &text, 76., 1.);
        assert!(layouts.commit_tip.as_ref().unwrap().height() > 4. * 20.);
        assert!(!state.hover_metadata([180., y]));
        assert!(state.hover_metadata([180., y + ROW]));
        assert_eq!(
            state.layouts.as_ref().unwrap().hovered,
            Some(MetadataTip::Commit)
        );
        assert!(state.hover_metadata([248., y + ROW]));
        let layouts = state.layouts.as_mut().unwrap();
        layouts.prepare_commit_tip(&engine, &text, width, 1.);
        assert!(layouts.commit_tip.is_none());
        assert!(!state.hover_metadata([180., y + ROW]));
        assert!(state.hover_metadata([120., y + ROW]));
        assert_eq!(
            state.layouts.as_ref().unwrap().hovered,
            Some(MetadataTip::Label(COMMIT_ROW))
        );
    }

    #[test]
    fn l10n_metadata_labels_grow_but_leave_room_for_values() {
        assert_eq!(super::label_column_width(120., 400.), 132.);
        assert_eq!(super::label_column_width(220., 400.), 180.);
        assert_eq!(super::label_column_width(220., 120.), 54.);
    }
}
const HASH_HEIGHT: f32 = 68.0;
const BAR_THICKNESS: f32 = 5.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ScrollArea {
    Type,
    Metadata,
}

fn scroll_input_kind(axis: Axis) -> InputKind {
    match axis {
        Axis::Horizontal => InputKind::HScroll,
        Axis::Vertical => InputKind::Scroll,
    }
}

#[derive(Clone, Copy)]
pub(in crate::window) struct ScrollDrag {
    id: PaneId,
    area: Option<ScrollArea>,
    axis: Axis,
    grab: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MetadataTip {
    Label(usize),
    Commit,
}

pub(super) struct Layouts {
    width: f32,
    name: Option<TextLayout>,
    icon: Option<TextLayout>,
    card: Option<TextLayout>,
    count: Option<TextLayout>,
    rows: [Option<(TextLayout, TextLayout)>; 10],
    widest_value: f32,
    widest_label: f32,
    label_width: f32,
    label_tips: [Option<TextLayout>; 10],
    commit_tip: Option<TextLayout>,
    hovered: Option<MetadataTip>,
    hash: Option<(TextLayout, TextLayout)>,
    hash_icons: Option<(TextLayout, TextLayout)>,
    office: Option<office::Card>,
}

impl Layouts {
    fn prepare_commit_tip(&mut self, engine: &TextEngine, text: &str, available: f32, scale: f32) {
        self.commit_tip = self.rows[COMMIT_ROW]
            .as_ref()
            .filter(|(_, value)| value.width() > available)
            .and_then(|_| {
                // A commit can be longer than the four lines used for a label.
                engine
                    .preview_layout_scaled(
                        &text.encode_utf16().collect::<Vec<_>>(),
                        400.,
                        false,
                        true,
                        scale,
                    )
                    .ok()
            });
    }
}

pub(super) struct AccessibleMetadata {
    pub index: usize,
    pub name: String,
    pub value: String,
    pub rect: [f32; 4],
}

impl State {
    fn hover_metadata(&mut self, point: [f32; 2]) -> bool {
        let next = self.rect.and_then(|[left, top, right, bottom]| {
            let layouts = self.layouts.as_ref()?;
            if point[0] < left + PAD
                || point[0] >= right - PAD
                || point[1] < top
                || point[1] >= bottom
            {
                return None;
            }
            let mut y = top - self.scroll + self.rows_top();
            for (index, row) in layouts.rows.iter().enumerate() {
                if let Some((label, _)) = row {
                    if point[1] >= y && point[1] < y + ROW {
                        if point[0] < left + PAD + layouts.label_width {
                            return (label.width() > layouts.label_width - 12.)
                                .then_some(MetadataTip::Label(index));
                        }
                        return (index == COMMIT_ROW && layouts.commit_tip.is_some())
                            .then_some(MetadataTip::Commit);
                    }
                    y += ROW;
                }
            }
            None
        });
        let Some(layouts) = &mut self.layouts else {
            return false;
        };
        let changed = layouts.hovered != next;
        layouts.hovered = next;
        changed
    }
    fn metadata_label_width(&self) -> f32 {
        self.layouts
            .as_ref()
            .map_or(LABEL * self.scale(), |l| l.label_width)
    }
    pub(super) fn accessibility_metadata(&self, strings: &Strings) -> Vec<AccessibleMetadata> {
        let Some([l, t, r, b]) = self.rect else {
            return Vec::new();
        };
        let Some(layouts) = &self.layouts else {
            return Vec::new();
        };
        let mut y = t - self.scroll + self.rows_top();
        let labels = strings.preview_rows();
        let mut out = Vec::new();
        for (index, row) in layouts.rows.iter().enumerate() {
            if row.is_none() {
                continue;
            }
            if y + ROW > t && y < b {
                out.push(AccessibleMetadata {
                    index,
                    name: labels[index].into(),
                    value: self.value(index).unwrap_or_default().into(),
                    rect: [l + PAD, y.max(t), r - PAD, (y + ROW).min(b)],
                });
            }
            y += ROW;
        }
        out
    }
    pub(super) fn accessibility_retry(&self) -> Option<[f32; 4]> {
        self.layouts
            .as_ref()?
            .office
            .as_ref()?
            .retry_rect(self.office_area()?)
    }
    pub(super) fn scale(&self) -> f32 {
        self.rect
            .map_or(1.0, |[left, _, right, _]| scale(right - left))
    }

    fn has_card(&self) -> bool {
        self.result.as_ref().is_some_and(|r| {
            !matches!(r.kind(), PreviewType::None | PreviewType::Generic)
                && !matches!(r.payload, Payload::Blank)
        })
    }

    fn row_height(&self) -> f32 {
        self.result.as_ref().map_or(0.0, |r| {
            r.values.iter().filter(|value| !value.is_empty()).count() as f32 * ROW
        })
    }

    /// Space above the metadata table (and hash block) for the type area.
    fn available_height(&self, rect: [f32; 4]) -> f32 {
        let hash = self.result.as_ref().is_some_and(|r| r.hash.visible());
        rect[3]
            - rect[1]
            - 55.0 * self.scale()
            - PAD * 2.0
            - self.row_height()
            - if hash { HASH_HEIGHT } else { 0.0 }
    }

    fn card_height(&self) -> f32 {
        if !self.has_card() {
            return 0.0;
        }
        let Some(rect) = self.rect else {
            return CARD;
        };
        match self.result.as_ref().map(|r| &r.payload) {
            Some(Payload::Pdf(_)) => self.available_height(rect).max(84.0),
            Some(Payload::Image(_)) => self.image_card_height(self.available_height(rect)),
            Some(Payload::Media(media)) => self.player.as_ref().map_or(CARD, |player| {
                player.card_height(media, rect[2] - rect[0] - 2.0 * PAD, self.scale())
            }),
            Some(Payload::Font(_)) => self.font.as_ref().map_or(CARD, |font| font.height),
            Some(payload) if payload.document().is_some() => {
                self.available_height(rect).clamp(84.0, 640.0)
            }
            _ => CARD * self.scale(),
        }
    }

    fn rows_top(&self) -> f32 {
        55.0 * self.scale()
            + if self.has_card() {
                self.card_height() + PAD
            } else {
                0.0
            }
    }

    pub(super) fn type_rect(&self) -> Option<[f32; 4]> {
        let [left, top, right, _] = self.rect?;
        let height = self.card_height();
        let y = top - self.scroll + 42.0 * self.scale();
        (height > 0.0).then_some([left + PAD, y, right - PAD, y + height])
    }

    fn hash_top(&self) -> f32 {
        self.rows_top() + self.row_height() + PAD
    }

    pub(super) fn accessibility_hash_button(&self) -> Option<[f32; 4]> {
        self.hash_button()
    }
    fn hash_button(&self) -> Option<[f32; 4]> {
        if !matches!(self.result.as_ref()?.hash, HashState::Done(_)) {
            return None;
        }
        let [_, top, right, _] = self.rect?;
        let x = right - PAD;
        let y = top - self.scroll + self.hash_top() + 21.0;
        let side = self.hash_button_side();
        Some([x - side, y, x, y + side])
    }

    fn hash_button_side(&self) -> f32 {
        (28.0 * self.scale()).max(20.0)
    }

    fn max_scroll(&self) -> f32 {
        let (Some([_, top, _, bottom]), Some(result)) = (self.rect, &self.result) else {
            return 0.0;
        };
        let hash = if result.hash.visible() {
            HASH_HEIGHT
        } else {
            0.0
        };
        overflow(
            self.rows_top() + self.row_height() + PAD + hash,
            bottom - top,
        )
    }

    pub(super) fn clamp_scroll(&mut self) {
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }

    fn values_rect(&self) -> Option<[f32; 4]> {
        let [left, top, right, _] = self.rect?;
        let height = self.row_height();
        let y = top - self.scroll + self.rows_top();
        (height > 0.0).then_some([
            left + PAD + self.metadata_label_width(),
            y,
            right - PAD,
            y + height,
        ])
    }

    fn metadata_max(&self) -> f32 {
        self.values_rect()
            .zip(self.layouts.as_ref())
            .map_or(0.0, |(rect, layouts)| {
                overflow(layouts.widest_value, rect[2] - rect[0])
            })
    }

    pub(super) fn font_max(&self) -> f32 {
        self.rect
            .zip(self.font.as_ref())
            .map_or(0.0, |(rect, font)| {
                overflow(font.widest, rect[2] - rect[0] - 2.0 * PAD - 24.0)
            })
    }

    fn image_scroll(&self, axis: Axis) -> Option<(f32, f32, f32)> {
        let view = self.image_view.as_ref().filter(|view| !view.fitted())?;
        let i = usize::from(axis == Axis::Vertical);
        let viewport = view.viewport();
        let dest = view.dest();
        let visible = viewport[i + 2] - viewport[i];
        let max = overflow(dest[i + 2] - dest[i], visible);
        Some(((viewport[i] - dest[i]).clamp(0.0, max), max, visible))
    }

    fn horizontal_scroll(&self, area: ScrollArea) -> (f32, f32) {
        if area == ScrollArea::Metadata {
            (self.metadata_x, self.metadata_max())
        } else if self.font.is_some() {
            (self.font_x, self.font_max())
        } else if let Some((offset, max, _)) = self.image_scroll(Axis::Horizontal) {
            (offset, max)
        } else {
            (self.viewport.horizontal, self.viewport.horizontal_max())
        }
    }

    fn horizontal_bar(&self, area: ScrollArea) -> Option<(Bar, f32)> {
        let (offset, max) = self.horizontal_scroll(area);
        if max <= 0.0 {
            return None;
        }
        let [l, _, r, b] = match area {
            ScrollArea::Metadata => {
                let [l, t, r, b] = self.values_rect()?;
                [l, t, r, b + BAR_THICKNESS]
            }
            ScrollArea::Type if self.image_view.is_some() => self.image_viewport()?,
            ScrollArea::Type => {
                let [l, t, r, b] = self.type_rect()?;
                let inset = if self.font.is_some() {
                    12.0
                } else {
                    super::viewport::INSET
                };
                [l + inset, t, r - inset, b - 1.0]
            }
        };
        let visible = r - l;
        let track = [l, b - BAR_THICKNESS, r, b];
        Some((
            Bar::new(track, true, visible, visible + max, offset, 18.0),
            max,
        ))
    }

    fn vertical_bar(&self, area: Option<ScrollArea>) -> Option<(Bar, f32, f32)> {
        // The reference-width panel has no vertical scrollbar chrome.
        if self.scale() == 1.0 {
            return None;
        }
        let (rect, (offset, max, visible)) = match area {
            None => {
                let rect = self.rect?;
                (rect, (self.scroll, self.max_scroll(), rect[3] - rect[1]))
            }
            Some(ScrollArea::Type) if self.image_view.is_some() => {
                (self.image_viewport()?, self.image_scroll(Axis::Vertical)?)
            }
            Some(ScrollArea::Type) => (self.type_rect()?, self.viewport.vertical_metrics()?),
            Some(ScrollArea::Metadata) => return None,
        };
        let [_, t, r, b] = rect;
        if max <= 0.001 || b - t <= 2.0 * BAR_THICKNESS {
            return None;
        }
        let track = [
            r - BAR_THICKNESS - 1.0,
            t + 1.0,
            r - 1.0,
            b - BAR_THICKNESS - 1.0,
        ];
        Some((
            Bar::new(track, false, visible, visible + max, offset, 18.0),
            max,
            offset,
        ))
    }

    fn scroll_bar_at(&self, point: [f32; 2]) -> Option<(Option<ScrollArea>, Bar)> {
        [ScrollArea::Type, ScrollArea::Metadata]
            .into_iter()
            .find_map(|area| {
                let (bar, _) = self.horizontal_bar(area)?;
                inside(bar.track, point).then_some((Some(area), bar))
            })
            .or_else(|| {
                [Some(ScrollArea::Type), None].into_iter().find_map(|area| {
                    let (bar, _, _) = self.vertical_bar(area)?;
                    inside(bar.track, point).then_some((area, bar))
                })
            })
    }

    fn card_at(&self, point: [f32; 2]) -> Option<ScrollArea> {
        if self.values_rect().is_some_and(|rect| inside(rect, point)) {
            Some(ScrollArea::Metadata)
        } else if self.image_view.is_some() {
            self.in_image(point).then_some(ScrollArea::Type)
        } else {
            self.type_rect()
                .is_some_and(|rect| inside(rect, point))
                .then_some(ScrollArea::Type)
        }
    }

    fn card_scroll(&mut self, area: ScrollArea, axis: Axis, action: Scroll) -> bool {
        if area == ScrollArea::Metadata || (axis == Axis::Horizontal && self.font.is_some()) {
            if axis != Axis::Horizontal {
                return false;
            }
            let (old, max) = self.horizontal_scroll(area);
            let next = action.offset(old, max, 0.0, ROW);
            if area == ScrollArea::Metadata {
                self.metadata_x = next;
            } else {
                self.font_x = next;
            }
            return old != next;
        }
        if let Some((old, max, visible)) = self.image_scroll(axis) {
            let delta = old - action.offset(old, max, visible, ROW);
            if delta == 0.0 {
                return false;
            }
            let pan = if axis == Axis::Horizontal {
                [delta, 0.0]
            } else {
                [0.0, delta]
            };
            return self.pan_image(pan);
        }
        self.document_scroll(axis, action)
    }

    fn scroll_input(
        &mut self,
        area: Option<ScrollArea>,
        axis: Axis,
        action: Scroll,
        engine: Option<&TextEngine>,
    ) -> bool {
        if let Some(area) = area {
            if self.card_scroll(area, axis, action) {
                if axis == Axis::Vertical {
                    if let Some(engine) = engine {
                        self.prepare_viewport(engine);
                    }
                }
                return true;
            }
        }
        if axis == Axis::Horizontal {
            return false;
        }
        let old = self.scroll;
        let visible = self.rect.map_or(0.0, |rect| rect[3] - rect[1]);
        self.scroll = action.offset(old, self.max_scroll(), visible, ROW);
        old != self.scroll
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn scroll_fields(&self) -> [(&'static str, String); 7] {
        let area = self
            .focused_card
            .or_else(|| self.type_rect().map(|_| ScrollArea::Type))
            .unwrap_or(ScrollArea::Metadata);
        let (h_offset, h_overflow) = self.horizontal_scroll(area);
        let v_offset = if area == ScrollArea::Type {
            self.image_scroll(Axis::Vertical)
                .map_or_else(|| self.viewport.vertical_offset(), |(offset, _, _)| offset)
        } else {
            0.0
        };
        [
            (
                "scroll_area",
                if area == ScrollArea::Type {
                    "type"
                } else {
                    "metadata"
                }
                .into(),
            ),
            ("h_offset", h_offset.to_string()),
            ("v_offset", v_offset.to_string()),
            ("h_overflow", (h_overflow > 0.0).to_string()),
            ("metadata_h_offset", self.metadata_x.to_string()),
            (
                "metadata_h_overflow",
                (self.metadata_max() > 0.0).to_string(),
            ),
            ("panel_scroll", self.scroll.to_string()),
        ]
    }

    fn commit_value(&self, path: &std::path::Path, strings: &Strings) -> String {
        self.git_commit
            .as_ref()
            .filter(|_| self.git_commit_path.as_deref() == Some(path))
            .map(|commit| commit.text(strings.lang()))
            .unwrap_or_default()
    }

    pub(super) fn prepare(&mut self, engine: &TextEngine, strings: &Strings) {
        // A new preview, commit or language invalidates the layouts.
        if let (None, Some(result)) = (&self.layouts, &self.result) {
            let value = self.commit_value(&result.request.target.path, strings);
            if let Some(result) = &mut self.result {
                result.values[COMMIT_ROW] = value;
            }
        }
        let Some([left, _, right, _]) = self.rect else {
            return;
        };
        let width = right - left;
        self.prepare_font(engine, strings, width);
        self.font_x = self.font_x.min(self.font_max());
        self.clamp_scroll();
        self.prepare_viewport(engine);
        self.sync_image_view();
        self.prepare_image_labels(engine, strings);
        if self.layouts.as_ref().is_some_and(|l| l.width == width) {
            return;
        }
        let s = self.scale();
        let reading = text_scale(s);
        let shape = |text: &str, width: f32, height: f32, style, font, factor| {
            let units: Vec<_> = text.encode_utf16().collect();
            engine
                .layout_sized(
                    &units,
                    width,
                    height,
                    style,
                    false,
                    (factor != 1.0).then_some(font * factor),
                )
                .ok()
        };
        let inner = (width - PAD * 2.0).max(1.0);
        let previous = self.layouts.as_ref().map(|l| scale(l.width));
        let mut layouts = self.layouts.take().unwrap_or_else(|| Layouts {
            width,
            name: None,
            icon: None,
            card: None,
            count: None,
            rows: std::array::from_fn(|_| None),
            widest_value: 0.0,
            widest_label: 0.0,
            label_width: 0.0,
            label_tips: std::array::from_fn(|_| None),
            commit_tip: None,
            hovered: None,
            hash: None,
            hash_icons: None,
            office: None,
        });
        layouts.width = width;
        layouts.hovered = None;
        layouts.office = self.office.and_then(|status| {
            office::Card::new(
                engine,
                strings,
                width,
                status,
                #[cfg(not(feature = "release"))]
                self.office_paint_at,
            )
        });
        let visual_changed = previous != Some(s);
        let reading_changed = previous.map(text_scale) != Some(reading);
        if let Some(result) = &self.result {
            let archive = matches!(result.payload, Payload::Archive(_));
            let name_changed = if archive {
                reading_changed
            } else {
                visual_changed
            };
            if name_changed {
                // PR-5: the file name keeps the reading floor (≥ 0.85) so it stays legible
                // at 160 DIP; the icon still scales with the panel.
                layouts.name = shape(
                    &result.name,
                    inner - 28.0 * s,
                    26.0 * s,
                    TextStyle::Name,
                    13.0,
                    reading,
                );
            } else if let Some(name) = &layouts.name {
                let _ = name.set_box(inner - 28.0 * s, 26.0 * s);
            }
            if visual_changed && (!archive || result.icon.is_none()) {
                layouts.icon = shape(
                    if result.request.target.folder {
                        "\u{e8b7}"
                    } else {
                        "\u{e7c3}"
                    },
                    22.0 * s,
                    26.0 * s,
                    TextStyle::Icon,
                    16.0,
                    s,
                );
            }
            if !archive && self.has_card() && visual_changed {
                layouts.card = shape(
                    strings.preview_type(result.kind()),
                    inner - 20.0 * s,
                    24.0 * s,
                    TextStyle::Name,
                    13.0,
                    s,
                );
                if let Some(info) = match &result.payload {
                    Payload::Font(font) => font.info.as_ref(),
                    _ => None,
                } {
                    let family = if info.faces > 1 {
                        format!("{} ({})", info.family, info.faces)
                    } else {
                        info.family.clone()
                    };
                    layouts.count = shape(
                        &family,
                        inner - 20.0 * s,
                        24.0 * s,
                        TextStyle::Secondary,
                        12.0,
                        s,
                    );
                } else if result.kind() == PreviewType::Font {
                    layouts.count = shape(
                        &result.name,
                        inner - 20.0 * s,
                        24.0 * s,
                        TextStyle::Secondary,
                        12.0,
                        s,
                    );
                } else if let Some(count) = result.folder_count {
                    layouts.count = shape(
                        &strings.preview_item_count(count),
                        inner - 20.0 * s,
                        24.0 * s,
                        TextStyle::Secondary,
                        12.0,
                        s,
                    );
                }
            } else {
                for layout in [&layouts.card, &layouts.count].into_iter().flatten() {
                    let _ = layout.set_width(inner - 20.0 * s);
                }
            }
            let hash_value = match &result.hash {
                HashState::Running => Some(strings.preview_hash_calculating()),
                HashState::TooLarge => Some("> 100 MB"),
                HashState::Done(value) => Some(value.as_str()),
                _ => None,
            };
            if let Some(value) = hash_value {
                let has_button = matches!(result.hash, HashState::Done(_));
                let side = self.hash_button_side();
                let body_width = if has_button {
                    inner - side - 5.0 * s
                } else {
                    inner
                };
                if reading_changed {
                    let units: Vec<_> = value.encode_utf16().collect();
                    layouts.hash = shape("SHA256", inner, 20.0, TextStyle::Strong, 13.0, reading)
                        .zip(
                            engine
                                .preview_layout_scaled(&units, body_width, true, true, reading)
                                .ok(),
                        );
                } else if let Some((label, body)) = &layouts.hash {
                    let _ = label.set_width(inner);
                    let _ = body.set_width(body_width);
                }
                if has_button && visual_changed {
                    let icon = |glyph| shape(glyph, side, side, TextStyle::Icon, 16.0, s);
                    layouts.hash_icons = icon("\u{e8c8}").zip(icon("\u{e73e}"));
                    if let Some((copy, check)) = &layouts.hash_icons {
                        let _ = copy.center();
                        let _ = check.center();
                    }
                }
            }
            if reading_changed {
                layouts.widest_value = 0.0;
                layouts.widest_label = 0.0;
                for (i, label) in strings.preview_rows().into_iter().enumerate() {
                    let value = &result.values[i];
                    if !value.is_empty() {
                        let value = shape(
                            value,
                            inner - LABEL * s,
                            ROW,
                            TextStyle::Name,
                            13.0,
                            reading,
                        )
                        .and_then(|mut value| {
                            value.untrimmed(ROW).ok()?;
                            layouts.widest_value = layouts.widest_value.max(value.width());
                            Some(value)
                        });
                        let label = shape(label, 32767., ROW, TextStyle::Secondary, 12.0, reading);
                        if let Some(label) = &label {
                            layouts.widest_label = layouts.widest_label.max(label.width());
                        }
                        layouts.label_tips[i] = engine
                            .layout_wrapped(
                                &strings.preview_rows()[i].encode_utf16().collect::<Vec<_>>(),
                                400_f32.min(inner.max(120.)),
                                96.,
                                12. * reading,
                                4,
                                false,
                            )
                            .ok();
                        layouts.rows[i] = label.zip(value);
                    }
                }
            }
            layouts.label_width = label_column_width(layouts.widest_label, inner);
            layouts.prepare_commit_tip(
                engine,
                &result.values[COMMIT_ROW],
                inner - layouts.label_width,
                reading,
            );
            for (label, _) in layouts.rows.iter().flatten() {
                let _ = label.set_width((layouts.label_width - 12.).max(1.));
            }
        } else {
            if visual_changed {
                let drawing;
                let name = if pdf::loading(self.target.as_ref()) {
                    if self.pdf_drawing {
                        drawing = strings.pdf_drawing(1);
                        &drawing
                    } else {
                        strings.pdf_loading()
                    }
                } else {
                    strings.preview_empty()
                };
                layouts.name = shape(name, inner, 24.0 * s, TextStyle::Message, 12.0, s);
                layouts.icon = shape(
                    "\u{e8a5}",
                    42.0 * s,
                    40.0 * s,
                    TextStyle::EmptyIcon,
                    24.0,
                    s,
                );
            } else if let Some(name) = &layouts.name {
                let _ = name.set_width(inner);
            }
        }
        for (_, value) in layouts.rows.iter_mut().flatten() {
            if value.width() > inner - layouts.label_width {
                value.cache_visible_glyphs(engine);
            }
        }
        self.layouts = Some(layouts);
        if let Some(input) = &mut self.input_frame {
            input.relayout |= previous.unwrap_or(input.initial_scale) != s;
        }
        self.metadata_x = self.metadata_x.min(self.metadata_max());
    }

    pub(crate) fn draw(&self, frame: &Frame<'_>, strings: &Strings) {
        let Some([left, top, right, bottom]) = self.rect else {
            return;
        };
        let rect = [left, top, right, bottom];
        let px = 1.0 / frame.dpi_scale();
        let s = self.scale();
        frame.fill(
            [left - SPLITTER, top, left, bottom],
            theme::palette().chrome.rgb,
        );
        frame.fill(rect, theme::palette().content.rgb);
        frame.fill(
            [left, top, left + px, bottom],
            theme::palette().border_subtle,
        );
        if let Some(layout) = &self.layouts {
            if let Some(card) = &layout.office {
                // PR-24: the reader's header (icon + file name) stays above the progress card.
                if let Some(result) = &self.result {
                    frame.clip(rect);
                    self.draw_header(
                        frame,
                        layout,
                        result,
                        [left + PAD, top + PAD * s, right - PAD],
                    );
                    frame.unclip();
                }
                card.draw(
                    frame,
                    self.office_area().unwrap_or(rect),
                    [
                        theme::palette().zebra.rgb,
                        theme::palette().text_primary.rgb,
                        theme::palette()
                            .border_subtle
                            .blend_over(crate::theme::palette().content.rgb),
                        theme::palette().accent.rgb,
                    ],
                );
                return;
            }
        }
        frame.clip(rect);
        if let Some(layout) = &self.layouts {
            let text = |layout: &Option<TextLayout>, rect, color| {
                if let Some(layout) = layout {
                    frame.text_layout(layout, rect, color, 1.0);
                }
            };
            if self.result.is_none() {
                let center = (top + bottom) / 2.0;
                let middle = (left + right) / 2.0;
                text(
                    &layout.icon,
                    [
                        middle - 21.0 * s,
                        center - 34.0 * s,
                        middle + 21.0 * s,
                        center + 6.0 * s,
                    ],
                    theme::palette().text_tertiary.rgb,
                );
                text(
                    &layout.name,
                    [left + PAD, center + 8.0 * s, right - PAD, center + 32.0 * s],
                    theme::palette().text_tertiary.rgb,
                );
            } else if let Some(result) = &self.result {
                let y = top - self.scroll;
                let (l, r) = (left + PAD, right - PAD);
                self.draw_header(frame, layout, result, [l, y + PAD * s, r]);
                if let Some(rect) = self
                    .type_rect()
                    .filter(|rect| rect[1] < bottom && rect[3] > top)
                {
                    self.draw_type_area(frame, layout, &result.payload, rect);
                }
                let mut row_top = y + self.rows_top();
                frame.fill(
                    [l, row_top - 5.0, r, row_top - 5.0 + px],
                    theme::palette().border_subtle,
                );
                for (index, row) in layout.rows.iter().enumerate() {
                    let Some((label, value)) = row else { continue };
                    let value_rect = [l + layout.label_width, row_top, r, row_top + ROW];
                    if self.focused_row == Some(index) {
                        frame.rounded_fill(
                            value_rect,
                            theme::metrics::ROW_RADIUS,
                            theme::palette().list_selected,
                        );
                    }
                    frame.text_layout(
                        label,
                        [l, row_top, value_rect[0], row_top + ROW],
                        theme::palette().text_tertiary.rgb,
                        1.0,
                    );
                    let clip = self.metadata_x != 0.0 || value.width() > r - value_rect[0];
                    if clip {
                        frame.clip(value_rect);
                        frame.text_layout_clipped_x(
                            value,
                            [value_rect[0] - self.metadata_x, row_top],
                            [value_rect[0], r],
                            theme::palette().text_primary.rgb,
                        );
                        frame.unclip();
                    } else {
                        frame.text_layout(
                            value,
                            value_rect,
                            theme::palette().text_primary.rgb,
                            1.0,
                        );
                    }
                    row_top += ROW;
                }
                for area in [ScrollArea::Type, ScrollArea::Metadata] {
                    if let Some((bar, _)) = self.horizontal_bar(area) {
                        frame.fill(bar.track, crate::theme::palette().bg_layer2.rgb);
                        frame.fill(bar.thumb, crate::theme::palette().scrollbar_thumb.rgb);
                    }
                }
                for area in [Some(ScrollArea::Type), None] {
                    if let Some((bar, _, _)) = self.vertical_bar(area) {
                        frame.fill(bar.track, crate::theme::palette().bg_layer2.rgb);
                        frame.fill(bar.thumb, crate::theme::palette().scrollbar_thumb.rgb);
                    }
                }
                if let Some((label, value)) = &layout.hash {
                    let y = y + self.hash_top();
                    frame.text_layout(
                        label,
                        [l, y, r, y + 20.0],
                        theme::palette().text_tertiary.rgb,
                        1.0,
                    );
                    frame.text_layout(
                        value,
                        [l, y + 23.0, r, y + HASH_HEIGHT],
                        theme::palette().text_primary.rgb,
                        1.0,
                    );
                    if let Some((copy, check)) = &layout.hash_icons {
                        if let Some(button) = self.hash_button() {
                            frame.rounded_fill(button, 4.0, theme::palette().bg_layer3.rgb);
                            let ink = if theme::palette().is_high_contrast {
                                let p = crate::controls::button_paint(
                                    theme::palette(),
                                    crate::controls::ButtonStyle::Normal,
                                    true,
                                    crate::controls::Visual::default(),
                                );
                                frame.rounded_fill(button, 4., p.fill);
                                frame.rounded_outline(button, 4., 1., p.border);
                                p.foreground.rgb
                            } else {
                                theme::palette().text_primary.rgb
                            };
                            frame.text_layout(
                                if self.hash_copied_until.is_some() {
                                    check
                                } else {
                                    copy
                                },
                                button,
                                ink,
                                1.0,
                            );
                        }
                    }
                }
            }
        }
        if self.layouts.is_none() && self.result.is_none() {
            // The software first frame already has a DirectWrite format, even
            // when the asynchronous listing hasn't created its text engine.
            use oriel_render::{DisplayList, DrawCmd};
            let y = (top + bottom) * 0.5;
            let x = (left + right) * 0.5;
            frame.outline(
                [x - 15.0 * s, y - 29.0 * s, x + 15.0 * s, y - 5.0 * s],
                theme::palette().text_tertiary.rgb,
            );
            frame.fill(
                [x + 5.0 * s, y - 29.0 * s, x + 6.0 * s, y - 5.0 * s],
                theme::palette().text_tertiary.rgb,
            );
            let label = strings.preview_empty();
            frame.display_list(&DisplayList(vec![DrawCmd::Text {
                origin: [
                    (x - label.chars().count() as f32 * 5.0 * s).max(left + PAD),
                    y + 8.0 * s,
                ],
                text: label.into(),
                size: 13.0 * s,
                color: theme::palette().text_tertiary.into(),
            }]));
        }
        if self.cancel.is_some() && self.result.is_none() {
            let w = right - left;
            // SAFETY: reads uptime without I/O or retained pointers.
            let t = (unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } % 900)
                as f32
                / 900.0;
            let x = left + t * (w + 44.0) - 44.0;
            frame.fill([x, top, x + 44.0, top + 2.0], theme::palette().accent);
        }
        frame.unclip();
        if let Some(layouts) = &self.layouts {
            if let Some(tip) = layouts.hovered {
                let split = left + PAD + layouts.label_width;
                let (index, text, start, end) = match tip {
                    MetadataTip::Label(i) => (i, &layouts.label_tips[i], left + PAD, split),
                    MetadataTip::Commit => (COMMIT_ROW, &layouts.commit_tip, split, right - PAD),
                };
                if let Some(text) = text {
                    let rows_before = layouts.rows[..index].iter().filter(|r| r.is_some()).count();
                    let y = top - self.scroll + self.rows_top() + rows_before as f32 * ROW;
                    super::super::tooltip::draw(
                        frame,
                        text,
                        [start, y, end, y + ROW],
                        [right, bottom],
                        false,
                    );
                }
            }
        }
    }

    fn draw_type_area(
        &self,
        frame: &Frame<'_>,
        layout: &Layouts,
        payload: &Payload,
        rect: [f32; 4],
    ) {
        if payload.document().is_some() {
            self.draw_viewport(frame, payload, rect);
            return;
        }
        match payload {
            Payload::Pdf(_) => {
                if let Some(reader) = &self.pdf {
                    reader.draw(frame, pdf::Palette::panel(self.dark), None);
                    self.draw_ocr_status(frame, reader.body());
                }
                return;
            }
            Payload::Image(_) => return self.draw_image(frame, rect),
            Payload::Font(_) if self.font.is_some() => return self.draw_font(frame, rect),
            Payload::Media(media) => {
                if let Some(player) = &self.player {
                    player.draw(frame, media, rect);
                }
                return;
            }
            _ => (),
        }
        let Some(card) = &layout.card else { return };
        let [left, top, right, _] = rect;
        let s = self.scale();
        frame.rounded_fill(rect, 8.0 * s, theme::palette().zebra.rgb);
        frame.text_layout(
            card,
            [
                left + 10.0 * s,
                top + 10.0 * s,
                right - 10.0 * s,
                top + 34.0 * s,
            ],
            theme::palette().text_primary.rgb,
            1.0,
        );
        if let Some(count) = &layout.count {
            frame.text_layout(
                count,
                [
                    left + 10.0 * s,
                    top + 35.0 * s,
                    right - 10.0 * s,
                    top + 59.0 * s,
                ],
                theme::palette().text_tertiary.rgb,
                1.0,
            );
        }
    }

    fn row_at(&self, [x, y]: [f32; 2]) -> Option<usize> {
        let [left, top, right, _] = self.rect?;
        if x < left + PAD + self.metadata_label_width() || x >= right - PAD {
            return None;
        }
        let offset = y - (top - self.scroll + self.rows_top());
        if offset < 0.0 {
            return None;
        }
        self.layouts
            .as_ref()?
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.is_some())
            .nth((offset / ROW) as usize)
            .map(|(index, _)| index)
    }

    pub(super) fn value(&self, i: usize) -> Option<&str> {
        self.result
            .as_ref()?
            .values
            .get(i)
            .filter(|s| !s.is_empty())
            .map(String::as_str)
    }
}

#[derive(Clone, Copy)]
pub(in crate::window) struct Drag {
    pub id: PaneId,
    pub x: f32,
    pub width: f32,
}

#[derive(Clone, Copy)]
pub(in crate::window) struct ContentDrag {
    pane: PaneId,
    middle: bool,
    kind: ContentDragKind,
}

#[derive(Clone, Copy)]
enum ContentDragKind {
    PdfPan([f32; 2]),
    PdfSelect(Caret),
    PdfProbe { start: [f32; 2], last: [f32; 2] },
    ImagePan([f32; 2]),
    ImageSelect(Caret),
}

impl State {
    fn has_copyable_text(&self) -> bool {
        self.pdf
            .as_ref()
            .is_some_and(|reader| reader.has_selection())
            || self
                .image_text
                .as_ref()
                .is_some_and(ImageText::has_selection)
            || self.selected_text().is_some()
    }
}

fn preview_target(
    rect: Option<[f32; 4]>,
    p: POINT,
    dpi: f32,
    progress: &crate::pane::progress::Panel,
) -> Option<([f32; 2], bool)> {
    let [l, t, r, b] = rect?;
    let scale = dpi.max(96.0) / 96.0;
    let [x, y] = [p.x as f32 / scale, p.y as f32 / scale];
    // The window-wide card covers both the preview and its splitter.
    ((l - SPLITTER..r).contains(&x) && (t..b).contains(&y) && progress.hit(x, y).is_none())
        .then_some(([x, y], x < l))
}

#[cfg(all(test, not(feature = "release")))]
mod progress_tests {
    use super::{preview_target, POINT};
    use crate::pane::progress::{Hit, Panel};
    use oriel_ops::manager::Status;

    fn running_job() -> Panel {
        let mut panel = Panel::default();
        panel.show_demo(&crate::strings::EN);
        panel.area = [0., 0., 1000., 800.];
        panel.rows.truncate(1);
        panel.rows[0].id = 2;
        assert_eq!(panel.rows[0].status, Status::Running);
        panel
    }

    fn pixels(x: f32, y: f32, dpi: f32) -> POINT {
        POINT {
            x: (x * dpi / 96.) as i32,
            y: (y * dpi / 96.) as i32,
        }
    }

    #[test]
    fn progress_buttons_receive_each_press_and_release_once_before_preview() {
        for width in [320., 160.] {
            let rect = Some([1000. - width, 0., 1000., 800.]);
            for dpi in [96., 144., 192.] {
                let mut preview_hits = Vec::new();
                let mut actions = Vec::new();
                for (x, y) in [(928., 724.), (958., 724.), (944., 688.)] {
                    let mut panel = running_job();
                    if preview_target(rect, pixels(x, y, dpi), dpi, &panel).is_some() {
                        preview_hits.push((x, y));
                    } else {
                        panel.press(x, y).unwrap();
                    }
                    if let Some(hit) = panel.release(x, y) {
                        actions.push(hit);
                        assert!(panel.demo_action(hit));
                    }
                    assert_eq!(panel.release(x, y), None);
                }
                assert_eq!(
                    actions,
                    [Hit::Pause(2), Hit::Cancel(2), Hit::CancelAll],
                    "width={width}, dpi={dpi}, preview consumed {preview_hits:?}"
                );
                assert!(preview_hits.is_empty());
            }
        }
    }

    #[test]
    fn progress_blank_edges_and_cancelled_presses_leave_preview_usable() {
        let mut panel = running_job();
        for width in [160., 320.] {
            let left = 1000. - width;
            let rect = Some([left, 0., 1000., 800.]);
            for dpi in [96., 144., 192.] {
                let target = |x, y| preview_target(rect, pixels(x, y, dpi), dpi, &panel);
                assert_eq!(target(984., 724.), Some(([984., 724.], false)));
                assert_eq!(target(left - 2., 400.), Some(([left - 2., 400.], true)));
                assert_eq!(target(900., 780.), None);
                assert_eq!(panel.hit(900., 780.), Some(Hit::Card));
                if width == 160. {
                    assert_eq!(target(left - 2., 724.), None);
                }
                assert_eq!(target(928., 724.), None);
                panel.press(928., 724.).unwrap();
                assert_eq!(panel.release(984., 724.), None);
                assert_eq!(panel.release(928., 724.), None);
            }
        }
        let point = pixels(928., 724., 96.);
        assert_eq!(preview_target(None, point, 96., &panel), None);
        panel.press(928., 724.).unwrap();
        panel.rows.clear();
        assert_eq!(panel.release(928., 724.), None);
        let rect = Some([680., 0., 1000., 800.]);
        assert_eq!(
            preview_target(rect, point, 96., &panel),
            Some(([928., 724.], false))
        );
    }

    #[test]
    fn progress_resume_and_single_cancel_preserve_the_other_job() {
        let mut panel = running_job();
        let mut other = panel.rows[0].clone();
        other.id = 3;
        panel.rows.push(other);
        let rect = Some([680., 0., 1000., 800.]);
        let click = |panel: &mut Panel, x, y| {
            assert_eq!(preview_target(rect, pixels(x, y, 96.), 96., panel), None);
            panel.press(x, y).unwrap();
            let action = panel.release(x, y).unwrap();
            assert!(panel.demo_action(action));
            action
        };
        assert_eq!(click(&mut panel, 928., 638.), Hit::Pause(2));
        assert_eq!(panel.rows[0].status, Status::Paused);
        assert_eq!(click(&mut panel, 928., 638.), Hit::Pause(2));
        assert_eq!(panel.rows[0].status, Status::Running);
        assert_eq!(click(&mut panel, 958., 638.), Hit::Cancel(2));
        assert_eq!(panel.rows.len(), 1);
        assert_eq!(panel.rows[0].id, 3);
        assert_eq!(click(&mut panel, 944., 688.), Hit::CancelAll);
        assert!(panel.rows.is_empty());
    }
}

impl App {
    pub(in crate::window) fn focus_preview_region(&mut self, id: PaneId) {
        self.focus_preview(id, None);
    }
    pub(in crate::window) fn preview_header_hit(&self, point: POINT) -> Option<PaneId> {
        if self.strip_blocked() || popup::is_open() || self.over_progress(point) {
            return None;
        }
        let id = self.pane_at(point.x, point.y)?;
        let header = self.ui.bank(self.slot_of(id)).header?;
        (self
            .ui
            .rects
            .get(header.preview)?
            .contains(point.x, point.y)
            && self.ui.tree.get(header.preview)?.enabled)
            .then_some(id)
    }

    fn preview_hit(&self, p: POINT) -> Option<(PaneId, [f32; 2], bool)> {
        if self.strip_blocked() || popup::is_open() {
            return None;
        }
        let id = self.pane_at(p.x, p.y)?;
        if !self.preview_slots().contains(&Some(id)) {
            return None;
        }
        let preview = &self.win.panes.get(id)?.preview;
        let rect = preview.rect.filter(|_| preview.visible());
        let (dip, grip) = preview_target(rect, p, self.g.dpi(), &self.win.services.ops.panel)?;
        Some((id, dip, grip))
    }

    pub(in crate::window) fn blur_preview(&mut self) {
        self.cancel_preview_pdf_edit();
        if let Some(pane) = self.win.panes.get_mut(self.win.panes.active_id()) {
            if pane.preview.focused {
                pane.preview.blur();
                changed(self, true);
            }
        }
    }

    pub(in crate::window::preview) fn focus_preview(&mut self, id: PaneId, row: Option<usize>) {
        self.activate_pane(id, false);
        self.ui
            .input
            .focus(&self.ui.tree, Some(self.ui.content), false);
        if let Some(pane) = self.win.panes.get_mut(id) {
            pane.preview.focused = true;
            pane.preview.focused_row = row;
            pane.preview.focused_card = row.map(|_| ScrollArea::Metadata);
            pane.preview.text_focused = false;
        }
        changed(self, true);
    }

    pub(in crate::window) fn preview_key(
        &mut self,
        chord: KeyChord,
        command: Option<&Command>,
    ) -> bool {
        if !self.win.active().preview.focused || self.strip_blocked() || popup::is_open() {
            return false;
        }
        self.cancel_preview_pdf_edit();
        if chord.vk == VK_F10.0 && chord.shift && !chord.ctrl && !chord.alt {
            // SAFETY: defer the menu to our HWND after the App borrow ends.
            unsafe {
                let _ = PostMessageW(
                    self.hwnd,
                    WM_CONTEXTMENU,
                    WPARAM(self.hwnd.0 as usize),
                    LPARAM(-1),
                );
            }
            return true;
        }
        if !chord.alt && !chord.shift {
            let p = &mut self.win.active_mut().preview;
            if p.focused_card == Some(ScrollArea::Type) {
                let stamp = p.start_input(&self.diag, InputKind::Key);
                if p.pdf.as_mut().is_some_and(|reader| {
                    if !chord.ctrl {
                        return reader.key(chord.vk);
                    }
                    let zoom = match chord.vk {
                        0x6B | 0xBB => pdf::Zoom::In,
                        0x6D | 0xBD => pdf::Zoom::Out,
                        0x30 | 0x60 => pdf::Zoom::Fit,
                        _ => return false,
                    };
                    reader.zoom(zoom, None);
                    true
                }) {
                    p.queue_input(stamp);
                    changed(self, true);
                    return true;
                }
            }
            if let Some((axis, action, panel_only)) = key_scroll(chord.vk, chord.ctrl) {
                let p = &mut self.win.active_mut().preview;
                let stamp = p.start_input(&self.diag, InputKind::Key);
                let target = if panel_only { None } else { p.focused_card };
                let moved = p.scroll_input(target, axis, action, self.text.as_ref());
                if moved {
                    p.queue_input(stamp);
                }
                changed(self, moved);
                return true;
            }
        }
        match (chord.vk, chord.ctrl, chord.alt, chord.shift) {
            (27 | 32, false, false, false) => {
                let p = &mut self.win.active_mut().preview;
                let stamp = p.start_input(&self.diag, InputKind::Key);
                p.queue_input(stamp);
                self.blur_preview();
                self.ui
                    .input
                    .focus(&self.ui.tree, Some(self.ui.content), true);
                true
            }
            (65, true, false, false) => {
                let p = &mut self.win.active_mut().preview;
                let stamp = p.start_input(&self.diag, InputKind::Key);
                let selected = if let Some(reader) = &mut p.pdf {
                    reader.select(reader.page(), 0, None);
                    true
                } else {
                    p.image_text.as_mut().is_some_and(ImageText::select_all)
                        || (p.text_focused && p.select_text_all())
                };
                if selected {
                    p.queue_input(stamp);
                    changed(self, true);
                }
                true
            }
            (67, true, false, false) => {
                self.copy_preview();
                true
            }
            _ => {
                // Preserve window shortcuts and leave the panel when they change focus.
                if matches!(chord.vk, 9 | 117)
                    || command.is_some_and(|cmd| {
                        matches!(cmd, Command::FocusPath | Command::FocusContent)
                    })
                {
                    self.blur_preview();
                    false
                } else {
                    command.is_none_or(Command::text_sensitive)
                }
            }
        }
    }

    pub(in crate::window::preview) fn copy_preview(&mut self) -> bool {
        let preview = &mut self.win.active_mut().preview;
        if let Some(reader) = preview.pdf.as_mut().filter(|reader| reader.has_selection()) {
            reader.copy(self.hwnd, &self.diag);
            return true;
        }
        if let Some(text) = preview
            .image_text
            .as_ref()
            .filter(|text| text.has_selection())
        {
            return text.copy(self.hwnd, &self.diag);
        }
        let preview = &self.win.active().preview;
        let selected = preview.selected_text();
        let Some(value) = selected.as_deref().or_else(|| {
            preview
                .focused_row
                .filter(|_| preview.focused)
                .and_then(|index| preview.value(index))
        }) else {
            return false;
        };
        self.copy_preview_value(value)
    }

    fn copy_preview_value(&self, value: &str) -> bool {
        match oriel_shell::clipboard::set_text(self.hwnd.0 as isize, value) {
            Ok(_) => true,
            Err(e) => {
                error(&self.diag, &format!("preview copy: {e}"));
                false
            }
        }
    }

    pub(in crate::window) fn preview_wheel(
        &mut self,
        point: POINT,
        input: super::super::client::WheelInput,
    ) -> bool {
        let Some((id, point, _)) = self.preview_hit(point) else {
            return false;
        };
        self.cancel_preview_pdf_edit();
        // SAFETY: plain key-state queries on this UI thread.
        let modifiers =
            unsafe { [VK_CONTROL, VK_MENU, VK_SHIFT].map(|key| GetKeyState(i32::from(key.0)) < 0) };
        if let Some(pane) = self.win.panes.get_mut(id) {
            let p = &mut pane.preview;
            let stamp = p.start_input(&self.diag, InputKind::Scroll);
            if p.pdf.as_mut().is_some_and(|reader| {
                reader.scroll_thumbs(point, -f32::from(input.delta) / 120. * 72.)
            }) {
                p.queue_input(stamp);
                changed(self, true);
                return true;
            }
            if let Some(reader) = p.pdf.as_mut().filter(|reader| reader.contains(point)) {
                if !input.tilt
                    && oriel_preview::zoom::zoom_modifier(
                        p.zoom_modifier,
                        modifiers[0],
                        modifiers[1],
                        modifiers[2],
                    )
                {
                    reader.zoom(pdf::Zoom::Wheel(f32::from(input.delta) / 120.), Some(point));
                } else if input.horizontal {
                    reader.pan([-f32::from(input.delta) * 0.5, 0.]);
                } else {
                    reader.pan([0., -f32::from(input.delta) * 0.5]);
                }
                p.queue_input(stamp);
                changed(self, true);
                return true;
            }
        }
        // Shift can also be configured as the image zoom modifier. In that case
        // a vertical wheel with that modifier still zooms; a native tilt never does.
        if (!input.horizontal || (modifiers[2] && !input.tilt))
            && self.preview_wheel_zoom(id, point, input.delta, modifiers)
        {
            return true;
        }
        let axis = if input.horizontal {
            Axis::Horizontal
        } else {
            Axis::Vertical
        };
        self.scroll_preview_at(id, point, axis, -f32::from(input.delta) * 0.5);
        true
    }

    pub(super) fn scroll_preview_at(
        &mut self,
        id: PaneId,
        point: [f32; 2],
        axis: Axis,
        amount: f32,
    ) {
        self.cancel_preview_pdf_edit();
        if let Some(pane) = self.win.panes.get_mut(id) {
            let p = &mut pane.preview;
            let stamp = p.start_input(&self.diag, scroll_input_kind(axis));
            let target = p
                .card_at(point)
                .or_else(|| p.scroll_bar_at(point).and_then(|(area, _)| area));
            let moved = p.scroll_input(target, axis, Scroll::Delta(amount), self.text.as_ref());
            if moved {
                p.queue_input(stamp);
            }
            changed(self, moved);
        }
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn preview_scroll_hook(&mut self, id: PaneId, axis: Axis, amount: f32) {
        let p = &self.win.active().preview;
        let rect = if axis == Axis::Horizontal && p.focused_card == Some(ScrollArea::Metadata) {
            p.values_rect()
        } else if p.image_view.is_some() {
            p.image_viewport()
        } else {
            p.type_rect().or_else(|| p.values_rect()).or(p.rect)
        };
        if let Some([l, t, r, b]) = rect {
            self.scroll_preview_at(id, [(l + r) / 2.0, (t + b) / 2.0], axis, amount);
        }
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn focus_preview_for_hook(&mut self, id: PaneId) {
        let p = &self.win.active().preview;
        if !p.focused {
            let target = p
                .type_rect()
                .map(|_| ScrollArea::Type)
                .or_else(|| p.values_rect().map(|_| ScrollArea::Metadata));
            self.focus_preview(id, None);
            self.win.active_mut().preview.focused_card = target;
        }
    }

    fn drag_preview_scrollbar(&mut self, drag: ScrollDrag, point: [f32; 2]) {
        if let Some(pane) = self.win.panes.get_mut(drag.id) {
            let p = &mut pane.preview;
            let stamp = p.start_input(&self.diag, scroll_input_kind(drag.axis));
            if drag.axis == Axis::Horizontal {
                if let Some((area, (bar, max))) = drag
                    .area
                    .and_then(|area| p.horizontal_bar(area).map(|bar| (area, bar)))
                {
                    let offset = bar.drag_offset(point[0], drag.grab, max);
                    let old = p.horizontal_scroll(area).0;
                    let moved = p.card_scroll(area, drag.axis, Scroll::Delta(offset - old));
                    if moved {
                        p.queue_input(stamp);
                    }
                    changed(self, moved);
                }
            } else if let Some((bar, max, old)) = p.vertical_bar(drag.area) {
                let offset = bar.drag_offset(point[1], drag.grab, max);
                if offset == old {
                    return;
                }
                if drag.area == Some(ScrollArea::Type) && p.image_view.is_none() {
                    if let Some(engine) = &self.text {
                        p.viewport.seek_vertical(offset, max);
                        p.prepare_viewport(engine);
                    }
                } else {
                    p.scroll_input(
                        drag.area,
                        drag.axis,
                        Scroll::Delta(offset - old),
                        self.text.as_ref(),
                    );
                }
                p.queue_input(stamp);
                changed(self, true);
            }
        }
    }

    pub(super) fn copy_preview_hash(&mut self, id: PaneId) -> bool {
        let Some(pane) = self.win.panes.get(id) else {
            return false;
        };
        let Some(worker::PreviewResult {
            hash: HashState::Done(value),
            ..
        }) = &pane.preview.result
        else {
            return false;
        };
        if !self.copy_preview_value(value) {
            return false;
        }
        let deadline = self.preview_now() + 1_500;
        if let Some(pane) = self.win.panes.get_mut(id) {
            pane.preview.hash_copied_until = Some(deadline);
        }
        self.preview_hash_tick();
        changed(self, true);
        true
    }

    pub(in crate::window) fn preview_hash_tick(&mut self) {
        platform::kill_timer(self.hwnd, TIMER_HASH_COPY);
        let now = self.preview_now();
        let mut repaint = false;
        let mut next = None;
        for id in self.win.preview_slots.into_iter().flatten() {
            if let Some(pane) = self.win.panes.get_mut(id) {
                let p = &mut pane.preview;
                if p.hash_copied_until.is_some_and(|expiry| expiry <= now) {
                    p.hash_copied_until = None;
                    repaint = true;
                }
                if p.ocr_notice.is_some_and(|(_, expiry)| expiry <= now) {
                    p.ocr_notice = None;
                    p.ocr_status = None;
                    repaint = true;
                }
                next = [
                    next,
                    p.hash_copied_until,
                    p.ocr_notice.map(|(_, expiry)| expiry),
                ]
                .into_iter()
                .flatten()
                .min();
            }
        }
        if let Some(next) = next {
            platform::set_timer(self.hwnd, TIMER_HASH_COPY, (next - now) as u32);
        }
        changed(self, repaint);
    }

    fn begin_preview_content_drag(&mut self, id: PaneId, point: [f32; 2], middle: bool) -> bool {
        if !middle {
            self.focus_preview(id, None);
        }
        let Some(pane) = self.win.panes.get_mut(id) else {
            return false;
        };
        let p = &mut pane.preview;
        if !middle {
            p.focused_card = Some(ScrollArea::Type);
        }
        let stamp = p.start_input(&self.diag, InputKind::Drag);
        let kind = if let Some(reader) = &mut p.pdf {
            if middle {
                ContentDragKind::PdfPan(point)
            } else if let Some(caret) = reader.begin_selection(point) {
                ContentDragKind::PdfSelect(caret)
            } else if reader.fetching_at(point) {
                ContentDragKind::PdfProbe {
                    start: point,
                    last: point,
                }
            } else {
                ContentDragKind::PdfPan(point)
            }
        } else if middle {
            ContentDragKind::ImagePan(point)
        } else if let Some(caret) = p.image_text_down(point) {
            ContentDragKind::ImageSelect(caret)
        } else if p.image_view.is_some_and(|view| !view.fitted()) {
            ContentDragKind::ImagePan(point)
        } else {
            return false;
        };
        p.queue_input(stamp);
        self.win.preview_content_drag = Some(ContentDrag {
            pane: id,
            middle,
            kind,
        });
        true
    }

    fn move_preview_content(&mut self, point: [f32; 2]) {
        let Some(ContentDrag {
            pane: id,
            middle,
            kind,
        }) = self.win.preview_content_drag
        else {
            return;
        };
        let Some(pane) = self.win.panes.get_mut(id) else {
            return;
        };
        let p = &mut pane.preview;
        if !p.visible() || (!middle && !p.focused) {
            return;
        }
        let stamp = p.start_input(&self.diag, InputKind::Drag);
        let next = match kind {
            ContentDragKind::PdfPan(last) => {
                if let Some(reader) = &mut p.pdf {
                    reader.pan([last[0] - point[0], last[1] - point[1]]);
                }
                ContentDragKind::PdfPan(point)
            }
            ContentDragKind::PdfSelect(caret) => {
                if let Some(reader) = &mut p.pdf {
                    reader.drag_selection(caret, point);
                }
                kind
            }
            ContentDragKind::PdfProbe { start, .. } => {
                ContentDragKind::PdfProbe { start, last: point }
            }
            ContentDragKind::ImageSelect(caret) => {
                p.image_text_drag(caret, point);
                kind
            }
            ContentDragKind::ImagePan(last) => {
                self.win.preview_content_drag = Some(ContentDrag {
                    pane: id,
                    middle,
                    kind: ContentDragKind::ImagePan(point),
                });
                self.preview_pan(id, [point[0] - last[0], point[1] - last[1]]);
                return;
            }
        };
        p.queue_input(stamp);
        self.win.preview_content_drag = Some(ContentDrag {
            pane: id,
            middle,
            kind: next,
        });
        self.resolve_preview_pdf_probe(id);
        changed(self, true);
    }

    pub(super) fn resolve_preview_pdf_probe(&mut self, id: PaneId) {
        let Some(drag) = &mut self.win.preview_content_drag else {
            return;
        };
        let ContentDragKind::PdfProbe { start, last } = drag.kind else {
            return;
        };
        if drag.pane != id {
            return;
        }
        let Some(reader) = self
            .win
            .panes
            .get_mut(id)
            .filter(|pane| pane.preview.focused && pane.preview.visible())
            .and_then(|pane| pane.preview.pdf.as_mut())
        else {
            return;
        };
        if let Some(caret) = reader.begin_selection(start) {
            reader.drag_selection(caret, last);
            drag.kind = ContentDragKind::PdfSelect(caret);
        } else if !reader.fetching_at(start) {
            reader.pan([start[0] - last[0], start[1] - last[1]]);
            drag.kind = ContentDragKind::PdfPan(last);
        }
    }

    fn preview_drag_text(&mut self, id: PaneId, point: POINT) {
        let scale = self.g.dpi().max(96.0) / 96.0;
        let dip = [point.x as f32 / scale, point.y as f32 / scale];
        if let Some(pane) = self.win.panes.get_mut(id) {
            let p = &mut pane.preview;
            if let (Some((start, _)), Some(end)) = (p.viewport.selection, p.text_position(dip)) {
                p.viewport.selection = Some((start, end));
                if let Some(rect) = p.type_rect() {
                    let outside = dip[1] - dip[1].clamp(rect[1], rect[3]);
                    if p.card_scroll(
                        ScrollArea::Type,
                        Axis::Vertical,
                        Scroll::Delta(outside.clamp(-64.0, 64.0)),
                    ) {
                        if let Some(engine) = &self.text {
                            p.prepare_viewport(engine);
                        }
                    }
                }
                changed(self, true);
            }
        }
    }
}

pub(super) fn inside([left, top, right, bottom]: [f32; 4], [x, y]: [f32; 2]) -> bool {
    (left..right).contains(&x) && (top..bottom).contains(&y)
}

fn client_dip(app: &App, lp: LPARAM) -> [f32; 2] {
    let point = screen_point(lp);
    let dpi = app.g.dpi().max(96.0) / 96.0;
    [point.x as f32 / dpi, point.y as f32 / dpi]
}

pub(in crate::window) fn message(hwnd: HWND, msg: u32, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_SETCURSOR if lp.0 as u16 == HTCLIENT as u16 => {
            let cursor = if with_app(|a| a.win.preview_drag.is_some()).unwrap_or(false) {
                Some(IDC_SIZEWE)
            } else {
                let mut point = POINT::default();
                // SAFETY: query-only cursor and coordinate conversion.
                let valid = unsafe {
                    GetCursorPos(&mut point).is_ok() && ScreenToClient(hwnd, &mut point).as_bool()
                };
                valid
                    .then(|| {
                        with_app(|a| {
                            let (id, dip, grip) = a.preview_hit(point)?;
                            if grip {
                                Some(IDC_SIZEWE)
                            } else {
                                let preview = &mut a.win.panes.get_mut(id)?.preview;
                                if let Some(reader) = &mut preview.pdf {
                                    let control = reader.control_at(dip);
                                    if control == Some(pdf::Control::Page) || reader.hover_text(dip)
                                    {
                                        return Some(IDC_IBEAM);
                                    }
                                    if control.is_some()
                                        || reader.thumb_at(dip).is_some()
                                        || reader.contains(dip)
                                    {
                                        return Some(IDC_HAND);
                                    }
                                }
                                if preview.image_text_cursor(dip) {
                                    return Some(IDC_IBEAM);
                                }
                                (preview.office_retry_at(dip) || preview.media_hit(dip).is_some())
                                    .then_some(IDC_HAND)
                            }
                        })
                        .flatten()
                    })
                    .flatten()
            }?;
            // SAFETY: system-owned cursor.
            unsafe {
                SetCursor(LoadCursorW(None, cursor).ok()?);
            }
            Some(LRESULT(1))
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let point = screen_point(lp);
            // SAFETY: read-only capture query; leave a list gesture with its owner.
            if unsafe { GetCapture() } == hwnd {
                return None;
            }
            if let Some(id) = with_app(|a| a.preview_header_hit(point)).flatten() {
                rename::finish(false, false);
                with_app(|a| {
                    a.cancel_preview_pdf_edit();
                    a.win.preview_header_press = Some(id);
                });
                // SAFETY: own HWND, App borrow released before capture can re-enter.
                unsafe {
                    SetCapture(hwnd);
                }
                if unsafe { GetCapture() } != hwnd {
                    with_app(|a| a.win.preview_header_press = None);
                }
                return Some(LRESULT(0));
            }
            let (id, dip, grip) = with_app(|a| a.preview_hit(point)).flatten()?;
            rename::finish(false, false);
            let page = !grip
                && with_app(|a| {
                    a.win
                        .panes
                        .get(id)
                        .and_then(|pane| pane.preview.pdf.as_ref())
                        .and_then(|reader| reader.control_at(dip))
                        == Some(pdf::Control::Page)
                })
                .unwrap_or(false);
            if page && pdf_edit::start(hwnd, id) {
                return Some(LRESULT(0));
            }
            let capture = with_app(|a| {
                a.cancel_preview_pdf_edit();
                let pane = a.win.panes.get(id)?;
                if grip {
                    let [left, _, right, _] = pane.preview.rect?;
                    a.win.preview_drag = Some(Drag {
                        id,
                        x: dip[0],
                        width: right - left,
                    });
                    a.activate_pane(id, false);
                    return Some(false);
                }
                let preview = &pane.preview;
                if preview.office_retry_at(dip) {
                    a.focus_preview(id, None);
                    a.retry_office_preview(id);
                    return Some(false);
                }
                if let Some(control) = preview
                    .pdf
                    .as_ref()
                    .and_then(|reader| reader.control_at(dip))
                {
                    a.focus_preview(id, None);
                    let p = &mut a.win.active_mut().preview;
                    let stamp = p.start_input(&a.diag, InputKind::Drag);
                    p.focused_card = Some(ScrollArea::Type);
                    if let Some(reader) = &mut p.pdf {
                        reader.control(control);
                    }
                    p.queue_input(stamp);
                    return Some(false);
                }
                if let Some(reader) = &preview.pdf {
                    if let Some(page) = reader.thumb_at(dip) {
                        a.focus_preview(id, None);
                        let p = &mut a.win.active_mut().preview;
                        p.focused_card = Some(ScrollArea::Type);
                        let stamp = p.start_input(&a.diag, InputKind::Drag);
                        if let Some(reader) = &mut p.pdf {
                            reader.jump(page);
                        }
                        p.queue_input(stamp);
                        return Some(false);
                    }
                    if reader.contains(dip) {
                        return Some(a.begin_preview_content_drag(id, dip, false));
                    }
                }
                if let Some((area, bar)) = preview.scroll_bar_at(dip) {
                    let i = usize::from(!bar.horizontal);
                    let grab = if inside(bar.thumb, dip) {
                        dip[i] - bar.thumb[i]
                    } else {
                        (bar.thumb[i + 2] - bar.thumb[i]) / 2.0
                    };
                    let axis = if bar.horizontal {
                        Axis::Horizontal
                    } else {
                        Axis::Vertical
                    };
                    let drag = ScrollDrag {
                        id,
                        area,
                        axis,
                        grab,
                    };
                    a.focus_preview(id, None);
                    a.win.active_mut().preview.focused_card = area;
                    a.win.preview_scroll_drag = Some(drag);
                    a.drag_preview_scrollbar(drag, dip);
                    return Some(true);
                }
                if let Some(action) = preview.media_hit(dip) {
                    a.focus_preview(id, None);
                    a.preview_media_action(id, action);
                    return Some(false);
                }
                if let Some(action) = preview.image_button_at(dip) {
                    a.focus_preview(id, None);
                    a.win.active_mut().preview.focused_card = Some(ScrollArea::Type);
                    a.preview_zoom(id, action, None);
                    return Some(false);
                }
                if preview.in_image(dip) {
                    return Some(a.begin_preview_content_drag(id, dip, false));
                }
                let hash = preview.hash_button().is_some_and(|rect| inside(rect, dip));
                let index = preview
                    .type_rect()
                    .filter(|rect| inside(*rect, dip))
                    .and_then(|_| preview.text_position(dip));
                let target = preview.card_at(dip);
                a.focus_preview(id, preview.row_at(dip));
                a.win.active_mut().preview.focused_card = target;
                if hash {
                    a.copy_preview_hash(id);
                }
                if let Some(index) = index {
                    let p = &mut a.win.active_mut().preview;
                    p.text_focused = true;
                    p.viewport.selection = Some((index, index));
                    a.win.preview_selection_drag = Some(id);
                }
                Some(index.is_some())
            })
            .flatten()
            .unwrap_or(false);
            sync_focus(false);
            if capture || !grip {
                edit::focus(hwnd, false);
            }
            if grip || capture {
                // SAFETY: own HWND and no active App borrow across capture change.
                unsafe {
                    SetCapture(hwnd);
                }
                if unsafe { GetCapture() } != hwnd {
                    with_app(|a| {
                        a.win.preview_drag = None;
                        a.win.preview_scroll_drag = None;
                        a.win.preview_selection_drag = None;
                        a.win.preview_content_drag = None;
                    });
                }
            }
            Some(LRESULT(0))
        }
        WM_MBUTTONDOWN => {
            // SAFETY: read-only capture query; preserve an existing gesture.
            if !unsafe { GetCapture() }.0.is_null() {
                return None;
            }
            let point = screen_point(lp);
            let panning = with_app(|a| {
                let (id, dip, grip) = a.preview_hit(point)?;
                let pane = a.win.panes.get(id)?;
                (!grip
                    && (pane.preview.in_image(dip)
                        || pane
                            .preview
                            .pdf
                            .as_ref()
                            .is_some_and(|reader| reader.contains(dip))))
                .then(|| {
                    a.cancel_preview_pdf_edit();
                    a.begin_preview_content_drag(id, dip, true)
                })
            })
            .flatten();
            if panning != Some(true) {
                return None;
            }
            // SAFETY: own HWND, no App borrow across the capture change.
            unsafe {
                SetCapture(hwnd);
            }
            // SAFETY: query capture from this UI thread.
            if unsafe { GetCapture() } != hwnd {
                with_app(|a| a.win.preview_content_drag = None);
            }
            Some(LRESULT(0))
        }
        WM_MBUTTONUP => {
            let panning = with_app(|a| {
                if a.win.preview_content_drag.is_some_and(|drag| drag.middle) {
                    a.move_preview_content(client_dip(a, lp));
                    a.win.preview_content_drag = None;
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
            if !panning {
                return None;
            }
            // SAFETY: outside the App borrow. Release only our own capture.
            unsafe {
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            }
            Some(LRESULT(0))
        }
        WM_MOUSELEAVE => {
            with_app(|a| {
                let mut dirty = false;
                for pane in a.win.panes.iter_mut() {
                    dirty |= pane.preview.hover_metadata([-1., -1.]);
                }
                changed(a, dirty);
            });
            None
        }
        WM_MOUSEMOVE => {
            with_app(|a| {
                // SAFETY: read-only capture query for this UI thread's hover routing.
                let point =
                    if unsafe { GetCapture() }.0.is_null() && !a.over_progress(screen_point(lp)) {
                        client_dip(a, lp)
                    } else {
                        [-1., -1.]
                    };
                let mut dirty = false;
                for pane in a.win.panes.iter_mut() {
                    dirty |= pane.preview.hover_metadata(point);
                }
                changed(a, dirty);
            });
            let drag = with_app(|a| {
                if a.win.preview_content_drag.is_some() {
                    a.move_preview_content(client_dip(a, lp));
                    return Some(());
                }
                if let Some(drag) = a.win.preview_scroll_drag {
                    a.drag_preview_scrollbar(drag, client_dip(a, lp));
                    return Some(());
                }
                if let Some(id) = a.win.preview_selection_drag {
                    a.preview_drag_text(id, screen_point(lp));
                    return Some(());
                }
                let drag = a.win.preview_drag?;
                let [x, _] = client_dip(a, lp);
                a.resize_preview(
                    drag.id,
                    (drag.width + drag.x - x).max(oriel_preview::panel::MIN_WIDTH),
                    InputKind::Drag,
                );
                Some(())
            })
            .flatten();
            if drag.is_some() || with_app(|a| a.win.preview_header_press.is_some()).unwrap_or(false)
            {
                Some(LRESULT(0))
            } else {
                // SAFETY: read-only capture query; hover must not interfere with another drag.
                if unsafe { GetCapture() }.0.is_null() {
                    with_app(|a| {
                        let (id, dip, _) = a.preview_hit(screen_point(lp))?;
                        a.win
                            .panes
                            .get_mut(id)?
                            .preview
                            .pdf
                            .as_mut()?
                            .hover_text(dip);
                        Some(())
                    });
                }
                None
            }
        }
        WM_LBUTTONUP => {
            let handled = with_app(|a| {
                if let Some(id) = a.win.preview_header_press.take() {
                    if a.preview_header_hit(screen_point(lp)) == Some(id) {
                        a.toggle_preview(id);
                    }
                    true
                } else if a.win.preview_content_drag.is_some_and(|drag| !drag.middle) {
                    a.move_preview_content(client_dip(a, lp));
                    a.win.preview_content_drag = None;
                    true
                } else if let Some(id) = a.win.preview_selection_drag.take() {
                    a.preview_drag_text(id, screen_point(lp));
                    true
                } else if let Some(drag) = a.win.preview_scroll_drag.take() {
                    a.drag_preview_scrollbar(drag, client_dip(a, lp));
                    true
                } else if let Some(drag) = a.win.preview_drag.take() {
                    let [x, _] = client_dip(a, lp);
                    a.resize_preview(
                        drag.id,
                        (drag.width + drag.x - x).max(oriel_preview::panel::MIN_WIDTH),
                        InputKind::Drag,
                    );
                    // The final width can match the last move. Present once
                    // more so archive text adopts the settled reading scale.
                    changed(a, true);
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
            if handled {
                // SAFETY: outside the App borrow. Release only our own capture.
                unsafe {
                    if GetCapture() == hwnd {
                        let _ = ReleaseCapture();
                    }
                }
                Some(LRESULT(0))
            } else {
                None
            }
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            with_app(|a| {
                a.win.preview_content_drag = None;
                let splitter = a.win.preview_drag.take().is_some();
                changed(a, splitter);
                a.win.preview_scroll_drag = None;
                a.win.preview_selection_drag = None;
                a.win.preview_header_press = None;
            });
            None
        }
        WM_RBUTTONUP | WM_CONTEXTMENU => {
            let keyboard = msg == WM_CONTEXTMENU && lp.0 == -1;
            let mut client = screen_point(lp);
            if msg == WM_CONTEXTMENU && !keyboard {
                // SAFETY: message supplies screen coordinates; client is live stack storage.
                if !unsafe { ScreenToClient(hwnd, &mut client) }.as_bool() {
                    return None;
                }
            }
            let hit =
                with_app(|a| {
                    if keyboard {
                        return a.win.active().preview.focused.then(|| {
                            (a.win.panes.active_id(), a.win.active().preview.focused_row)
                        });
                    }
                    let (id, point, _) = a.preview_hit(client)?;
                    Some((id, a.win.panes.get(id)?.preview.row_at(point)))
                })
                .flatten();
            let (id, row) = hit?;
            rename::finish(false, false);
            let (label, offer_copy) = with_app(|a| {
                a.cancel_preview_pdf_edit();
                let p = &a.win.panes.get(id)?.preview;
                let copyable = p.has_copyable_text();
                let (text_focused, card) = (p.text_focused, p.focused_card);
                a.focus_preview(id, row);
                if copyable {
                    let p = &mut a.win.active_mut().preview;
                    p.text_focused = text_focused;
                    p.focused_card = card;
                }
                Some((
                    a.win.active().model.strings.preview_copy(),
                    copyable || row.is_some(),
                ))
            })
            .flatten()?;
            sync_focus(false);
            edit::focus(hwnd, false);
            if offer_copy {
                let mut p = screen_point(lp);
                let label = crate::pane::context_menu::menu_text(
                    label,
                    Some('C'),
                    None,
                    browse::strings().lang(),
                );
                let label: Vec<_> = label.encode_utf16().chain(Some(0)).collect();
                // SAFETY: a menu owned exclusively by this call; popup can re-enter,
                // so it must run after releasing App.
                unsafe {
                    if keyboard {
                        let _ = GetCursorPos(&mut p);
                    } else if msg == WM_RBUTTONUP {
                        let _ = ClientToScreen(hwnd, &mut p);
                    }
                    if let Ok(menu) = CreatePopupMenu() {
                        let _ = AppendMenuW(menu, MF_STRING, 1, PCWSTR(label.as_ptr()));
                        let picked = TrackPopupMenu(
                            menu,
                            TPM_RETURNCMD | TPM_RIGHTBUTTON,
                            p.x,
                            p.y,
                            0,
                            hwnd,
                            None,
                        );
                        let _ = DestroyMenu(menu);
                        if picked.0 == 1 {
                            with_app(|a| {
                                if a.win.panes.active_id() == id {
                                    a.copy_preview();
                                }
                            });
                        }
                    }
                }
            }
            Some(LRESULT(0))
        }
        _ => None,
    }
}

impl State {
    /// Icon + file name row at `[left, top, right]` (shared by the preview and the Office card).
    fn draw_header(
        &self,
        frame: &Frame<'_>,
        layout: &Layouts,
        result: &super::worker::PreviewResult,
        [l, header_top, r]: [f32; 3],
    ) {
        let s = self.scale();
        let icon_top = header_top + 5.0 * s;
        let icon_rect = [l, icon_top, l + 16.0 * s, icon_top + 16.0 * s];
        let ink = theme::palette().text_primary.rgb;
        let target = &result.request.target;
        let has_chosen_icon =
            target.folder && folder_icons::draw(frame, &target.path, icon_rect, ink, 1.0).is_some();
        let usual_icon = result.icon.as_ref().filter(|_| !has_chosen_icon);
        let usual_glyph = layout.icon.as_ref().filter(|_| !has_chosen_icon);
        if let Some(icon) = usual_icon {
            frame.bitmap(
                icon_rect,
                icon.width,
                icon.height,
                icon.stride,
                &icon.pixels,
                1.0,
            );
        } else if let Some(glyph) = usual_glyph {
            frame.text_layout(
                glyph,
                [l, header_top, l + 22.0 * s, header_top + 26.0 * s],
                theme::palette().text_tertiary.rgb,
                1.0,
            );
        }
        if let Some(name) = &layout.name {
            frame.text_layout(
                name,
                [l + 28.0 * s, header_top, r, header_top + 26.0 * s],
                theme::palette().text_primary.rgb,
                1.0,
            );
        }
    }

    /// Area of the Office progress card: below the header when a result is shown.
    fn office_area(&self) -> Option<[f32; 4]> {
        let [l, t, r, b] = self.rect?;
        let offset = if self.result.is_some() {
            (PAD + 26.0) * self.scale() + 4.0
        } else {
            0.0
        };
        Some([l, (t + offset).min(b), r, b])
    }

    #[cfg(not(feature = "release"))]
    pub(super) fn office_card_painted(
        &mut self,
        diag: &SharedDiagnostics,
        pane: PaneId,
        frame_started: Instant,
        window_cpu: Duration,
    ) {
        if self.office_paint_at.is_some()
            && self
                .layouts
                .as_mut()
                .and_then(|layout| layout.office.as_mut())
                .is_some_and(|card| {
                    card.record_first_paint(diag, &pane.0.to_string(), frame_started, window_cpu)
                })
        {
            self.office_paint_at = None;
        }
    }

    fn office_retry_at(&self, point: [f32; 2]) -> bool {
        self.office_area()
            .and_then(|area| self.layouts.as_ref()?.office.as_ref()?.retry_rect(area))
            .is_some_and(|button| inside(button, point))
    }
}
