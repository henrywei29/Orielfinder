//! Minimal HEIF (ISO/IEC 23008-12) reader: finds the primary image's HEVC thumbnail item and
//! returns it as an Annex-B bitstream plus the properties needed to show it (size, rotation /
//! mirror, YUV matrix). Pure and bounded; anything unexpected → `None` (the caller falls back
//! to the WIC decode). Metadata and each coded item have separate bounded reads.
use std::io::{Read, Seek, SeekFrom};

const MAX_META: u64 = 1024 * 1024;
const MAX_ITEM: u64 = 4 * 1024 * 1024;
const MAX_BOXES: usize = 64;

/// YUV → RGB conversion parameters (`colr` `nclx`; default BT.601 limited range).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Yuv {
    /// ISO/IEC 23091-2 MatrixCoefficients (1 = BT.709, 5 / 6 = BT.601, 9 = BT.2020).
    pub matrix: u16,
    pub full_range: bool,
}

impl Default for Yuv {
    fn default() -> Self {
        Self {
            matrix: 6,
            full_range: false,
        }
    }
}

/// A coded HEVC image item (`hvc1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: u32,
    /// `ispe` (before rotation / mirror).
    pub width: u32,
    pub height: u32,
    /// WIC transform bits (`WICBitmapTransformOptions`) from `irot` / `imir`: R90 = 1,
    /// R180 = 2, R270 = 3 (clockwise), FlipH = 8, FlipV = 16. WIC flips before rotation.
    pub transform: u32,
    pub yuv: Yuv,
    /// `clap` present (crop not supported here → caller must fall back).
    pub cropped: bool,
    /// hvcC parameter sets (VPS / SPS / PPS) as Annex-B, and the NAL length size.
    pub(crate) params: Vec<u8>,
    pub(crate) nal_length: u8,
    pub(crate) extents: Vec<(u64, u64)>,
}

impl Item {
    /// Size after rotation (what is shown).
    pub fn shown(&self) -> (u32, u32) {
        if self.transform & 1 != 0 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
}

/// A `grid` derived image: equally sized `hvc1` tiles, row-major, cropped to `width`×`height`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grid {
    /// Output size before rotation / mirror.
    pub width: u32,
    pub height: u32,
    pub cols: u32,
    /// WIC transform bits of the grid item (see [`Item::transform`]).
    pub transform: u32,
    pub yuv: Yuv,
    pub cropped: bool,
    pub tiles: Vec<Item>,
}

/// The primary image in a form this reader can decode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Image {
    Coded(Item),
    Grid(Grid),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    /// Primary image size after rotation (grid or coded).
    pub primary: (u32, u32),
    /// `hvc1` thumbnails of the primary image, smallest first.
    pub thumbs: Vec<Item>,
    /// The primary image itself, when it is a stored `hvc1` item or a `grid` of them.
    pub image: Option<Image>,
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let s = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn uint(&mut self, size: u8) -> Option<u64> {
        match size {
            0 => Some(0),
            4 => self.u32().map(u64::from),
            8 => self
                .take(8)
                .map(|b| u64::from_be_bytes(b.try_into().unwrap_or_default())),
            _ => None,
        }
    }
    fn id(&mut self, version: u8) -> Option<u32> {
        if version == 0 {
            self.u16().map(u32::from)
        } else {
            self.u32()
        }
    }
    fn full(&mut self) -> Option<(u8, u32)> {
        let v = self.u32()?;
        Some(((v >> 24) as u8, v & 0x00ff_ffff))
    }
    fn rest(&mut self) -> &'a [u8] {
        let s = &self.data[self.pos.min(self.data.len())..];
        self.pos = self.data.len();
        s
    }
}

/// Child boxes of `data`: (type, payload). Malformed or excessive boxes are rejected.
fn boxes(data: &[u8]) -> Option<Vec<([u8; 4], &[u8])>> {
    let mut out = Vec::new();
    let mut r = Reader::new(data);
    while r.pos < data.len() {
        if out.len() == 4096 {
            return None;
        }
        let start = r.pos;
        let size = r.u32()?;
        let kind = r.take(4)?;
        let size = match size {
            0 => (data.len() - start) as u64,
            1 => r.uint(8)?,
            s => u64::from(s),
        };
        let header = r.pos - start;
        let end = usize::try_from(size)
            .ok()
            .and_then(|s| start.checked_add(s))
            .filter(|&e| e <= data.len() && e >= start + header)?;
        out.push((
            [kind[0], kind[1], kind[2], kind[3]],
            &data[start + header..end],
        ));
        r.pos = end;
    }
    Some(out)
}

fn find<'a>(list: &[([u8; 4], &'a [u8])], kind: &[u8; 4]) -> Option<&'a [u8]> {
    list.iter().find(|(k, _)| k == kind).map(|(_, d)| *d)
}

/// Reads the top-level boxes up to and including `meta`; returns the `meta` payload.
fn read_meta(file: &mut (impl Read + Seek)) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut pos = 0u64;
    let mut seen_ftyp = false;
    for _ in 0..MAX_BOXES {
        let mut head = [0u8; 8];
        file.read_exact(&mut head).ok()?;
        let mut size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        let kind = [head[4], head[5], head[6], head[7]];
        let mut header = 8;
        if size == 1 {
            let mut large = [0u8; 8];
            file.read_exact(&mut large).ok()?;
            size = u64::from_be_bytes(large);
            header = 16;
        }
        if size < header {
            return None; // size 0 (to end) is never `meta`; also rejects malformed sizes
        }
        let len = size - header;
        match &kind {
            b"ftyp" => {
                let mut body = vec![0; usize::try_from(len.min(256)).ok()?];
                file.read_exact(&mut body).ok()?;
                if !brand_ok(&body) {
                    return None;
                }
                seen_ftyp = true;
            }
            b"meta" if seen_ftyp => {
                if len > MAX_META {
                    return None;
                }
                let mut body = vec![0; usize::try_from(len).ok()?];
                file.read_exact(&mut body).ok()?;
                return Some(body);
            }
            _ if !seen_ftyp => return None,
            _ => {}
        }
        pos = pos.checked_add(size)?;
        file.seek(SeekFrom::Start(pos)).ok()?;
    }
    None
}

/// HEVC-based HEIF brands only (AVIF etc. → WIC).
fn brand_ok(ftyp: &[u8]) -> bool {
    const HEVC: [&[u8; 4]; 6] = [b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx"];
    ftyp.as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != 1) // minor_version
        .any(|(_, b)| HEVC.iter().any(|h| h.as_slice() == b))
}

#[derive(Default)]
struct Props<'a> {
    hvcc: Option<&'a [u8]>,
    ispe: Option<(u32, u32)>,
    irot: u8,
    imir: Option<u8>,
    /// `imir` associated before `irot` (transformative properties apply in ipma order).
    mirror_first: bool,
    nclx: Option<Yuv>,
    clap: bool,
}

struct Location {
    id: u32,
    method: u16,
    extents: Vec<(u64, u64)>,
}

fn item_bytes(extents: &[(u64, u64)]) -> Option<u64> {
    extents
        .iter()
        .try_fold(0u64, |n, &(offset, len)| {
            offset.checked_add(len)?;
            n.checked_add(len).filter(|&n| n <= MAX_ITEM)
        })
        .filter(|&n| n > 0)
}

/// Parses the `meta` payload (after the FullBox header is included in `meta`).
pub fn parse_meta(meta: &[u8]) -> Option<Info> {
    if meta.len() as u64 > MAX_META {
        return None;
    }
    let mut r = Reader::new(meta);
    r.full()?;
    let list = boxes(r.rest())?;
    let primary = {
        let mut r = Reader::new(find(&list, b"pitm")?);
        let (v, _) = r.full()?;
        r.id(v)?
    };
    // item types
    let mut types: Vec<(u32, [u8; 4])> = Vec::new();
    {
        let mut r = Reader::new(find(&list, b"iinf")?);
        let (v, _) = r.full()?;
        let _count = if v == 0 {
            u32::from(r.u16()?)
        } else {
            r.u32()?
        };
        for (kind, body) in boxes(r.rest())? {
            if &kind != b"infe" {
                continue;
            }
            let mut r = Reader::new(body);
            let (v, _) = r.full()?;
            if v < 2 {
                continue;
            }
            let id = if v == 2 {
                u32::from(r.u16()?)
            } else {
                r.u32()?
            };
            r.u16()?;
            let t = r.take(4)?;
            types.push((id, [t[0], t[1], t[2], t[3]]));
        }
    }
    // thumbnail references to the primary
    let mut thumb_ids = Vec::new();
    if let Some(iref) = find(&list, b"iref") {
        let mut r = Reader::new(iref);
        let (v, _) = r.full()?;
        for (kind, body) in boxes(r.rest())? {
            if &kind != b"thmb" {
                continue;
            }
            let mut r = Reader::new(body);
            let Some(from) = r.id(v) else { continue };
            let Some(n) = r.u16() else { continue };
            for _ in 0..n {
                if r.id(v) == Some(primary) {
                    thumb_ids.push(from);
                }
            }
        }
    }
    // derived-image (grid tile) references of the primary, in order
    let mut tiles_of_primary = Vec::new();
    if let Some(iref) = find(&list, b"iref") {
        let mut r = Reader::new(iref);
        let (v, _) = r.full()?;
        for (kind, body) in boxes(r.rest())? {
            if &kind != b"dimg" {
                continue;
            }
            let mut r = Reader::new(body);
            if r.id(v) != Some(primary) {
                continue;
            }
            let n = r.u16()?;
            for _ in 0..n {
                tiles_of_primary.push(r.id(v)?);
            }
        }
    }
    let mut locs = Vec::new();
    {
        let mut r = Reader::new(find(&list, b"iloc")?);
        let (v, _) = r.full()?;
        let a = r.u8()?;
        let b = r.u8()?;
        let (off, len, base) = (a >> 4, a & 15, b >> 4);
        let index = if v >= 1 { b & 15 } else { 0 };
        let count = if v < 2 { u32::from(r.u16()?) } else { r.u32()? };
        if count > 65_536 {
            return None;
        }
        for _ in 0..count {
            let id = if v < 2 { u32::from(r.u16()?) } else { r.u32()? };
            let method = if v >= 1 { r.u16()? & 15 } else { 0 };
            if r.u16()? != 0 {
                return None;
            } // no external data references
            let base = r.uint(base)?;
            let n = r.u16()?;
            let mut extents = Vec::new();
            for _ in 0..n {
                if index > 0 {
                    r.uint(index)?;
                }
                let o = r.uint(off)?;
                let l = r.uint(len)?;
                extents.push((base.checked_add(o)?, l));
            }
            locs.push(Location {
                id,
                method,
                extents,
            });
        }
    }
    let idat = find(&list, b"idat");
    // properties
    let iprp = boxes(find(&list, b"iprp")?)?;
    let ipco = boxes(find(&iprp, b"ipco")?)?;
    let props_of = |item: u32| -> Option<Props<'_>> {
        let mut p = Props::default();
        for (_, body) in iprp.iter().filter(|(k, _)| k == b"ipma") {
            let mut r = Reader::new(body);
            let (v, flags) = r.full()?;
            let n = r.u32()?;
            for _ in 0..n {
                let id = r.id(if v < 1 { 0 } else { 1 })?;
                let count = r.u8()?;
                for _ in 0..count {
                    let index = if flags & 1 != 0 {
                        usize::from(r.u16()? & 0x7fff)
                    } else {
                        usize::from(r.u8()? & 0x7f)
                    };
                    if id != item || index == 0 {
                        continue;
                    }
                    let (k, d) = ipco.get(index - 1)?;
                    match k {
                        b"hvcC" => p.hvcc = Some(d),
                        b"ispe" => {
                            let mut r = Reader::new(d);
                            r.full()?;
                            p.ispe = Some((r.u32()?, r.u32()?));
                        }
                        b"irot" => p.irot = d.first()? & 3,
                        b"imir" => {
                            p.imir = Some(d.first()? & 1);
                            p.mirror_first = p.irot == 0;
                        }
                        b"clap" => p.clap = true,
                        b"colr" if d.get(..4) == Some(b"nclx") && d.len() >= 11 => {
                            p.nclx = Some(Yuv {
                                matrix: u16::from_be_bytes([d[8], d[9]]),
                                full_range: d[10] & 0x80 != 0,
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
        Some(p)
    };
    let kind_of = |id: u32| types.iter().find(|(i, _)| *i == id).map(|(_, t)| *t);
    // Many references can share one hvcC property. Bound owned copies as well as input
    // bytes, otherwise a small meta box can expand to gigabytes of Item parameter sets.
    let expanded = std::cell::Cell::new(0usize);
    // A coded `hvc1` item stored in the file (construction method 0).
    let coded = |id: u32| -> Option<Item> {
        if expanded.get() > MAX_META as usize {
            return None;
        }
        if kind_of(id)? != *b"hvc1" {
            return None;
        }
        let p = props_of(id)?;
        let (w, h) = p.ispe?;
        let (params, nal_length, vui) = hvcc_params(p.hvcc?)?;
        let location = locs.iter().find(|l| l.id == id)?;
        item_bytes(&location.extents)?;
        if location.method != 0 || w == 0 || h == 0 {
            return None;
        }
        let cost = params.len()
            + location.extents.len() * std::mem::size_of::<(u64, u64)>()
            + std::mem::size_of::<Item>();
        expanded.set(expanded.get() + cost);
        if expanded.get() > MAX_META as usize {
            return None;
        }
        Some(Item {
            id,
            width: w,
            height: h,
            transform: transform(p.irot, p.imir, p.mirror_first),
            // Container colour (nclx) wins over the bitstream's VUI.
            yuv: p.nclx.or(vui).unwrap_or_default(),
            cropped: p.clap,
            params,
            nal_length,
            extents: location.extents.clone(),
        })
    };
    let pp = props_of(primary)?;
    let (pw, ph) = pp.ispe?;
    if pw == 0 || ph == 0 {
        return None;
    }
    let primary_size = if pp.irot & 1 != 0 { (ph, pw) } else { (pw, ph) };
    thumb_ids.sort_unstable();
    thumb_ids.dedup();
    let mut thumbs: Vec<Item> = thumb_ids.into_iter().filter_map(coded).collect();
    thumbs.sort_by_key(|t| u64::from(t.width) * u64::from(t.height));
    let grid = || -> Option<Image> {
        // The grid descriptor (ISO/IEC 23008-12 6.6.2.3); iPhones store it in `idat`.
        let location = locs.iter().find(|l| l.id == primary)?;
        let &[(offset, len)] = location.extents.as_slice() else {
            return None;
        };
        if location.method != 1 {
            return None;
        }
        let start = usize::try_from(offset).ok()?;
        let end = start.checked_add(usize::try_from(len).ok()?)?;
        let mut r = Reader::new(idat?.get(start..end)?);
        if r.u8()? != 0 {
            return None;
        }
        let flags = r.u8()?;
        let rows = u32::from(r.u8()?) + 1;
        let cols = u32::from(r.u8()?) + 1;
        let (width, height) = if flags & 1 != 0 {
            (r.u32()?, r.u32()?)
        } else {
            (u32::from(r.u16()?), u32::from(r.u16()?))
        };
        if rows * cols != tiles_of_primary.len() as u32 || rows * cols > 1024 {
            return None;
        }
        let tiles: Vec<Item> = tiles_of_primary
            .iter()
            .map(|&t| coded(t))
            .collect::<Option<_>>()?;
        let (tw, th) = (tiles[0].width, tiles[0].height);
        if width == 0
            || height == 0
            || (width, height) != (pw, ph)
            || tiles.iter().any(|t| (t.width, t.height) != (tw, th))
            || tiles.iter().any(|t| t.cropped || t.transform != 0)
            || u64::from(tw) * u64::from(cols) < u64::from(width)
            || u64::from(th) * u64::from(rows) < u64::from(height)
        {
            return None;
        }
        Some(Image::Grid(Grid {
            width,
            height,
            cols,
            transform: transform(pp.irot, pp.imir, pp.mirror_first),
            yuv: pp.nclx.unwrap_or(tiles[0].yuv),
            cropped: pp.clap,
            tiles,
        }))
    };
    let image = match &kind_of(primary)? {
        b"hvc1" => coded(primary).map(Image::Coded),
        b"grid" => grid(),
        _ => None,
    };
    if expanded.get() > MAX_META as usize {
        return None;
    }
    Some(Info {
        primary: primary_size,
        thumbs,
        image,
    })
}

/// `irot` (anticlockwise quarter turns) and `imir` (0 = vertical axis, i.e. left↔right;
/// 1 = horizontal axis, top↔bottom), applied in ipma order, as WIC bits. WIC flips first,
/// then rotates clockwise; a flip after a rotation equals the opposite rotation after it.
pub fn transform(irot: u8, imir: Option<u8>, mirror_first: bool) -> u32 {
    let ccw = u32::from(irot & 3);
    let clockwise = (4 - ccw) & 3;
    match imir {
        None => clockwise,
        Some(axis) => {
            let flip = if axis & 1 == 0 { 8 } else { 16 };
            let rot = if mirror_first || ccw == 0 {
                clockwise
            } else {
                ccw
            };
            rot | flip
        }
    }
}

/// hvcC → (Annex-B VPS / SPS / PPS, NAL length size, YUV parameters from the SPS VUI).
fn hvcc_params(hvcc: &[u8]) -> Option<(Vec<u8>, u8, Option<Yuv>)> {
    let mut r = Reader::new(hvcc);
    let head = r.take(22)?;
    let nal_length = (head[21] & 3) + 1;
    if nal_length == 3 {
        return None;
    }
    let arrays = r.u8()?;
    let mut out = Vec::new();
    let mut yuv = None;
    for _ in 0..arrays {
        let kind = r.u8()? & 0x3f;
        let n = r.u16()?;
        for _ in 0..n {
            let len = usize::from(r.u16()?);
            let nal = r.take(len)?;
            if kind == 33 && yuv.is_none() {
                yuv = sps_yuv(nal);
            }
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(nal);
        }
    }
    (!out.is_empty()).then_some((out, nal_length, yuv))
}

/// Exp-Golomb bit reader over an RBSP (emulation-prevention bytes removed).
struct Bits {
    data: Vec<u8>,
    pos: usize,
}

impl Bits {
    fn new(nal: &[u8]) -> Self {
        let mut data = Vec::with_capacity(nal.len());
        let mut zeros = 0;
        for &b in nal {
            if zeros >= 2 && b == 3 {
                zeros = 0;
                continue;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            data.push(b);
        }
        Self { data, pos: 0 }
    }
    fn bit(&mut self) -> Option<u32> {
        let byte = self.data.get(self.pos / 8)?;
        let bit = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Some(u32::from(bit))
    }
    fn u(&mut self, n: u32) -> Option<u32> {
        (0..n).try_fold(0, |v, _| Some((v << 1) | self.bit()?))
    }
    fn skip(&mut self, n: usize) -> Option<()> {
        self.pos += n;
        (self.pos <= self.data.len() * 8).then_some(())
    }
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.u(zeros)?)
    }
    fn se(&mut self) -> Option<()> {
        self.ue().map(|_| ())
    }
}

/// `video_full_range_flag` and `matrix_coeffs` from an HEVC SPS NAL unit (ITU-T H.265
/// 7.3.2.2 / E.2.1). `None` when the SPS has no VUI / video signal type or is malformed.
pub(crate) fn sps_yuv(nal: &[u8]) -> Option<Yuv> {
    let mut b = Bits::new(nal.get(2..)?);
    b.u(4)?; // sps_video_parameter_set_id
    let sub_layers = b.u(3)?;
    b.u(1)?;
    // profile_tier_level(1, sub_layers): general part is 88 bits + level 8 bits.
    b.skip(96)?;
    let mut flags = Vec::new();
    for _ in 0..sub_layers {
        flags.push((b.u(1)?, b.u(1)?));
    }
    if sub_layers > 0 {
        b.skip(2 * (8 - sub_layers as usize))?;
    }
    for (profile, level) in flags {
        if profile == 1 {
            b.skip(88)?;
        }
        if level == 1 {
            b.skip(8)?;
        }
    }
    b.ue()?; // sps_seq_parameter_set_id
    if b.ue()? == 3 {
        b.u(1)?;
    }
    b.ue()?;
    b.ue()?;
    if b.u(1)? == 1 {
        for _ in 0..4 {
            b.ue()?;
        }
    }
    b.ue()?;
    b.ue()?;
    let poc_lsb_bits = b.ue()?.checked_add(4).filter(|&n| n <= 16)?;
    let all = b.u(1)?;
    for _ in (if all == 1 { 0 } else { sub_layers })..=sub_layers {
        b.ue()?;
        b.ue()?;
        b.ue()?;
    }
    for _ in 0..6 {
        b.ue()?;
    }
    if b.u(1)? == 1 && b.u(1)? == 1 {
        // scaling_list_data()
        for size in 0..4u32 {
            let step = if size == 3 { 3 } else { 1 };
            for _ in (0..6).step_by(step) {
                if b.u(1)? == 0 {
                    b.ue()?;
                } else {
                    let coefs = 64.min(1 << (4 + (size << 1)));
                    if size > 1 {
                        b.se()?;
                    }
                    for _ in 0..coefs {
                        b.se()?;
                    }
                }
            }
        }
    }
    b.u(1)?; // amp
    b.u(1)?; // sao
    if b.u(1)? == 1 {
        b.u(8)?;
        b.ue()?;
        b.ue()?;
        b.u(1)?;
    }
    // st_ref_pic_set(i) for i in 0..num_short_term_ref_pic_sets (7.3.7); in the SPS a
    // predicted set always refers to the previous one (delta_idx_minus1 is slice-only).
    let sets = b.ue()?;
    if sets > 64 {
        return None;
    }
    let mut previous = 0u32; // NumDeltaPocs of set i - 1
    for i in 0..sets {
        let predicted = i != 0 && b.u(1)? == 1;
        previous = if predicted {
            b.u(1)?; // delta_rps_sign
            b.ue()?; // abs_delta_rps_minus1
            let mut count = 0;
            for _ in 0..=previous {
                let used = b.u(1)? == 1;
                if used || b.u(1)? == 1 {
                    count += 1;
                }
            }
            count
        } else {
            let negative = b.ue()?;
            let positive = b.ue()?;
            let total = negative.checked_add(positive).filter(|&n| n <= 32)?;
            for _ in 0..total {
                b.ue()?;
                b.u(1)?;
            }
            total
        };
    }
    if b.u(1)? == 1 {
        // long_term_ref_pics_present_flag
        let count = b.ue()?;
        if count > 32 {
            return None;
        }
        for _ in 0..count {
            b.u(poc_lsb_bits)?;
            b.u(1)?;
        }
    }
    b.u(1)?;
    b.u(1)?;
    if b.u(1)? == 0 {
        return None; // no VUI
    }
    if b.u(1)? == 1 && b.u(8)? == 255 {
        b.u(32)?;
    }
    if b.u(1)? == 1 {
        b.u(1)?;
    }
    if b.u(1)? == 0 {
        return None; // no video_signal_type
    }
    b.u(3)?;
    let full_range = b.u(1)? == 1;
    let matrix = if b.u(1)? == 1 {
        b.u(8)?;
        b.u(8)?;
        b.u(8)? as u16
    } else {
        2
    };
    Some(Yuv { matrix, full_range })
}

/// Length-prefixed NAL units → Annex-B, prefixed with the parameter sets.
pub fn annex_b(item: &Item, data: &[u8]) -> Option<Vec<u8>> {
    if data.is_empty() || data.len() as u64 > MAX_ITEM || item.params.len() as u64 > MAX_META {
        return None;
    }
    let mut out = Vec::with_capacity(item.params.len() + data.len() + 64);
    out.extend_from_slice(&item.params);
    let mut r = Reader::new(data);
    while r.pos < data.len() {
        let len = match item.nal_length {
            1 => usize::from(r.u8()?),
            2 => usize::from(r.u16()?),
            4 => usize::try_from(r.u32()?).ok()?,
            _ => return None,
        };
        if len == 0 {
            return None;
        }
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(r.take(len)?);
    }
    Some(out)
}

/// Reads the file's HEIF structure (bounded).
pub fn read_info(file: &mut (impl Read + Seek)) -> Option<Info> {
    parse_meta(&read_meta(file)?)
}

/// Reads one item's coded data as Annex-B.
pub fn read_item(file: &mut (impl Read + Seek), item: &Item) -> Option<Vec<u8>> {
    let total = item_bytes(&item.extents)?;
    let mut data = Vec::with_capacity(usize::try_from(total).ok()?);
    for &(offset, len) in &item.extents {
        file.seek(SeekFrom::Start(offset)).ok()?;
        let start = data.len();
        data.resize(start + usize::try_from(len).ok()?, 0);
        file.read_exact(&mut data[start..]).ok()?;
    }
    annex_b(item, &data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn bx(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        [
            ((data.len() + 8) as u32).to_be_bytes().as_slice(),
            kind,
            data,
        ]
        .concat()
    }
    fn full(version: u8, data: &[u8]) -> Vec<u8> {
        [&[version, 0, 0, 0], data].concat()
    }
    fn ispe(w: u32, h: u32) -> Vec<u8> {
        bx(
            b"ispe",
            &full(0, &[w.to_be_bytes(), h.to_be_bytes()].concat()),
        )
    }
    // Minimal SPS with no reference pictures or scaling list and a full-range BT.601 VUI.
    fn sps() -> Vec<u8> {
        struct Writer(Vec<bool>);
        impl Writer {
            fn u(&mut self, value: u32, n: u32) {
                self.0.extend((0..n).rev().map(|i| value & (1 << i) != 0));
            }
            fn ue(&mut self, value: u32) {
                let bits = 32 - (value + 1).leading_zeros();
                self.u(0, bits - 1);
                self.u(value + 1, bits);
            }
        }
        let mut b = Writer(Vec::new());
        b.u(0, 4);
        b.u(0, 3);
        b.u(1, 1);
        for _ in 0..12 {
            b.u(0, 8);
        }
        b.ue(0);
        b.ue(1);
        b.ue(160);
        b.ue(120);
        b.u(0, 1);
        b.ue(0);
        b.ue(0);
        b.ue(0);
        b.u(0, 1);
        for _ in 0..9 {
            b.ue(0);
        }
        b.u(0, 1);
        b.u(0, 1);
        b.u(0, 1);
        b.u(0, 1);
        b.ue(0);
        b.u(0, 1);
        b.u(0, 1);
        b.u(0, 1);
        b.u(1, 1);
        b.u(0, 1);
        b.u(0, 1);
        b.u(1, 1);
        b.u(5, 3);
        b.u(1, 1);
        b.u(1, 1);
        b.u(1, 8);
        b.u(1, 8);
        b.u(6, 8);
        b.u(1, 1);
        while !b.0.len().is_multiple_of(8) {
            b.0.push(false);
        }
        let mut nal = vec![0x42, 1];
        let mut zeros = 0;
        for byte in
            b.0.chunks(8)
                .map(|v| v.iter().fold(0u8, |a, b| (a << 1) | u8::from(*b)))
        {
            if zeros >= 2 && byte <= 3 {
                nal.push(3);
                zeros = 0;
            }
            nal.push(byte);
            zeros = if byte == 0 { zeros + 1 } else { 0 };
        }
        nal
    }
    fn hvcc() -> Vec<u8> {
        let nal = sps();
        let mut bytes = vec![0; 22];
        bytes[0] = 1;
        bytes[21] = 3;
        bytes.extend_from_slice(&[1, 33, 0, 1]);
        bytes.extend_from_slice(&(nal.len() as u16).to_be_bytes());
        bytes.extend(nal);
        bx(b"hvcC", &bytes)
    }
    struct Fixture {
        types: Vec<[u8; 4]>,
        props: Vec<Vec<u8>>,
        associations: Vec<Vec<u8>>,
        locations: Vec<(u16, Vec<(u64, u64)>)>,
        refs: Vec<Vec<u8>>,
        idat: Vec<u8>,
    }
    impl Fixture {
        fn coded() -> Self {
            Self {
                types: vec![*b"hvc1", *b"hvc1"],
                props: vec![ispe(400, 300), ispe(160, 120), hvcc(), bx(b"irot", &[1])],
                associations: vec![vec![1, 3, 4], vec![2, 3, 4]],
                locations: vec![(0, vec![(0, 3)]), (0, vec![(3, 3)])],
                refs: vec![bx(b"thmb", &[0, 2, 0, 1, 0, 1])],
                idat: vec![],
            }
        }
        fn grid() -> Self {
            Self {
                types: vec![*b"grid", *b"hvc1", *b"hvc1"],
                props: vec![ispe(300, 120), ispe(160, 120), hvcc()],
                associations: vec![vec![1], vec![2, 3], vec![2, 3]],
                locations: vec![(1, vec![(0, 8)]), (0, vec![(100, 3)]), (0, vec![(200, 3)])],
                refs: vec![bx(b"dimg", &[0, 1, 0, 2, 0, 3, 0, 2])],
                idat: vec![0, 0, 0, 1, 1, 44, 0, 120],
            }
        }
        fn meta(&self) -> Vec<u8> {
            let pitm = bx(b"pitm", &full(0, &1u16.to_be_bytes()));
            let mut entries = Vec::new();
            for (i, kind) in self.types.iter().enumerate() {
                entries.extend(bx(
                    b"infe",
                    &full(
                        2,
                        &[
                            &((i + 1) as u16).to_be_bytes(),
                            &[0, 0],
                            kind.as_slice(),
                            &[0],
                        ]
                        .concat(),
                    ),
                ));
            }
            let iinf = bx(
                b"iinf",
                &full(
                    0,
                    &[&(self.types.len() as u16).to_be_bytes(), entries.as_slice()].concat(),
                ),
            );
            let mut loc = vec![0x88, 0]; // 64-bit offset and length, no base or extent index
            loc.extend_from_slice(&(self.locations.len() as u16).to_be_bytes());
            for (i, (method, extents)) in self.locations.iter().enumerate() {
                loc.extend_from_slice(&((i + 1) as u16).to_be_bytes());
                loc.extend_from_slice(&method.to_be_bytes());
                loc.extend_from_slice(&[0, 0]);
                loc.extend_from_slice(&(extents.len() as u16).to_be_bytes());
                for (offset, len) in extents {
                    loc.extend_from_slice(&offset.to_be_bytes());
                    loc.extend_from_slice(&len.to_be_bytes());
                }
            }
            let iloc = bx(b"iloc", &full(1, &loc));
            let mut assoc = (self.associations.len() as u32).to_be_bytes().to_vec();
            for (i, indices) in self.associations.iter().enumerate() {
                assoc.extend_from_slice(&((i + 1) as u16).to_be_bytes());
                assoc.push(indices.len() as u8);
                assoc.extend(indices);
            }
            let iprp = bx(
                b"iprp",
                &[
                    bx(b"ipco", &self.props.concat()),
                    bx(b"ipma", &full(0, &assoc)),
                ]
                .concat(),
            );
            full(
                0,
                &[
                    pitm,
                    iinf,
                    iloc,
                    bx(b"iref", &full(0, &self.refs.concat())),
                    iprp,
                    bx(b"idat", &self.idat),
                ]
                .concat(),
            )
        }
        fn file(&self, brand: &[u8; 4]) -> Vec<u8> {
            [
                bx(b"ftyp", &[brand.as_slice(), &[0; 4]].concat()),
                bx(b"meta", &self.meta()),
            ]
            .concat()
        }
    }
    #[test]
    fn thumbnail_metadata_and_hevc_brand_are_read_without_decoding() {
        let f = Fixture::coded();
        let info = read_info(&mut Cursor::new(f.file(b"heic"))).unwrap();
        assert_eq!(info.primary, (300, 400));
        assert_eq!(info.thumbs.len(), 1);
        let t = &info.thumbs[0];
        assert_eq!(
            (t.id, t.width, t.height, t.transform, t.shown()),
            (2, 160, 120, 3, (120, 160))
        );
        assert_eq!(
            t.yuv,
            Yuv {
                matrix: 6,
                full_range: true
            }
        );
        assert!(matches!(info.image, Some(Image::Coded(_))));
        assert!(read_info(&mut Cursor::new(f.file(b"avif"))).is_none());
    }
    #[test]
    fn grid_idat_preserves_dimg_order_and_output_size() {
        let mut f = Fixture::grid();
        let info = parse_meta(&f.meta()).unwrap();
        let Some(Image::Grid(g)) = info.image else {
            panic!("grid missing")
        };
        assert_eq!((g.cols, g.width, g.height, g.tiles.len()), (2, 300, 120, 2));
        assert_eq!(g.tiles.iter().map(|t| t.id).collect::<Vec<_>>(), [3, 2]);
        f.idat[3] = 2; // descriptor asks for three tiles, but dimg has two
        assert!(parse_meta(&f.meta()).unwrap().image.is_none());
    }
    #[test]
    fn rotation_and_mirror_order_map_to_wic_bits() {
        for (r, plain, h_before, h_after, v_before, v_after) in [
            (0, 0, 8, 8, 16, 16),
            (1, 3, 11, 9, 19, 17),
            (2, 2, 10, 10, 18, 18),
            (3, 1, 9, 11, 17, 19),
        ] {
            assert_eq!(transform(r, None, false), plain);
            assert_eq!(transform(r, Some(0), true), h_before);
            assert_eq!(transform(r, Some(0), false), h_after);
            assert_eq!(transform(r, Some(1), true), v_before);
            assert_eq!(transform(r, Some(1), false), v_after);
        }
        let mut f = Fixture::coded();
        f.props.push(bx(b"imir", &[0]));
        for (assoc, bits) in [(vec![2, 3, 5, 4], 11), (vec![2, 3, 4, 5], 9)] {
            f.associations[1] = assoc;
            assert_eq!(parse_meta(&f.meta()).unwrap().thumbs[0].transform, bits);
        }
    }
    #[test]
    fn sps_with_reference_picture_sets_still_yields_the_vui() {
        // SPS written by Windows' WIC HEIF encoder: one short-term set and
        // long_term_ref_pics_present_flag = 1 before the VUI (full range, no colour description
        // → matrix 2 "unspecified", which the conversion treats as BT.709 like WIC).
        let hex = "420101014000000300b00000030000030009a005820080773f2a4edcb937010d02040000030190000003019020";
        let nal: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        assert_eq!(
            sps_yuv(&nal),
            Some(Yuv {
                matrix: 2,
                full_range: true
            })
        );
    }
    #[test]
    fn container_nclx_overrides_sps_vui_and_crop_is_reported() {
        assert_eq!(
            sps_yuv(&sps()),
            Some(Yuv {
                matrix: 6,
                full_range: true
            })
        );
        let mut f = Fixture::coded();
        f.props.push(bx(b"colr", b"nclx\0\x01\0\x01\0\x01\0"));
        f.props.push(bx(b"clap", &[0; 32]));
        f.associations[1].extend([5, 6]);
        let t = parse_meta(&f.meta()).unwrap().thumbs.remove(0);
        assert_eq!(
            t.yuv,
            Yuv {
                matrix: 1,
                full_range: false
            }
        );
        assert!(t.cropped);
    }
    #[test]
    fn malformed_truncated_and_oversized_metadata_is_rejected() {
        let f = Fixture::coded();
        let bytes = f.file(b"heic");
        for n in 0..bytes.len() {
            assert!(
                read_info(&mut Cursor::new(&bytes[..n])).is_none(),
                "prefix {n}"
            );
        }
        let mut large = bx(b"ftyp", b"heic\0\0\0\0");
        large.extend_from_slice(&((MAX_META + 9) as u32).to_be_bytes());
        large.extend_from_slice(b"meta");
        assert!(read_info(&mut Cursor::new(large)).is_none());
        let mut broken = f.meta();
        broken.extend([0, 0, 0, 7, b'b', b'a', b'd', b'!']);
        assert!(parse_meta(&broken).is_none());
        let mut overflow = Fixture::coded();
        overflow.locations[0].1 = vec![(0, u64::MAX), (0, 2)];
        assert!(parse_meta(&overflow.meta()).is_none_or(|i| i.image.is_none()));
    }
    #[test]
    fn deterministic_metadata_mutations_and_loops_stay_bounded_without_panics() {
        fn check(meta: &[u8]) {
            let Some(info) = parse_meta(meta) else {
                return;
            };
            assert!(info.primary.0 > 0 && info.primary.1 > 0);
            let check_item = |item: &Item| {
                assert!(item.width > 0 && item.height > 0);
                let total = item
                    .extents
                    .iter()
                    .try_fold(0u64, |n, &(offset, len)| {
                        assert!(offset.checked_add(len).is_some());
                        n.checked_add(len)
                    })
                    .unwrap();
                assert!((1..=MAX_ITEM).contains(&total));
                assert!(item.params.len() as u64 <= MAX_META);
            };
            for thumb in &info.thumbs {
                check_item(thumb);
            }
            match &info.image {
                Some(Image::Coded(item)) => check_item(item),
                Some(Image::Grid(grid)) => {
                    assert!(grid.width > 0 && grid.height > 0 && grid.cols > 0);
                    assert!((1..=1024).contains(&grid.tiles.len()));
                    // These fixtures store their grid descriptor at idat offset zero. In
                    // surviving mutations, its row/column bytes still define the tile count.
                    let children = boxes(&meta[4..]).unwrap();
                    let descriptor = find(&children, b"idat").unwrap();
                    let rows = usize::from(descriptor[2]) + 1;
                    assert_eq!(grid.cols as usize, usize::from(descriptor[3]) + 1);
                    assert_eq!(grid.tiles.len(), rows * grid.cols as usize);
                    for tile in &grid.tiles {
                        check_item(tile);
                    }
                }
                None => {}
            }
        }
        let started = std::time::Instant::now();
        let mut cases = 0;
        for fixture in [Fixture::coded(), Fixture::grid()] {
            let meta = fixture.meta();
            check(&meta);
            let mut mutated = meta.clone();
            for offset in 0..meta.len() {
                for value in [
                    0,
                    255,
                    meta[offset].wrapping_add(1),
                    meta[offset].wrapping_sub(1),
                ] {
                    mutated[offset] = value;
                    check(&mutated);
                    cases += 1;
                }
                mutated[offset] = meta[offset];
            }
            for size in [0u32, 1] {
                for large in [0u64, 7, 15, u64::MAX / 2, u64::MAX] {
                    let mut header =
                        [size.to_be_bytes().as_slice(), b"meta", &large.to_be_bytes()].concat();
                    check(&header);
                    let mut extended = meta.clone();
                    extended.append(&mut header);
                    check(&extended);
                    cases += 2;
                }
            }
        }
        let mut seed = 0x1f2e_3d4c_5b6a_7988u64;
        for len in [0, 1, 3, 7, 8, 16, 32, 64, 128, 512, 1024, 4096] {
            for _ in 0..16 {
                let bytes: Vec<_> = (0..len)
                    .map(|_| {
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        seed as u8
                    })
                    .collect();
                check(&bytes);
                cases += 1;
            }
        }
        let mut self_thumb = Fixture::coded();
        self_thumb.refs = vec![bx(b"thmb", &[0, 1, 0, 1, 0, 1])];
        check(&self_thumb.meta());
        for refs in [vec![0, 1, 0, 2, 0, 1, 0, 1], vec![0, 1, 0, 2, 0, 2, 0, 1]] {
            let mut grid = Fixture::grid();
            grid.refs = vec![bx(b"dimg", &refs)];
            check(&grid.meta());
        }
        let mut looped = Fixture::grid();
        looped.types[2] = *b"grid";
        looped.refs = vec![
            bx(b"dimg", &[0, 1, 0, 2, 0, 3, 0, 3]),
            bx(b"dimg", &[0, 3, 0, 1, 0, 1]),
        ];
        check(&looped.meta());
        eprintln!(
            "HEIF deterministic parser mutations: {} cases in {:?}",
            cases + 4,
            started.elapsed()
        );
    }
    #[test]
    fn repeated_thumbnail_references_do_not_copy_parameter_sets() {
        let mut f = Fixture::coded();
        let mut refs = vec![0, 2, 0, 128];
        for _ in 0..128 {
            refs.extend([0, 1]);
        }
        f.refs = vec![bx(b"thmb", &refs), bx(b"thmb", &[0, 2, 0, 1, 0, 1])];
        assert_eq!(parse_meta(&f.meta()).unwrap().thumbs.len(), 1);
    }
    #[test]
    fn shared_large_hvcc_cannot_amplify_parsed_items_past_metadata_budget() {
        let mut f = Fixture::coded();
        // Every item refers to one 60 KiB property. The file is small, but eagerly copying
        // it for each thumbnail (or each repeated grid tile) must not bypass the bound.
        let mut hvcc = f.props[2][8..].to_vec();
        hvcc[22] = 2;
        hvcc.extend([32, 0, 1]);
        hvcc.extend(60_000u16.to_be_bytes());
        hvcc.extend(vec![1; 60_000]);
        f.props[2] = bx(b"hvcC", &hvcc);
        f.types = vec![*b"hvc1"; 33];
        f.associations = vec![vec![2, 3]; 33];
        f.associations[0] = vec![1, 3];
        f.locations = vec![(0, vec![(0, 3)]); 33];
        f.refs = (2u16..=33)
            .map(|id| bx(b"thmb", &[id.to_be_bytes(), [0, 1], [0, 1]].concat()))
            .collect();
        let meta = f.meta();
        assert!(meta.len() < 70_000);
        assert!(parse_meta(&meta).is_none());
        f.types[0] = *b"grid";
        f.props[0] = ispe(5120, 120);
        f.associations[0] = vec![1];
        f.locations[0] = (1, vec![(0, 8)]);
        f.idat = vec![0, 0, 0, 31, 0x14, 0, 0, 120];
        let mut refs = vec![0, 1, 0, 32];
        for _ in 0..32 {
            refs.extend([0, 2]);
        }
        f.refs = vec![bx(b"dimg", &refs)];
        assert!(parse_meta(&f.meta()).is_none());
    }
    #[test]
    fn annex_b_accepts_one_two_four_byte_lengths_and_reads_extents() {
        let mut item = parse_meta(&Fixture::coded().meta())
            .unwrap()
            .thumbs
            .remove(0);
        item.params = vec![0, 0, 0, 1, 0x42, 1];
        for n in [1u8, 2, 4] {
            item.nal_length = n;
            let prefix = |v: u32| v.to_be_bytes()[4 - n as usize..].to_vec();
            let data = [prefix(2), vec![0x26, 1], prefix(1), vec![0x80]].concat();
            let expected = [
                item.params.clone(),
                vec![0, 0, 0, 1, 0x26, 1, 0, 0, 0, 1, 0x80],
            ]
            .concat();
            assert_eq!(annex_b(&item, &data), Some(expected.clone()));
            item.extents = vec![(1, 2), (5, (data.len() - 2) as u64)];
            let file = [vec![9], data[..2].to_vec(), vec![8, 8], data[2..].to_vec()].concat();
            assert_eq!(read_item(&mut Cursor::new(file), &item), Some(expected));
            assert!(annex_b(&item, &data[..data.len() - 1]).is_none());
        }
        item.extents = vec![(0, MAX_ITEM + 1)];
        assert!(read_item(&mut Cursor::new([]), &item).is_none());
        item.extents = vec![(0, u64::MAX), (0, 2)];
        assert!(read_item(&mut Cursor::new([]), &item).is_none());
        for n in 0..sps().len() {
            let _ = sps_yuv(&sps()[..n]);
        }
    }
}
