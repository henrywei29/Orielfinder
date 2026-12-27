//! Draws the window into memory and looks at the pixels.
//!
//! With `ORIEL_SEARCH_WINDOW_IMAGES=<folder>` the pictures are also saved there.

use super::{
    layout::{BoxDip, Layout, Placement, Sizes},
    list::List,
    native,
    paint::{Cache, Scene},
    rows::{Row, Setting, Target},
};
use crate::{
    geometry::Rect,
    theme::{self, Palette, SysColors},
    window::platform::strings,
};
use oriel_core::view_mode::Metrics;
use oriel_render::{Frame, Gfx, TextEngine, TextStyle};
use oriel_search::SearchQuery;
use oriel_shell::{
    system_items::{ControlPanelItem, Program, WindowsSetting},
    ItemId,
};
use std::{path::PathBuf, sync::Arc};
use windows::Win32::Foundation::HWND;

const FILE: u32 = 0x20;
const FOLDER: u32 = 0x10;
const SCREEN: Rect = Rect::new(0, 0, 2560, 1440);

/// What the window shows in one picture.
#[derive(Clone, Default)]
struct Shown {
    query: &'static str,
    rows: Vec<Row>,
    selected: usize,
    hover: Option<usize>,
    scroll: f32,
    message: Option<&'static str>,
}

struct Picture {
    size: [u32; 2],
    scale: f32,
    layout: Layout,
    /// Blue, green, red and alpha of each pixel, first row on top.
    pixels: Vec<u8>,
}

impl Picture {
    fn new(shown: &Shown, palette: Palette, dpi: u32) -> Self {
        let hwnd = native::create().unwrap();
        let picture = Self::with_window(hwnd, shown, palette, dpi);
        native::destroy(hwnd);
        picture
    }

    fn with_window(hwnd: HWND, shown: &Shown, palette: Palette, dpi: u32) -> Self {
        theme::apply(palette, 1);
        let metrics = Metrics::default();
        let sizes = Sizes::new(metrics);
        let bounds = Placement::on_screen(SCREEN, dpi, sizes).bounds;
        let size = [bounds.right - bounds.left, bounds.bottom - bounds.top].map(|v| v as u32);
        let scale = dpi as f32 / 96.0;
        let layout = Layout::new(size.map(|pixels| pixels as f32 / scale), sizes);
        let mut list = List::default();
        list.show(&shown.rows, &layout);

        let engine = TextEngine::new().unwrap();
        let scene = Scene {
            layout: &layout,
            rows: &shown.rows,
            selected: shown.selected,
            hover: shown.hover,
            scroll: shown.scroll,
            scrollbar: list.scrollbar(&layout),
            message: shown.message,
            metrics,
            strings: strings(),
            show_extensions: true,
            outline: true,
            draw_icon: &draw_placeholder_icon,
        };
        // SAFETY: the window belongs to this thread and is destroyed later.
        let graphics = unsafe { Gfx::new_quick_look(hwnd, dpi) }.unwrap();
        let pixels = graphics
            .draw_in_memory(size, |frame| {
                scene.paint(frame, &engine, &mut Cache::default());
                draw_query(frame, &engine, layout.input, shown.query, palette);
            })
            .unwrap();
        graphics.shutdown_quick_look(None);
        Self {
            size,
            scale,
            layout,
            pixels,
        }
    }

    fn save(self, name: &str) -> Self {
        if let Some(folder) = std::env::var_os("ORIEL_SEARCH_WINDOW_IMAGES") {
            let file = PathBuf::from(folder).join(format!("{name}.bmp"));
            std::fs::write(file, self.as_bitmap_file()).unwrap();
        }
        self
    }

    /// A Windows bitmap with 32 bits for each pixel, first row on top.
    fn as_bitmap_file(&self) -> Vec<u8> {
        const HEADERS: u32 = 14 + 40;
        let [width, height] = self.size;
        let mut file = b"BM".to_vec();
        for number in [HEADERS + self.pixels.len() as u32, 0, HEADERS, 40, width] {
            file.extend(number.to_le_bytes());
        }
        file.extend((-(height as i32)).to_le_bytes());
        file.extend(1u16.to_le_bytes());
        file.extend(32u16.to_le_bytes());
        file.extend([0u8; 24]);
        file.extend(&self.pixels);
        file
    }

    fn color(&self, x: u32, y: u32) -> [u8; 3] {
        let start = (y * self.size[0] + x) as usize * 4;
        self.pixels[start..start + 3].try_into().unwrap()
    }

    fn color_at(&self, x: f32, y: f32) -> [u8; 3] {
        self.color((x * self.scale) as u32, (y * self.scale) as u32)
    }

    fn colors_in(&self, area: BoxDip) -> Vec<[u8; 3]> {
        let [left, top, right, bottom] = area.map(|dip| (dip * self.scale) as u32);
        (top..bottom)
            .flat_map(|y| (left..right).map(move |x| (x, y)))
            .map(|(x, y)| self.color(x, y))
            .collect()
    }

    /// How much the letters in that area differ from gray: 0 for black, white and gray,
    /// 1 for a pure color. The average is what counts, because the edges of all letters
    /// have thin colored lines, which make them look smoother.
    fn tint_of_letters(&self, area: BoxDip, background: [u8; 3]) -> f32 {
        let mut distance = [0i64; 3];
        for color in self.colors_in(area) {
            for channel in 0..3 {
                distance[channel] += i64::from(color[channel]) - i64::from(background[channel]);
            }
        }
        let distance = distance.map(|sum| sum.abs() as f32);
        let strongest = distance.into_iter().fold(1.0, f32::max);
        let weakest = distance.into_iter().fold(strongest, f32::min);
        (strongest - weakest) / strongest
    }

    fn background_of(&self, index: usize) -> [u8; 3] {
        let [left, top, _, bottom] = self.layout.row(index, 0.0).highlight;
        self.color_at(left + 3.0, (top + bottom) / 2.0)
    }

    /// The widest part of the row's text without any letter, in device-independent units.
    fn widest_gap(&self, index: usize) -> f32 {
        let [left, top, right, bottom] = self.layout.row(index, 0.0).text;
        let background = self.background_of(index);
        let is_blank = |x: u32| {
            let column = [
                x as f32 / self.scale,
                top + 4.0,
                (x + 1) as f32 / self.scale,
                bottom - 4.0,
            ];
            self.colors_in(column)
                .iter()
                .all(|&color| color == background)
        };
        let columns = (left * self.scale) as u32 + 1..(right * self.scale) as u32 - 1;
        let (mut widest, mut current) = (0, 0);
        for x in columns {
            current = if is_blank(x) { current + 1 } else { 0 };
            widest = widest.max(current);
        }
        widest as f32 / self.scale
    }
}

const PLACEHOLDER: u32 = 0x808080;

fn draw_placeholder_icon(frame: &Frame<'_>, _: usize, place: BoxDip, _: u32) {
    let [left, top, right, bottom] = place;
    let inner = [left + 2.0, top + 2.0, right - 2.0, bottom - 2.0];
    frame.rounded_fill(inner, 2.0, theme::PaintColor::opaque(PLACEHOLDER));
}

/// The text box is a native window and not in the picture. Its text shows where it is.
fn draw_query(
    frame: &Frame<'_>,
    engine: &TextEngine,
    [left, top, right, bottom]: BoxDip,
    query: &str,
    palette: Palette,
) {
    let units: Vec<u16> = query.encode_utf16().collect();
    let place = [left + super::layout::ICON_GAP, top, right, bottom];
    let layout = engine
        .layout_sized(
            &units,
            place[2] - place[0],
            bottom - top,
            TextStyle::Name,
            false,
            Some(Metrics::default().chrome_font(14.0)),
        )
        .unwrap();
    frame.text_layout(&layout, place, palette.text_primary, 1.0);
}

fn row(folder: &str, name: &str, attributes: u32, matched: &[(usize, usize)]) -> Row {
    let mut row = Row::at(&format!(r"{folder}\{name}"), attributes);
    row.matched_utf16 = matched.iter().map(|&(start, end)| start..end).collect();
    if let Target::File(file) = &mut row.target {
        file.folder_display = folder.into();
    }
    row
}

fn results() -> Shown {
    let long_name = format!("report {}.pdf", "with a very long name ".repeat(8));
    let long_folder = format!(r"D:\Work{}", r"\another folder".repeat(12));
    Shown {
        query: "report",
        rows: vec![
            row(r"D:\Work", "report 2026.docx", FILE, &[(0, 6)]),
            row(r"D:\Work", "Reports", FOLDER, &[(0, 6)]),
            row(
                r"D:\Work\客户资料",
                "年度 report 最终版.xlsx",
                FILE,
                &[(3, 9)],
            ),
            row(r"D:\Work", "notes.txt", FILE, &[]),
            row(&long_folder, &long_name, FILE, &[(0, 6)]),
            row(&long_folder, "report.txt", FILE, &[(0, 6)]),
            row(r"D:\", "archive_report.zip", FILE, &[(8, 14)]),
            row(
                r"D:\Photos",
                "r e p o r t.png",
                FILE,
                &[(0, 1), (2, 3), (4, 5)],
            ),
            row(r"D:\Work", "Quarterly report.pptx", FILE, &[(10, 16)]),
            row(r"D:\Work", "report (1).docx", FILE, &[(0, 6)]),
        ],
        hover: Some(2),
        ..Shown::default()
    }
}

fn windows_setting(name: &str, glyph: Option<char>) -> Setting {
    Setting::Windows(WindowsSetting {
        name: name.into(),
        keywords: Vec::new(),
        link: "ms-settings:display".into(),
        glyph,
        is_page: true,
    })
}

/// A program, three settings, a file and a website.
fn system_items() -> Shown {
    let text = "disp";
    let query = SearchQuery::parse(text, crate::window::search::worker::now());
    let program = Program {
        name: "DisplayFusion".into(),
        app_id: "DisplayFusion".into(),
        file: None,
        item: ItemId::desktop_for_test(),
    };
    let task = Setting::ControlPanel(ControlPanelItem {
        name: "Make text display larger or smaller".into(),
        address: "::{control panel}".into(),
        item: ItemId::desktop_for_test(),
    });
    let setting = |setting| Row::setting(Arc::new(setting), &query);
    Shown {
        query: text,
        rows: vec![
            Row::program(Arc::new(program), &query),
            setting(windows_setting("Display", Some('\u{E7F4}'))),
            setting(windows_setting("Display resolution", None)),
            setting(task),
            row(r"D:\Work", "display.docx", FILE, &[(0, 4)]),
            Row::website(
                "Search Google for “disp”".into(),
                "https://a.com/disp".into(),
            ),
        ],
        ..Shown::default()
    }
}

fn recent() -> Shown {
    Shown {
        rows: vec![
            row(r"D:\Work", "plan.docx", FILE, &[]),
            row(r"D:\", "Photos", FOLDER, &[]),
            row(r"C:\Users\Public", "Music", FOLDER, &[]),
        ],
        ..Shown::default()
    }
}

fn message(query: &'static str, message: &'static str) -> Shown {
    Shown {
        query,
        message: Some(message),
        ..Shown::default()
    }
}

fn high_contrast() -> Palette {
    Palette::high_contrast(SysColors {
        window: 0x000000,
        window_text: 0xFFFFFF,
        highlight: 0xFFFFFF,
        highlight_text: 0x000000,
        button_face: 0x303030,
        button_text: 0xFFFFFF,
        gray_text: 0xC0C0C0,
        hot_light: 0xFFFF00,
    })
}

fn palettes() -> [(&'static str, Palette); 3] {
    [
        ("light", Palette::light(None)),
        ("dark", Palette::dark(None)),
        ("high-contrast", high_contrast()),
    ]
}

/// The part of the row where its name starts.
fn start_of_name(picture: &Picture, index: usize) -> BoxDip {
    let [left, top, _, bottom] = picture.layout.row(index, 0.0).text;
    [left, top + 4.0, left + 40.0, bottom - 4.0]
}

#[test]
fn the_selected_row_has_a_background_of_its_own() {
    for (name, palette) in palettes() {
        let picture = Picture::new(&results(), palette, 96).save(&format!("results-{name}"));
        let (selected, hovered) = (picture.background_of(0), picture.background_of(2));
        let others = [1, 3, 4, 5].map(|index| picture.background_of(index));
        assert!(others.iter().all(|&other| other == others[0]), "{name}");
        assert_ne!(selected, others[0], "{name}");
        assert_ne!(hovered, others[0], "{name}");
        assert_ne!(selected, hovered, "{name}");
    }
}

#[test]
fn matched_letters_have_the_accent_color() {
    for (name, palette) in [palettes()[0], palettes()[1]] {
        let picture = Picture::new(&results(), palette, 96);
        let tint = |index| {
            let background = picture.background_of(index);
            picture.tint_of_letters(start_of_name(&picture, index), background)
        };
        for matched in [0, 1, 5] {
            assert!(tint(matched) > 0.3, "{name}: {matched} {}", tint(matched));
        }
        // Nothing in "notes.txt" has matched.
        assert!(tint(3) < 0.1, "{name}: {}", tint(3));
    }
}

#[test]
fn high_contrast_uses_no_colors_of_its_own() {
    let picture = Picture::new(&results(), high_contrast(), 96);
    for index in 0..9 {
        let letters = picture.layout.row(index, 0.0).text;
        let tint = picture.tint_of_letters(letters, picture.background_of(index));
        assert!(tint < 0.05, "row {index}: {tint}");
    }
}

#[test]
fn settings_of_windows_and_websites_have_a_sign_and_the_others_an_icon() {
    for (name, palette) in palettes() {
        let picture =
            Picture::new(&system_items(), palette, 96).save(&format!("system-items-{name}"));
        let has_icon = |index: usize| {
            let icon = picture.colors_in(picture.layout.row(index, 0.0).icon);
            icon.contains(&PLACEHOLDER.to_be_bytes()[1..].try_into().unwrap())
        };
        assert_eq!(
            [0, 1, 2, 3, 4, 5].map(has_icon),
            [true, false, false, true, true, false]
        );
        let [display, gear, globe] =
            [1, 2, 5].map(|index| picture.colors_in(picture.layout.row(index, 0.0).icon));
        let background = picture.background_of(1);
        for sign in [&display, &gear, &globe] {
            assert!(sign.iter().any(|&color| color != background), "{name}");
        }
        assert_ne!(display, gear, "{name}");
        assert_ne!(gear, globe, "{name}");
    }
}

#[test]
fn a_long_folder_never_touches_the_name() {
    for dpi in [96, 144, 192] {
        let picture =
            Picture::new(&results(), Palette::light(None), dpi).save(&format!("results-{dpi}"));
        for index in [4, 5] {
            let gap = picture.widest_gap(index);
            assert!(gap >= 13.0, "row {index} at {dpi} dpi: {gap}");
        }
    }
}

#[test]
fn rows_stay_inside_the_list_while_it_scrolls() {
    let palette = Palette::light(None);
    let scrolled = Shown {
        scroll: 18.0,
        ..results()
    };
    let picture = Picture::new(&scrolled, palette, 96).save("results-scrolled");
    let top = Picture::new(&results(), palette, 96);
    let [_, _, right, separator_bottom] = picture.layout.separator;
    let header = [1.0, 1.0, right - 1.0, separator_bottom];
    assert_eq!(picture.colors_in(header), top.colors_in(header));

    let below_the_list = [
        1.0,
        picture.layout.list[3],
        right - 1.0,
        picture.layout.window[3] - 1.0,
    ];
    let background = picture.background_of(1);
    let below = picture.colors_in(below_the_list);
    assert!(below.iter().all(|&color| color == background));
}

#[test]
fn a_message_takes_the_place_of_the_rows() {
    let shown = Shown {
        rows: results().rows,
        ..message("zzzz", "No results")
    };
    let picture = Picture::new(&shown, Palette::light(None), 96);
    let without_rows = Picture::new(&message("zzzz", "No results"), Palette::light(None), 96);
    assert_eq!(picture.pixels.len(), without_rows.pixels.len());
    assert_eq!(
        picture.colors_in(picture.layout.row(3, 0.0).highlight),
        without_rows.colors_in(picture.layout.row(3, 0.0).highlight)
    );
}

#[test]
fn a_long_message_stays_inside_the_window() {
    let long = "“Quarterly report 2026 with a long name.xlsx” could not be opened: \
                there is no program that is associated with this kind of file. \
                Install one or choose another program in the settings of Windows.";
    let picture =
        Picture::new(&message("report", long), Palette::light(None), 96).save("message-long");
    let [_, top, right, bottom] = picture.layout.list;
    let margin = picture.layout.glass[0] - 2.0;
    let background = picture.color_at(right / 2.0, bottom - 4.0);
    let right_margin = [right - margin, top, right - 1.0, bottom];
    let is_blank = |area| {
        picture
            .colors_in(area)
            .iter()
            .all(|&color| color == background)
    };
    assert!(is_blank(right_margin));
    // The second line has text too.
    let second_line = [margin, top + 36.0, right - margin, top + 52.0];
    assert!(!is_blank(second_line));
}

#[test]
fn other_states_can_be_drawn_in_every_theme() {
    for (name, palette) in palettes() {
        for (state, shown) in [
            ("recent", recent()),
            ("nothing", message("zzzz", "没有结果")),
            ("building", message("report", "正在建立索引（12,345 项）")),
        ] {
            let picture = Picture::new(&shown, palette, 96).save(&format!("{state}-{name}"));
            let list = picture.colors_in(picture.layout.list);
            assert!(list.iter().any(|color| *color != list[0]), "{state} {name}");
        }
    }
}
