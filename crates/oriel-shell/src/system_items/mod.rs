//! What the search window finds besides files: programs, the control panel and the pages of
//! Windows Settings.
//!
//! Reading these lists can take seconds, because some programs register themselves badly.
//! Call each `list` on a thread of its own that has not used COM yet.

mod control_panel;
mod programs;
mod settings_pages;
mod windows_settings;

pub use control_panel::ControlPanelItem;
pub use programs::{Program, Programs};
pub use windows_settings::WindowsSetting;

use crate::{
    native::{self, Apartment},
    recycle::native::{children, display, id_bytes, next},
    ui_language::SystemUiLanguage,
    IconBitmap,
};
use std::sync::Arc;
use windows::{
    core::{Interface, Result},
    Win32::{
        Foundation::{E_FAIL, SIZE},
        Graphics::{
            Gdi::{DeleteObject, HBITMAP, HPALETTE},
            Imaging::{IWICBitmapSource, IWICImagingFactory, WICBitmapUsePremultipliedAlpha},
        },
        UI::Shell::{
            Common::ITEMIDLIST, IShellItem, IShellItemImageFactory, SHCreateItemFromIDList, SIGDN,
            SIIGBF_ICONONLY,
        },
    },
};

pub fn programs() -> Result<Programs> {
    on_shell_thread(programs::list)
}

pub fn control_panel() -> Result<Vec<ControlPanelItem>> {
    on_shell_thread(control_panel::list)
}

pub fn windows_settings() -> Result<Vec<WindowsSetting>> {
    on_shell_thread(windows_settings::list)
}

/// The names come in the language of Windows, like in the start menu.
fn on_shell_thread<T>(list: fn() -> Result<T>) -> Result<T> {
    let _apartment = Apartment::initialize()?;
    let _language = SystemUiLanguage::enter();
    list()
}

/// How Windows itself names an item. Unlike a path it also works for programs from the
/// Store and for tasks of the control panel.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ItemId(Arc<[u8]>);

impl std::fmt::Debug for ItemId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ItemId({} bytes)", self.0.len())
    }
}

impl ItemId {
    fn of(item: &IShellItem) -> Result<Self> {
        id_bytes(item).map(Self)
    }

    /// The desktop, for tests that need any item at all.
    #[doc(hidden)]
    pub fn desktop_for_test() -> Self {
        const NO_PARTS: [u8; 2] = [0, 0];
        Self(Arc::new(NO_PARTS))
    }

    pub(crate) fn as_ptr(&self) -> *const ITEMIDLIST {
        self.0.as_ptr().cast()
    }

    /// The icon of the item in this size, on a thread with an initialized apartment.
    pub(crate) fn icon(&self, wic: &IWICImagingFactory, pixels: u32) -> Result<IconBitmap> {
        let side = i32::try_from(pixels).map_err(|_| E_FAIL)?;
        // SAFETY: the bytes are a complete ID list that Windows made, and they outlive the
        // call. The bitmap is owned by the guard at once.
        let bitmap = unsafe {
            let item: IShellItemImageFactory = SHCreateItemFromIDList(self.as_ptr())?;
            Bitmap(item.GetImage(SIZE { cx: side, cy: side }, SIIGBF_ICONONLY)?)
        };
        // SAFETY: the bitmap lives until its pixels have been copied below.
        let source = unsafe {
            wic.CreateBitmapFromHBITMAP(
                bitmap.0,
                HPALETTE::default(),
                WICBitmapUsePremultipliedAlpha,
            )?
        };
        let source: IWICBitmapSource = source.cast()?;
        let mut image = native::premultiplied(wic, &source)?;
        if native::image_size(&image)? != [pixels, pixels] {
            image = native::scaled_down(wic, &image, [pixels, pixels])?;
        }
        native::copy_bitmap(&image)
    }
}

struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: this guard is the only owner, and the bitmap is in no device context.
        let _ = unsafe { DeleteObject(self.0) };
    }
}

/// Goes through a folder of the Shell. An item that cannot be read is left out, because it
/// says nothing about the others.
fn read_items<T>(folder: &IShellItem, read: impl Fn(&IShellItem) -> Option<T>) -> Result<Vec<T>> {
    let items = children(folder)?;
    let mut found = Vec::new();
    while let Some(item) = next(&items)? {
        found.extend(read(&item));
    }
    Ok(found)
}

/// `None` also for an empty text: nobody could find an item without a name.
fn text_of(item: &IShellItem, kind: SIGDN) -> Option<String> {
    let text = display(item, kind)
        .ok()?
        .to_string_lossy()
        .trim()
        .to_owned();
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many of these have an icon that can be seen.
    fn with_icon(items: &[ItemId], pixels: u32) -> usize {
        let _apartment = Apartment::initialize().unwrap();
        let wic = native::wic_factory().unwrap();
        let is_visible = |item: &&ItemId| {
            item.icon(&wic, pixels).is_ok_and(|icon| {
                assert_eq!([icon.width, icon.height], [pixels, pixels]);
                icon.pixels.iter().any(|&byte| byte != 0)
            })
        };
        items.iter().filter(is_visible).count()
    }

    #[test]
    #[ignore = "reads the icons of this computer"]
    fn programs_and_tasks_of_the_control_panel_have_icons() {
        let started = std::time::Instant::now();
        let programs = std::thread::spawn(programs).join().unwrap().unwrap();
        let tasks = std::thread::spawn(control_panel).join().unwrap().unwrap();
        let programs = programs.programs.into_iter().map(|program| program.item);
        let items: Vec<_> = programs.chain(tasks.into_iter().map(|t| t.item)).collect();
        let listed = started.elapsed();
        for pixels in [16, 24, 48] {
            let visible = with_icon(&items, pixels);
            println!("{visible} of {} at {pixels} pixels", items.len());
            assert!(visible * 100 >= items.len() * 95);
        }
        println!("{} ms", (started.elapsed() - listed).as_millis());
    }
}
