use super::payload::{HashState, Payload, Update, WorkerMessage};
use super::*;
use oriel_core::catalogue::Key as TextKey;
use oriel_preview::{Facts, PreviewType, SNIFF_BYTES};
use oriel_shell::{IconSize, IconSource, MediaProperties, PreviewAssets, PreviewShell};
use std::{
    io::{self, Read, Seek, SeekFrom},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
};
use windows::Win32::{
    Storage::FileSystem::{
        GetDriveTypeW, GetVolumePathNameW, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
    },
    System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
};

// OFFLINE, RECALL_ON_OPEN, RECALL_ON_DATA_ACCESS.
const CLOUD: u32 = oriel_preview::RECALL_ATTRIBUTES;
const REPARSE: u32 = 0x400;

#[derive(Clone)]
pub(crate) struct Target {
    pub path: PathBuf,
    pub folder: bool,
    pub entry_meta: Option<(u64, u64)>,
    pub show_hidden: bool,
}

#[derive(Clone)]
pub(crate) struct Request {
    pub pane: PaneId,
    pub generation: u64,
    pub target: Target,
    pub show_hex: bool,
    pub show_hash: bool,
    pub quick_look: bool,
    pub icon_size: IconSize,
    /// Type-area box in device pixels for the first (fit-size) image decode.
    pub image_box: [u32; 2],
    pub pdf_dpi: f32,
    pub strings: &'static crate::strings::Strings,
    pub cancel: Arc<AtomicBool>,
    pub started: Instant,
    #[cfg(not(feature = "release"))]
    pub selected_at: Instant,
}

pub(crate) struct PreviewResult {
    pub request: Request,
    /// Resolved path (`.lnk` target); Quick Look rotation save / folder size use it.
    pub path: PathBuf,
    pub name: String,
    detected: PreviewType,
    pub facts: Facts,
    pub folder_count: Option<usize>,
    pub folder_size: Option<oriel_preview::quicklook::FolderSize>,
    pub payload: Payload,
    pub hash: HashState,
    pub icon: Option<oriel_shell::IconBitmap>,
    #[cfg(not(feature = "release"))]
    pub icon_time: Duration,
    pub values: [String; 10],
}

impl PreviewResult {
    pub(super) fn locked_entry(&self) -> bool {
        self.path == self.request.target.path
            && oriel_core::location::archive_location(&self.path).is_some()
            && matches!(&self.payload, Payload::Archive(v) if v.error==Some(oriel_core::catalogue::Key::Ui_preview_preview_archive_encrypted_1))
    }
    pub(super) fn relocalize(&mut self, strings: &'static crate::strings::Strings) {
        if std::ptr::eq(self.request.strings, strings) {
            return;
        }
        let extension: Vec<u16> = Path::new(&self.name)
            .extension()
            .unwrap_or_default()
            .encode_wide()
            .collect();
        if self.values[0]
            == self
                .request
                .strings
                .file_type(&extension, self.request.target.folder)
        {
            self.values[0] = strings.file_type(&extension, self.request.target.folder);
        }
        self.payload.relocalize(strings, self.request.quick_look);
        self.request.strings = strings;
    }
    pub fn kind(&self) -> PreviewType {
        self.facts.effective(self.detected)
    }
}

/// Zooming past fit: decode the same image at up to 16 MP for the current result.
pub(crate) struct HiResRequest {
    pub pane: PaneId,
    pub generation: u64,
    pub path: PathBuf,
    pub cancel: Arc<AtomicBool>,
}

enum Job {
    Preview(Request),
    HiRes(HiResRequest),
}

#[derive(Default)]
pub(crate) struct Worker(Option<Running>);

struct Running {
    input: mpsc::Sender<Job>,
    output: mpsc::Receiver<WorkerMessage>,
    stop: Arc<AtomicBool>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Closing the channel wakes an idle worker. An OS call in progress is abandoned.
    }
}

impl Worker {
    pub fn send(
        &mut self,
        window: &Arc<std::sync::atomic::AtomicIsize>,
        assets: Option<PreviewAssets>,
        request: Request,
    ) -> bool {
        self.submit(window, assets, Job::Preview(request))
    }

    pub fn send_hires(
        &mut self,
        window: &Arc<std::sync::atomic::AtomicIsize>,
        assets: Option<PreviewAssets>,
        request: HiResRequest,
    ) -> bool {
        self.submit(window, assets, Job::HiRes(request))
    }

    fn submit(
        &mut self,
        window: &Arc<std::sync::atomic::AtomicIsize>,
        assets: Option<PreviewAssets>,
        job: Job,
    ) -> bool {
        if self.0.is_none() {
            let (input, queue) = mpsc::channel::<Job>();
            let (result, output) = mpsc::channel();
            let (stop, live_window) = (Arc::new(AtomicBool::new(false)), window.clone());
            let stopping = stop.clone();
            let spawn = std::thread::Builder::new()
                .name("preview".into())
                .spawn(move || {
                    let mut shell = assets.and_then(|assets| assets.open().ok());
                    while let Ok(job) = queue.recv() {
                        if stopping.load(Ordering::Acquire) {
                            break;
                        }
                        let request = match job {
                            Job::Preview(request) => request,
                            Job::HiRes(hires) => {
                                if stopping.load(Ordering::Acquire)
                                    || hires.cancel.load(Ordering::Acquire)
                                {
                                    continue;
                                }
                                let bitmap = payload::load_hires(shell.as_mut(), &hires.path);
                                if stopping.load(Ordering::Acquire)
                                    || hires.cancel.load(Ordering::Acquire)
                                    || result
                                        .send(WorkerMessage {
                                            pane: hires.pane,
                                            generation: hires.generation,
                                            cancel: hires.cancel.clone(),
                                            update: Update::HiRes(bitmap),
                                        })
                                        .is_err()
                                {
                                    continue;
                                }
                                let raw = live_window.load(Ordering::Acquire);
                                if raw != 0 && !stopping.load(Ordering::Acquire) {
                                    let _ = platform::post(HWND(raw as *mut _), WM_PREVIEW_READY);
                                }
                                continue;
                            }
                        };
                        let cancelled = || {
                            stopping.load(Ordering::Acquire)
                                || request.cancel.load(Ordering::Acquire)
                        };
                        let send = |update| {
                            if cancelled() {
                                return false;
                            }
                            let wake = match &update {
                                Update::Loaded(result)
                                    if matches!(result.payload, Payload::Pdf(_)) =>
                                {
                                    super::pdf::WM_PDF_READY
                                }
                                Update::PdfDrawing => super::pdf::WM_PDF_READY,
                                _ => WM_PREVIEW_READY,
                            };
                            if result
                                .send(WorkerMessage {
                                    pane: request.pane,
                                    generation: request.generation,
                                    cancel: request.cancel.clone(),
                                    update,
                                })
                                .is_err()
                            {
                                return false;
                            }
                            let raw = live_window.load(Ordering::Acquire);
                            if raw != 0 && !stopping.load(Ordering::Acquire) {
                                // A closing HWND no longer needs worker results.
                                let _ = platform::post(HWND(raw as *mut _), wake);
                            }
                            true
                        };
                        let Some((mut loaded, pending_media)) =
                            load(&request, &cancelled, shell.as_mut(), &live_window, &send)
                        else {
                            continue;
                        };
                        let highlight = if let Payload::Text(text) = &mut loaded.payload {
                            if request.quick_look || text.chars <= 5_000 {
                                text.spans = payload::highlights(&text.document, text.language);
                                None
                            } else {
                                Some((text.document.clone(), text.language))
                            }
                        } else {
                            None
                        };
                        let hash_path = (loaded.hash == HashState::Running)
                            .then(|| request.target.path.clone());
                        let media = match &loaded.payload {
                            Payload::Media(media) => {
                                pending_media.map(|props| (media.path.clone(), media.kind, props))
                            }
                            _ => None,
                        };
                        // Quick Look folder card: the recursive size follows the card
                        // (capped, cancellable) so the card itself paints at once.
                        let folder_size = (request.quick_look
                            && request.target.folder
                            && oriel_core::location::archive_location(&request.target.path)
                                .is_none()
                            && loaded.facts.may_sniff()
                            && !loaded.facts.cloud
                            && !loaded.facts.symlink)
                            .then(|| loaded.path.clone());
                        if !send(Update::Loaded(Box::new(loaded))) {
                            continue;
                        }
                        if let Some(path) = folder_size {
                            if let Some(size) =
                                quick_look_folder(&path, request.target.show_hidden, &cancelled)
                            {
                                send(Update::FolderSize(size));
                            }
                        }
                        if let Some((path, kind, props)) = media.filter(|_| !cancelled()) {
                            if let Some(shell) = &shell {
                                send(Update::MediaDetails(Box::new(
                                    payload::finish_media_details(shell, &path, kind, props),
                                )));
                            }
                        }
                        if let Some((document, language)) = highlight {
                            if !cancelled() && language.is_some() {
                                send(Update::Highlight(payload::highlights(&document, language)));
                            }
                        }
                        if let Some(path) = hash_path.filter(|_| !cancelled()) {
                            send(Update::Hash(super::hash::compute(&path, &cancelled)));
                        }
                        send(Update::Finished);
                    }
                });
            if spawn.is_err() {
                return false;
            }
            self.0 = Some(Running {
                input,
                output,
                stop,
            });
        }
        self.0
            .as_ref()
            .is_some_and(|worker| worker.input.send(job).is_ok())
    }

    pub(super) fn receive(&self) -> Option<WorkerMessage> {
        self.0.as_ref()?.output.try_recv().ok()
    }

    pub fn abandon(&mut self) {
        self.0 = None;
    }
}

fn load(
    request: &Request,
    cancelled: &impl Fn() -> bool,
    shell: Option<&mut PreviewShell>,
    window: &Arc<std::sync::atomic::AtomicIsize>,
    send: &impl Fn(Update) -> bool,
) -> Option<(PreviewResult, Option<MediaProperties>)> {
    if cancelled() {
        return None;
    }
    let target = &request.target;
    if let Some(loc) = oriel_core::location::VirtualLocation::from_path(&target.path)
        .filter(|l| l.remote_path().is_some())
    {
        let (size, modified) = target.entry_meta.unwrap_or_default();
        let name = loc.inner().rsplit('/').next().unwrap_or("").to_owned();
        let ext: Vec<u16> = Path::new(&name)
            .extension()
            .unwrap_or_default()
            .encode_wide()
            .collect();
        let mut values: [String; 10] = Default::default();
        values[0] = request.strings.file_type(&ext, target.folder);
        values[1] = if target.folder {
            String::new()
        } else {
            oriel_preview::format_size(size)
        };
        values[3] = date(modified);
        return Some((
            PreviewResult {
                request: request.clone(),
                path: target.path.clone(),
                name,
                detected: PreviewType::Generic,
                facts: Facts {
                    network: true,
                    ..Facts::default()
                },
                folder_count: None,
                folder_size: None,
                payload: Payload::Blank,
                hash: HashState::Off,
                icon: None,
                #[cfg(not(feature = "release"))]
                icon_time: Duration::ZERO,
                values,
            },
            None,
        ));
    }
    if let Some(loc) = oriel_core::location::archive_location(&target.path) {
        use oriel_fs::archive::staging::{preview_allowed, stage_preview_entry, Error};
        let (size, modified) = target.entry_meta.unwrap_or_default();
        let kind = oriel_preview::detect(&target.path, target.folder, || false);
        let staged = if preview_allowed(kind, size)
            && (kind != PreviewType::HexBinary || request.show_hex)
        {
            stage_preview_entry(&target.path, kind, size, cancelled)
        } else {
            Ok(None)
        };
        let name = loc.inner().rsplit('/').next().unwrap_or("").to_owned();
        let mut result = match staged {
            Ok(Some(path)) => {
                let mut local = request.clone();
                local.target.path = path;
                local.show_hash = false;
                let (mut r, _) = load_local(&local, cancelled, shell, window, send)?;
                r.request = request.clone();
                r.name = name;
                r
            }
            Err(Error::Cancelled) => return None,
            fallback => {
                let (detected, payload) = if let Err(e) = fallback {
                    let msg = match e {
                        Error::ArchiveEncrypted | Error::WrongPassword => {
                            TextKey::Ui_preview_preview_archive_encrypted_1
                        }
                        Error::Folder(oriel_fs::ErrorKind::ArchiveDiskFull) => {
                            TextKey::Op_ArchiveDiskFull
                        }
                        Error::Folder(oriel_fs::ErrorKind::ArchiveMissingVolume) => {
                            TextKey::Op_ArchiveMissingVolume
                        }
                        Error::Folder(oriel_fs::ErrorKind::ArchiveUnsupported) => {
                            TextKey::Op_ArchiveUnsupported
                        }
                        _ => TextKey::Preview_ArchiveError,
                    };
                    (
                        PreviewType::Archive,
                        payload::archive_error(request.strings, size, msg),
                    )
                } else {
                    (PreviewType::Generic, Payload::Blank)
                };
                PreviewResult {
                    request: request.clone(),
                    path: target.path.clone(),
                    name,
                    detected,
                    facts: Facts::default(),
                    folder_count: None,
                    folder_size: None,
                    payload,
                    hash: HashState::Off,
                    icon: None,
                    #[cfg(not(feature = "release"))]
                    icon_time: Duration::ZERO,
                    values: Default::default(),
                }
            }
        };
        if result.values[0].is_empty() {
            let extension: Vec<u16> = target
                .path
                .extension()
                .into_iter()
                .flat_map(OsStrExt::encode_wide)
                .collect();
            result.values[0] = request.strings.file_type(&extension, target.folder);
        }
        result.values[1] = oriel_preview::format_size(size);
        result.values[2].clear();
        result.values[3] = date(modified);
        return Some((result, None));
    }
    load_local(request, cancelled, shell, window, send)
}

fn load_local(
    request: &Request,
    cancelled: &impl Fn() -> bool,
    mut shell: Option<&mut PreviewShell>,
    window: &Arc<std::sync::atomic::AtomicIsize>,
    send: &impl Fn(Update) -> bool,
) -> Option<(PreviewResult, Option<MediaProperties>)> {
    let target = &request.target;
    let source = &target.path;
    let mut path = source.clone();
    let mut metadata = std::fs::symlink_metadata(source).ok();
    let original_facts = path_facts(source, metadata.as_ref(), request.show_hex);
    let original_size = metadata.as_ref().map(MetadataExt::file_size);
    let original_attributes = metadata.as_ref().map_or(0, MetadataExt::file_attributes);
    let mut facts = original_facts;
    if !target.folder
        && facts.may_sniff()
        && !cancelled()
        && source
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
    {
        if let Ok(link) = oriel_shell::fileops::shortcut_target(source) {
            if link.is_absolute() && !cancelled() {
                let link_meta = std::fs::symlink_metadata(&link).ok();
                if link_meta.as_ref().is_some_and(|meta| !meta.is_dir()) {
                    facts = path_facts(&link, link_meta.as_ref(), request.show_hex);
                    path = link;
                    metadata = link_meta;
                }
            }
        }
    }
    let mut detected = oriel_preview::detect(&path, target.folder, || {
        facts.may_sniff() && !cancelled() && sniff(&path)
    });
    // Spec 08 §4 intro: images over 100 MB show the Generic info card.
    if facts.effective(detected) == PreviewType::Image
        && metadata
            .as_ref()
            .is_some_and(|meta| meta.file_size() > super::hash::LIMIT)
    {
        detected = PreviewType::Generic;
    }
    let mut values: [String; 10] = Default::default();
    if let Some(meta) = &metadata {
        if !target.folder {
            values[1] = oriel_preview::format_size(meta.file_size());
        }
        values[2] = date(meta.creation_time());
        values[3] = date(meta.last_write_time());
    }
    let extension = source.extension().map(|ext| ext.to_string_lossy());
    values[0] = shell
        .as_ref()
        .and_then(|shell| {
            if target.folder || extension.is_some() {
                shell
                    .type_name(extension.as_deref().filter(|_| !target.folder))
                    .ok()
                    .filter(|name| !name.is_empty())
            } else {
                None
            }
        })
        .unwrap_or_else(|| {
            let wide: Vec<_> = source
                .extension()
                .into_iter()
                .flat_map(OsStrExt::encode_wide)
                .collect();
            request.strings.file_type(&wide, target.folder)
        });
    let name = source
        .file_name()
        .unwrap_or(source.as_os_str())
        .to_string_lossy()
        .into_owned();
    let folder_count = (target.folder && !facts.cloud && !facts.symlink && !cancelled())
        .then(|| count_items(&path, target.show_hidden, cancelled));
    if cancelled() {
        return None;
    }
    let size = metadata.as_ref().map(MetadataExt::file_size);
    let mut pending_media = None;
    let effective = facts.effective(detected);
    let payload = if effective == PreviewType::Pdf {
        Payload::Pdf(Some(Box::new(super::pdf::load(
            request,
            &path,
            window,
            cancelled,
            || {
                send(Update::PdfDrawing);
            },
        ))))
    } else if effective == PreviewType::Office {
        super::office::load(request, &path, window, cancelled, send)
            .map_or(Payload::Blank, |loaded| {
                Payload::Pdf(Some(Box::new(loaded)))
            })
    } else if effective == PreviewType::Media {
        let (media, pending) = super::load_media(
            &path,
            facts,
            shell.as_deref_mut(),
            request.image_box,
            cancelled,
            &mut values,
        );
        pending_media = pending;
        Payload::Media(media)
    } else {
        payload::load(
            &path,
            facts,
            detected,
            size,
            request.strings,
            cancelled,
            shell.as_deref_mut(),
            request.image_box,
            request.quick_look,
        )
    };
    // Spec 08 §4.1: the resolution row shows `宽 x 高` of the (oriented) original; a
    // cached thumbnail does not know the original size.
    if let Payload::Image(image) = &payload {
        if image.source == payload::ImageSource::Decoded {
            values[4] = format!("{} x {}", image.original[0], image.original[1]);
        }
    }
    // Media selection stays metadata/poster-only even when file hashing is enabled.
    let hash = if !request.show_hash || detected == PreviewType::Media {
        HashState::Off
    } else if target.folder
        || original_facts.cloud
        || original_facts.network
        || original_facts.unc
        || original_facts.symlink
    {
        HashState::Hidden
    } else if original_size.is_some_and(|size| size > super::hash::LIMIT) {
        HashState::TooLarge
    } else {
        HashState::Running
    };
    #[cfg(not(feature = "release"))]
    let icon_started = Instant::now();
    let icon = if cancelled() {
        None
    } else {
        shell.as_mut().and_then(|shell| {
            let source = if original_facts.may_sniff() {
                IconSource::Path {
                    path: source.clone(),
                    attributes: original_attributes,
                }
            } else if target.folder {
                IconSource::Folder
            } else {
                IconSource::extension(extension.as_deref().unwrap_or_default())
            };
            shell.icon(source, request.icon_size).ok()
        })
    };
    Some((
        PreviewResult {
            request: request.clone(),
            path,
            name,
            detected,
            facts,
            folder_count,
            folder_size: None,
            payload,
            hash,
            icon,
            #[cfg(not(feature = "release"))]
            icon_time: icon_started.elapsed(),
            values,
        },
        pending_media,
    ))
}

fn quick_look_folder(
    path: &Path,
    show_hidden: bool,
    cancelled: &impl Fn() -> bool,
) -> Option<oriel_preview::quicklook::FolderSize> {
    use oriel_preview::quicklook::{folder_scan_capped, FolderSize};
    const HIDDEN: u32 = 2;
    let start = Instant::now();
    let mut stack = vec![std::fs::read_dir(path).ok()?];
    let mut entries = 0;
    let mut bytes = 0u64;
    let mut incomplete = false;
    while let Some(dir) = stack.last_mut() {
        if cancelled() {
            return None;
        }
        let Some(entry) = dir.next() else {
            stack.pop();
            continue;
        };
        if folder_scan_capped(entries, start.elapsed()) {
            return Some(FolderSize::AtLeast(bytes));
        }
        entries += 1;
        let Ok(entry) = entry else {
            incomplete = true;
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            incomplete = true;
            continue;
        };
        let attributes = meta.file_attributes();
        if !show_hidden && attributes & HIDDEN != 0 {
            continue;
        }
        if attributes & (CLOUD | REPARSE) != 0 {
            incomplete = true;
        } else if meta.is_dir() {
            match std::fs::read_dir(entry.path()) {
                Ok(children) => stack.push(children),
                Err(_) => incomplete = true,
            }
        } else {
            bytes = bytes.saturating_add(meta.file_size());
        }
    }
    Some(FolderSize::from_scan(bytes, incomplete))
}

fn path_facts(path: &Path, meta: Option<&std::fs::Metadata>, hex: bool) -> Facts {
    let mut facts = Facts {
        hex,
        ..Facts::default()
    };
    use std::path::{Component, Prefix};
    facts.unc = matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..)));
    facts.cloud = meta.is_some_and(|m| m.file_attributes() & CLOUD != 0);
    facts.symlink = meta.is_none_or(|m| m.file_attributes() & REPARSE != 0);
    if facts.may_sniff() {
        // Includes mounted volumes, not just the path's drive letter.
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut volume = vec![0u16; 32_768];
        // SAFETY: NUL-terminated path and writable volume buffer.
        let drive = unsafe {
            GetVolumePathNameW(PCWSTR(wide.as_ptr()), &mut volume)
                .map_or(0, |_| GetDriveTypeW(PCWSTR(volume.as_ptr())))
        };
        facts.network = matches!(drive, 0 | 1 | 4);
        facts.optical = drive == 5;
        // A link or junction higher in the path may point off-volume.
        for ancestor in path.ancestors().skip(1).take_while(|p| p.has_root()) {
            if !facts.may_sniff() {
                break;
            }
            match std::fs::symlink_metadata(ancestor) {
                Ok(m) => {
                    let attrs = m.file_attributes();
                    facts.cloud = attrs & CLOUD != 0;
                    facts.symlink = attrs & REPARSE != 0;
                }
                Err(_) => facts.symlink = true,
            }
        }
    }
    facts
}

pub(super) const CHUNK: usize = 64 * 1024;

pub(super) fn open_file(path: &Path, share: u32) -> io::Result<std::fs::File> {
    if oriel_core::location::VirtualLocation::from_path(path).is_some() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "virtual preview path",
        ));
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(share)
        .custom_flags((FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)?;
    // Recheck the opened handle in case the file changed after stat.
    if file.metadata()?.file_attributes() & (CLOUD | REPARSE) != 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "placeholder or reparse point",
        ));
    }
    Ok(file)
}

pub(super) struct CancelReader<'a, F> {
    pub file: std::fs::File,
    pub cancelled: &'a F,
}
impl<F: Fn() -> bool> Read for CancelReader<'_, F> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if (self.cancelled)() {
            // read_exact retries Interrupted, so report cancellation as an Other error.
            return Err(io::Error::other("preview cancelled"));
        }
        let len = buffer.len().min(CHUNK);
        self.file.read(&mut buffer[..len])
    }
}
impl<F> Seek for CancelReader<'_, F> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.file.seek(position)
    }
}

fn sniff(path: &Path) -> bool {
    open_file(path, 1 | 2 | 4)
        .and_then(|file| {
            let mut bytes = Vec::with_capacity(SNIFF_BYTES);
            file.take(SNIFF_BYTES as u64).read_to_end(&mut bytes)?;
            Ok(oriel_preview::looks_like_text(&bytes))
        })
        .unwrap_or(false)
}

fn count_items(path: &Path, show_hidden: bool, cancelled: &impl Fn() -> bool) -> usize {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    entries
        .take_while(|_| !cancelled())
        .filter_map(std::io::Result::ok)
        .filter_map(|entry| entry.metadata().ok())
        .filter(|meta| !oriel_fs::should_hide(meta.file_attributes(), show_hidden))
        .count()
}

pub(crate) fn date(ticks: u64) -> String {
    if ticks == 0 {
        return String::new();
    }
    let time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: initialized inputs and local output structs.
    unsafe {
        if FileTimeToSystemTime(&time, &mut utc).is_err()
            || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err()
        {
            return String::new();
        }
    }
    oriel_preview::format_date(
        local.wYear,
        local.wMonth,
        local.wDay,
        local.wHour,
        local.wMinute,
    )
}

#[cfg(test)]
mod remote_tests {
    use super::*;
    #[test]
    fn remote_preview_keeps_listing_metadata_and_never_requests_content_hash_or_shell_icon() {
        let _language = crate::test_language::ProcessLanguage::capture();
        let now = Instant::now();
        for name in ["note.txt", "image.png", "program.exe", "document.pdf"] {
            let request = Request {
                pane: PaneId(1),
                generation: 1,
                target: Target {
                    path: format!("sftp://test@unreachable.invalid:22/folder/{name}").into(),
                    folder: false,
                    entry_meta: Some((12345, 132_000_000_000_000_000)),
                    show_hidden: false,
                },
                show_hex: true,
                show_hash: true,
                quick_look: false,
                icon_size: IconSize::new(16),
                image_box: [100, 100],
                pdf_dpi: 96.,
                strings: &crate::strings::EN,
                cancel: Default::default(),
                started: now,
                #[cfg(not(feature = "release"))]
                selected_at: now,
            };
            let (mut result, media) =
                load(&request, &|| false, None, &Default::default(), &|_| true).unwrap();
            assert_eq!(result.name, name);
            assert_eq!(result.kind(), PreviewType::Generic);
            assert!(result.hash == HashState::Off);
            assert!(matches!(result.payload, Payload::Blank));
            assert!(result.icon.is_none() && media.is_none());
            assert_eq!(result.values[1], oriel_preview::format_size(12345));
            assert!(!result.values[3].is_empty());
            result.relocalize(&crate::strings::ZH);
            let ext: Vec<u16> = Path::new(name).extension().unwrap().encode_wide().collect();
            assert_eq!(result.values[0], crate::strings::ZH.file_type(&ext, false));
            assert_eq!(result.values[1], oriel_preview::format_size(12345));
        }
    }
}
#[cfg(test)]
mod archive_tests {
    use super::*;
    #[test]
    fn archive_render_uses_staged_file_in_both_views() {
        // Isolate TEMP in a child test process. Other tests and the user's preview cache
        // must not observe this fixture or its cleanup.
        const CHILD: &str = "ORIEL_M83_PREVIEW_FIXTURE";
        let parent = oriel_core::test_root::runs("m83-preview")
            .canonicalize()
            .unwrap();
        if let Some(root) = std::env::var_os(CHILD) {
            let root = PathBuf::from(root);
            assert_eq!(root.parent(), Some(parent.as_path()));
            let zip = root.join("sample.zip");
            let path: PathBuf = format!(
                "archive://{}/note.txt",
                zip.display().to_string().trim_start_matches(r"\\?\")
            )
            .into();
            for quick_look in [false, true] {
                let started = Instant::now();
                let request = Request {
                    pane: PaneId(1),
                    generation: 1,
                    target: Target {
                        path: path.clone(),
                        folder: false,
                        entry_meta: Some((15, 0)),
                        show_hidden: false,
                    },
                    quick_look,
                    show_hex: true,
                    show_hash: false,
                    icon_size: IconSize::new(16),
                    image_box: [100, 100],
                    pdf_dpi: 96.,
                    strings: &crate::strings::EN,
                    cancel: Default::default(),
                    started,
                    #[cfg(not(feature = "release"))]
                    selected_at: started,
                };
                let (r, _) =
                    load(&request, &|| false, None, &Default::default(), &|_| true).unwrap();
                assert_eq!(r.request.target.path, path);
                assert!(r
                    .path
                    .starts_with(root.join(oriel_core::identity::CURRENT.archive_preview_dir)));
                assert_eq!(r.name, "note.txt");
                assert_eq!(std::fs::read(&r.path).unwrap(), b"archive preview");
                assert!(matches!(r.payload, Payload::Text(_)));
            }
            return;
        }
        let root_guard = oriel_core::test_root::TestDir::new("m83-preview", "preview");
        let root = root_guard.path().canonicalize().unwrap();
        // Stored ZIP containing note.txt, with its directory CRC and local header.
        let name = b"note.txt";
        let text = b"archive preview";
        let mut local = [0; 30];
        let mut central = [0; 46];
        local[..4].copy_from_slice(b"PK\x03\x04");
        central[..4].copy_from_slice(b"PK\x01\x02");
        for (header, crc) in [(&mut local[..], 14), (&mut central[..], 16)] {
            header[crc..crc + 4].copy_from_slice(&0xa1d54df3u32.to_le_bytes());
            header[crc + 4..crc + 8].copy_from_slice(&(text.len() as u32).to_le_bytes());
            header[crc + 8..crc + 12].copy_from_slice(&(text.len() as u32).to_le_bytes());
            header[crc + 12..crc + 14].copy_from_slice(&(name.len() as u16).to_le_bytes());
        }
        let mut end = [0; 22];
        end[..4].copy_from_slice(b"PK\x05\x06");
        end[8] = 1;
        end[10] = 1;
        end[12] = (central.len() + name.len()) as u8;
        end[16] = (local.len() + name.len() + text.len()) as u8;
        std::fs::write(
            root.join("sample.zip"),
            [&local[..], name, text, &central[..], name, &end[..]].concat(),
        )
        .unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("archive_render_uses_staged_file_in_both_views")
            .env(CHILD, &root)
            .env("TEMP", &root)
            .env("TMP", &root)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
    }
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn seven_zip_shows_its_contents_like_a_zip() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        if !repo.join("vendor/otterzip/x64/otterzip_ffi.dll").is_file() {
            return;
        }
        let fixtures = repo.join("crates/oriel-fs/tests/fixtures/7z");
        for (name, quick_look) in [
            ("solid.7z", false),
            ("solid.7z", true),
            ("encrypted.7z", false),
        ] {
            let started = Instant::now();
            let request = Request {
                pane: PaneId(1),
                generation: 1,
                target: Target {
                    path: fixtures.join(name),
                    folder: false,
                    entry_meta: None,
                    show_hidden: false,
                },
                quick_look,
                show_hex: true,
                show_hash: false,
                icon_size: IconSize::new(16),
                image_box: [100, 100],
                pdf_dpi: 96.,
                strings: &crate::strings::EN,
                cancel: Default::default(),
                started,
                #[cfg(not(feature = "release"))]
                selected_at: started,
            };
            let (r, _) = load(&request, &|| false, None, &Default::default(), &|_| true).unwrap();
            let Payload::Archive(archive) = r.payload else {
                panic!("{name}")
            };
            if name == "encrypted.7z" {
                assert_eq!(
                    archive.error,
                    Some(TextKey::Ui_preview_preview_archive_encrypted_1)
                );
                continue;
            }
            let listing = archive.listing.unwrap();
            assert_eq!((listing.files, listing.folders), (5, 3));
            assert!(listing.rows.iter().any(|row| row.name == "中文.txt"));
        }
    }
    #[test]
    fn archive_panel_and_quick_look_share_size_type_and_error_cards() {
        let _language = crate::test_language::ProcessLanguage::capture();
        for quick_look in [false, true] {
            for (name, size, kind) in [
                ("big.txt", 16 * 1024 * 1024 + 1, PreviewType::Generic),
                ("empty.md", 0, PreviewType::Generic),
                ("video.mp4", 512, PreviewType::Generic),
                ("bad.txt", 1, PreviewType::Archive),
            ] {
                let started = Instant::now();
                let request = Request {
                    pane: PaneId(1),
                    generation: 1,
                    target: Target {
                        path: format!(r"archive://D:\codex\m83-nonexistent.zip/{name}").into(),
                        folder: false,
                        entry_meta: Some((size, 0)),
                        show_hidden: false,
                    },
                    quick_look,
                    show_hex: true,
                    show_hash: false,
                    icon_size: IconSize::new(16),
                    image_box: [100, 100],
                    pdf_dpi: 96.,
                    strings: &crate::strings::EN,
                    cancel: Default::default(),
                    started,
                    #[cfg(not(feature = "release"))]
                    selected_at: started,
                };
                let (r, _) =
                    load(&request, &|| false, None, &Default::default(), &|_| true).unwrap();
                assert_eq!(r.kind(), kind);
                assert_eq!(r.name, name);
                assert_eq!(r.values[1], oriel_preview::format_size(size));
                assert_eq!(
                    matches!(r.payload, Payload::Archive(_)),
                    kind == PreviewType::Archive
                );
            }
        }
    }
}
