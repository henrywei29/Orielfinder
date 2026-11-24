use super::*;
use oriel_preview::{Facts, PreviewType, SNIFF_BYTES};
use std::{
    io::Read,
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
const CLOUD: u32 = 0x1000 | 0x0004_0000 | 0x0040_0000;
const REPARSE: u32 = 0x400;

#[derive(Clone)]
pub(crate) struct Target {
    pub path: PathBuf,
    pub folder: bool,
    pub show_hidden: bool,
}

pub(crate) struct Request {
    pub pane: PaneId,
    pub generation: u64,
    pub target: Target,
    pub show_hex: bool,
    pub cancel: Arc<AtomicBool>,
    pub started: Instant,
}

pub(crate) struct PreviewResult {
    pub request: Request,
    pub path: PathBuf,
    pub name: String,
    detected: PreviewType,
    pub facts: Facts,
    pub folder_count: Option<usize>,
    pub values: [String; 8],
}

impl PreviewResult {
    pub fn kind(&self) -> PreviewType {
        self.facts.effective(self.detected)
    }
}

#[derive(Default)]
pub(crate) struct Worker(Option<Running>);

struct Running {
    input: mpsc::Sender<Request>,
    output: mpsc::Receiver<PreviewResult>,
    stop: Arc<AtomicBool>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Closing the channel wakes an idle worker. An OS call in progress is abandoned.
    }
}

impl Worker {
    pub fn send(&mut self, window: &Arc<std::sync::atomic::AtomicIsize>, request: Request) -> bool {
        if self.0.is_none() {
            let (input, queue) = mpsc::channel::<Request>();
            let (result, output) = mpsc::channel();
            let (stop, live_window) = (Arc::new(AtomicBool::new(false)), window.clone());
            let stopping = stop.clone();
            let spawn = std::thread::Builder::new()
                .name("preview".into())
                .spawn(move || {
                    while let Ok(request) = queue.recv() {
                        if stopping.load(Ordering::Acquire) {
                            break;
                        }
                        let Some(loaded) = load(request, &stopping) else {
                            continue;
                        };
                        if result.send(loaded).is_err() {
                            break;
                        }
                        let raw = live_window.load(Ordering::Acquire);
                        if raw != 0 && !stopping.load(Ordering::Acquire) {
                            let _ = platform::post(HWND(raw as *mut _), WM_PREVIEW_READY);
                        }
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
            .is_some_and(|worker| worker.input.send(request).is_ok())
    }

    pub fn receive(&self) -> Option<PreviewResult> {
        self.0.as_ref()?.output.try_recv().ok()
    }

    pub fn abandon(&mut self) {
        self.0 = None;
    }
}

fn load(request: Request, stopping: &AtomicBool) -> Option<PreviewResult> {
    let cancelled = || stopping.load(Ordering::Acquire) || request.cancel.load(Ordering::Acquire);
    if cancelled() {
        return None;
    }
    let target = &request.target;
    let source = &target.path;
    let mut path = source.clone();
    let mut metadata = std::fs::symlink_metadata(source).ok();
    let mut facts = path_facts(source, metadata.as_ref(), request.show_hex);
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
    let detected = oriel_preview::detect(&path, target.folder, || {
        facts.may_sniff() && !cancelled() && sniff(&path)
    });
    let mut values: [String; 8] = Default::default();
    if let Some(meta) = metadata {
        if !target.folder {
            values[1] = oriel_preview::format_size(meta.file_size());
        }
        values[2] = date(meta.creation_time());
        values[3] = date(meta.last_write_time());
    }
    let name = source
        .file_name()
        .unwrap_or(source.as_os_str())
        .to_string_lossy()
        .into_owned();
    let folder_count = (target.folder && !facts.cloud && !facts.symlink && !cancelled())
        .then(|| count_items(&path, target.show_hidden, &cancelled));
    if cancelled() {
        return None;
    }
    Some(PreviewResult {
        request,
        path,
        name,
        detected,
        facts,
        folder_count,
        values,
    })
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

fn sniff(path: &Path) -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1 | 2 | 4)
        .custom_flags((FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)
        .and_then(|file| {
            // Recheck the actual handle in case the entry changed after stat.
            if file.metadata()?.file_attributes() & (CLOUD | REPARSE) != 0 {
                return Ok(false);
            }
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

fn date(ticks: u64) -> String {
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
