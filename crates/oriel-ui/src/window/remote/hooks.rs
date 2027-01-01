use super::*;
use oriel_core::json::{self, json};
use oriel_fs::remote::Secret;

thread_local! {
    // (choose ConnectServer, delay from the first visible menu notification)
    pub(in crate::window) static TEST_MENU: std::cell::Cell<Option<(bool, u32)>> = const { std::cell::Cell::new(None) };
}

// The native menu pumps messages, so release the App borrow before tracking.
pub(in crate::window) fn run_pending_test(hwnd: HWND) {
    if TEST_MENU.get().is_none() {
        return;
    }
    if let Some(menu) = with_app(|a| a.remote_popup(None, [40, 120])).flatten() {
        client::show_menu(hwnd, menu, std::time::Instant::now());
    }
    TEST_MENU.set(None);
}

impl App {
    pub(in crate::window) fn test_remote_step(&mut self, step: &str) {
        if let Some((action, delay)) = step.strip_prefix("menu:").and_then(|s| s.split_once('=')) {
            if let ("connect" | "dismiss", Ok(ms)) = (action, delay.parse()) {
                TEST_MENU.set(Some((action == "connect", ms)));
            }
            return;
        }
        self.start_remote();
        if self.test_remote_operation(step) {
            return;
        }
        if step == "state" {
            let dialog = self.remote.form.as_ref().map(|f| {
                json!({"mode": format!("{:?}", f.mode), "busy": f.busy,
                "connection": f.info.to_json(), "save": f.save, "remember": f.remember,
                "error": f.error, "trust": f.trust.as_ref().map(RemoteError::key)})
            });
            record(
                &self.diag,
                "remote_state",
                &[
                    (
                        "connections",
                        &json!(self
                            .remote
                            .rows
                            .iter()
                            .map(ConnectionInfo::to_json)
                            .collect::<Vec<_>>())
                        .to_string(),
                    ),
                    ("active", &json!(self.remote.active).to_string()),
                    (
                        "location",
                        &self.win.active().navigation.current.to_string_lossy(),
                    ),
                    (
                        "last_error",
                        self.remote.last_error.as_ref().map_or("", RemoteError::key),
                    ),
                    ("dialog", &json!(dialog).to_string()),
                    (
                        "propertiesOpen",
                        &self.remote.properties.is_some().to_string(),
                    ),
                ],
            );
        } else if let Some(json) = step.strip_prefix("connect:") {
            let info = json::from_str::<json::Value>(json)
                .ok()
                .and_then(|v| ConnectionInfo::from_json(&v).ok());
            if let Some(info) = info {
                if self.remote.form.is_none() {
                    self.remote_new(Some(info));
                    self.remote_env_secret();
                    self.remote_submit();
                }
            } else {
                self.remote_error(RemoteError::InvalidInput);
            }
        } else if step == "dialog:open" {
            self.remote_new(None);
        } else if step == "dialog:ok" {
            if self.remote.properties.is_some() {
                self.remote_action(Action::Submit(Default::default()));
            } else {
                self.remote_env_secret();
                self.remote_submit();
            }
        } else if step == "dialog:cancel" {
            self.remote_action(Action::Cancel);
        } else if step == "trust:accept" {
            self.remote_trust(true);
        } else if step == "trust:reject" {
            self.remote_trust(false);
        } else if let Some((field, value)) =
            step.strip_prefix("dialog:").and_then(|s| s.split_once('='))
        {
            // Dev hooks never accept credentials in their command line or event stream.
            if ["password", "passphrase", "secret", "credential"]
                .iter()
                .any(|s| field.to_ascii_lowercase().contains(s))
            {
                self.remote_error(RemoteError::InvalidInput);
                return;
            }
            if self.remote.form.is_none() {
                self.remote_new(None);
            }
            let Some(form) = self.remote.form.as_mut().filter(|f| !f.busy) else {
                return;
            };
            match field {
                "host" => form.info.host = value.into(),
                "port" => form.info.port = value.parse().unwrap_or(0),
                "username" | "user" => form.info.username = value.into(),
                "displayName" | "name" => form.info.display_name = value.into(),
                "remotePath" | "path" => form.info.remote_path = value.into(),
                "sshKeyPath" | "key" => form.info.ssh_key_path = Some(value.into()),
                "protocol" => form.protocol(match value.to_ascii_lowercase().as_str() {
                    "ftp" => 1,
                    "ftps" | "ftps_explicit" | "ftps-explicit" => 2,
                    "ftps_implicit" | "ftps-implicit" => 3,
                    _ => 0,
                }),
                "auth" | "authMethod" => {
                    form.info.auth_method =
                        if value.eq_ignore_ascii_case("sshkey") || value == "key" {
                            AuthMethod::SshKey
                        } else {
                            AuthMethod::Password
                        }
                }
                "save" | "saveConnection" => form.save = matches!(value, "1" | "true"),
                "remember" => form.remember = matches!(value, "1" | "true"),
                _ => {
                    form.error = "未知对话框字段".into();
                }
            }
            form.dirty = true;
        }
        wake(self.hwnd);
    }
    fn remote_env_secret(&mut self) {
        if let Some(form) = &mut self.remote.form {
            if let Ok(secret) = std::env::var("ORIEL_TEST_REMOTE_SECRET") {
                form.password = Secret::new(secret);
            }
            if let Ok(secret) = std::env::var("ORIEL_TEST_REMOTE_PASSPHRASE") {
                form.passphrase = Secret::new(secret);
            }
        }
    }
    /// JSON stays one CLI token. Raw input is never logged; only validated paths
    /// below the test workspace or an already-connected remote endpoint are used.
    fn test_remote_operation(&mut self, step: &str) -> bool {
        let Some((verb, input)) = step.split_once(':') else {
            return false;
        };
        if !matches!(
            verb,
            "copy" | "move" | "drop" | "properties" | "delete" | "newfolder" | "rename"
        ) {
            return false;
        }
        let Ok(value) = json::from_str::<json::Value>(input) else {
            self.remote_error(RemoteError::InvalidInput);
            return true;
        };
        let safe = |p: &Path| {
            if let Some(l) = VirtualLocation::from_path(p) {
                return l.remote_path().is_some()
                    && !l.inner().split('/').any(|p| matches!(p, "." | ".."))
                    && self
                        .remote
                        .client
                        .as_ref()
                        .is_some_and(|c| c.service.table.get(&l.identity()).is_some());
            }
            oriel_core::test_root::is_test_path(p)
        };
        let path = |key: &str| value[key].as_str().map(PathBuf::from).filter(|p| safe(p));
        let paths = || {
            value
                .get("sources")
                .or_else(|| value.get("paths"))
                .and_then(|v| v.as_array())
                .and_then(|a| {
                    a.iter()
                        .map(|v| v.as_str().map(PathBuf::from).filter(|p| safe(p)))
                        .collect::<Option<Vec<_>>>()
                })
                .filter(|v| !v.is_empty())
        };
        use oriel_ops::jobs::JobSpec;
        let spec = match verb {
            "copy" | "move" => paths().zip(path("dest")).map(|(sources, dest)| {
                if verb == "move" {
                    JobSpec::Move { sources, dest }
                } else {
                    JobSpec::Copy { sources, dest }
                }
            }),
            "newfolder" => path("parent")
                .zip(value["name"].as_str())
                .map(|(parent, name)| JobSpec::NewFolder {
                    parent,
                    base_name: name.into(),
                }),
            "rename" => path("source")
                .zip(value["name"].as_str())
                .map(|(source, name)| JobSpec::Rename {
                    source,
                    new_name: name.into(),
                }),
            "drop" => {
                if let Some((paths, dest)) = paths().zip(path("dest")) {
                    self.with_pane(|p, ctx| p.test_remote_drop(ctx, paths, dest));
                }
                return true;
            }
            "delete" => {
                if let Some(paths) = paths() {
                    self.with_pane(|p, ctx| p.test_remote_delete(ctx, &paths));
                }
                return true;
            }
            "properties" => {
                if let Some(path) = path("path") {
                    let m = &self.win.active().model;
                    let entry = m.indices.iter().find_map(|id| {
                        (m.path_of(*id).as_ref() == Some(&path))
                            .then(|| m.entry(*id))
                            .flatten()
                    });
                    let (dir, size, modified) =
                        entry.map_or((true, 0, 0), |e| (e.is_dir(), e.size, e.modified));
                    let link = entry.is_some_and(|e| e.is_reparse_point());
                    self.show_remote_properties(path, dir, link, size, modified);
                }
                wake(self.hwnd);
                return true;
            }
            _ => None,
        };
        if let Some(spec) = spec {
            self.with_pane(|p, ctx| p.start_job(ctx, spec));
        } else {
            self.remote_error(RemoteError::InvalidInput);
        }
        true
    }
}
