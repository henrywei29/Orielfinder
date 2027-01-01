use super::{file, Error, Resume};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
use windows::{
    core::{HRESULT, HSTRING},
    Win32::{
        Foundation::{ERROR_ACCESS_DISABLED_BY_POLICY, ERROR_VIRUS_DELETED, ERROR_VIRUS_INFECTED},
        Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        },
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
        UI::Shell::{AttachmentServices, IAttachmentExecute},
    },
};

/// Run on the download worker after rename and after closing the writable handle.
pub fn check_published_attachment(path: &Path, info: &Resume) -> Result<(), Error> {
    check(path, info, save_attachment)
}

/// Verify the existing file around Attachment Services and mark an external
/// download that arrived without a zone stream.
pub fn check_external_attachment(path: &Path, url: &str, length: u64) -> Result<(), Error> {
    let file = File::open(path)?;
    let info = Resume {
        id: Some(file::identity(&file)?),
        length,
        resource: Some(super::Address::parse(url)?),
        ..Resume::default()
    };
    drop(file);
    check_published_attachment(path, &info)
}

/// Appends `OrielDownload=1` to an existing `Zone.Identifier` stream without running
/// Attachment Services again, so the folder watcher does not re-organize an external file.
pub fn stamp_oriel_download(path: &Path) -> Result<(), Error> {
    let base = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    if base.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(Error::Io(io::ErrorKind::InvalidData));
    }
    let base_id = file::identity(&base)?;
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let mut zone = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(stream)?;
    if file::identity(&zone)? != base_id {
        return Err(Error::Io(io::ErrorKind::InvalidData));
    }
    let mut existing = Vec::new();
    (&mut zone).take(64 * 1024 + 1).read_to_end(&mut existing)?;
    if existing.len() > 64 * 1024 {
        return Ok(());
    }
    let appended = append_oriel_key(&existing);
    if let Some(updated) = appended {
        zone.set_len(0)?;
        use std::io::Seek;
        zone.seek(io::SeekFrom::Start(0))?;
        zone.write_all(&updated)?;
        zone.sync_all()?;
    }
    Ok(())
}

fn append_oriel_key(existing: &[u8]) -> Option<Vec<u8>> {
    const LINE: &str = "\r\nOrielDownload=1\r\n";
    if existing.starts_with(&[0xff, 0xfe]) || existing.starts_with(&[0xfe, 0xff]) {
        let (chunks, remainder) = existing[2..].as_chunks::<2>();
        if !remainder.is_empty() {
            return None;
        }
        let le = existing[0] == 0xff;
        let units: Vec<u16> = chunks
            .iter()
            .copied()
            .map(|pair| {
                if le {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            })
            .collect();
        let text = String::from_utf16(&units).ok()?;
        let trimmed = text.trim_end_matches('\0');
        if trimmed
            .lines()
            .any(|line| line.trim().eq_ignore_ascii_case("OrielDownload=1"))
        {
            return None;
        }
        let mut out = existing[..2].to_vec();
        for unit in trimmed.encode_utf16().chain(LINE.encode_utf16()) {
            out.extend(if le {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        Some(out)
    } else {
        let text = std::str::from_utf8(existing).ok()?;
        let trimmed = text.trim_end_matches('\0');
        if trimmed
            .lines()
            .any(|line| line.trim().eq_ignore_ascii_case("OrielDownload=1"))
        {
            return None;
        }
        let mut out = trimmed.as_bytes().to_vec();
        out.extend_from_slice(LINE.as_bytes());
        Some(out)
    }
}

fn save_attachment(path: &Path) -> Option<HRESULT> {
    let _apartment = crate::native::Apartment::initialize().ok()?;
    // SAFETY: the in-process service and strings live on this STA through Save.
    // No HWND is supplied and only the non-interactive Save method is used.
    unsafe {
        let attachment: IAttachmentExecute =
            CoCreateInstance(&AttachmentServices, None, CLSCTX_INPROC_SERVER).ok()?;
        attachment
            .SetLocalPath(&HSTRING::from(path.as_os_str()))
            .ok()?;
        // Save can replace the stream. Supplying no website prevents the organizer
        // from routing it during the interval before our own mark is restored.
        attachment
            .SetSource(&HSTRING::from("about:internet"))
            .ok()?;
        attachment.Save().err().map(|error| error.code())
    }
}

fn check(
    path: &Path,
    info: &Resume,
    save: impl FnOnce(&Path) -> Option<HRESULT>,
) -> Result<(), Error> {
    drop(open_published(path, info)?);
    let status = save(path);
    let blocked = status.is_some_and(|code| {
        [
            ERROR_VIRUS_INFECTED,
            ERROR_VIRUS_DELETED,
            ERROR_ACCESS_DISABLED_BY_POLICY,
        ]
        .iter()
        .any(|reason| code == reason.to_hresult())
    });
    let restored = open_published(path, info)
        .and_then(|file| file::write_source_mark(&file, path, info, true).map(|_| ()));
    if blocked {
        return Err(Error::AttachmentBlocked);
    }
    // A changed path must not trigger the queue's stale-part restart.
    restored.map_err(|error| match error {
        Error::TemporaryChanged => Error::Io(io::ErrorKind::InvalidData),
        error => error,
    })
}

fn open_published(path: &Path, info: &Resume) -> Result<File, Error> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                Error::AttachmentBlocked
            } else {
                Error::from(error)
            }
        })?;
    let metadata = file.metadata()?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || Some(file::identity(&file)?) != info.id
        || metadata.len() != info.length
    {
        return Err(Error::Io(io::ErrorKind::InvalidData));
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::test_root::TestDir;
    use std::fs;
    use windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL, REGDB_E_CLASSNOTREG};

    #[test]
    fn attachment_result_controls_completion_and_preserves_download_mark() {
        let dir = TestDir::new("attachment-save", "result");
        let path = dir.path().join("fixture.bin");
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        let origin = ["https:", "//portal.test"].concat();
        let mut info = Resume {
            resource: Some(super::super::Address::parse(&origin).unwrap()),
            ..Resume::default()
        };
        let expected_mark =
            format!("[ZoneTransfer]\r\nZoneId=3\r\nHostUrl={origin}/\r\nOrielDownload=1\r\n");
        for (status, removed, expected) in [
            (None, false, Ok(())),
            (Some(REGDB_E_CLASSNOTREG), false, Ok(())),
            (Some(E_FAIL), false, Ok(())),
            (
                Some(ERROR_VIRUS_INFECTED.to_hresult()),
                false,
                Err(Error::AttachmentBlocked),
            ),
            (
                Some(ERROR_VIRUS_DELETED.to_hresult()),
                false,
                Err(Error::AttachmentBlocked),
            ),
            (
                Some(ERROR_ACCESS_DISABLED_BY_POLICY.to_hresult()),
                false,
                Err(Error::AttachmentBlocked),
            ),
            (Some(E_ACCESSDENIED), false, Ok(())),
            (None, true, Err(Error::AttachmentBlocked)),
        ] {
            fs::write(&path, b"safe content").unwrap();
            let file = OpenOptions::new().write(true).open(&path).unwrap();
            file::checkpoint(&file, &mut info).unwrap();
            drop(file);
            fs::write(&stream, &expected_mark).unwrap();
            let result = check(&path, &info, |published| {
                if removed {
                    fs::remove_file(published).unwrap();
                } else {
                    fs::write(
                        &stream,
                        "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=about:internet\r\n",
                    )
                    .unwrap();
                }
                status
            });
            assert_eq!(
                result, expected,
                "Save result {status:?}, removed {removed}"
            );
            if !removed {
                assert!(fs::read(&path).unwrap() == b"safe content");
                assert!(fs::read_to_string(&stream).unwrap() == expected_mark);
            }
        }
    }

    #[test]
    fn stamping_existing_zone_stream_preserves_encoding_and_stays_idempotent() {
        let dir = TestDir::new("attachment-save", "stamp");
        for (name, utf16_le) in [("utf8.bin", false), ("utf16.bin", true)] {
            let path = dir.path().join(name);
            fs::write(&path, b"payload").unwrap();
            let mut stream = path.as_os_str().to_owned();
            stream.push(":Zone.Identifier");
            let initial = [
                "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https:",
                "//portal.test/\r\n",
            ]
            .concat();
            if utf16_le {
                let mut raw = vec![0xff, 0xfe];
                raw.extend(initial.encode_utf16().flat_map(u16::to_le_bytes));
                fs::write(&stream, raw).unwrap();
            } else {
                fs::write(&stream, initial.as_bytes()).unwrap();
            }
            stamp_oriel_download(&path).unwrap();
            let once = fs::read(&stream).unwrap();
            stamp_oriel_download(&path).unwrap();
            let twice = fs::read(&stream).unwrap();
            assert_eq!(once, twice);
            let decoded = if utf16_le {
                let units: Vec<u16> = once[2..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_le_bytes)
                    .collect();
                String::from_utf16(&units).unwrap()
            } else {
                String::from_utf8(once).unwrap()
            };
            assert_eq!(
                decoded.lines().filter(|l| *l == "OrielDownload=1").count(),
                1
            );
            assert!(decoded.contains("ZoneId=3"));
        }
    }
}
