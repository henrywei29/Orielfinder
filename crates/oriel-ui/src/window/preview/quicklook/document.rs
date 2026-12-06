//! Native rich blocks and tabular content. Shapes are device-independent.
use super::{super::*, Palette};
use oriel_preview::{
    csv,
    highlight::Kind,
    markdown::{Alignment, Block, Inline},
    panel::{overflow, Axis, Scroll},
};
use oriel_render::{TextLayout, TextStyle};
use std::{collections::HashMap, ops::Range};

const INSET: f32 = 8.0;
const CELL_HEIGHT: f32 = 38.0;

#[derive(Default)]
pub(in crate::window::preview::quicklook) struct Document {
    width: f32,
    extents: [f32; 2],
    pub scroll: [f32; 2],
    blocks: Vec<PaintBlock>,
    csv: Option<CsvView>,
}

#[derive(Default)]
struct CsvView {
    columns: usize,
    column_width: f32,
    rows: usize,
    cells: HashMap<(usize, usize), Option<TextLayout>>,
    visible_columns: Range<usize>,
    visible_rows: Range<usize>,
    footer: Option<TextLayout>,
}

struct PaintBlock {
    rect: [f32; 4],
    kind: BlockPaint,
}

enum BlockPaint {
    Line,
    Quote,
    Code,
    TableCell {
        header: bool,
        zebra: bool,
    },
    Text {
        layout: TextLayout,
        colors: Vec<(Range<usize>, usize)>,
        subdued: bool,
    },
}

impl Document {
    pub(in crate::window::preview::quicklook) fn relocalize(&mut self) {
        self.width = 0.;
        self.csv = None;
    }
    pub fn scroll(&mut self, axis: Axis, action: Scroll, size: [f32; 2]) -> bool {
        let i = usize::from(axis == Axis::Vertical);
        let next = action.offset(
            self.scroll[i],
            overflow(self.extents[i], size[i]),
            size[i],
            22.0,
        );
        let moved = next != self.scroll[i];
        self.scroll[i] = next;
        moved
    }

    fn clamp(&mut self, size: [f32; 2]) {
        for (i, visible) in size.into_iter().enumerate() {
            self.scroll[i] = self.scroll[i].clamp(0.0, overflow(self.extents[i], visible));
        }
    }

    pub fn prepare_markdown(
        &mut self,
        text: &TextEngine,
        markdown: &payload::MarkdownPayload,
        strings: &crate::strings::Strings,
        size: [f32; 2],
    ) {
        let [width, _] = size;
        if self.width != width {
            self.width = width;
            self.blocks.clear();
            let mut flow = Flow {
                text,
                blocks: &mut self.blocks,
                spans: markdown.code_spans.iter(),
                y: INSET,
                right: width - INSET,
                farthest: width,
            };
            flow.blocks(&markdown.blocks, INSET);
            if markdown.truncated {
                flow.plain(strings.preview_truncated(), INSET, 12.0, true);
            }
            self.extents = [flow.farthest, flow.y + INSET];
        }
        self.clamp(size);
    }

    pub fn prepare_csv(
        &mut self,
        text: &TextEngine,
        table: &csv::Table,
        truncated: bool,
        strings: &crate::strings::Strings,
        size: [f32; 2],
    ) {
        let [width, height] = size;
        if self.width != width || self.csv.is_none() {
            self.width = width;
            let columns = table.headers.len();
            let column_width = ((width - 2.0 * INSET) / columns.max(1) as f32).max(60.0);
            let rows = table.rows.len() + usize::from(columns > 0);
            let footer = strings.quick_look_csv_footer(table.footer(), truncated);
            self.csv = Some(CsvView {
                columns,
                column_width,
                rows,
                footer: shape(
                    text,
                    &footer,
                    width - 2.0 * INSET,
                    22.0,
                    TextStyle::Secondary,
                    12.0,
                ),
                ..Default::default()
            });
            self.extents = [
                column_width * columns as f32 + 2.0 * INSET,
                rows as f32 * CELL_HEIGHT + 22.0 + 3.0 * INSET,
            ];
        }
        self.clamp(size);
        let grid = self.csv.as_mut().unwrap();
        let [x, y] = self.scroll;
        let visible = |offset: f32, viewport: f32, step: f32, total: usize| {
            let start = (((offset - INSET).max(0.0) / step).floor() as usize).min(total);
            let end = (((offset + viewport - INSET) / step).ceil() as usize).clamp(start, total);
            start..end
        };
        grid.visible_columns = visible(x, width, grid.column_width, grid.columns);
        grid.visible_rows = visible(y, height, CELL_HEIGHT, grid.rows);
        grid.cells.retain(|&(row, col), _| {
            grid.visible_rows.contains(&row) && grid.visible_columns.contains(&col)
        });
        for row in grid.visible_rows.clone() {
            let values = if row == 0 {
                &table.headers
            } else {
                &table.rows[row - 1]
            };
            for column in grid.visible_columns.clone() {
                grid.cells.entry((row, column)).or_insert_with(|| {
                    let value = values.get(column)?;
                    if value.is_empty() {
                        return None;
                    }
                    let units: Vec<_> = value.encode_utf16().collect();
                    let layout = text
                        .layout_wrapped(
                            &units,
                            grid.column_width - 16.0,
                            CELL_HEIGHT - 8.0,
                            12.0,
                            2,
                            false,
                        )
                        .ok()?;
                    if row == 0 {
                        let _ = layout.style_span(0..units.len(), true, false, false, false, false);
                    }
                    Some(layout)
                });
            }
        }
    }

    pub fn draw(&self, frame: &Frame<'_>, rect: [f32; 4], p: Palette) {
        let [l, t, r, b] = rect;
        let [sx, sy] = self.scroll;
        if let Some(grid) = &self.csv {
            grid.draw(frame, rect, self.scroll, p);
            return;
        }
        let [x, y] = [l - sx, t - sy];
        let palette = if p.dark {
            [
                0x9EC5FF, 0xE8BD9E, 0xA7C8AB, 0xDBBBEF, 0x97D9E8, 0xE3C88D, p.link, 0xE8BD9E,
            ]
        } else {
            [
                0x005FB8, 0x9B3925, 0x47654B, 0x774299, 0x246279, 0x725116, p.link, 0x9B3925,
            ]
        };
        let effects = frame.text_effects(palette);
        for block in &self.blocks {
            let [ll, tt, rr, bb] = block.rect;
            let screen = [x + ll, y + tt, x + rr, y + bb];
            if screen[3] <= t || screen[1] >= b || screen[2] <= l || screen[0] >= r {
                continue;
            }
            match &block.kind {
                BlockPaint::Line => frame.fill(screen, p.border),
                BlockPaint::Quote => frame.fill(screen, p.subtle),
                BlockPaint::Code => frame.rounded_fill(screen, 4.0, p.layer),
                BlockPaint::TableCell { header, zebra } => {
                    frame.fill(
                        screen,
                        if *header {
                            p.layer
                        } else if *zebra {
                            p.zebra
                        } else {
                            p.background
                        },
                    );
                    frame.outline(screen, p.border);
                }
                BlockPaint::Text {
                    layout,
                    colors,
                    subdued,
                } => {
                    let ink = if *subdued { p.subtle } else { p.ink };
                    if colors.is_empty() {
                        frame.text_layout(layout, screen, ink, 1.0);
                    } else {
                        frame.text_layout_with_effects(
                            layout,
                            [screen[0], screen[1]],
                            ink,
                            &effects,
                            colors.iter().cloned(),
                        );
                    }
                }
            }
        }
    }
}

impl CsvView {
    fn draw(&self, frame: &Frame<'_>, rect: [f32; 4], scroll: [f32; 2], p: Palette) {
        let [l, t, r, _] = rect;
        let y = t + INSET - scroll[1];
        let x = l + INSET - scroll[0];
        for row in self.visible_rows.clone() {
            let top = y + row as f32 * CELL_HEIGHT;
            let fill = if row == 0 {
                p.layer
            } else if row % 2 == 1 {
                p.zebra
            } else {
                p.background
            };
            for col in self.visible_columns.clone() {
                let left = x + col as f32 * self.column_width;
                let cell = [left, top, left + self.column_width, top + CELL_HEIGHT];
                frame.fill(cell, fill);
                frame.outline(cell, p.border);
                if let Some(Some(layout)) = self.cells.get(&(row, col)) {
                    frame.text_layout(
                        layout,
                        [left + 8.0, top + 4.0, cell[2] - 8.0, cell[3] - 4.0],
                        p.ink,
                        1.0,
                    );
                }
            }
        }
        if let Some(footer) = &self.footer {
            let top = y + self.rows as f32 * CELL_HEIGHT + INSET;
            frame.text_layout(
                footer,
                [l + INSET, top, r - INSET, top + 22.0],
                p.subtle,
                1.0,
            );
        }
    }
}

struct Flow<'a> {
    text: &'a TextEngine,
    blocks: &'a mut Vec<PaintBlock>,
    spans: std::slice::Iter<'a, Vec<payload::ColorSpan>>,
    y: f32,
    right: f32,
    farthest: f32,
}

impl Flow<'_> {
    fn push(&mut self, rect: [f32; 4], kind: BlockPaint) {
        self.blocks.push(PaintBlock { rect, kind });
    }

    fn plain(&mut self, s: &str, left: f32, size: f32, subdued: bool) {
        if let Some(layout) = shape(self.text, s, self.right - left, 22.0, TextStyle::Name, size) {
            self.push(
                [left, self.y, self.right, self.y + 22.0],
                BlockPaint::Text {
                    layout,
                    colors: Vec::new(),
                    subdued,
                },
            );
        }
        self.y += 24.0;
    }

    fn rich(&mut self, runs: &[Inline], left: f32, size: f32, strong: bool) {
        let width = (self.right - left).max(1.0);
        if let Some((layout, colors)) = rich_layout(self.text, runs, width, size, strong) {
            let height = layout.height();
            self.push(
                [left, self.y, self.right, self.y + height],
                BlockPaint::Text {
                    layout,
                    colors,
                    subdued: false,
                },
            );
            self.y += height + 8.0;
        }
    }

    fn blocks(&mut self, blocks: &[Block], left: f32) {
        for block in blocks {
            match block {
                Block::Heading { level, runs } => {
                    self.rich(runs, left, 30.0 - f32::from(*level) * 2.5, true)
                }
                Block::Paragraph(runs) => self.rich(runs, left, 14.0, false),
                Block::Rule => {
                    self.push(
                        [left, self.y + 4.0, self.right, self.y + 5.0],
                        BlockPaint::Line,
                    );
                    self.y += 13.0;
                }
                Block::Code { text, .. } => self.code(text, left),
                Block::Quote(blocks) => {
                    let top = self.y;
                    self.blocks(blocks, left + 14.0);
                    self.push([left, top, left + 3.0, self.y], BlockPaint::Quote);
                }
                Block::List { start, items } => {
                    for (i, item) in items.iter().enumerate() {
                        let marker = start.map_or_else(
                            || "•".to_owned(),
                            |start| format!("{}.", start.saturating_add(i)),
                        );
                        let old = self.y;
                        self.plain(&marker, left, 14.0, true);
                        self.y = old;
                        self.blocks(item, left + 30.0);
                        self.y = self.y.max(old + 22.0);
                    }
                }
                Block::Table {
                    alignments,
                    header,
                    rows,
                } => {
                    self.table(alignments, header, rows, left);
                }
            }
        }
    }

    fn code(&mut self, code: &str, left: f32) {
        let spans = self.spans.next().into_iter().flatten();
        let width = (self.right - left - 16.0).max(1.0);
        let units: Vec<_> = code.encode_utf16().collect();
        if let Ok(layout) = self
            .text
            .preview_layout_scaled(&units, width, true, true, 12.0 / 11.0)
        {
            let height = layout.height();
            self.push(
                [left, self.y, self.right, self.y + height + 16.0],
                BlockPaint::Code,
            );
            let colors = spans
                .filter_map(|span| {
                    let index = match span.kind {
                        Kind::Keyword => 0,
                        Kind::String => 1,
                        Kind::Comment => 2,
                        Kind::Number => 3,
                        Kind::Tag => 4,
                        Kind::Attr => 5,
                        _ => return None,
                    };
                    Some((span.range.clone(), index))
                })
                .collect();
            self.push(
                [
                    left + 8.0,
                    self.y + 8.0,
                    self.right - 8.0,
                    self.y + 8.0 + height,
                ],
                BlockPaint::Text {
                    layout,
                    colors,
                    subdued: false,
                },
            );
            self.y += height + 24.0;
        }
    }

    fn table(
        &mut self,
        alignments: &[Alignment],
        header: &[Vec<Inline>],
        rows: &[Vec<Vec<Inline>>],
        left: f32,
    ) {
        let columns = header.len();
        if columns == 0 {
            return;
        }
        let col_width = ((self.right - left) / columns as f32).max(60.0);
        for (row, cells) in std::iter::once(header)
            .chain(rows.iter().map(Vec::as_slice))
            .enumerate()
        {
            let mut layouts = Vec::with_capacity(columns);
            let mut height = 22.0_f32;
            for (i, cell) in cells.iter().enumerate() {
                let width = col_width - 16.0;
                let layout = rich_layout(self.text, cell, width, 13.0, row == 0);
                if let Some((layout, _)) = &layout {
                    height = height.max(layout.height() + 8.0);
                    match alignments.get(i) {
                        Some(Alignment::Center) => {
                            let _ = layout.center();
                        }
                        Some(Alignment::Right) => {
                            let _ = layout.align_trailing();
                        }
                        _ => {}
                    }
                }
                layouts.push(layout);
            }
            for (i, layout) in layouts.into_iter().enumerate() {
                let x = left + i as f32 * col_width;
                self.push(
                    [x, self.y, x + col_width, self.y + height],
                    BlockPaint::TableCell {
                        header: row == 0,
                        zebra: row % 2 == 1,
                    },
                );
                if let Some((layout, colors)) = layout {
                    self.push(
                        [
                            x + 8.0,
                            self.y + 4.0,
                            x + col_width - 8.0,
                            self.y + height - 4.0,
                        ],
                        BlockPaint::Text {
                            layout,
                            colors,
                            subdued: false,
                        },
                    );
                }
            }
            self.y += height;
        }
        self.farthest = self.farthest.max(left + columns as f32 * col_width + INSET);
        self.y += 8.0;
    }
}

type RichLayout = (TextLayout, Vec<(Range<usize>, usize)>);

fn rich_layout(
    text: &TextEngine,
    runs: &[Inline],
    width: f32,
    size: f32,
    strong: bool,
) -> Option<RichLayout> {
    let mut units = Vec::new();
    let mut styles = Vec::new();
    for run in runs {
        let start = units.len();
        units.extend(run.display_text().encode_utf16());
        if start != units.len() {
            styles.push((start..units.len(), run.style));
        }
    }
    // Start with the normal preview format, then set the inline DirectWrite
    // styles before re-measuring line breaks.
    let mut layout = text
        .preview_layout_scaled(&units, width, false, true, size / 12.0)
        .ok()?;
    let mut colors = Vec::new();
    for (range, style) in styles {
        let _ = layout.style_span(
            range.clone(),
            strong || style.strong,
            style.emphasis,
            style.strike,
            style.code,
            style.link,
        );
        if style.link {
            colors.push((range, 6));
        } else if style.code {
            colors.push((range, 7));
        }
    }
    layout.reflow(width, size * 1.6).ok()?;
    Some((layout, colors))
}

fn shape(
    text: &TextEngine,
    value: &str,
    w: f32,
    h: f32,
    style: TextStyle,
    size: f32,
) -> Option<TextLayout> {
    text.layout_sized(
        &value.encode_utf16().collect::<Vec<_>>(),
        w,
        h,
        style,
        false,
        Some(size),
    )
    .ok()
}
