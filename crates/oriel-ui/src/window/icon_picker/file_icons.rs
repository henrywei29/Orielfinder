//! The icons in Windows' own libraries, and in a file the user picked.
//!
//! There are hundreds, and reading them takes a moment. A thread of its own
//! does it, so the card is open at once and fills while it is used.
use super::{platform, HWND, LOADED, WM_ICON_PICKER};
use oriel_shell::{
    icon_files::{IconFile, IconRenderer},
    IconBitmap,
};
use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
};

/// Windows keeps the icons of folders, drives and settings in these.
const WINDOWS_LIBRARIES: [&str; 2] = ["imageres.dll", "shell32.dll"];

/// An icon looks like an empty cell if no part of it is more opaque than this.
const FAINT: u8 = 64;

pub struct FileIcon {
    pub file: Arc<Path>,
    /// Which of the icons in the file it is.
    pub index: usize,
    pub bitmap: IconBitmap,
}

enum Arrival {
    Icon(FileIcon),
    /// All icons of the file the user picked have arrived: this many.
    PickedFile(usize),
}

pub struct FileIcons {
    pub icons: Vec<FileIcon>,
    /// Sides of the bitmaps in pixels.
    pub side: u32,
    /// The icon the user clicked last.
    pub chosen: Option<usize>,
    arriving: mpsc::Receiver<Arrival>,
    /// True while a message to the window is on its way.
    announced: Arc<AtomicBool>,
}

impl FileIcons {
    /// Starts to read. The icons of `picked_file` come first. Dropping the
    /// result stops the thread.
    pub fn read(hwnd: HWND, side: u32, picked_file: Option<PathBuf>) -> io::Result<Self> {
        let (arrivals, arriving) = mpsc::channel();
        let announced = Arc::new(AtomicBool::new(false));
        let mut reader = Reader {
            window: hwnd.0 as isize,
            side,
            arrivals,
            announced: announced.clone(),
            seen: HashSet::new(),
        };
        std::thread::Builder::new()
            .name("oriel-file-icons".into())
            .spawn(move || {
                // An error only means that nobody waits for the rest.
                let _ = reader.read_all(picked_file);
            })?;
        Ok(Self {
            icons: Vec::new(),
            side,
            chosen: None,
            arriving,
            announced,
        })
    }

    /// Takes in what the thread has read. The result is the number of icons
    /// from the picked file, once all of them are there.
    pub fn collect(&mut self) -> Option<usize> {
        // Before looking, so that whatever comes later is announced again.
        self.announced.store(false, Ordering::Release);
        let mut picked_count = None;
        for arrival in self.arriving.try_iter() {
            match arrival {
                Arrival::PickedFile(count) => picked_count = Some(count),
                Arrival::Icon(icon) => self.icons.push(icon),
            }
        }
        picked_count
    }
}

/// Means that the card was closed or reads other files now.
struct Unwanted;

struct Reader {
    window: isize,
    side: u32,
    arrivals: mpsc::Sender<Arrival>,
    announced: Arc<AtomicBool>,
    /// The pixels of every icon so far.
    seen: HashSet<Arc<[u8]>>,
}

impl Reader {
    fn read_all(&mut self, picked_file: Option<PathBuf>) -> Result<(), Unwanted> {
        let renderer = IconRenderer::new().ok();
        if let Some(path) = picked_file {
            let count = self.read_file(&path, renderer.as_ref())?;
            self.send(Arrival::PickedFile(count))?;
        }
        for name in WINDOWS_LIBRARIES {
            self.read_file(&system_folder().join(name), renderer.as_ref())?;
        }
        Ok(())
    }

    /// Sends the icons of one file and returns how many there were.
    fn read_file(
        &mut self,
        path: &Path,
        renderer: Option<&IconRenderer>,
    ) -> Result<usize, Unwanted> {
        let (Ok(file), Some(renderer)) = (IconFile::open(path), renderer) else {
            return Ok(0);
        };
        let path: Arc<Path> = path.into();
        let mut count = 0;
        for index in 0..file.icon_count() {
            let bitmap = file
                .ico(index)
                .and_then(|ico| renderer.render(&ico, self.side));
            if let Some(bitmap) = bitmap.ok().filter(|bitmap| self.is_worth_showing(bitmap)) {
                count += 1;
                self.send(Arrival::Icon(FileIcon {
                    file: path.clone(),
                    index,
                    bitmap,
                }))?;
            }
        }
        Ok(count)
    }

    /// Windows' libraries contain some empty icons and many that look the same.
    fn is_worth_showing(&mut self, bitmap: &IconBitmap) -> bool {
        is_visible(bitmap) && self.seen.insert(bitmap.pixels.clone())
    }

    fn send(&self, arrival: Arrival) -> Result<(), Unwanted> {
        self.arrivals.send(arrival).map_err(|_| Unwanted)?;
        if !self.announced.swap(true, Ordering::AcqRel) {
            let window = HWND(self.window as _);
            let _ = platform::post_with(window, WM_ICON_PICKER, LOADED);
        }
        Ok(())
    }
}

fn is_visible(bitmap: &IconBitmap) -> bool {
    let (pixels, _) = bitmap.pixels.as_chunks();
    pixels
        .iter()
        .any(|&[_blue, _green, _red, alpha]| alpha > FAINT)
}

fn system_folder() -> PathBuf {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    PathBuf::from(windows).join("System32")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Reads until `enough` is true. No window listens, so it looks by itself.
    fn read_until(icons: &mut FileIcons, enough: impl Fn(&FileIcons) -> bool) -> Option<usize> {
        let until = Instant::now() + Duration::from_secs(20);
        let mut picked_count = None;
        while !enough(icons) {
            assert!(Instant::now() < until, "{} icons", icons.icons.len());
            std::thread::sleep(Duration::from_millis(5));
            picked_count = icons.collect().or(picked_count);
        }
        picked_count
    }

    #[test]
    fn windows_offers_hundreds_of_different_icons_in_the_size_of_the_cells() {
        let mut icons = FileIcons::read(HWND::default(), 24, None).unwrap();
        let picked_count = read_until(&mut icons, |icons| icons.icons.len() > 300);
        assert_eq!(picked_count, None);
        assert!(icons.icons[0].file.ends_with("imageres.dll"));
        let mut seen = HashSet::new();
        for FileIcon { index, bitmap, .. } in &icons.icons {
            assert!(bitmap.width <= 24, "{index}");
            let mut alphas = bitmap.pixels.iter().skip(3).step_by(4);
            assert!(alphas.any(|&alpha| alpha > 100), "{index} is hard to see");
            assert!(seen.insert(bitmap.pixels.clone()), "{index}");
        }
    }

    #[test]
    fn a_picked_file_comes_before_the_icons_of_windows() {
        let picked = system_folder().join("shell32.dll");
        let mut icons = FileIcons::read(HWND::default(), 16, Some(picked.clone())).unwrap();
        let picked_count = read_until(&mut icons, |icons| {
            icons
                .icons
                .last()
                .is_some_and(|icon| icon.file.ends_with("imageres.dll"))
        });
        let count = picked_count.unwrap();
        assert!(count > 100);
        assert_eq!(&*icons.icons[0].file, picked);
        assert_eq!(&*icons.icons[count - 1].file, picked);
    }

    #[test]
    fn a_picked_file_without_icons_is_reported() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let mut icons = FileIcons::read(HWND::default(), 16, Some(source)).unwrap();
        let picked_count = read_until(&mut icons, |icons| !icons.icons.is_empty());
        assert_eq!(picked_count, Some(0));
        assert!(icons.icons[0].file.ends_with("imageres.dll"));
    }
}
