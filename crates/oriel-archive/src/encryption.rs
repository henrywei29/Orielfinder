//! Per-member ZIP framing. Only the platform provider owns the AES and HMAC keys.
use super::{ArchiveError, Member, CRC_TABLE};
use std::io::Read;

pub trait Crypto {
    fn derive(
        &self,
        password: &[u8],
        salt: &[u8],
        iterations: u64,
        key_bytes: usize,
        verifier: [u8; 2],
    ) -> Result<Box<dyn Aes>, ArchiveError>;
}
pub trait Aes {
    fn authenticate(&mut self, ciphertext: &[u8]) -> Result<(), ArchiveError>;
    fn encrypt_blocks(&self, counters: &[u8], output: &mut [u8]) -> Result<(), ArchiveError>;
    fn finish(&mut self) -> Result<[u8; 20], ArchiveError>;
}
#[derive(Clone, Copy)]
pub struct ZipPassword<'a> {
    bytes: &'a [u8],
    crypto: &'a dyn Crypto,
}
impl<'a> ZipPassword<'a> {
    pub fn new(bytes: &'a [u8], crypto: &'a dyn Crypto) -> Self {
        Self { bytes, crypto }
    }
}
#[derive(Debug, Clone, Copy)]
pub(crate) struct AesField {
    pub method: u16,
    pub ae2: bool,
    key_bytes: u8,
}
impl AesField {
    pub fn parse(data: &[u8]) -> Result<Self, ArchiveError> {
        let &[version @ (1 | 2), 0, b'A', b'E', strength @ 1..=3, lo, hi] = data else {
            return Err(ArchiveError::Unsupported);
        };
        Ok(Self {
            method: u16::from_le_bytes([lo, hi]),
            ae2: version == 2,
            key_bytes: 8 * (strength + 1),
        })
    }
}

pub(super) struct Traditional(u32, u32, u32);
// Best effort in safe Rust: keep the writes observable. This cannot erase
// compiler-generated copies or guarantee that registers have been cleared.
impl Drop for Traditional {
    fn drop(&mut self) {
        (self.0, self.1, self.2) = (0, 0, 0);
        std::hint::black_box(self);
    }
}
impl Traditional {
    fn update(&mut self, b: u8) {
        let crc = |key: u32, byte: u8| (key >> 8) ^ CRC_TABLE[((key as u8) ^ byte) as usize];
        self.0 = crc(self.0, b);
        self.1 = self
            .1
            .wrapping_add(self.0 & 255)
            .wrapping_mul(134775813)
            .wrapping_add(1);
        self.2 = crc(self.2, (self.1 >> 24) as u8);
    }
    fn decode(&mut self, data: &mut [u8]) {
        for byte in data {
            let t = (self.2 & 0xffff) | 2;
            *byte ^= ((t * (t ^ 1)) >> 8) as u8;
            self.update(*byte);
        }
    }
}
pub(super) enum Cipher {
    Plain,
    Traditional(Traditional),
    Aes {
        engine: Box<dyn Aes>,
        counter: u128,
        counters: Vec<u8>,
        stream: Vec<u8>,
        used: usize,
    },
}
impl Drop for Cipher {
    fn drop(&mut self) {
        if let Self::Aes { stream, .. } = self {
            stream.fill(0);
            std::hint::black_box(stream.as_slice());
        }
    }
}
impl Cipher {
    pub fn start(
        reader: &mut impl Read,
        member: &Member,
        password: Option<ZipPassword<'_>>,
    ) -> Result<(Self, u64), ArchiveError> {
        if !member.encrypted {
            return Ok((Self::Plain, member.compressed));
        }
        let password = password.ok_or(ArchiveError::Encrypted)?;
        if let Some(aes) = member.aes {
            let len = usize::from(aes.key_bytes) / 2;
            let size = member
                .compressed
                .checked_sub(len as u64 + 2 + 10)
                .ok_or(ArchiveError::Corrupt)?;
            let mut salt = [0; 16];
            let mut verifier = [0; 2];
            reader.read_exact(&mut salt[..len])?;
            reader.read_exact(&mut verifier)?;
            let engine = password.crypto.derive(
                password.bytes,
                &salt[..len],
                1000,
                usize::from(aes.key_bytes),
                verifier,
            )?;
            Ok((
                Self::Aes {
                    engine,
                    counter: 1,
                    counters: vec![],
                    stream: vec![],
                    used: 0,
                },
                size,
            ))
        } else {
            let size = member
                .compressed
                .checked_sub(12)
                .ok_or(ArchiveError::Corrupt)?;
            let mut keys = Traditional(0x12345678, 0x23456789, 0x34567890);
            for &b in password.bytes {
                keys.update(b);
            }
            let mut header = [0; 12];
            reader.read_exact(&mut header)?;
            keys.decode(&mut header);
            if header[11] != member.check_byte {
                return Err(ArchiveError::Encrypted);
            }
            Ok((Self::Traditional(keys), size))
        }
    }
    pub fn decode(&mut self, mut data: &mut [u8]) -> Result<(), ArchiveError> {
        match self {
            Self::Plain => {}
            Self::Traditional(keys) => keys.decode(data),
            Self::Aes {
                engine,
                counter,
                counters,
                stream,
                used,
            } => {
                engine.authenticate(data)?;
                while !data.is_empty() {
                    if *used == stream.len() {
                        // One ECB call for the whole buffer. Preserve unused bytes on short reads.
                        let len = data.len().next_multiple_of(16);
                        counters.resize(len, 0);
                        if stream.len() != len {
                            stream.fill(0);
                            std::hint::black_box(stream.as_slice());
                            stream.resize(len, 0);
                        }
                        for block in counters.as_chunks_mut::<16>().0 {
                            block.copy_from_slice(&counter.to_le_bytes());
                            *counter += 1;
                        }
                        engine.encrypt_blocks(counters, stream)?;
                        *used = 0;
                    }
                    let n = data.len().min(stream.len() - *used);
                    for (byte, key) in data[..n].iter_mut().zip(&stream[*used..]) {
                        *byte ^= key;
                    }
                    *used += n;
                    data = &mut data[n..];
                }
            }
        }
        Ok(())
    }
    pub fn finish(&mut self, reader: &mut impl Read) -> Result<(), ArchiveError> {
        if let Self::Aes { engine, .. } = self {
            let mut tag = [0; 10];
            reader.read_exact(&mut tag)?;
            let digest = engine.finish()?;
            if tag
                .iter()
                .zip(digest)
                .fold(0, |diff, (a, b)| diff | (a ^ b))
                != 0
            {
                return Err(ArchiveError::Corrupt);
            }
        }
        Ok(())
    }
}
