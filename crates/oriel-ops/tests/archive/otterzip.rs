//! Ship checks run against the actual app-local DLL in a private copy of this test host.
#![cfg(target_arch = "x86_64")]
use oriel_fs::archive::native;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[test]
fn vendored_dll_and_7z() {
    let exe = std::env::current_exe().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let Some(dll) = [
        exe.with_file_name("otterzip_ffi.dll"),
        root.join("vendor/otterzip/x64/otterzip_ffi.dll"),
    ]
    .into_iter()
    .find(|p| p.is_file()) else {
        return;
    };
    let pe = fs::read(&dll).unwrap();
    let nt = u32::from_le_bytes(pe[60..64].try_into().unwrap()) as usize;
    assert_eq!(&pe[nt..nt + 6], b"PE\0\0\x64\x86");
    let u16at = |i: usize| u16::from_le_bytes(pe[i..i + 2].try_into().unwrap()) as usize;
    let u32at = |i: usize| u32::from_le_bytes(pe[i..i + 4].try_into().unwrap()) as usize;
    let optional = nt + 24;
    assert_eq!(u16at(optional), 0x20b);
    let sections = optional + u16at(nt + 20);
    let file_offset = |rva: usize| {
        (0..u16at(nt + 6))
            .find_map(|i| {
                let h = sections + 40 * i;
                let offset = rva.checked_sub(u32at(h + 12))?;
                (offset < u32at(h + 16)).then(|| u32at(h + 20) + offset)
            })
            .expect("RVA is backed by a PE section")
    };
    for (dir, stride, name_field) in [(1, 20, 12), (13, 32, 4)] {
        let rva = u32at(optional + 112 + dir * 8);
        if rva == 0 {
            continue;
        }
        let mut descriptor = file_offset(rva);
        while u32at(descriptor + name_field) != 0 {
            let offset = file_offset(u32at(descriptor + name_field));
            let name = std::ffi::CStr::from_bytes_until_nul(&pe[offset..])
                .unwrap()
                .to_str()
                .unwrap()
                .to_ascii_lowercase();
            assert!(
                !matches!(
                    name.as_str(),
                    "vcruntime140.dll" | "vcruntime140_1.dll" | "msvcp140.dll"
                ),
                "{name}"
            );
            descriptor += stride;
        }
    }
    let exports = file_offset(u32at(optional + 112));
    let table = file_offset(u32at(exports + 32));
    let names = (0..u32at(exports + 24))
        .map(|i| {
            std::ffi::CStr::from_bytes_until_nul(&pe[file_offset(u32at(table + 4 * i))..])
                .unwrap()
                .to_bytes()
        })
        .collect::<Vec<_>>();
    for export in [
        "otterzip_abi_version",
        "otterzip_archive_open",
        "otterzip_archive_close",
        "otterzip_archive_entry_count",
        "otterzip_archive_extract_all",
        "otterzip_last_error_message",
    ] {
        assert!(names.contains(&export.as_bytes()), "{export}");
    }
    let dir_guard = oriel_core::test_root::TestDir::new("m84-native", "otterzip");
    let dir = dir_guard.path().to_owned();
    let host = dir.join("test.exe");
    fs::copy(exe, &host).unwrap();
    fs::copy(dll, dir.join("otterzip_ffi.dll")).unwrap();
    let result = Command::new(&host)
        .args([
            "--exact",
            "otterzip::native_child",
            "--ignored",
            "--nocapture",
        ])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{} {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
#[test]
#[ignore = "invoked in a private directory by vendored_dll_and_7z"]
fn native_child() {
    let dest = std::env::current_dir().unwrap().join("out");
    fs::create_dir(&dest).unwrap();
    let source =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../oriel-fs/tests/fixtures/archive-cjk.7z");
    assert_eq!(native::extract(&source, &dest, &|_, _| true), Err(-30));
    assert!(native::extract(&source.with_file_name("missing.7z"), &dest, &|_, _| false).is_err());
    let temp = super::archive_temp();
    let shell = super::Fake::new(&temp);
    let input = temp.file("fixture.TAR.GZ", &fs::read(&source).unwrap());
    let parent = temp.0.join("chosen");
    fs::create_dir(&parent).unwrap();
    fs::write(parent.join("fixture"), b"collision").unwrap();
    let spec = super::JobSpec::Extract {
        source: input,
        parent: Some(parent.clone()),
        code_page: 0,
    };
    assert!(!spec.pausable());
    let extracted = super::run(spec, &Default::default(), &shell, &[]);
    assert!(extracted.success, "{:?}", extracted.errors);
    let folder = parent.join("fixture (1)");
    assert_eq!(
        fs::read(folder.join("nested/한글.txt")).unwrap(),
        b"Korean entry"
    );
    fs::write(folder.join("nested/user"), b"later").unwrap();
    let undo = super::run(
        super::JobSpec::Undo(Box::new(extracted.record.unwrap())),
        &Default::default(),
        &shell,
        &[],
    );
    assert!(undo.errors.is_empty(), "{:?}", undo.errors);
    assert_eq!(fs::read(folder.join("nested/user")).unwrap(), b"later");
    assert!(!folder.join("中文.txt").exists());
    let cancel_root = temp.0.join("cancel");
    fs::create_dir(&cancel_root).unwrap();
    let control = super::Control::default();
    let spec = super::JobSpec::Extract {
        source: source.clone(),
        parent: Some(cancel_root.clone()),
        code_page: 0,
    };
    let p = super::plan(spec, &Default::default(), &shell, &control).unwrap();
    let stopped = super::execute(
        p,
        &[],
        &Default::default(),
        &Default::default(),
        &shell,
        &control,
        &mut |_| control.cancel(),
    );
    assert!(stopped.cancelled);
    assert_eq!(fs::read_dir(cancel_root).unwrap().count(), 0);
    let seen = std::sync::atomic::AtomicUsize::new(0);
    let count = native::extract(&source, &dest, &|_, _| {
        seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        false
    })
    .unwrap();
    assert!(count >= 2);
    assert!(seen.into_inner() > 2);
    assert_eq!(fs::read(dest.join("中文.txt")).unwrap(), b"Chinese entry");
    assert_eq!(
        fs::read(dest.join("nested/한글.txt")).unwrap(),
        b"Korean entry"
    );
}
#[test]
fn localized_errors() {
    // No app language has been selected in this test process: English fallback.
    for (code, msg) in [
        (-30, "Operation cancelled"),
        (-22, "This archive needs a password"),
        (-21, "The archive is damaged"),
        (-20, "This archive format is not supported"),
        (-23, "A part of this split archive is missing"),
        (-24, "That item is not in the archive"),
        (-41, "The archive contains an unsafe file path"),
        (-42, "Not enough space to extract this archive"),
        (-13, "The disk is full"),
        (-12, "No permission to write to that folder"),
        (-11, "The archive file was not found"),
        (-1, "Could not extract the archive"),
    ] {
        assert_eq!(native::message(code), msg);
    }
}

#[test]
fn split_rar_extracts_or_leaves_no_output() {
    let root = Path::new(oriel_core::test_root::ROOT).join("fixtures/m8-rar");
    let parts = ["vol.part1.rar", "vol.part2.rar", "vol.part3.rar"];
    if !Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/otterzip/x64/otterzip_ffi.dll")
        .is_file()
        || parts.iter().any(|p| !root.join(p).is_file())
    {
        return;
    }
    let temp = super::archive_temp();
    let shell = super::Fake::new(&temp);
    for missing in [Some(parts[0]), Some(parts[1]), Some(parts[2]), None] {
        let dir = temp.0.join(missing.unwrap_or("complete"));
        let parent = dir.join("out");
        fs::create_dir_all(&parent).unwrap();
        for part in parts.into_iter().filter(|&name| Some(name) != missing) {
            fs::copy(root.join(part), dir.join(part)).unwrap();
        }
        let part = if missing == Some(parts[1]) {
            parts[0]
        } else {
            parts[1]
        };
        let result = super::run(
            super::JobSpec::Extract {
                source: dir.join(part),
                parent: Some(parent.clone()),
                code_page: 0,
            },
            &Default::default(),
            &shell,
            &[],
        );
        if missing.is_some() {
            assert!(!result.success);
            assert!(
                result
                    .errors
                    .iter()
                    .any(|e| e.message.contains(native::message(-23))),
                "{:?}",
                result.errors
            );
            assert_eq!(fs::read_dir(parent).unwrap().count(), 0);
        } else {
            assert!(result.success, "{:?}", result.errors);
            let output = parent.join("vol.part2");
            assert_eq!(fs::read_dir(&output).unwrap().count(), 3);
            assert_eq!(
                fs::metadata(output.join("gürültü.bin")).unwrap().len(),
                150000
            );
        }
    }
}
