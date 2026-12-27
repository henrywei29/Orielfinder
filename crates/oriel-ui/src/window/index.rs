use super::{hub::hub_event, App};
use oriel_core::settings::effective_index_roots;
use oriel_fs::index::{IndexConfig, IndexEvent, IndexService, IndexSnapshot, LoadStatus};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use windows::Win32::{
    System::SystemInformation::GetTickCount,
    UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
};
static SERVICE: Mutex<Option<Arc<IndexService>>> = Mutex::new(None);
static STARTED: AtomicBool = AtomicBool::new(false);
static STOPPING: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static RESTART: Mutex<()> = Mutex::new(());
static LAST_SOURCE: Mutex<&'static str> = Mutex::new("");
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct StatusLine {
    pub state: &'static str,
    pub entries: usize,
}
static STATUS: Mutex<StatusLine> = Mutex::new(StatusLine {
    state: "idle",
    entries: 0,
});
pub(super) fn status_line() -> StatusLine {
    *STATUS.lock().unwrap_or_else(|e| e.into_inner())
}
fn publish_status(next: StatusLine) {
    let changed = {
        let mut status = STATUS.lock().unwrap_or_else(|e| e.into_inner());
        if *status == next {
            false
        } else {
            *status = next;
            true
        }
    };
    if changed {
        super::hub::settings_message(super::settings_window::Message::IndexChanged);
        super::search_window::index_changed();
        hub_event(
            "index_status_line",
            &[
                ("state", next.state),
                ("entries", &next.entries.to_string()),
            ],
        );
    }
}
pub(super) fn rebuild() {
    if let Some(service) = SERVICE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        service.rebuild();
    }
}
/// This program has just changed something in these folders.
pub(crate) fn folders_changed(folders: &[PathBuf]) {
    if let Some(service) = SERVICE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        service.folders_changed(folders);
    }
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
    if !app.first_frame
        || app.tool.is_some()
        || !super::hub::is_session_owner(app.no)
        || STOPPING.load(Ordering::Acquire)
    {
        return;
    }
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    let settings = app.store.snapshot();
    publish_status(StatusLine {
        state: if settings.persistent_index_enabled() {
            "idle"
        } else {
            "disabled"
        },
        entries: 0,
    });
    let file = app.paths.name_index();
    let diagnostics = app
        .diag
        .try_borrow()
        .ok()
        .and_then(|diag| diag.perf.as_ref().map(|perf| perf.path().to_owned()));
    if let Err(e) = std::thread::Builder::new()
        .name("oriel-index-restart".into())
        .spawn(move || {
            let _restart = RESTART.lock().unwrap_or_else(|e| e.into_inner());
            if generation != GENERATION.load(Ordering::Acquire) || STOPPING.load(Ordering::Acquire)
            {
                return;
            }
            let old = SERVICE.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(old) = old {
                old.shutdown();
                // Only this worker waits for an old local index write, never a window thread.
                // Release before starting the replacement so both cannot replace the same file.
                old.release();
            }
            if generation != GENERATION.load(Ordering::Acquire) || STOPPING.load(Ordering::Acquire)
            {
                return;
            }
            let service = if settings.persistent_index_enabled() {
                IndexService::start(
                    IndexConfig {
                        roots: effective_index_roots(&settings),
                        excluded: settings.index_excluded_paths(),
                        file,
                        diagnostics,
                        idle_check: Arc::new(idle),
                    },
                    move |event| {
                        if generation == GENERATION.load(Ordering::Acquire)
                            && !STOPPING.load(Ordering::Acquire)
                        {
                            report(event);
                        }
                    },
                )
                .map(|s| Some(Arc::new(s)))
            } else {
                Ok(None)
            };
            match service {
                Ok(service) => {
                    let mut current = SERVICE.lock().unwrap_or_else(|e| e.into_inner());
                    if generation == GENERATION.load(Ordering::Acquire)
                        && !STOPPING.load(Ordering::Acquire)
                    {
                        *current = service;
                    }
                    hub_event(
                        "index_restarted",
                        &[
                            ("generation", &generation.to_string()),
                            ("enabled", &settings.persistent_index_enabled().to_string()),
                        ],
                    );
                }
                Err(e) => {
                    publish_status(StatusLine {
                        state: "error",
                        entries: 0,
                    });
                    hub_event("index_restart_error", &[("error", &e.to_string())]);
                }
            }
        })
    {
        super::error(&app.diag, &format!("index restart worker: {e}"));
    }
}
pub(super) fn stop() {
    STOPPING.store(true, Ordering::Release);
    GENERATION.fetch_add(1, Ordering::AcqRel);
    if let Some(s) = SERVICE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        s.shutdown()
    }
    oriel_shell::wsearch::shutdown();
}
pub(super) fn release() {
    if let Some(s) = SERVICE.lock().unwrap_or_else(|e| e.into_inner()).take() {
        // Final process exit has no replacement worker. Only restart needs
        // the disk I/O barrier, which can wait on a slow flush.
        s.shutdown();
    }
}
pub(super) fn snapshot(
    root: &Path,
    cancel: &oriel_fs::CancellationToken,
) -> Option<Arc<IndexSnapshot>> {
    let service = SERVICE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .cloned()?;
    service.snapshot_for(root, cancel)
}
pub(super) fn full_snapshot() -> Option<Arc<IndexSnapshot>> {
    full_snapshot_until(&oriel_fs::CancellationToken::default())
}
pub(super) fn full_snapshot_until(
    cancel: &oriel_fs::CancellationToken,
) -> Option<Arc<IndexSnapshot>> {
    let service = SERVICE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .cloned()?;
    service.snapshot_until(cancel)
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

#[test]
fn index_and_diagnostics_outputs_under_root_are_excluded() {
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
            diagnostics: Some(perf.path().to_owned()),
            idle_check: Arc::new(|| true),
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

fn report(event: IndexEvent) {
    match event {
        IndexEvent::State(s) => publish_status(StatusLine {
            state: if s.scanning {
                "building"
            } else if s.ready {
                "ready"
            } else {
                "idle"
            },
            entries: s.entries,
        }),
        IndexEvent::Error => publish_status(StatusLine {
            state: "error",
            entries: 0,
        }),
        IndexEvent::Load {
            ms,
            entries,
            dirs,
            distinct,
            bytes,
            status,
        } => hub_event(
            "index_load",
            &[
                ("ms", &ms.to_string()),
                ("entries", &entries.to_string()),
                ("dirs", &dirs.to_string()),
                ("distinct", &distinct.to_string()),
                ("bytes", &bytes.to_string()),
                (
                    "status",
                    match status {
                        LoadStatus::Ok => "ok",
                        LoadStatus::Missing => "missing",
                        LoadStatus::Corrupt => "corrupt",
                    },
                ),
            ],
        ),
        IndexEvent::Usn {
            ms,
            volume,
            records,
            dirty_dirs,
            fallback,
        } => hub_event(
            "index_usn",
            &[
                ("ms", &ms.to_string()),
                ("volume", &volume.to_string_lossy()),
                ("records", &records.to_string()),
                ("dirty_dirs", &dirty_dirs.to_string()),
                ("fallback", &fallback.to_string()),
            ],
        ),
        IndexEvent::Scan {
            ms,
            entries,
            dirs,
            threads,
            hdd_gated,
        } => hub_event(
            "index_scan",
            &[
                ("ms", &ms.to_string()),
                ("entries", &entries.to_string()),
                ("dirs", &dirs.to_string()),
                ("threads", &threads.to_string()),
                ("hdd_gated", &hdd_gated.to_string()),
            ],
        ),
        IndexEvent::Save { ms, entries, bytes } => hub_event(
            "index_save",
            &[
                ("ms", &ms.to_string()),
                ("entries", &entries.to_string()),
                ("bytes", &bytes.to_string()),
            ],
        ),
    }
}
#[cfg(not(feature = "release"))]
pub(super) fn test(step: &str) {
    let current = SERVICE.lock().unwrap_or_else(|e| e.into_inner());
    let service = current.as_ref();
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
                    (
                        "generation",
                        &GENERATION.load(Ordering::Acquire).to_string(),
                    ),
                ],
            );
        }
        _ => {}
    }
}
