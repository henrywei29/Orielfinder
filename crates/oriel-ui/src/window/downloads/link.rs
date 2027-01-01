//! The native modal belongs to the invoking window. Resolve drives and known
//! folders off-thread, then post back without retaining the App borrow.
use super::{
    direct::{Action, Command},
    dispatch, hub, language, platform, Message, UPDATE,
};
use crate::window::dialogs::{self, Field, Kind, Spec, Value};
use crate::window::registry::WindowNo;
use oriel_core::catalogue::Key;
use oriel_downloader::Request;
use oriel_downloads::Rules;
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::IsWindow};

pub(in crate::window) const LINKS: u16 = 260;
const FOLDER: u16 = 208;

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|s| !s.is_empty())
}

fn edit_lines(text: &str) -> String {
    lines(text).collect::<Vec<_>>().join("\r\n")
}

fn validate(text: &str, replacing: bool) -> Result<usize, Key> {
    let mut count = 0;
    for url in lines(text) {
        if oriel_shell::fetch::host(url).is_err() {
            return Err(Key::Downloader_Invalid);
        }
        count += 1;
    }
    if replacing && count > 1 {
        return Err(Key::Downloader_Single);
    }
    Ok(count)
}

pub(super) fn real_folder(path: &Path) -> bool {
    path.is_absolute()
        && oriel_core::location::VirtualLocation::from_path(path).is_none()
        && !oriel_core::settings::is_network_folder(path)
}

fn next_id() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let last = LAST
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |previous| {
            Some(now.max(previous.wrapping_add(1)))
        })
        .unwrap_or_default();
    now.max(last.wrapping_add(1))
}

struct Form {
    base: PathBuf,
    chosen: Option<PathBuf>,
    rules: Rules,
    /// The task whose expired link is being replaced.
    replace: Option<u64>,
}

impl Form {
    fn new(base: PathBuf, rules: Rules, replace: Option<u64>) -> Self {
        Self {
            base,
            chosen: None,
            rules,
            replace,
        }
    }

    fn destination(&self, url: &str) -> &Path {
        if self.replace.is_some() {
            return &self.base;
        }
        self.chosen
            .as_deref()
            .or_else(|| {
                let host = oriel_shell::fetch::host(url).ok()?;
                self.rules
                    .matching(&host)?
                    .folders()
                    .first()
                    .map(PathBuf::as_path)
                    .filter(|path| real_folder(path))
            })
            .unwrap_or(&self.base)
    }

    fn requests(&self, text: &str) -> Vec<Request> {
        lines(text)
            .map(|url| Request {
                id: next_id(),
                url: url.into(),
                folder: self.destination(url).to_owned(),
                ..Default::default()
            })
            .collect()
    }

    fn spec(&self, text: &str) -> Spec {
        let s = language::strings();
        let folder = self.destination(lines(text).next().unwrap_or_default());
        Spec {
            title: s.t(Key::Downloader_Link).into(),
            primary: s.t(Key::Settings_UpdateDownload),
            cancel_default: false,
            show_cancel: true,
            fields: vec![
                Field {
                    id: LINKS,
                    label: s.t(Key::Disk_Link),
                    visible: true,
                    row: 0,
                    kind: Kind::Edit {
                        value: edit_lines(text),
                        secret: false,
                    },
                },
                Field {
                    id: FOLDER,
                    label: s.t(Key::Text_FileFolder),
                    visible: true,
                    row: 1,
                    kind: Kind::ReadOnly(folder.display().to_string()),
                },
                Field {
                    id: 209,
                    label: "",
                    visible: self.replace.is_none(),
                    row: 1,
                    kind: Kind::Browse,
                },
            ],
        }
    }

    fn update(&self, text: &str) -> bool {
        let result = validate(text, self.replace.is_some());
        let folder = self.destination(lines(text).next().unwrap_or_default());
        let valid = matches!(result, Ok(n) if n > 0) && folder.is_absolute();
        let error = result
            .err()
            .or_else(|| (!folder.is_absolute()).then_some(Key::Downloads_Missing));
        dialogs::link_state(
            valid,
            text.lines().count(),
            error.map_or("", |key| language::strings().t(key)),
            &folder.to_string_lossy(),
        );
        valid
    }
}

struct Pending {
    hwnd: HWND,
    text: String,
    form: mpsc::Receiver<Form>,
}

thread_local! {
    static PENDING: RefCell<Option<Pending>> = const { RefCell::new(None) };
    static FORM: RefCell<Option<Form>> = const { RefCell::new(None) };
    static CONFIRMING: Cell<bool> = const { Cell::new(false) };
    static SWITCH: Cell<Option<(u64, (WindowNo, isize))>> = const { Cell::new(None) };
}

/// The answer goes to the window that asked. Once that window is gone, nobody waits.
fn waiting_for_folder() -> bool {
    PENDING.with_borrow_mut(|pending| {
        // SAFETY: a query on a handle that may already be invalid.
        pending.take_if(|p| !unsafe { IsWindow(p.hwnd) }.as_bool());
        pending.is_some()
    })
}

pub(crate) fn open_link(hwnd: HWND, text: String, folder: PathBuf) {
    open(hwnd, text, folder, None);
}

pub(crate) fn transfer(hwnd: HWND, id: u64, action: Action, folder: PathBuf) {
    match action {
        Action::Replace => open(hwnd, String::new(), folder, Some(id)),
        // The caller still borrows the App, and a message box runs its own loop.
        Action::Restart => {
            let _ = platform::post_params(hwnd, UPDATE, Message::Restart as usize, id as isize);
        }
        Action::ConfirmComplete => dispatch(Command::ConfirmComplete(id)),
        Action::UseBuiltIn => {
            let target = hub::with_settings_targets(|targets| {
                targets
                    .into_iter()
                    .find(|&(_, handle)| handle == hwnd.0 as isize)
            });
            if let Some(target) = target {
                dispatch(Command::UseBuiltIn(id, target, false));
            }
        }
        _ => dispatch(Command::Control(id, action)),
    }
}

fn open(hwnd: HWND, text: String, folder: PathBuf, replace: Option<u64>) {
    if !hub::is_owner() {
        let _ = platform::post_params(
            hwnd,
            UPDATE,
            Message::Attention as usize,
            super::Alert::Attention as isize,
        );
        return;
    }
    if dialogs::hwnd().is_some() || waiting_for_folder() {
        return;
    }
    let Some(shared) = hub::shared() else { return };
    let (tx, form) = mpsc::channel();
    let raw = hwnd.0 as isize;
    let started = std::thread::Builder::new()
        .name("download-folder".into())
        .spawn(move || {
            let folder = if replace.is_some() || real_folder(&folder) {
                folder
            } else {
                super::folder(&shared.paths).unwrap_or_default()
            };
            let settings = shared.store.snapshot();
            let rules = super::Config::enabled(&settings)
                .map(|c| c.rules)
                .unwrap_or_default();
            if tx.send(Form::new(folder, rules, replace)).is_ok() {
                post(HWND(raw as _));
            }
        });
    if started.is_ok() {
        PENDING.set(Some(Pending { hwnd, text, form }));
    }
}

pub(in crate::window) fn post(hwnd: HWND) {
    let _ = platform::post_with(hwnd, UPDATE, Message::Link as usize);
}

pub(in crate::window) fn active() -> bool {
    FORM.with_borrow(Option::is_some) || SWITCH.get().is_some()
}

pub(super) fn receive() {
    if let Some((id, owner)) = SWITCH.get() {
        for action in dialogs::drain_actions() {
            let confirmed = matches!(action, dialogs::Action::Submit(_));
            if confirmed || matches!(action, dialogs::Action::Cancel) {
                SWITCH.set(None);
                dialogs::close(true);
                if confirmed {
                    dispatch(Command::UseBuiltIn(id, owner, true));
                }
                break;
            }
        }
        return;
    }
    if let Some(pending) = PENDING.take() {
        let Ok(form) = pending.form.try_recv() else {
            PENDING.set(Some(pending));
            return;
        };
        if dialogs::hwnd().is_none()
            && dialogs::show(pending.hwnd, form.spec(&pending.text)).is_ok()
        {
            form.update(&pending.text);
            FORM.set(Some(form));
        }
        return;
    }
    for action in dialogs::drain_actions() {
        let Some(form) = FORM.take() else { break };
        FORM.set(handle(form, action));
    }
}

pub(super) fn confirm_switch(id: u64) {
    let Some((no, owner)) = crate::window::with_app(|app| (app.no, app.hwnd)) else {
        return;
    };
    if dialogs::hwnd().is_some() {
        return;
    }
    let rows = super::direct::rows();
    let Some(row) = rows
        .iter()
        .find(|row| row.id == id && row.backend != "OrielFolder")
    else {
        return;
    };
    let s = language::strings();
    let spec = Spec {
        title: s.t(Key::Downloader_UseBuiltIn).into(),
        primary: s.t(Key::Downloader_UseBuiltIn),
        cancel_default: true,
        show_cancel: true,
        fields: vec![Field {
            id: 204,
            label: "",
            visible: true,
            row: 0,
            kind: Kind::Label(s.fmt(Key::Downloader_SwitchWarning, &[&row.backend])),
        }],
    };
    if dialogs::show(owner, spec).is_ok() {
        SWITCH.set(Some((id, (no, owner.0 as isize))));
    }
}

/// Returns the form while the window stays open.
fn handle(mut form: Form, action: dialogs::Action) -> Option<Form> {
    match action {
        dialogs::Action::Cancel => {
            dialogs::close(true);
            return None;
        }
        dialogs::Action::Browse => {
            let picked = dialogs::hwnd().map(oriel_shell::fileops::pick_folder_from_desktop);
            if let Some(Ok(Some(folder))) = picked {
                form.chosen = Some(folder);
            }
            if let Some(Value::Text(text)) = dialogs::input().get(&LINKS) {
                form.update(text);
            }
        }
        dialogs::Action::Changed(input) => {
            if let Some(Value::Text(text)) = input.get(&LINKS) {
                form.update(text);
            }
        }
        dialogs::Action::Submit(input) => {
            if let Some(Value::Text(text)) = input.get(&LINKS) {
                if form.update(text) {
                    dispatch(match form.replace {
                        Some(id) => Command::Replace(id, text.trim().to_owned()),
                        None => Command::Submit(form.requests(text)),
                    });
                    dialogs::close(true);
                    return None;
                }
            }
        }
        _ => {}
    }
    Some(form)
}

/// The stored link still works, so the user only has to agree to start over.
pub(super) fn confirm_restart(id: u64) {
    use windows::{core::HSTRING, Win32::UI::WindowsAndMessaging::*};
    // The message box keeps handling messages, so a double click arrives here again.
    if CONFIRMING.get() {
        return;
    }
    let Some(owner) = crate::window::with_app(|app| app.hwnd) else {
        return;
    };
    CONFIRMING.set(true);
    let s = language::strings();
    // SAFETY: no App borrow is held on this thread. Both strings outlive the call.
    let answer = unsafe {
        MessageBoxW(
            owner,
            &HSTRING::from(s.t(Key::Downloader_Changed)),
            &HSTRING::from(s.t(Key::Downloader_Link)),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
        )
    };
    CONFIRMING.set(false);
    if answer == IDYES {
        dispatch(Command::Control(id, Action::Restart));
    }
}

#[cfg(test)]
pub(in crate::window) mod tests {
    use super::*;
    use oriel_downloads::Rule;

    /// Shows the real window on a desktop of its own: nothing appears on the user's
    /// screen and the keyboard focus stays where it is.
    fn with_window(
        form: impl FnOnce() -> Form + Send + 'static,
        text: String,
        check: impl FnOnce(HWND, &Form) + Send + 'static,
    ) {
        dialogs::with_hidden_desktop(move || {
            dialogs::with_owner(|owner| {
                let form = form();
                dialogs::show(owner, form.spec(&text)).unwrap();
                form.update(&text);
                check(dialogs::hwnd().unwrap(), &form);
                dialogs::close(false);
            });
        })
        .unwrap();
    }

    fn new_form() -> Form {
        Form::new(r"D:\Inbox".into(), Rules::default(), None)
    }

    #[test]
    fn downloader_native_link_edit_validation_and_tab_order() {
        use windows::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};
        with_window(new_form, String::new(), |hwnd, form| {
            // SAFETY: These children are owned by this test's modal on this STA.
            unsafe {
                let ok = GetDlgItem(hwnd, dialogs::OK.into()).unwrap();
                let edit = GetDlgItem(hwnd, LINKS.into()).unwrap();
                assert!(!form.update(&url("ftp", "portal.test")));
                assert!(!IsWindowEnabled(ok).as_bool());
                let batch = format!(
                    "{}\r\n{}",
                    url("https", "portal.test"),
                    url("http", "images.test")
                );
                dialogs::set_value(LINKS, &batch);
                assert!(form.update(&batch));
                assert!(IsWindowEnabled(ok).as_bool());
                assert_eq!(
                    GetNextDlgTabItem(hwnd, edit, false).unwrap(),
                    GetDlgItem(hwnd, FOLDER.into()).unwrap()
                );
                assert!(
                    matches!(dialogs::input().get(&LINKS), Some(Value::Text(value)) if value == &batch)
                );
            }
        });
    }

    #[test]
    fn downloader_link_edit_scrolls_only_when_rows_do_not_fit() {
        use windows::Win32::UI::WindowsAndMessaging::*;
        with_window(new_form, String::new(), |hwnd, form| {
            for (rows, scrolls) in [(1, false), (3, false), (4, true), (2, false)] {
                let text = vec![url("https", "portal.test"); rows].join("\r\n");
                dialogs::set_value(LINKS, &text);
                form.update(&text);
                // SAFETY: a style query on this thread's own child window.
                let style = unsafe {
                    GetWindowLongW(GetDlgItem(hwnd, LINKS.into()).unwrap(), GWL_STYLE) as u32
                };
                assert_eq!(style & WS_VSCROLL.0 != 0, scrolls, "{rows} rows");
            }
        });
    }

    #[test]
    #[ignore = "Writes pictures of the real window to ORIEL_LINK_SHOTS"]
    fn downloader_link_window_images() {
        let dir = PathBuf::from(std::env::var_os("ORIEL_LINK_SHOTS").unwrap());
        std::fs::create_dir_all(&dir).unwrap();
        for lang in ["zh-Hans", "de"] {
            for dark in [false, true] {
                for state in ["normal", "invalid", "multi", "many", "replace"] {
                    let link = url("https", "portal.test");
                    let text = match state {
                        "invalid" => url("ftp", "portal.test"),
                        "multi" => vec![link; 3].join("\r\n"),
                        "many" => vec![link; 9].join("\r\n"),
                        _ => link,
                    };
                    let theme = if dark { "dark" } else { "light" };
                    let path = dir.join(format!("{lang}-{theme}-{state}.bmp"));
                    let form = move || {
                        use_app_control_styles(dark);
                        let mut settings = oriel_core::settings::Settings::default();
                        settings.set_string("Language", lang);
                        language::initialize(&settings);
                        crate::theme::apply(
                            if dark {
                                crate::theme::Palette::dark(None)
                            } else {
                                crate::theme::Palette::light(None)
                            },
                            1,
                        );
                        let mut form = new_form();
                        form.replace = (state == "replace").then_some(1);
                        form
                    };
                    with_window(form, text, move |hwnd, _| {
                        std::fs::write(path, picture(hwnd)).unwrap();
                    });
                }
            }
        }
    }

    /// The program gets its button style from its manifest and its dark scroll bars
    /// after the first frame. A test program has neither.
    pub(in crate::window) fn use_app_control_styles(dark: bool) {
        /// ACTCTXW: only the manifest path is given.
        #[repr(C)]
        struct ManifestContext {
            size: u32,
            flags: u32,
            source: *const u16,
            processor_and_language: [u16; 2],
            unused: [usize; 4],
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn CreateActCtxW(context: *const ManifestContext) -> isize;
            fn ActivateActCtx(context: isize, cookie: *mut usize) -> i32;
        }
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            r"\..\oriel-app\app.manifest",
            "\0"
        );
        let path: Vec<u16> = path.encode_utf16().collect();
        let context = ManifestContext {
            size: size_of::<ManifestContext>() as u32,
            flags: 0,
            source: path.as_ptr(),
            processor_and_language: [0; 2],
            unused: [0; 4],
        };
        let mut cookie = 0;
        // SAFETY: the path outlives the call. The context stays active until this
        // thread ends, right after its one picture.
        unsafe {
            let handle = CreateActCtxW(&context);
            assert_ne!(handle, -1, "{}", std::io::Error::last_os_error());
            assert_ne!(ActivateActCtx(handle, &mut cookie), 0);
        }
        oriel_shell::dark_mode::set_app(dark, false);
    }

    /// The window with its frame, as a 32-bit BMP file.
    pub(in crate::window) fn picture(hwnd: HWND) -> Vec<u8> {
        use windows::Win32::{
            Foundation::RECT,
            Graphics::Gdi::*,
            UI::WindowsAndMessaging::{GetWindowRect, PW_RENDERFULLCONTENT},
        };
        #[link(name = "user32")]
        extern "system" {
            fn PrintWindow(hwnd: HWND, dc: HDC, flags: u32) -> windows::Win32::Foundation::BOOL;
        }
        // SAFETY: GDI objects are created, used and released on this thread. The pixel
        // buffer has the size that the header states.
        unsafe {
            let _ = RedrawWindow(
                hwnd,
                None,
                HRGN::default(),
                RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW | RDW_ALLCHILDREN,
            );
            let mut rect = RECT::default();
            GetWindowRect(hwnd, &mut rect).unwrap();
            let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
            let screen = GetDC(HWND::default());
            let dc = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, width, height);
            let previous = SelectObject(dc, bitmap);
            assert!(PrintWindow(hwnd, dc, PW_RENDERFULLCONTENT).as_bool());
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: height,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut pixels = vec![0u8; (width * height * 4) as usize];
            SelectObject(dc, previous);
            GetDIBits(
                dc,
                bitmap,
                0,
                height as u32,
                Some(pixels.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            );
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(dc);
            ReleaseDC(HWND::default(), screen);
            let mut file = b"BM".to_vec();
            for field in [
                54 + pixels.len() as u32,
                0,
                54,
                40,
                width as u32,
                height as u32,
            ] {
                file.extend(field.to_le_bytes());
            }
            file.extend(1u16.to_le_bytes());
            file.extend(32u16.to_le_bytes());
            file.extend([0; 24]);
            file.extend(pixels);
            file
        }
    }

    fn url(scheme: &str, site: &str) -> String {
        format!("{scheme}://{site}/sample")
    }

    #[test]
    fn downloader_rejects_mixed_protocols_and_multiple_replacements() {
        let good = url("https", "portal.test");
        let second = url("http", "images.test");
        let batch = format!("{good}\r\n{second}\r\n");
        assert_eq!(validate(&batch, false), Ok(2));
        assert_eq!(validate(&batch, true), Err(Key::Downloader_Single));
        assert_eq!(
            validate(&format!("{good}\n{}", url("ftp", "portal.test")), false),
            Err(Key::Downloader_Invalid)
        );
        assert!(validate("not a link", false).is_err());
        let spec = Form::new(r"D:\Inbox".into(), Rules::default(), None)
            .spec(&format!("{good}\n{second}\n"));
        assert!(matches!(
            &spec.fields[0].kind,
            Kind::Edit { value, .. } if value == &format!("{good}\r\n{second}")
        ));
    }

    #[test]
    fn downloader_rule_first_folder_and_manual_override() {
        let mut rules = Rules::default();
        rules
            .add(
                Rule::new(
                    "portal.test",
                    vec![r"D:\First".into(), r"D:\Other".into()],
                    true,
                )
                .unwrap(),
            )
            .unwrap();
        let mut form = Form::new(r"D:\Here".into(), rules, None);
        let a = url("https", "portal.test");
        let b = url("http", "images.test");
        assert_eq!(form.destination(&a), Path::new(r"D:\First"));
        assert_eq!(form.destination(&b), Path::new(r"D:\Here"));
        form.chosen = Some(r"D:\Chosen".into());
        assert_eq!(form.destination(&a), Path::new(r"D:\Chosen"));
        let requests = form.requests(&format!("{a}\n{a}"));
        assert_ne!(requests[0].id, requests[1].id);
        assert!(!format!("{requests:?}").contains("portal.test"));
    }

    #[test]
    fn downloader_keeps_original_destination_when_replacing() {
        let mut rules = Rules::default();
        rules
            .add(Rule::new("portal.test", vec![r"D:\Rule".into()], true).unwrap())
            .unwrap();
        let form = Form::new(r"D:\Original".into(), rules, Some(5));
        assert_eq!(
            form.destination(&url("https", "portal.test")),
            Path::new(r"D:\Original")
        );
    }

    #[test]
    fn downloader_virtual_and_network_folders_fall_back() {
        assert!(!real_folder(Path::new(r"\\host.test\share")));
        assert!(!real_folder(Path::new("")));
        assert!(real_folder(
            oriel_core::test_root::TestDir::new("downloads", "link").path()
        ));
        let mut rules = Rules::default();
        rules
            .add(Rule::new("portal.test", vec![r"\\host.test\share".into()], true).unwrap())
            .unwrap();
        let form = Form::new(r"D:\Downloads".into(), rules, None);
        assert_eq!(
            form.destination(&url("https", "portal.test")),
            Path::new(r"D:\Downloads")
        );
    }

    #[test]
    fn downloader_restart_does_not_open_link_dialog() {
        crate::window::startup::activation_test::with_hidden_app(|app| {
            PENDING.set(None);
            transfer(app.hwnd, 42, Action::Restart, r"D:\Inbox".into());
            let opened_pending = PENDING.take().is_some();
            assert!(!opened_pending, "Action::Restart must not open link modal");
        });
    }

    #[test]
    fn downloader_link_stops_waiting_once_its_window_closed() {
        dialogs::with_owner(|owner| {
            let (_answer, form) = mpsc::channel();
            PENDING.set(Some(Pending {
                hwnd: owner,
                text: String::new(),
                form,
            }));
            assert!(waiting_for_folder());
        });
        // The window is destroyed by now.
        assert!(!waiting_for_folder());
        assert!(PENDING.take().is_none());
    }

    #[test]
    fn downloader_link_handles_every_action_of_one_batch() {
        FORM.set(Some(new_form()));
        let mut invalid = dialogs::Input::new();
        invalid.insert(LINKS, Value::Text(url("ftp", "portal.test")));
        dialogs::push_test_action(dialogs::Action::Submit(invalid));
        dialogs::push_test_action(dialogs::Action::Cancel);
        receive();
        let stayed_open = active();
        FORM.set(None);
        assert!(
            !stayed_open,
            "the refused link must not swallow the Cancel after it"
        );
    }
}
