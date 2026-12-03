fn le16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}
fn le32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}
fn le64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn zip(entries: &[(&[u8], u16, u16, u32, u32)], zip64: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    for &(name, flags, method, compressed, original) in entries {
        let mut header = [0; 46];
        header[..4].copy_from_slice(b"PK\x01\x02");
        le16(&mut header, 8, flags);
        le16(&mut header, 10, method);
        le32(&mut header, 20, if zip64 { u32::MAX } else { compressed });
        le32(&mut header, 24, if zip64 { u32::MAX } else { original });
        le16(&mut header, 28, name.len() as u16);
        le16(&mut header, 30, if zip64 { 20 } else { 0 });
        bytes.extend_from_slice(&header);
        bytes.extend_from_slice(name);
        if zip64 {
            bytes.extend_from_slice(b"\x01\0\x10\0");
            bytes.extend_from_slice(&u64::from(original).to_le_bytes());
            bytes.extend_from_slice(&u64::from(compressed).to_le_bytes());
        }
    }
    let directory_size = bytes.len();
    if zip64 {
        let mut record = [0; 56];
        record[..4].copy_from_slice(b"PK\x06\x06");
        le64(&mut record, 4, 44);
        le64(&mut record, 24, entries.len() as u64);
        le64(&mut record, 32, entries.len() as u64);
        le64(&mut record, 40, directory_size as u64);
        bytes.extend_from_slice(&record);
        let mut locator = [0; 20];
        locator[..4].copy_from_slice(b"PK\x06\x07");
        le64(&mut locator, 8, directory_size as u64);
        le32(&mut locator, 16, 1);
        bytes.extend_from_slice(&locator);
    }
    let mut end = [0; 22];
    end[..4].copy_from_slice(b"PK\x05\x06");
    let count = if zip64 {
        u16::MAX
    } else {
        entries.len() as u16
    };
    le16(&mut end, 8, count);
    le16(&mut end, 10, count);
    le32(
        &mut end,
        12,
        if zip64 {
            u32::MAX
        } else {
            directory_size as u32
        },
    );
    bytes.extend_from_slice(&end);
    bytes
}

use super::*;
use std::io::Cursor;

#[test]
fn streamed_member_checks_size_crc_cancel_and_central_descriptor_values() {
    for method in [0, 8] {
        for plain in [vec![], (0..210_000).map(|i| (i % 251) as u8).collect()] {
            let payload = if method == 8 {
                miniz_oxide::deflate::compress_to_vec(&plain, 6)
            } else {
                plain.clone()
            };
            let mut local = vec![0; 30];
            local[..4].copy_from_slice(b"PK\x03\x04");
            le16(&mut local, 6, 8);
            le16(&mut local, 8, method);
            le16(&mut local, 26, 5);
            le16(&mut local, 28, 3);
            local.extend_from_slice(b"a.txt123");
            local.extend_from_slice(&payload);
            let mut entry = Member {
                method,
                encrypted: false,
                safe_path: true,
                directory_start: local.len() as u64,
                local: 0,
                crc: crc32(&plain),
                compressed: payload.len() as u64,
            };
            let mut out = vec![];
            extract_entry(
                &mut Cursor::new(&local),
                &mut out,
                &entry,
                plain.len() as u64,
                || false,
            )
            .unwrap();
            assert_eq!(out, plain);
            assert_eq!(
                extract_entry(
                    &mut Cursor::new(&local),
                    &mut out,
                    &entry,
                    plain.len() as u64,
                    || true
                ),
                Err(ArchiveError::Cancelled)
            );
            entry.crc ^= 1;
            assert_eq!(
                extract_entry(
                    &mut Cursor::new(&local),
                    &mut Vec::new(),
                    &entry,
                    plain.len() as u64,
                    || false
                ),
                Err(ArchiveError::Corrupt)
            );
        }
    }
}
struct Decoder(u32);
impl CodePageDecoder for Decoder {
    fn system_ansi_code_page(&self) -> u32 {
        self.0
    }
    fn decode_code_page(&self, cp: u32, b: &[u8]) -> Option<String> {
        match (cp, b) {
            (936, b"\xd6\xd0") => Some("中".into()),
            (949, b"\xc7\xd1") => Some("한".into()),
            (936, b"\xc3\xa9") => Some("茅".into()),
            (949, b"\xc2\xa1.txt") => Some("징.txt".into()),
            (936, b"\xc2\xa1.txt") => Some("隆.txt".into()),
            _ => None,
        }
    }
}
#[test]
fn mixed_efs_is_per_entry_even_in_zip64() {
    for wide in [false, true] {
        let b = zip(
            &[
                (b"\xc3\xa9", 0, 0, 0, 0),
                (b"\xc3\xa9", 2048, 0, 0, 0),
                (b"\xd6\xd0", 0, 0, 0, 0),
            ],
            wide,
        );
        let a = read_index(
            &mut Cursor::new(b),
            936,
            10,
            &Decoder(949),
            || false,
            |_, _| 0,
        )
        .unwrap();
        let names: Vec<_> = a
            .children(0)
            .iter()
            .map(|&i| a.node(i).name.as_str())
            .collect();
        assert!(names.contains(&"茅") && names.contains(&"é") && names.contains(&"中"));
    }
    assert_eq!(decode_name(b"\xc7\xd1", 0, 0, &Decoder(949)), "한");
    assert_eq!(decode_name(b"\xc3\xa9", 0, 0, &Decoder(936)), "é");
    assert_eq!(decode_name(b"\xff", 0, 0, &Decoder(65001)), "�");
}
#[test]
fn tree_kinds_normalization_and_newest_descendant() {
    let mut b = zip(
        &[
            ("e\u{301}\\sub/a".as_bytes(), 2048, 0, 0, 0),
            ("é/x".as_bytes(), 2048, 0, 0, 0),
            (b"dir", 0, 0, 0, 0),
            (b"a:stream", 0, 0, 0, 0),
        ],
        false,
    );
    le16(&mut b, 14, 10);
    let dir = b
        .windows(4)
        .enumerate()
        .filter(|(_, w)| *w == b"PK\x01\x02")
        .nth(2)
        .unwrap()
        .0;
    le32(&mut b, dir + 38, 0x10);
    let a = read_index(
        &mut Cursor::new(b),
        0,
        10,
        &Decoder(936),
        || false,
        |d, _| u64::from(d),
    )
    .unwrap();
    assert_eq!(a.node(a.folder("é").unwrap()).modified, 10);
    assert!(a.folder("dir").is_some());
    assert!(a.folder("é/sub/a").is_none());
    assert_eq!((a.summary.files, a.summary.folders), (3, 3));
}
#[test]
fn classic_max_count_and_bad_records() {
    let row = (&b"x"[..], 0, 0, 0, 0);
    let read = |b: Vec<u8>, limit| {
        read_index(
            &mut Cursor::new(b),
            0,
            limit,
            &Decoder(0),
            || false,
            |_, _| 0,
        )
    };
    assert_eq!(
        read(zip(&vec![row; 65535], false), 65535)
            .unwrap()
            .summary
            .files,
        65535
    );
    let mut b = zip(&[row], false);
    assert_eq!(read(b.clone(), 0).err(), Some(ArchiveError::EntryLimit));
    let end = b.len() - 22;
    le16(&mut b, end + 4, 1);
    assert_eq!(read(b.clone(), 1).err(), Some(ArchiveError::MultiDisk));
    le16(&mut b, end + 4, 0);
    le32(&mut b, end + 16, 1000);
    assert_eq!(read(b.clone(), 1).err(), Some(ArchiveError::Corrupt));
    b.pop();
    assert_eq!(read(b, 1).err(), Some(ArchiveError::Corrupt));
    assert_eq!(
        read(zip(&[(b"x", 0x40, 0, 0, 0)], false), 1).err(),
        Some(ArchiveError::Encrypted)
    );
}
#[test]
fn names_crc_and_extraction_paths() {
    assert_eq!(ARCHIVE_EXTENSIONS.len(), 14);
    for ext in ARCHIVE_EXTENSIONS {
        assert!(is_archive_file_name(
            &format!("sample{}", ext.to_uppercase()),
            false
        ));
    }
    assert!(!is_browsable_archive_name("x.zip", true));
    for bad in [
        "../x",
        r"x\..\q",
        "/a",
        r"\\host\x",
        "C:x",
        "a:stream",
        "a/.. /x",
        "NUL.txt",
    ] {
        assert!(!safe_relative_path(bad), "{bad}");
    }
    assert!(safe_relative_path("one/two/"));
    assert_eq!(crc32(b""), 0);
    assert_eq!(crc32(b"123456789"), 0xcbf43926);
    let mut c = Crc32::default();
    c.update(b"1234");
    c.update(b"56789");
    assert_eq!(c.finish(), 0xcbf43926);
}

#[test]
fn legacy_ambiguous_filename_table() {
    let rows = [
        (&b"\xc2\xa1.txt"[..], 0, 0, 0, 0),
        (&b"\xc2\xa1.txt"[..], 0x800, 0, 0, 0),
    ];
    for (cp, expected) in [(0, "¡.txt"), (949, "징.txt"), (936, "隆.txt")] {
        for wide in [false, true] {
            let index = read_index(
                &mut Cursor::new(zip(&rows, wide)),
                cp,
                2,
                &Decoder(949),
                || false,
                |_, _| 0,
            )
            .unwrap();
            let summary = summarize(index);
            assert_eq!(summary.rows[0].name, expected);
            assert_eq!(summary.rows[1].name, "¡.txt");
        }
    }
}
#[test]
fn directory_bounds_and_cancellation() {
    let mut bytes = zip(&[(b"name", 0, 0, 0, 0)], false);
    let start = bytes.len() - 22;
    assert_eq!(
        read_index(
            &mut Cursor::new(&bytes),
            0,
            1,
            &Decoder(936),
            || true,
            |_, _| 0
        )
        .err(),
        Some(ArchiveError::Cancelled)
    );
    le32(&mut bytes, start + 12, DIRECTORY_LIMIT as u32 + 1);
    assert_eq!(
        directory::Directory::locate(&mut Cursor::new(bytes), 1).err(),
        Some(ArchiveError::DirectoryTooLarge)
    );
}
