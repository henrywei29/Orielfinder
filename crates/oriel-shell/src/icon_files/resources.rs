//! Reads the icon resources of a program file (`.exe`, `.dll`, `.mun`).
//!
//! The file is parsed here instead of with `LoadLibraryEx`, which maps it into
//! memory: a damaged file, or a drive that is pulled out, would then crash the
//! whole program. Here both are ordinary read errors.
//!
//! Resources form a tree of tables: type, then name, then language. An entry
//! leads either to another table or to the description of the data.
use super::{ico, invalid, read_at};
use std::{collections::HashMap, fs::File, io};

/// Resource types.
const PICTURE: u32 = 3;
const ICON: u32 = 14;

const TABLE_HEADER: u32 = 16;
const TABLE_ENTRY: usize = 8;
/// Marks an entry that leads to another table.
const LEADS_TO_TABLE: u32 = 1 << 31;
/// More than any real file has; stops a damaged one from asking for gigabytes.
const MAX_PICTURE_BYTES: u32 = 32 * 1024 * 1024;

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}
fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap_or_default())
}

/// The part of the file that holds the resources.
struct Section {
    file: File,
    /// Where the section starts in the file and how long it is there.
    position: u64,
    length: u32,
    /// Where it starts once the program is loaded; data entries use this address.
    address: u32,
    /// Where the type table starts, counted from `address`. Tables count from here.
    root: u32,
}

impl Section {
    /// `None` for a program without resources.
    fn find(file: File) -> io::Result<Option<Self>> {
        let pe = u64::from(u32_at(&read_at(&file, 0x3C, 4)?, 0));
        let header = read_at(&file, pe, 24)?;
        if !header.starts_with(b"PE\0\0") {
            return Err(invalid("not a Windows program"));
        }
        let section_count = u16_at(&header, 6);
        let optional_length = u16_at(&header, 20);
        let optional = read_at(&file, pe + 24, optional_length.into())?;
        // The list of tables starts later in 64-bit programs; resources are the third.
        let tables = match optional.get(..2) {
            Some([0x0B, 0x01]) => 96,
            Some([0x0B, 0x02]) => 112,
            _ => return Err(invalid("not a Windows program")),
        };
        let Some(entry) = optional.get(tables + 2 * 8..tables + 3 * 8) else {
            return Ok(None);
        };
        let resources = u32_at(entry, 0);

        let sections = pe + 24 + u64::from(optional_length);
        for index in 0..u64::from(section_count) {
            let section = read_at(&file, sections + index * 40, 40)?;
            let address = u32_at(&section, 12);
            let length = u32_at(&section, 16);
            if resources >= address && resources - address < length {
                return Ok(Some(Self {
                    position: u32_at(&section, 20).into(),
                    length,
                    address,
                    root: resources - address,
                    file,
                }));
            }
        }
        Ok(None)
    }

    fn read(&self, offset: u32, length: u32) -> io::Result<Vec<u8>> {
        let end = offset.checked_add(length).filter(|&end| end <= self.length);
        if end.is_none() {
            return Err(invalid("resource outside its section"));
        }
        let position = self.position + u64::from(offset);
        read_at(&self.file, position, length as usize)
    }

    /// The names and targets of a table's entries, in file order.
    fn table(&self, offset: u32) -> io::Result<Vec<(u32, u32)>> {
        let start = self
            .root
            .checked_add(offset)
            .ok_or_else(|| invalid("table outside its section"))?;
        let header = self.read(start, TABLE_HEADER)?;
        let count = u32::from(u16_at(&header, 12)) + u32::from(u16_at(&header, 14));
        let length = count * TABLE_ENTRY as u32;
        let entries = self.read(start.saturating_add(TABLE_HEADER), length)?;
        Ok(entries
            .as_chunks::<TABLE_ENTRY>()
            .0
            .iter()
            .map(|entry| (u32_at(entry, 0), u32_at(entry, 4)))
            .collect())
    }

    /// The entries of one resource type; none if the program does not have it.
    fn resources_of_type(&self, wanted: u32) -> io::Result<Vec<(u32, u32)>> {
        let types = self.table(0)?;
        match types.iter().find(|(id, _)| *id == wanted) {
            Some((_, target)) if target & LEADS_TO_TABLE != 0 => {
                self.table(target & !LEADS_TO_TABLE)
            }
            _ => Ok(Vec::new()),
        }
    }

    /// The data of one resource, in the first language it has.
    fn data(&self, mut target: u32) -> io::Result<Vec<u8>> {
        if target & LEADS_TO_TABLE != 0 {
            let languages = self.table(target & !LEADS_TO_TABLE)?;
            target = languages.first().ok_or_else(|| invalid("empty table"))?.1;
        }
        let entry = self
            .root
            .checked_add(target)
            .ok_or_else(|| invalid("resource outside its section"))?;
        let entry = self.read(entry, 8)?;
        let (address, length) = (u32_at(&entry, 0), u32_at(&entry, 4));
        if length > MAX_PICTURE_BYTES {
            return Err(invalid("resource too large"));
        }
        let offset = address
            .checked_sub(self.address)
            .ok_or_else(|| invalid("resource outside its section"))?;
        self.read(offset, length)
    }
}

pub struct IconResources {
    section: Option<Section>,
    /// Where to find the size list of each icon.
    icons: Vec<u32>,
    /// Where to find each picture, by the number the size lists use.
    pictures: HashMap<u32, u32>,
}

impl IconResources {
    pub fn read(file: File) -> io::Result<Self> {
        let Some(section) = Section::find(file)? else {
            return Ok(Self {
                section: None,
                icons: Vec::new(),
                pictures: HashMap::new(),
            });
        };
        let icons = section.resources_of_type(ICON)?;
        let pictures = section.resources_of_type(PICTURE)?;
        Ok(Self {
            section: Some(section),
            icons: icons.into_iter().map(|(_, target)| target).collect(),
            pictures: pictures.into_iter().collect(),
        })
    }

    pub fn icon_count(&self) -> usize {
        self.icons.len()
    }

    /// One icon with all its sizes as the contents of an `.ico` file.
    pub fn ico(&self, index: usize) -> io::Result<Vec<u8>> {
        let (Some(section), Some(&target)) = (&self.section, self.icons.get(index)) else {
            return Err(invalid("no such icon"));
        };
        let picture = |number: u16| {
            let target = self.pictures.get(&u32::from(number))?;
            section.data(*target).ok()
        };
        ico::from_group(&section.data(target)?, picture)
            .ok_or_else(|| invalid("icon without pictures"))
    }
}
