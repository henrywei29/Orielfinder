use super::{ArchiveError, Crc32};
use miniz_oxide::{
    inflate::stream::{inflate, InflateState},
    DataFormat, MZFlush, MZStatus,
};
use std::io::{Read, Seek, SeekFrom, Write};

#[derive(Debug)]
pub struct Member {
    pub local: u64,
    pub compressed: u64,
    pub method: u16,
    pub crc: u32,
    pub encrypted: bool,
    pub(crate) safe_path: bool,
    pub(crate) directory_start: u64,
}

impl Member {
    pub fn has_safe_path(&self) -> bool {
        self.safe_path
    }
}

/// Stream a directory-indexed member. Descriptor archives leave the three size/CRC
/// fields in the local header unset, so the directory supplies all three limits.
pub fn extract_entry(
    reader: &mut (impl Read + Seek),
    writer: &mut impl Write,
    member: &Member,
    size: u64,
    cancel: impl Fn() -> bool,
) -> Result<(), ArchiveError> {
    extract_buffered(
        reader,
        writer,
        member,
        size,
        cancel,
        &mut vec![0; 65536],
        &mut vec![0; 65536],
    )
}
pub fn extract_buffered(
    reader: &mut (impl Read + Seek),
    writer: &mut impl Write,
    member: &Member,
    size: u64,
    cancel: impl Fn() -> bool,
    input: &mut [u8],
    output: &mut [u8],
) -> Result<(), ArchiveError> {
    if cancel() {
        return Err(ArchiveError::Cancelled);
    }
    if input.is_empty() || output.is_empty() {
        return Err(ArchiveError::Corrupt);
    }
    if member.encrypted {
        return Err(ArchiveError::Encrypted);
    }
    if !member.safe_path {
        return Err(ArchiveError::Corrupt);
    }
    reader.seek(SeekFrom::Start(member.local))?;
    let mut header = [0; 30];
    reader.read_exact(&mut header)?;
    let word = |i| u16::from_le_bytes([header[i], header[i + 1]]);
    if &header[..4] != b"PK\x03\x04" || word(8) != member.method {
        return Err(ArchiveError::Corrupt);
    }
    if word(6) & 0x41 != 0 {
        return Err(ArchiveError::Encrypted);
    }
    let payload = member
        .local
        .checked_add(30 + u64::from(word(26)) + u64::from(word(28)))
        .ok_or(ArchiveError::Corrupt)?;
    if payload
        .checked_add(member.compressed)
        .is_none_or(|end| end > member.directory_start)
    {
        return Err(ArchiveError::Corrupt);
    }
    reader.seek(SeekFrom::Start(payload))?;
    let mut crc = Crc32::default();
    let mut remaining = size;
    let mut write = |bytes: &[u8]| -> Result<(), ArchiveError> {
        remaining = remaining
            .checked_sub(bytes.len() as u64)
            .ok_or(ArchiveError::Corrupt)?;
        writer.write_all(bytes)?;
        crc.update(bytes);
        Ok(())
    };
    let mut compressed = reader.take(member.compressed);

    match member.method {
        0 if size == member.compressed => {
            while compressed.limit() != 0 {
                if cancel() {
                    return Err(ArchiveError::Cancelled);
                }
                let n = compressed.read(input)?;
                if n == 0 {
                    return Err(ArchiveError::Corrupt);
                }
                write(&input[..n])?;
            }
        }
        8 => {
            let mut state = InflateState::new_boxed(DataFormat::Raw);

            let mut pending = &[][..];
            loop {
                if cancel() {
                    return Err(ArchiveError::Cancelled);
                }
                if pending.is_empty() && compressed.limit() != 0 {
                    let n = compressed.read(input)?;
                    if n == 0 {
                        return Err(ArchiveError::Corrupt);
                    }
                    pending = &input[..n];
                }
                let step = inflate(&mut state, pending, output, MZFlush::None);
                let status = step.status.map_err(|_| ArchiveError::Corrupt)?;
                pending = &pending[step.bytes_consumed..];
                write(&output[..step.bytes_written])?;
                if status == MZStatus::StreamEnd {
                    if !pending.is_empty() || compressed.limit() != 0 {
                        return Err(ArchiveError::Corrupt);
                    }
                    break;
                }
                if step.bytes_consumed == 0 && step.bytes_written == 0 {
                    return Err(ArchiveError::Corrupt);
                }
            }
        }
        _ => return Err(ArchiveError::Corrupt),
    }
    if remaining != 0 || crc.finish() != member.crc {
        return Err(ArchiveError::Corrupt);
    }
    Ok(())
}
