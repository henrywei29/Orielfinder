use super::{hub::hub_event, App};
use oriel_core::settings::effective_index_roots;
use oriel_fs::index::{IndexConfig, IndexEvent, IndexService, IndexSnapshot, LoadStatus};
use std::{
    path::Path,
    sync::{Arc, Mutex, OnceLock},
};
use windows::Win32::{
    System::SystemInformation::GetTickCount,
    UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
};
static SERVICE: OnceLock<Option<IndexService>> = OnceLock::new();
static LAST_SOURCE: Mutex<&'static str> = Mutex::new("");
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
    SERVICE.get_or_init(|| {
        if !app.settings.persistent_index_enabled() {
            return None;
        }
        let c = IndexConfig {
            roots: effective_index_roots(&app.settings),
            excluded: app.settings.index_excluded_paths(),
            file: app.paths.name_index(),
            idle_check: Arc::new(idle),
        };
        match IndexService::start(c, report) {
            Ok(s) => Some(s),
            Err(err) => {
                super::error(&app.diag, &format!("index worker: {err}"));
                None
            }
        }
    });
}
pub(super) fn stop() {
    if let Some(Some(s)) = SERVICE.get() {
        s.shutdown()
    }
    oriel_shell::wsearch::shutdown();
}
pub(super) fn release() {
    if let Some(Some(s)) = SERVICE.get() {
        s.release();
    }
}
pub(super) fn snapshot(root: &Path) -> Option<Arc<IndexSnapshot>> {
    SERVICE
        .get()?
        .as_ref()?
        .snapshot()
        .filter(|s| s.is_root_covered(root))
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
fn report(event: IndexEvent) {
    match event {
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
    let service = SERVICE.get().and_then(Option::as_ref);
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
            let s = service.map(IndexService::state).unwrap_or_default();
            hub_event(
                "index_state",
                &[
                    ("ready", &s.ready.to_string()),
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
                ],
            );
        }
        _ => {}
    }
}
