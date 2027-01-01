//! Shared identity, paths, diagnostics and command-line parsing without UI dependencies.

pub mod autostart;
pub mod build_info;
pub mod catalogue;
pub mod cli;
pub mod cloud;
pub mod command_line;
pub mod config_backup;
pub mod connections;
pub mod crash_files;
pub mod crash_session;
pub mod custom_action;
pub mod custom_command;
pub mod download_rules;
pub mod favorites;
pub mod file_dialog;
pub mod folder_icons;
pub mod fonts;
pub mod iconpack;
pub mod identity;
pub mod ipc;
pub mod language;
pub mod launch;
pub mod location;
pub mod log;
pub mod named_workspaces;
mod pairs;
mod path_records;
pub mod paths;
pub mod perf;
pub mod product_icon;
pub mod search_filter;
pub mod session;
pub mod settings;
pub mod shelf;
pub mod sidebar_arrangement;
pub mod stall_watch;
pub mod tags;
#[cfg(any(test, not(feature = "release")))]
pub mod test_root;
pub mod third_party;
pub mod view_mode;
pub mod web_search;

// Reuse the workspace's existing JSON parser in feature crates without another dependency.
pub use serde_json as json;

#[cfg(test)]
extern crate self as oriel_core;
#[cfg(test)]
#[path = "../tests/support/language.rs"]
mod test_language;
