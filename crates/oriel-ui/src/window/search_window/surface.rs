//! What the window is drawn with: its size, colors, fonts and graphics card.

use super::{
    footer::{Footer, FooterAction},
    icons::RowIcons,
    layout::{Layout, Sizes},
    list::List,
    native,
    paint::{Cache, Scene},
    rows::Row,
};
use crate::{
    geometry::Rect,
    window::{appearance, appearance_assets, language, platform::strings},
};
use oriel_core::{settings::Settings, view_mode::Metrics};
use oriel_render::{spawn_gpu_init, DrawError, Frame, Gfx, GpuReceiver, TextEngine};
use oriel_shell::IconSize;
use std::sync::{atomic::AtomicIsize, Arc};
use windows::{
    core::Result,
    Win32::{
        Foundation::HWND,
        Graphics::Gdi::{MonitorFromWindow, HMONITOR, MONITOR_DEFAULTTONEAREST},
    },
};

/// What is on the screen right now.
pub(super) struct Content<'a> {
    pub footer: Footer,
    pub rows: &'a [Row],
    pub cut: Option<&'a std::path::Path>,
    pub list: &'a List,
    pub icons: &'a RowIcons,
    /// Where the mouse is, in device-independent units.
    pub pointer: Option<[f32; 2]>,
    /// Shown instead of the rows.
    pub message: Option<&'a str>,
}

pub(super) struct Surface {
    hwnd: HWND,
    graphics: Gfx,
    gpu: Option<GpuReceiver>,
    text: TextEngine,
    font_generation: u64,
    cache: Cache,
    metrics: Metrics,
    show_extensions: bool,
    /// Windows 10 draws none around the window.
    outline: bool,
    size: [u32; 2],
    dpi: u32,
    pub layout: Layout,
    /// Beside the window, while the user wants to see a preview.
    pub preview_place: Option<Rect>,
}

impl Surface {
    /// Starts without the graphics card, which would make the first opening slow.
    pub fn new(hwnd: HWND) -> Result<Self> {
        let dpi = native::dpi(hwnd);
        // SAFETY: this thread owns the window and releases the graphics in `close`,
        // before it destroys the window.
        let graphics = unsafe { Gfx::new_quick_look(hwnd, dpi) }?;
        let metrics = Metrics::default();
        Ok(Self {
            hwnd,
            graphics,
            gpu: None,
            text: TextEngine::new()?,
            font_generation: 0,
            cache: Cache::default(),
            metrics,
            show_extensions: true,
            outline: !native::round_corners(hwnd),
            size: [0, 0],
            dpi,
            layout: Layout::new([0.0, 0.0], Sizes::new(metrics)),
            preview_place: None,
        })
    }

    pub fn dpi(&self) -> u32 {
        self.dpi
    }

    pub fn follow_settings(&mut self, settings: &Settings, system_changed: bool) -> Result<()> {
        language::initialize(settings);
        language::apply_native();
        if system_changed {
            appearance::refresh(None, None, true);
        }
        appearance::follow_current(self.hwnd);
        appearance::refresh_edits(self.hwnd);
        let assets =
            appearance_assets::prepare_tool(settings, &mut self.text, self.font_generation)?;
        self.font_generation = assets.font_generation;
        self.metrics = appearance_assets::metrics();
        self.show_extensions = settings.get_bool("showFileExtensions").unwrap_or(true);
        self.cache = Cache::default();
        Ok(())
    }

    /// Moves the window to its place on that screen and divides it.
    pub fn place(
        &mut self,
        screen: HMONITOR,
        with_preview: bool,
        position: Option<[f64; 2]>,
    ) -> Result<()> {
        let sizes = Sizes::new(self.metrics);
        self.preview_place = native::place(self.hwnd, screen, sizes, with_preview, position)?;
        let size = native::client_size(self.hwnd);
        self.dpi = native::dpi(self.hwnd);
        self.graphics.set_dpi(self.dpi);
        if self.size != size {
            self.graphics.resize(size[0], size[1])?;
            self.size = size;
        }
        let to_dip = |pixels: u32| pixels as f32 * 96.0 / self.dpi as f32;
        self.layout = Layout::new(size.map(to_dip), sizes);
        self.cache = Cache::default();
        Ok(())
    }

    pub fn in_dip(&self, x: i32, y: i32) -> [f32; 2] {
        [x, y].map(|pixels| pixels as f32 * 96.0 / self.dpi as f32)
    }

    pub fn in_pixels(&self, dip: [f32; 2]) -> [i32; 2] {
        dip.map(|dip| (dip * self.dpi as f32 / 96.0).round() as i32)
    }

    pub fn icon_size(&self) -> IconSize {
        let pixels = self.layout.sizes.icon * self.dpi as f32 / 96.0;
        IconSize::new(pixels.round() as u32)
    }

    pub fn footer_action_at(&mut self, point: [f32; 2], footer: Footer) -> Option<FooterAction> {
        let (engine, metrics) = (&self.text, self.metrics);
        let bar = self.layout.footer;
        let footer = self.cache.footer(engine, bar, metrics, strings(), footer);
        footer.action_at(point)
    }

    /// Prepares the graphics card on another thread. It answers with a message to the
    /// window in `slot`, and `use_graphics_card` goes on.
    pub fn start_graphics_card(&mut self, slot: &Arc<AtomicIsize>) {
        if self.gpu.is_none() {
            self.gpu = spawn_gpu_init(self.screen().0 as isize, slot.clone()).ok();
        }
    }

    /// If the card cannot be used, drawing goes on without it.
    pub fn use_graphics_card(&mut self) {
        let device = self.gpu.as_ref().and_then(|answer| answer.try_recv().ok());
        if let Some(Ok(device)) = device {
            let _ = self.graphics.upgrade(device);
        }
    }

    /// The one that the window is on.
    pub fn screen(&self) -> HMONITOR {
        // SAFETY: a query about this thread's own window.
        unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) }
    }

    /// True if everything is on the screen. Otherwise another frame has to follow.
    pub fn paint(&mut self, content: &Content<'_>) -> Result<bool> {
        if self.draw(content).is_err() {
            // The card was reset or removed. One more try with a new device.
            let screen = self.screen();
            self.graphics.recover(screen)?;
            self.draw(content).map_err(|failure| failure.error)?;
        }
        Ok(!self.graphics.upload_deferred())
    }

    fn draw(&mut self, content: &Content<'_>) -> std::result::Result<(), DrawError> {
        let Content {
            footer,
            rows,
            cut,
            list,
            icons,
            pointer,
            message,
        } = *content;
        let scroll = list.scroll();
        let hover = pointer.and_then(|point| self.layout.row_at(point, scroll, rows.len()));
        let draw_icon = |frame: &Frame<'_>, index, place, ink| icons.draw(frame, index, place, ink);
        let scene = Scene {
            layout: &self.layout,
            footer,
            rows,
            cut,
            selected: list.selected,
            hover,
            pointer,
            scroll,
            scrollbar: list.scrollbar(&self.layout),
            message,
            metrics: self.metrics,
            strings: strings(),
            show_extensions: self.show_extensions,
            outline: self.outline,
            draw_icon: &draw_icon,
        };
        let (text, cache) = (&self.text, &mut self.cache);
        self.graphics
            .draw(|frame| scene.paint(frame, text, cache), false)
    }

    /// Has to happen before the window is destroyed.
    pub fn close(self) {
        self.graphics.shutdown_quick_look(self.gpu);
    }
}
