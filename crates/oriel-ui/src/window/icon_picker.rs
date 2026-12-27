//! The card on which the user picks an icon for folders, drives and network
//! places. A click shows the new icon everywhere at once, and the card stays
//! open until the user closes it.
//!
//! Calls such as `SetFocus` send messages back to this window before they
//! return, so all of them run outside of `with_app`.
mod accessibility;
mod emoji_box;
mod emoji_list;
mod file_icons;
mod keyboard;
mod layout;
mod paint;
mod pointer;
#[cfg(not(feature = "release"))]
pub(super) mod test_hook;

use super::*;
use emoji_list::EMOJI;
use file_icons::FileIcons;
use folder_icons::Change;
use layout::{contains, Layout, Rect as Area};
use oriel_core::{
    catalogue::{self, Key},
    folder_icons::{emoji::Emoji, presets::PRESETS, FolderIcon},
    tags::FolderTagColor,
};
use std::path::PathBuf;
use uia::chrome::Surface;

pub(super) use accessibility::invoke;
pub(super) use emoji_box::{is_change as is_typing, typed};
pub(super) use keyboard::key;
pub(super) use pointer::pointer;

/// What it is about is in its `WPARAM`.
pub(super) const WM_ICON_PICKER: u32 = WM_APP + 105;
/// The text box has to be moved, shown, hidden or focused.
const SYNC: usize = 1;
/// The thread has read more icons from files.
const LOADED: usize = 2;
const TYPED: usize = 3;
/// The user clicked into the text box.
const BOX_FOCUSED: usize = 4;
const CLOSE: usize = 5;
#[cfg(not(feature = "release"))]
const TEST: usize = 6;

/// Files of these kinds contain icons.
const FILE_PATTERNS: &str = "*.ico;*.exe;*.dll";
/// Sides of the icons in the cells.
const ICON_SIDE: f32 = 24.0;

/// In the order they are offered. `None` is the usual color of folders.
const COLORS: [FolderTagColor; 8] = {
    use FolderTagColor::*;
    [None, Red, Orange, Yellow, Green, Blue, Purple, Gray]
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Presets,
    Emoji,
    Files,
}

impl Page {
    const ALL: [Self; 3] = [Self::Presets, Self::Emoji, Self::Files];
}

/// Everything on the card that can be clicked or focused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spot {
    Page(Page),
    /// An index into `COLORS`.
    Color(usize),
    EmojiBox,
    Browse,
    Cell(usize),
    Usual,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pressed {
    Spot(Spot),
    /// The scroll bar, this far below the top of its thumb.
    Thumb(f32),
}

/// The icon the places have at the moment.
#[derive(Default)]
struct Current {
    /// `None` if it is the usual one, or if they have different ones.
    icon: Option<FolderIcon>,
    /// The user chose an icon for at least one of them.
    is_changed: bool,
    /// Which state of `folder_icons` this is.
    generation: u64,
}

pub(super) struct Picker {
    window: HWND,
    places: Vec<PathBuf>,
    current: Current,
    page: Page,
    /// The color of the presets.
    color: FolderTagColor,
    focus: Spot,
    /// Only people who use the keyboard need to see where the focus is.
    shows_focus: bool,
    hover: Option<Spot>,
    pressed: Option<Pressed>,
    scroll: f32,
    /// The next frame scrolls to the current icon.
    reveals_current: bool,
    layout: Layout,
    texts: Option<paint::Texts>,
    emoji_box: Option<edit::EditHost>,
    box_state: emoji_box::BoxState,
    file_icons: Option<FileIcons>,
    picked_file: Option<PathBuf>,
    /// The number of icons in the file the user just picked is not known yet.
    awaits_file: bool,
    /// Why the last thing the user did had no effect.
    error: Option<String>,
}

impl Picker {
    fn new(window: HWND, places: Vec<PathBuf>) -> Self {
        let mut picker = Self {
            window,
            places,
            current: Current::default(),
            page: Page::Presets,
            color: FolderTagColor::None,
            focus: Spot::Cell(0),
            shows_focus: false,
            hover: None,
            pressed: None,
            scroll: 0.0,
            reveals_current: false,
            layout: Layout::default(),
            texts: None,
            emoji_box: None,
            box_state: emoji_box::BoxState::default(),
            file_icons: None,
            picked_file: None,
            awaits_file: false,
            error: None,
        };
        picker.read_current();
        let page = match picker.current.icon {
            Some(FolderIcon::Preset(_, color)) => {
                picker.color = color;
                Page::Presets
            }
            Some(FolderIcon::Emoji(_)) => Page::Emoji,
            Some(FolderIcon::Image(_)) => Page::Files,
            None => Page::Presets,
        };
        picker.show_page(page);
        picker
    }

    fn read_current(&mut self) {
        // First, so that a change in the meantime is noticed the next time.
        let generation = folder_icons::generation();
        let mut icons = self.places.iter().map(|path| folder_icons::icon_of(path));
        let first = icons.next().flatten();
        let (mut is_same, mut is_changed) = (true, first.is_some());
        for icon in icons {
            is_same &= icon == first;
            is_changed |= icon.is_some();
        }
        self.current = Current {
            icon: first.filter(|_| is_same),
            is_changed,
            generation,
        };
        if self.focus == Spot::Usual && !is_changed {
            // The button is gone.
            self.focus = Spot::Close;
        }
    }

    fn cell_count(&self) -> usize {
        match self.page {
            Page::Presets => PRESETS.len(),
            Page::Emoji => EMOJI.len(),
            Page::Files => self
                .file_icons
                .as_ref()
                .map_or(0, |files| files.icons.len()),
        }
    }

    /// The cell with the icon the places have at the moment.
    fn current_cell(&self) -> Option<usize> {
        match (self.page, self.current.icon.as_ref()?) {
            (Page::Presets, FolderIcon::Preset(current, _)) => {
                PRESETS.iter().position(|preset| preset == *current)
            }
            (Page::Emoji, FolderIcon::Emoji(current)) => {
                EMOJI.iter().position(|emoji| *emoji == current.as_str())
            }
            // A saved image does not tell which file it came from, so only the
            // one that was clicked since the card was opened is known.
            (Page::Files, FolderIcon::Image(_)) => self.file_icons.as_ref()?.chosen,
            _ => None,
        }
    }

    fn show_page(&mut self, page: Page) {
        self.page = page;
        self.hover = None;
        self.pressed = None;
        self.error = None;
        self.scroll = 0.0;
        self.reveals_current = true;
        self.focus = match page {
            Page::Emoji => Spot::EmojiBox,
            Page::Presets | Page::Files => Spot::Cell(self.current_cell().unwrap_or(0)),
        };
    }

    /// What a click on one of the parts does that need no other window.
    fn choose(&mut self, spot: Spot) {
        match spot {
            Spot::Page(page) => self.show_page(page),
            Spot::Color(index) => self.choose_color(COLORS[index]),
            Spot::Cell(index) => self.choose_cell(index),
            Spot::Usual => {
                self.change(Change::Usual);
                self.current.icon = None;
            }
            Spot::EmojiBox => self.focus = Spot::EmojiBox,
            Spot::Browse | Spot::Close => {}
        }
    }

    fn choose_color(&mut self, color: FolderTagColor) {
        self.color = color;
        if let Some(FolderIcon::Preset(preset, _)) = self.current.icon {
            self.choose_icon(FolderIcon::Preset(preset, color));
        }
    }

    fn choose_cell(&mut self, index: usize) {
        match self.page {
            Page::Presets => {
                if let Some(preset) = PRESETS.get(index) {
                    self.choose_icon(FolderIcon::Preset(preset, self.color));
                }
            }
            Page::Emoji => {
                if let Some(emoji) = EMOJI.get(index).and_then(|text| Emoji::parse(text)) {
                    self.choose_icon(FolderIcon::Emoji(emoji));
                }
            }
            Page::Files => self.choose_file_icon(index),
        }
    }

    fn choose_icon(&mut self, icon: FolderIcon) {
        self.change(Change::Icon(icon.clone()));
        // At once, because a color may be clicked before the icon is saved.
        self.current.icon = Some(icon);
    }

    fn choose_file_icon(&mut self, index: usize) {
        let Some(files) = &mut self.file_icons else {
            return;
        };
        let Some(icon) = files.icons.get(index) else {
            return;
        };
        let change = Change::FileIcon {
            file: icon.file.to_path_buf(),
            index: icon.index,
        };
        files.chosen = Some(index);
        self.change(change);
    }

    fn change(&mut self, change: Change) {
        self.error = None;
        folder_icons::change(self.window, self.places.clone(), change);
    }

    pub(super) fn show_error(&mut self, error: String) {
        self.error = Some(error);
        // Whatever was shown in advance is not what the places have.
        self.read_current();
    }

    /// The card shows the icons of the file as soon as they are read.
    fn show_file(&mut self, file: PathBuf) {
        self.show_page(Page::Files);
        self.picked_file = Some(file);
        self.awaits_file = true;
        self.file_icons = None;
    }

    fn collect_file_icons(&mut self) {
        let picked_count = self.file_icons.as_mut().and_then(FileIcons::collect);
        let Some(count) = picked_count else {
            return;
        };
        // The files are read again if the card moves to a screen with another
        // scale. Then the user has not just picked one.
        if !std::mem::take(&mut self.awaits_file) {
            return;
        }
        match count {
            0 => self.error = Some(catalogue::current(Key::Icon_NoneInFile).into()),
            // Nothing to choose from, so this is the one.
            1 => self.choose_file_icon(0),
            _ => {}
        }
    }
}

impl App {
    /// Shows the card, unless something else that needs an answer is open.
    pub(super) fn open_icon_picker(&mut self, places: Vec<PathBuf>) {
        let is_busy = self.overlay_open()
            || !self.first_frame
            || self.tool.is_some()
            || self.strip_blocked()
            || workspaces::modal_open();
        if is_busy || places.is_empty() {
            return;
        }
        uia::chrome::clear_focus();
        self.leave_text_boxes();
        folder_icons::load_preset_font();
        self.icon_picker = Some(Box::new(Picker::new(self.hwnd, places)));
        uia::chrome::invalidate();
        changed(self, true);
    }
}

pub(super) fn is_open() -> bool {
    with_app(|a| a.icon_picker.is_some()).unwrap_or(false)
}

/// Runs `f` on the open card and draws it again. `None` if there is none.
fn with_picker<R>(f: impl FnOnce(&mut Picker) -> R) -> Option<R> {
    with_app(|a| {
        let result = f(a.icon_picker.as_deref_mut()?);
        uia::chrome::invalidate_surface(Surface::IconPicker);
        changed(a, true);
        Some(result)
    })
    .flatten()
}

/// The same as a click on this part of the card.
fn activate(spot: Spot) {
    match spot {
        Spot::Close => close(),
        Spot::Browse => browse(),
        _ => {
            with_picker(|picker| picker.choose(spot));
        }
    }
}

fn browse() {
    let Some(window) = with_picker(|picker| picker.window) else {
        return;
    };
    let kinds = catalogue::current(Key::Icon_FileKinds);
    let picked = oriel_shell::fileops::pick_file(window, kinds, FILE_PATTERNS);
    with_picker(|picker| match picked {
        Ok(Some(file)) => picker.show_file(file),
        Ok(None) => {}
        Err(error) => picker.error = Some(error.message()),
    });
}

pub(super) fn close() {
    let closed = with_app(|a| {
        let picker = a.icon_picker.take()?;
        uia::chrome::invalidate();
        changed(a, true);
        Some(picker)
    });
    let Some(picker) = closed.flatten() else {
        return;
    };
    pointer::release(&picker);
    if let Some(emoji_box) = picker.emoji_box {
        emoji_box::destroy(emoji_box);
    }
    overlay::return_to_window(picker.window);
}

/// The main window's answer to `WM_ICON_PICKER`.
pub(super) fn message(hwnd: HWND, about: usize) {
    match about {
        SYNC => emoji_box::sync(),
        LOADED => {
            let answered = with_app(|a| a.icon_picker.is_some());
            if answered.is_none() {
                // The window is busy, and the thread announces it only once.
                let _ = platform::post_with(hwnd, WM_ICON_PICKER, LOADED);
            }
            with_picker(Picker::collect_file_icons);
        }
        TYPED => emoji_box::use_text(),
        BOX_FOCUSED => {
            with_picker(|picker| picker.focus = Spot::EmojiBox);
        }
        CLOSE => close(),
        #[cfg(not(feature = "release"))]
        TEST => test_hook::run_next(hwnd),
        _ => {}
    }
}

/// The user has come back from another window.
pub(super) fn window_focused(hwnd: HWND) {
    if is_open() {
        let _ = platform::post_with(hwnd, WM_ICON_PICKER, SYNC);
    }
}
