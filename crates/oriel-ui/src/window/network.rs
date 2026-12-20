//! M8.7 network owner. WM_APP+82 carries no pointers. Dialog controls 240/241
//! register/cancel, 242 UNC, 243 list, 244 status, 245 hint, 250/251 labels;
//! spinner timer 42. WPARAM 1 on WM_NETWORK requests a shortcuts refresh.
use super::dialogs::{self, Action};
use super::*;
use crate::pane::{context_menu::Cmd, menus::Origin, toast::ToastKind};
use oriel_core::catalogue::{current, Key};
use oriel_core::{connections::ConnectionInfo, location::VirtualLocation};
use oriel_fs::network::{
    self as fs,
    shortcuts::{self, Row, Shortcut},
};
use oriel_shell::home::{DriveInfo, DriveKind};
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
};

pub(super) const WM_NETWORK: u32 = WM_APP + 82;
pub(crate) fn refresh(hwnd: HWND) {
    let _ = platform::post_with(hwnd, WM_NETWORK, 1);
}
thread_local! {
    static ROWS: RefCell<Vec<Row>> = const { RefCell::new(Vec::new()) };
    // View data derived in the same update, including mapped-drive capacity/UNC.
    static DRIVES: RefCell<Vec<DriveInfo>> = const { RefCell::new(Vec::new()) };
}
pub(crate) fn drives() -> Vec<DriveInfo> {
    DRIVES.with_borrow(Clone::clone)
}
pub(crate) fn needs_auth(path: &Path) -> bool {
    ROWS.with_borrow(|rows| rows.iter().any(|r| r.path == path && r.needs_auth))
}
pub(super) fn saved_for_path(path: &Path) -> Option<ConnectionInfo> {
    ROWS.with_borrow(|rows| {
        rows.iter()
            .find(|r| r.path == path)
            .and_then(|r| r.connection.clone())
    })
}
fn drive(row: &Row) -> DriveInfo {
    DriveInfo {
        root: row.path.clone(),
        letter: row
            .path
            .to_str()
            .filter(|s| s.as_bytes().get(1) == Some(&b':'))
            .and_then(|s| s.chars().next())
            .unwrap_or('\0'),
        kind: DriveKind::Network,
        label: row.label.clone(),
        unc: None,
        total: None,
        free: None,
    }
}
#[derive(Clone)]
struct Item {
    label: String,
    path: String,
    server: bool,
}
struct Dialog {
    request: u64,
    path: String,
    rows: Vec<Item>,
    selected: Option<usize>,
    status: Status,
    busy: bool,
    dirty: bool,
    created: bool,
}
enum Status {
    Message(Key),
    Count(Key, usize),
}
impl Dialog {
    fn status_text(&self, strings: &crate::strings::Strings) -> String {
        match self.status {
            Status::Message(key) => strings.t(key).into(),
            Status::Count(key, count) => strings.fmt(key, &[&count]),
        }
    }
}

#[test]
fn s2_network_status_uses_current_dialog_language() {
    let d = Dialog {
        request: 0,
        path: String::new(),
        rows: vec![],
        selected: None,
        status: Status::Count(Key::Text_network_6, 2),
        busy: false,
        dirty: false,
        created: true,
    };
    assert_eq!(
        d.status_text(&crate::strings::ZH),
        crate::strings::ZH.fmt(Key::Text_network_6, &[&2])
    );
}

enum Work {
    Shortcuts(u64, Vec<Shortcut>, bool),
    Listing(u64, Vec<Item>, Status),
    Disconnected(bool),
}
#[derive(Default)]
pub(super) struct State {
    events: Option<fs::Events>,
    sender: Option<mpsc::Sender<Work>>,
    receiver: Option<mpsc::Receiver<Work>>,
    shortcuts: Vec<Shortcut>,
    root: Option<PathBuf>,
    generation: u64,
    dialog_sequence: u64,
    dialog: Option<Dialog>,
}
impl State {
    pub(super) fn relocalize(&mut self) {
        if let Some(dialog) = &mut self.dialog {
            dialog.dirty = true;
        }
    }
    pub(super) fn close(&mut self) {
        self.events = None;
        self.receiver = None;
        self.sender = None;
        self.dialog = None;
    }
}
fn wake(slot: &AtomicIsize) {
    let hwnd = slot.load(Ordering::Acquire);
    if hwnd != 0 {
        let _ = platform::post(HWND(hwnd as *mut _), WM_NETWORK);
    }
}
impl App {
    pub(super) fn start_network(&mut self) {
        if !self.first_frame || self.closing || self.tool.is_some() || self.network.sender.is_some()
        {
            return;
        }
        let slot = self.window_slot.clone();
        self.network.events = Some(fs::subscribe(Arc::new(move || wake(&slot))));
        let (tx, rx) = mpsc::channel();
        self.network.sender = Some(tx);
        self.network.receiver = Some(rx);
        self.refresh_network_shortcuts();
    }
    pub(super) fn refresh_network_shortcuts(&mut self) {
        let Some(tx) = self.network.sender.clone() else {
            return;
        };
        let root = self.network.root.clone().or_else(shortcuts::default_folder);
        self.network.generation = self.network.generation.wrapping_add(1);
        let generation = self.network.generation;
        let slot = self.window_slot.clone();
        let _ = std::thread::Builder::new()
            .name("network-shortcuts".into())
            .spawn(move || {
                let result = root.map_or_else(|| Ok(vec![]), |p| shortcuts::list(&p));
                let ok = result.is_ok();
                let _ = tx.send(Work::Shortcuts(generation, result.unwrap_or_default(), ok));
                wake(&slot);
            });
    }
    pub(super) fn set_network_rows(
        &mut self,
        rows: Vec<Row>,
        mapped: Vec<DriveInfo>,
    ) -> (Vec<DriveInfo>, bool) {
        let drives: Vec<_> = rows
            .iter()
            .map(|r| {
                mapped
                    .iter()
                    .find(|d| d.root == r.path)
                    .cloned()
                    .unwrap_or_else(|| drive(r))
            })
            .collect();
        let changed_drives = DRIVES.with_borrow_mut(|slot| {
            if *slot == drives {
                false
            } else {
                *slot = drives.clone();
                true
            }
        });
        let changed_rows = ROWS.with_borrow_mut(|slot| {
            if *slot == rows {
                false
            } else {
                *slot = rows;
                true
            }
        });
        if changed_rows || changed_drives {
            for pane in self.win.panes.iter_mut() {
                pane.home_page.set_network(drives.clone());
            }
            self.record_network_rows();
        }
        (drives, changed_rows || changed_drives)
    }
    pub(super) fn merged_network_rows(
        &self,
        mapped: Vec<Row>,
        saved: &[ConnectionInfo],
    ) -> Vec<Row> {
        shortcuts::merge(mapped, &self.network.shortcuts, saved)
    }
    fn record_network_rows(&self) {
        use oriel_core::json::json;
        let rows = ROWS.with_borrow(|rows| rows.iter().map(|r| json!({"path":r.path,"label":r.label,"needsAuth":r.needs_auth,"shortcut":r.shortcut})).collect::<Vec<_>>());
        record(
            &self.diag,
            "sidebar_network_rows",
            &[
                ("rows", &json!(rows).to_string()),
                (
                    "visible",
                    &self
                        .settings
                        .bool_value("SidebarShowNetwork")
                        .unwrap_or(true)
                        .to_string(),
                ),
                (
                    "expanded",
                    &self
                        .settings
                        .bool_value("SidebarNetworkExpanded")
                        .unwrap_or(true)
                        .to_string(),
                ),
            ],
        );
    }
    pub(super) fn poll_network(&mut self) {
        if self.closing {
            return;
        }
        if let Some(events) = &self.network.events {
            for event in events.receiver.try_iter() {
                record(
                    &self.diag,
                    event.kind,
                    &[
                        ("result", event.status),
                        ("count", &event.count.to_string()),
                        ("ms", &format!("{:.3}", event.ms)),
                    ],
                );
            }
        }
        let messages: Vec<_> = self
            .network
            .receiver
            .as_ref()
            .map_or_else(Vec::new, |r| r.try_iter().collect());
        for message in messages {
            match message {
                Work::Shortcuts(generation, rows, ok) if generation == self.network.generation => {
                    record(
                        &self.diag,
                        "network_shortcuts",
                        &[
                            ("result", if ok { "ok" } else { "failed" }),
                            ("count", &rows.len().to_string()),
                        ],
                    );
                    self.network.shortcuts = rows;
                    self.refresh_remote_sidebar();
                }
                Work::Listing(request, rows, status) => {
                    if let Some(d) = self
                        .network
                        .dialog
                        .as_mut()
                        .filter(|d| d.request == request)
                    {
                        d.rows = rows;
                        d.status = status;
                        d.busy = false;
                        d.dirty = true;
                    }
                }
                Work::Disconnected(ok) => {
                    self.with_pane(|p, ctx| {
                        p.toast(
                            ctx,
                            if ok {
                                current(Key::Text_network_1)
                            } else {
                                current(Key::Text_network_2)
                            },
                            if ok {
                                ToastKind::Success
                            } else {
                                ToastKind::Error
                            },
                            None,
                        )
                    });
                    if ok {
                        self.refresh_network_shortcuts();
                        self.signal_sidebar_device();
                    }
                    record(
                        &self.diag,
                        "network_disconnect",
                        &[("result", if ok { "ok" } else { "failed" })],
                    );
                }
                _ => {}
            }
        }
    }
    pub(super) fn browse_network(&mut self) {
        self.start_network();
        if self.network.dialog.is_some() || self.remote_dialog_open() {
            return;
        }
        self.network.dialog = Some(Dialog {
            request: 0,
            path: String::new(),
            rows: vec![],
            selected: None,
            status: Status::Message(Key::Text_network_3),
            busy: true,
            dirty: true,
            created: false,
        });
        self.network_listing(None);
    }
    fn network_listing(&mut self, server: Option<String>) {
        let Some(tx) = self.network.sender.clone() else {
            return;
        };
        self.network.dialog_sequence = self.network.dialog_sequence.wrapping_add(1);
        let Some(d) = &mut self.network.dialog else {
            return;
        };
        d.request = self.network.dialog_sequence;
        let request = d.request;
        d.busy = true;
        d.dirty = true;
        d.selected = None;
        d.status = Status::Message(if server.is_some() {
            Key::Text_network_4
        } else {
            Key::Text_network_3
        });
        let slot = self.window_slot.clone();
        let _ = std::thread::Builder::new()
            .name("network-dialog".into())
            .spawn(move || {
                let (rows, status) = if let Some(server) = server {
                    let result = VirtualLocation::parse(&server).ok_or(()).and_then(|l| {
                        fs::shares(&l, &oriel_fs::CancellationToken::default()).map_err(|_| ())
                    });
                    match result {
                        Ok(Some(shares)) => {
                            let status = if shares.is_empty() {
                                Status::Message(Key::Text_network_5)
                            } else {
                                Status::Count(Key::Text_network_6, shares.len())
                            };
                            (
                                shares
                                    .into_iter()
                                    .map(|s| Item {
                                        path: format!("{server}\\{s}"),
                                        label: s,
                                        server: false,
                                    })
                                    .collect(),
                                status,
                            )
                        }
                        _ => (vec![], Status::Message(Key::Text_network_7)),
                    }
                } else {
                    let computers = fs::computers();
                    let status = if computers.is_empty() {
                        Status::Message(Key::Text_network_8)
                    } else {
                        Status::Count(Key::Text_network_9, computers.len())
                    };
                    (
                        computers
                            .into_iter()
                            .map(|c| Item {
                                label: c.name,
                                path: c.path,
                                server: true,
                            })
                            .collect(),
                        status,
                    )
                };
                let _ = tx.send(Work::Listing(request, rows, status));
                wake(&slot);
            });
        wake(&self.window_slot);
    }
    fn network_action(&mut self, action: Action) {
        match action {
            Action::Changed(mut values) => {
                if let Some(dialog) = &mut self.network.dialog {
                    if let Some(dialogs::Value::Text(path)) = values.remove(&242) {
                        dialog.path = path;
                    }
                }
            }
            Action::Cancel => self.network.dialog = None,
            Action::Selected(index, double) => {
                let mut server = None;
                if let Some(d) = &mut self.network.dialog {
                    if let Some(row) = d.rows.get(index) {
                        d.selected = Some(index);
                        d.path.clone_from(&row.path);
                        d.dirty = true;
                        if double && row.server {
                            server = Some(row.path.clone());
                        }
                    }
                }
                if let Some(server) = server {
                    self.network_listing(Some(server));
                }
            }
            Action::Submit(mut input) => {
                let path = input
                    .remove(&242)
                    .and_then(|v| {
                        if let dialogs::Value::Text(s) = v {
                            Some(s)
                        } else {
                            None
                        }
                    })
                    .or_else(|| self.network.dialog.as_ref().map(|d| d.path.clone()))
                    .unwrap_or_default();
                if fs::unc_server(Path::new(path.trim())).is_none()
                    || path.contains([':', '<', '>', '"', '|', '?', '*'])
                    || path.chars().any(char::is_control)
                {
                    if let Some(d) = &mut self.network.dialog {
                        d.status = Status::Message(Key::Text_network_10);
                        d.dirty = true;
                    }
                    return;
                }
                self.register_smb_bookmark(path.trim().trim_end_matches('\\').into());
                self.network.dialog = None;
            }
            _ => {}
        }
        wake(&self.window_slot);
    }
    pub(super) fn network_menu(&mut self, origin: &Origin, command: Option<&Cmd>) -> bool {
        if command == Some(&Cmd::BrowseNetwork) {
            self.browse_network();
            return true;
        }
        if command != Some(&Cmd::Disconnect) {
            return false;
        }
        let Origin::Drive { path, .. } = origin else {
            return false;
        };
        let row = ROWS.with_borrow(|rows| rows.iter().find(|r| r.path == *path).cloned());
        let Some(row) = row else {
            return false;
        };
        if row.shortcut.is_none() && super::remote::is_remote(path) {
            return false;
        }
        let Some(tx) = self.network.sender.clone() else {
            return true;
        };
        let root = self.network.root.clone().or_else(shortcuts::default_folder);
        let slot = self.window_slot.clone();
        let _ = std::thread::Builder::new()
            .name("network-disconnect".into())
            .spawn(move || {
                let result = root
                    .map_or(Ok(false), |root| {
                        shortcuts::disconnect(&root, row.shortcut.as_deref(), &row.path)
                    })
                    .and_then(|removed| {
                        if removed {
                            Ok(())
                        } else {
                            shortcuts::disconnect_mapped(&row.path)
                        }
                    });
                let _ = tx.send(Work::Disconnected(result.is_ok()));
                wake(&slot);
            });
        true
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn test_network_step(&mut self, step: &str) {
        self.start_network();
        if step == "state" {
            self.record_network_rows();
            self.record_network_dialog();
        } else if step == "dialog:open" {
            self.browse_network();
        } else if step == "dialog:cancel" {
            self.network_action(Action::Cancel);
        } else if step == "dialog:register" {
            self.network_action(Action::Submit(Default::default()));
        } else if let Some(path) = step.strip_prefix("dialog:register=") {
            // Submit the real UNC edit value in the opening UI turn, before a fast
            // enumeration can clear busy. No desktop input or fake store is needed.
            self.browse_network();
            self.record_network_dialog();
            self.network_action(Action::Submit(
                [(242, dialogs::Value::Text(path.into()))].into(),
            ));
        } else if step == "enumerate-dead" {
            record(&self.diag, "network_hung_share_started", &[]);
            let _ = std::thread::Builder::new()
                .name("network-exit-smoke".into())
                .spawn(|| {
                    if let Some(location) = VirtualLocation::parse(r"\\192.0.2.1") {
                        let _ = fs::enumerate_shares(
                            &location,
                            &oriel_fs::CancellationToken::default(),
                        );
                    }
                });
        } else if let Some(path) = step.strip_prefix("dialog:path=") {
            if fs::unc_server(Path::new(path)).is_none() || path.contains(':') {
                return;
            }
            if let Some(d) = &mut self.network.dialog {
                d.path = path.into();
                d.dirty = true;
            }
        } else if let Some(index) = step
            .strip_prefix("dialog:select=")
            .and_then(|s| s.parse().ok())
        {
            self.network_action(Action::Selected(index, false));
        } else if let Some(index) = step
            .strip_prefix("dialog:open=")
            .and_then(|s| s.parse().ok())
        {
            self.network_action(Action::Selected(index, true));
        } else if step == "toggle" {
            self.settings.set_bool(
                "SidebarShowNetwork",
                !self
                    .settings
                    .bool_value("SidebarShowNetwork")
                    .unwrap_or(true),
            );
            self.save_sidebar_settings();
            self.refresh_sidebar_shortcut();
            self.record_network_rows();
        } else if step == "group:toggle" {
            self.toggle_network_group();
            self.record_network_rows();
        } else if let Some(json) = step.strip_prefix("inject:") {
            let Ok(value) = oriel_core::json::from_str::<oriel_core::json::Value>(json) else {
                return;
            };
            let root = value["shortcuts"].as_str().map(PathBuf::from);
            let lxss = value["lxss"].as_str();
            if root.as_ref().is_some_and(|p| !fixture_path_allowed(p)) {
                return;
            }
            if lxss.is_some_and(|s| {
                !s.starts_with(r"Software\OrielFolderDevTest\")
                    || !s.ends_with(r"\Lxss")
                    || s.contains("..")
            }) {
                return;
            }
            fs::ensure_registered();
            if let Some(path) = lxss {
                oriel_fs::route::Registry::shared().register(
                    oriel_core::location::LocationKind::Wsl,
                    Arc::new(oriel_fs::wsl::Provider {
                        registry_path: path.into(),
                    }),
                );
            }
            self.network.root = root;
            self.refresh_network_shortcuts();
        }
        wake(&self.window_slot);
    }
    fn record_network_dialog(&self) {
        use oriel_core::json::json;
        let state = self.network.dialog.as_ref().map(|d| json!({"path":if fs::unc_server(Path::new(&d.path)).is_some() && !d.path.contains(':') {d.path.as_str()} else {""},"status":d.status_text(super::platform::strings()),"busy":d.busy,"rows":d.rows.iter().map(|r| json!({"name":r.label,"path":r.path,"server":r.server})).collect::<Vec<_>>() }));
        record(
            &self.diag,
            "network_dialog",
            &[("state", &json!(state).to_string())],
        );
    }
}
pub(super) fn dispatch() {
    for action in dialogs::take_network_actions() {
        with_app(|a| a.network_action(action));
    }
    with_app(App::poll_network);
    sync();
}
pub(super) fn sync() {
    let state = with_app(|a| {
        a.record_network_dialog();
        let d = a.network.dialog.as_mut()?;
        if !std::mem::take(&mut d.dirty) {
            return None;
        }
        let create = !std::mem::replace(&mut d.created, true);
        Some((
            a.hwnd,
            create,
            d.path.clone(),
            d.rows
                .iter()
                .map(|r| format!("▣  {}", r.label))
                .collect::<Vec<_>>(),
            d.selected,
            d.status_text(super::platform::strings()),
            d.busy,
        ))
    })
    .flatten();
    let Some((hwnd, create, path, rows, selected, status, busy)) = state else {
        if dialogs::is_network() && with_app(|a| a.network.dialog.is_none()).unwrap_or(true) {
            dialogs::close(true);
        }
        return;
    };
    let spec = dialogs::Spec {
        title: current(Key::NetworkBrowse).into(),
        primary: current(Key::Register),
        cancel_default: false,
        show_cancel: true,
        fields: vec![
            dialogs::Field {
                id: 242,
                label: current(Key::Text_network_11),
                kind: dialogs::Kind::Edit {
                    value: path.clone(),
                    secret: false,
                },
                row: 0,
                visible: true,
            },
            dialogs::Field {
                id: 243,
                label: current(Key::Text_network_12),
                kind: dialogs::Kind::List {
                    items: rows.clone(),
                    selected,
                },
                row: 1,
                visible: true,
            },
            dialogs::Field {
                id: 245,
                label: "",
                kind: dialogs::Kind::Label(current(Key::Text_network_13).into()),
                row: 9,
                visible: true,
            },
        ],
    };
    if create {
        if dialogs::show_network(hwnd, spec).is_err() {
            with_app(|a| a.network.dialog = None);
            return;
        }
        dialogs::network_placeholder();
    } else {
        dialogs::relocalize(&spec);
    }
    dialogs::set_value(242, &path);
    dialogs::network_list(&rows, selected);
    dialogs::status(&status, busy);
}

#[cfg(any(test, not(feature = "release")))]
fn fixture_path_allowed(path: &Path) -> bool {
    oriel_core::test_root::is_run_path(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixture_root_survives_the_m87_temporary_directory() {
        let repo = Path::new(oriel_core::test_root::ROOT);
        assert!(fixture_path_allowed(
            &repo.join("runs/cargo/m87-tmp/net/fixture")
        ));
        assert!(fixture_path_allowed(
            &repo.join("runs/cargo/m88-smoke/net/fixture")
        ));
        assert!(!fixture_path_allowed(&repo.join("runs-other/net/fixture")));
        assert!(!fixture_path_allowed(&repo.join("outside/fixture")));
        assert!(!fixture_path_allowed(&repo.join("build-sibling/fixture")));
        assert!(!fixture_path_allowed(Path::new(r"build\fixture")));
        assert!(!fixture_path_allowed(
            &repo.join(r"runs\cargo\m87-tmp\..\fixture")
        ));
    }
}
