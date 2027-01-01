//! Floating reader controls. Drawing, pointer input and accessibility use the same bounds.
use super::*;
use oriel_render::{TextLayout, TextStyle};
use pdf::Control::{self, *};

const INSET: f32 = 16.;
const HEIGHT: f32 = 34.;
const SLIDER_WIDTH: f32 = 64.;

pub(super) struct Dock {
    pub rect: [f32; 4],
    pub slider: Option<[f32; 4]>,
    controls: Vec<(Control, [f32; 4], Option<TextLayout>)>,
    total: Option<TextLayout>,
    page: usize,
    pub zoom: f32,
    max_zoom: f32,
}

fn centered(engine: &TextEngine, text: &str, width: f32, icon: bool) -> Option<TextLayout> {
    let style = if icon {
        TextStyle::Icon
    } else {
        TextStyle::Name
    };
    let layout = engine
        .layout_sized(
            &text.encode_utf16().collect::<Vec<_>>(),
            width,
            24.,
            style,
            false,
            Some(if icon { 13. } else { 11. }),
        )
        .ok()?;
    layout.center().ok()?;
    Some(layout)
}

impl Dock {
    // Shell thumbnails use the three native image buttons from QuickLookWindow.xaml.
    fn thumbnail(width: f32, footer: f32, engine: &TextEngine) -> Self {
        let right = width - 4.;
        let top = footer - 36.;
        let left = right - 122.;
        let controls = [
            (Out, left, 32., "\u{e738}"),
            (Percent, left + 34., 54., "100%"),
            (In, right - 32., 32., "\u{e710}"),
        ]
        .into_iter()
        .map(|(control, x, w, text)| {
            (
                control,
                [x, top, x + w, top + 32.],
                centered(engine, text, w, control != Percent),
            )
        })
        .collect();
        Self {
            rect: [left, top, right, top + 32.],
            slider: None,
            controls,
            total: None,
            page: 0,
            zoom: 0.,
            max_zoom: 8.,
        }
    }

    fn new(width: f32, footer: f32, pages: usize, engine: &TextEngine) -> Self {
        let y = footer - INSET - HEIGHT;
        let right = width - INSET;
        let mut x = right - 6.;
        let mut controls = Vec::with_capacity(9);
        // Lay out from the fixed right edge so that page count never moves the zoom buttons.
        let mut add = |control, width, text: &str, icon, gap| {
            x -= width;
            let rect = [x, y + 5., x + width, y + 29.];
            let label = (!text.is_empty())
                .then(|| centered(engine, text, width, icon))
                .flatten();
            controls.push((control, rect, label));
            x -= gap;
            rect
        };
        add(Actual, 28., "1:1", false, 2.);
        add(Fit, 22., "\u{e9a6}", true, 2.);
        add(In, 22., "\u{e710}", true, 2.);
        let percent = add(Percent, 38., "", false, SLIDER_WIDTH + 4.);
        let slider_right = percent[0] - 2.;
        let slider = [slider_right - SLIDER_WIDTH, y + 5., slider_right, y + 29.];
        add(Out, 22., "\u{e738}", true, if pages > 0 { 12. } else { 0. });
        let total = if pages > 0 {
            add(Next, 24., "\u{e76c}", true, 54.);
            add(Page, 48., "", false, 2.);
            add(Previous, 24., "\u{e76b}", true, 2.);
            add(Thumbs, 24., "\u{e8a9}", true, 0.);
            centered(engine, &format!("/ {pages}"), 52., false)
        } else {
            None
        };
        controls.reverse();
        Self {
            rect: [x - 6., y, right, y + HEIGHT],
            slider: Some(slider),
            controls,
            total,
            page: 0,
            zoom: 0.,
            max_zoom: if pages == 0 {
                8.
            } else {
                oriel_preview::pdf::MAX_ZOOM
            },
        }
    }

    pub fn rect_of(&self, control: Control) -> Option<[f32; 4]> {
        self.controls.iter().find(|c| c.0 == control).map(|c| c.1)
    }

    pub fn hit(&self, point: [f32; 2]) -> Option<Control> {
        self.controls
            .iter()
            .find(|c| panel::inside(c.1, point))
            .map(|c| c.0)
    }

    pub fn max_zoom(&self) -> f32 {
        self.max_zoom
    }

    pub fn zoom_at(&self, x: f32) -> Option<f32> {
        let fraction = ((x - self.slider?[0]) / SLIDER_WIDTH).clamp(0., 1.);
        Some((fraction * self.max_zoom()).max(0.001))
    }

    pub fn draw(
        &self,
        frame: &Frame<'_>,
        p: paint::Palette,
        hover: Option<paint::Button>,
        thumbs: bool,
    ) {
        if self.slider.is_some() {
            frame.rounded_fill(self.rect, 10., p.layer);
            frame.rounded_outline(self.rect, 10., 1., p.border);
        }
        for (control, rect, layout) in &self.controls {
            let [l, t, r, b] = *rect;
            if self.slider.is_none() {
                frame.rounded_fill(*rect, 4., p.layer);
                frame.rounded_outline(*rect, 4., 1., p.border);
            }
            if *control == Page || (*control == Thumbs && thumbs) {
                frame.rounded_fill(*rect, 4., p.background);
                frame.rounded_outline(*rect, 4., 1., p.border);
            }
            if hover == Some(paint::Button::Reader(*control)) {
                frame.rounded_fill_alpha(*rect, 4., p.ink, 0.12);
            }
            if let Some(layout) = layout {
                frame.text_layout(layout, *rect, p.ink, 1.);
            }
            if *control == Page {
                if let Some(total) = &self.total {
                    frame.text_layout(total, [r, t, r + 52., b], p.subtle, 1.);
                }
            }
            if *control == Out && self.page > 0 {
                frame.line_alpha([l - 6., t], [l - 6., b], p.subtle, 1., 0.55);
            }
        }
        let Some([l, t, r, b]) = self.slider else {
            return;
        };
        let y = (t + b) * 0.5;
        let x = l + (r - l) * (self.zoom / self.max_zoom()).min(1.);
        frame.rounded_fill_alpha([l, y - 2., r, y + 2.], 2., p.ink, 0.28);
        frame.rounded_fill([l, y - 2., x, y + 2.], 2., p.subtle);
        frame.rounded_fill([x - 5., y - 5., x + 5., y + 5.], 5., p.ink);
    }
}

pub(super) fn prepare(
    dock: &mut Option<Dock>,
    state: &State,
    engine: &TextEngine,
    width: f32,
    footer: f32,
) {
    let (pages, page, zoom) = if let Some(reader) = &state.pdf {
        if reader.pages() == 0 {
            *dock = None;
            return;
        }
        (reader.pages(), reader.page() + 1, reader.zoom_factor())
    } else if let Some(view) = &state.image_view {
        (0, 0, view.scale())
    } else {
        *dock = None;
        return;
    };
    let dock = dock.get_or_insert_with(|| {
        if thumbnail(state) {
            Dock::thumbnail(width, footer, engine)
        } else {
            Dock::new(width, footer, pages, engine)
        }
    });
    if dock.zoom == zoom && dock.page == page {
        return;
    }
    for (control, rect, label) in &mut dock.controls {
        let text = match *control {
            Percent if dock.slider.is_some() && zoom != dock.zoom => {
                oriel_preview::pdf::percent(zoom)
            }
            Page if page != dock.page => page.to_string(),
            _ => continue,
        };
        *label = centered(engine, &text, rect[2] - rect[0], false);
    }
    dock.zoom = zoom;
    dock.page = page;
}

#[test]
fn quicklook_thumbnail_has_native_reset_without_slider() {
    let engine = TextEngine::new().unwrap();
    let dock = Dock::thumbnail(500., 354., &engine);
    assert_eq!(dock.rect, [374., 318., 496., 350.]);
    assert_eq!(dock.hit([435., 334.]), Some(Percent));
    assert_eq!(dock.controls.len(), 3);
    assert!(dock.zoom_at(435.).is_none());
}

#[test]
fn quicklook_pdf_dock_fits_and_hits_the_editable_page_at_minimum_width() {
    let engine = TextEngine::new().unwrap();
    let dock = Dock::new(500., 354., 100_000, &engine);
    assert!(dock.rect[0] >= 16.);
    assert_eq!(&dock.rect[1..], &[304., 484., 338.]);
    assert!(dock
        .controls
        .windows(2)
        .all(|pair| pair[0].1[2] < pair[1].1[0]));
    for (control, rect, _) in &dock.controls {
        assert_eq!(dock.hit([rect[0] + 1., rect[1] + 1.]), Some(*control));
    }
    assert_eq!(
        dock.rect_of(Page).unwrap()[2] - dock.rect_of(Page).unwrap()[0],
        48.
    );
    assert_eq!(
        dock.controls.iter().map(|c| c.0).collect::<Vec<_>>(),
        [Thumbs, Previous, Page, Next, Out, Percent, In, Fit, Actual]
    );
}

#[test]
fn quicklook_zoom_slider_tracks_image_and_pdf_limits() {
    let engine = TextEngine::new().unwrap();
    let dock = Dock::new(500., 354., 0, &engine);
    assert!(dock.rect_of(Page).is_none());
    let slider = dock.slider.unwrap();
    assert_eq!(slider[2] - slider[0], 64.);
    assert_eq!(dock.zoom_at(0.), Some(0.001));
    assert_eq!(dock.zoom_at(slider[0] + 8.), Some(1.));
    assert_eq!(dock.zoom_at(500.), Some(8.));
    let dock = Dock::new(500., 354., 3, &engine);
    assert_eq!(dock.zoom_at(500.), Some(4.));
}

impl Window {
    pub(super) fn reader_control(&mut self, control: Control) {
        if let Some(reader) = &mut self.state.pdf {
            reader.control(control);
            self.cancel_pdf_edit();
        } else if let Some(view) = &mut self.state.image_view {
            match control {
                Out | In => view.step(control == In, None),
                Fit | Percent => view.reset(),
                Actual => view.zoom_to(1., None),
                _ => return,
            }
        }
        self.input(InputKind::Drag);
        invalidate(self.hwnd);
    }

    pub(super) fn drag_zoom(&mut self, x: f32) {
        let Some(zoom) = self.dock().and_then(|d| d.zoom_at(x)) else {
            return;
        };
        self.set_reader_zoom(zoom);
        self.input(InputKind::Drag);
    }

    pub(super) fn set_reader_zoom(&mut self, zoom: f32) {
        if let Some(reader) = &mut self.state.pdf {
            reader.zoom(pdf::Zoom::Percent(zoom * 100.), None);
            self.cancel_pdf_edit();
        } else if let Some(view) = &mut self.state.image_view {
            view.zoom_to(zoom, None);
        }
        invalidate(self.hwnd);
    }
}
