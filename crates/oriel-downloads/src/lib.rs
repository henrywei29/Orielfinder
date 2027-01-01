//! Website rules, local download detection and recoverable file organization.
pub use oriel_core::download_rules::{normalize_host, Rule, RuleError, Rules};
pub mod browser;
mod files;
mod monitor;
mod service;
mod source;
pub use service::{
    Action, Copier, Destination, Event, Issue, Phase, Service, ServiceStatus, Snapshot,
};
mod state;
pub use files::{
    directory_id, discard_part, file_id, preview, read_source, resolve_folder, Download, FileId,
    FolderError,
};
pub use monitor::{Monitor, Status, MARK_TIMEOUT};
pub use source::Source;
