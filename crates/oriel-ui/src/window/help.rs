use super::*;
use crate::{
    command::{entry, Bindings},
    strings::Strings,
    theme,
};
use oriel_core::catalogue::Key;
use oriel_render::{TextLayout, TextStyle};

const HELP_COMMAND: &str = "span.window.help";

enum Row {
    Fixed(&'static str, Key),
    Command(&'static str),
    Pair(&'static str, &'static str, Key),
}

impl Row {
    fn text(&self, bindings: &Bindings) -> String {
        let keys = |id| {
            let keys: Vec<_> = bindings.keys(id).iter().map(ToString::to_string).collect();
            if keys.is_empty() {
                "—".into()
            } else {
                keys.join(", ")
            }
        };
        match *self {
            Self::Fixed(keys, _) => keys.into(),
            Self::Command(id) => keys(id),
            Self::Pair(a, b, _) => format!("{} / {}", keys(a), keys(b)),
        }
    }

    fn label(&self, strings: &Strings) -> &'static str {
        match *self {
            Self::Fixed(_, key) | Self::Pair(_, _, key) => strings.t(key),
            Self::Command(id) => entry(id).map_or(id, |entry| entry.display_name(strings)),
        }
    }
}

use Row::{Command as Cmd, Fixed, Pair};

struct Group {
    title: Key,
    rows: &'static [Row],
}

const GROUPS: [Group; 5] = [
    Group {
        title: Key::Help_Navigation,
        rows: &[
            Fixed("← →", Key::Help_ColumnNav),
            Fixed("Enter", Key::Ui_help_new_3),
            Fixed("Backspace", Key::Ui_help_new_4),
            Fixed("Home / End", Key::Ui_help_new_5),
            Pair(
                "span.navigate.back",
                "span.navigate.forward",
                Key::Help_BackForward,
            ),
            Cmd("span.navigate.up"),
            Cmd("span.navigate.addressBar"),
            Cmd("span.navigate.search"),
            Cmd("span.quickLook.toggle"),
            Cmd("span.navigate.filterBar"),
        ],
    },
    Group {
        title: Key::Help_Edit,
        rows: &[
            Cmd("span.edit.copy"),
            Cmd("span.edit.copyAsPath"),
            Cmd("span.edit.cut"),
            Cmd("span.edit.paste"),
            Cmd("span.edit.pasteAsShortcut"),
            Cmd("span.edit.duplicate"),
            Cmd("span.edit.rename"),
            Cmd("span.edit.delete"),
            Cmd("span.edit.permanentDelete"),
            Cmd("span.edit.newFolder"),
            Pair("span.edit.undo", "span.edit.redo", Key::Ui_help_new_6),
        ],
    },
    Group {
        title: Key::Ui_palette_palette_category_1,
        rows: &[
            Cmd("span.view.miller"),
            Cmd("span.view.details"),
            Cmd("span.view.list"),
            Cmd("span.view.icon"),
            Cmd("span.view.splitView"),
            Cmd("span.view.preview"),
            Cmd("span.view.switchPane"),
            Cmd("span.view.equalizeColumns"),
            Cmd("span.view.autoFitColumns"),
            Cmd("span.view.refresh"),
            Cmd("span.view.toggleHidden"),
            Cmd("span.view.toggleExtensions"),
            Cmd("span.view.fullscreen"),
        ],
    },
    Group {
        title: Key::Help_Selection,
        rows: &[
            Cmd("span.selection.selectAll"),
            Cmd("span.selection.selectNone"),
            Cmd("span.selection.invert"),
        ],
    },
    Group {
        title: Key::Ui_help_new_7,
        rows: &[
            Cmd("span.tab.new"),
            Cmd("span.tab.close"),
            Pair("span.tab.next", "span.tab.prev", Key::Ui_help_new_8),
            Cmd("span.tab.openSelectedInNew"),
            Cmd("span.window.new"),
            Cmd("span.window.terminal"),
            Cmd("span.window.settings"),
            Cmd("span.window.properties"),
            Pair(HELP_COMMAND, "span.help.open", Key::Text_KeyboardShortcuts),
            Cmd("span.commandPalette.open"),
        ],
    },
];

struct Line {
    rect: [f32; 4],
    text_rect: [f32; 4],
    layout: TextLayout,
    badge: bool,
}

struct Layout {
    client: [f32; 2],
    card: [f32; 4],
    lines: Vec<Line>,
}

pub(super) struct Overlay {
    layout: Option<Layout>,
    editors: Vec<HWND>,
    focus: HWND,
    editors_hidden: bool,
    opened: Option<std::time::Instant>,
}

impl Layout {
    fn new(
        engine: &TextEngine,
        client: [f32; 2],
        bindings: &Bindings,
        strings: &Strings,
    ) -> Result<Self> {
        let [width, height] = client;
        let w = (width - 80.0).max(width * 0.88).min(width).min(1020.0);
        let h = (height - 40.0).max(height * 0.9).min(height).min(648.0);
        let scale = (w / 960.0).min(h / 648.0).clamp(0.25, 1.0);
        let x = (width - w) / 2.0;
        let y = (height - h) / 2.0;
        let left = x + 24.0 * scale;
        let right = x + w - 24.0 * scale;
        let top = y + 20.0 * scale;
        let gap = 28.0 * scale;
        let col = ((right - left - 2.0 * gap) / 3.0).max(1.0);
        let row_h = 21.0 * scale;
        let second = top + 36.0 * scale + 20.0 * scale + 13.0 * row_h + 16.0 * scale;
        let mut lines = Vec::new();
        let line = |text: &str, mut rect: [f32; 4], style, size: f32, badge| -> Result<Line> {
            let mut layout = engine.layout_sized(
                &text.encode_utf16().collect::<Vec<_>>(),
                (rect[2] - rect[0]).max(1.0),
                (rect[3] - rect[1]).max(1.0),
                style,
                false,
                Some(size * scale),
            )?;
            let mut text_rect = rect;
            if badge {
                // Measure the shaped key string before fitting its padded box.
                layout.untrimmed(0.0)?;
                let padding_x = 6.0 * scale;
                let padding_y = 3.0 * scale;
                let width = (layout.width().ceil() + 2.0 * padding_x).max(36.0 * scale);
                rect[2] = rect[0] + width;
                rect[3] = rect[1] + layout.height() + 2.0 * padding_y;
                text_rect = [
                    rect[0] + padding_x,
                    rect[1] + padding_y,
                    rect[2] - padding_x,
                    rect[3] - padding_y,
                ];
                layout.set_box(text_rect[2] - text_rect[0], text_rect[3] - text_rect[1])?;
                layout.center()?;
            }
            Ok(Line {
                rect,
                text_rect,
                layout,
                badge,
            })
        };
        lines.push(line(
            strings.t(Key::Ui_help_new_1),
            [left, top, right, top + 28.0 * scale],
            TextStyle::Strong,
            18.0,
            false,
        )?);
        for (i, group) in GROUPS.iter().enumerate() {
            let left = left + (i % 3) as f32 * (col + gap);
            let right = left + col;
            let mut top = if i < 3 { top + 36.0 * scale } else { second };
            lines.push(line(
                strings.t(group.title),
                [left, top, right, top + 20.0 * scale],
                TextStyle::Strong,
                13.0,
                false,
            )?);
            top += 20.0 * scale;
            let mut badges = Vec::with_capacity(group.rows.len());
            for row in group.rows {
                badges.push(line(
                    &row.text(bindings),
                    [left, top, right, top + 18.0 * scale],
                    TextStyle::Secondary,
                    11.0,
                    true,
                )?);
                top += row_h;
            }
            let description_x = badges
                .iter()
                .map(|badge| badge.rect[2])
                .fold(left, f32::max)
                + 8.0 * scale;
            for (row, mut badge) in group.rows.iter().zip(badges) {
                let offset = (description_x - 8.0 * scale - badge.rect[2]) / 2.0;
                badge.rect[0] += offset;
                badge.rect[2] += offset;
                badge.text_rect[0] += offset;
                badge.text_rect[2] += offset;
                let top = badge.rect[1];
                lines.push(badge);
                lines.push(line(
                    row.label(strings),
                    [description_x, top, right, top + 18.0 * scale],
                    TextStyle::Secondary,
                    12.0,
                    false,
                )?);
            }
        }
        let bottom = y + h - 20.0 * scale;
        lines.push(line(
            strings.t(Key::Ui_help_new_2),
            [left, bottom - 18.0 * scale, right, bottom],
            TextStyle::Secondary,
            12.0,
            false,
        )?);
        Ok(Self {
            client,
            card: [x, y, x + w, y + h],
            lines,
        })
    }
}

impl Overlay {
    pub(super) fn draw(&self, frame: &Frame<'_>, [w, h]: [f32; 2]) {
        frame.fill([0., 0., w, h], theme::palette().scrim_help);
        let Some(layout) = &self.layout else { return };
        frame.rounded_fill(
            layout.card,
            crate::theme::metrics::CARD_RADIUS,
            theme::palette().content.rgb,
        );
        frame.rounded_outline(
            layout.card,
            crate::theme::metrics::CARD_RADIUS,
            1.0,
            theme::palette().border_subtle,
        );
        for line in &layout.lines {
            let rect = line.rect;
            if line.badge {
                frame.rounded_fill(rect, 8.0, theme::palette().bg_layer3.rgb);
                frame.rounded_outline(rect, 8.0, 1.0, theme::palette().border_subtle);
            }
            frame.text_layout(
                &line.layout,
                line.text_rect,
                theme::palette().text_primary.rgb,
                1.0,
            );
        }
    }

    pub(super) fn painted(&mut self, diag: &SharedDiagnostics) {
        if self.layout.is_some() {
            if let Some(opened) = self.opened.take() {
                record(
                    diag,
                    "help_painted",
                    &[(
                        "ms",
                        &format!("{:.3}", opened.elapsed().as_secs_f64() * 1000.0),
                    )],
                );
            }
        }
    }
}

impl App {
    pub(super) fn help_elements(&self) -> Vec<uia::chrome::ElementInfo> {
        use uia::chrome::{ElementInfo, Surface};
        use windows::Win32::UI::Accessibility::*;
        let Some(layout) = self.help.as_ref().and_then(|h| h.layout.as_ref()) else {
            return Vec::new();
        };
        let s = self.win.active().model.strings;
        let bindings = hub::bindings();
        let mut root = ElementInfo::new(
            Surface::Help,
            0,
            0,
            UIA_WindowControlTypeId,
            s.t(Key::Ui_help_new_1),
            layout.card,
        );
        root.focused = true;
        let mut out = vec![root];
        let mut line = 1;
        for group in &GROUPS {
            let Some(header) = layout.lines.get(line) else {
                break;
            };
            line += 1;
            let group_id = out.len() as u32;
            out.push(
                ElementInfo::new(
                    Surface::Help,
                    group_id,
                    0,
                    UIA_GroupControlTypeId,
                    s.t(group.title),
                    header.rect,
                )
                .parent(Surface::Help, 0, 0),
            );
            for row in group.rows {
                let Some(badge) = layout.lines.get(line) else {
                    break;
                };
                line += 2;
                let mut e = ElementInfo::new(
                    Surface::Help,
                    out.len() as u32,
                    0,
                    UIA_TextControlTypeId,
                    row.label(s),
                    badge.rect,
                )
                .parent(Surface::Help, group_id, 0);
                e.accel = row.text(&bindings);
                out.push(e);
            }
        }
        out
    }
    pub(super) fn refresh_help(&mut self) {
        if let Some(help) = &mut self.help {
            help.layout = None;
        }
    }

    pub(super) fn prepare_help(&mut self) {
        let Some(help) = &mut self.help else { return };
        let dpi = self.g.dpi();
        let client = [
            self.geometry.width as f32 * 96.0 / dpi,
            self.geometry.height as f32 * 96.0 / dpi,
        ];
        if help
            .layout
            .as_ref()
            .is_some_and(|layout| layout.client == client)
        {
            return;
        }
        if let Some(engine) = &self.text {
            match Layout::new(
                engine,
                client,
                &hub::bindings(),
                self.win.active().model.strings,
            ) {
                Ok(layout) => {
                    help.layout = Some(layout);
                    uia::chrome::invalidate_surface(uia::chrome::Surface::Help);
                }
                Err(err) => error(&self.diag, &format!("help layout: {err}")),
            }
        }
    }
}

pub(super) fn toggle() {
    if dismiss() {
        return;
    }
    with_app(|a| a.open_help());
    hide_pending_editors();
}

impl App {
    pub(super) fn open_help(&mut self) {
        uia::chrome::clear_focus();
        uia::chrome::invalidate_surface(uia::chrome::Surface::Help);
        if self.help.is_some() || self.palette.is_open() || self.strip_blocked() {
            return;
        }
        // SAFETY: only queries visibility and focus on this UI thread.
        let (editors, focus): (Vec<_>, _) = unsafe {
            (
                [
                    self.edit.as_ref(),
                    self.filter_edit.as_ref(),
                    self.password.edit.as_ref(),
                    self.rename_edit.as_ref(),
                ]
                .into_iter()
                .flatten()
                .map(|e| e.hwnd)
                .filter(|&hwnd| IsWindowVisible(hwnd).as_bool())
                .collect(),
                GetFocus(),
            )
        };
        self.help = Some(Box::new(Overlay {
            layout: None,
            editors,
            focus,
            editors_hidden: false,
            opened: Some(std::time::Instant::now()),
        }));
        record(&self.diag, "help_open", &[]);
        changed(self, true);
    }
}

pub(super) fn hide_pending_editors() {
    let editors = with_app(|a| {
        let help = a.help.as_mut()?;
        if std::mem::replace(&mut help.editors_hidden, true) {
            return None;
        }
        Some(help.editors.clone())
    })
    .flatten()
    .unwrap_or_default();
    for hwnd in editors {
        // SAFETY: our live EDIT; the App borrow is released before native visibility changes.
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

pub(super) fn dismiss() -> bool {
    let Some(help) = with_app(|a| {
        let help = a.help.take()?;
        uia::chrome::invalidate_surface(uia::chrome::Surface::Help);
        changed(a, true);
        Some(help)
    })
    .flatten() else {
        return false;
    };
    for hwnd in help.editors {
        // SAFETY: this UI thread owns these EDITs; a child may have closed between frames.
        unsafe {
            if IsWindow(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_SHOWNA);
                if hwnd == help.focus {
                    edit::focus(hwnd, false);
                }
            }
        }
    }
    true
}

pub(super) fn dismiss_message(msg: &MSG) -> bool {
    match msg.message {
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP
        | WM_NCLBUTTONUP | WM_NCRBUTTONUP | WM_NCMBUTTONUP => dismiss(),
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN
        | WM_NCMBUTTONDOWN => with_app(|a| a.help.is_some()).unwrap_or(false),
        _ => false,
    }
}

#[cfg(not(feature = "release"))]
pub(super) fn log_state(a: &App) {
    let bindings = hub::bindings();
    let rows: Vec<_> = a
        .help
        .as_ref()
        .into_iter()
        .flat_map(|_| GROUPS.iter())
        .flat_map(|group| {
            group.rows.iter().map(|row| {
                let label = match *row {
                    Cmd(id) | Pair(id, _, _) => id,
                    Fixed(id, _) => id,
                };
                (label, row.text(&bindings))
            })
        })
        .collect();
    let mut fields = vec![("open", if a.help.is_some() { "true" } else { "false" })];
    fields.extend(rows.iter().map(|(id, keys)| (*id, keys.as_str())));
    record(&a.diag, "help_state", &fields);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strings::{EN, ZH};

    #[test]
    fn help_labels_lead_and_badges_fit_center_with_aligned_descriptions() {
        let engine = TextEngine::new().unwrap();
        for strings in [&ZH, &EN] {
            for dpi in [96.0, 144.0] {
                let client = [1280.0 * dpi / 96.0, 900.0 * dpi / 96.0].map(|px| px * 96.0 / dpi);
                let layout = Layout::new(&engine, client, &Bindings::default(), strings).unwrap();
                let mut index = 1;
                assert!(layout.lines[0].layout.bounds()[0].abs() < 0.01);
                for group in GROUPS {
                    let group_left = layout.lines[index].rect[0];
                    assert!(layout.lines[index].layout.bounds()[0].abs() < 0.01);
                    index += 1;
                    let mut description_x = None;
                    let mut widest = 0.0_f32;
                    for row in group.rows {
                        let badge = &layout.lines[index];
                        let description = &layout.lines[index + 1];
                        let width = badge.rect[2] - badge.rect[0];
                        widest = widest.max(width);
                        assert!(
                            (width - (badge.layout.width().ceil() + 12.0).max(36.0)).abs() < 0.01
                        );
                        let expected = description_x.get_or_insert(description.rect[0]);
                        assert!((description.rect[0] - *expected).abs() < 0.01);
                        assert!(description.layout.bounds()[0].abs() < 0.01);
                        let glyphs = badge.layout.selection_rects(
                            0,
                            row.text(&Bindings::default()).encode_utf16().count(),
                        );
                        let left = glyphs.iter().map(|r| r[0]).fold(f32::INFINITY, f32::min);
                        let right = glyphs.iter().map(|r| r[2]).fold(0.0_f32, f32::max);
                        assert!((left + right - badge.layout.max_width()).abs() < 0.1);
                        index += 2;
                    }
                    assert!((description_x.unwrap() - group_left - widest - 8.0).abs() < 0.01);
                }
                assert!(layout.lines.last().unwrap().layout.bounds()[0].abs() < 0.01);
            }
        }
    }
}
