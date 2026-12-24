use crate::exif::{jpeg_orientation, rotate_jpeg, ExifError};
use crate::quicklook::Rotation;

const SCAN: &[u8] = &[0xFF, 0xDA, 0x00, 0x04, 0x11, 0x22, 0x33, 0x44, 0xFF, 0xD9];

fn jfif() -> Vec<u8> {
    let mut v = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
    v.extend_from_slice(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
    v
}

fn app1(tiff: &[u8]) -> Vec<u8> {
    let mut v = vec![0xFF, 0xE1];
    v.extend_from_slice(&((tiff.len() + 8) as u16).to_be_bytes());
    v.extend_from_slice(b"Exif\0\0");
    v.extend_from_slice(tiff);
    v
}

/// Little-endian TIFF with IFD0 = [Orientation = value].
fn tiff_with_orientation(value: u16) -> Vec<u8> {
    let mut t = b"II\x2a\0\x08\0\0\0".to_vec();
    t.extend_from_slice(&1u16.to_le_bytes());
    t.extend_from_slice(&0x0112u16.to_le_bytes());
    t.extend_from_slice(&3u16.to_le_bytes());
    t.extend_from_slice(&1u32.to_le_bytes());
    t.extend_from_slice(&value.to_le_bytes());
    t.extend_from_slice(&[0, 0]);
    t.extend_from_slice(&0u32.to_le_bytes());
    t
}

/// Big-endian TIFF: IFD0 = [Make (ASCII, offset), ExifIFD pointer], Make data after IFD0.
fn tiff_without_orientation() -> Vec<u8> {
    let mut t = b"MM\0\x2a\0\0\0\x08".to_vec();
    t.extend_from_slice(&2u16.to_be_bytes());
    // 0x010F Make, ASCII, count 6, offset 38
    t.extend_from_slice(&0x010Fu16.to_be_bytes());
    t.extend_from_slice(&2u16.to_be_bytes());
    t.extend_from_slice(&6u32.to_be_bytes());
    t.extend_from_slice(&38u32.to_be_bytes());
    // 0x8769 Exif IFD pointer, LONG, 1, value 44
    t.extend_from_slice(&0x8769u16.to_be_bytes());
    t.extend_from_slice(&4u16.to_be_bytes());
    t.extend_from_slice(&1u32.to_be_bytes());
    t.extend_from_slice(&44u32.to_be_bytes());
    t.extend_from_slice(&0u32.to_be_bytes()); // next IFD
    assert_eq!(t.len(), 38);
    t.extend_from_slice(b"Oriel\0"); // Make data at 38
    t.extend_from_slice(&0u16.to_be_bytes()); // empty Exif IFD at 44
    t.extend_from_slice(&0u32.to_be_bytes());
    t
}

fn scan_preserved(out: &[u8]) {
    assert!(out.ends_with(SCAN), "image data must be untouched");
}

#[test]
fn adds_minimal_exif_after_jfif() {
    let mut jpeg = jfif();
    jpeg.extend_from_slice(SCAN);
    assert_eq!(jpeg_orientation(&jpeg), 1);
    let out = rotate_jpeg(&jpeg, Rotation::new(1)).unwrap();
    assert_eq!(jpeg_orientation(&out), 6);
    assert!(out.starts_with(&jfif()), "APP0 stays first");
    scan_preserved(&out);
    // Without APP0 the segment follows SOI.
    let bare = [&[0xFF, 0xD8][..], SCAN].concat();
    let out = rotate_jpeg(&bare, Rotation::new(3)).unwrap();
    assert_eq!(&out[..4], &[0xFF, 0xD8, 0xFF, 0xE1]);
    assert_eq!(jpeg_orientation(&out), 8);
}

#[test]
fn patches_existing_orientation_in_place() {
    let jpeg = [&[0xFF, 0xD8][..], &app1(&tiff_with_orientation(6)), SCAN].concat();
    assert_eq!(jpeg_orientation(&jpeg), 6);
    let out = rotate_jpeg(&jpeg, Rotation::new(1)).unwrap();
    assert_eq!(out.len(), jpeg.len());
    assert_eq!(jpeg_orientation(&out), 3);
    let changed = out.iter().zip(&jpeg).filter(|(a, b)| a != b).count();
    assert!(changed <= 2);
    // Mirrored orientations keep their mirror.
    let mirrored = [&[0xFF, 0xD8][..], &app1(&tiff_with_orientation(2)), SCAN].concat();
    assert_eq!(
        jpeg_orientation(&rotate_jpeg(&mirrored, Rotation::new(1)).unwrap()),
        7
    );
    // Zero turns leave the value alone.
    assert_eq!(rotate_jpeg(&jpeg, Rotation::new(0)).unwrap(), jpeg);
}

#[test]
fn relocates_ifd0_when_the_tag_is_missing() {
    let tiff = tiff_without_orientation();
    let jpeg = [&jfif()[..], &app1(&tiff), SCAN].concat();
    let out = rotate_jpeg(&jpeg, Rotation::new(2)).unwrap();
    assert_eq!(jpeg_orientation(&out), 3);
    scan_preserved(&out);
    // The original TIFF bytes (incl. Make data at its old offset) are still there.
    let start = jfif().len() + 10;
    let new_tiff = &out[start..];
    assert_eq!(&new_tiff[38..44], b"Oriel\0");
    assert_eq!(&new_tiff[8..38], &tiff[8..38]);
    // New IFD0: Make, Orientation, ExifIFD — in tag order, ExifIFD offset unchanged.
    let ifd = u32::from_be_bytes(new_tiff[4..8].try_into().unwrap()) as usize;
    assert_eq!(ifd % 2, 0);
    assert_eq!(u16::from_be_bytes([new_tiff[ifd], new_tiff[ifd + 1]]), 3);
    let tag =
        |i: usize| u16::from_be_bytes([new_tiff[ifd + 2 + i * 12], new_tiff[ifd + 3 + i * 12]]);
    assert_eq!([tag(0), tag(1), tag(2)], [0x010F, 0x0112, 0x8769]);
    let exif_ptr = ifd + 2 + 2 * 12 + 8;
    assert_eq!(
        u32::from_be_bytes(new_tiff[exif_ptr..exif_ptr + 4].try_into().unwrap()),
        44
    );
    // The APP1 length matches the new payload.
    let len = u16::from_be_bytes([out[jfif().len() + 2], out[jfif().len() + 3]]) as usize;
    assert_eq!(jfif().len() + 2 + len + SCAN.len(), out.len());
}

#[test]
fn rejects_non_jpeg_and_truncated_input() {
    assert_eq!(
        rotate_jpeg(b"\x89PNG\r\n", Rotation::new(1)),
        Err(ExifError::NotJpeg)
    );
    let truncated = [0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x40, b'E'];
    assert_eq!(
        rotate_jpeg(&truncated, Rotation::new(1)),
        Err(ExifError::Truncated)
    );
    let mut bad = jfif();
    bad.extend_from_slice(&app1(b"XX\0\0\0\0\0\0"));
    bad.extend_from_slice(SCAN);
    assert_eq!(rotate_jpeg(&bad, Rotation::new(1)), Err(ExifError::BadExif));
}
