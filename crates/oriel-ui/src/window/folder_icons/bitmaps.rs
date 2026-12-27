//! Bitmaps of emoji and of icons taken from files, each made for the exact
//! size it is shown in and shared by all windows.
use oriel_core::folder_icons::FolderIcon;
use oriel_shell::IconBitmap;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const MAX_BYTES: usize = 32 * 1024 * 1024;
/// A new bitmap makes every window draw itself again, so the ones on screen
/// were all used this recently when the next one arrives.
const IN_USE: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
pub enum Picture {
    /// Still being made.
    Waiting,
    Ready(IconBitmap),
    /// It cannot be made, for example because its file is gone.
    Failed,
}

struct Entry {
    picture: Picture,
    last_used: Instant,
}

#[derive(Default)]
pub struct Bitmaps(HashMap<(FolderIcon, u32), Entry>);

impl Bitmaps {
    /// The icon with sides of this many pixels. The first time anyone needs
    /// it, `request` has to make sure that it is made and passed to `add`.
    pub fn get(&mut self, icon: &FolderIcon, side: u32, request: impl FnOnce()) -> Picture {
        let last_used = Instant::now();
        let entry = self.0.entry((icon.clone(), side)).or_insert_with(|| {
            request();
            Entry {
                picture: Picture::Waiting,
                last_used,
            }
        });
        entry.last_used = last_used;
        entry.picture.clone()
    }

    /// `None` stands for a picture that could not be made.
    pub fn add(&mut self, icon: FolderIcon, side: u32, bitmap: Option<IconBitmap>) {
        let entry = Entry {
            picture: bitmap.map_or(Picture::Failed, Picture::Ready),
            last_used: Instant::now(),
        };
        self.0.insert((icon, side), entry);
        if self.bytes() > MAX_BYTES {
            self.0.retain(|_, entry| entry.last_used.elapsed() < IN_USE);
        }
    }

    /// Pictures that could not be made get another try.
    pub fn retry_failed(&mut self) {
        self.0
            .retain(|_, entry| !matches!(entry.picture, Picture::Failed));
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    fn bytes(&self) -> usize {
        let size = |entry: &Entry| match &entry.picture {
            Picture::Ready(bitmap) => bitmap.pixels.len(),
            Picture::Waiting | Picture::Failed => 0,
        };
        self.0.values().map(size).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::folder_icons::emoji::Emoji;
    use std::cell::Cell;

    fn emoji(text: &str) -> FolderIcon {
        FolderIcon::Emoji(Emoji::parse(text).unwrap())
    }

    fn bitmap(side: u32) -> IconBitmap {
        IconBitmap {
            width: side,
            height: side,
            stride: side * 4,
            pixels: vec![0; (side * side * 4) as usize].into(),
        }
    }

    #[test]
    fn a_picture_is_requested_once_for_each_size() {
        let (mut bitmaps, requests) = (Bitmaps::default(), Cell::new(0));
        let request = || requests.set(requests.get() + 1);
        let game = emoji("🎮");
        assert!(matches!(bitmaps.get(&game, 16, request), Picture::Waiting));
        assert!(matches!(bitmaps.get(&game, 16, request), Picture::Waiting));
        assert_eq!(requests.get(), 1);
        bitmaps.get(&game, 32, request);
        bitmaps.get(&emoji("📏"), 16, request);
        assert_eq!(requests.get(), 3);

        bitmaps.add(game.clone(), 16, Some(bitmap(16)));
        assert!(matches!(bitmaps.get(&game, 16, request), Picture::Ready(b) if b.width == 16));
        assert!(matches!(bitmaps.get(&game, 32, request), Picture::Waiting));
        assert_eq!(requests.get(), 3);
    }

    /// Asking again on every frame would keep the worker and the windows busy.
    #[test]
    fn a_failed_picture_is_only_requested_again_after_a_change() {
        let (mut bitmaps, requests) = (Bitmaps::default(), Cell::new(0));
        let request = || requests.set(requests.get() + 1);
        let game = emoji("🎮");
        bitmaps.get(&game, 16, request);
        bitmaps.add(game.clone(), 16, None);
        assert!(matches!(bitmaps.get(&game, 16, request), Picture::Failed));
        assert_eq!(requests.get(), 1);
        bitmaps.retry_failed();
        assert!(matches!(bitmaps.get(&game, 16, request), Picture::Waiting));
        assert_eq!(requests.get(), 2);
    }

    #[test]
    fn a_full_cache_drops_only_what_is_no_longer_on_screen() {
        let mut bitmaps = Bitmaps::default();
        let sides = 500..540;
        let game = emoji("🎮");
        for side in sides.clone() {
            bitmaps.add(game.clone(), side, Some(bitmap(side)));
        }
        assert!(bitmaps.bytes() > MAX_BYTES, "all of them are on screen");
        assert_eq!(bitmaps.0.len(), sides.len());

        for ((_, side), entry) in &mut bitmaps.0 {
            if *side < 530 {
                entry.last_used -= IN_USE;
            }
        }
        bitmaps.add(game.clone(), 16, Some(bitmap(16)));
        assert_eq!(bitmaps.0.len(), 10 + 1);
        assert!(matches!(bitmaps.get(&game, 530, || {}), Picture::Ready(_)));
    }
}
