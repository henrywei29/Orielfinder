use oriel_preview::{
    office::{check_package, wire::SnapshotDigest, App, Failure, Format, Package},
    pdf::{cache_child, MAX_PDF_BYTES},
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
};
use windows::Win32::{
    Foundation::HANDLE,
    Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE},
    Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ,
    },
};

pub struct Input {
    pub source: PathBuf,
    pub pending: PathBuf,
    _pins: Vec<File>,
    source_pin: File,
}

impl Input {
    pub fn open(
        root: &Path,
        source: PathBuf,
        pending: PathBuf,
        app: App,
        verified_digest: Option<SnapshotDigest>,
    ) -> Result<Self, Failure> {
        let (input, format, size) =
            Self::pin(root, source, pending, app).map_err(|_| Failure::Access)?;
        if format.modern() {
            let mut bytes = Vec::with_capacity(size);
            (&input.source_pin)
                .take(u64::from(MAX_PDF_BYTES) + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| Failure::Access)?;
            check_snapshot(&bytes, verified_digest)?;
        }
        Ok(input)
    }

    fn pin(
        root: &Path,
        source: PathBuf,
        pending: PathBuf,
        app: App,
    ) -> io::Result<(Self, Format, usize)> {
        let dir = validated_paths(root, &source, &pending, app).ok_or_else(invalid)?;
        let format = source
            .extension()
            .and_then(|ext| ext.to_str())
            .and_then(Format::from_extension)
            .ok_or_else(invalid)?;
        let mut ancestors = dir.ancestors().collect::<Vec<_>>();
        ancestors.reverse();
        let mut pins = Vec::with_capacity(ancestors.len());
        for path in ancestors {
            pins.push(pin(path, true)?);
        }
        let copied = pin(&source, false)?;
        let size = copied.metadata()?.len();
        if size > u64::from(MAX_PDF_BYTES) {
            return Err(invalid());
        }
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: The source is pinned and the information structure is writable.
        unsafe { GetFileInformationByHandle(HANDLE(copied.as_raw_handle()), &mut info)? };
        if info.nNumberOfLinks != 1 {
            return Err(invalid());
        }
        for path in [&pending, &pending.with_file_name("preview.pdf")] {
            match fs::symlink_metadata(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
                Ok(_) => return Err(invalid()),
            }
        }
        Ok((
            Self {
                source,
                pending,
                _pins: pins,
                source_pin: copied,
            },
            format,
            size as usize,
        ))
    }

    pub fn publish(&self) -> io::Result<()> {
        let meta = fs::symlink_metadata(&self.pending)?;
        if !meta.is_file()
            || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
            || meta.len() <= 5
        {
            return Err(invalid());
        }
        // MoveFileW never replaces an existing destination.
        let wide = |path: &Path| {
            use std::os::windows::ffi::OsStrExt;
            path.as_os_str()
                .encode_wide()
                .chain([0])
                .collect::<Vec<_>>()
        };
        let pending = wide(&self.pending);
        let ready = wide(&self.pending.with_file_name("preview.pdf"));
        // SAFETY: Both buffers are NUL-terminated and live throughout the move.
        unsafe {
            windows::Win32::Storage::FileSystem::MoveFileW(
                windows::core::PCWSTR(pending.as_ptr()),
                windows::core::PCWSTR(ready.as_ptr()),
            )?;
        }
        Ok(())
    }
}

fn check_snapshot(bytes: &[u8], verified_digest: Option<SnapshotDigest>) -> Result<(), Failure> {
    if bytes.len() > MAX_PDF_BYTES as usize {
        return Err(Failure::Unsafe);
    }
    // The connected Shell checked the final bytes. Only skip the ZIP walk if
    // the read-pinned private copy still matches them.
    if verified_digest.is_some_and(|expected| digest(bytes) == Some(expected)) {
        return Ok(());
    }
    match check_package(bytes) {
        Package::Clean => Ok(()),
        Package::Protected => Err(Failure::Convert),
        Package::Rewritten(_) | Package::Unsafe => Err(Failure::Unsafe),
    }
}

fn digest(bytes: &[u8]) -> Option<SnapshotDigest> {
    let mut digest = [0; 32];
    // SAFETY: The Windows SHA-256 pseudo-handle is borrowed and both slices
    // stay live through this one-shot call. The input length is bounded above.
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut digest) };
    (status.0 >= 0).then_some(digest)
}

fn validated_paths<'a>(root: &Path, source: &'a Path, output: &Path, app: App) -> Option<&'a Path> {
    let dir = source.parent()?;
    let format = Format::from_extension(source.extension()?.to_str()?)?;
    // Check reconstructed, literal spellings as well as Path component equality.
    let expected = root.join(dir.file_name()?);
    let ordinary = |path: &Path| {
        matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
            && path.is_absolute()
            && path.components().all(|part| match part {
                Component::Normal(name) => name
                    .to_str()
                    .is_some_and(|name| !name.contains(':') && !name.ends_with(['.', ' '])),
                Component::ParentDir | Component::CurDir => false,
                _ => true,
            })
    };
    (ordinary(root)
        && cache_child(root, dir)
        && format.app() == app
        && source.as_os_str() == expected.join(format.leaf()).as_os_str()
        && output.as_os_str() == expected.join("preview.pending.pdf").as_os_str())
    .then_some(dir)
}

fn pin(path: &Path, directory: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    if directory {
        options.access_mode(FILE_READ_ATTRIBUTES.0);
    } else {
        options.read(true);
    }
    let file = options
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(path)?;
    let info = file.metadata()?;
    if info.is_dir() != directory || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(invalid());
    }
    Ok(file)
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "invalid private Office snapshot",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_protected_ooxml_at_the_host_boundary_with_conversion_failure() {
        let exe = std::env::current_exe().unwrap();
        let target = exe.ancestors().nth(3).unwrap();
        let scratch = target.join(format!("officehost-cfb-{}", std::process::id()));
        let root = scratch.join("preview-cache-v2");
        let dir = root.join("0".repeat(32));
        fs::create_dir(&scratch).unwrap();
        fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.docx");
        fs::write(&source, [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]).unwrap();
        for hint in [None, digest(b"different checked bytes")] {
            let result = Input::open(
                &root,
                source.clone(),
                dir.join("preview.pending.pdf"),
                App::Word,
                hint,
            );
            assert!(matches!(result, Err(Failure::Convert)));
        }
        fs::remove_file(source).unwrap();
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(root).unwrap();
        fs::remove_dir(scratch).unwrap();
    }

    #[test]
    fn refuses_sources_outside_the_single_guid_directory_and_exact_leaves() {
        let root = Path::new(r"D:\cache\preview-cache-v2");
        let dir = root.join("0".repeat(32));
        let output = dir.join("preview.pending.pdf");
        assert!(validated_paths(root, &dir.join("source.docx"), &output, App::Word).is_some());
        for source in [
            dir.join("original.docx"),
            dir.join("source.DOCX"),
            dir.join("nested/source.docx"),
            dir.join("source.xlsx"),
            root.join("source.docx"),
            dir.join(r".\source.docx"),
        ] {
            assert!(validated_paths(root, &source, &output, App::Word).is_none());
        }
        assert!(validated_paths(
            root,
            &dir.join("source.docx"),
            &output.with_file_name("preview.pdf"),
            App::Word
        )
        .is_none());
    }
}
