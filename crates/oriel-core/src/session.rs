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
    Disk,
}

impl TabKind {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Home => "home",
            Self::Bin => "bin",
            Self::Disk => "disk",
        }
    }

    pub const fn default_view(self) -> ViewMode {
        match self {
            Self::Folder | Self::Disk => STARTUP_DEFAULT,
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
    pub fn home() -> Self {
        Self {
            id: String::new(),
            header: String::new(),
            kind: TabKind::Home,
            path: None,
            view: ViewMode::Home,
            icon_size: ViewMode::Home.icon_pixel_size(),
        }
    }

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
            Some(Value::String(kind)) if kind == "disk" => TabKind::Disk,
            None | Some(Value::Null) if path.is_some() => TabKind::Folder,
            None | Some(Value::Null) => TabKind::Home,
            _ => return None,
        };
        let virtual_location = path.and_then(crate::location::VirtualLocation::parse);
        let restored = virtual_location
            .as_ref()
            .and_then(|l| l.restore_folder())
            .and_then(|p| p.to_str());
        let (kind, path) = if kind == TabKind::Folder && virtual_location.is_some() {
            (
                if restored.is_some() {
                    TabKind::Folder
                } else {
                    TabKind::Home
                },
                restored,
            )
        } else {
            (kind, path)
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
        let path = if matches!(kind, TabKind::Folder | TabKind::Disk) {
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

#[cfg(test)]
mod virtual_restore_tests {
    use super::*;
    #[test]
    fn restore_is_lexical_for_active_and_background_tabs() {
        for (input, expected) in [
            (r"archive://D:\folder\a.zip/sub", Some(r"D:\folder")),
            ("ftps://user@host/a", None),
            (r"\\server", None),
            (r"\\wsl$", None),
            ("devfake://ro", None),
        ] {
            let tab =
                TabRecord::parse(&json!({"kind":"folder","path":input,"viewMode":2})).unwrap();
            assert_eq!(tab.path.as_deref(), expected);
            assert_eq!(
                tab.kind,
                if expected.is_some() {
                    TabKind::Folder
                } else {
                    TabKind::Home
                }
            );
        }
    }
}
#[test]
fn disk_session_roundtrip_and_unknown_kind_isolation() {
    let tabs = json!([{"kind":"home"},{"kind":"disk","path":"D:\\Media"},{"kind":"unknown"},{"kind":"disk"}]);
    let s = Session::parse(&tabs, Some(&json!(1))).unwrap();
    assert_eq!(s.tabs.len(), 2);
    assert_eq!(s.tabs[1].kind, TabKind::Disk);
    assert_eq!(s.tabs[1].path.as_deref(), Some(r"D:\Media"));
    assert_eq!(Session::parse(&s.tabs_json(), Some(&json!(1))).unwrap(), s);
    assert_eq!(s.tabs_json()[1]["kind"], "disk");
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

    /// Keep ordinary startup separate from named workspace restoration.
    pub fn open_home(&mut self) {
        self.active = self
            .tabs
            .iter()
            .position(|tab| tab.kind == TabKind::Home)
            .unwrap_or_else(|| {
                self.tabs.insert(0, TabRecord::home());
                0
            });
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
        Some(1.0) => match Session::read(settings) {
            Ok(mut session) => {
                session.open_home();
                Startup::Restore(session)
            }
            Err(reason) => Startup::Fallback(reason),
        },
        Some(2.0) => {
            let Some(path) = settings
                .string_value("Tab1StartupPath")
                .filter(|p| !p.trim().is_empty() && crate::settings::schema::valid_startup_path(p))
            else {
                return Startup::Home { behaviour: 2 };
            };
            let view = settings
                .json("Tab1StartupViewMode")
                .and_then(Value::as_i64)
                .and_then(ViewMode::from_i64)
                .filter(|m| m.is_folder_view())
                .unwrap_or_else(|| ViewPrefs::load(settings).mode);
            if let Some(l) = crate::location::VirtualLocation::parse(path) {
                return l
                    .restore_folder()
                    .map_or(Startup::Home { behaviour: 2 }, |p| Startup::Path {
                        path: p.to_owned(),
                        view,
                    });
            }
            Startup::Path {
                path: path.into(),
                view,
            }
        }
        _ => Startup::Home { behaviour: 0 },
    }
}
