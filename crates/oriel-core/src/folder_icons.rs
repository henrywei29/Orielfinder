//! The icons the user chose for folders, drives and network places. They are
//! shown only inside OrielFolder; nothing is written into the folders.
//!
//! Looking an icon up reads memory only. Loading and changing read and write
//! files, so they belong on a worker thread.
pub mod emoji;
mod images;
pub mod presets;

use crate::{
    location::{LocationKind, VirtualLocation},
    path_records::{self, MovedFolder, PathRecords},
    sidebar_arrangement::without_user_name,
    tags::{self, FolderTagColor},
};
use emoji::Emoji;
use images::ImageFolder;
pub use images::ImageName;
use presets::Preset;
use serde_json::{json, Map, Value};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

const DAMAGED: &str = "Invalid folder-icons.json";
const NO_SUCH_PLACE: &str = "This place cannot have its own icon";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FolderIcon {
    /// `FolderTagColor::None` stands for the usual colour of folders.
    Preset(&'static Preset, FolderTagColor),
    Emoji(Emoji),
    /// An icon taken from a file, see `FolderIconStore::image_path`.
    Image(ImageName),
}

impl FolderIcon {
    /// `{"Preset":"briefcase","Color":"Blue"}`, `{"Emoji":"🎮"}` or `{"Image":"3f2a….ico"}`
    fn to_json(&self) -> Value {
        match self {
            Self::Preset(preset, FolderTagColor::None) => json!({ "Preset": preset.id }),
            Self::Preset(preset, color) => {
                json!({ "Preset": preset.id, "Color": color.as_str() })
            }
            Self::Emoji(emoji) => json!({ "Emoji": emoji.as_str() }),
            Self::Image(image) => json!({ "Image": image.as_str() }),
        }
    }

    fn from_json(fields: &Map<String, Value>) -> Option<Self> {
        let text = |name| fields.get(name).and_then(Value::as_str);
        match (fields.len(), text("Preset"), text("Color")) {
            (1, Some(id), _) => Some(Self::Preset(presets::find(id)?, FolderTagColor::None)),
            (2, Some(id), Some(color)) => {
                Some(Self::Preset(presets::find(id)?, tags::parse_color(color)?))
            }
            (1, None, None) => match text("Emoji") {
                Some(emoji) => Emoji::parse(emoji).map(Self::Emoji),
                None => ImageName::parse(text("Image")?).map(Self::Image),
            },
            _ => None,
        }
    }
}

/// A folder, drive, share or folder on a server, reduced to one spelling.
struct Place {
    address: PathBuf,
    /// The address in the form used to compare: Windows ignores case, servers do not.
    key: String,
}

impl Place {
    /// Looks only at the text, so a place that is offline is fine.
    fn parse(path: &Path) -> Option<Self> {
        let text = path.to_str()?;
        if let Some(address) = tags::normalize_path(text) {
            let key = address.to_str()?.to_lowercase();
            return Some(Self { address, key });
        }
        let location = VirtualLocation::parse(text)?;
        matches!(
            location.kind(),
            LocationKind::Ftp | LocationKind::Ftps | LocationKind::Sftp
        )
        .then(|| {
            // The user name must never reach the file, so two accounts on one
            // server share their icons.
            let address = without_user_name(&location.identity(), None);
            let key = address.trim_end_matches('/').to_owned();
            Self {
                address: address.into(),
                key,
            }
        })
    }

    /// `None` if the folder cannot move: a drive has no other place to go.
    fn moved_to(self, new_path: PathBuf) -> Option<MovedFolder> {
        let movable = !tags::is_drive_root(&self.address);
        movable.then(|| MovedFolder {
            old_depth: self.address.components().count(),
            old_key: self.key,
            new_path,
        })
    }
}

pub fn can_have_icon(path: &Path) -> bool {
    Place::parse(path).is_some()
}

type Icons = PathRecords<FolderIcon>;

fn read(file: &Path) -> Result<Icons, String> {
    match fs::read(file) {
        Ok(json) => parse(&json),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Icons::new()),
        Err(e) => Err(e.to_string()),
    }
}

/// Refuses the whole file if any part is wrong: saving again would otherwise
/// throw away what this version does not understand.
fn parse(json: &[u8]) -> Result<Icons, String> {
    let root: Value = serde_json::from_slice(json).map_err(|e| e.to_string())?;
    let saved = root
        .as_object()
        .filter(|root| root.len() == 2 && root.get("Version").and_then(Value::as_u64) == Some(1))
        .and_then(|root| root.get("Icons")?.as_object())
        .ok_or(DAMAGED)?;
    let mut icons = Icons::new();
    let mut members = 2 + saved.len();
    for (path, icon) in saved {
        let fields = icon.as_object().ok_or(DAMAGED)?;
        members += fields.len();
        let place = Place::parse(Path::new(path)).ok_or(DAMAGED)?;
        let icon = FolderIcon::from_json(fields).ok_or(DAMAGED)?;
        if icons.insert(place.key, (place.address, icon)).is_some() {
            return Err(DAMAGED.into());
        }
    }
    if path_records::json_member_count(json) != members {
        return Err(DAMAGED.into());
    }
    Ok(icons)
}

fn write(file: &Path, icons: &Icons) -> io::Result<()> {
    let saved: Map<_, _> = icons
        .values()
        .map(|(address, icon)| (address.to_string_lossy().into_owned(), icon.to_json()))
        .collect();
    let json = serde_json::to_vec_pretty(&json!({ "Version": 1, "Icons": saved }))?;
    path_records::replace_contents(file, &json)
}

fn used_images(icons: &Icons) -> HashSet<&ImageName> {
    let images = icons.values().filter_map(|(_, icon)| match icon {
        FolderIcon::Image(name) => Some(name),
        _ => None,
    });
    images.collect()
}

#[derive(Default)]
struct State {
    icons: Icons,
    /// Why the file cannot be used. Nothing is written until the program restarts.
    load_error: Option<String>,
}

impl State {
    fn from_file(loaded: Result<Icons, String>) -> Self {
        match loaded {
            Ok(icons) => Self {
                icons,
                load_error: None,
            },
            Err(error) => Self {
                icons: Icons::new(),
                load_error: Some(error),
            },
        }
    }
}

pub struct FolderIconStore {
    file: PathBuf,
    images: ImageFolder,
    /// True once the program is closing. Held through every change, so closing
    /// waits for the one that is being written.
    closed: Mutex<bool>,
    state: Mutex<State>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl FolderIconStore {
    /// Creates neither the file nor the image folder.
    pub fn load(file: PathBuf, image_folder: PathBuf) -> Self {
        Self {
            state: Mutex::new(State::from_file(read(&file))),
            file,
            images: ImageFolder(image_folder),
            closed: Mutex::new(false),
        }
    }

    pub fn load_error(&self) -> Option<String> {
        lock(&self.state).load_error.clone()
    }

    pub fn is_empty(&self) -> bool {
        lock(&self.state).icons.is_empty()
    }

    pub fn icon_of(&self, path: &Path) -> Option<FolderIcon> {
        let key = Place::parse(path)?.key;
        let state = lock(&self.state);
        state.icons.get(&key).map(|(_, icon)| icon.clone())
    }

    pub fn image_path(&self, image: &ImageName) -> PathBuf {
        self.images.path_of(image)
    }

    /// Gives all the places the same icon, or none of them if one is not possible.
    pub fn set_icon(&self, paths: &[PathBuf], icon: &FolderIcon) -> Result<(), String> {
        self.set_with(paths, || Ok(icon.clone()))
    }

    /// Like `set_icon`, with the contents of an `.ico` file, which is kept.
    pub fn set_image(&self, paths: &[PathBuf], ico: &[u8]) -> Result<(), String> {
        self.set_with(paths, || {
            let image = self.images.add(ico).map_err(|e| e.to_string())?;
            Ok(FolderIcon::Image(image))
        })
    }

    fn set_with(
        &self,
        paths: &[PathBuf],
        icon: impl FnOnce() -> Result<FolderIcon, String>,
    ) -> Result<(), String> {
        let places = paths.iter().map(|path| Place::parse(path));
        let places: Vec<_> = places.collect::<Option<_>>().ok_or(NO_SUCH_PLACE)?;
        self.change(|icons| {
            let icon = icon()?;
            for place in places {
                icons.insert(place.key, (place.address, icon.clone()));
            }
            Ok(true)
        })
        .map(|_| ())
    }

    /// Back to the usual icons. False if none of the places had its own.
    pub fn reset(&self, paths: &[PathBuf]) -> Result<bool, String> {
        self.change(|icons| {
            let before = icons.len();
            for place in paths.iter().filter_map(|path| Place::parse(path)) {
                icons.remove(&place.key);
            }
            Ok(icons.len() < before)
        })
    }

    /// Lets the icons follow folders that were moved or renamed together, from
    /// the first path of each pair to the second. False if none had an icon.
    pub fn move_paths(&self, pairs: &[(PathBuf, PathBuf)]) -> Result<bool, String> {
        let moved_folder = |(old, new): &(PathBuf, PathBuf)| {
            Place::parse(old)?.moved_to(Place::parse(new)?.address)
        };
        let folders: Vec<_> = pairs.iter().filter_map(moved_folder).collect();
        self.change(|icons| {
            let mut moved = Vec::new();
            for folder in &folders {
                moved.extend(path_records::take_moved(icons, folder));
            }
            let changed = !moved.is_empty();
            for (path, icon) in moved {
                if let Some(place) = Place::parse(&path) {
                    icons.insert(place.key, (place.address, icon));
                }
            }
            Ok(changed)
        })
    }

    /// Starts from the file as it is now, because another OrielFolder may have
    /// changed it. `apply` returns whether there is anything to save.
    fn change(
        &self,
        apply: impl FnOnce(&mut Icons) -> Result<bool, String>,
    ) -> Result<bool, String> {
        let closed = lock(&self.closed);
        if *closed {
            return Err("Icon store closed".into());
        }
        if let Some(error) = self.load_error() {
            return Err(error);
        }
        let mut icons = read(&self.file).inspect_err(|error| {
            *lock(&self.state) = State::from_file(Err(error.clone()));
        })?;
        let changed = apply(&mut icons)?;
        if changed {
            write(&self.file, &icons).map_err(|e| e.to_string())?;
            self.images.remove_unused(&used_images(&icons));
        }
        lock(&self.state).icons = icons;
        Ok(changed)
    }

    /// Waits for a change that is being written and refuses later ones.
    pub fn close(&self) {
        *lock(&self.closed) = true;
    }
}

#[cfg(test)]
mod tests;
