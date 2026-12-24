//! Native menus and dialogs. No App borrow is held across their message loops.
use super::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::EM_SETSEL;

pub(super) fn menu(
    owner: HWND,
    anchor: [i32; 2],
    model: &MenuModel,
    preview: Option<Preview>,
) -> usize {
    let [x, y] = platform::client_to_screen(owner, anchor);
    let lang = browse::strings().lang();
    let labels: Vec<_> = std::iter::once(model.title)
        .chain(model.empty)
        .chain(model.rows.iter().map(|(label, _)| label.as_str()))
        .chain(std::iter::once(model.save.as_str()))
        .collect();
    let formatted: Vec<_> = labels
        .iter()
        .zip(crate::pane::context_menu::access_keys(
            labels.iter().map(|s| (*s, None)),
        ))
        .map(|(label, key)| crate::pane::context_menu::menu_text(label, key, None, lang))
        .collect();
    let verbs: Vec<_> = model
        .verbs
        .iter()
        .zip(crate::pane::context_menu::access_keys(
            model.verbs.iter().map(|s| (*s, None)),
        ))
        .map(|(label, key)| crate::pane::context_menu::menu_text(label, key, None, lang))
        .collect();
    // SAFETY: owns the root HMENU and all successfully attached submenus.
    // AppendMenuW copies string labels. TrackPopupMenu returns command IDs.
    unsafe {
        let Ok(root) = CreatePopupMenu() else {
            return 0;
        };
        let _ = AppendMenuW(
            root,
            MF_STRING | MF_GRAYED,
            0,
            &HSTRING::from(&formatted[0]),
        );
        let _ = AppendMenuW(root, MF_SEPARATOR, 0, PCWSTR::null());
        if model.empty.is_some() {
            let _ = AppendMenuW(
                root,
                MF_STRING | MF_GRAYED,
                0,
                &HSTRING::from(&formatted[1]),
            );
        }
        for (index, _) in model.rows.iter().enumerate() {
            let Ok(sub) = CreatePopupMenu() else { continue };
            for (offset, verb) in verbs.iter().enumerate() {
                let id = FIRST_ACTION + index * model.verbs.len() + offset;
                let _ = AppendMenuW(sub, MF_STRING, id, &HSTRING::from(verb));
            }
            if AppendMenuW(
                root,
                MF_STRING | MF_POPUP,
                sub.0 as usize,
                &HSTRING::from(&formatted[1 + usize::from(model.empty.is_some()) + index]),
            )
            .is_err()
            {
                let _ = DestroyMenu(sub);
            }
        }
        let _ = AppendMenuW(root, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            root,
            MF_STRING,
            SAVE_COMMAND,
            &HSTRING::from(formatted.last().unwrap()),
        );
        #[cfg(not(feature = "release"))]
        let timer = if let Some(preview) = preview.as_ref() {
            let Some(timer) = menu_preview::begin(owner, root, preview) else {
                let _ = DestroyMenu(root);
                return 0;
            };
            Some(timer)
        } else {
            None
        };
        let command = TrackPopupMenu(root, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, owner, None).0;
        #[cfg(not(feature = "release"))]
        if let Some(timer) = timer {
            menu_preview::end(owner, timer);
        }
        let _ = DestroyMenu(root);
        if preview.is_some() {
            0
        } else {
            command as usize
        }
    }
}

// A standard dialog template and all of its controls use dialog units and the
// system's logical shell font. The EDIT is 172 DLU (about 300 DIP).
const NAME: i32 = 101;
const NO_PREFIX: u32 = 0x80;

pub(super) enum Prompt<'a> {
    Name(&'a str),
    Confirm(&'a str),
}

fn template(title: &str, primary: &str, cancel: &str, prompt: Prompt<'_>) -> Vec<u32> {
    use Prompt::*;
    let height = match prompt {
        Name(_) => 54,
        Confirm(_) => 82,
    };
    fn nul(words: &mut Vec<u16>, value: &str) {
        words.extend(value.encode_utf16().filter(|c| *c != 0));
        words.push(0);
    }
    fn dword(words: &mut Vec<u16>, value: u32) {
        words.extend([value as u16, (value >> 16) as u16]);
    }
    let style =
        (WS_POPUP | WS_CAPTION | WS_SYSMENU).0 | (DS_MODALFRAME | DS_CENTER | DS_SETFONT) as u32;
    let mut words = Vec::new();
    dword(&mut words, style);
    dword(&mut words, 0);
    words.extend([3, 0, 0, 188, height, 0, 0]);
    nul(&mut words, title);
    words.push(9);
    nul(&mut words, "MS Shell Dlg");
    let mut control = |id: i32, style: u32, bounds: [u16; 4], class: u16, text: &str| {
        if words.len() % 2 != 0 {
            words.push(0);
        }
        dword(&mut words, style | (WS_CHILD | WS_VISIBLE).0);
        dword(&mut words, 0);
        words.extend(bounds);
        words.extend([id as u16, 0xffff, class]);
        nul(&mut words, text);
        words.push(0);
    };
    let is_name = matches!(prompt, Name(_));
    match prompt {
        Name(_) => control(
            NAME,
            (WS_BORDER | WS_TABSTOP).0 | ES_AUTOHSCROLL as u32,
            [8, 8, 172, 14],
            0x81,
            "",
        ),
        Confirm(body) => control(-1, NO_PREFIX, [8, 8, 172, 46], 0x82, body),
    }
    control(
        IDOK.0,
        WS_TABSTOP.0 | u32::from(is_name),
        [72, height - 24, 52, 15],
        0x80,
        primary,
    );
    control(
        IDCANCEL.0,
        WS_TABSTOP.0 | u32::from(!is_name),
        [128, height - 24, 52, 15],
        0x80,
        cancel,
    );
    // DLGTEMPLATE and each control must be DWORD aligned.
    words
        .chunks(2)
        .map(|w| u32::from(w[0]) | (u32::from(*w.get(1).unwrap_or(&0)) << 16))
        .collect()
}

struct DialogState<'a> {
    prefill: Option<&'a str>,
    result: String,
    #[cfg(not(feature = "release"))]
    preview: Option<Preview>,
    #[cfg(not(feature = "release"))]
    shown: bool,
}

pub(super) fn dialog(
    owner: HWND,
    title: &str,
    primary: &str,
    cancel: &str,
    prompt: Prompt<'_>,
    _preview: Option<Preview>,
) -> Option<String> {
    let prefill = match prompt {
        Prompt::Name(name) => Some(name),
        Prompt::Confirm(_) => None,
    };
    let template = template(title, primary, cancel, prompt);
    let mut state = DialogState {
        prefill,
        result: String::new(),
        #[cfg(not(feature = "release"))]
        preview: _preview,
        #[cfg(not(feature = "release"))]
        shown: false,
    };
    // SAFETY: the aligned template and state live through the synchronous call.
    let result = unsafe {
        let module = GetModuleHandleW(None).ok()?;
        DialogBoxIndirectParamW(
            module,
            template.as_ptr().cast(),
            owner,
            Some(dialog_proc),
            LPARAM((&mut state as *mut DialogState<'_>) as isize),
        )
    };
    (result == IDOK.0 as isize).then_some(state.result)
}

unsafe extern "system" fn dialog_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    // SAFETY: WPARAM/LPARAM are Win32 dialog messages. The stack state stored
    // in GWLP_USERDATA is owned by the synchronous DialogBox call. Reentrant
    // native operations below happen after the corresponding state use.
    unsafe {
        if msg == WM_INITDIALOG {
            let state = lp.0 as *mut DialogState<'_>;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp.0);
            #[cfg(not(feature = "release"))]
            if (*state).preview.is_some() && SetTimer(hwnd, 1, 16, None) == 0 {
                let _ = PostMessageW(hwnd, WM_COMMAND, WPARAM(IDCANCEL.0 as usize), LPARAM(0));
            }
            if let Some(name) = (*state).prefill {
                if let Ok(edit) = GetDlgItem(hwnd, NAME) {
                    let _ = SetWindowTextW(edit, &HSTRING::from(name));
                    let _ = SetFocus(edit);
                    SendMessageW(edit, EM_SETSEL, WPARAM(0), LPARAM(-1));
                    return 0; // Focus was assigned explicitly.
                }
            } else if let Ok(cancel) = GetDlgItem(hwnd, IDCANCEL.0) {
                let _ = SetFocus(cancel);
                return 0;
            }
            return 1;
        }
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DialogState<'_>;
        if state.is_null() {
            return 0;
        }
        match msg {
            WM_COMMAND if wp.0 as u16 as i32 == IDOK.0 => {
                #[cfg(not(feature = "release"))]
                if (*state).preview.is_some() {
                    return 1;
                }
                if (*state).prefill.is_some() {
                    if let Ok(edit) = GetDlgItem(hwnd, NAME) {
                        let mut text = vec![0; GetWindowTextLengthW(edit).max(0) as usize + 1];
                        let len = GetWindowTextW(edit, &mut text).max(0) as usize;
                        (*state).result = String::from_utf16_lossy(&text[..len]);
                    }
                }
                let _ = EndDialog(hwnd, IDOK.0 as isize);
                1
            }
            WM_CLOSE => {
                let _ = EndDialog(hwnd, IDCANCEL.0 as isize);
                1
            }
            WM_COMMAND if wp.0 as u16 as i32 == IDCANCEL.0 => {
                let _ = EndDialog(hwnd, IDCANCEL.0 as isize);
                1
            }
            #[cfg(not(feature = "release"))]
            WM_TIMER if wp.0 == 1 => {
                if !IsWindowVisible(hwnd).as_bool() {
                    return 1;
                }
                let _ = KillTimer(hwnd, 1);
                if !(*state).shown {
                    if let Some(preview) = (*state).preview.as_ref() {
                        preview.record(hwnd);
                        (*state).shown = true;
                        if SetTimer(hwnd, 1, preview.ms, None) != 0 {
                            return 1;
                        }
                    }
                }
                let _ = EndDialog(hwnd, IDCANCEL.0 as isize);
                1
            }
            _ => 0,
        }
    }
}

pub(super) struct Preview {
    #[cfg(not(feature = "release"))]
    pub what: &'static str,
    #[cfg(not(feature = "release"))]
    pub ms: u32,
    #[cfg(not(feature = "release"))]
    pub diag: SharedDiagnostics,
}

#[cfg(not(feature = "release"))]
impl Preview {
    fn record(&self, hwnd: HWND) {
        record(
            &self.diag,
            "ws_shown",
            &[
                ("what", self.what),
                ("hwnd", &(hwnd.0 as usize).to_string()),
            ],
        );
    }
}

#[cfg(not(feature = "release"))]
mod menu_preview;
#[cfg(not(feature = "release"))]
pub(in crate::window) use menu_preview::menu_char;
