//! Address command classification is lexical; existence and launches belong to a worker.
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddressCommand {
    pub kind: &'static str,
    pub file: String,
    pub params: String,
    pub cwd: Option<PathBuf>,
}

pub fn classify_address_command(input: &str, current: &Path) -> Option<AddressCommand> {
    let input = input.trim().trim_matches('"').trim();
    if input.is_empty()
        || input.chars().any(char::is_control)
        || oriel_core::location::parse_address(input).is_some()
        || oriel_core::location::VirtualLocation::parse(input).is_some()
    {
        return None;
    }
    let lower = input.to_lowercase();
    let real = current.is_absolute()
        && oriel_core::location::VirtualLocation::from_path(current).is_none()
        && !current.as_os_str().is_empty();
    let mut command = AddressCommand {
        kind: "word",
        file: input.into(),
        params: String::new(),
        cwd: real.then(|| current.to_owned()),
    };
    match lower.as_str() {
        "cmd" | "powershell" | "pwsh" | "wt" => {
            command.kind = "terminal";
            command.file = format!("{lower}.exe");
        }
        "control" | "control panel" => {
            command.kind = "control";
            command.file = "control.exe".into();
        }
        _ if lower.starts_with("ms-settings:") => {
            command.kind = "settings";
            command.cwd = None;
        }
        _ if lower.starts_with("shell:") => {
            // Existing shell folder routing continues to own known aliases.
            if known_shell_folder(&lower[6..]) {
                return None;
            }
            command.kind = "shell";
            command.file = "explorer.exe".into();
            command.params = input.into();
            command.cwd = None;
        }
        _ => {
            let shell = match lower.as_str() {
                "控制面板"
                | "控制台"
                | "제어판"
                | "コントロールパネル"
                | "systemsteuerung"
                | "panel de control"
                | "panneau de configuration"
                | "painel de controle"
                | "panel sterowania" => Some("shell:ControlPanelFolder"),
                "network" | "网络" | "網路" | "네트워크" | "ネットワーク" | "netzwerk" | "red"
                | "réseau" | "rede" | "sieć" => Some("shell:NetworkPlacesFolder"),
                _ => None,
            };
            if let Some(shell) = shell {
                command.kind = "shell";
                command.file = "explorer.exe".into();
                command.params = shell.into();
                command.cwd = None;
            } else if input.contains(['\\', '/', ':', '"'])
                || input.chars().any(char::is_whitespace)
                || matches!(input, "." | "..")
            {
                return None;
            }
        }
    }
    Some(command)
}

fn known_shell_folder(name: &str) -> bool {
    matches!(
        name,
        "desktop"
            | "documents"
            | "downloads"
            | "pictures"
            | "music"
            | "videos"
            | "personal"
            | "favorites"
            | "recent"
            | "startup"
            | "sendto"
            | "appdata"
            | "localappdata"
            | "profile"
            | "programfiles"
            | "programfilesx86"
            | "system"
            | "windows"
            | "fonts"
            | "templates"
            | "commonstartmenu"
            | "commonprograms"
            | "commonstartup"
            | "commondesktop"
            | "programs"
            | "startmenu"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    #[test]
    fn commands_do_not_capture_paths_known_aliases_or_virtual_locations() {
        let cwd = Path::new(r"D:\work");
        for word in ["cmd", "powershell", "pwsh", "wt"] {
            let command = classify_address_command(word, cwd).unwrap();
            assert_eq!(command.kind, "terminal");
            assert_eq!(command.file, format!("{word}.exe"));
            assert_eq!(command.cwd.as_deref(), Some(cwd));
        }
        for word in ["control", "control panel"] {
            assert_eq!(
                classify_address_command(word, cwd).unwrap().file,
                "control.exe"
            );
        }
        for word in [
            "home",
            "回收站",
            r"C:\cmd",
            r"..\cmd",
            "archive://D:\\a.zip",
            "sftp://user@host/a",
            "",
            "two words",
            "ftp://bad",
            "shell:Downloads",
            "D:relative",
        ] {
            assert!(classify_address_command(word, cwd).is_none(), "{word}");
        }
        let uri = classify_address_command("ms-settings:display", cwd).unwrap();
        assert_eq!(uri.file, "ms-settings:display");
        let shell = classify_address_command("shell:ControlPanelFolder", cwd).unwrap();
        assert_eq!(
            (shell.file.as_str(), shell.params.as_str()),
            ("explorer.exe", "shell:ControlPanelFolder")
        );
        assert_eq!(
            classify_address_command("notepad", cwd).unwrap().kind,
            "word"
        );
        assert_eq!(
            classify_address_command("cmd", Path::new("archive://D:\\a.zip"))
                .unwrap()
                .cwd,
            None
        );
    }
}
