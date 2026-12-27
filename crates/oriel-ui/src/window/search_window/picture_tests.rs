//! Draws the window into memory and looks at the pixels.
//!
//! With `ORIEL_SEARCH_WINDOW_IMAGES=<folder>` the pictures are also saved there.

use super::{
    footer::Footer,
    layout::{BoxDip, Layout, Placement, Sizes},
    list::List,
    native,
    paint::{Cache, Scene},
    paint_footer,
    rows::{FileTarget, Row, Setting, Target},
    search_box::FONT_SIZE,
    shortcut::Shortcut,
    tests::{file, folder, rows_found_by_the_engine},
};
use crate::{
    geometry::Rect,
    theme::{self, Palette, SysColors},
    window::platform::strings,
};
use oriel_core::{command_line::ReadyCommand, custom_command::CustomCommand, view_mode::Metrics};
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
    /// Which row is a file that was cut.
    cut: Option<usize>,
    selected: usize,
    hover: Option<usize>,
    pointer: Option<[f32; 2]>,
    scroll: f32,
    message: Option<&'static str>,
    /// From 0 to 5, as in the settings.
    text_size: f32,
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
        let metrics = Metrics::new(2.0, shown.text_size);
        let sizes = Sizes::new(metrics);
        let bounds = Placement::on_screen(SCREEN, dpi, sizes, None).bounds;
        let size = [bounds.right - bounds.left, bounds.bottom - bounds.top].map(|v| v as u32);
        let scale = dpi as f32 / 96.0;
        let layout = Layout::new(size.map(|pixels| pixels as f32 / scale), sizes);
        let mut list = List::default();
        list.show(&shown.rows, &layout);

        let engine = TextEngine::new().unwrap();
        let scene = Scene {
            layout: &layout,
            footer: Footer::new(
                shown.query,
                false,
                shown.message.is_none() && !shown.rows.is_empty(),
                Shortcut::DoubleCtrl,
            ),
            rows: &shown.rows,
            cut: shown
                .cut
                .and_then(|index| shown.rows[index].file())
                .map(|file| file.path.as_path()),
            selected: shown.selected,
            hover: shown.hover,
            pointer: shown.pointer,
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
    /// 1 for a pure color.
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
        self.color_at(left + 4.0, (top + bottom) / 2.0)
    }

    fn is_blank(&self, area: BoxDip, background: [u8; 3]) -> bool {
        self.colors_in(area)
            .iter()
            .all(|&color| color == background)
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
    let place = [left, top, right, bottom];
    let layout = engine
        .layout_sized(
            &units,
            place[2] - place[0],
            bottom - top,
            TextStyle::Name,
            false,
            Some(Metrics::default().chrome_font(FONT_SIZE)),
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
            row(r"D:\Work", "report (2).docx", FILE, &[(0, 6)]),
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

fn own_command(line: &str, file: Option<&str>) -> Row {
    let command = CustomCommand::from_fields("disp", line).unwrap();
    let ready = ReadyCommand {
        line: command.line().clone(),
        texts: Vec::new(),
        folder: PathBuf::new(),
    };
    Row::command(ready, file.map(|file| FileTarget::at(file.into(), false)))
}

/// A program, three settings, a file, a drive, a website and two commands of the user. The
/// program of the last one was not found.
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
            Row::at(r"D:\", FOLDER),
            Row::website(
                "Search Google for “disp”".into(),
                "https://a.com/disp".into(),
            ),
            own_command("displayswitch.exe /extend", Some(r"C:\displayswitch.exe")),
            own_command("display-tool.exe", None),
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

/// The part of a row with two lines where its name starts.
fn start_of_name(picture: &Picture, index: usize) -> BoxDip {
    let row = picture.layout.row(index, 0.0);
    let ([left, top, _, bottom], _) = picture.layout.two_lines(row.text);
    [left, top + 2.0, left + 40.0, bottom - 2.0]
}

#[test]
fn the_selected_and_hovered_rows_fill_the_full_width_without_rounded_corners() {
    for dpi in [96, 144] {
        for (name, palette) in palettes() {
            let picture =
                Picture::new(&results(), palette, dpi).save(&format!("results-{name}-{dpi}"));
            let (selected, hovered) = (picture.background_of(0), picture.background_of(2));
            let others = [1, 3, 4, 5].map(|index| picture.background_of(index));
            assert!(
                others.iter().all(|&other| other == others[0]),
                "{name} {dpi}"
            );
            assert_ne!(selected, others[0], "{name} {dpi}");
            assert_ne!(hovered, others[0], "{name} {dpi}");
            assert_ne!(selected, hovered, "{name} {dpi}");

            // Square corners all the way to the window outline on both sides.
            let [left, top, right, bottom] = picture.layout.row(0, 0.0).highlight;
            assert_eq!(
                picture.color_at(left + 2.0, top + 1.0),
                selected,
                "{name} {dpi}"
            );
            assert_eq!(
                picture.color_at(left + 2.0, bottom - 2.0),
                selected,
                "{name} {dpi}"
            );
            assert_eq!(
                picture.color_at(right - 8.0, top + 1.0),
                selected,
                "{name} {dpi}"
            );
        }
    }
}

#[test]
fn the_selected_first_row_does_not_touch_the_line_above_it() {
    for dpi in [96, 144] {
        for (name, palette) in palettes() {
            let picture = Picture::new(&results(), palette, dpi);
            let [_, _, right, line_bottom] = picture.layout.separator;
            // An edge between two pixels colors both of them a little.
            let gap = [1.0, line_bottom + 1.0, right, line_bottom + 7.0];
            let plain = picture.background_of(3);
            assert!(picture.is_blank(gap, plain), "{name} {dpi}");
        }
    }
}

#[test]
fn two_lines_stay_apart_and_inside_their_row_with_every_text_size() {
    for dpi in [96, 144] {
        for text_size in [0.0, 5.0] {
            let shown = Shown {
                text_size,
                ..results()
            };
            let picture = Picture::new(&shown, Palette::light(None), dpi)
                .save(&format!("text-size-{text_size}-{dpi}"));
            for index in [1, 3, 4] {
                let [left, top, right, bottom] = picture.layout.row(index, 0.0).text;
                let (_, place) = picture.layout.two_lines([left, top, right, bottom]);
                let background = picture.background_of(index);
                for (part, blank_top, blank_bottom) in [
                    ("above", top + 1.0, top + 3.0),
                    ("between", place[1] - 1.0, place[1] + 1.0),
                    ("below", bottom - 3.0, bottom - 1.0),
                ] {
                    let area = [left, blank_top, right, blank_bottom];
                    let is_blank = picture.is_blank(area, background);
                    assert!(is_blank, "{part} {index} {text_size} {dpi}");
                }
            }
        }
    }
}

/// The strongest color of the letters in that area, compared with the background.
fn contrast_of_letters(picture: &Picture, area: BoxDip, background: [u8; 3]) -> f64 {
    let color = |[blue, green, red]: [u8; 3]| {
        theme::PaintColor::opaque(u32::from_be_bytes([0, red, green, blue]))
    };
    let letters = picture.colors_in(area).into_iter().map(color);
    letters
        .map(|letter| theme::contrast_ratio(letter, color(background)))
        .fold(1.0, f64::max)
}

#[test]
fn the_numbers_are_paler_than_the_second_line() {
    for (name, palette) in [palettes()[0], palettes()[1]] {
        let picture = Picture::new(&results(), palette, 192);
        for index in [0, 3] {
            let boxes = picture.layout.row(index, 0.0);
            let background = picture.background_of(index);
            let (_, place) = picture.layout.two_lines(boxes.text);
            // The numbers end where the magnifying glass and the bottom bar end, too.
            let [_, top, right, bottom] = boxes.shortcut;
            assert!(!picture.is_blank([right - 6.0, top, right, bottom], background));

            let contrast = |area| contrast_of_letters(&picture, area, background);
            let (number, place) = (contrast(boxes.shortcut), contrast(place));
            assert!(
                number > 2.5 && number < 0.8 * place,
                "{name}: {number} {place}"
            );
        }
    }
}

#[test]
fn a_cut_file_fades_on_an_unchanged_background() {
    for (name, palette) in palettes() {
        let usual = Picture::new(&results(), palette, 96);
        // The selected row, a row with the mouse on it, and any other.
        for index in [0, 2, 3] {
            let shown = Shown {
                cut: Some(index),
                ..results()
            };
            let faded = Picture::new(&shown, palette, 96).save(&format!("cut-{index}-{name}"));
            let background = usual.background_of(index);
            // Two colors are mixed one after the other, and each time it is rounded.
            let is_same = faded
                .background_of(index)
                .iter()
                .zip(background)
                .all(|(&after, before)| after.abs_diff(before) <= 1);
            assert!(is_same, "{name} {index}");

            let boxes = usual.layout.row(index, 0.0);
            for area in [boxes.icon, boxes.text, boxes.shortcut] {
                let contrast = |picture| contrast_of_letters(picture, area, background);
                let (usual, faded) = (contrast(&usual), contrast(&faded));
                assert!(
                    faded > 1.1 && faded < 0.8 * usual,
                    "{name} {index}: {faded} {usual}"
                );
            }
            let next = usual.layout.row(index + 1, 0.0).highlight;
            assert_eq!(faded.colors_in(next), usual.colors_in(next), "{name}");
        }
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
        let boxes = picture.layout.row(index, 0.0);
        let bg = picture.background_of(index);
        for area in [boxes.text, boxes.shortcut] {
            let tint = picture.tint_of_letters(area, bg);
            assert!(tint < 0.05, "row {index}: {tint}");
        }
    }
}

#[test]
fn icons_glyphs_and_single_or_double_lines_match_each_kind_of_row() {
    for (name, palette) in palettes() {
        let picture =
            Picture::new(&system_items(), palette, 96).save(&format!("system-items-{name}"));
        let has_icon = |index: usize| {
            let icon = picture.colors_in(picture.layout.row(index, 0.0).icon);
            icon.contains(&PLACEHOLDER.to_be_bytes()[1..].try_into().unwrap())
        };
        // Program(0), WinSetting(1,2), ControlPanel(3), File(4), Drive(5), Website(6),
        // Command(7,8)
        assert_eq!(
            [0, 1, 2, 3, 4, 5, 6, 7, 8].map(has_icon),
            [true, false, false, true, true, true, false, true, false]
        );
        let [display, gear, globe, terminal] =
            [1, 2, 6, 8].map(|index| picture.colors_in(picture.layout.row(index, 0.0).icon));
        let background = picture.background_of(1);
        for sign in [&display, &gear, &globe, &terminal] {
            assert!(sign.iter().any(|&color| color != background), "{name}");
        }
        assert_ne!(display, gear, "{name}");
        assert_ne!(gear, globe, "{name}");
        assert_ne!(globe, terminal, "{name}");

        // Programs (0), drives (5), websites (6) and commands (7, 8) have one line in the
        // middle of the row, while settings (1, 3) and files (4) draw a second line below
        // the name.
        for one_line in [0, 5, 6, 7, 8] {
            let bg = picture.background_of(one_line);
            let [left, top, right, bottom] = picture.layout.row(one_line, 0.0).text;
            for strip in [
                [left, top + 1.0, right, top + 15.0],
                [left, bottom - 15.0, right, bottom - 1.0],
            ] {
                assert!(picture.is_blank(strip, bg), "{name} row {one_line}");
            }
        }
        for two_line in [1, 3, 4] {
            let bg = picture.background_of(two_line);
            let (upper, lower) = picture
                .layout
                .two_lines(picture.layout.row(two_line, 0.0).text);
            assert!(!picture.is_blank(upper, bg), "{name} upper {two_line}");
            assert!(!picture.is_blank(lower, bg), "{name} lower {two_line}");
        }
    }
}

#[test]
fn long_names_and_long_paths_never_reach_the_ctrl_numbers() {
    for dpi in [96, 144, 192] {
        for (theme_name, palette) in palettes() {
            let picture = Picture::new(&results(), palette, dpi)
                .save(&format!("results-long-{theme_name}-{dpi}"));
            for index in [4, 5] {
                let boxes = picture.layout.row(index, 0.0);
                let bg = picture.background_of(index);
                let gap = [
                    boxes.text[2] + 1.0,
                    boxes.text[1] + 2.0,
                    boxes.shortcut[0] - 1.0,
                    boxes.text[3] - 2.0,
                ];
                assert!(
                    picture.is_blank(gap, bg),
                    "{theme_name} row {index} at {dpi} dpi"
                );
                // And the shortcut itself IS drawn on rows 4 and 5.
                assert!(
                    !picture.is_blank(boxes.shortcut, bg),
                    "{theme_name} shortcut {index} at {dpi} dpi"
                );
            }
        }
    }
}

#[test]
fn halfway_scrolling_renumbers_only_complete_rows_and_clips_inside_the_list() {
    for dpi in [96, 144] {
        let palette = Palette::light(None);
        // Half of a row: the first one is cut off at the top and the last one at the bottom.
        let scrolled = Shown {
            scroll: 26.0,
            ..results()
        };
        let picture = Picture::new(&scrolled, palette, dpi).save(&format!("scrolled-{dpi}"));
        let top = Picture::new(&results(), palette, dpi);

        // The rows do not reach the input area, the gap below it or the bottom bar.
        let [_, list_top, right, _] = picture.layout.list;
        let above_the_list = [1.0, 1.0, right - 1.0, list_top];
        assert_eq!(
            picture.colors_in(above_the_list),
            top.colors_in(above_the_list)
        );

        let footer_area = [
            1.0,
            picture.layout.footer_separator[1],
            picture.layout.window[2] - 1.0,
            picture.layout.window[3] - 1.0,
        ];
        assert_eq!(picture.colors_in(footer_area), top.colors_in(footer_area));

        let list_bg = picture.background_of(3);
        let [_, list_top, _, list_bottom] = picture.layout.list;

        // Cut-off top half of row 0 has no Ctrl+number in its visible bottom strip.
        let row0_shortcut = picture.layout.row(0, 26.0).shortcut;
        let visible_row0_shortcut = [
            row0_shortcut[0],
            list_top + 1.0,
            row0_shortcut[2],
            row0_shortcut[3] - 1.0,
        ];
        assert!(picture.is_blank(visible_row0_shortcut, picture.color_at(4.0, list_top + 4.0)));

        // Rows 1..=8 are complete and have Ctrl+1..=Ctrl+8.
        for complete_index in 1..=8 {
            let shortcut = picture.layout.row(complete_index, 26.0).shortcut;
            let row_bg = picture.color_at(4.0, (shortcut[1] + shortcut[3]) / 2.0);
            assert!(
                !picture.is_blank(shortcut, row_bg),
                "missing shortcut on row {complete_index} at {dpi} dpi"
            );
        }

        // Cut-off bottom row 9 has no Ctrl+number in its visible top strip.
        let row9_shortcut = picture.layout.row(9, 26.0).shortcut;
        let visible_row9_shortcut = [
            row9_shortcut[0],
            row9_shortcut[1] + 1.0,
            row9_shortcut[2],
            list_bottom - 1.0,
        ];
        assert!(picture.is_blank(visible_row9_shortcut, list_bg));
    }
}

#[test]
fn footer_is_darker_than_list_and_offers_all_results_even_without_matches() {
    let luminance = |[b, g, r]: [u8; 3]| u32::from(r) * 2 + u32::from(g) * 5 + u32::from(b);
    for (name, palette) in [palettes()[0], palettes()[1]] {
        assert_ne!(paint_footer::background(palette), palette.content, "{name}");
        let with_rows = Picture::new(&results(), palette, 96);
        let empty = Picture::new(&message("zzzz", "No results"), palette, 96);
        let blank = Picture::new(&message("", "No results"), palette, 96);

        let list_bg = empty.color_at(340.0, empty.layout.list[3] - 10.0);
        let [_, footer_top, footer_right, footer_bottom] = with_rows.layout.footer;
        let footer_bg = with_rows.color_at(340.0, (footer_top + footer_bottom) / 2.0);
        assert!(
            luminance(footer_bg) < luminance(list_bg),
            "{name}: footer {footer_bg:?} vs list {list_bg:?}"
        );

        let left_icon_area = [14.0, footer_top + 4.0, 48.0, footer_bottom - 4.0];
        let right_actions_area = [
            footer_right - 120.0,
            footer_top + 4.0,
            footer_right - 10.0,
            footer_bottom - 4.0,
        ];
        // Settings icon on the left is always drawn.
        assert!(!with_rows.is_blank(left_icon_area, footer_bg), "{name}");
        assert!(!empty.is_blank(left_icon_area, footer_bg), "{name}");
        // The last item is All results when there is text but no row to act on.
        assert!(!with_rows.is_blank(right_actions_area, footer_bg), "{name}");
        assert!(!empty.is_blank(right_actions_area, footer_bg), "{name}");
        assert!(blank.is_blank(right_actions_area, footer_bg), "{name}");
    }
}

#[test]
fn only_the_item_of_the_bottom_bar_below_the_mouse_looks_different() {
    for (name, palette) in palettes() {
        let still = Picture::new(&results(), palette, 96);
        let [_, top, right, bottom] = still.layout.footer;
        let settings = [2.0, top + 1.0, 60.0, bottom - 1.0];
        let menu = [right - 120.0, top + 1.0, right - 2.0, bottom - 1.0];
        let middle = (top + bottom) / 2.0;
        for (item, x, hovered, other) in [
            ("settings", 26.0, settings, menu),
            ("menu", right - 30.0, menu, settings),
        ] {
            let shown = Shown {
                pointer: Some([x, middle]),
                ..results()
            };
            let picture = Picture::new(&shown, palette, 96).save(&format!("hovered-{item}-{name}"));
            let looks_different = |area: BoxDip| picture.colors_in(area) != still.colors_in(area);
            assert!(looks_different(hovered), "{item} {name}");
            assert!(!looks_different(other), "{item} {name}");
        }
    }
}

/// The same searches as in the picture of Listary that the design follows. The engine puts
/// the rows in order.
#[test]
fn searches_for_a_program_can_be_compared_with_listary() {
    let wechat = rows_found_by_the_engine(
        "微信",
        &[
            "卸载企业微信",
            "企业微信",
            "卸载微信输入法",
            "微信输入法",
            "卸载微信",
            "微信",
        ],
        &[
            (r"C:\Program Files\Tencent", &[folder("微信")]),
            (r"D:\资料", &[folder("微信文件")]),
            (r"C:\Users\Public\Desktop", &[file("微信.lnk")]),
        ],
    );
    let listary = rows_found_by_the_engine(
        "listary",
        &["Uninstall Listary", "Listary"],
        &[
            (r"D:\Downloads", &[file("Listary-Setup.exe")]),
            (
                r"D:\Work",
                &[
                    folder("Listary"),
                    file("listary notes.txt"),
                    file("compare listary.xlsx"),
                ],
            ),
        ],
    );
    for (search, query, rows, first_rows) in [
        ("wechat", "微信", wechat, ["微信", "微信输入法", "企业微信"]),
        (
            "listary",
            "listary",
            listary,
            ["Listary", "Uninstall Listary", "Listary"],
        ),
    ] {
        let names: Vec<_> = rows.iter().take(3).map(|row| row.name.as_str()).collect();
        assert_eq!(names, first_rows);
        assert!(rows[0].as_program().is_some());
        let shown = Shown {
            query,
            rows,
            ..Shown::default()
        };
        for (name, palette) in [palettes()[0], palettes()[1]] {
            Picture::new(&shown, palette, 144).save(&format!("{search}-{name}"));
        }
    }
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
    let margin = picture.layout.input[0] - 2.0;
    let background = picture.color_at(right / 2.0, bottom - 4.0);
    let right_margin = [right - margin, top, right - 1.0, bottom];
    assert!(picture.is_blank(right_margin, background));
    // The second line has text too.
    let second_line = [margin, top + 36.0, right - margin, top + 52.0];
    assert!(!picture.is_blank(second_line, background));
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

            // Top-right magnifying glass is always drawn in the input bar.
            let header_bg = picture.color_at(340.0, 10.0);
            assert!(
                !picture.is_blank(picture.layout.glass, header_bg),
                "{state} {name}"
            );
        }
    }
}
