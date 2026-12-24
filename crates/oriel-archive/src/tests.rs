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
                aes: None,
                check_byte: 0,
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
#[test]
fn writer_streams_cjk_and_emits_zip64_at_the_count_sentinel() {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let bytes = vec![19; 2 * 1024 * 1024 + 13];
    let mut calls = 0;
    zip.file("中文\\한글.txt", (33, 0), &mut bytes.as_slice(), |_| {
        calls += 1;
        Ok(())
    })
    .unwrap();
    assert!(calls >= 3);
    for n in 1..65535 {
        zip.directory(&format!("empty{n}"), (33, 0)).unwrap();
    }
    let mut data = zip.finish().unwrap();
    assert!(data.get_ref().windows(4).any(|s| s == b"PK\x06\x07"));
    let tree = read_index(&mut data, 0, 65535, &Decoder(0), || false, |_, _| 0).unwrap();
    assert_eq!(tree.entry_count, 65535);
    assert!(tree.folder("empty65534").is_some());
    let n = tree.node(tree.entry("中文/한글.txt").unwrap());
    let mut out = Vec::new();
    extract_entry(
        &mut data,
        &mut out,
        n.member.as_ref().unwrap(),
        n.size,
        || false,
    )
    .unwrap();
    assert_eq!(out, bytes);
}

#[test]
fn writer_uses_zip64_for_a_large_local_offset() {
    use std::io::{self, Read, Seek, SeekFrom, Write};
    const BASE: u64 = u32::MAX as u64;
    // Model a large preamble without reserving or seeking over four GiB of disk.
    struct Tail(Cursor<Vec<u8>>);
    impl Seek for Tail {
        fn seek(&mut self, at: SeekFrom) -> io::Result<u64> {
            let at = match at {
                SeekFrom::Start(n) => SeekFrom::Start(
                    n.checked_sub(BASE)
                        .ok_or_else(|| io::Error::other("before archive"))?,
                ),
                other => other,
            };
            Ok(BASE + self.0.seek(at)?)
        }
    }
    impl Read for Tail {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            self.0.read(out)
        }
    }
    impl Write for Tail {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.write(bytes)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut writer = ZipWriter::new(Tail(Cursor::new(Vec::new())));
    // Keep the reader's 65,557-byte end-of-directory scan inside the simulated tail.
    for n in 0..1300 {
        writer.directory(&format!("folder{n}"), (33, 0)).unwrap()
    }
    writer
        .file("one", (33, 0), &mut &b"offset"[..], |_| Ok(()))
        .unwrap();
    let mut stream = writer.finish().unwrap();
    let index = read_index(&mut stream, 0, 1500, &Decoder(0), || false, |_, _| 0).unwrap();
    let node = index.node(index.entry("one").unwrap());
    assert!(node.member.as_ref().unwrap().local > BASE);
    let mut actual = vec![];
    extract_entry(
        &mut stream,
        &mut actual,
        node.member.as_ref().unwrap(),
        node.size,
        || false,
    )
    .unwrap();
    assert_eq!(actual, b"offset");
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
        Some(ArchiveError::Unsupported)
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

#[test]
fn native_entries_share_the_zip_tree() {
    let mut b = NativeIndexBuilder::new(100);
    let file = |name, size, direct| NativeEntry {
        name,
        size,
        direct,
        modified: size,
        compressed: Some(9),
        crc: Some(1),
        ..Default::default()
    };
    for e in [
        NativeEntry {
            name: ".",
            directory: true,
            ..Default::default()
        },
        NativeEntry {
            name: "空",
            directory: true,
            ..Default::default()
        },
        file("./b.txt", 7, true),
        file("sub\\深/x.md", 5, true),
        file("../up.txt", 1, true),
        file("/abs.txt", 1, true),
    ] {
        b.add(e).unwrap();
    }
    let a = b.finish();
    assert_eq!(a.entry_count, 6);
    assert_eq!((a.summary().files, a.summary().folders), (4, 4));
    assert_eq!(a.summary().original, 14);
    let names: Vec<_> = a.children(0).iter().map(|&i| &*a.node(i).name).collect();
    assert_eq!(names, ["..", "sub", "空", "abs.txt", "b.txt"]);
    assert_eq!(a.node(a.folder("sub").unwrap()).modified, 5);
    let native = |p: &str| a.node(a.entry(p).unwrap()).native.as_ref().unwrap();
    assert_eq!(native("b.txt").name, "./b.txt");
    assert_eq!(native("b.txt").compressed, Some(9));
    assert!(native("b.txt").has_safe_path() && native("sub/深/x.md").has_safe_path());
    assert!(!native("../up.txt").has_safe_path() && !native("abs.txt").has_safe_path());

    // A block's packed size sits on its first entry, so it describes none of them.
    let mut b = NativeIndexBuilder::new(2);
    b.add(file("a", 1, true)).unwrap();
    b.add(file("b", 1, false)).unwrap();
    assert_eq!(b.add(file("c", 1, true)), Err(ArchiveError::EntryLimit));
    let a = b.finish();
    let first = a.node(a.entry("a").unwrap()).native.as_ref().unwrap();
    assert!(first.compressed.is_none() && first.direct);
}
#[test]
fn browsable_names_and_boundaries() {
    for (name, yes) in [
        ("a.zip", true),
        ("a.7Z", true),
        ("a.RAR", true),
        ("a.tar", false),
        ("a.tar.gz", false),
        ("7z", false),
    ] {
        assert_eq!(is_browsable_archive_name(name, false), yes, "{name}");
        assert!(!is_browsable_archive_name(name, true));
    }
    let ends = |s: &'static str| archive_boundaries(s).map(|i| &s[..i]).collect::<Vec<_>>();
    assert_eq!(
        ends(r"D:\x.7z.old\a.rar\b.ZIP/c.7z"),
        [
            r"D:\x.7z.old\a.rar",
            r"D:\x.7z.old\a.rar\b.ZIP",
            r"D:\x.7z.old\a.rar\b.ZIP/c.7z"
        ]
    );
    assert!(ends("D:\\中.7").is_empty());
    assert!(mentions_browsable_archive(r"D:\A.7z\x"));
    assert!(!mentions_browsable_archive(r"D:\a7z\x"));
}
#[test]
fn rar5_seeks_across_four_gib_without_reading_payload() {
    use std::io::{self, Read, Seek, SeekFrom};
    struct Sparse {
        data: Cursor<Vec<u8>>,
        read: usize,
        skipped: bool,
    }
    impl Read for Sparse {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            assert!(
                self.skipped || self.data.position() + b.len() as u64 <= 20,
                "read into payload"
            );
            let n = self.data.read(b)?;
            self.read += n;
            Ok(n)
        }
    }
    impl Seek for Sparse {
        fn seek(&mut self, p: SeekFrom) -> io::Result<u64> {
            if p == SeekFrom::Current(1 << 32) {
                assert_eq!(self.data.position(), 20);
                self.skipped = true;
                return Ok(self.data.position() + (1 << 32));
            }
            self.data.seek(p)
        }
    }
    let mut data = b"Rar!\x1a\x07\x01\x00\0\0\0\0\x07\x02\x02\x80\x80\x80\x80\x10".to_vec();
    data.extend(b"\0\0\0\0\x21\x04\0\0\x01\x0f");
    data.extend([0; 28]);
    let mut reader = Sparse {
        data: Cursor::new(data),
        read: 0,
        skipped: false,
    };
    assert!(rar5_password_check(&mut reader, || false)
        .unwrap()
        .is_some());
    assert!(reader.skipped && reader.read < 65536);
}
#[test]
fn rar_is_solid_reads_both_generations() {
    // Check the solid flag in RAR 5 and RAR 4 main headers.
    let five = b"Rar!\x1a\x07\x01\x00";
    for (main, expected) in [
        (&b"\x7f\xa0\x5f\xc4\x04\x01\x00\x07\x00"[..], true),
        (b"\x7b\x65\x33\xa0\x04\x01\x00\x03\x00", false),
        (b"\xc5\x1a\x33\x32\x03\x01\x00\x00\x9b", false),
        (b"\x00\x00\x00\x00\x05\x01\x01\x02\x04\x00", true),
        (b"\x7f\xa0", true),
    ] {
        assert_eq!(
            rar_is_solid(&[&five[..], main].concat()),
            expected,
            "{main:x?}"
        );
    }
    let four = |flags: u8| [b"Rar!\x1a\x07\x00\xcf\x90\x73", &[flags, 0, 13, 0][..]].concat();
    assert!(!rar_is_solid(&four(0)));
    assert!(rar_is_solid(&four(8)));
    assert!(!rar_is_solid(&four(0x11)));
    assert!(rar_is_solid(b"PK\x03\x04"));
}
#[cfg(target_arch = "x86_64")]
#[test]
fn split_rar_parts_are_browsable_through_any_rar_extension() {
    for (name, expected) in [
        ("a.rar", true),
        ("a.part1.rar", true),
        ("A.PART002.RAR", true),
        ("a.part.rar", true),
        ("part1.rar", true),
        ("a.part1.zip", true),
        ("a.r00", false),
    ] {
        assert_eq!(is_browsable_archive_name(name, false), expected, "{name}");
        let path = format!(r"D:\中\{name}");
        let inside = format!(r"{path}\x");
        assert_eq!(archive_boundaries(&path).count(), usize::from(expected));
        assert_eq!(archive_boundaries(&inside).count(), usize::from(expected));
    }
}
