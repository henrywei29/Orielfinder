use super::super::dialogs::{Field, Input, Kind, Spec, Value};
use oriel_core::connections::{AuthMethod, ConnectionInfo, FtpsMode, Protocol};
use oriel_fs::remote::{RemoteError, Secret};
pub(super) const PROTOCOL: u16 = 202;
pub(super) const HOST: u16 = 203;
pub(super) const PORT: u16 = 204;
pub(super) const USER: u16 = 205;
pub(super) const AUTH: u16 = 206;
pub(super) const PASSWORD: u16 = 207;
pub(super) const KEY: u16 = 208;
pub(super) const BROWSE: u16 = 209;
pub(super) const PASSPHRASE: u16 = 210;
pub(super) const PATH: u16 = 211;
pub(super) const NAME: u16 = 212;
pub(super) const SAVE: u16 = 213;
pub(super) const REMEMBER: u16 = 214;
pub(super) const OLD: u16 = 216;
pub(super) const NEW: u16 = 217;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Connect,
    Edit,
    Password,
    Delete,
}
pub(super) struct Form {
    pub info: ConnectionInfo,
    pub mode: Mode,
    pub password: Secret,
    pub passphrase: Secret,
    pub save: bool,
    pub remember: bool,
    pub busy: bool,
    pub error: String,
    pub trust: Option<RemoteError>,
    pub retry_listing: bool,
    pub rebuild: bool,
    pub dirty: bool,
}
impl Form {
    pub fn new(info: ConnectionInfo, mode: Mode) -> Self {
        Self {
            info,
            mode,
            password: Secret::default(),
            passphrase: Secret::default(),
            save: true,
            remember: false,
            busy: false,
            error: String::new(),
            trust: None,
            retry_listing: false,
            rebuild: true,
            dirty: true,
        }
    }
    pub fn set_credential(&mut self, secret: Secret) {
        if self.info.auth_method == AuthMethod::SshKey {
            self.passphrase = secret;
        } else {
            self.password = secret;
        }
        self.dirty = true;
    }
    pub fn protocol_index(&self) -> usize {
        match (self.info.protocol, self.info.ftps_mode) {
            (Protocol::Ftp, _) => 1,
            (Protocol::Ftps, FtpsMode::Explicit) => 2,
            (Protocol::Ftps, FtpsMode::Implicit) => 3,
            _ => 0,
        }
    }
    pub fn protocol(&mut self, index: usize) {
        (self.info.protocol, self.info.ftps_mode) = match index {
            1 => (Protocol::Ftp, FtpsMode::Explicit),
            2 => (Protocol::Ftps, FtpsMode::Explicit),
            3 => (Protocol::Ftps, FtpsMode::Implicit),
            _ => (Protocol::Sftp, FtpsMode::Explicit),
        };
        self.info.port = self.info.protocol.default_port(self.info.ftps_mode);
        if self.info.protocol != Protocol::Sftp {
            self.info.auth_method = AuthMethod::Password;
        }
        self.dirty = true;
    }
    pub fn read(&mut self, mut values: Input, changed: bool) {
        let old_protocol = self.protocol_index();
        let mut selected = old_protocol;
        if let Some(Value::Choice(i)) = values.remove(&PROTOCOL) {
            selected = i;
        }
        for (id, target) in [
            (HOST, &mut self.info.host),
            (USER, &mut self.info.username),
            (PATH, &mut self.info.remote_path),
            (NAME, &mut self.info.display_name),
        ] {
            if let Some(Value::Text(s)) = values.remove(&id) {
                *target = s;
            }
        }
        if let Some(Value::Text(s)) = values.remove(&KEY) {
            self.info.ssh_key_path = (!s.is_empty()).then_some(s);
        }
        if let Some(Value::Text(s)) = values.remove(&PORT) {
            self.info.port = s.parse().unwrap_or(0);
        }
        if let Some(Value::Choice(i)) = values.remove(&AUTH) {
            self.info.auth_method = if i == 1 {
                AuthMethod::SshKey
            } else {
                AuthMethod::Password
            };
        }
        if selected != old_protocol && changed {
            self.protocol(selected);
        }
        if self.info.protocol != Protocol::Sftp {
            self.info.auth_method = AuthMethod::Password;
        }
        if let Some(Value::Secret(s)) = values.remove(&PASSWORD) {
            self.password = s;
        }
        if let Some(Value::Secret(s)) = values.remove(&PASSPHRASE) {
            self.passphrase = s;
        }
        if let Some(Value::Check(b)) = values.remove(&SAVE) {
            self.save = b;
        }
        if let Some(Value::Check(b)) = values.remove(&REMEMBER) {
            self.remember = b;
        }
        self.dirty = true;
    }
    pub fn spec(&self) -> Spec {
        let text = |id, label, value: String, row, visible| Field {
            id,
            label,
            kind: Kind::Edit {
                value,
                secret: false,
            },
            row,
            visible,
        };
        let label = |id, label, value: String, row| Field {
            id,
            label,
            kind: Kind::Label(value),
            row,
            visible: true,
        };
        if let Some(RemoteError::FingerprintChanged { old, new, .. }) = &self.trust {
            let format_pin = |s: &str| {
                if s.len() == 64 {
                    format!("{}\r\n{}", &s[..32], &s[32..])
                } else {
                    s.into()
                }
            };
            return Spec {
                title: "服务器指纹已改变".into(),
                primary: "重新信任",
                cancel_default: true,
                show_cancel: true,
                fields: vec![
                    label(OLD, "原 SHA-256", format_pin(old), 0),
                    label(NEW, "新 SHA-256", format_pin(new), 2),
                ],
            };
        }
        if self.mode == Mode::Delete {
            return Spec {
                title: "删除连接".into(),
                primary: "删除",
                cancel_default: true,
                show_cancel: true,
                fields: vec![label(
                    NAME,
                    "",
                    format!("删除连接“{}”？保存的凭据也将删除。", self.info.name()),
                    0,
                )],
            };
        }
        if self.mode == Mode::Password {
            return Spec {
                title: format!("连接到 {}", self.info.name()),
                primary: "连接",
                cancel_default: false,
                show_cancel: true,
                fields: vec![
                    Field {
                        id: if self.info.auth_method == AuthMethod::SshKey {
                            PASSPHRASE
                        } else {
                            PASSWORD
                        },
                        label: if self.info.auth_method == AuthMethod::SshKey {
                            "密钥口令"
                        } else {
                            "密码"
                        },
                        kind: Kind::Edit {
                            value: String::new(),
                            secret: true,
                        },
                        row: 0,
                        visible: true,
                    },
                    Field {
                        id: REMEMBER,
                        label: "记住密码",
                        kind: Kind::Check(self.remember),
                        row: 1,
                        visible: true,
                    },
                ],
            };
        }
        let sftp = self.info.protocol == Protocol::Sftp;
        let key = sftp && self.info.auth_method == AuthMethod::SshKey;
        let fields = vec![
            Field {
                id: PROTOCOL,
                label: "协议",
                kind: Kind::Choice {
                    items: &["SFTP", "FTP", "FTPS 显式", "FTPS 隐式"],
                    selected: self.protocol_index(),
                },
                row: 0,
                visible: true,
            },
            text(HOST, "主机", self.info.host.clone(), 1, true),
            text(PORT, "端口", self.info.port.to_string(), 2, true),
            text(USER, "用户名", self.info.username.clone(), 3, true),
            Field {
                id: AUTH,
                label: "认证方式",
                kind: Kind::Choice {
                    items: &["密码", "SSH 密钥"],
                    selected: usize::from(key),
                },
                row: 4,
                visible: sftp,
            },
            Field {
                id: PASSWORD,
                label: "密码",
                kind: Kind::Edit {
                    value: String::new(),
                    secret: true,
                },
                row: 5,
                visible: !key,
            },
            text(
                KEY,
                "SSH 密钥",
                self.info.ssh_key_path.clone().unwrap_or_default(),
                6,
                key,
            ),
            Field {
                id: BROWSE,
                label: "",
                kind: Kind::Browse,
                row: 6,
                visible: key,
            },
            Field {
                id: PASSPHRASE,
                label: "密钥口令（可选）",
                kind: Kind::Edit {
                    value: String::new(),
                    secret: true,
                },
                row: 7,
                visible: key,
            },
            text(PATH, "远程路径", self.info.remote_path.clone(), 8, true),
            text(
                NAME,
                "显示名称（可选）",
                self.info.display_name.clone(),
                9,
                true,
            ),
            Field {
                id: SAVE,
                label: "保存连接",
                kind: Kind::Check(self.save),
                row: 10,
                visible: self.mode == Mode::Connect,
            },
            Field {
                id: REMEMBER,
                label: "记住密码",
                kind: Kind::Check(self.remember),
                row: 11,
                visible: self.mode == Mode::Connect,
            },
        ];
        Spec {
            title: if self.mode == Mode::Edit {
                "编辑连接"
            } else {
                "连接到服务器"
            }
            .into(),
            primary: if self.mode == Mode::Edit {
                "保存"
            } else {
                "连接"
            },
            cancel_default: false,
            show_cancel: true,
            fields,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dialog_ports_host_and_remember_defaults() {
        let mut form = Form::new(ConnectionInfo::default(), Mode::Connect);
        assert!(form.save);
        assert!(!form.remember);
        assert_eq!(form.info.validate(), Err("主机不能为空"));
        for (choice, port) in [(0, 22), (1, 21), (2, 21), (3, 990)] {
            form.protocol(choice);
            assert_eq!(form.info.port, port);
        }
        form.mode = Mode::Password;
        assert!(!form.remember);
        form.mode = Mode::Delete;
        assert!(form.spec().cancel_default);
    }
}
