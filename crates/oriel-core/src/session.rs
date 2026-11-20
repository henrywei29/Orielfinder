//! Shared tab records and the cold-start decision. No filesystem probes.
use crate::{
    cli::Cli,
    launch::Launch,
    settings::Settings,
    view_mode::{ViewMode, ViewPrefs, STARTUP_DEFAULT},
};
use serde_json::{json, Value};
use std::path::PathBuf;

pub const TABS: &str = "TabsJson";
pub const ACTIVE: &str = "ActiveTabIndex";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabKind {
    Folder,
    Home,
    Bin,
}

impl TabKind {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Home => "home",
            Self::Bin => "bin",
        }
    }

    pub const fn default_view(self) -> ViewMode {
        match self {
            Self::Folder => STARTUP_DEFAULT,
            Self::Home => ViewMode::Home,
            Self::Bin => ViewMode::RecycleBin,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabRecord {
    pub id: String,
    pub header: String,
    pub path: Option<String>,
    pub view: ViewMode,
    pub icon_size: u32,
    pub kind: TabKind,
}

impl TabRecord {
    pub fn parse(value: &Value) -> Option<Self> {
        let fields = value.as_object()?;
        let path = fields
            .get("path")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty());
        let kind = match fields.get("kind") {
            Some(Value::String(kind)) if kind == "folder" => TabKind::Folder,
            Some(Value::String(kind)) if kind == "home" => TabKind::Home,
            Some(Value::String(kind)) if kind == "bin" => TabKind::Bin,
            None | Some(Value::Null) if path.is_some() => TabKind::Folder,
            None | Some(Value::Null) => TabKind::Home,
            _ => return None,
        };
        let view = fields
            .get("viewMode")
            .and_then(Value::as_i64)
            .and_then(ViewMode::from_i64);
        if matches!(view, Some(ViewMode::Settings | ViewMode::ActionLog)) {
            return None;
        }
        let view = view
            .filter(|v| kind == TabKind::Folder && v.is_folder_view())
            .unwrap_or(kind.default_view());
        let path = if kind == TabKind::Folder {
            Some(path?.to_owned())
        } else {
            None
        };
        Some(Self {
            id: fields
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
            header: fields
                .get("header")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
            path,
            view,
            icon_size: fields
                .get("iconSize")
                .and_then(Value::as_u64)
                .and_then(|size| u32::try_from(size).ok())
                .filter(|size| *size > 0)
                .unwrap_or_else(|| view.icon_pixel_size()),
            kind,
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "header": self.header,
            "path": self.path,
            "viewMode": self.view.value(),
            "iconSize": self.icon_size,
            "kind": self.kind.key(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub tabs: Vec<TabRecord>,
    pub active: usize,
}

impl Session {
    pub(crate) fn parse(tabs: &Value, active: Option<&Value>) -> Result<Self, EmptyReason> {
        let tabs = tabs.as_array().ok_or(EmptyReason::Corrupt)?;
        let tabs: Vec<_> = tabs.iter().filter_map(TabRecord::parse).collect();
        if tabs.is_empty() {
            return Err(EmptyReason::Empty);
        }
        let active = active
            .and_then(Value::as_u64)
            .map_or(0, |i| i.min((tabs.len() - 1) as u64) as usize);
        Ok(Self { tabs, active })
    }

    pub(crate) fn tabs_json(&self) -> Value {
        Value::Array(self.tabs.iter().map(TabRecord::to_json).collect())
    }

    pub fn write(&self, settings: &mut Settings) {
        settings.set_json(TABS, self.tabs_json());
        settings.set_json(ACTIVE, self.active.into());
    }

    fn read(settings: &Settings) -> Result<Self, EmptyReason> {
        let tabs = settings.json(TABS).ok_or(EmptyReason::Missing)?;
        let active = settings.json(ACTIVE);
        if let Some(text) = tabs.as_str() {
            // Older DTO settings may still carry a serialized array.
            let value = serde_json::from_str(text).map_err(|_| EmptyReason::Corrupt)?;
            Self::parse(&value, active)
        } else {
            Self::parse(tabs, active)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmptyReason {
    Missing,
    Empty,
    Corrupt,
}

impl EmptyReason {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Empty => "empty",
            Self::Corrupt => "corrupt",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Startup {
    Explicit,
    Home { behaviour: u8 },
    Path { path: PathBuf, view: ViewMode },
    Restore(Session),
    Fallback(EmptyReason),
}

pub fn startup(settings: &Settings, cli: &Cli, dev_split_or_multi: bool) -> Startup {
    if cli.launch != Launch::None
        || cli.folder.is_some()
        || cli.start_location.is_some()
        || cli.select_name.is_some()
        || cli.scroll_bench
        || !cli.nav_bench.is_empty()
        || cli.thumb_bench_ui.is_some()
        || dev_split_or_multi
    {
        return Startup::Explicit;
    }
    match settings.number_value("Tab1StartupBehavior") {
        Some(0.0) => Startup::Home { behaviour: 0 },
        Some(2.0) => {
            let Some(path) = settings
                .string_value("Tab1StartupPath")
                .filter(|p| !p.trim().is_empty())
            else {
                return Startup::Home { behaviour: 2 };
            };
            let view = settings
                .json("Tab1StartupViewMode")
                .and_then(Value::as_i64)
                .and_then(ViewMode::from_i64)
                .filter(|m| m.is_folder_view())
                .unwrap_or_else(|| ViewPrefs::load(settings).mode);
            Startup::Path {
                path: path.into(),
                view,
            }
        }
        _ => match Session::read(settings) {
            Ok(session) => Startup::Restore(session),
            Err(reason) => Startup::Fallback(reason),
        },
    }
}
