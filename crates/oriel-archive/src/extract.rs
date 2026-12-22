use super::{
    encryption::{AesField, Cipher},
    ArchiveError, Crc32, ZipPassword,
};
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
    pub(crate) check_byte: u8,
    pub(crate) aes: Option<AesField>,
    pub(crate) safe_path: bool,
    pub(crate) directory_start: u64,
}

impl Member {
    pub fn has_crc(&self) -> bool {
        self.aes.is_none_or(|a| !a.ae2)
    }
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
    extract_with_password(reader, writer, member, size, cancel, (input, output), None)
}

fn start(
    reader: &mut (impl Read + Seek),
    member: &Member,
    password: Option<ZipPassword<'_>>,
) -> Result<(Cipher, u64), ArchiveError> {
    if member.encrypted && password.is_none() {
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
    if word(6) & 0x2040 != 0 {
        return Err(ArchiveError::Unsupported);
    }
    if (word(6) & 1 != 0) != member.encrypted {
        return Err(ArchiveError::Corrupt);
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
    Cipher::start(reader, member, password)
}

/// True only after a full integrity check. Header hits alone are provisional.
pub fn verify_password(
    reader: &mut (impl Read + Seek),
    entries: &[super::ExtractionEntry],
    password: ZipPassword<'_>,
    cancel: impl Fn() -> bool,
) -> Result<bool, ArchiveError> {
    let encrypted = entries
        .iter()
        .filter(|e| e.member.encrypted && !e.directory);
    let sample = encrypted
        .clone()
        .min_by_key(|e| (e.size == 0, e.size))
        .ok_or(ArchiveError::Unsupported)?;
    let member = &sample.member;
    if cancel() {
        return Err(ArchiveError::Cancelled);
    }
    if sample.size > 64 << 20 {
        if member.aes.is_some() {
            start(reader, member, Some(password))?;
            return Ok(false);
        }
        // Always include the smallest member, even if it occurs late in the directory.
        let others = encrypted.filter(|e| !std::ptr::eq(*e, sample) && e.member.aes.is_none());
        for entry in std::iter::once(sample).chain(others).take(32) {
            if cancel() {
                return Err(ArchiveError::Cancelled);
            }
            let (mut cipher, packed) = start(reader, &entry.member, Some(password))?;
            if entry.member.method == 8 && entry.size != 0 {
                let result = inflate_data(
                    reader.take(packed),
                    &mut cipher,
                    (&mut vec![0; 65536], &mut vec![0; 65536]),
                    &cancel,
                    |_| Ok(()),
                    true,
                );
                match result {
                    Err(ArchiveError::Corrupt) => return Err(ArchiveError::Encrypted),
                    result => result?,
                }
            }
        }
        return Ok(false);
    }
    match extract_with_password(
        reader,
        &mut std::io::sink(),
        member,
        sample.size,
        cancel,
        (&mut vec![0; 65536], &mut vec![0; 65536]),
        Some(password),
    ) {
        Err(ArchiveError::Corrupt) if member.aes.is_none() => Err(ArchiveError::Encrypted),
        result => result.map(|()| sample.size != 0 || member.aes.is_some()),
    }
}
pub fn extract_with_password(
    reader: &mut (impl Read + Seek),
    writer: &mut impl Write,
    member: &Member,
    size: u64,
    cancel: impl Fn() -> bool,
    (input, output): (&mut [u8], &mut [u8]),
    password: Option<ZipPassword<'_>>,
) -> Result<(), ArchiveError> {
    if cancel() {
        return Err(ArchiveError::Cancelled);
    }
    if input.is_empty() || output.is_empty() {
        return Err(ArchiveError::Corrupt);
    }
    let (mut cipher, packed) = start(reader, member, password)?;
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
    let mut compressed = reader.take(packed);

    match member.aes.map_or(member.method, |a| a.method) {
        0 if size == packed => {
            while compressed.limit() != 0 {
                if cancel() {
                    return Err(ArchiveError::Cancelled);
                }
                let n = compressed.read(input)?;
                if n == 0 {
                    return Err(ArchiveError::Corrupt);
                }
                cipher.decode(&mut input[..n])?;
                write(&input[..n])?;
            }
        }
        8 => inflate_data(
            compressed,
            &mut cipher,
            (input, output),
            cancel,
            write,
            false,
        )?,
        _ => return Err(ArchiveError::Corrupt),
    }
    cipher.finish(reader)?;
    if remaining != 0 || member.has_crc() && crc.finish() != member.crc {
        return Err(ArchiveError::Corrupt);
    }
    Ok(())
}

fn inflate_data(
    mut compressed: std::io::Take<impl Read>,
    cipher: &mut Cipher,
    (input, output): (&mut [u8], &mut [u8]),
    cancel: impl Fn() -> bool,
    mut write: impl FnMut(&[u8]) -> Result<(), ArchiveError>,
    probe: bool,
) -> Result<(), ArchiveError> {
    let mut state = InflateState::new_boxed(DataFormat::Raw);
    let mut pending = &[][..];
    let mut decoded = 0;
    const LIMIT: u64 = 4 << 20;
    let packed = compressed.limit();
    if probe {
        compressed.set_limit(packed.min(LIMIT));
    }
    loop {
        if cancel() {
            return Err(ArchiveError::Cancelled);
        }
        if probe && pending.is_empty() && compressed.limit() == 0 && packed > LIMIT {
            return Ok(());
        }
        if pending.is_empty() && compressed.limit() != 0 {
            let n = compressed.read(input)?;
            if n == 0 {
                return Err(ArchiveError::Corrupt);
            }
            cipher.decode(&mut input[..n])?;
            pending = &input[..n];
        }
        let capacity = if probe {
            output.len().min((LIMIT - decoded) as usize)
        } else {
            output.len()
        };
        let step = inflate(&mut state, pending, &mut output[..capacity], MZFlush::None);
        let status = step.status.map_err(|_| ArchiveError::Corrupt)?;
        pending = &pending[step.bytes_consumed..];
        write(&output[..step.bytes_written])?;
        if probe {
            decoded += step.bytes_written as u64;
            if decoded >= LIMIT {
                return Ok(());
            }
        }
        if status == MZStatus::StreamEnd {
            // A probe is only used for files larger than the probe limit.
            if probe || !pending.is_empty() || compressed.limit() != 0 {
                return Err(ArchiveError::Corrupt);
            }
            return Ok(());
        }
        if step.bytes_consumed == 0 && step.bytes_written == 0 {
            return Err(ArchiveError::Corrupt);
        }
    }
}
