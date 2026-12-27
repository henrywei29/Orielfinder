//! The icon of each row. The pictures come from the same places as in the file list.

use super::{layout::BoxDip, rows::Row};
use crate::{
    pane::icons::IconStore,
    views::image::{draw_best_icon, Fit, IconChoices},
};
use oriel_fs::Entry;
use oriel_render::Frame;
use oriel_shell::{GenericKind, IconBitmap, IconService, IconSize};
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
    /// Files of this computer, which may have icons of their own.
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
    path: PathBuf,
    /// Empty for a drive, whose "name" is its whole path.
    folder: PathBuf,
    entry: Entry,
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
        let Some(row) = self.known.rows.get(index) else {
            return;
        };
        let (store, entry, id) = (&self.known.store, &row.entry, index as u32);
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
            || Some(row.path.clone()),
            style,
        );
    }
}

impl KnownIcons {
    /// Rows that were there before keep their icons, at whatever position they are now.
    fn show(&mut self, rows: &[Row], source: RowSource) {
        let same_rows = rows
            .iter()
            .map(|row| &row.path)
            .eq(self.rows.iter().map(|row| &row.path));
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
        let new_numbers: HashMap<&Path, u32> = (0..)
            .zip(rows)
            .map(|(number, row)| (row.path.as_path(), number))
            .collect();
        let old_rows = &self.rows;
        self.store.remap_by(&|old| {
            let row = old_rows.get(old as usize)?;
            new_numbers.get(row.path.as_path()).copied()
        });
    }

    fn missing(&mut self, visible: Range<usize>) -> Option<Vec<oriel_shell::IconRequest>> {
        let Self {
            store,
            source,
            rows,
            numbers,
        } = self;
        match source {
            RowSource::Index => {
                let row = |number: u32| {
                    let row = rows.get(number as usize)?;
                    Some((&row.entry, row.folder.as_path()))
                };
                store.plan_resolved(&row, numbers, visible)
            }
            RowSource::Recent => {
                let files = rows.iter().filter(|row| !row.entry.is_dir());
                store.plan_types(files.map(|row| row.path.as_path()))
            }
        }
    }
}

impl IconRow {
    fn new(row: &Row) -> Self {
        let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        let path = row.path.clone();
        let (folder, entry) = match path.parent() {
            Some(folder) => (
                folder.to_owned(),
                Entry::unkeyed(&units(&row.name), row.attributes, 0, 0),
            ),
            None => {
                let attributes = row.attributes | FILE_ATTRIBUTE_SYSTEM;
                let name = units(&path.to_string_lossy());
                (PathBuf::new(), Entry::unkeyed(&name, attributes, 0, 0))
            }
        };
        Self {
            path,
            folder,
            entry,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_shell::IconSource;

    const FILE: u32 = 0x20;
    const FOLDER: u32 = 0x10;
    const READ_ONLY_FOLDER: u32 = 0x11;

    fn row(path: &str, attributes: u32) -> Row {
        let path = PathBuf::from(path);
        let name = path.file_name().unwrap_or(path.as_os_str());
        Row {
            name: name.to_string_lossy().into_owned(),
            folder_display: String::new(),
            is_dir: attributes & FOLDER != 0,
            extension: String::new(),
            attributes,
            matched_utf16: Vec::new(),
            path,
        }
    }

    /// The files that the icon service would read.
    fn files_to_read(rows: &[Row], source: RowSource) -> Vec<PathBuf> {
        let mut known = KnownIcons::default();
        known.show(rows, source);
        paths_in(known.missing(0..rows.len()))
    }

    fn paths_in(batch: Option<Vec<oriel_shell::IconRequest>>) -> Vec<PathBuf> {
        let path = |request: oriel_shell::IconRequest| match request.source {
            IconSource::Path { path, .. } => Some(path),
            _ => None,
        };
        batch.into_iter().flatten().filter_map(path).collect()
    }

    #[test]
    fn programs_and_marked_folders_of_the_index_have_their_own_icons() {
        let rows = [
            row(r"C:\Tools\setup.exe", FILE),
            row(r"C:\Tools\notes.txt", FILE),
            row(r"C:\Tools", FOLDER),
            row(r"C:\Music", READ_ONLY_FOLDER),
        ];
        assert_eq!(
            files_to_read(&rows, RowSource::Index),
            [r"C:\Tools\setup.exe", r"C:\Music"].map(PathBuf::from)
        );
    }

    #[test]
    fn a_drive_has_its_own_icon() {
        let rows = [row(r"D:\", FOLDER)];
        assert_eq!(files_to_read(&rows, RowSource::Index), [Path::new(r"D:\")]);
    }

    #[test]
    fn recent_files_are_never_read() {
        let rows = [
            row(r"\\server\share\setup.exe", FILE),
            row(r"\\server\share\link.lnk", FILE),
            row(r"\\server\share\Music", READ_ONLY_FOLDER),
        ];
        assert!(files_to_read(&rows, RowSource::Recent).is_empty());
        assert_eq!(files_to_read(&rows, RowSource::Index).len(), 3);
    }

    #[test]
    fn a_row_keeps_its_icon_when_it_moves() {
        let mut known = KnownIcons::default();
        let [first, second] = [row(r"C:\a.exe", FILE), row(r"C:\b.exe", FILE)];
        known.show(&[first.clone(), second.clone()], RowSource::Index);
        assert_eq!(paths_in(known.missing(0..2)).len(), 2);

        let icon = IconBitmap {
            width: 1,
            height: 1,
            stride: 4,
            pixels: vec![255; 4].into(),
        };
        let key = crate::pane::icons::FILE_KEY | 1;
        assert!(known.store.accept(known.store.generation, key, Ok(icon)));

        known.show(&[second.clone(), first.clone()], RowSource::Index);
        assert!(known.store.per_file_icon(0).is_some());
        assert_eq!(paths_in(known.missing(0..2)), [first.path]);

        known.show(&[second], RowSource::Recent);
        assert!(known.store.per_file_icon(0).is_none());
    }
}
