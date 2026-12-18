//! Deterministic, stored ZIP fixtures for the M8 desktop browsing checks.
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Component, Path, PathBuf},
};
// 与 oriel_core::test_root::ROOT 保持一致。
const ROOT: &str = r"D:\project\Orielfolder\oriel-tests";
fn output_path(input: &Path) -> io::Result<PathBuf> {
    if input
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(io::Error::other("parent components are not allowed"));
    }
    let absolute = if input.is_absolute() {
        input.to_path_buf()
    } else {
        std::env::current_dir()?.join(input)
    };
    let mut ancestor = absolute.as_path();
    let mut suffix = Vec::new();
    while !ancestor.exists() {
        suffix.push(
            ancestor
                .file_name()
                .ok_or_else(|| io::Error::other("invalid output"))?
                .to_owned(),
        );
        ancestor = ancestor
            .parent()
            .ok_or_else(|| io::Error::other("invalid output"))?;
    }
    let mut resolved = ancestor.canonicalize()?;
    for part in suffix.into_iter().rev() {
        resolved.push(part);
    }

    let key = resolved
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('/', r"\")
        .to_uppercase();
    let allowed = Path::new(ROOT).join(r"fixtures\m8-zip");
    if !Path::new(&key).starts_with(allowed.to_string_lossy().to_uppercase()) {
        return Err(io::Error::other(
            "output must be under oriel-tests/fixtures/m8-zip",
        ));
    }
    Ok(resolved)
}
fn u16s(out: &mut Vec<u8>, values: &[u16]) {
    out.extend(values.iter().flat_map(|v| v.to_le_bytes()));
}
fn u32s(out: &mut Vec<u8>, values: &[u32]) {
    out.extend(values.iter().flat_map(|v| v.to_le_bytes()));
}
fn zip(names: impl IntoIterator<Item = (Vec<u8>, u16)>, force64: bool) -> Vec<u8> {
    let mut data = Vec::new();
    let mut central = Vec::new();
    let mut count = 0u64;
    for (name, flags) in names {
        let offset = data.len() as u32;
        let directory = name.ends_with(b"/");
        let payload: &[u8] = if directory {
            b""
        } else {
            b"Oriel ZIP fixture\n"
        };
        let crc = oriel_archive::crc32(payload);
        let size = payload.len() as u32;
        u32s(&mut data, &[0x04034b50]);
        u16s(&mut data, &[20, flags, 0, 0x6432, 0x5d83]);
        u32s(&mut data, &[crc, size, size]);
        u16s(&mut data, &[name.len() as u16, 0]);
        data.extend(&name);
        data.extend(payload);
        u32s(&mut central, &[0x02014b50]);
        u16s(&mut central, &[20, 20, flags, 0, 0x6432, 0x5d83]);
        u32s(&mut central, &[crc, size, size]);
        u16s(&mut central, &[name.len() as u16, 0, 0, 0, 0]);
        u32s(&mut central, &[if directory { 16 } else { 0 }, offset]);
        central.extend(name);
        count += 1;
    }
    let start = data.len() as u32;
    let len = central.len() as u32;
    data.extend(central);
    let wide = force64 || count > u64::from(u16::MAX);
    if wide {
        let eocd = data.len() as u64;
        u32s(&mut data, &[0x06064b50]);
        data.extend(44u64.to_le_bytes());
        u16s(&mut data, &[45, 45]);
        u32s(&mut data, &[0, 0]);
        for v in [count, count, u64::from(len), u64::from(start)] {
            data.extend(v.to_le_bytes());
        }
        u32s(&mut data, &[0x07064b50, 0]);
        data.extend(eocd.to_le_bytes());
        u32s(&mut data, &[1]);
    }
    let n = if wide { u16::MAX } else { count as u16 };
    u32s(&mut data, &[0x06054b50]);
    u16s(&mut data, &[0, 0, n, n]);
    let bounds = if wide { [u32::MAX; 2] } else { [len, start] };
    u32s(&mut data, &bounds);
    u16s(&mut data, &[0]);
    data
}
fn samples(mut emit: impl FnMut(&str, &[u8]) -> io::Result<()>) -> io::Result<()> {
    let chinese = &b"\xd6\xd0\xce\xc4.txt"[..];
    let korean = &b"\xc7\xd1\xb1\xdb.txt"[..];
    for (file, rows, wide) in [
        (
            "nested.zip",
            vec![
                (&b"docs/manual/start.txt"[..], 0),
                (b"docs/README", 0),
                (b"empty/", 0),
                ("说明.txt".as_bytes(), 2048),
            ],
            false,
        ),
        ("encoding-936.zip", vec![(chinese, 0)], false),
        ("encoding-949.zip", vec![(korean, 0)], false),
        (
            "encoding-mixed.zip",
            vec![
                (chinese, 0),
                (korean, 0),
                ("é".as_bytes(), 0),
                ("é".as_bytes(), 2048),
            ],
            false,
        ),
        ("zip64-sample.zip", vec![(b"folder/member", 0)], true),
        ("encrypted.zip", vec![(b"private", 1)], false),
    ] {
        emit(
            file,
            &zip(rows.into_iter().map(|(n, f)| (n.to_vec(), f)), wide),
        )?;
    }
    for (file, count) in [("bench-10k.zip", 10_000), ("bench-100k.zip", 100_000)] {
        emit(
            file,
            &zip(
                (0..count).map(|i| {
                    (
                        format!("group{:03}/file{i:06}.txt", i % 100).into_bytes(),
                        0,
                    )
                }),
                false,
            ),
        )?;
    }
    emit("corrupt.zip", b"PK\x03\x04truncated")?;
    emit("sample.7z", b"7z\xbc\xaf\x27\x1c")
}
fn main() -> io::Result<()> {
    let input = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(ROOT).join(r"fixtures\m8-zip"));
    let out = output_path(&input)?;
    fs::create_dir_all(&out)?;
    samples(|name, bytes| File::create_new(out.join(name))?.write_all(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_archive::{read_index, ArchiveError, CodePageDecoder};
    struct Decoder;
    impl CodePageDecoder for Decoder {
        fn decode_code_page(&self, _: u32, _: &[u8]) -> Option<String> {
            None
        }
        fn system_ansi_code_page(&self) -> u32 {
            65001
        }
    }
    #[test]
    fn generated_samples_have_expected_directory() {
        let mut files = 0;
        samples(|file, bytes| {
            files += 1;
            if file.ends_with("7z") {
                assert!(bytes.starts_with(b"7z"));
                return Ok(());
            }
            let result = read_index(
                &mut io::Cursor::new(bytes),
                0,
                500000,
                &Decoder,
                || false,
                |_, _| 0,
            );
            match file {
                "corrupt.zip" => assert_eq!(result.err(), Some(ArchiveError::Corrupt)),
                "encrypted.zip" => assert_eq!(result.err(), Some(ArchiveError::Encrypted)),
                _ => {
                    let index = result.unwrap();
                    match file {
                        "bench-10k.zip" => assert_eq!(index.entry_count, 10000),
                        "bench-100k.zip" => assert_eq!(index.entry_count, 100000),
                        _ => assert!(index.entry_count > 0),
                    }
                }
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(files, 10);
    }
    #[test]
    fn refuses_sibling_and_parent_components() {
        for p in [
            r"D:\project\Orielfolder\oriel-tests\fixtures\m8-zip-other",
            r"D:\project\Orielfolder\oriel-tests\fixtures\m8-zip\..\other",
            r"C:\",
        ] {
            assert!(output_path(Path::new(p)).is_err());
        }
    }
}
