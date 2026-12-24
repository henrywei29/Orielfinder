//! Wire v2: u32 body length, then "OPDF", u16 version, u16 opcode, u64
//! request ID and the opcode payload. All integers and IEEE f32s are LE.
//! The high opcode bit denotes a reply. Unknown request opcodes can be
//! answered with Unsupported after consuming the bounded frame.
//!
//! v2 (M6.8): `TextReply` boxes are displayed-page points from the top-left corner
//! (crop box and `/Rotate` applied by the host) instead of raw user space; export
//! opcodes 8–16 (`Export*`) and the `ExportSaved` reply were added.
use super::{
    image_bytes, pixel_bytes, slot_range, valid_page_size, Rotation, MAX_EXPORT_BYTES, MAX_PAGES,
    MAX_PDF_BYTES,
};
use crate::annotate::vector::MAX_BYTES as MAX_VECTOR_BYTES;
use std::io::{self, Read, Write};

const MAGIC: [u8; 4] = *b"OPDF";
const VERSION: u16 = 2;
const HEADER: usize = 16;
const MAX_FRAME: usize = 1024 * 1024;
const MAX_TEXT_FRAME: usize = 8 * MAX_FRAME;
const TEXT_REPLY: u16 = 0x8005;
const CHAR_BYTES: usize = 21;
pub const MAX_TEXT_CHARS: usize = (MAX_TEXT_FRAME - HEADER - 4) / CHAR_BYTES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum ErrorCode {
    Password = 1,
    Corrupt,
    TooLarge,
    Unsupported,
    Internal,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextChar {
    pub unicode: Option<char>,
    /// Left, top, right, bottom in displayed-page points from the top-left corner
    /// (wire v2: crop box and page rotation applied by the host).
    pub bounds: Option<[f32; 4]>,
    pub generated: bool,
    pub unicode_error: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Open {
        doc_id: u64,
        section: u64,
        section_len: u32,
    },
    PixelSection {
        section: u64,
        slot_bytes: u32,
    },
    Render {
        doc_id: u64,
        page: u32,
        size: [u32; 2],
        rotation: Rotation,
        slot: u8,
    },
    Text {
        doc_id: u64,
        page: u32,
    },
    Close {
        doc_id: u64,
    },
    Quit,
    Crash,
    Hang,
    /// Loads a private copy of the PDF in the section. `rebuild` = new document with
    /// the pages imported (metadata / attachments dropped; required for `ExportReplace`).
    ExportOpen {
        export_id: u64,
        section: u64,
        section_len: u32,
        rebuild: bool,
    },
    /// New one-page document showing a straight-alpha BGRA image (`size` px) on a
    /// page of `page` points.
    ExportImage {
        export_id: u64,
        section: u64,
        size: [u32; 2],
        page: [f32; 2],
    },
    /// Adds `annotate::vector` items (section bytes) as page objects.
    ExportAnnotate {
        export_id: u64,
        page: u32,
        section: u64,
        len: u32,
    },
    /// Renders a page of the export document into a writable BGRA section.
    ExportRender {
        export_id: u64,
        page: u32,
        size: [u32; 2],
        section: u64,
    },
    /// Replaces a page with an image-only page (rebuilt documents only).
    ExportReplace {
        export_id: u64,
        page: u32,
        size: [u32; 2],
        section: u64,
    },
    ExportFlatten {
        export_id: u64,
        page: u32,
    },
    /// Serialises the document inside the host; replies `ExportSaved`.
    ExportSave {
        export_id: u64,
    },
    /// Copies the saved bytes into a writable section of exactly `len` bytes.
    ExportRead {
        export_id: u64,
        section: u64,
        len: u32,
    },
    ExportClose {
        export_id: u64,
    },
    UnknownRequest(u16),
    Ready {
        integrity_rid: u32,
    },
    InitFailed {
        integrity_rid: u32,
        os_error: i32,
    },
    Opened {
        pages: Vec<[f32; 2]>,
    },
    Rendered {
        slot: u8,
        size: [u32; 2],
        stride: u32,
    },
    TextReply {
        chars: Vec<TextChar>,
    },
    Ack,
    Error(ErrorCode),
    ExportSaved {
        len: u32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub req_id: u64,
    pub message: Message,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid PDF host frame")
}

fn frame_limit(op: u16) -> usize {
    if op == TEXT_REPLY {
        MAX_TEXT_FRAME
    } else {
        MAX_FRAME
    }
}

fn valid_box([l, b, r, t]: [f32; 4]) -> bool {
    [l, b, r, t].into_iter().all(f32::is_finite) && l <= r && b <= t
}

fn valid_handle(value: u64) -> bool {
    // Current host targets x64. Win32 kernel handles use positive 32-bit values.
    value > 0 && value <= i32::MAX as u64
}

impl Frame {
    pub fn write_to(&self, mut out: impl Write) -> io::Result<()> {
        use Message::*;
        let mut payload = Vec::new();
        let op = match &self.message {
            Open {
                doc_id,
                section,
                section_len,
            } => {
                if !valid_handle(*section) || !(1..=MAX_PDF_BYTES).contains(section_len) {
                    return Err(invalid());
                }
                payload.extend(doc_id.to_le_bytes());
                payload.extend(section.to_le_bytes());
                payload.extend(section_len.to_le_bytes());
                1
            }
            PixelSection {
                section,
                slot_bytes,
            } => {
                if !valid_handle(*section) || slot_range(1, *slot_bytes, *slot_bytes).is_none() {
                    return Err(invalid());
                }
                payload.extend(section.to_le_bytes());
                payload.extend(slot_bytes.to_le_bytes());
                2
            }
            Render {
                doc_id,
                page,
                size,
                rotation,
                slot,
            } => {
                if *page >= MAX_PAGES || pixel_bytes(*size).is_none() || *slot > 1 {
                    return Err(invalid());
                }
                payload.extend(doc_id.to_le_bytes());
                payload.extend(page.to_le_bytes());
                for side in size {
                    payload.extend(side.to_le_bytes());
                }
                payload.extend((*rotation as u16).to_le_bytes());
                payload.push(*slot);
                3
            }
            Text { doc_id, page } => {
                if *page >= MAX_PAGES {
                    return Err(invalid());
                }
                payload.extend(doc_id.to_le_bytes());
                payload.extend(page.to_le_bytes());
                4
            }
            Close { doc_id } => {
                payload.extend(doc_id.to_le_bytes());
                5
            }
            Quit => 6,
            Crash => 7,
            Hang => 0x7ffe,
            ExportOpen {
                export_id,
                section,
                section_len,
                rebuild,
            } => {
                if !valid_handle(*section) || !(1..=MAX_PDF_BYTES).contains(section_len) {
                    return Err(invalid());
                }
                payload.extend(export_id.to_le_bytes());
                payload.extend(section.to_le_bytes());
                payload.extend(section_len.to_le_bytes());
                payload.push(u8::from(*rebuild));
                8
            }
            ExportImage {
                export_id,
                section,
                size,
                page,
            } => {
                if !valid_handle(*section)
                    || image_bytes(*size).is_none()
                    || !valid_page_size(*page)
                {
                    return Err(invalid());
                }
                payload.extend(export_id.to_le_bytes());
                payload.extend(section.to_le_bytes());
                size.iter().for_each(|v| payload.extend(v.to_le_bytes()));
                page.iter().for_each(|v| payload.extend(v.to_le_bytes()));
                9
            }
            ExportAnnotate {
                export_id,
                page,
                section,
                len,
            } => {
                if *page >= MAX_PAGES
                    || !valid_handle(*section)
                    || !(1..=MAX_VECTOR_BYTES as u32).contains(len)
                {
                    return Err(invalid());
                }
                payload.extend(export_id.to_le_bytes());
                payload.extend(page.to_le_bytes());
                payload.extend(section.to_le_bytes());
                payload.extend(len.to_le_bytes());
                10
            }
            ExportRender {
                export_id,
                page,
                size,
                section,
            }
            | ExportReplace {
                export_id,
                page,
                size,
                section,
            } => {
                if *page >= MAX_PAGES || pixel_bytes(*size).is_none() || !valid_handle(*section) {
                    return Err(invalid());
                }
                payload.extend(export_id.to_le_bytes());
                payload.extend(page.to_le_bytes());
                size.iter().for_each(|v| payload.extend(v.to_le_bytes()));
                payload.extend(section.to_le_bytes());
                if matches!(self.message, ExportRender { .. }) {
                    11
                } else {
                    12
                }
            }
            ExportFlatten { export_id, page } => {
                if *page >= MAX_PAGES {
                    return Err(invalid());
                }
                payload.extend(export_id.to_le_bytes());
                payload.extend(page.to_le_bytes());
                13
            }
            ExportSave { export_id } => {
                payload.extend(export_id.to_le_bytes());
                14
            }
            ExportRead {
                export_id,
                section,
                len,
            } => {
                if !valid_handle(*section) || !(1..=MAX_EXPORT_BYTES).contains(len) {
                    return Err(invalid());
                }
                payload.extend(export_id.to_le_bytes());
                payload.extend(section.to_le_bytes());
                payload.extend(len.to_le_bytes());
                15
            }
            ExportClose { export_id } => {
                payload.extend(export_id.to_le_bytes());
                16
            }
            UnknownRequest(op @ (0 | 17..=0x7ffd | 0x7fff)) => *op,
            UnknownRequest(_) => return Err(invalid()),
            Ready { integrity_rid } => {
                payload.extend(integrity_rid.to_le_bytes());
                0x8001
            }
            InitFailed {
                integrity_rid,
                os_error,
            } => {
                payload.extend(integrity_rid.to_le_bytes());
                payload.extend(os_error.to_le_bytes());
                0x8008
            }
            Opened { pages } => {
                if pages.len() > MAX_PAGES as usize || !pages.iter().copied().all(valid_page_size) {
                    return Err(invalid());
                }
                payload.extend((pages.len() as u32).to_le_bytes());
                for size in pages {
                    for side in size {
                        payload.extend(side.to_le_bytes());
                    }
                }
                0x8003
            }
            Rendered { slot, size, stride } => {
                if *slot > 1 || pixel_bytes(*size).is_none() || *stride != size[0] * 4 {
                    return Err(invalid());
                }
                payload.push(*slot);
                for side in size {
                    payload.extend(side.to_le_bytes());
                }
                payload.extend(stride.to_le_bytes());
                0x8004
            }
            TextReply { chars } => {
                if chars.len() > MAX_TEXT_CHARS {
                    return Err(invalid());
                }
                payload.reserve(4 + chars.len() * CHAR_BYTES);
                payload.extend((chars.len() as u32).to_le_bytes());
                for ch in chars {
                    if ch.bounds.is_some_and(|bounds| !valid_box(bounds)) {
                        return Err(invalid());
                    }
                    payload.extend(ch.unicode.map_or(u32::MAX, u32::from).to_le_bytes());
                    let flags = u8::from(ch.generated)
                        | (u8::from(ch.unicode_error) << 1)
                        | (u8::from(ch.bounds.is_some()) << 2);
                    payload.push(flags);
                    for point in ch.bounds.unwrap_or([0.0; 4]) {
                        payload.extend(point.to_le_bytes());
                    }
                }
                TEXT_REPLY
            }
            Ack => 0x8006,
            Error(code) => {
                payload.push(*code as u8);
                0x8007
            }
            ExportSaved { len } => {
                if !(1..=MAX_EXPORT_BYTES).contains(len) {
                    return Err(invalid());
                }
                payload.extend(len.to_le_bytes());
                0x8009
            }
        };
        let len = HEADER + payload.len();
        let mut prefix = [0; 4 + HEADER];
        prefix[..4].copy_from_slice(&(len as u32).to_le_bytes());
        prefix[4..8].copy_from_slice(&MAGIC);
        prefix[8..10].copy_from_slice(&VERSION.to_le_bytes());
        prefix[10..12].copy_from_slice(&op.to_le_bytes());
        prefix[12..].copy_from_slice(&self.req_id.to_le_bytes());
        out.write_all(&prefix)?;
        out.write_all(&payload)
    }

    pub fn read_from(mut input: impl Read) -> io::Result<Self> {
        use Message::*;
        let mut prefix = [0; 4];
        input.read_exact(&mut prefix)?;
        let len = u32::from_le_bytes(prefix) as usize;
        if !(HEADER..=MAX_TEXT_FRAME).contains(&len) {
            return Err(invalid());
        }
        let mut header = [0; HEADER];
        input.read_exact(&mut header)?;
        let mut header = header.as_slice();
        if take::<4>(&mut header)? != MAGIC || u16::from_le_bytes(take(&mut header)?) != VERSION {
            return Err(invalid());
        }
        let op = u16::from_le_bytes(take(&mut header)?);
        let req_id = u64::from_le_bytes(take(&mut header)?);
        if len > frame_limit(op) {
            return Err(invalid());
        }
        let mut bytes = vec![0; len - HEADER];
        input.read_exact(&mut bytes)?;
        let mut p = bytes.as_slice();
        let message = match op {
            1 => {
                let doc_id = u64::from_le_bytes(take(&mut p)?);
                let section = u64::from_le_bytes(take(&mut p)?);
                let section_len = u32::from_le_bytes(take(&mut p)?);
                if !valid_handle(section) || !(1..=MAX_PDF_BYTES).contains(&section_len) {
                    return Err(invalid());
                }
                Open {
                    doc_id,
                    section,
                    section_len,
                }
            }
            2 => {
                let section = u64::from_le_bytes(take(&mut p)?);
                let slot_bytes = u32::from_le_bytes(take(&mut p)?);
                if !valid_handle(section) || slot_range(1, slot_bytes, slot_bytes).is_none() {
                    return Err(invalid());
                }
                PixelSection {
                    section,
                    slot_bytes,
                }
            }
            3 | 4 => {
                let doc_id = u64::from_le_bytes(take(&mut p)?);
                let page = u32::from_le_bytes(take(&mut p)?);
                if page >= MAX_PAGES {
                    return Err(invalid());
                }
                if op == 4 {
                    Text { doc_id, page }
                } else {
                    let size = [
                        u32::from_le_bytes(take(&mut p)?),
                        u32::from_le_bytes(take(&mut p)?),
                    ];
                    let rotation = match u16::from_le_bytes(take(&mut p)?) {
                        0 => Rotation::R0,
                        90 => Rotation::R90,
                        180 => Rotation::R180,
                        270 => Rotation::R270,
                        _ => return Err(invalid()),
                    };
                    let [slot] = take(&mut p)?;
                    if pixel_bytes(size).is_none() || slot > 1 {
                        return Err(invalid());
                    }
                    Render {
                        doc_id,
                        page,
                        size,
                        rotation,
                        slot,
                    }
                }
            }
            5 => Close {
                doc_id: u64::from_le_bytes(take(&mut p)?),
            },
            6 => Quit,
            7 => Crash,
            0x7ffe => Hang,
            8 => {
                let export_id = u64::from_le_bytes(take(&mut p)?);
                let section = u64::from_le_bytes(take(&mut p)?);
                let section_len = take_u32(&mut p)?;
                let [rebuild] = take(&mut p)?;
                if !valid_handle(section)
                    || !(1..=MAX_PDF_BYTES).contains(&section_len)
                    || rebuild > 1
                {
                    return Err(invalid());
                }
                ExportOpen {
                    export_id,
                    section,
                    section_len,
                    rebuild: rebuild == 1,
                }
            }
            9 => {
                let export_id = u64::from_le_bytes(take(&mut p)?);
                let section = u64::from_le_bytes(take(&mut p)?);
                let size = [take_u32(&mut p)?, take_u32(&mut p)?];
                let page = [
                    f32::from_le_bytes(take(&mut p)?),
                    f32::from_le_bytes(take(&mut p)?),
                ];
                if !valid_handle(section) || image_bytes(size).is_none() || !valid_page_size(page) {
                    return Err(invalid());
                }
                ExportImage {
                    export_id,
                    section,
                    size,
                    page,
                }
            }
            10 => {
                let export_id = u64::from_le_bytes(take(&mut p)?);
                let page = take_u32(&mut p)?;
                let section = u64::from_le_bytes(take(&mut p)?);
                let len = take_u32(&mut p)?;
                if page >= MAX_PAGES
                    || !valid_handle(section)
                    || !(1..=MAX_VECTOR_BYTES as u32).contains(&len)
                {
                    return Err(invalid());
                }
                ExportAnnotate {
                    export_id,
                    page,
                    section,
                    len,
                }
            }
            11 | 12 => {
                let export_id = u64::from_le_bytes(take(&mut p)?);
                let page = take_u32(&mut p)?;
                let size = [take_u32(&mut p)?, take_u32(&mut p)?];
                let section = u64::from_le_bytes(take(&mut p)?);
                if page >= MAX_PAGES || pixel_bytes(size).is_none() || !valid_handle(section) {
                    return Err(invalid());
                }
                if op == 11 {
                    ExportRender {
                        export_id,
                        page,
                        size,
                        section,
                    }
                } else {
                    ExportReplace {
                        export_id,
                        page,
                        size,
                        section,
                    }
                }
            }
            13 => {
                let export_id = u64::from_le_bytes(take(&mut p)?);
                let page = take_u32(&mut p)?;
                if page >= MAX_PAGES {
                    return Err(invalid());
                }
                ExportFlatten { export_id, page }
            }
            14 => ExportSave {
                export_id: u64::from_le_bytes(take(&mut p)?),
            },
            15 => {
                let export_id = u64::from_le_bytes(take(&mut p)?);
                let section = u64::from_le_bytes(take(&mut p)?);
                let len = take_u32(&mut p)?;
                if !valid_handle(section) || !(1..=MAX_EXPORT_BYTES).contains(&len) {
                    return Err(invalid());
                }
                ExportRead {
                    export_id,
                    section,
                    len,
                }
            }
            16 => ExportClose {
                export_id: u64::from_le_bytes(take(&mut p)?),
            },
            0 | 17..=0x7fff => {
                p = &[];
                UnknownRequest(op)
            }
            0x8001 => Ready {
                integrity_rid: u32::from_le_bytes(take(&mut p)?),
            },
            0x8008 => InitFailed {
                integrity_rid: u32::from_le_bytes(take(&mut p)?),
                os_error: i32::from_le_bytes(take(&mut p)?),
            },
            0x8003 => {
                let count = u32::from_le_bytes(take(&mut p)?) as usize;
                if count > MAX_PAGES as usize || p.len() != count * 8 {
                    return Err(invalid());
                }
                let mut pages = Vec::with_capacity(count);
                for _ in 0..count {
                    let size = [
                        f32::from_le_bytes(take(&mut p)?),
                        f32::from_le_bytes(take(&mut p)?),
                    ];
                    if !valid_page_size(size) {
                        return Err(invalid());
                    }
                    pages.push(size);
                }
                Opened { pages }
            }
            0x8004 => {
                let [slot] = take(&mut p)?;
                let size = [
                    u32::from_le_bytes(take(&mut p)?),
                    u32::from_le_bytes(take(&mut p)?),
                ];
                let stride = u32::from_le_bytes(take(&mut p)?);
                if pixel_bytes(size).is_none() || slot > 1 || stride != size[0] * 4 {
                    return Err(invalid());
                }
                Rendered { slot, size, stride }
            }
            TEXT_REPLY => {
                let count = u32::from_le_bytes(take(&mut p)?) as usize;
                if count > MAX_TEXT_CHARS || p.len() != count * CHAR_BYTES {
                    return Err(invalid());
                }
                let mut chars = Vec::with_capacity(count);
                for _ in 0..count {
                    let scalar = u32::from_le_bytes(take(&mut p)?);
                    let unicode = if scalar == u32::MAX {
                        None
                    } else {
                        Some(char::from_u32(scalar).ok_or_else(invalid)?)
                    };
                    let [flags] = take(&mut p)?;
                    let mut bounds = [0.0; 4];
                    for value in &mut bounds {
                        *value = f32::from_le_bytes(take(&mut p)?);
                    }
                    if flags & !7 != 0 || !valid_box(bounds) {
                        return Err(invalid());
                    }
                    chars.push(TextChar {
                        unicode,
                        bounds: (flags & 4 != 0).then_some(bounds),
                        generated: flags & 1 != 0,
                        unicode_error: flags & 2 != 0,
                    });
                }
                TextReply { chars }
            }
            0x8006 => Ack,
            0x8009 => {
                let len = take_u32(&mut p)?;
                if !(1..=MAX_EXPORT_BYTES).contains(&len) {
                    return Err(invalid());
                }
                ExportSaved { len }
            }
            0x8007 => Error(match take::<1>(&mut p)?[0] {
                1 => ErrorCode::Password,
                2 => ErrorCode::Corrupt,
                3 => ErrorCode::TooLarge,
                4 => ErrorCode::Unsupported,
                5 => ErrorCode::Internal,
                _ => return Err(invalid()),
            }),
            _ => return Err(invalid()),
        };
        if !p.is_empty() {
            return Err(invalid());
        }
        Ok(Self { req_id, message })
    }
}

fn take_u32(slice: &mut &[u8]) -> io::Result<u32> {
    Ok(u32::from_le_bytes(take(slice)?))
}

fn take<const N: usize>(slice: &mut &[u8]) -> io::Result<[u8; N]> {
    let (head, tail) = slice.split_at_checked(N).ok_or_else(invalid)?;
    *slice = tail;
    Ok(head.try_into().expect("fixed-width field"))
}
