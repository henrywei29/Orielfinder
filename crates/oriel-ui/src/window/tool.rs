//! Tool-window shell integration. The UI thread and frame belong to startup.
use super::registry::ToolKind;
use super::*;
use oriel_render::{TextLayout, TextStyle};
use std::time::Instant;

thread_local! {
    pub(super) static TOOL_THREAD: Cell<bool> = const { Cell::new(false) };
}

pub(super) const WM_TOOL_ACTIVATE: u32 = WM_APP + 50;
pub(crate) const WM_ACTION_LOG_CHANGED: u32 = WM_APP + 51;
pub(super) const WM_OPEN_ACTION_LOG: u32 = WM_APP + 52;
/// Set only by the tool's own writer after its queued Clear succeeds.
pub(crate) const LOG_CLEAR_WRITTEN: usize = 1;

pub(super) struct ToolSpec {
    pub kind: ToolKind,
    pub started: Instant,
    pub opener: isize,
    pub main_thread: u32,
    default_rect: Option<RECT>,
}

impl ToolSpec {
    pub(super) fn new(kind: ToolKind, opener: HWND, started: Instant) -> Self {
        // SAFETY: synchronous read of the opener's monitor on its UI thread.
        let monitor = unsafe { MonitorFromWindow(opener, MONITOR_DEFAULTTONEAREST) };
        let work = placement::work(monitor).rcWork;
        let default_rect = (work.right > work.left && work.bottom > work.top)
            .then(|| centred_rect_for(work, placement::dpi(monitor), kind));
        Self {
            kind,
            started,
            opener: opener.0 as isize,
            // SAFETY: query only; the requesting main window owns this HWND.
            main_thread: unsafe { GetWindowThreadProcessId(opener, None) },
            default_rect,
        }
    }

    pub(super) fn placement(&self, settings: &Settings) -> Option<(RECT, bool)> {
        if matches!(self.kind, ToolKind::Settings | ToolKind::Onboarding) {
            return self.default_rect.map(|r| (r, false));
        }
        placement::restore_visible(settings.placement_at(self.kind.placement_key()))
            .or_else(|| self.default_rect.map(|rect| (rect, false)))
    }
}

fn centred_rect_for(work: RECT, scale: f64, kind: ToolKind) -> RECT {
    if !matches!(kind, ToolKind::Settings | ToolKind::Onboarding) {
        return centred_rect(work, scale);
    }
    let (width, height) = if kind == ToolKind::Onboarding {
        (1200., 780.)
    } else {
        (1000., 760.)
    };
    let width = ((width * scale).round() as i32).min(work.right - work.left);
    let height = ((height * scale).round() as i32).min(work.bottom - work.top);
    let left = work.left + (work.right - work.left - width) / 2;
    let top = work.top + (work.bottom - work.top - height) / 2;
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

fn centred_rect(work: RECT, scale: f64) -> RECT {
    let available_width = work.right - work.left;
    let available_height = work.bottom - work.top;
    let width = ((900.0 * scale).round() as i32).min(available_width);
    let height = ((640.0 * scale).round() as i32).min(available_height);
    let left = work.left + (available_width - width) / 2;
    let top = work.top + (available_height - height) / 2;
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

impl ToolKind {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::ActionLog => browse::strings().log_title(),
            Self::QuickLook => "Quick Look",
            Self::Settings => language::strings().t(oriel_core::catalogue::Key::Settings_Title),
            Self::Onboarding => {
                language::strings().t(oriel_core::catalogue::Key::Settings_OnboardingTitle)
            }
        }
    }

    pub(super) fn placement_key(self) -> &'static str {
        match self {
            Self::ActionLog => "ActionLogWindowPlacement",
            Self::QuickLook => unreachable!("Quick Look has no saved placement"),
            Self::Settings => unreachable!("settings has no saved placement"),
            Self::Onboarding => unreachable!("onboarding has no saved placement"),
        }
    }

    pub(super) fn diagnostic_name(self) -> &'static str {
        match self {
            Self::ActionLog => "ActionLog",
            Self::QuickLook => "QuickLook",
            Self::Settings => "Settings",
            Self::Onboarding => "Onboarding",
        }
    }
}

pub(crate) fn request_action_log(hwnd: HWND) {
    let _ = platform::post(hwnd, WM_OPEN_ACTION_LOG);
}

pub(super) fn activate(hwnd: HWND) {
    let Some((kind, diag)) =
        with_app(|a| a.tool.filter(|_| !a.closing).map(|k| (k, a.diag.clone()))).flatten()
    else {
        return;
    };
    bring_to_front(hwnd);
    record(
        &diag,
        "tool_window_activated",
        &[("kind", kind.diagnostic_name())],
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolKey {
    Close,
    Refresh,
    Page,
    Inert,
}

fn tool_key(key: KeyChord, command: Option<&Command>) -> ToolKey {
    match command {
        Some(Command::CloseTab | Command::Back) => return ToolKey::Close,
        Some(Command::Refresh) => return ToolKey::Refresh,
        _ => {}
    }
    match (key.ctrl, key.alt, key.shift, key.vk) {
        (false, false, false, 0x1b) => ToolKey::Close,
        (false, false, false, 0x08 | 0x0d | 0x20..=0x28) => ToolKey::Page,
        _ => ToolKey::Inert,
    }
}

/// Return None for a main window so its ordinary key routing still runs.
pub(super) fn key(
    hwnd: HWND,
    chord: KeyChord,
    entry: Option<&crate::command::CommandEntry>,
) -> Option<bool> {
    let kind = with_app(|a| a.tool).flatten()?;
    let action = tool_key(chord, entry.map(|entry| &entry.command));
    if let Some(entry) = entry.filter(|_| matches!(action, ToolKey::Close | ToolKey::Refresh)) {
        with_app(|a| shortcuts::record_dispatch(a, entry, chord));
    }
    match (kind, action) {
        (_, ToolKey::Close) => post_close(hwnd),
        (ToolKind::ActionLog, ToolKey::Refresh) => {
            with_app(|a| a.with_pane(|p, ctx| p.reload_action_log(ctx)));
        }
        (ToolKind::ActionLog, ToolKey::Page) => {
            with_app(|a| a.with_pane(|p, ctx| p.log_page_key(ctx, chord)));
        }
        (_, ToolKey::Inert)
        | (ToolKind::QuickLook | ToolKind::Settings | ToolKind::Onboarding, _) => {}
    }
    // Preserve the native caption/system commands (e.g. Alt+Space, Alt+F4).
    Some(!(chord.alt && !chord.ctrl && matches!(chord.vk, 0x20 | 0x73 | 0x12)))
}

/// Physical-pixel geometry for the Quick Look caption and resize border.
pub(super) fn quick_look_caption(width: i32, height: i32, dpi: u32) -> CaptionGeometry {
    let mut geometry = caption_geometry(width, height, dpi, 0);
    let title = ((32 * dpi + 48) / 96) as i32;
    geometry.caption.bottom = title.min(geometry.height);
    geometry.buttons[0] = Rect::new(0, 0, 0, 0);
    geometry.buttons[1] = geometry.buttons[0];
    geometry.buttons[2].bottom = geometry.caption.bottom;
    geometry
}

pub(super) struct Caption {
    icon: TextLayout,
    title: TextLayout,
}

impl Caption {
    pub(super) fn new(engine: &TextEngine, kind: ToolKind) -> Result<Self> {
        let glyph = match kind {
            ToolKind::ActionLog => 0xE81C,
            ToolKind::QuickLook => 0xE8B7,
            ToolKind::Settings => 0xE713,
            ToolKind::Onboarding => 0xE8A7,
        };
        let title: Vec<_> = kind.title().encode_utf16().collect();
        Ok(Self {
            icon: engine.layout_sized(&[glyph], 18.0, 40.0, TextStyle::Icon, false, Some(16.0))?,
            title: engine.layout(&title, 140.0, 40.0, TextStyle::Strong, false)?,
        })
    }

    pub(super) fn draw(&self, frame: &Frame<'_>, width: f32) {
        if width <= 14.0 {
            return;
        }
        let color = crate::theme::palette().text_primary.rgb;
        frame.clip([0.0, 0.0, width, 40.0]);
        frame.text_layout(&self.icon, [14.0, 0.0, 32.0, 40.0], color, 1.0);
        if width > 42.0 {
            frame.text_layout(&self.title, [42.0, 0.0, width, 40.0], color, 1.0);
        }
        frame.unclip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn onboarding_centres_on_the_requested_monitor_and_clamps_at_150_percent() {
        let work = RECT {
            left: -2400,
            top: 60,
            right: 0,
            bottom: 1660,
        };
        for (scale, width, height) in [(1., 1200, 780), (1.5, 1800, 1170)] {
            let r = centred_rect_for(work, scale, ToolKind::Onboarding);
            assert_eq!((r.right - r.left, r.bottom - r.top), (width, height));
            assert_eq!(
                (r.left, r.top),
                (
                    work.left + (2400 - width) / 2,
                    work.top + (1600 - height) / 2
                )
            );
        }
        let small = RECT {
            left: -900,
            top: 70,
            right: -100,
            bottom: 670,
        };
        assert_eq!(centred_rect_for(small, 1.5, ToolKind::Onboarding), small);
    }

    #[test]
    fn settings_default_placement_is_1000_by_760_dip_and_clamps_to_work_area() {
        let work = RECT {
            left: -2200,
            top: 50,
            right: 0,
            bottom: 1750,
        };
        for scale in [1., 1.5, 2.] {
            let r = centred_rect_for(work, scale, ToolKind::Settings);
            let width = (1000. * scale) as i32;
            let height = (760. * scale) as i32;
            assert_eq!((r.right - r.left, r.bottom - r.top), (width, height));
            assert_eq!(r.left, work.left + (2200 - width) / 2);
            assert_eq!(r.top, work.top + (1700 - height) / 2);
            let small = RECT {
                left: -400,
                top: 60,
                right: 0,
                bottom: 400,
            };
            let actual = centred_rect_for(small, scale, ToolKind::Settings);
            assert_eq!(
                (actual.left, actual.top, actual.right, actual.bottom),
                (small.left, small.top, small.right, small.bottom)
            );
        }
    }

    #[test]
    fn default_placement_centres_and_clamps_at_each_dpi() {
        let work = RECT {
            left: -1800,
            top: 48,
            right: 0,
            bottom: 1248,
        };
        for (dpi, width, height) in [(96, 900, 640), (144, 1350, 960), (192, 1800, 1200)] {
            let r = centred_rect(work, dpi as f64 / 96.0);
            assert_eq!(r.right - r.left, width);
            assert_eq!(r.bottom - r.top, height);
            assert_eq!(r.left, work.left + (1800 - width) / 2);
            assert_eq!(r.top, work.top + (1200 - height) / 2);
            let small = RECT {
                right: -1100,
                bottom: 500,
                ..work
            };
            assert_eq!(centred_rect(small, dpi as f64 / 96.0), small);
        }
    }

    #[test]
    fn tool_shortcuts_close_refresh_or_stay_inert() {
        for key in ["Esc", "Ctrl+W", "Alt+Left"] {
            assert_eq!(
                tool_key(
                    key.parse().unwrap(),
                    crate::command::ShortcutIndex::new(
                        &crate::command::Bindings::default(),
                        |_, _, _| {}
                    )
                    .resolve(key.parse().unwrap(), 0)
                    .map(|e| &e.command)
                ),
                ToolKey::Close
            );
        }
        assert_eq!(
            tool_key("F5".parse().unwrap(), Some(&Command::Refresh)),
            ToolKey::Refresh
        );
        for key in ["Ctrl+T", "Ctrl+N", "Ctrl+Tab", "F11", "Ctrl+L", "Alt+Down"] {
            assert_eq!(
                tool_key(
                    key.parse().unwrap(),
                    crate::command::ShortcutIndex::new(
                        &crate::command::Bindings::default(),
                        |_, _, _| {}
                    )
                    .resolve(key.parse().unwrap(), 0)
                    .map(|e| &e.command)
                ),
                ToolKey::Inert
            );
        }
        assert_eq!(tool_key("Enter".parse().unwrap(), None), ToolKey::Page);
    }

    #[test]
    fn log_tool_layout_uses_the_entire_area_below_the_caption() {
        for dpi in [96, 144, 192] {
            let mut ui = Demo::new((900, 640), dpi);
            ui.set_tool_window();
            ui.resize((900, 640), dpi);
            for id in [
                ui.sidebar,
                ui.splitter,
                ui.command_bar,
                ui.toolbar,
                ui.path,
                ui.status,
            ] {
                assert!(ui.rects.get(id).is_none());
            }
            let r = ui.rects.get(ui.content).unwrap();
            let caption = caption_geometry(900, 640, dpi, 0);
            assert_eq!(hit_test(&caption, 80, r.top / 2, false, &[]), Hit::Caption);
            assert_eq!(
                (r.left, r.top, r.right, r.bottom),
                (0, 40 * dpi as i32 / 96, 900, 640)
            );
        }
    }
}
