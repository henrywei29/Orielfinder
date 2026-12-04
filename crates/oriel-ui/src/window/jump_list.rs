//! Process-scoped Jump List, built on a detached STA after the first frame.

use super::*;
use oriel_core::identity::{effective_app_user_model_id, instance_scope, self_launch_args};
#[cfg(not(feature = "release"))]
use std::sync::{atomic::AtomicBool, Mutex, OnceLock};
use std::{
    collections::HashSet,
    path::{Path, PathBuf, Prefix},
    time::Instant,
};
use windows::Win32::{
    Storage::EnhancedStorage::PKEY_Title,
    System::{
        Com::{StructuredStorage::PropVariantChangeType, *},
        Variant::VT_LPWSTR,
    },
    UI::Shell::{Common::*, PropertiesSystem::IPropertyStore, *},
};

const LIMIT: usize = 10;
const INITIAL: Duration = Duration::from_secs(5);
const QUIET: Duration = Duration::from_secs(3);
const MAX_DELAY: Duration = Duration::from_secs(10);

pub(super) struct Coalescer {
    initial: Option<Instant>,
    pending: Option<(Instant, Instant)>,
}

impl Coalescer {
    pub(super) fn new(first_frame: Instant) -> Self {
        Self {
            initial: Some(first_frame + INITIAL),
            pending: None,
        }
    }

    pub(super) fn wake(&mut self, now: Instant) {
        if self.initial.is_none() {
            let first = self.pending.map_or(now, |(first, _)| first);
            self.pending = Some((first, (now + QUIET).min(first + MAX_DELAY)));
        }
    }

    #[cfg(any(test, not(feature = "release")))]
    pub(super) fn now(&mut self, now: Instant) {
        self.initial = None;
        self.pending = Some((now, now));
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.initial.or_else(|| self.pending.map(|(_, due)| due))
    }

    pub(super) fn take_due(&mut self, now: Instant) -> bool {
        if self.deadline().is_some_and(|due| now >= due) {
            self.initial = None;
            self.pending = None;
            true
        } else {
            false
        }
    }
}

pub(super) struct Link {
    pub(super) path: Option<String>,
    pub(super) title: String,
    pub(super) args: String,
}

pub(super) struct Model {
    pub(super) items: Vec<Link>,
    pub(super) task: Link,
}

pub(super) fn path_key(path: &str) -> String {
    let key = path
        .trim_end_matches(['\\', '/'])
        .replace('/', "\\")
        .to_lowercase();
    if let Some(path) = key.strip_prefix(r"\\?\unc\") {
        format!(r"\\{path}")
    } else {
        match key.strip_prefix(r"\\?\") {
            Some(path) => path.to_owned(),
            None => key,
        }
    }
}

fn is_unc(path: &Path) -> bool {
    matches!(
        path.components().next(),
        Some(std::path::Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
    )
}

fn link_args(self_args: &str, args: &str) -> String {
    if self_args.is_empty() {
        args.to_owned()
    } else {
        format!("{} {args}", self_args.trim_start())
    }
}

pub(super) fn model(
    folders: impl IntoIterator<Item = PathBuf>,
    removed: &HashSet<String>,
    self_args: &str,
    new_window: &str,
    mut exists: impl FnMut(&Path) -> bool,
) -> Model {
    let items = folders
        .into_iter()
        .filter_map(|path| {
            let text = path.to_str()?;
            if text.contains(['"', '\0'])
                || oriel_core::location::VirtualLocation::from_path(&path).is_some()
                || text
                    .get(..9)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("labels://"))
                || removed.contains(&path_key(text))
                || (!is_unc(&path) && !exists(&path))
            {
                return None;
            }
            let title = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(text);
            Some(Link {
                path: Some(text.to_owned()),
                title: title.to_owned(),
                args: link_args(self_args, &format!("\"{text}\"")),
            })
        })
        .take(LIMIT)
        .collect();
    let task = Link {
        path: None,
        title: new_window.into(),
        args: link_args(self_args, "--new-window"),
    };
    Model { items, task }
}

struct Failure {
    step: &'static str,
    error: Error,
}

fn at<T>(step: &'static str, result: Result<T>) -> std::result::Result<T, Failure> {
    result.map_err(|error| Failure { step, error })
}

fn log_failure(diag: &mut Diagnostics, failure: Failure) {
    let hr = format!("{:#010x}", failure.error.code().0 as u32);
    diag.event("jumplist_error", &[("step", failure.step), ("hr", &hr)]);
    let _ = diag
        .log
        .warn(&format!("jump list {}: {}", failure.step, failure.error));
}

pub(super) fn start(cli: &Cli, shared: &hub::Shared, first_frame: Instant) {
    #[cfg(not(feature = "release"))]
    let has_hook = cli.test_hook.is_some();
    #[cfg(feature = "release")]
    let has_hook = false;
    if cli.new_instance
        || cli.exit_after_first_frame
        || cli.scroll_bench
        || !cli.nav_bench.is_empty()
        || cli.thumb_bench_ui.is_some()
        || (cli.out.is_some() && !has_hook)
    {
        return;
    }
    let shared = shared.clone();
    if let Err(error) = std::thread::Builder::new()
        .name("oriel-jumplist".into())
        .spawn(move || worker(shared, first_frame))
    {
        hub::hub_event(
            "jumplist_error",
            &[
                ("step", "spawn"),
                (
                    "hr",
                    &format!("{:#010x}", Error::from(error).code().0 as u32),
                ),
            ],
        );
    }
}

struct Sta;
impl Drop for Sta {
    fn drop(&mut self) {
        // SAFETY: this guard only exists after CoInitializeEx succeeded here.
        unsafe {
            CoUninitialize();
        }
    }
}

fn worker(shared: hub::Shared, first_frame: Instant) {
    let mut diag = Diagnostics::new(shared.log, shared.perf, shared.clock);
    // SAFETY: this dedicated thread owns every COM interface used below.
    if let Err(failure) = at("initialize_com", unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()
    }) {
        log_failure(&mut diag, failure);
        return;
    }
    let _sta = Sta;
    let scope = instance_scope();
    let id = HSTRING::from(effective_app_user_model_id(scope.as_deref()));
    let localappdata = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let extra = match at(
        "self_launch_args",
        self_launch_args(scope.as_deref(), localappdata.as_deref()).map_err(Error::from),
    ) {
        Ok(extra) => extra,
        Err(failure) => {
            log_failure(&mut diag, failure);
            return;
        }
    };
    let exe = match at("current_exe", std::env::current_exe().map_err(Error::from)) {
        Ok(exe) => HSTRING::from(exe.as_os_str()),
        Err(failure) => {
            log_failure(&mut diag, failure);
            return;
        }
    };
    let icon = HSTRING::from(
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "%SystemRoot%".into()))
            .join(r"System32\shell32.dll")
            .as_os_str(),
    );
    #[cfg(not(feature = "release"))]
    let (trigger, rx) = shared.store.subscribe_recent_folders_with_trigger();
    #[cfg(not(feature = "release"))]
    let dev = DEV.get_or_init(|| DevState {
        trigger,
        force: AtomicBool::new(false),
        snapshot: Mutex::new(BuildState::default()),
    });
    #[cfg(feature = "release")]
    let rx = shared.store.subscribe_recent_folders();

    let mut clock = Coalescer::new(first_frame);
    let mut removed = HashSet::new();
    loop {
        let wake = match clock.deadline() {
            Some(due) => rx.recv_timeout(due.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
        };
        if wake == Err(mpsc::RecvTimeoutError::Disconnected) {
            return;
        }
        let now = Instant::now();
        #[cfg(not(feature = "release"))]
        if dev.force.swap(false, Ordering::AcqRel) {
            clock.now(now);
        } else if wake.is_ok() {
            clock.wake(now);
        }
        #[cfg(feature = "release")]
        if wake.is_ok() {
            clock.wake(now);
        }
        if !clock.take_due(now) {
            continue;
        }

        let started = Instant::now();
        let result = build(
            &id,
            &exe,
            &icon,
            &extra,
            shared.store.recent_folders(),
            &mut removed,
        );
        match result {
            Ok(model) => {
                let items = model.items.len();
                #[cfg(not(feature = "release"))]
                {
                    let mut state = dev.snapshot.lock().unwrap_or_else(|e| e.into_inner());
                    state.generation += 1;
                    state.items = items;
                }
                diag.event(
                    "jumplist_built",
                    &[
                        ("items", &items.to_string()),
                        ("removed", &removed.len().to_string()),
                        ("us", &started.elapsed().as_micros().to_string()),
                    ],
                );
                #[cfg(not(feature = "release"))]
                {
                    let paths: Vec<_> = model
                        .items
                        .iter()
                        .filter_map(|item| item.path.as_deref())
                        .collect();
                    diag.event("jumplist_model", &[("paths", &format!("{paths:?}"))]);
                    let _ = diag.log.info(&format!("jumplist_model paths={paths:?}"));
                    let _ = diag.log.flush();
                }
            }
            Err(failure) => log_failure(&mut diag, failure),
        }
    }
}

fn build(
    id: &HSTRING,
    exe: &HSTRING,
    icon: &HSTRING,
    extra: &str,
    folders: Vec<PathBuf>,
    removed: &mut HashSet<String>,
) -> std::result::Result<Model, Failure> {
    // SAFETY: the worker initialized its STA. The interfaces and input strings
    // live on this thread, and all output buffers live through their calls.
    unsafe {
        let list: ICustomDestinationList = at(
            "create_destination_list",
            CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER),
        )?;
        at("set_app_id", list.SetAppID(id))?;
        let mut slots = 0;
        let previous: IObjectArray = at("begin_list", list.BeginList(&mut slots))?;
        let result = (|| {
            at("read_removed", capture_removed(&previous, removed))?;
            let strings = platform::strings();
            let model = model(
                folders,
                removed,
                extra,
                strings.jump_list_new_window(),
                Path::is_dir,
            );
            if !model.items.is_empty() {
                let collection = at("create_destinations", links(exe, Some(icon), &model.items))?;
                at(
                    "append_category",
                    list.AppendCategory(
                        &HSTRING::from(strings.recent_folders_category()),
                        &collection,
                    ),
                )?;
            }
            let tasks = at(
                "create_tasks",
                links(exe, None, std::slice::from_ref(&model.task)),
            )?;
            at("add_user_tasks", list.AddUserTasks(&tasks))?;
            at("commit_list", list.CommitList())?;
            Ok(model)
        })();
        if result.is_err() {
            let _ = list.AbortList();
        }
        result
    }
}

fn capture_removed(previous: &IObjectArray, removed: &mut HashSet<String>) -> Result<()> {
    // SAFETY: caller owns the list in this STA; paths and arguments are copied
    // out of the returned interfaces and immediately freed or dropped.
    unsafe {
        let mut args = vec![0u16; 32_768];
        for slot in 0..previous.GetCount()? {
            let path = match previous.GetAt::<IShellLinkW>(slot) {
                Ok(link) => {
                    args.fill(0);
                    link.GetArguments(&mut args)?;
                    let end = args.iter().position(|&u| u == 0).unwrap_or(args.len());
                    oriel_core::launch::tokenize(&args[..end])
                        .pop()
                        .map(|t| t.text)
                }
                Err(error) if error.code() == E_NOINTERFACE => {
                    match previous.GetAt::<IShellItem>(slot) {
                        Ok(item) => {
                            let raw = item.GetDisplayName(SIGDN_FILESYSPATH)?;
                            let copied = raw.to_string();
                            CoTaskMemFree(Some(raw.0.cast()));
                            Some(copied?)
                        }
                        Err(error) if error.code() == E_NOINTERFACE => None,
                        Err(error) => return Err(error),
                    }
                }
                Err(error) => return Err(error),
            };
            if let Some(path) = path.filter(|p| Path::new(p).is_absolute()) {
                removed.insert(path_key(&path));
            }
        }
    }
    Ok(())
}

fn links(exe: &HSTRING, icon: Option<&HSTRING>, entries: &[Link]) -> Result<IObjectCollection> {
    // SAFETY: local shell links and property stores are used only in the worker
    // STA. String arguments and PROPVARIANTs live through the COM calls.
    unsafe {
        let out: IObjectCollection =
            CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
        for entry in entries {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(exe)?;
            link.SetArguments(&HSTRING::from(entry.args.as_str()))?;
            if let (Some(path), Some(icon)) = (&entry.path, icon) {
                link.SetDescription(&HSTRING::from(path.as_str()))?;
                link.SetIconLocation(icon, 3)?;
            }
            let properties: IPropertyStore = link.cast()?;
            let title = PROPVARIANT::from(entry.title.as_str());
            let mut wide = PROPVARIANT::default();
            PropVariantChangeType(&mut wide, &title, Default::default(), VT_LPWSTR)?;
            properties.SetValue(&PKEY_Title, &wide)?;
            properties.Commit()?;
            out.AddObject(&link)?;
        }
        Ok(out)
    }
}

#[cfg(not(feature = "release"))]
#[derive(Default)]
struct BuildState {
    generation: u64,
    items: usize,
}

#[cfg(not(feature = "release"))]
struct DevState {
    trigger: mpsc::SyncSender<()>,
    force: AtomicBool,
    snapshot: Mutex<BuildState>,
}

#[cfg(not(feature = "release"))]
static DEV: OnceLock<DevState> = OnceLock::new();

#[cfg(not(feature = "release"))]
pub(super) fn test_step(step: &str, diag: &SharedDiagnostics) {
    match step {
        "rebuild" => {
            if let Some(dev) = DEV.get() {
                dev.force.store(true, Ordering::Release);
                let _ = dev.trigger.try_send(());
            }
        }
        "state" => {
            let (generation, items) = DEV.get().map_or((0, 0), |dev| {
                let state = dev.snapshot.lock().unwrap_or_else(|e| e.into_inner());
                (state.generation, state.items)
            });
            record(
                diag,
                "jumplist_state",
                &[
                    ("built", &(generation != 0).to_string()),
                    ("generation", &generation.to_string()),
                    ("items", &items.to_string()),
                ],
            );
        }
        _ => {}
    }
}
