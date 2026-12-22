//! Entries listed by the native 7z / RAR engine, on the same tree as ZIP.
use super::{index::Leaf, safe_relative_path, ArchiveError, ArchiveIndex};

/// What it takes to read one entry back from the engine.
#[derive(Debug)]
pub struct NativeMember {
    /// The engine's own spelling, which is also its lookup key.
    pub name: String,
    /// Unknown for RAR and for entries that share a compressed block.
    pub compressed: Option<u64>,
    /// Absent when the format does not promise a CRC-32.
    pub crc: Option<u32>,
    /// The engine can decode this entry without decoding others first.
    pub direct: bool,
    pub encrypted: bool,
    safe_path: bool,
}
impl NativeMember {
    pub fn has_safe_path(&self) -> bool {
        self.safe_path
    }
}

/// One record as the engine reports it.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeEntry<'a> {
    pub name: &'a str,
    pub directory: bool,
    pub encrypted: bool,
    /// Windows attribute bits; only the low byte is kept.
    pub attributes: u32,
    /// UTC FILETIME, 0 when not recorded.
    pub modified: u64,
    pub size: u64,
    pub compressed: Option<u64>,
    pub crc: Option<u32>,
    pub direct: bool,
}

pub struct NativeIndexBuilder {
    index: ArchiveIndex,
    limit: usize,
    shared_blocks: bool,
}
impl NativeIndexBuilder {
    pub fn new(limit: usize) -> Self {
        let mut index = ArchiveIndex::empty(0, 0);
        index.native = true;
        Self {
            index,
            limit,
            shared_blocks: false,
        }
    }
    pub fn add(&mut self, e: NativeEntry<'_>) -> Result<(), ArchiveError> {
        self.index.entry_count += 1;
        if self.index.entry_count > self.limit {
            return Err(ArchiveError::EntryLimit);
        }
        self.index.directory_bytes += e.name.len() as u64;
        self.index.encrypted |= e.encrypted;
        // tar and 7-Zip both store "./name"; "." itself is the archive root.
        let parts = || {
            e.name
                .split(['/', '\\'])
                .filter(|p| !p.is_empty() && *p != ".")
        };
        if parts().next().is_none() {
            return Ok(());
        }
        self.shared_blocks |= !e.directory && e.size != 0 && !e.direct;
        let safe_path = !e.name.starts_with(['/', '\\'])
            && safe_relative_path(&parts().collect::<Vec<_>>().join("/"));
        self.index.insert(
            parts(),
            self.limit,
            Leaf {
                directory: e.directory,
                attributes: e.attributes,
                modified: e.modified,
                size: if e.directory { 0 } else { e.size },
                compressed: e.compressed.unwrap_or(0),
                member: None,
                native: Some(Box::new(NativeMember {
                    name: e.name.to_owned(),
                    compressed: e.compressed,
                    crc: e.crc,
                    direct: e.direct,
                    encrypted: e.encrypted,
                    safe_path,
                })),
            },
        )
    }
    pub fn finish(mut self) -> ArchiveIndex {
        // A shared block's packed size is booked on its first entry, so no entry's is its own.
        if self.shared_blocks {
            for node in &mut self.index.nodes {
                if let Some(native) = &mut node.native {
                    native.compressed = None;
                }
            }
        }
        self.index.finish();
        self.index
    }
}

/// Returns true for solid RARs, where later entries need the earlier ones decoded first.
/// `head` is the start of the file. An unrecognised header, such as an encrypted one, counts
/// as solid, which only costs time.
pub fn rar_is_solid(head: &[u8]) -> bool {
    fn vint(bytes: &mut &[u8]) -> Option<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let (&b, rest) = bytes.split_first()?;
            *bytes = rest;
            value |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }
    let rar5 = |mut rest: &[u8]| {
        rest = rest.get(4..)?; // header CRC
        let _size = vint(&mut rest)?;
        if vint(&mut rest)? != 1 {
            return None; // not the main archive header
        }
        if vint(&mut rest)? & 1 != 0 {
            vint(&mut rest)?; // extra area size
        }
        let flags = vint(&mut rest)?;
        Some(flags & 4 != 0)
    };
    let rar4 = |rest: &[u8]| {
        let flags = *rest.get(3).filter(|_| rest.get(2) == Some(&0x73))?;
        Some(flags & 8 != 0)
    };
    if let Some(rest) = head.strip_prefix(b"Rar!\x1a\x07\x01\x00") {
        rar5(rest)
    } else {
        head.strip_prefix(b"Rar!\x1a\x07\x00").and_then(rar4)
    }
    .unwrap_or(true)
}
