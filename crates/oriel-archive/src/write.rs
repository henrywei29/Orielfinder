//! Seekable streaming ZIP writer. Files use raw Deflate at level 1 (BestSpeed).
use crate::Crc32;
use miniz_oxide::{
    deflate::{core::CompressorOxide, stream::deflate},
    DataFormat, MZFlush, MZStatus,
};
use std::io::{self, Read, Seek, SeekFrom, Write};

const LIMIT: u64 = u32::MAX as u64;
fn word(buf: &mut [u8], at: usize, v: u16) {
    buf[at..at + 2].copy_from_slice(&v.to_le_bytes());
}
fn dword(buf: &mut [u8], at: usize, v: u64) {
    buf[at..at + 4].copy_from_slice(&(v.min(LIMIT) as u32).to_le_bytes());
}
fn qword(buf: &mut [u8], at: usize, v: u64) {
    buf[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

pub struct ZipWriter<W> {
    out: W,
    directory: Vec<u8>,
    count: u64,
    large: bool,
    input: Vec<u8>,
    output: Vec<u8>,
    compressor: Box<CompressorOxide>,
}
impl<W: Write + Seek> ZipWriter<W> {
    pub fn new(out: W) -> Self {
        let mut compressor = Box::<CompressorOxide>::default();
        compressor.set_format_and_level(DataFormat::Raw, 1);
        Self {
            out,
            directory: Vec::new(),
            count: 0,
            large: false,
            input: vec![0; 1 << 20],
            output: vec![0; 1 << 20],
            compressor,
        }
    }
    /// Timestamp is the packed local DOS (date, time).
    pub fn directory(&mut self, name: &str, timestamp: (u16, u16)) -> io::Result<()> {
        self.entry(
            &format!("{}/", name.trim_end_matches(['\\', '/'])),
            timestamp,
            &mut io::empty(),
            |_| Ok(()),
            true,
        )
    }
    /// The callback receives each input chunk's byte count. An error aborts this entry.
    pub fn file(
        &mut self,
        name: &str,
        timestamp: (u16, u16),
        source: &mut impl Read,
        chunk: impl FnMut(usize) -> io::Result<()>,
    ) -> io::Result<()> {
        self.entry(name, timestamp, source, chunk, false)
    }
    fn entry(
        &mut self,
        name: &str,
        (date, time): (u16, u16),
        source: &mut impl Read,
        mut chunk: impl FnMut(usize) -> io::Result<()>,
        dir: bool,
    ) -> io::Result<()> {
        let name = name.replace('\\', "/");
        let len =
            u16::try_from(name.len()).map_err(|_| io::Error::other("ZIP filename too long"))?;
        let local = self.out.stream_position()?;
        let mut header = [0; 30];
        header[..4].copy_from_slice(b"PK\x03\x04");
        word(&mut header, 4, 20);
        word(&mut header, 6, 0x800);
        word(&mut header, 8, if dir { 0 } else { 8 });
        word(&mut header, 10, time);
        word(&mut header, 12, date);
        word(&mut header, 26, len);
        // Reserve local extra-field space: even an initially small input can grow during a read.
        let mut extra = [0; 20];
        word(&mut extra, 0, 0xffff);
        word(&mut extra, 2, 16);
        if !dir {
            word(&mut header, 28, 20);
        }
        self.out.write_all(&header)?;
        self.out.write_all(name.as_bytes())?;
        let mut original = 0u64;
        let mut compressed = 0u64;
        let mut crc = Crc32::default();
        if !dir {
            self.out.write_all(&extra)?;
            self.compressor.reset();
            loop {
                let n = source.read(&mut self.input)?;
                chunk(n)?;
                crc.update(&self.input[..n]);
                original += n as u64;
                let mut pending = &self.input[..n];
                loop {
                    let step = deflate(
                        &mut self.compressor,
                        pending,
                        &mut self.output,
                        if n == 0 {
                            MZFlush::Finish
                        } else {
                            MZFlush::None
                        },
                    );
                    let status = step
                        .status
                        .map_err(|_| io::Error::other("Deflate failed"))?;
                    self.out.write_all(&self.output[..step.bytes_written])?;
                    compressed += step.bytes_written as u64;
                    pending = &pending[step.bytes_consumed..];
                    if status == MZStatus::StreamEnd || (n != 0 && pending.is_empty()) {
                        break;
                    }
                    if step.bytes_consumed == 0 && step.bytes_written == 0 {
                        return Err(io::Error::other("Deflate stalled"));
                    }
                }
                if n == 0 {
                    break;
                }
            }
        }
        let zip_sizes = original >= LIMIT || compressed >= LIMIT;
        let zip_offset = local >= LIMIT;
        self.large |= zip_sizes || zip_offset;
        let crc = crc.finish();
        dword(&mut header, 14, crc.into());
        dword(&mut header, 18, compressed);
        dword(&mut header, 22, original);
        if zip_sizes {
            word(&mut header, 4, 45);
            header[18..26].fill(255);
            word(&mut extra, 0, 1);
            qword(&mut extra, 4, original);
            qword(&mut extra, 12, compressed);
        }
        if !dir {
            let end = self.out.stream_position()?;
            self.out.seek(SeekFrom::Start(local))?;
            self.out.write_all(&header)?;
            if zip_sizes {
                self.out.seek(SeekFrom::Current(i64::from(len)))?;
                self.out.write_all(&extra)?;
            }
            self.out.seek(SeekFrom::Start(end))?;
        }
        let mut central = [0; 46];
        central[..4].copy_from_slice(b"PK\x01\x02");
        word(&mut central, 4, 45);
        central[6..30].copy_from_slice(&header[4..28]);
        if zip_offset {
            word(&mut central, 6, 45);
        }
        dword(&mut central, 38, if dir { 16 } else { 0 });
        dword(&mut central, 42, local);
        let mut fields = Vec::new();
        if zip_sizes {
            fields.extend(original.to_le_bytes());
            fields.extend(compressed.to_le_bytes());
        }
        if zip_offset {
            fields.extend(local.to_le_bytes());
        }
        if !fields.is_empty() {
            word(&mut central, 30, 4 + fields.len() as u16);
        }
        self.directory.extend(central);
        self.directory.extend(name.bytes());
        if !fields.is_empty() {
            self.directory.extend(1u16.to_le_bytes());
            self.directory.extend((fields.len() as u16).to_le_bytes());
            self.directory.extend(fields);
        }
        self.count += 1;
        Ok(())
    }
    pub fn finish(mut self) -> io::Result<W> {
        let start = self.out.stream_position()?;
        let size = self.directory.len() as u64;
        self.out.write_all(&self.directory)?;
        if self.large || self.count >= 65535 || start >= LIMIT || size >= LIMIT {
            let offset = self.out.stream_position()?;
            let mut end = [0; 56];
            end[..4].copy_from_slice(b"PK\x06\x06");
            qword(&mut end, 4, 44);
            word(&mut end, 12, 45);
            word(&mut end, 14, 45);
            qword(&mut end, 24, self.count);
            qword(&mut end, 32, self.count);
            qword(&mut end, 40, size);
            qword(&mut end, 48, start);
            self.out.write_all(&end)?;
            let mut loc = [0; 20];
            loc[..4].copy_from_slice(b"PK\x06\x07");
            qword(&mut loc, 8, offset);
            dword(&mut loc, 16, 1);
            self.out.write_all(&loc)?;
        }
        let mut end = [0; 22];
        end[..4].copy_from_slice(b"PK\x05\x06");
        let count = self.count.min(65535) as u16;
        word(&mut end, 8, count);
        word(&mut end, 10, count);
        dword(&mut end, 12, size);
        dword(&mut end, 16, start);
        self.out.write_all(&end)?;
        self.out.flush()?;
        Ok(self.out)
    }
}
