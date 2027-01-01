use super::*;
use crate::window::dialogs::{self, Action, Field, Input, Kind, Spec, Value};
use std::cell::RefCell;

const PROGRAM: u16 = 208;
pub(in crate::window) const ARGUMENTS: u16 = 261;

struct Form {
    no: registry::WindowNo,
    path: Option<PathBuf>,
}

thread_local! {
    static FORM: RefCell<Option<Form>> = const { RefCell::new(None) };
}

pub(in crate::window) fn active() -> bool {
    FORM.with_borrow(Option::is_some)
}

fn spec(path: Option<&std::path::Path>, args: String) -> Spec {
    let s = language::strings();
    Spec {
        title: s.t(Key::Downloader_AddProgram).trim_end_matches('…').into(),
        primary: s.t(Key::OK),
        cancel_default: false,
        show_cancel: true,
        fields: vec![
            Field {
                id: PROGRAM,
                label: s.t(Key::Downloader_Executable),
                visible: true,
                row: 0,
                kind: Kind::ReadOnly(path.map_or_else(String::new, |p| p.display().to_string())),
            },
            Field {
                id: 209,
                label: "",
                visible: true,
                row: 0,
                kind: Kind::Browse,
            },
            Field {
                id: ARGUMENTS,
                label: s.t(Key::Downloader_Arguments),
                visible: true,
                row: 1,
                kind: Kind::Multiline(args),
            },
        ],
    }
}

fn validated(path: Option<&std::path::Path>, args: &str) -> std::result::Result<Custom, Key> {
    let path = path.ok_or(Key::Downloader_ChooseExe)?;
    Custom::new(path.to_owned(), "{url}").map_err(|_| Key::Downloader_ChooseExe)?;
    Custom::new(path.to_owned(), args).map_err(|_| Key::Downloader_ArgumentError)
}

impl Form {
    fn validate(&self, input: &Input) -> Option<Custom> {
        let args = match input.get(&ARGUMENTS) {
            Some(Value::Text(args)) => args,
            _ => "",
        };
        let result = validated(self.path.as_deref(), args);
        let s = language::strings();
        dialogs::validate_form(
            result.is_ok(),
            result.as_ref().err().map_or("", |key| s.t(*key)),
        );
        result.ok()
    }
}

pub(in crate::window) fn open(owner: HWND, path: Option<PathBuf>) {
    if dialogs::hwnd().is_some() {
        return;
    }
    let Some(no) = with(|s| s.no) else { return };
    let args = if path.is_none() { "{url}" } else { "" };
    let form = Form { no, path };
    let dialog = spec(form.path.as_deref(), args.into());
    // Disable OK before the first visible paint and focus notification.
    if dialogs::show_connect(owner, dialog, &|| {
        form.validate(&dialogs::input());
    })
    .is_ok()
    {
        FORM.set(Some(form));
    }
}

pub(in crate::window) fn receive() {
    for action in dialogs::drain_actions() {
        let Some(mut form) = FORM.take() else { return };
        match action {
            Action::Cancel => {
                dialogs::close(true);
                return;
            }
            Action::Submit(input) => {
                if let Some(custom) = form.validate(&input) {
                    dialogs::close(true);
                    post(form.no, Reply::Custom(custom));
                    return;
                }
            }
            Action::Changed(input) => {
                form.validate(&input);
            }
            Action::Browse => {
                let Some(owner) = dialogs::hwnd() else { return };
                let label = language::strings().t(Key::Downloader_Executable);
                // The picker pumps messages. Leave the current form installed
                // so an owner close can invalidate it while the picker is open.
                FORM.set(Some(form));
                let chosen = oriel_shell::fileops::pick_file(owner, label, "*.exe");
                let Some(restored) = FORM.take() else { return };
                form = restored;
                if let Ok(Some(path)) = chosen {
                    FORM.set(Some(form));
                    dialogs::set_value(PROGRAM, &path.to_string_lossy());
                    let Some(restored) = FORM.take() else { return };
                    form = restored;
                    form.path = Some(path);
                }
                form.validate(&dialogs::input());
            }
            Action::Selected(..) => {}
        }
        FORM.set(Some(form));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    #[ignore = "Real dialog on a hidden desktop; writes BMPs to ORIEL_DOWNLOAD_SHOTS"]
    fn external_program_window_images_and_tab_order() {
        use crate::window::downloads::link::tests::{picture, use_app_control_styles};
        use windows::Win32::UI::{
            Input::KeyboardAndMouse::IsWindowEnabled, WindowsAndMessaging::*,
        };

        let dir = PathBuf::from(std::env::var_os("ORIEL_DOWNLOAD_SHOTS").unwrap());
        std::fs::create_dir_all(&dir).unwrap();
        for lang in ["zh-Hans", "de"] {
            for dark in [false, true] {
                let dir = dir.clone();
                dialogs::with_hidden_desktop(move || {
                    use_app_control_styles(dark);
                    let mut settings = Settings::default();
                    settings.set_string("Language", lang);
                    language::initialize(&settings);
                    let theme = if dark {
                        crate::theme::Palette::dark(None)
                    } else {
                        crate::theme::Palette::light(None)
                    };
                    crate::theme::apply(theme, 1);
                    dialogs::with_owner(|owner| {
                        let form = Form {
                            no: 1,
                            path: Some(r"D:\Apps\Manager.exe".into()),
                        };
                        let dialog = spec(form.path.as_deref(), "--queue".into());
                        dialogs::show_connect(owner, dialog, &|| {
                            assert!(form.validate(&dialogs::input()).is_none());
                        })
                        .unwrap();
                        let hwnd = dialogs::hwnd().unwrap();
                        // SAFETY: These native controls belong to this hidden dialog and thread.
                        let (args, ok) = unsafe {
                            let args = GetDlgItem(hwnd, ARGUMENTS.into()).unwrap();
                            let ok = GetDlgItem(hwnd, dialogs::OK.into()).unwrap();
                            assert!(!IsWindowEnabled(ok).as_bool());
                            assert_eq!(
                                GetNextDlgTabItem(hwnd, GetDlgItem(hwnd, 209).unwrap(), false)
                                    .unwrap(),
                                args
                            );
                            (args, ok)
                        };
                        let theme_name = if dark { "dark" } else { "light" };
                        let save = |state| {
                            std::fs::write(
                                dir.join(format!("{lang}-{theme_name}-add-{state}.bmp")),
                                picture(hwnd),
                            )
                            .unwrap();
                        };
                        save("invalid");
                        dialogs::set_value(ARGUMENTS, "{url}\r\n--queue");
                        assert!(form.validate(&dialogs::input()).is_some());
                        // SAFETY: Same hidden dialog after validation enables OK.
                        unsafe {
                            assert!(IsWindowEnabled(ok).as_bool());
                            assert_eq!(GetNextDlgTabItem(hwnd, args, false).unwrap(), ok);
                        }
                        save("ready");
                        dialogs::close(false);
                    });
                })
                .unwrap();
            }
        }
    }

    #[test]
    fn custom_program_requires_an_executable_and_a_url_argument() {
        let exe = Path::new(r"D:\Apps\Manager.exe");
        assert_eq!(
            validated(None, "{url}").err(),
            Some(Key::Downloader_ChooseExe)
        );
        assert_eq!(
            validated(Some(Path::new(r"D:\Apps\Manager.cmd")), "{url}").err(),
            Some(Key::Downloader_ChooseExe)
        );
        assert_eq!(
            validated(Some(exe), "--queue").err(),
            Some(Key::Downloader_ArgumentError)
        );
        assert_eq!(
            validated(Some(exe), "--queue\r\n{url}")
                .unwrap()
                .arguments(),
            ["--queue", "{url}"]
        );
    }
}
