//! Delayed loading and localized content-state policy; times are monotonic ms.
use oriel_fs::ErrorKind;
#[derive(Default)]
pub struct SyncReport {
    pub entries: usize,
    pub added: usize,
    pub removed: usize,
    pub renamed: usize,
}
use crate::{strings::Strings, theme};
use oriel_render::{Frame, TextEngine, TextLayout, TextStyle};
#[derive(Default)]
pub struct Panel {
    pub error: Option<ErrorKind>,
    detail: Option<String>,
    pub(crate) remote_error: bool,
    pub loading: bool,
    pub phase: f32,
    pub filter_empty: bool,
    shown: Option<(Page, [u32; 4], bool, bool, u64)>,
    rect: [f32; 4],
    text: Option<TextLayout>,
    icon: Option<TextLayout>,
    retry: Option<TextLayout>,
    pub hovered: bool,
    pub pressed: bool,
}
impl Panel {
    pub(crate) fn relocalize(&mut self, old: &Strings, strings: &Strings) {
        if let Some(kind) = self.error {
            if self.detail.as_deref() == Some(old.folder_error(kind)) {
                self.detail = Some(strings.folder_error(kind).into());
            }
        }
        self.shown = None;
    }
    pub(crate) fn set_detail(&mut self, detail: Option<&str>, remote: bool) {
        if self.detail.as_deref() != detail || self.remote_error != remote {
            self.detail = detail.map(str::to_owned);
            self.remote_error = remote;
            self.shown = None;
        }
    }
    fn error_glyph(&self, kind: ErrorKind) -> u16 {
        // FTP/SFTP can report the same AccessDenied and FolderNotFound as local paths.
        if self.remote_error {
            NETWORK_ERROR_ICON
        } else {
            error_icon(kind)
        }
    }
    pub fn empty_message(&self, strings: &Strings) -> &'static str {
        if self.filter_empty {
            strings.filter_empty
        } else {
            strings.empty
        }
    }
    pub fn page(&self, count: usize) -> Page {
        page(self.loading, self.error, count)
    }
    pub fn prepare(
        &mut self,
        engine: &TextEngine,
        rect: [f32; 4],
        count: usize,
        strings: &Strings,
        icons_ready: bool,
    ) -> windows::core::Result<()> {
        let page = self.page(count);
        let key = (
            page,
            rect.map(f32::to_bits),
            icons_ready,
            self.filter_empty,
            engine.font_generation,
        );
        if self.shown == Some(key) {
            return Ok(());
        }
        self.rect = rect;
        self.icon = None;
        self.text = None;
        self.retry = None;
        let width = (rect[2] - rect[0] - 24.0).clamp(
            1.0,
            if matches!(page, Page::Error(_)) {
                200.0
            } else {
                360.0
            },
        );
        let text = match page {
            Page::Rows => None,
            Page::Empty => Some(self.empty_message(strings)),
            Page::Loading => Some(strings.loading),
            Page::Error(kind) => Some(
                self.detail
                    .as_deref()
                    .unwrap_or_else(|| strings.folder_error(kind)),
            ),
        };
        if let Some(text) = text {
            self.text = Some(engine.layout(
                &text.encode_utf16().collect::<Vec<_>>(),
                width,
                60.0,
                TextStyle::Message,
                false,
            )?);
        }
        if icons_ready {
            let icon = match page {
                Page::Empty => Some((0xE8B7, TextStyle::EmptyIcon)),
                Page::Error(kind) => Some((self.error_glyph(kind), TextStyle::ErrorIcon)),
                _ => None,
            };
            if let Some((glyph, style)) = icon {
                self.icon = Some(engine.layout(&[glyph], 32.0, 32.0, style, false)?);
            }
        }
        if matches!(page, Page::Error(_)) {
            self.retry = Some(engine.layout_sized(
                &strings.retry.encode_utf16().collect::<Vec<_>>(),
                80.0,
                28.0,
                TextStyle::Message,
                false,
                Some(11.0),
            )?);
        }
        self.shown = Some(key);
        Ok(())
    }
    pub fn retry_rect(&self) -> [f32; 4] {
        let x = (self.rect[0] + self.rect[2]) * 0.5;
        [
            x - 40.0,
            self.rect[1] + 110.0,
            x + 40.0,
            self.rect[1] + 138.0,
        ]
    }
    pub fn hit_retry(&self, x: f32, y: f32) -> bool {
        self.error.is_some()
            && !self.loading
            && crate::views::scroll::contains(self.rect, x, y)
            && crate::views::scroll::contains(self.retry_rect(), x, y)
    }
    pub fn draw(&self, frame: &Frame<'_>, focus: bool) {
        self.draw_at(frame, focus, [0.0, 0.0]);
    }
    pub(crate) fn draw_at(&self, frame: &Frame<'_>, focus: bool, offset: [f32; 2]) {
        let Some((page, ..)) = self.shown else {
            return;
        };
        if page == Page::Rows {
            return;
        }
        let x = (self.rect[0] + self.rect[2]) * 0.5 + offset[0];
        let top = self.rect[1] + 20.0 + offset[1];
        let opacity = if theme::palette().is_high_contrast {
            1.0
        } else {
            match page {
                Page::Empty => 0.5,
                Page::Error(_) => 0.7,
                _ => 1.0,
            }
        };
        if page == Page::Loading {
            frame.spinner(
                [x, top + 16.0],
                self.phase,
                crate::theme::palette().accent.rgb,
            );
        }
        if let Some(icon) = &self.icon {
            frame.text_layout(
                icon,
                [x - 16.0, top, x + 16.0, top + 32.0],
                if matches!(page, Page::Error(_)) && !theme::palette().is_high_contrast {
                    crate::theme::badges::WARNING
                } else {
                    crate::theme::palette().text_secondary.rgb
                },
                opacity,
            );
        }
        if let Some(text) = &self.text {
            let w = (self.rect[2] - self.rect[0] - 24.0).clamp(
                1.0,
                if matches!(page, Page::Error(_)) {
                    200.0
                } else {
                    360.0
                },
            );
            frame.text_layout(
                text,
                [x - w * 0.5, top + 34.0, x + w * 0.5, top + 94.0],
                crate::theme::palette().text_secondary.rgb,
                opacity,
            );
        }
        if let Some(retry) = &self.retry {
            let mut r = self.retry_rect();
            for (i, v) in r.iter_mut().enumerate() {
                *v += offset[i % 2];
            }
            let controls = theme::palette().controls();
            frame.text_layout(
                retry,
                r,
                if self.pressed {
                    controls.hyperlink_pressed.rgb
                } else if self.hovered {
                    controls.hyperlink_hover.rgb
                } else {
                    controls.hyperlink.rgb
                },
                opacity,
            );
            if focus {
                frame.rounded_outline(
                    [r[0] + 2.0, r[1] + 2.0, r[2] - 2.0, r[3] - 2.0],
                    crate::theme::metrics::ROW_RADIUS,
                    1.,
                    theme::palette().focus_visual,
                );
            }
        }
    }
}

pub(super) const LOADING_RADIANS_PER_MS: f32 = 0.006;
const GPU_LOADING_INTERVAL_MS: u32 = 20;
// At 0.006 rad/ms the 12-dot spinner moves one dot in ~87 ms. Avoid extra
// BindDC/EndDraw work on the UI thread while using the software target.
const SOFTWARE_LOADING_INTERVAL_MS: u32 = 90;

pub(super) fn loading_interval_ms(is_gpu: bool) -> u32 {
    if is_gpu {
        GPU_LOADING_INTERVAL_MS
    } else {
        SOFTWARE_LOADING_INTERVAL_MS
    }
}

#[derive(Default)]
pub struct Delay {
    since: Option<u64>,
}
impl Delay {
    /// Refresh keeps a displayed listing usable; Retry has no listing to retain.
    pub fn request(
        &mut self,
        kind: super::navigation::NavigationKind,
        shown_listing: bool,
        now: u64,
    ) {
        if kind == super::navigation::NavigationKind::Refresh && shown_listing {
            self.finish();
        } else {
            self.begin(now);
        }
    }
    pub fn begin(&mut self, now: u64) {
        self.since = Some(now);
    }
    pub fn finish(&mut self) {
        self.since = None;
    }
    pub fn visible(&self, now: u64) -> bool {
        self.since
            .is_some_and(|start| now.saturating_sub(start) >= 150)
    }
    pub fn waiting(&self) -> bool {
        self.since.is_some()
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Rows,
    Empty,
    Loading,
    Error(ErrorKind),
}
pub fn page(loading: bool, error: Option<ErrorKind>, count: usize) -> Page {
    if loading {
        Page::Loading
    } else if let Some(error) = error {
        Page::Error(error)
    } else if count == 0 {
        Page::Empty
    } else {
        Page::Rows
    }
}
const NETWORK_ERROR_ICON: u16 = 0xE871;

pub fn error_icon(kind: ErrorKind) -> u16 {
    use ErrorKind::*;
    match kind {
        AccessDenied => 0xE72E,
        NetworkPathNotFound
        | NetworkDisconnected
        | ServerNoAnswer
        | ConnectionNotFound
        | RemoteNotBuiltYet
        | RemoteAuthentication
        | RemoteKeyNotFound
        | RemoteKeyPassphrase
        | RemoteKeyUnsupported
        | RemoteKeyInvalid
        | RemoteKeyAuthentication
        | RemoteCannotConnect
        | RemoteTimeout
        | RemoteTls
        | RemoteFingerprintChanged
        | RemoteFailed => NETWORK_ERROR_ICON,
        _ => 0xE783,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn software_loading_ticks_cover_a_dot_and_limit_redraws() {
        let interval_ms = loading_interval_ms(false);
        let ms_per_dot = std::f32::consts::TAU / 12.0 / LOADING_RADIANS_PER_MS;
        assert!(
            interval_ms as f32 >= ms_per_dot,
            "{interval_ms} < {ms_per_dot}"
        );
        assert!(1000_u32.div_ceil(interval_ms) <= 12);
    }

    #[test]
    fn gpu_loading_interval_stays_at_20_ms() {
        assert_eq!(loading_interval_ms(true), 20);
    }

    #[test]
    fn stable_panel_rebuilds_message_and_retry_on_font_change() {
        let mut engine = TextEngine::new().unwrap();
        let mut panels = [
            Panel::default(),
            Panel {
                filter_empty: true,
                ..Default::default()
            },
            Panel {
                error: Some(ErrorKind::AccessDenied),
                ..Default::default()
            },
        ];
        let rect = [0., 0., 480., 320.];
        let strings = &crate::strings::EN;
        for panel in &mut panels {
            panel.prepare(&engine, rect, 0, strings, true).unwrap();
            // Mark the cached layouts without relying on font-specific glyph widths.
            panel.text.as_ref().unwrap().set_width(1.).unwrap();
            if panel.error.is_some() {
                panel.retry.as_ref().unwrap().set_width(1.).unwrap();
            }
            panel.prepare(&engine, rect, 0, strings, true).unwrap();
            assert_eq!(panel.text.as_ref().unwrap().max_width(), 1.);
        }

        let plan = oriel_core::fonts::resolve_font_spec(Some("Consolas"), "en-US");
        let config = oriel_render::FontRuntimeConfig::new(plan, "en-US", None, None);
        engine.apply_font_config(&config).unwrap();
        for panel in &mut panels {
            panel.prepare(&engine, rect, 0, strings, true).unwrap();
            assert!(panel.text.as_ref().unwrap().max_width() > 1.);
            if panel.error.is_some() {
                assert!(panel.retry.as_ref().unwrap().max_width() > 1.);
            }
        }
    }

    #[test]
    fn remote_and_network_errors_use_the_network_glyph() {
        use ErrorKind::*;
        for kind in [
            ConnectionNotFound,
            RemoteNotBuiltYet,
            RemoteAuthentication,
            RemoteKeyNotFound,
            RemoteKeyPassphrase,
            RemoteKeyUnsupported,
            RemoteKeyInvalid,
            RemoteKeyAuthentication,
            RemoteCannotConnect,
            RemoteTimeout,
            RemoteTls,
            RemoteFingerprintChanged,
            RemoteFailed,
            NetworkPathNotFound,
            NetworkDisconnected,
            ServerNoAnswer,
        ] {
            assert_eq!(error_icon(kind), 0xE871, "{kind:?}");
        }
        assert_eq!(error_icon(AccessDenied), 0xE72E);
        assert_eq!(error_icon(FolderNotFound), 0xE783);
        assert_eq!(error_icon(LoadFailed), 0xE783);
    }

    #[test]
    fn shared_folder_errors_keep_their_local_glyph_after_remote_navigation() {
        let mut model = crate::pane::model::FolderModel::new(&crate::strings::EN);
        for (kind, local) in [
            (ErrorKind::AccessDenied, 0xE72E),
            (ErrorKind::FolderNotFound, 0xE783),
        ] {
            for root in [
                "ftp://example.test/",
                "ftps://example.test/",
                "sftp://example.test/",
            ] {
                model.root = root.into();
                model.set_folder_error(kind);
                assert_eq!(model.panel.error_glyph(kind), 0xE871, "{root} {kind:?}");
            }
            model.root = r"D:\local".into();
            model.set_folder_error(kind);
            assert_eq!(model.panel.error_glyph(kind), local);
        }
    }
}
