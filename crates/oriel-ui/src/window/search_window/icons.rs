//! The icon of each row. The pictures come from the same places as in the file list.

use super::{
    layout::BoxDip,
    rows::{name_in_path, FileTarget, Row},
};
use crate::{
    pane::icons::{IconStore, IconType, FILE_KEY},
    views::image::{draw_best_icon, Fit, IconChoices},
};
use oriel_core::settings::is_network_folder;
use oriel_fs::Entry;
use oriel_render::Frame;
use oriel_shell::{
    GenericKind, IconBitmap, IconRequest, IconService, IconSize, IconSource, ItemId,
};
use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
};

/// Windows gives folders with this attribute an icon of their own.
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;

/// Where the rows come from decides whether their files may be read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum RowSource {
    /// Files of this computer may have icons of their own. The others get the ones of their type.
    Index,
    /// They may be on a server that is gone. Reading them could wait for it,
    /// so their icons come from their type alone.
    #[default]
    Recent,
}

pub(super) struct RowIcons {
    service: Rc<IconService>,
    known: KnownIcons,
}

/// The rows and the icons that have arrived. No calls into Windows.
#[derive(Default)]
struct KnownIcons {
    store: IconStore,
    source: RowSource,
    rows: Vec<IconRow>,
    /// `0..rows.len()`: the icon store names rows by number.
    numbers: Vec<u32>,
}

struct IconRow {
    address: String,
    /// `None` if a glyph stands in front of the row.
    icon: Option<RowIcon>,
}

struct RowIcon {
    path: PathBuf,
    /// Empty for a drive, whose "name" is its whole path.
    folder: PathBuf,
    entry: Entry,
    /// Windows gets the icon with this and not with the path.
    item: Option<ItemId>,
}

impl RowIcons {
    pub fn new(service: Rc<IconService>) -> Self {
        Self {
            service,
            known: KnownIcons::default(),
        }
    }

    pub fn show(&mut self, rows: &[Row], source: RowSource) {
        self.known.show(rows, source);
    }

    /// Asks for the icons that are still missing. Call it before each frame.
    pub fn request(&mut self, visible: Range<usize>, size: IconSize) {
        let store = &mut self.known.store;
        store.set_size(size);
        for (kind, is_folder) in [(GenericKind::File, false), (GenericKind::Folder, true)] {
            if store.generic_missing()[usize::from(is_folder)] {
                if let Some(bitmap) = self.service.generic_icon(kind, size) {
                    store.set_generic(is_folder, bitmap);
                }
            }
        }
        if let Some(batch) = self.known.missing(visible) {
            let generation = self.known.store.generation;
            self.service.request_batch(generation, size, batch);
        }
    }

    /// True if there is something new to draw.
    pub fn accept(
        &mut self,
        generation: u64,
        key: u64,
        bitmap: windows::core::Result<IconBitmap>,
    ) -> bool {
        self.known.store.accept(generation, key, bitmap)
    }

    /// Until these have arrived, every icon is missing.
    pub fn generic_missing(&self) -> bool {
        self.known.store.generic_missing().contains(&true)
    }

    pub fn draw(&self, frame: &Frame<'_>, index: usize, place: BoxDip, ink: u32) {
        let row = self.known.rows.get(index);
        let Some(icon) = row.and_then(|row| row.icon.as_ref()) else {
            return;
        };
        let (store, entry, id) = (&self.known.store, &icon.entry, index as u32);
        let choices = IconChoices {
            extension: entry.extension(),
            is_dir: entry.is_dir(),
            thumb: None,
            own: store.per_file_icon(id),
            shell: store.icon(id, entry),
            generic: store.generic_icon(entry.is_dir()),
        };
        let style = (false, ink, entry.opacity());
        draw_best_icon(
            frame,
            place,
            Fit::Fit,
            &choices,
            || Some(icon.path.clone()),
            style,
        );
    }
}

impl KnownIcons {
    /// Rows that were there before keep their icons, at whatever position they are now.
    fn show(&mut self, rows: &[Row], source: RowSource) {
        let same_rows = rows.len() == self.rows.len()
            && rows
                .iter()
                .zip(&self.rows)
                .all(|(new, old)| old.belongs_to(new));
        if same_rows && source == self.source {
            return;
        }
        match source {
            RowSource::Recent => self.store.new_listing(),
            RowSource::Index => self.move_icons(rows),
        }
        self.source = source;
        self.rows = rows.iter().map(IconRow::new).collect();
        self.numbers = (0..rows.len() as u32).collect();
    }

    fn move_icons(&mut self, rows: &[Row]) {
        let new_numbers: HashMap<_, u32> = (0..)
            .zip(rows)
            .map(|(number, row)| (row.address(), number))
            .collect();
        let old_rows = &self.rows;
        self.store.remap_by(&|old| {
            let row = old_rows.get(old as usize)?;
            new_numbers.get(row.address.as_str()).copied()
        });
    }

    fn missing(&mut self, visible: Range<usize>) -> Option<Vec<IconRequest>> {
        let Self {
            store,
            source,
            rows,
            numbers,
        } = self;
        match source {
            RowSource::Index => {
                let row = |number: u32| {
                    let icon = rows.get(number as usize)?.icon.as_ref()?;
                    Some((&icon.entry, icon.folder.as_path()))
                };
                let may_read = |folder: &Path| !is_network_folder(folder);
                let mut batch = store.plan_resolved(&row, &may_read, numbers, visible)?;
                for request in &mut batch {
                    ask_for_item(request, rows);
                }
                Some(batch)
            }
            RowSource::Recent => {
                let icons = rows.iter().filter_map(|row| row.icon.as_ref());
                store.plan_types(icons.map(|icon| {
                    if icon.entry.is_dir() {
                        IconType::Folder
                    } else {
                        IconType::File(&icon.path)
                    }
                }))
            }
        }
    }
}

/// The icon store knows only files. Where a row is something else, Windows is asked for
/// the icon of that instead.
fn ask_for_item(request: &mut IconRequest, rows: &[IconRow]) {
    if request.key & FILE_KEY == 0 {
        return;
    }
    let row = rows.get((request.key & !FILE_KEY) as usize);
    if let Some(item) = row.and_then(|row| row.icon.as_ref()?.item.clone()) {
        request.source = IconSource::Item(item);
    }
}

impl IconRow {
    fn new(row: &Row) -> Self {
        let icon = match (row.icon_file(), row.item()) {
            (Some(file), _) => Some(RowIcon::of_file(file)),
            (None, Some(item)) => Some(RowIcon::of_item(item)),
            (None, None) => None,
        };
        Self {
            address: row.address().into_owned(),
            icon,
        }
    }

    /// The program of a command can be found while its row is on the screen. Only then does
    /// the row have an icon.
    fn belongs_to(&self, row: &Row) -> bool {
        self.address == row.address() && self.icon.is_none() == row.glyph().is_some()
    }
}

impl RowIcon {
    fn of_file(file: &FileTarget) -> Self {
        let path = file.path.clone();
        let (folder, entry) = match path.parent() {
            Some(folder) => (
                folder.to_owned(),
                entry(&name_in_path(&path), file.attributes),
            ),
            // Only the drives of this computer are asked for their icon.
            None if is_network_folder(&path) => {
                (path.clone(), entry(&name_in_path(&path), file.attributes))
            }
            None => {
                let attributes = file.attributes | FILE_ATTRIBUTE_SYSTEM;
                (PathBuf::new(), entry(&path.to_string_lossy(), attributes))
            }
        };
        Self {
            path,
            folder,
            entry,
            item: None,
        }
    }

    /// Until its own icon is there, the row has the one of all programs.
    fn of_item(item: &ItemId) -> Self {
        Self {
            path: PathBuf::new(),
            folder: PathBuf::new(),
            entry: entry("program.exe", 0),
            item: Some(item.clone()),
        }
    }
}

fn entry(name: &str, attributes: u32) -> Entry {
    let name: Vec<u16> = name.encode_utf16().collect();
    Entry::unkeyed(&name, attributes, 0, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::{command_line::ReadyCommand, custom_command::CustomCommand};
    use std::path::Path;

    const FILE: u32 = 0x20;
    const FOLDER: u32 = 0x10;
    const READ_ONLY_FOLDER: u32 = 0x11;

    /// The files that the icon service would read.
    fn files_to_read(rows: &[Row], source: RowSource) -> Vec<PathBuf> {
        let mut known = KnownIcons::default();
        known.show(rows, source);
        paths_in(known.missing(0..rows.len()))
    }

    fn paths_in(batch: Option<Vec<IconRequest>>) -> Vec<PathBuf> {
        let path = |request: IconRequest| match request.source {
            IconSource::Path { path, .. } => Some(path),
            _ => None,
        };
        batch.into_iter().flatten().filter_map(path).collect()
    }

    #[test]
    fn programs_and_marked_folders_of_the_index_have_their_own_icons() {
        let rows = [
            Row::at(r"C:\Tools\setup.exe", FILE),
            Row::at(r"C:\Tools\notes.txt", FILE),
            Row::at(r"C:\Tools", FOLDER),
            Row::at(r"C:\Music", READ_ONLY_FOLDER),
        ];
        assert_eq!(
            files_to_read(&rows, RowSource::Index),
            [r"C:\Tools\setup.exe", r"C:\Music"].map(PathBuf::from)
        );
    }

    #[test]
    fn a_drive_has_its_own_icon() {
        let rows = [Row::at(r"D:\", FOLDER)];
        assert_eq!(files_to_read(&rows, RowSource::Index), [Path::new(r"D:\")]);
    }

    #[test]
    fn the_share_itself_uses_a_folder_icon() {
        let rows = [Row::at(r"\\localhost\D$", READ_ONLY_FOLDER)];
        assert!(files_to_read(&rows, RowSource::Index).is_empty());
    }

    #[test]
    fn recent_files_are_never_read() {
        let rows = [
            Row::at(r"\\server\share\setup.exe", FILE),
            Row::at(r"\\server\share\link.lnk", FILE),
            Row::at(r"\\server\share\Music", READ_ONLY_FOLDER),
        ];
        assert!(files_to_read(&rows, RowSource::Recent).is_empty());
        assert!(files_to_read(&rows, RowSource::Index).is_empty());

        // A folder asks for the icon that all folders share, and never for its own.
        let mut known = KnownIcons::default();
        known.store.set_size(IconSize::new(48));
        known.show(
            &[Row::at(r"\\server\share\Music", FOLDER)],
            RowSource::Recent,
        );
        let batch = known.missing(0..1).unwrap();
        assert_eq!(batch.len(), 1);
        assert!(matches!(batch[0].source, IconSource::Folder));
    }

    #[test]
    fn a_command_has_an_icon_as_soon_as_its_program_is_found() {
        let command = CustomCommand::from_fields("tool", "tool.exe").unwrap();
        let ready = ReadyCommand {
            line: command.line().clone(),
            texts: Vec::new(),
            folder: PathBuf::new(),
        };
        let path = PathBuf::from(r"C:\Tools\tool.exe");
        let file = FileTarget::at(path.clone(), false);
        let mut known = KnownIcons::default();
        known.show(&[Row::command(ready.clone(), None)], RowSource::Index);
        assert!(known.rows[0].icon.is_none());
        assert!(paths_in(known.missing(0..1)).is_empty());

        known.show(&[Row::command(ready, Some(file))], RowSource::Index);
        assert_eq!(paths_in(known.missing(0..1)), [path]);
    }

    #[test]
    fn a_row_keeps_its_icon_when_it_moves() {
        let mut known = KnownIcons::default();
        let [first, second] = [Row::at(r"C:\a.exe", FILE), Row::at(r"C:\b.exe", FILE)];
        known.show(&[first.clone(), second.clone()], RowSource::Index);
        assert_eq!(paths_in(known.missing(0..2)).len(), 2);

        let icon = IconBitmap {
            width: 1,
            height: 1,
            stride: 4,
            pixels: vec![255; 4].into(),
        };
        let key = FILE_KEY | 1;
        assert!(known.store.accept(known.store.generation, key, Ok(icon)));

        known.show(&[second.clone(), first.clone()], RowSource::Index);
        assert!(known.store.per_file_icon(0).is_some());
        assert_eq!(paths_in(known.missing(0..2)), [Path::new(r"C:\a.exe")]);

        known.show(&[second], RowSource::Recent);
        assert!(known.store.per_file_icon(0).is_none());
    }
}
