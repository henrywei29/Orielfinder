//! The indexes of file names that the searches use. `set` keeps them, this file connects them
//! with the settings, the windows and the log.

use super::{hub::hub_event, App};
use oriel_core::settings::{
    effective_index_roots, index_folders, uses_default_index_scope, Settings,
};
use oriel_fs::index::{IndexConfig, IndexSnapshot};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, LazyLock, Mutex, MutexGuard,
    },
};
use windows::Win32::{
    System::SystemInformation::GetTickCount,
    UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
};

mod cache;
pub(super) mod eject;
mod external;
mod log;
mod network;
mod plan;
mod set;
mod slot;

use set::{Change, Indexes};
pub(crate) use slot::IndexId;
use slot::Notice;

static INDEXES: LazyLock<Arc<Indexes>> = LazyLock::new(|| Indexes::new(Box::new(announce)));
static STARTED: AtomicBool = AtomicBool::new(false);
static LAST_SOURCE: Mutex<&'static str> = Mutex::new("");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct StatusLine {
    pub state: &'static str,
    pub entries: usize,
}

impl StatusLine {
    const IDLE: Self = Self::without_entries("idle");
    const DISABLED: Self = Self::without_entries("disabled");
    const ERROR: Self = Self::without_entries("error");

    const fn without_entries(state: &'static str) -> Self {
        Self { state, entries: 0 }
    }
}

pub(super) fn status_line() -> StatusLine {
    INDEXES.status()
}

pub(super) fn rebuild() {
    INDEXES.rebuild();
}

/// This program has just changed something in these folders.
pub(crate) fn folders_changed(folders: &[PathBuf]) {
    INDEXES.folders_changed(folders);
}

/// Of the index that covers `root`.
pub(super) fn snapshot(
    root: &Path,
    cancel: &oriel_fs::CancellationToken,
) -> Option<Arc<IndexSnapshot>> {
    INDEXES.snapshot_for(root, cancel)
}

/// Those that are switched on. Each is searched on its own.
pub(super) fn ids() -> Vec<IndexId> {
    INDEXES.ids()
}

pub(super) fn snapshot_of(id: IndexId) -> Option<Arc<IndexSnapshot>> {
    INDEXES.snapshot_of(id)
}

/// Of everything that can be searched. `None` while the main index is not ready.
pub(super) fn full_snapshots(
    cancel: &oriel_fs::CancellationToken,
) -> Option<Vec<Arc<IndexSnapshot>>> {
    INDEXES.full_snapshots(cancel)
}

fn idle() -> bool {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a sized, writable LASTINPUTINFO lives through this call. Both clocks use wrapping milliseconds.
    unsafe {
        GetLastInputInfo(&mut info).as_bool() && GetTickCount().wrapping_sub(info.dwTime) >= 30_000
    }
}

pub(super) fn start(app: &App) {
    if !app.primary || !app.first_frame || app.tool.is_some() {
        return;
    }
    if !STARTED.swap(true, Ordering::AcqRel) {
        restart(app);
    }
}

pub(super) fn restart(app: &App) {
    if !app.first_frame || app.tool.is_some() || !super::hub::is_session_owner(app.no) {
        return;
    }
    // Live changes arrive in order. A fresh store snapshot could skip a rapid off/on pair.
    let settings = &app.settings;
    let folders = index_folders(effective_index_roots(settings));
    let main = main_config(app, settings, folders.local);
    let directory = app.paths.other_name_indexes();
    let enabled = settings.persistent_index_enabled();
    network::configure(network::Options {
        directory: directory.clone(),
        enabled,
        folders: folders.network,
        excluded: main.excluded.clone(),
    });
    external::configure(external::Options {
        enabled,
        include_external: include_external(settings),
        protect: eject::protect,
        directory,
        main,
    });
}

fn include_external(settings: &Settings) -> bool {
    !uses_default_index_scope(settings) || settings.index_external_drives_enabled()
}

pub(super) use external::{drives_changed, search_opened};

fn main_config(app: &App, settings: &Settings, roots: Option<Vec<PathBuf>>) -> IndexConfig {
    IndexConfig {
        roots,
        excluded: settings.index_excluded_paths(),
        file: app.paths.name_index(),
        own_outputs: own_outputs(app),
        idle_check: Arc::new(idle),
        ..Default::default()
    }
}

/// What the program writes while it runs. An index that lists it would never come to rest.
fn own_outputs(app: &App) -> Vec<PathBuf> {
    let diag = app.diag.try_borrow().ok();
    let log = diag.and_then(|diag| diag.perf.as_ref().map(|perf| perf.path().to_owned()));
    [app.paths.other_name_indexes()]
        .into_iter()
        .chain(log)
        .collect()
}

pub(super) fn stop() {
    INDEXES.stop();
    oriel_shell::wsearch::shutdown();
}

pub(super) fn release() {
    INDEXES.release();
}

fn announce(change: Change) {
    if change.affects_search() {
        super::search_window::index_changed();
    }
    match change {
        Change::Status(status) => {
            super::hub::settings_message(super::settings_window::Message::IndexChanged);
            hub_event(
                "index_status_line",
                &[
                    ("state", status.state),
                    ("entries", &status.entries.to_string()),
                ],
            );
        }
        Change::Members => {}
        Change::Index(id, Notice::Event(event)) => log::event(id, &event),
        Change::Index(
            id,
            Notice::Replaced {
                generation,
                is_enabled,
            },
        ) => log::restarted(id, generation, is_enabled),
        Change::Index(id, Notice::NotReplaced(error)) => log::restart_failed(id, &error),
        // The set makes one status for all out of these.
        Change::Index(_, Notice::StatusChanged) => {}
    }
}

pub(super) fn query(ms: f64, entries: usize, source: &'static str) {
    *LAST_SOURCE.lock().unwrap() = source;
    hub_event(
        "index_query",
        &[
            ("ms", &ms.to_string()),
            ("entries", &entries.to_string()),
            ("source", source),
        ],
    );
}

/// What the lock protects is still right after a panic somewhere else.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(not(feature = "release"))]
pub(super) fn test(step: &str) {
    let service = INDEXES.main().service();
    match step {
        "rebuild" => {
            if let Some(s) = service {
                s.rebuild()
            }
        }
        "save" => {
            if let Some(s) = service {
                s.save()
            }
        }
        "state" => {
            let s = service.map(|s| s.state()).unwrap_or_default();
            hub_event(
                "index_state",
                &[
                    ("ready", &s.ready.to_string()),
                    ("status", status_line().state),
                    ("scanning", &s.scanning.to_string()),
                    ("entries", &s.entries.to_string()),
                    ("dirs", &s.dirs.to_string()),
                    ("distinct", &s.distinct.to_string()),
                    ("roots", &s.roots.to_string()),
                    ("loads", &s.loads.to_string()),
                    ("usn_runs", &s.usn_runs.to_string()),
                    ("usn_fallback", &s.usn_fallback.to_string()),
                    ("saves", &s.saves.to_string()),
                    ("last_source", *LAST_SOURCE.lock().unwrap()),
                    ("generation", &INDEXES.main().generation().to_string()),
                ],
            );
        }
        _ => {}
    }
}

#[test]
fn index_and_diagnostics_outputs_under_root_are_excluded() {
    use oriel_fs::index::{IndexEvent, IndexService};
    use std::{fs, path::PathBuf, sync::mpsc, time::Duration};
    let dir_guard = oriel_core::test_root::TestDir::new("bug048-outputs", "index");
    let dir = dir_guard.path();
    let verbatim = dir.canonicalize().unwrap();
    let root = PathBuf::from(verbatim.to_string_lossy().trim_start_matches(r"\\?\"));
    let mut perf = oriel_core::perf::PerfWriter::create(&verbatim.join("PERF.jsonl")).unwrap();
    fs::write(root.join("index.tmp"), []).unwrap();
    fs::write(root.join("visible.txt"), []).unwrap();
    let (tx, rx) = mpsc::channel();
    let service = IndexService::start(
        IndexConfig {
            roots: Some(vec![root.clone()]),
            excluded: vec![],
            file: verbatim.join("INDEX.bin"),
            own_outputs: vec![perf.path().to_owned()],
            ..Default::default()
        },
        move |event| {
            if let IndexEvent::State(state) = event {
                let _ = tx.send(state);
            }
        },
    )
    .unwrap();
    for saves in [1, 2] {
        while rx.recv_timeout(Duration::from_secs(10)).unwrap().saves < saves {}
        let rows = service.snapshot().unwrap().query_subtree(&root, true, 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name.as_str(), "visible.txt");
        if saves == 1 {
            service.rebuild();
        }
    }
    perf.event_at("index_save", Duration::ZERO, &[]).unwrap();
    perf.flush().unwrap();
    // Wait past the watcher debounce and one live batch. No scan should start.
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(2)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
}
