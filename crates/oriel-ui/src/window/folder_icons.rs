//! The icons the user chose for folders, drives and network places, ready to
//! be drawn in every window.
//!
//! Looking up and drawing happen on the UI threads and read memory only. One
//! worker thread reads and writes the files and makes the bitmaps. It is not
//! the thread of the color labels: that one reads `desktop.ini` files, so a
//! disconnected drive can hold it up, and a new icon has to show at once.
mod bitmaps;
#[cfg(not(feature = "release"))]
pub(super) mod test_hook;

use super::{hub, platform, with_app, HWND, WM_APP};
use crate::{pane::toast::ToastKind, theme, views::image::icon_placement};
use bitmaps::{Bitmaps, Picture};
use oriel_core::{
    catalogue::{self, Key},
    folder_icons::{presets, FolderIcon, FolderIconStore},
    paths::AppPaths,
    tags::FolderTagColor,
};
use oriel_render::{emoji_bitmap, Frame, LoadedIconFont};
use oriel_shell::{
    icon_files::{IconFile, IconRenderer},
    IconBitmap,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, LazyLock, Mutex, MutexGuard, OnceLock,
    },
    time::{Duration, Instant},
};

/// Every window has to be drawn again.
pub(super) const WM_FOLDER_ICONS: u32 = WM_APP + 104;
/// Larger places show the picture in this size, in their middle.
const MAX_SIDE: u32 = 512;
/// Any size shows whether Windows has a picture for an emoji.
const TEST_SIDE: u32 = 32;
const ERROR_TIME: Option<Duration> = Some(Duration::from_secs(5));

pub(crate) enum Change {
    Icon(FolderIcon),
    /// One of the icons in an `.ico`, `.exe` or `.dll` file.
    FileIcon {
        file: PathBuf,
        index: usize,
    },
    /// Back to the icon these places have without OrielFolder.
    Usual,
}

enum Job {
    Change {
        window: isize,
        paths: Vec<PathBuf>,
        change: Change,
    },
    Move(Vec<(PathBuf, PathBuf)>),
    MakeBitmap(FolderIcon, u32),
    LoadPresetFont,
}

struct Service {
    jobs: mpsc::Sender<Job>,
    /// Empty until the worker has read the file.
    store: Arc<OnceLock<Arc<FolderIconStore>>>,
}

static SERVICE: Mutex<Option<Service>> = Mutex::new(None);
/// Most people never change an icon, and then drawing a list costs nothing extra.
static ANY: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static BITMAPS: LazyLock<Mutex<Bitmaps>> = LazyLock::new(Mutex::default);
static PRESET_FONT: OnceLock<Option<LoadedIconFont>> = OnceLock::new();
/// Changes that failed, with the window in which the user asked for them.
static ERRORS: Mutex<Vec<(isize, String)>> = Mutex::new(Vec::new());

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Does nothing if it is already running.
pub(super) fn start(paths: &AppPaths) -> io::Result<()> {
    let mut service = lock(&SERVICE);
    if service.is_some() {
        return Ok(());
    }
    let (jobs, waiting) = mpsc::channel();
    let store = Arc::new(OnceLock::new());
    let published = store.clone();
    let (file, images) = (paths.folder_icons(), paths.folder_icon_images());
    std::thread::Builder::new()
        .name("oriel-folder-icons".into())
        .spawn(move || Worker::load(file, images, &published).work(&waiting))?;
    *service = Some(Service { jobs, store });
    Ok(())
}

/// Waits for a change that is being written.
pub(super) fn stop() {
    let service = lock(&SERVICE).take();
    if let Some(store) = service.and_then(|service| service.store.get().cloned()) {
        store.close();
    }
    lock(&BITMAPS).clear();
}

fn submit(job: Job) {
    if let Some(service) = lock(&SERVICE).as_ref() {
        // Fails only if the worker is gone, and with it everything to do.
        let _ = service.jobs.send(job);
    }
}

fn store() -> Option<Arc<FolderIconStore>> {
    lock(&SERVICE).as_ref()?.store.get().cloned()
}

/// Shows the new icon in every window as soon as it is saved.
pub(crate) fn change(hwnd: HWND, paths: Vec<PathBuf>, change: Change) {
    submit(Job::Change {
        window: hwnd.0 as isize,
        paths,
        change,
    });
}

/// Presets can be drawn as soon as the windows are drawn again.
pub(super) fn load_preset_font() {
    submit(Job::LoadPresetFont);
}

/// Lets the icons follow folders that were moved or renamed.
pub(crate) fn relocate_paths(pairs: Vec<(PathBuf, PathBuf)>) {
    submit(Job::Move(pairs));
}

/// The main windows' answer to `WM_FOLDER_ICONS`.
pub(super) fn changed(hwnd: HWND) {
    let shown = with_app(|app| {
        for error in take_errors(hwnd) {
            if let Some(picker) = app.icon_picker.as_deref_mut() {
                picker.show_error(error);
            } else {
                app.with_pane(|pane, ctx| pane.toast(ctx, error, ToastKind::Error, ERROR_TIME));
            }
        }
        super::changed(app, true);
        super::record(&app.diag, "folder_icons_shown", &[]);
    });
    if shown.is_none() {
        // The window is busy, for example with a dialog of its own.
        let _ = platform::post(hwnd, WM_FOLDER_ICONS);
    }
}

/// Why changes this window asked for were not saved.
fn take_errors(hwnd: HWND) -> Vec<String> {
    let window = hwnd.0 as isize;
    let mut errors = lock(&ERRORS);
    let own = errors.extract_if(.., |(asked_by, _)| *asked_by == window);
    own.map(|(_, error)| error).collect()
}

/// Different after every change of what `draw` shows.
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

/// False if nobody has to look for an icon.
pub(crate) fn any() -> bool {
    ANY.load(Ordering::Acquire)
}

pub(crate) fn icon_of(path: &Path) -> Option<FolderIcon> {
    if !any() {
        return None;
    }
    store()?.icon_of(path)
}

/// Draws the icon the user chose for this place. The result is the rectangle
/// it takes, or `None` if the caller has to draw the usual icon.
pub(crate) fn draw(
    frame: &Frame<'_>,
    path: &Path,
    rect: [f32; 4],
    ink: u32,
    opacity: f32,
) -> Option<[f32; 4]> {
    draw_icon(frame, &icon_of(path)?, rect, ink, opacity)
}

/// `ink` is the color of the text beside it, for high contrast.
pub(crate) fn draw_icon(
    frame: &Frame<'_>,
    icon: &FolderIcon,
    rect: [f32; 4],
    ink: u32,
    opacity: f32,
) -> Option<[f32; 4]> {
    match icon {
        FolderIcon::Preset(preset, color) => {
            let font = PRESET_FONT.get()?.as_ref()?;
            let color = preset_color(*color, ink);
            let size = shorter_side(rect);
            let drawn = frame.icon_glyph(font, preset.glyph, size, rect, color, opacity);
            drawn.then_some(rect)
        }
        FolderIcon::Emoji(_) | FolderIcon::Image(_) => draw_bitmap(frame, icon, rect, opacity),
    }
}

fn preset_color(color: FolderTagColor, ink: u32) -> u32 {
    let palette = theme::palette();
    if palette.is_high_contrast {
        ink
    } else if color == FolderTagColor::None {
        palette.tab_folder_icon.rgb
    } else {
        color.rgb()
    }
}

fn draw_bitmap(
    frame: &Frame<'_>,
    icon: &FolderIcon,
    rect: [f32; 4],
    opacity: f32,
) -> Option<[f32; 4]> {
    let scale = frame.dpi_scale();
    let side = ((shorter_side(rect) * scale).round() as u32).clamp(1, MAX_SIDE);
    let request = || submit(Job::MakeBitmap(icon.clone(), side));
    let picture = lock(&BITMAPS).get(icon, side, request);
    match picture {
        // Empty for a frame or two; the usual icon would flash there.
        Picture::Waiting => Some(rect),
        Picture::Failed => None,
        Picture::Ready(bitmap) => {
            let [width, height] = [bitmap.width, bitmap.height];
            let target = sharp_placement(rect, [width, height], scale);
            // If it does not fit into this frame any more, the next one has it.
            let _ = frame.bitmap(
                target,
                width,
                height,
                bitmap.stride,
                &bitmap.pixels,
                opacity,
            );
            Some(target)
        }
    }
}

/// In the middle of `rect`, but with every pixel of the picture on exactly one
/// pixel of the screen. At a scale of 150%, half a pixel off is common, and the
/// picture would look blurred.
pub(super) fn sharp_placement(rect: [f32; 4], size: [u32; 2], scale: f32) -> [f32; 4] {
    let [left, top, right, bottom] = icon_placement(rect, size, scale);
    let whole = |edge: f32| (edge * scale).round() / scale;
    let (x, y) = (whole(left), whole(top));
    [x, y, x + right - left, y + bottom - top]
}

fn shorter_side([left, top, right, bottom]: [f32; 4]) -> f32 {
    (right - left).min(bottom - top)
}

/// A square of this size in the middle of `rect`.
pub(crate) fn centered(rect: [f32; 4], size: f32) -> [f32; 4] {
    let left = (rect[0] + rect[2] - size) * 0.5;
    let top = (rect[1] + rect[3] - size) * 0.5;
    [left, top, left + size, top + size]
}

struct Worker {
    store: Arc<FolderIconStore>,
    /// Made for the first icon that comes from a file.
    renderer: Option<IconRenderer>,
}

impl Worker {
    fn load(file: PathBuf, images: PathBuf, published: &OnceLock<Arc<FolderIconStore>>) -> Self {
        let start = Instant::now();
        let worker = Self {
            store: Arc::new(FolderIconStore::load(file, images)),
            renderer: None,
        };
        let _ = published.set(worker.store.clone());
        report("folder_icons_load", start, worker.store.load_error());
        if !worker.store.is_empty() {
            worker.icons_changed();
            show_changes();
        }
        worker
    }

    /// Ends when the service is stopped. Everything that waits is done before
    /// the windows are drawn again, so a folder full of icons takes one redraw.
    fn work(mut self, jobs: &mpsc::Receiver<Job>) {
        while let Ok(first) = jobs.recv() {
            let mut redraw = false;
            for job in std::iter::once(first).chain(jobs.try_iter()) {
                redraw |= self.run(job);
            }
            if redraw {
                show_changes();
            }
        }
    }

    /// Returns whether the windows have something new to show.
    fn run(&mut self, job: Job) -> bool {
        match job {
            Job::Change {
                window,
                paths,
                change,
            } => {
                if let Err(error) = self.change(&paths, change) {
                    lock(&ERRORS).push((window, error));
                }
                true
            }
            Job::Move(pairs) => {
                let start = Instant::now();
                let moved = self.store.move_paths(&pairs);
                match moved {
                    Ok(false) => return false,
                    Ok(true) => report("folder_icons_move", start, None),
                    Err(error) => report("folder_icons_move", start, Some(error)),
                }
                self.icons_changed();
                true
            }
            Job::MakeBitmap(icon, side) => {
                let bitmap = self.bitmap(&icon, side).ok();
                lock(&BITMAPS).add(icon, side, bitmap);
                true
            }
            Job::LoadPresetFont => {
                PRESET_FONT.get_or_init(read_preset_font);
                true
            }
        }
    }

    fn change(&self, paths: &[PathBuf], change: Change) -> Result<(), String> {
        let start = Instant::now();
        if let Change::Icon(FolderIcon::Emoji(emoji)) = &change {
            if emoji_bitmap(emoji.as_str(), TEST_SIDE).is_err() {
                return Err(catalogue::current(Key::Icon_NoEmoji).into());
            }
        }
        let saved = self.save(paths, change);
        self.icons_changed();
        report("folder_icons_write", start, saved.clone().err());
        saved.map_err(|error| catalogue::format_current(Key::Icon_NotSaved, &[&error]))
    }

    fn save(&self, paths: &[PathBuf], change: Change) -> Result<(), String> {
        match change {
            Change::Icon(icon) => self.store.set_icon(paths, &icon),
            Change::FileIcon { file, index } => {
                let ico = IconFile::open(&file).and_then(|file| file.ico(index));
                let ico = ico.map_err(|error| error.to_string())?;
                self.store.set_image(paths, &ico)
            }
            Change::Usual => self.store.reset(paths).map(|_| ()),
        }
    }

    fn icons_changed(&self) {
        let any = !self.store.is_empty();
        if any {
            // Ready before anything asks for a preset, so none is ever late.
            PRESET_FONT.get_or_init(read_preset_font);
        }
        ANY.store(any, Ordering::Release);
        lock(&BITMAPS).retry_failed();
    }

    fn bitmap(&mut self, icon: &FolderIcon, side: u32) -> io::Result<IconBitmap> {
        match icon {
            FolderIcon::Preset(..) => Err(io::ErrorKind::Unsupported.into()),
            FolderIcon::Emoji(emoji) => {
                let pixels = emoji_bitmap(emoji.as_str(), side)?;
                Ok(IconBitmap {
                    width: side,
                    height: side,
                    stride: side * 4,
                    pixels: pixels.into(),
                })
            }
            FolderIcon::Image(name) => {
                let ico = fs::read(self.store.image_path(name))?;
                if self.renderer.is_none() {
                    self.renderer = Some(IconRenderer::new()?);
                }
                let renderer = self.renderer.as_ref().ok_or(io::ErrorKind::Other)?;
                renderer.render(&ico, side)
            }
        }
    }
}

fn read_preset_font() -> Option<LoadedIconFont> {
    let glyphs = presets::PRESETS.each_ref().map(|preset| preset.glyph);
    let font = LoadedIconFont::load_glyphs(presets::FONT, &glyphs);
    if let Err(error) = &font {
        let error = error.to_string();
        hub::hub_event(
            "appearance_asset_error",
            &[("asset", "folder icons"), ("error", &error)],
        );
    }
    font.ok()
}

fn show_changes() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
    hub::folder_icons_changed();
}

fn report(event: &'static str, start: Instant, error: Option<String>) {
    let ms = format!("{:.3}", start.elapsed().as_secs_f64() * 1000.);
    let error = error.unwrap_or_default();
    hub::hub_event(event, &[("ms", &ms), ("error", &error)]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_lie_on_whole_pixels_at_every_scale() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let side = (16.0_f32 * scale).round() as u32;
            for left in [15.0, 23.3, 40.5] {
                let rect = [left, 7.0, left + 16.0, 23.0];
                let placed = sharp_placement(rect, [side, side], scale);
                for (edge, asked) in placed.into_iter().zip(rect) {
                    let pixels = edge * scale;
                    assert!((pixels - pixels.round()).abs() < 0.01, "{scale} {placed:?}");
                    assert!((pixels - asked * scale).abs() <= 1.01, "{scale} {placed:?}");
                }
            }
        }
    }
}
