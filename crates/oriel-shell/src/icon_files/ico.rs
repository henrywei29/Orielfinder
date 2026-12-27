//! The `.ico` format: a list of pictures of one icon in different sizes and
//! colour depths, followed by the pictures themselves.

/// How every `.ico` file starts: a reserved zero and the type "icon".
pub const START: [u8; 4] = [0, 0, 1, 0];
const HEADER: usize = 6;
const ENTRY: usize = 16;
/// Programs use the same list with a two-byte resource number in place of the
/// four-byte position in the file.
const GROUP_ENTRY: usize = 14;
/// The part both kinds of entry share: size, colours and colour depth.
const DESCRIPTION: usize = 8;

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let bytes = bytes.get(at..at + 2)?;
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

/// The entries of the list, each `entry_size` bytes long.
fn entries(list: &[u8], entry_size: usize) -> Option<impl Iterator<Item = &[u8]>> {
    if !list.starts_with(&START) {
        return None;
    }
    let count = usize::from(u16_at(list, 4)?);
    let entries = list.get(HEADER..HEADER + count * entry_size)?;
    Some(entries.chunks_exact(entry_size))
}

/// The longer side in pixels. One byte cannot hold 256, which is written as 0.
fn side(entry: &[u8]) -> u32 {
    let length = |byte: u8| if byte == 0 { 256 } else { u32::from(byte) };
    length(entry[0]).max(length(entry[1]))
}

/// The smallest picture that is at least `pixels` large, or else the largest
/// one; in the most colours available. The result is an `.ico` file with only
/// this picture, because decoders put the pictures in an order of their own.
pub fn best_picture(ico: &[u8], pixels: u32) -> Option<Vec<u8>> {
    let sides: Vec<_> = entries(ico, ENTRY)?.map(side).collect();
    let large_enough = sides.iter().filter(|&&side| side >= pixels).min();
    let best_side = large_enough.or_else(|| sides.iter().max())?;
    let color_depth = |entry: &&[u8]| u16_at(entry, 6);
    let entry = entries(ico, ENTRY)?
        .filter(|entry| side(entry) == *best_side)
        .max_by_key(color_depth)?;
    let length = u32_at(entry, 8)? as usize;
    let position = u32_at(entry, 12)? as usize;
    let picture = ico.get(position..position.checked_add(length)?)?;
    build(&[(&entry[..DESCRIPTION], picture)])
}

/// Builds an `.ico` file from the list a program has for one icon. Pictures
/// that cannot be read are left out.
pub fn from_group(group: &[u8], picture: impl Fn(u16) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    let pictures: Vec<_> = entries(group, GROUP_ENTRY)?
        .filter_map(|entry| Some((&entry[..DESCRIPTION], picture(u16_at(entry, 12)?)?)))
        .collect();
    let pictures: Vec<_> = pictures
        .iter()
        .map(|(description, picture)| (*description, picture.as_slice()))
        .collect();
    build(&pictures)
}

/// `None` without any picture: decoders refuse such a file.
fn build(pictures: &[(&[u8], &[u8])]) -> Option<Vec<u8>> {
    if pictures.is_empty() {
        return None;
    }
    let mut ico = START.to_vec();
    ico.extend(u16::try_from(pictures.len()).ok()?.to_le_bytes());
    let mut position = HEADER + pictures.len() * ENTRY;
    for (description, picture) in pictures {
        ico.extend(*description);
        ico.extend(u32::try_from(picture.len()).ok()?.to_le_bytes());
        ico.extend(u32::try_from(position).ok()?.to_le_bytes());
        position += picture.len();
    }
    for (_, picture) in pictures {
        ico.extend(*picture);
    }
    Some(ico)
}
