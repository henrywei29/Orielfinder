//! Vector annotations for the PDF host (`ExportAnnotate`): strokes and filled paths in
//! displayed-page fractions, encoded into a shared section (frames stay < 1 MiB).
//! The host decodes untrusted-shaped bytes with these bounds and maps them to page
//! space with `geometry::PageFrame`.
use super::{Annotation, Tool};
use std::io;

const MAGIC: [u8; 4] = *b"OINK";
const VERSION: u16 = 1;
pub const MAX_ITEMS: usize = 20_000;
pub const MAX_COORDS: usize = 4_000_000;
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
/// Glyph outlines may reach slightly past the page edge.
const COORD_RANGE: std::ops::RangeInclusive<f32> = -4.0..=5.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathOp {
    Move([f32; 2]),
    Line([f32; 2]),
    Cubic([f32; 2], [f32; 2], [f32; 2]),
    Close,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Vector {
    /// Round caps / joins, `width` = fraction of the displayed page width.
    Stroke {
        rgba: u32,
        width: f32,
        closed: bool,
        points: Vec<[f32; 2]>,
    },
    /// Non-zero winding fill (glyph outlines, single-click dots).
    Fill { rgba: u32, ops: Vec<PathOp> },
}

/// `0xRRGGBBAA` with the legacy alpha rounding (highlighter default 30 % → 77).
pub fn rgba(color: u32, alpha: f32) -> u32 {
    ((color & 0xFF_FFFF) << 8) | (alpha.clamp(0.0, 1.0) * 255.0).round() as u32
}

/// Circle as four cubic Béziers in fractions; `ry` corrects for the page aspect.
pub fn circle(centre: [f32; 2], rx: f32, ry: f32) -> Vec<PathOp> {
    const K: f32 = 0.552_284_8;
    let [x, y] = centre;
    vec![
        PathOp::Move([x + rx, y]),
        PathOp::Cubic([x + rx, y + K * ry], [x + K * rx, y + ry], [x, y + ry]),
        PathOp::Cubic([x - K * rx, y + ry], [x - rx, y + K * ry], [x - rx, y]),
        PathOp::Cubic([x - rx, y - K * ry], [x - K * rx, y - ry], [x, y - ry]),
        PathOp::Cubic([x + K * rx, y - ry], [x + rx, y - K * ry], [x + rx, y]),
        PathOp::Close,
    ]
}

/// A pen / highlighter / rectangle annotation as a host vector item (`aspect` =
/// displayed width / height). Text and masks are handled by the caller; a zero alpha
/// is skipped (legacy).
pub fn from_annotation(item: &Annotation, aspect: f32) -> Option<Vector> {
    let rgba = rgba(item.color, item.alpha());
    if rgba & 0xFF == 0 || item.tool.mask() || item.tool == Tool::Text {
        return None;
    }
    if item.tool == Tool::Rect {
        let [l, t, r, b] = item.rect()?;
        return Some(Vector::Stroke {
            rgba,
            width: item.width,
            closed: true,
            points: vec![[l, t], [r, t], [r, b], [l, b]],
        });
    }
    if item.points.len() == 1 {
        let rx = item.width / 2.0;
        return Some(Vector::Fill {
            rgba,
            ops: circle(item.points[0], rx, rx * aspect),
        });
    }
    Some(Vector::Stroke {
        rgba,
        width: item.width,
        closed: false,
        points: item.points.clone(),
    })
}

fn put(out: &mut Vec<u8>, [x, y]: [f32; 2]) {
    out.extend(x.to_le_bytes());
    out.extend(y.to_le_bytes());
}

pub fn encode(items: &[Vector]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(MAGIC);
    out.extend(VERSION.to_le_bytes());
    out.extend((items.len() as u32).to_le_bytes());
    for item in items {
        match item {
            Vector::Stroke {
                rgba,
                width,
                closed,
                points,
            } => {
                out.push(1);
                out.extend(rgba.to_le_bytes());
                out.extend(width.to_le_bytes());
                out.push(u8::from(*closed));
                out.extend((points.len() as u32).to_le_bytes());
                for &point in points {
                    put(&mut out, point);
                }
            }
            Vector::Fill { rgba, ops } => {
                out.push(2);
                out.extend(rgba.to_le_bytes());
                out.extend((ops.len() as u32).to_le_bytes());
                for op in ops {
                    match *op {
                        PathOp::Move(p) => {
                            out.push(1);
                            put(&mut out, p);
                        }
                        PathOp::Line(p) => {
                            out.push(2);
                            put(&mut out, p);
                        }
                        PathOp::Cubic(a, b, c) => {
                            out.push(3);
                            put(&mut out, a);
                            put(&mut out, b);
                            put(&mut out, c);
                        }
                        PathOp::Close => out.push(4),
                    }
                }
            }
        }
    }
    out
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid annotation payload")
}

struct Reader<'a> {
    bytes: &'a [u8],
    coords: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let (head, tail) = self.bytes.split_at_checked(N).ok_or_else(invalid)?;
        self.bytes = tail;
        head.try_into().map_err(|_| invalid())
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take()?))
    }
    fn f32(&mut self) -> io::Result<f32> {
        Ok(f32::from_le_bytes(self.take()?))
    }
    fn point(&mut self) -> io::Result<[f32; 2]> {
        self.coords += 1;
        let point = [self.f32()?, self.f32()?];
        if self.coords > MAX_COORDS || !point.iter().all(|v| COORD_RANGE.contains(v)) {
            return Err(invalid());
        }
        Ok(point)
    }
    fn count(&mut self, item_bytes: usize) -> io::Result<usize> {
        let count = self.u32()? as usize;
        // Reject counts the remaining bytes cannot possibly hold before allocating.
        if count == 0 || count > MAX_COORDS || count > self.bytes.len() / item_bytes.max(1) {
            return Err(invalid());
        }
        Ok(count)
    }
}

pub fn decode(bytes: &[u8]) -> io::Result<Vec<Vector>> {
    if bytes.len() > MAX_BYTES {
        return Err(invalid());
    }
    let mut r = Reader { bytes, coords: 0 };
    if r.take::<4>()? != MAGIC || u16::from_le_bytes(r.take()?) != VERSION {
        return Err(invalid());
    }
    let count = r.u32()? as usize;
    if count > MAX_ITEMS {
        return Err(invalid());
    }
    let mut items = Vec::with_capacity(count);
    for _ in 0..count {
        let [kind] = r.take()?;
        let rgba = r.u32()?;
        if rgba & 0xFF == 0 {
            return Err(invalid());
        }
        let item = match kind {
            1 => {
                let width = r.f32()?;
                let [closed] = r.take()?;
                if !(width.is_finite() && width > 0.0 && width <= 1.0) || closed > 1 {
                    return Err(invalid());
                }
                let n = r.count(8)?;
                let points = (0..n).map(|_| r.point()).collect::<io::Result<_>>()?;
                Vector::Stroke {
                    rgba,
                    width,
                    closed: closed == 1,
                    points,
                }
            }
            2 => {
                let n = r.count(1)?;
                let mut ops = Vec::with_capacity(n);
                for index in 0..n {
                    let op = match r.take::<1>()?[0] {
                        1 => PathOp::Move(r.point()?),
                        2 => PathOp::Line(r.point()?),
                        3 => PathOp::Cubic(r.point()?, r.point()?, r.point()?),
                        4 => PathOp::Close,
                        _ => return Err(invalid()),
                    };
                    if index == 0 && !matches!(op, PathOp::Move(_)) {
                        return Err(invalid());
                    }
                    ops.push(op);
                }
                Vector::Fill { rgba, ops }
            }
            _ => return Err(invalid()),
        };
        items.push(item);
    }
    if !r.bytes.is_empty() {
        return Err(invalid());
    }
    Ok(items)
}
