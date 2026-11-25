//! Lossless JPEG rotation: rewrite (or add) the EXIF `Orientation` tag (0x0112).
//!
//! The pixels are never touched. Three cases:
//! - an existing IFD0 `Orientation` entry is patched in place (2 bytes);
//! - an EXIF block without the tag gets a copy of IFD0 (plus the new entry) appended to the
//!   end of its TIFF data and the header points at the copy — every other offset stays valid,
//!   so maker notes and sub-IFDs survive untouched;
//! - a file without EXIF gets a minimal APP1 segment after SOI / APP0.
use crate::quicklook::Rotation;

const ORIENTATION: u16 = 0x0112;
const SHORT: u16 = 3;
const EXIF_ID: &[u8; 6] = b"Exif\0\0";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExifError {
    NotJpeg,
    Truncated,
    BadExif,
    TooLarge,
}

#[derive(Clone, Copy)]
struct Order(bool); // true = little endian ("II")

impl Order {
    fn u16(self, b: &[u8], at: usize) -> Option<u16> {
        let v = b.get(at..at + 2)?;
        Some(if self.0 {
            u16::from_le_bytes([v[0], v[1]])
        } else {
            u16::from_be_bytes([v[0], v[1]])
        })
    }
    fn u32(self, b: &[u8], at: usize) -> Option<u32> {
        let v = b.get(at..at + 4)?;
        let v = [v[0], v[1], v[2], v[3]];
        Some(if self.0 {
            u32::from_le_bytes(v)
        } else {
            u32::from_be_bytes(v)
        })
    }
    fn put16(self, v: u16) -> [u8; 2] {
        if self.0 {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    }
    fn put32(self, v: u32) -> [u8; 4] {
        if self.0 {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    }
}

/// One JPEG marker segment before the scan data: marker byte, start of the `FF xx`
/// marker, payload range (after the 2-byte length).
struct Segment {
    marker: u8,
    start: usize,
    payload: std::ops::Range<usize>,
}

fn segments(jpeg: &[u8]) -> Result<Vec<Segment>, ExifError> {
    if jpeg.len() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return Err(ExifError::NotJpeg);
    }
    let mut out = Vec::new();
    let mut at = 2;
    loop {
        // Fill bytes (repeated 0xFF) are allowed before a marker.
        while jpeg.get(at) == Some(&0xFF) && jpeg.get(at + 1) == Some(&0xFF) {
            at += 1;
        }
        if jpeg.get(at) != Some(&0xFF) {
            return Err(ExifError::Truncated);
        }
        let marker = *jpeg.get(at + 1).ok_or(ExifError::Truncated)?;
        if marker == 0xDA || marker == 0xD9 {
            return Ok(out); // start of scan / end of image: metadata ends here
        }
        if (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            at += 2;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([
            *jpeg.get(at + 2).ok_or(ExifError::Truncated)?,
            *jpeg.get(at + 3).ok_or(ExifError::Truncated)?,
        ]));
        if len < 2 || at + 2 + len > jpeg.len() {
            return Err(ExifError::Truncated);
        }
        out.push(Segment {
            marker,
            start: at,
            payload: at + 4..at + 2 + len,
        });
        at += 2 + len;
    }
}

/// The current EXIF orientation (1 when absent / unreadable).
pub fn jpeg_orientation(jpeg: &[u8]) -> u16 {
    let Ok(segments) = segments(jpeg) else {
        return 1;
    };
    segments
        .iter()
        .find(|s| s.marker == 0xE1 && jpeg[s.payload.clone()].starts_with(EXIF_ID))
        .and_then(|s| {
            let tiff = &jpeg[s.payload.start + 6..s.payload.end];
            let (order, entry) = find_orientation(tiff).ok()??;
            order.u16(tiff, entry + 8)
        })
        .filter(|v| (1..=8).contains(v))
        .unwrap_or(1)
}

/// `Ok(Some((order, entry offset)))` when IFD0 holds an Orientation SHORT.
#[allow(clippy::type_complexity)]
fn find_orientation(tiff: &[u8]) -> Result<Option<(Order, usize)>, ExifError> {
    let (order, ifd) = header(tiff)?;
    let count = usize::from(order.u16(tiff, ifd).ok_or(ExifError::BadExif)?);
    for i in 0..count {
        let entry = ifd + 2 + i * 12;
        let tag = order.u16(tiff, entry).ok_or(ExifError::BadExif)?;
        if tag == ORIENTATION {
            let kind = order.u16(tiff, entry + 2).ok_or(ExifError::BadExif)?;
            let n = order.u32(tiff, entry + 4).ok_or(ExifError::BadExif)?;
            return if kind == SHORT && n == 1 {
                Ok(Some((order, entry)))
            } else {
                Err(ExifError::BadExif)
            };
        }
    }
    Ok(None)
}

fn header(tiff: &[u8]) -> Result<(Order, usize), ExifError> {
    let order = match tiff.get(0..2) {
        Some(b"II") => Order(true),
        Some(b"MM") => Order(false),
        _ => return Err(ExifError::BadExif),
    };
    if order.u16(tiff, 2) != Some(42) {
        return Err(ExifError::BadExif);
    }
    let ifd = order.u32(tiff, 4).ok_or(ExifError::BadExif)? as usize;
    if ifd < 8 || ifd + 2 > tiff.len() {
        return Err(ExifError::BadExif);
    }
    Ok((order, ifd))
}

/// The rotated file's bytes (the input is never modified). `turns` = clockwise quarter
/// turns applied on top of the orientation currently displayed.
pub fn rotate_jpeg(jpeg: &[u8], rotation: Rotation) -> Result<Vec<u8>, ExifError> {
    let segments = segments(jpeg)?;
    let exif = segments
        .iter()
        .find(|s| s.marker == 0xE1 && jpeg[s.payload.clone()].starts_with(EXIF_ID));
    let Some(exif) = exif else {
        // No EXIF: a minimal APP1 after SOI, or after a leading JFIF APP0.
        let at = segments
            .first()
            .filter(|s| s.marker == 0xE0)
            .map_or(2, |s| s.payload.end);
        let mut out = Vec::with_capacity(jpeg.len() + 40);
        out.extend_from_slice(&jpeg[..at]);
        out.extend_from_slice(&minimal_app1(rotation.exif_orientation(1)));
        out.extend_from_slice(&jpeg[at..]);
        return Ok(out);
    };
    let tiff_start = exif.payload.start + 6;
    let tiff = &jpeg[tiff_start..exif.payload.end];
    if let Some((order, entry)) = find_orientation(tiff)? {
        let current = order.u16(tiff, entry + 8).ok_or(ExifError::BadExif)?;
        let next = rotation.exif_orientation(current);
        let mut out = jpeg.to_vec();
        out[tiff_start + entry + 8..tiff_start + entry + 10].copy_from_slice(&order.put16(next));
        return Ok(out);
    }
    // Relocate IFD0 (with the new entry inserted in tag order) to the end of the TIFF data.
    let (order, ifd) = header(tiff)?;
    let count = usize::from(order.u16(tiff, ifd).ok_or(ExifError::BadExif)?);
    let entries_end = ifd + 2 + count * 12;
    let next_ifd = order.u32(tiff, entries_end).ok_or(ExifError::BadExif)?;
    let mut new_ifd = Vec::with_capacity(2 + (count + 1) * 12 + 4);
    new_ifd.extend_from_slice(&order.put16(count as u16 + 1));
    let mut inserted = false;
    let push_orientation = |buf: &mut Vec<u8>| {
        buf.extend_from_slice(&order.put16(ORIENTATION));
        buf.extend_from_slice(&order.put16(SHORT));
        buf.extend_from_slice(&order.put32(1));
        buf.extend_from_slice(&order.put16(rotation.exif_orientation(1)));
        buf.extend_from_slice(&[0, 0]);
    };
    for i in 0..count {
        let entry = ifd + 2 + i * 12;
        let tag = order.u16(tiff, entry).ok_or(ExifError::BadExif)?;
        if !inserted && tag > ORIENTATION {
            push_orientation(&mut new_ifd);
            inserted = true;
        }
        new_ifd.extend_from_slice(&tiff[entry..entry + 12]);
    }
    if !inserted {
        push_orientation(&mut new_ifd);
    }
    new_ifd.extend_from_slice(&order.put32(next_ifd));
    // TIFF offsets must be word aligned.
    let pad = tiff.len() % 2;
    let new_offset = tiff.len() + pad;
    let new_len = exif.payload.len() + pad + new_ifd.len();
    if new_len + 2 > usize::from(u16::MAX) || new_offset > u32::MAX as usize {
        return Err(ExifError::TooLarge);
    }
    let mut out = Vec::with_capacity(jpeg.len() + pad + new_ifd.len());
    out.extend_from_slice(&jpeg[..exif.start + 2]);
    out.extend_from_slice(&((new_len + 2) as u16).to_be_bytes());
    out.extend_from_slice(EXIF_ID);
    out.extend_from_slice(&tiff[..4]);
    out.extend_from_slice(&order.put32(new_offset as u32));
    out.extend_from_slice(&tiff[8..]);
    out.extend(std::iter::repeat_n(0, pad));
    out.extend_from_slice(&new_ifd);
    out.extend_from_slice(&jpeg[exif.payload.end..]);
    Ok(out)
}

fn minimal_app1(orientation: u16) -> Vec<u8> {
    // "Exif\0\0" + big-endian TIFF header + IFD0 with one entry + next-IFD 0.
    let mut tiff = Vec::with_capacity(26);
    tiff.extend_from_slice(b"MM\0\x2a\0\0\0\x08");
    tiff.extend_from_slice(&1u16.to_be_bytes());
    tiff.extend_from_slice(&ORIENTATION.to_be_bytes());
    tiff.extend_from_slice(&SHORT.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&orientation.to_be_bytes());
    tiff.extend_from_slice(&[0, 0]);
    tiff.extend_from_slice(&0u32.to_be_bytes());
    let mut out = vec![0xFF, 0xE1];
    out.extend_from_slice(&((2 + EXIF_ID.len() + tiff.len()) as u16).to_be_bytes());
    out.extend_from_slice(EXIF_ID);
    out.extend_from_slice(&tiff);
    out
}
