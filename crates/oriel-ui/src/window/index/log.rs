//! What the indexes do, in the performance log of the Dev version.

use super::IndexId;
use crate::window::hub::hub_event;
use oriel_fs::index::{IndexEvent, LoadStatus};

pub(super) fn restarted(id: IndexId, generation: u64, is_enabled: bool) {
    write(
        "index_restarted",
        id,
        &[
            ("generation", &generation.to_string()),
            ("enabled", &is_enabled.to_string()),
        ],
    );
}

pub(super) fn restart_failed(id: IndexId, error: &std::io::Error) {
    write("index_restart_error", id, &[("error", &error.to_string())]);
}

pub(super) fn event(id: IndexId, event: &IndexEvent) {
    match event {
        // The status line says it.
        IndexEvent::State(_) | IndexEvent::Error => {}
        IndexEvent::Load {
            ms,
            entries,
            dirs,
            distinct,
            bytes,
            status,
        } => write(
            "index_load",
            id,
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
        } => write(
            "index_usn",
            id,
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
        } => write(
            "index_scan",
            id,
            &[
                ("ms", &ms.to_string()),
                ("entries", &entries.to_string()),
                ("dirs", &dirs.to_string()),
                ("threads", &threads.to_string()),
                ("hdd_gated", &hdd_gated.to_string()),
            ],
        ),
        IndexEvent::Save { ms, entries, bytes } => write(
            "index_save",
            id,
            &[
                ("ms", &ms.to_string()),
                ("entries", &entries.to_string()),
                ("bytes", &bytes.to_string()),
            ],
        ),
    }
}

fn write(name: &str, id: IndexId, fields: &[(&str, &str)]) {
    let number = id.0.to_string();
    let index = ("index", number.as_str());
    let fields: Vec<_> = fields.iter().copied().chain([index]).collect();
    hub_event(name, &fields);
}
