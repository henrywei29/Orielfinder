use crate::{natural_sort_key, FsError};

/// Compact owned UTF-16 name (without NUL) and precomputed natural sort key.
/// The display name is a slice into `name`, so toggling extensions allocates nothing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    name: Box<[u16]>,
    pub attributes: u32,
    pub size: u64,
    /// Windows FILETIME ticks (100 ns since 1601-01-01 UTC).
    pub modified: u64,
    pub(crate) sort_key: Box<[u8]>,
}

impl Entry {
    pub fn new(name: Vec<u16>, attributes: u32, size: u64, modified: u64) -> Result<Self, FsError> {
        let sort_key = natural_sort_key(&name)?;
        Ok(Self {
            name: name.into_boxed_slice(),
            attributes,
            size,
            modified,
            sort_key,
        })
    }

    pub(crate) fn unkeyed(name: &[u16], attributes: u32, size: u64, modified: u64) -> Self {
        Self {
            name: name.into(),
            attributes,
            size,
            modified,
            sort_key: Box::default(),
        }
    }

    pub fn name(&self) -> &[u16] {
        &self.name
    }
    pub fn name_string(&self) -> String {
        String::from_utf16_lossy(&self.name)
    }
    pub fn is_dir(&self) -> bool {
        self.attributes & 0x10 != 0
    }
    pub fn is_reparse_point(&self) -> bool {
        self.attributes & 0x400 != 0
    }
    pub fn is_hidden(&self) -> bool {
        self.attributes & 0x2 != 0
    }
    pub fn opacity(&self) -> f32 {
        if self.is_hidden() {
            0.5
        } else {
            1.0
        }
    }

    fn extension_start(&self) -> Option<usize> {
        (!self.is_dir())
            .then(|| self.name.iter().rposition(|&c| c == u16::from(b'.')))
            .flatten()
            .filter(|&i| i > 0)
    }

    pub fn extension(&self) -> &[u16] {
        self.extension_start().map_or(&[], |i| &self.name[i + 1..])
    }

    pub fn display_name(&self, show_file_extensions: bool) -> &[u16] {
        if !show_file_extensions {
            if let Some(i) = self.extension_start() {
                return &self.name[..i];
            }
        }
        &self.name
    }

    /// Payload + entry storage; excludes allocator bookkeeping and Vec spare capacity.
    pub fn storage_bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.name.len() * 2 + self.sort_key.len()
    }
}

pub fn should_hide(attributes: u32, show_hidden: bool) -> bool {
    !show_hidden && attributes & 0x2 != 0
}
