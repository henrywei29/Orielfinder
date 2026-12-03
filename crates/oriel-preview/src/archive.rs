//! M6 preview facade over the shared ZIP directory reader.
use oriel_archive::{read_index, summarize, ArchiveError, CodePageDecoder};
pub use oriel_archive::{Archive, ArchiveRow};
use std::io::{self, Read, Seek};
pub const ENTRY_LIMIT: usize = 10_000;
#[derive(Debug, PartialEq, Eq)]
pub enum ZipError {
    Corrupt,
    Encrypted,
    EntryLimit,
    Io,
}

impl From<io::Error> for ZipError {
    fn from(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            Self::Corrupt
        } else {
            Self::Io
        }
    }
}

pub fn read_zip(
    reader: &mut (impl Read + Seek),
    page: u32,
    entry_limit: usize,
    ansi: impl Fn(u32, &[u8], bool) -> Option<String>,
    cancelled: impl Fn() -> bool,
) -> Result<Archive, ZipError> {
    struct Decoder<F>(F);
    impl<F: Fn(u32, &[u8], bool) -> Option<String>> CodePageDecoder for Decoder<F> {
        fn decode_code_page(&self, page: u32, b: &[u8]) -> Option<String> {
            (self.0)(page, b, true)
        }
        fn system_ansi_code_page(&self) -> u32 {
            0
        }
    }
    read_index(
        reader,
        page,
        entry_limit,
        &Decoder(ansi),
        cancelled,
        |_, _| 0,
    )
    .map(summarize)
    .map_err(|e| match e {
        ArchiveError::MultiDisk | ArchiveError::Corrupt => ZipError::Corrupt,
        ArchiveError::Encrypted => ZipError::Encrypted,
        ArchiveError::EntryLimit | ArchiveError::DirectoryTooLarge => ZipError::EntryLimit,
        ArchiveError::Io(..) | ArchiveError::Cancelled => ZipError::Io,
    })
}
