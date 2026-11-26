use oriel_preview::{
    office::{check_package, App, Failure, Format, Package},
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
}

impl Input {
    pub fn open(root: &Path, source: PathBuf, pending: PathBuf, app: App) -> Result<Self, Failure> {
        let (input, file, format) =
            Self::pin(root, source, pending, app).map_err(|_| Failure::Access)?;
        // The Shell rewrites hyperlinks first. Check the exact read-pinned
        // bytes again at the last trust boundary before Office sees them.
        if format.modern() {
            let mut bytes = Vec::new();
            file.take(u64::from(MAX_PDF_BYTES) + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| Failure::Access)?;
            if bytes.len() > MAX_PDF_BYTES as usize {
                return Err(Failure::Unsafe);
            }
            match check_package(&bytes) {
                Package::Clean => {}
                Package::Protected => return Err(Failure::Convert),
                Package::Rewritten(_) | Package::Unsafe => return Err(Failure::Unsafe),
            }
        }
        Ok(input)
    }

    fn pin(
        root: &Path,
        source: PathBuf,
        pending: PathBuf,
        app: App,
    ) -> io::Result<(Self, File, Format)> {
        let dir = validated_paths(root, &source, &pending, app).ok_or_else(invalid)?;
        let format = source
            .extension()
            .and_then(|ext| ext.to_str())
            .and_then(Format::from_extension)
            .ok_or_else(invalid)?;
        let mut ancestors = dir.ancestors().collect::<Vec<_>>();
        ancestors.reverse();
        let mut pins = Vec::with_capacity(ancestors.len() + 1);
        for path in ancestors {
            pins.push(pin(path, true)?);
        }
        let copied = pin(&source, false)?;
        if copied.metadata()?.len() > u64::from(MAX_PDF_BYTES) {
            return Err(invalid());
        }
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: The source is pinned and the information structure is writable.
        unsafe { GetFileInformationByHandle(HANDLE(copied.as_raw_handle()), &mut info)? };
        if info.nNumberOfLinks != 1 {
            return Err(invalid());
        }
        let read = copied.try_clone()?;
        pins.push(copied);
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
            },
            read,
            format,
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
        let result = Input::open(
            &root,
            source.clone(),
            dir.join("preview.pending.pdf"),
            App::Word,
        );
        assert!(matches!(result, Err(Failure::Convert)));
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
