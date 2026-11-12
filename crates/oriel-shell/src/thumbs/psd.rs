//! Embedded JPEG preview of `.psd` / `.psb` files (spec 13 § 内嵌预览抽取, image resource 1036).
//! Pure streaming parser: big-endian reads, never loads the whole file. ID 1033 (BGR order)
//! is deliberately not used.
use std::io::{Read, Seek, SeekFrom};

const MAX_RESOURCES: u64 = 256 * 1024 * 1024;
const MAX_PREVIEW: u32 = 16 * 1024 * 1024;

fn u16_be(r: &mut impl Read) -> Option<u16> {
    let mut b = [0; 2];
    r.read_exact(&mut b).ok()?;
    Some(u16::from_be_bytes(b))
}
fn u32_be(r: &mut impl Read) -> Option<u32> {
    let mut b = [0; 4];
    r.read_exact(&mut b).ok()?;
    Some(u32::from_be_bytes(b))
}

/// Returns the JPEG bytes of the thumbnail resource, or `None` at the first failed step.
pub fn embedded_jpeg<R: Read + Seek>(r: &mut R) -> Option<Vec<u8>> {
    let len = r.seek(SeekFrom::End(0)).ok()?;
    r.seek(SeekFrom::Start(0)).ok()?;
    let mut header = [0u8; 26];
    r.read_exact(&mut header).ok()?;
    let version = u16::from_be_bytes([header[4], header[5]]);
    if &header[..4] != b"8BPS" || !(1..=2).contains(&version) {
        return None;
    }
    let color_mode = u32_be(r)?;
    r.seek(SeekFrom::Current(i64::from(color_mode))).ok()?;
    let resources = u64::from(u32_be(r)?);
    let start = r.stream_position().ok()?;
    if resources == 0 || resources > MAX_RESOURCES || start.checked_add(resources)? > len {
        return None;
    }
    let end = start + resources;
    while r.stream_position().ok()? + 12 <= end {
        let mut signature = [0u8; 4];
        r.read_exact(&mut signature).ok()?;
        if &signature != b"8BIM" {
            return None;
        }
        let id = u16_be(r)?;
        let mut name_len = [0u8; 1];
        r.read_exact(&mut name_len).ok()?;
        // Pascal string: length byte + text, padded so the whole field has even length.
        let name_field = (1 + u64::from(name_len[0])).next_multiple_of(2);
        r.seek(SeekFrom::Current(name_field as i64 - 1)).ok()?;
        let size = u32_be(r)?;
        let data = r.stream_position().ok()?;
        if data.checked_add(u64::from(size))? > end {
            return None;
        }
        if id == 1036 {
            if size <= 28 || size > MAX_PREVIEW {
                return None;
            }
            let format = u32_be(r)?;
            if format != 1 {
                return None; // only kJpegRGB
            }
            r.seek(SeekFrom::Start(data + 28)).ok()?;
            let mut jpeg = vec![0; (size - 28) as usize];
            r.read_exact(&mut jpeg).ok()?;
            return jpeg.starts_with(&[0xFF, 0xD8]).then_some(jpeg);
        }
        r.seek(SeekFrom::Start(data + u64::from(size).next_multiple_of(2)))
            .ok()?;
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Cursor;

    pub(crate) fn resource(id: u16, name: &[u8], data: &[u8]) -> Vec<u8> {
        let mut out = b"8BIM".to_vec();
        out.extend_from_slice(&id.to_be_bytes());
        out.push(name.len() as u8);
        out.extend_from_slice(name);
        if (1 + name.len()) % 2 == 1 {
            out.push(0);
        }
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
        out
    }
    pub(crate) fn thumb(format: u32, jpeg: &[u8]) -> Vec<u8> {
        let mut out = format.to_be_bytes().to_vec();
        out.extend_from_slice(&[0; 24]);
        out.extend_from_slice(jpeg);
        out
    }
    pub(crate) fn psd(version: u16, resources: &[Vec<u8>]) -> Vec<u8> {
        let mut out = b"8BPS".to_vec();
        out.extend_from_slice(&version.to_be_bytes());
        out.extend_from_slice(&[0; 20]);
        out.extend_from_slice(&3u32.to_be_bytes()); // colour mode data
        out.extend_from_slice(&[1, 2, 3]);
        let body: Vec<u8> = resources.concat();
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(&body);
        out.extend_from_slice(b"layer data follows");
        out
    }

    #[test]
    fn finds_resource_1036_after_others_and_skips_1033() {
        let jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3];
        let file = psd(
            1,
            &[
                resource(1005, b"abc", &[9; 5]),
                resource(1033, b"", &thumb(1, &[0xFF, 0xD8, 7])),
                resource(1036, b"x", &thumb(1, &jpeg)),
            ],
        );
        assert_eq!(embedded_jpeg(&mut Cursor::new(file)), Some(jpeg.to_vec()));
        let psb = psd(2, &[resource(1036, b"", &thumb(1, &jpeg))]);
        assert_eq!(embedded_jpeg(&mut Cursor::new(psb)), Some(jpeg.to_vec()));
    }

    #[test]
    fn rejects_every_malformed_step() {
        let jpeg = [0xFF, 0xD8, 1];
        let good = psd(1, &[resource(1036, b"", &thumb(1, &jpeg))]);
        assert!(embedded_jpeg(&mut Cursor::new(good.clone())).is_some());
        // Truncated anywhere inside the header/resources.
        for len in 0..good.len() - b"layer data follows".len() {
            assert!(
                embedded_jpeg(&mut Cursor::new(good[..len].to_vec())).is_none(),
                "{len}"
            );
        }
        let cases = [
            psd(3, &[resource(1036, b"", &thumb(1, &jpeg))]),
            psd(1, &[resource(1036, b"", &thumb(0, &jpeg))]),
            psd(1, &[resource(1036, b"", &thumb(1, &[0x89, b'P']))]),
            psd(1, &[resource(1036, b"", &[0; 28])]),
            psd(1, &[resource(1033, b"", &thumb(1, &jpeg))]),
            psd(1, &[]),
        ];
        for case in cases {
            assert!(embedded_jpeg(&mut Cursor::new(case)).is_none());
        }
        let mut bad_magic = good.clone();
        bad_magic[0] = b'X';
        assert!(embedded_jpeg(&mut Cursor::new(bad_magic)).is_none());
        let mut bad_sig = good.clone();
        let at = good.windows(4).position(|w| w == b"8BIM").unwrap();
        bad_sig[at] = b'X';
        assert!(embedded_jpeg(&mut Cursor::new(bad_sig)).is_none());
        // Resource size beyond the section end.
        let mut oversize = good;
        let size_at = at + 4 + 2 + 2;
        oversize[size_at..size_at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(embedded_jpeg(&mut Cursor::new(oversize)).is_none());
    }
}
