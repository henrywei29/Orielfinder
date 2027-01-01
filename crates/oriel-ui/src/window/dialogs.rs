//! Shared native modal host for M8.5 and M8.7. Parent keeps pumping worker/hook messages.
//! Remote ids: primary/cancel 200/201; fields 202..217; labels 220..239; timer 41 spinner.
use super::downloads::link;
use super::remote::WM_REMOTE;
use super::settings_window::{self, download_page::program};
use oriel_core::catalogue::{current, Key};
use oriel_fs::remote::Secret;
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::*,
            HiDpi::GetDpiForWindow,
            Input::{Ime::*, KeyboardAndMouse::*},
            WindowsAndMessaging::*,
        },
    },
};

pub(super) const OK: u16 = 200;
pub(super) const CANCEL: u16 = 201;
pub(super) const STATUS: u16 = 215;
const SPINNER: usize = 41;
fn padded_width(measured: i32, minimum: i32) -> i32 {
    (measured + 24).max(minimum)
}

struct DialogLayout {
    width: i32,
    height: i32,
    fields: Vec<([i32; 4], [i32; 4])>,
    primary: [i32; 4],
    cancel: [i32; 4],
    status: [i32; 4],
}

fn measure(hwnd: HWND, font: HFONT, text: &str, width: Option<i32>) -> Result<SIZE> {
    if text.is_empty() {
        return Ok(SIZE::default());
    }
    // SAFETY: the dialog and font belong to this UI thread. DrawText only measures
    // the supplied buffer; the original font is restored before releasing the DC.
    unsafe {
        let dc = GetDC(hwnd);
        if dc.is_invalid() {
            return Err(Error::from_win32());
        }
        let previous = SelectObject(dc, font);
        let mut rect = RECT {
            right: width.unwrap_or(32767),
            ..Default::default()
        };
        let mut units: Vec<_> = text.encode_utf16().collect();
        DrawTextW(
            dc,
            &mut units,
            &mut rect,
            DT_CALCRECT
                | DT_NOPREFIX
                | if width.is_some() {
                    DT_WORDBREAK
                } else {
                    DT_SINGLELINE
                },
        );
        SelectObject(dc, previous);
        ReleaseDC(hwnd, dc);
        Ok(SIZE {
            cx: rect.right - rect.left,
            cy: rect.bottom - rect.top,
        })
    }
}

/// Rows of the link box that are visible at once.
const LINK_ROWS: usize = 3;

fn link_layout(multiple: bool) -> DialogLayout {
    let h = if multiple { 68 } else { 28 };
    let y = 46 + h;
    DialogLayout {
        width: 520,
        height: y + 126,
        fields: vec![
            ([18, 19, 82, 24], [106, 16, 380, h]),
            // The folder has no border, so its text starts at the top of its box.
            ([18, y + 5, 82, 24], [106, y + 5, 276, 23]),
            ([0; 4], [390, y, 96, 28]),
        ],
        primary: [366, y + 44, 120, 30],
        cancel: [236, y + 44, 120, 30],
        status: [106, 18 + h, 388, 24],
    }
}

pub(super) fn link_state(valid: bool, rows: usize, error: &str, folder: &str) {
    let Some((hwnd, _, children)) = handles() else {
        return;
    };
    let layout = link_layout(rows > 1);
    // SAFETY: the controls belong to this modal and this thread. No application
    // borrow is held across synchronous control messages.
    unsafe {
        let scale = GetDpiForWindow(hwnd) as f32 / 96.;
        let px = |n: i32| (n as f32 * scale).round() as i32;
        let flags = SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = SetWindowPos(
            hwnd,
            HWND::default(),
            0,
            0,
            px(layout.width),
            px(layout.height),
            flags | SWP_NOMOVE,
        );
        let place = |control, [x, y, w, h]: [i32; 4]| {
            let _ = SetWindowPos(control, HWND::default(), px(x), px(y), px(w), px(h), flags);
        };
        for (i, c) in children.iter().enumerate() {
            let rect = match c.id {
                OK => {
                    let _ = EnableWindow(c.hwnd, valid);
                    layout.primary
                }
                CANCEL => layout.cancel,
                STATUS => layout.status,
                _ => {
                    let Some((label, field)) = layout.fields.get(i) else {
                        continue;
                    };
                    if !c.label.is_invalid() {
                        place(c.label, *label);
                    }
                    *field
                }
            };
            place(c.hwnd, rect);
            if c.id == link::LINKS {
                // A multiline EDIT otherwise shows a grey bar even with nothing to scroll.
                let _ = ShowScrollBar(c.hwnd, SB_VERT, rows > LINK_ROWS);
            }
            let value = match c.id {
                STATUS => error,
                208 => folder,
                _ => continue,
            };
            if text(c.hwnd) != value {
                let _ = SetWindowTextW(c.hwnd, PCWSTR(wide(value).as_ptr()));
            }
        }
    }
}

fn measured_layout(hwnd: HWND, font: HFONT, spec: &Spec, scale: f32) -> Result<DialogLayout> {
    if spec.fields.first().is_some_and(|f| f.id == link::LINKS) {
        return Ok(link_layout(false));
    }
    let dip = |px: i32| (px as f32 / scale).ceil() as i32;
    let width_of = |text: &str| measure(hwnd, font, text, None).map(|s| dip(s.cx));
    let mut label_width = 130;
    let mut field_width = 420;
    for f in &spec.fields {
        if matches!(f.kind, Kind::Check(_)) {
            field_width = field_width.max(padded_width(width_of(f.label)?, 420));
        } else if !f.label.is_empty() {
            label_width = label_width.max(padded_width(width_of(f.label)?, 130));
        }
        if let Kind::Choice { items, .. } = &f.kind {
            for item in items {
                field_width = field_width.max(width_of(item)? + 32);
            }
        }
    }
    let browse_width = padded_width(width_of(current(Key::SshKeyBrowse))?, 76);
    field_width = field_width.max(browse_width + 18 + 326);
    let button_width = padded_width(width_of(spec.primary)?, 94).max(if spec.show_cancel {
        padded_width(width_of(current(Key::Cancel))?, 94)
    } else {
        0
    });
    let width = (20 + label_width + 8 + field_width + 42)
        .max(button_width * 2 + 74)
        .max(620);
    let field_x = 20 + label_width + 8;
    let mut extra = BTreeMap::new();
    for f in &spec.fields {
        if matches!(f.kind, Kind::Multiline(_)) {
            extra.insert(f.row, 50);
        } else if let Kind::Label(value) = &f.kind {
            let size = measure(
                hwnd,
                font,
                value,
                Some((field_width as f32 * scale).round() as i32),
            )?;
            extra.insert(f.row, (dip(size.cy) + 4).max(62) - 34);
        }
    }
    let fields = spec
        .fields
        .iter()
        .map(|f| {
            let y = 18 + f.row * 34 + extra.range(..f.row).map(|(_, h)| h).sum::<i32>();
            let (x, w, h) = match f.kind {
                Kind::Browse => (field_x + field_width - browse_width, browse_width, 28),
                Kind::List { .. } => (field_x, field_width, 250),
                Kind::Choice { .. } => (field_x, field_width, 180),
                Kind::Label(_) => (field_x, field_width, 34 + extra[&f.row]),
                Kind::Multiline(_) => (field_x, field_width, 78),
                _ => (
                    field_x,
                    if f.id == 208 {
                        field_width - browse_width - 18
                    } else {
                        field_width
                    },
                    28,
                ),
            };
            ([20, y + 5, label_width, 24], [x, y, w, h])
        })
        .collect();
    let rows = spec.fields.iter().map(|f| f.row).max().unwrap_or(0) + 1;
    let bottom = rows * 34 + extra.values().sum::<i32>();
    let cancel_x = width - 32 - button_width;
    let primary_x = if spec.show_cancel {
        cancel_x - 10 - button_width
    } else {
        cancel_x
    };
    Ok(DialogLayout {
        width,
        height: bottom + 140,
        fields,
        primary: [primary_x, bottom + 70, button_width, 30],
        cancel: [cancel_x, bottom + 70, button_width, 30],
        status: [20, bottom + 20, width - 52, 44],
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn l10n_native_controls_fit_measured_captions() {
        assert_eq!(super::padded_width(156, 94), 180);
        assert_eq!(super::padded_width(30, 94), 94);
        assert_eq!(super::padded_width(210, 130), 234);
    }
}
pub(super) enum Kind {
    Edit {
        value: String,
        secret: bool,
    },
    Multiline(String),
    Choice {
        items: Vec<&'static str>,
        selected: usize,
    },
    Check(bool),
    Label(String),
    ReadOnly(String),
    Browse,
    List {
        items: Vec<String>,
        selected: Option<usize>,
    },
}
pub(super) struct Field {
    pub id: u16,
    pub label: &'static str,
    pub kind: Kind,
    pub row: i32,
    pub visible: bool,
}
pub(super) struct Spec {
    pub title: String,
    pub primary: &'static str,
    pub cancel_default: bool,
    pub show_cancel: bool,
    pub fields: Vec<Field>,
}
pub(super) enum Value {
    Text(String),
    Secret(Secret),
    Choice(usize),
    Check(bool),
}
pub(super) type Input = BTreeMap<u16, Value>;
pub(super) enum Action {
    Submit(Input),
    Changed(Input),
    Cancel,
    Browse,
    Selected(usize, bool),
}
#[derive(Clone, Copy)]
enum InputKind {
    Text,
    Secret,
    Choice,
    Check,
    Other,
    List,
}
#[derive(Clone, Copy)]
struct Child {
    id: u16,
    hwnd: HWND,
    label: HWND,
    kind: InputKind,
}
struct Modal {
    hwnd: HWND,
    owner: HWND,
    children: Vec<Child>,
    font: HFONT,
    busy: bool,
    spinner: usize,
    status_text: String,
    restore_focus: bool,
    network: bool,
    connect: bool,
}
impl Drop for Modal {
    fn drop(&mut self) {
        // SAFETY: this guard owns the window and font on its UI thread. It is removed from MODAL before drop.
        unsafe {
            let _ = KillTimer(self.hwnd, if self.network { 42 } else { SPINNER });
            for c in &self.children {
                if matches!(c.kind, InputKind::Secret) {
                    let _ = SetWindowTextW(c.hwnd, w!(""));
                }
            }
            if IsWindow(self.owner).as_bool() {
                // Enable the owner first so Windows can activate it directly during destruction.
                let _ = EnableWindow(self.owner, true);
            }
            let _ = DestroyWindow(self.hwnd);
            if !self.font.is_invalid() {
                let _ = DeleteObject(self.font);
            }
            if self.restore_focus && IsWindow(self.owner).as_bool() {
                let _ = SetFocus(self.owner);
            }
        }
    }
}
thread_local! {
    // Never published as a modal, never reused after the user has entered data.
    static CONNECT: std::cell::Cell<Option<Prepared>> = const { std::cell::Cell::new(None) };
    static MODAL: RefCell<Option<Modal>> = const { RefCell::new(None) };
    static ACTIONS: RefCell<VecDeque<Action>> = const { RefCell::new(VecDeque::new()) };
}
fn handles() -> Option<(HWND, HWND, Vec<Child>)> {
    MODAL.with(|s| {
        let state = s.try_borrow().ok()?;
        let m = state.as_ref()?;
        Some((m.hwnd, m.owner, m.children.clone()))
    })
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn text(hwnd: HWND) -> String {
    // SAFETY: UI-owned native child, bounded terminated output buffer.
    unsafe {
        let n = GetWindowTextLengthW(hwnd).clamp(0, 32768) as usize;
        let mut buffer = vec![0; n + 1];
        let read = GetWindowTextW(hwnd, &mut buffer).max(0) as usize;
        let text = String::from_utf16_lossy(&buffer[..read.min(n)]);
        for unit in &mut buffer {
            std::ptr::write_volatile(unit, 0);
        }
        text
    }
}
pub(super) fn input() -> Input {
    let Some((_, _, children)) = handles() else {
        return Input::new();
    };
    children
        .into_iter()
        .filter_map(|c| {
            // SAFETY: all child handles belong to the current UI thread; synchronous control queries retain nothing.
            let value = unsafe {
                match c.kind {
                    InputKind::Text => Value::Text(text(c.hwnd)),
                    InputKind::Secret => Value::Secret(Secret::new(text(c.hwnd))),
                    InputKind::Choice => Value::Choice(
                        SendMessageW(c.hwnd, CB_GETCURSEL, WPARAM(0), LPARAM(0))
                            .0
                            .max(0) as usize,
                    ),
                    InputKind::Check => Value::Check(
                        SendMessageW(c.hwnd, BM_GETCHECK, WPARAM(0), LPARAM(0)).0
                            == BST_CHECKED.0 as isize,
                    ),
                    InputKind::Other => return None,
                    InputKind::List => Value::Choice(
                        SendMessageW(c.hwnd, LB_GETCURSEL, WPARAM(0), LPARAM(0))
                            .0
                            .max(0) as usize,
                    ),
                }
            };
            Some((c.id, value))
        })
        .collect()
}
pub(super) fn take_actions() -> VecDeque<Action> {
    if is_network() || link::active() {
        return VecDeque::new();
    }
    drain_actions()
}
pub(super) fn take_network_actions() -> VecDeque<Action> {
    if !is_network() {
        return VecDeque::new();
    }
    drain_actions()
}
pub(super) fn drain_actions() -> VecDeque<Action> {
    ACTIONS.with(|s| {
        s.try_borrow_mut()
            .map(|mut s| std::mem::take(&mut *s))
            .unwrap_or_default()
    })
}
fn action(action: Action) {
    let Some((_, owner, _)) = handles() else {
        return;
    };
    ACTIONS.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            s.push_back(action);
        }
    });
    if link::active() {
        link::post(owner);
        return;
    }
    if program::active() {
        super::hub::settings_message(settings_window::Message::DownloadProgramAction);
        return;
    }
    // SAFETY: asynchronous wake on the live owner. No payload pointer or APP borrow.
    let _ = unsafe {
        PostMessageW(
            owner,
            if is_network() {
                super::network::WM_NETWORK
            } else {
                WM_REMOTE
            },
            WPARAM(0),
            LPARAM(0),
        )
    };
}
pub(super) fn show(owner: HWND, spec: Spec) -> Result<()> {
    show_inner(owner, spec, false, None)
}
pub(super) fn show_network(owner: HWND, spec: Spec) -> Result<()> {
    show_inner(owner, spec, true, None)
}
pub(super) fn is_network() -> bool {
    MODAL.with(|s| {
        s.try_borrow()
            .ok()
            .is_some_and(|s| s.as_ref().is_some_and(|m| m.network))
    })
}
struct Prepared {
    modal: Modal,
    layout: Option<DialogLayout>,
    scale: f32,
    owner: HWND,
    rect: RECT,
    theme: u64,
    language: &'static crate::strings::Strings,
}

fn create(owner: HWND, spec: &Spec, network: bool, connect: bool) -> Result<Prepared> {
    // DWORD-aligned empty DLGTEMPLATE, followed by empty menu/class/title words.
    let mut template = [0u32; 6];
    let header = DLGTEMPLATE {
        style: (WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN).0 | DS_MODALFRAME as u32,
        dwExtendedStyle: 0,
        cdit: 0,
        x: 0,
        y: 0,
        cx: 400,
        cy: 400,
    };
    // SAFETY: the buffer is aligned, large enough for the packed header and three empty WORD fields.
    unsafe {
        std::ptr::write_unaligned(template.as_mut_ptr().cast::<DLGTEMPLATE>(), header);
    }
    // SAFETY: the empty template stays live through creation; dialog proc runs on this owner STA.
    let hwnd = unsafe {
        CreateDialogIndirectParamW(
            GetModuleHandleW(None)?,
            template.as_ptr().cast(),
            owner,
            Some(proc),
            LPARAM(0),
        )
    }?;
    if hwnd.is_invalid() {
        return Err(Error::from_win32());
    }
    let mut modal = Modal {
        hwnd,
        // A discarded preparation must never enable or focus the owner.
        owner: HWND::default(),
        connect,
        children: vec![],
        font: HFONT::default(),
        busy: false,
        spinner: 0,
        status_text: String::new(),
        restore_focus: true,
        network,
    };
    // SAFETY: read-only owner geometry and DPI queries.
    let dpi = unsafe { GetDpiForWindow(owner) }.max(96);
    let scale = dpi as f32 / 96.;
    let px = |n: i32| (n as f32 * scale).round() as i32;
    let mut rect = RECT::default();
    // SAFETY: native owner on this STA and terminated title. No application state is borrowed.
    unsafe {
        GetWindowRect(owner, &mut rect)?;
        SetWindowTextW(hwnd, PCWSTR(wide(&spec.title).as_ptr()))?;
    }
    let mut font_desc = LOGFONTW {
        lfHeight: -px(14),
        ..Default::default()
    };
    for (d, s) in font_desc
        .lfFaceName
        .iter_mut()
        .zip("Segoe UI".encode_utf16())
    {
        *d = s;
    }
    // SAFETY: descriptor lives through the call; the modal owns the resulting font.
    let font = unsafe { CreateFontIndirectW(&font_desc) };
    if font.is_invalid() {
        return Err(Error::from_win32());
    }
    modal.font = font;
    Ok(Prepared {
        modal,
        layout: None,
        scale,
        owner,
        rect,
        language: super::language::strings(),
        theme: crate::theme::generation(),
    })
}

impl Prepared {
    fn position(&self, layout: &DialogLayout) -> Result<()> {
        let hwnd = self.modal.hwnd;
        let rect = self.rect;
        let px = |n: i32| (n as f32 * self.scale).round() as i32;
        // SAFETY: own newly created dialog; geometry is measured with its actual DPI/font.
        unsafe {
            SetWindowPos(
                hwnd,
                HWND::default(),
                rect.left + ((rect.right - rect.left - px(layout.width)) / 2).max(0),
                rect.top + ((rect.bottom - rect.top - px(layout.height)) / 2).max(0),
                px(layout.width),
                px(layout.height),
                if self.modal.connect {
                    SWP_NOZORDER | SWP_NOACTIVATE
                } else {
                    SWP_NOZORDER
                },
            )?;
        }
        Ok(())
    }

    fn matches(&self, owner: HWND) -> bool {
        // SAFETY: both windows belong to this thread. A DPI change requires a new font.
        self.owner == owner
            && self.theme == crate::theme::generation()
            && std::ptr::eq(self.language, super::language::strings())
            && unsafe {
                IsWindow(self.modal.hwnd).as_bool()
                    && GetDpiForWindow(owner).max(96) as f32 / 96. == self.scale
            }
    }

    fn controls(&mut self, spec: &Spec, idle: bool) -> Result<bool> {
        let layout = match &self.layout {
            Some(layout) => layout,
            None => {
                let layout = measured_layout(self.modal.hwnd, self.modal.font, spec, self.scale)?;
                self.position(&layout)?;
                super::appearance::apply_window_dwm(self.modal.hwnd, &crate::theme::palette());
                let layout = self.layout.insert(layout);
                if idle {
                    return Ok(false);
                }
                layout
            }
        };
        let modal = &mut self.modal;
        let (hwnd, network, font) = (modal.hwnd, modal.network, modal.font);
        let scale = self.scale;
        let start = modal.children.len();
        if start > spec.fields.len() {
            return Ok(true);
        }
        let limit = if idle { 1 } else { spec.fields.len() };
        for (index, f) in spec.fields.iter().enumerate().skip(start).take(limit) {
            let label = if !f.label.is_empty() && !matches!(f.kind, Kind::Check(_)) {
                child(
                    hwnd,
                    w!("STATIC"),
                    f.label,
                    WINDOW_STYLE(0),
                    (if network { 250 } else { 220 }) + index as u16,
                    layout.fields[index].0,
                    scale,
                    font,
                )?
            } else {
                HWND::default()
            };
            let (class, style, value, kind) = match &f.kind {
                Kind::Edit { value, .. } if f.id == link::LINKS => (
                    w!("EDIT"),
                    WS_TABSTOP
                        | WS_BORDER
                        | WS_VSCROLL
                        | WINDOW_STYLE((ES_MULTILINE | ES_AUTOHSCROLL | ES_AUTOVSCROLL) as u32),
                    value.as_str(),
                    InputKind::Text,
                ),
                Kind::Edit { value, secret } => (
                    w!("EDIT"),
                    WS_TABSTOP
                        | WS_BORDER
                        | WINDOW_STYLE(
                            ES_AUTOHSCROLL as u32 | if *secret { ES_PASSWORD as u32 } else { 0 },
                        ),
                    value.as_str(),
                    if *secret {
                        InputKind::Secret
                    } else {
                        InputKind::Text
                    },
                ),
                Kind::Multiline(value) => (
                    w!("EDIT"),
                    WS_TABSTOP
                        | WS_BORDER
                        | WS_VSCROLL
                        | WINDOW_STYLE(
                            (ES_MULTILINE | ES_AUTOHSCROLL | ES_AUTOVSCROLL | ES_WANTRETURN) as u32,
                        ),
                    value.as_str(),
                    InputKind::Text,
                ),
                Kind::Choice { .. } => (
                    w!("COMBOBOX"),
                    WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
                    "",
                    InputKind::Choice,
                ),
                Kind::Check(_) => (
                    w!("BUTTON"),
                    WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
                    f.label,
                    InputKind::Check,
                ),
                Kind::Label(value) => (
                    w!("STATIC"),
                    WINDOW_STYLE(0),
                    value.as_str(),
                    InputKind::Other,
                ),
                Kind::ReadOnly(value) => (
                    w!("EDIT"),
                    WS_TABSTOP | WINDOW_STYLE((ES_AUTOHSCROLL | ES_READONLY) as u32),
                    value.as_str(),
                    InputKind::Other,
                ),
                Kind::Browse => (
                    w!("BUTTON"),
                    WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
                    current(Key::SshKeyBrowse),
                    InputKind::Other,
                ),
                Kind::List { .. } => (
                    w!("LISTBOX"),
                    WS_TABSTOP
                        | WS_BORDER
                        | WS_VSCROLL
                        | WINDOW_STYLE((LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32),
                    "",
                    InputKind::List,
                ),
            };
            let control = child(
                hwnd,
                class,
                value,
                style,
                f.id,
                layout.fields[index].1,
                scale,
                font,
            )?;
            modal.children.push(Child {
                id: f.id,
                hwnd: control,
                label,
                kind,
            });
            if f.id == link::LINKS || matches!(f.kind, Kind::Multiline(_)) {
                // The only box here with a scroll bar of its own to darken.
                oriel_shell::dark_mode::apply_window(control, oriel_shell::dark_mode::is_active());
            }
            // SAFETY: initialized controls on this thread; pointers to strings live through their synchronous messages.
            unsafe {
                match &f.kind {
                    Kind::List { items, selected } => {
                        for item in items {
                            SendMessageW(
                                control,
                                LB_ADDSTRING,
                                WPARAM(0),
                                LPARAM(wide(item).as_ptr() as isize),
                            );
                        }
                        if let Some(index) = selected {
                            SendMessageW(control, LB_SETCURSEL, WPARAM(*index), LPARAM(0));
                        }
                    }
                    Kind::Choice { items, selected } => {
                        for item in items {
                            SendMessageW(
                                control,
                                CB_ADDSTRING,
                                WPARAM(0),
                                LPARAM(wide(item).as_ptr() as isize),
                            );
                        }
                        SendMessageW(control, CB_SETCURSEL, WPARAM(*selected), LPARAM(0));
                    }
                    Kind::Check(checked) => {
                        SendMessageW(
                            control,
                            BM_SETCHECK,
                            WPARAM(if *checked {
                                BST_CHECKED.0
                            } else {
                                BST_UNCHECKED.0
                            } as usize),
                            LPARAM(0),
                        );
                    }
                    _ => {}
                }
                if !f.visible {
                    let _ = ShowWindow(control, SW_HIDE);
                    if !label.is_invalid() {
                        let _ = ShowWindow(label, SW_HIDE);
                    }
                }
                // Checkboxes carry their own label.
                if matches!(f.kind, Kind::Check(_)) && !label.is_invalid() {
                    let _ = ShowWindow(label, SW_HIDE);
                }
            }
        }
        if idle && start < spec.fields.len() {
            return Ok(false);
        }
        for (id, label, bounds, default) in [
            (
                if network { 240 } else { OK },
                spec.primary,
                layout.primary,
                !spec.cancel_default,
            ),
            (
                if network { 241 } else { CANCEL },
                current(Key::Cancel),
                layout.cancel,
                spec.cancel_default,
            ),
        ] {
            if id == if network { 241 } else { CANCEL } && !spec.show_cancel {
                continue;
            }
            let button = child(
                hwnd,
                w!("BUTTON"),
                label,
                WS_TABSTOP
                    | WINDOW_STYLE(if default {
                        BS_DEFPUSHBUTTON
                    } else {
                        BS_PUSHBUTTON
                    } as u32),
                id,
                bounds,
                scale,
                font,
            )?;
            modal.children.push(Child {
                id,
                hwnd: button,
                label: HWND::default(),
                kind: InputKind::Other,
            });
        }
        let status = child(
            hwnd,
            w!("STATIC"),
            "",
            WINDOW_STYLE(0),
            if network { 244 } else { STATUS },
            layout.status,
            scale,
            font,
        )?;
        modal.children.push(Child {
            id: if network { 244 } else { STATUS },
            hwnd: status,
            label: HWND::default(),
            kind: InputKind::Other,
        });
        Ok(true)
    }
}

// One turn each for host/font, layout, then each field. Take the draft out of TLS before any
// potentially reentrant native call. A click can finish a partial draft.
pub(super) fn prepare_connect(owner: HWND, spec: &Spec) -> Result<bool> {
    let (draft, done) = if let Some(mut draft) = CONNECT.take().filter(|d| d.matches(owner)) {
        let done = draft.controls(spec, true)?;
        (draft, done)
    } else {
        (create(owner, spec, false, true)?, false)
    };
    CONNECT.set(Some(draft));
    Ok(done)
}

pub(super) fn discard_connect() {
    CONNECT.take();
}

pub(super) fn show_connect(owner: HWND, spec: Spec, populate: &dyn Fn()) -> Result<()> {
    show_inner(owner, spec, false, Some(populate))
}

fn finish(owner: HWND, spec: &Spec, network: bool, connect: bool) -> Result<Modal> {
    let mut prepared = if let Some(mut draft) = (connect && !super::popup::preparing_connect())
        .then(|| CONNECT.take())
        .flatten()
        .filter(|d| d.matches(owner))
    {
        let mut rect = RECT::default();
        // SAFETY: the main window may have moved since the idle timer ran.
        unsafe { GetWindowRect(owner, &mut rect)? };
        if rect != draft.rect {
            draft.rect = rect;
            if let Some(layout) = &draft.layout {
                draft.position(layout)?;
            }
        }
        draft
    } else {
        create(owner, spec, network, connect)?
    };
    prepared.controls(spec, false)?;
    Ok(prepared.modal)
}

fn show_inner(owner: HWND, spec: Spec, network: bool, populate: Option<&dyn Fn()>) -> Result<()> {
    if handles().is_some() {
        return Ok(());
    }
    let mut modal = finish(owner, &spec, network, populate.is_some())?;
    modal.owner = owner;
    let hwnd = modal.hwnd;
    let focus = if spec.cancel_default {
        modal
            .children
            .iter()
            .find(|c| c.id == if network { 241 } else { CANCEL })
    } else {
        modal.children.iter().find(|c| {
            matches!(
                c.kind,
                InputKind::Text | InputKind::Choice | InputKind::Secret
            )
        })
    }
    .map(|c| c.hwnd);
    MODAL.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            *s = Some(modal);
        }
    });
    // Warm fields contain only defaults. Apply the real values and visibility
    // before the first accessibility/focus notification or visible paint.
    if let Some(populate) = populate {
        populate();
    }
    // SAFETY: owner and modal are on this STA. They are published before re-entrant visibility/focus calls.
    unsafe {
        let _ = EnableWindow(owner, false);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        SendMessageW(
            hwnd,
            DM_SETDEFID,
            WPARAM(if spec.cancel_default {
                if network {
                    241
                } else {
                    CANCEL
                }
            } else if network {
                240
            } else {
                OK
            } as usize),
            LPARAM(0),
        );
        if let Some(focus) = focus {
            let _ = SetFocus(focus);
        }
    }
    Ok(())
}
#[allow(clippy::too_many_arguments)]
fn child(
    parent: HWND,
    class: PCWSTR,
    value: &str,
    style: WINDOW_STYLE,
    id: u16,
    rect: [i32; 4],
    scale: f32,
    font: HFONT,
) -> Result<HWND> {
    let [x, y, w, h] = rect.map(|n| (n as f32 * scale).round() as i32);
    // SAFETY: all buffers live through creation, parent and font are UI-owned.
    unsafe {
        let c = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR(wide(value).as_ptr()),
            WS_CHILD | WS_VISIBLE | style,
            x,
            y,
            w,
            h,
            parent,
            HMENU(id as usize as *mut _),
            GetModuleHandleW(None)?,
            None,
        )?;
        SendMessageW(c, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
        Ok(c)
    }
}
pub(super) fn close(restore_focus: bool) {
    if !restore_focus {
        CONNECT.take();
    }
    let mut modal = MODAL.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.take()));
    if let Some(modal) = &mut modal {
        modal.restore_focus = restore_focus;
    }
    drop(modal);
}
pub(super) fn set_value(id: u16, value: &str) {
    if let Some((_, _, children)) = handles() {
        if let Some(c) = children.iter().find(|c| {
            c.id == id
                && (matches!(c.kind, InputKind::Text)
                    || matches!(id, STATUS | 244)
                    || (id == 208 && program::active()))
        }) {
            // SAFETY: live UI child, string is copied synchronously.
            let _ = unsafe { SetWindowTextW(c.hwnd, PCWSTR(wide(value).as_ptr())) };
        }
    }
}

pub(super) fn validate_form(valid: bool, error: &str) {
    if let Some((_, _, children)) = handles() {
        if let Some(primary) = children.iter().find(|c| c.id == OK) {
            // SAFETY: this modal owns the primary button on the current thread.
            let _ = unsafe { EnableWindow(primary.hwnd, valid) };
        }
        set_value(STATUS, error);
    }
}
pub(super) fn set_choice(id: u16, selected: usize) {
    if let Some((_, _, children)) = handles() {
        if let Some(c) = children.iter().find(|c| c.id == id) {
            // SAFETY: own native combo box, integer selection only.
            unsafe {
                SendMessageW(c.hwnd, CB_SETCURSEL, WPARAM(selected), LPARAM(0));
            }
        }
    }
}
pub(super) fn relocalize(spec: &Spec) {
    let Some((hwnd, _, children)) = handles() else {
        return;
    };
    let Some(font) = MODAL.with_borrow(|m| m.as_ref().map(|m| m.font)) else {
        return;
    };
    // SAFETY: read-only DPI query on this thread's live dialog.
    let scale = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.;
    let Ok(layout) = measured_layout(hwnd, font, spec, scale) else {
        return;
    };
    let px = |n: i32| (n as f32 * scale).round() as i32;
    // SAFETY: this thread owns all HWNDs. Only labels/buttons and choice entries
    // are rewritten; edit contents, passwords, selection and focus are retained.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND::default(),
            0,
            0,
            px(layout.width),
            px(layout.height),
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let _ = SetWindowTextW(hwnd, &HSTRING::from(&spec.title));
        for child in children {
            let bounds = if matches!(child.id, OK | 240) {
                Some(layout.primary)
            } else if matches!(child.id, CANCEL | 241) {
                Some(layout.cancel)
            } else if matches!(child.id, STATUS | 244) {
                Some(layout.status)
            } else if let Some(index) = spec.fields.iter().position(|f| f.id == child.id) {
                if !child.label.is_invalid() {
                    let [x, y, w, h] = layout.fields[index].0;
                    let _ = SetWindowPos(
                        child.label,
                        HWND::default(),
                        px(x),
                        px(y),
                        px(w),
                        px(h),
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                Some(layout.fields[index].1)
            } else {
                None
            };
            if let Some([x, y, w, h]) = bounds {
                let _ = SetWindowPos(
                    child.hwnd,
                    HWND::default(),
                    px(x),
                    px(y),
                    px(w),
                    px(h),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            if matches!(child.id, OK | 240) {
                let _ = SetWindowTextW(child.hwnd, &HSTRING::from(spec.primary));
            } else if matches!(child.id, CANCEL | 241) {
                let _ = SetWindowTextW(child.hwnd, &HSTRING::from(current(Key::Cancel)));
            } else if let Some(field) = spec.fields.iter().find(|field| field.id == child.id) {
                if !child.label.is_invalid() {
                    let _ = SetWindowTextW(child.label, &HSTRING::from(field.label));
                }
                match &field.kind {
                    Kind::Check(_) => {
                        let _ = SetWindowTextW(child.hwnd, &HSTRING::from(field.label));
                    }
                    Kind::Browse => {
                        let _ =
                            SetWindowTextW(child.hwnd, &HSTRING::from(current(Key::SshKeyBrowse)));
                    }
                    Kind::Label(value) | Kind::ReadOnly(value) => {
                        let _ = SetWindowTextW(child.hwnd, &HSTRING::from(value));
                    }
                    Kind::Choice { items, .. } => {
                        let selected = SendMessageW(child.hwnd, CB_GETCURSEL, WPARAM(0), LPARAM(0));
                        SendMessageW(child.hwnd, CB_RESETCONTENT, WPARAM(0), LPARAM(0));
                        for item in items {
                            SendMessageW(
                                child.hwnd,
                                CB_ADDSTRING,
                                WPARAM(0),
                                LPARAM(wide(item).as_ptr() as isize),
                            );
                        }
                        SendMessageW(
                            child.hwnd,
                            CB_SETCURSEL,
                            WPARAM(selected.0 as usize),
                            LPARAM(0),
                        );
                    }
                    _ => {}
                }
            }
        }
    }
}
pub(super) fn set_check(id: u16, checked: bool) {
    if let Some((_, _, children)) = handles() {
        if let Some(c) = children.iter().find(|c| c.id == id) {
            // SAFETY: own native checkbox, integer state only.
            unsafe {
                SendMessageW(
                    c.hwnd,
                    BM_SETCHECK,
                    WPARAM(if checked {
                        BST_CHECKED.0
                    } else {
                        BST_UNCHECKED.0
                    } as usize),
                    LPARAM(0),
                );
            }
        }
    }
}
pub(super) fn hwnd() -> Option<HWND> {
    handles().map(|(hwnd, _, _)| hwnd)
}
pub(super) fn set_secret(id: u16, value: &Secret) {
    let mut value: Vec<u16> = value
        .text()
        .unwrap_or_default()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    if let Some((_, _, children)) = handles() {
        if let Some(c) = children.iter().find(|c| c.id == id) {
            // SAFETY: EDIT copies the terminated secret synchronously and never retains the buffer pointer.
            let _ = unsafe { SetWindowTextW(c.hwnd, PCWSTR(value.as_ptr())) };
        }
    }
    for unit in &mut value {
        // SAFETY: unique initialized elements, volatile wipe before allocation release.
        unsafe {
            std::ptr::write_volatile(unit, 0);
        }
    }
}
pub(super) fn visible(id: u16, visible: bool) {
    if let Some((_, _, children)) = handles() {
        if let Some(c) = children.iter().find(|c| c.id == id) {
            // SAFETY: only own child HWNDs, no state borrow held across visibility messages.
            unsafe {
                let _ = ShowWindow(c.hwnd, if visible { SW_SHOW } else { SW_HIDE });
                if !c.label.is_invalid() {
                    let _ = ShowWindow(c.label, if visible { SW_SHOW } else { SW_HIDE });
                }
            }
        }
    }
}
pub(super) fn status(message: &str, busy: bool) {
    let network = is_network();
    MODAL.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            if let Some(m) = s.as_mut() {
                m.busy = busy;
                m.status_text = message.into();
            }
        }
    });
    let Some((hwnd, _, children)) = handles() else {
        return;
    };
    // SAFETY: own native controls; timer exists only while connecting. No APP or modal borrow held.
    unsafe {
        for c in children
            .iter()
            .filter(|c| !network && c.id != STATUS && c.id != CANCEL)
        {
            let _ = EnableWindow(c.hwnd, !busy);
        }
        if busy {
            SetTimer(hwnd, if network { 42 } else { SPINNER }, 150, None);
        } else {
            let _ = KillTimer(hwnd, if network { 42 } else { SPINNER });
        }
    }
    set_value(if network { 244 } else { STATUS }, message);
}
pub(super) fn network_list(items: &[String], selected: Option<usize>) {
    let Some((_, _, children)) = handles() else {
        return;
    };
    if let Some(c) = children.iter().find(|c| c.id == 243) {
        // SAFETY: live UI-owned list box; strings are copied synchronously.
        unsafe {
            SendMessageW(c.hwnd, LB_RESETCONTENT, WPARAM(0), LPARAM(0));
            for item in items {
                SendMessageW(
                    c.hwnd,
                    LB_ADDSTRING,
                    WPARAM(0),
                    LPARAM(wide(item).as_ptr() as isize),
                );
            }
            if let Some(index) = selected {
                SendMessageW(c.hwnd, LB_SETCURSEL, WPARAM(index), LPARAM(0));
            }
        }
    }
}
pub(super) fn network_placeholder() {
    if let Some((_, _, children)) = handles() {
        if let Some(c) = children.iter().find(|c| c.id == 242) {
            // SAFETY: own EDIT; EM_SETCUEBANNER copies the terminated placeholder.
            unsafe {
                SendMessageW(
                    c.hwnd,
                    0x1501,
                    WPARAM(0),
                    LPARAM(wide(r"\\server\share").as_ptr() as isize),
                );
            }
        }
    }
}
fn ime_composing() -> bool {
    // SAFETY: borrowed IME context for this UI thread's focused control, released on every path.
    unsafe {
        let focus = GetFocus();
        let context = ImmGetContext(focus);
        if context.is_invalid() {
            return false;
        }
        let composing = ImmGetCompositionStringW(context, GCS_COMPSTR, None, 0) > 0;
        let _ = ImmReleaseContext(focus, context);
        composing
    }
}
pub(super) fn pre_translate(msg: &MSG) -> bool {
    let Some((hwnd, _, _)) = handles() else {
        return false;
    };
    if matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN)
        && matches!(msg.wParam.0, 13 | 27)
        && ime_composing()
    {
        return false;
    }
    // SAFETY: native dialog navigation on its own UI thread; no borrowed state during dispatch.
    unsafe { IsDialogMessageW(hwnd, msg).as_bool() }
}
pub(super) fn retheme() {
    if let Some((hwnd, _, _)) = handles() {
        super::appearance::apply_window_dwm(hwnd, &crate::theme::palette());
        super::appearance::refresh_edits(hwnd);
        super::invalidate(hwnd);
    }
}
#[cfg(test)]
pub(super) fn push_test_action(action: Action) {
    ACTIONS.with(|s| s.borrow_mut().push_back(action));
}
#[cfg(test)]
pub(super) fn with_hidden_desktop(test: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    #[link(name = "user32")]
    extern "system" {
        fn CreateDesktopW(
            desktop: PCWSTR,
            device: PCWSTR,
            devmode: *const core::ffi::c_void,
            flags: u32,
            desired_access: u32,
            sa: *const core::ffi::c_void,
        ) -> isize;
        fn SetThreadDesktop(desktop: isize) -> BOOL;
        fn CloseDesktop(desktop: isize) -> BOOL;
    }
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let name = wide(&format!(
        "oriel-link-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    // SAFETY: NUL-terminated desktop name, no SwitchDesktop call so user screen/focus is untouched.
    let desktop = unsafe {
        CreateDesktopW(
            PCWSTR(name.as_ptr()),
            PCWSTR::null(),
            std::ptr::null(),
            0,
            0x01FF,
            std::ptr::null(),
        )
    };
    if desktop == 0 {
        return Err(std::io::Error::last_os_error());
    }
    struct Guard(isize);
    impl Drop for Guard {
        fn drop(&mut self) {
            // SAFETY: worker thread has already exited before this guard drops.
            unsafe {
                let _ = CloseDesktop(self.0);
            }
        }
    }
    let _guard = Guard(desktop);
    let result = std::thread::Builder::new()
        .name("hidden-desktop-test".into())
        .spawn(move || {
            // SAFETY: fresh thread before any window/hook creation on it.
            if !unsafe { SetThreadDesktop(desktop).as_bool() } {
                return Err(std::io::Error::last_os_error());
            }
            Ok(std::panic::catch_unwind(std::panic::AssertUnwindSafe(test)))
        })?
        .join();
    match result {
        Ok(Ok(Ok(()))) => Ok(()),
        Ok(Ok(Err(panic))) => std::panic::resume_unwind(panic),
        Ok(Err(err)) => Err(err),
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

#[cfg(test)]
pub(super) fn with_owner(test: impl FnOnce(HWND)) {
    // SAFETY: the hidden owner and all dialogs belong to this test thread.
    unsafe {
        let owner = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!(""),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            1200,
            900,
            HWND::default(),
            HMENU::default(),
            HINSTANCE::default(),
            None,
        )
        .unwrap();
        test(owner);
        DestroyWindow(owner).unwrap();
    }
}

#[test]
fn first_frame_does_not_schedule_connect() {
    // SAFETY: dispatch to a hidden test window on this thread.
    with_owner(|owner| unsafe {
        super::dispatch_window_message(owner, super::WM_CREATE_EDIT, WPARAM(0), LPARAM(0));
        super::drag::revoke();
        let scheduled = KillTimer(owner, super::remote::TIMER_CONNECT).is_ok();
        assert!(!scheduled, "first frame scheduled a connect draft");
    });
}

#[cfg(test)]
fn menu(
    owner: HWND,
    command: crate::pane::context_menu::Cmd,
    run: impl FnOnce() -> usize,
) -> Option<crate::pane::context_menu::Cmd> {
    use crate::pane::{
        context_menu::{Check, Node},
        menus::{Origin, Popup},
    };
    let popup = Popup {
        nodes: vec![Node::Item {
            cmd: command,
            label: "Test".into(),
            key: None,
            shortcut: None,
            glyph: None,
            icon: None,
            enabled: true,
            check: Check::None,
        }],
        origin: Origin::Drive {
            path: Default::default(),
            letter: '\0',
        },
        point: [0, 0],
        kind: "remote",
        keyboard: false,
        lang: super::language::strings().lang(),
        icons: vec![],
    };
    super::popup::track_with(owner, &popup, std::time::Instant::now(), |_, _| {
        // SAFETY: emulate the native loop's first idle notification on our hidden owner.
        unsafe {
            assert!(KillTimer(owner, super::remote::TIMER_CONNECT).is_err());
            super::dispatch_window_message(owner, WM_ENTERIDLE, WPARAM(2), LPARAM(0));
        }
        run()
    })
    .0
}

#[cfg(all(test, not(feature = "release")))]
#[test]
fn delayed_menu_hook_selects_or_dismisses() {
    use crate::pane::context_menu::Cmd;
    // SAFETY: emulate only the test timer on the hidden owner.
    with_owner(|owner| unsafe {
        for connect in [true, false] {
            super::remote::TEST_MENU.set(Some((connect, 800)));
            let picked = menu(owner, Cmd::ConnectServer, || {
                assert!(super::popup::test_pick_pending());
                let timer = super::popup::TIMER_TEST_PICK;
                assert!(KillTimer(owner, timer).is_ok());
                super::dispatch_window_message(owner, WM_TIMER, WPARAM(timer), LPARAM(0));
                0
            });
            assert_eq!(picked, connect.then_some(Cmd::ConnectServer));
            assert!(!super::popup::test_pick_pending());
        }
    });
}

#[test]
fn only_connect_menu_arms_prepare() {
    use crate::pane::context_menu::Cmd;
    // SAFETY: query only our hidden owner's timer.
    with_owner(|owner| unsafe {
        for cmd in [Cmd::BrowseNetwork, Cmd::ConnectServer] {
            let connect = cmd == Cmd::ConnectServer;
            menu(owner, cmd, || {
                assert_eq!(
                    KillTimer(owner, super::remote::TIMER_CONNECT).is_ok(),
                    connect
                );
                0
            });
        }
    });
}

#[test]
fn cancelled_menu_destroys_connect_and_stops_timer() {
    // SAFETY: all handles belong to this test thread.
    with_owner(|owner| unsafe {
        let mut dialog = HWND::default();
        menu(owner, crate::pane::context_menu::Cmd::ConnectServer, || {
            super::remote::prepare_connect(owner);
            let draft = CONNECT.take().unwrap();
            dialog = draft.modal.hwnd;
            CONNECT.set(Some(draft));
            0
        });
        assert!(!IsWindow(dialog).as_bool(), "cancel left the draft alive");
        assert!(KillTimer(owner, super::remote::TIMER_CONNECT).is_err());
        super::remote::prepare_connect(owner);
        assert!(CONNECT.take().is_none(), "late timer recreated the draft");
    });
}

#[test]
fn connect_controls_are_ready_before_open_without_activating_the_owner() {
    // SAFETY: the hidden owner and all dialogs belong to this test thread.
    with_owner(|owner| unsafe {
        let focus = GetFocus();
        let tick = || {
            super::dispatch_window_message(
                owner,
                WM_TIMER,
                WPARAM(super::remote::TIMER_CONNECT),
                LPARAM(0),
            );
        };
        let prepare = |steps| {
            menu(owner, crate::pane::context_menu::Cmd::ConnectServer, || {
                for _ in 0..steps {
                    tick();
                }
                1
            })
        };
        let spec = super::remote::connect_spec();
        prepare(spec.fields.len() + 3);
        let draft = CONNECT.take().unwrap();
        let dialog = draft.modal.hwnd;
        let protocol = GetDlgItem(dialog, 202).unwrap();
        CONNECT.set(Some(draft));
        assert!(!IsWindowVisible(dialog).as_bool());
        assert!(IsWindowEnabled(owner).as_bool());
        assert_eq!(GetFocus(), focus);
        assert!(hwnd().is_none());
        for id in [202, 203, 206, 207, 209, OK, CANCEL, STATUS] {
            assert!(GetDlgItem(dialog, id as i32).is_ok());
        }
        let modal = finish(owner, &spec, false, true).unwrap();
        assert_eq!(modal.hwnd, dialog);
        assert_eq!(GetDlgItem(modal.hwnd, 202).unwrap(), protocol);
        assert_eq!(modal.children.len(), spec.fields.len() + 3);
        drop(modal);
        assert!(!IsWindow(dialog).as_bool());

        prepare(3);
        let mut draft = CONNECT.take().unwrap();
        assert_eq!(draft.modal.children.len(), 1);
        assert!(!draft.matches(HWND::default()));
        let protocol = GetDlgItem(draft.modal.hwnd, 202).unwrap();
        // Simulate an obsolete layout without changing the desktop settings.
        assert!(draft.matches(owner));
        draft.theme = draft.theme.wrapping_add(1);
        assert!(!draft.matches(owner));
        draft.theme = crate::theme::generation();
        draft.language = &crate::strings::ZH;
        assert!(!draft.matches(owner));
        draft.language = super::language::strings();
        let scale = draft.scale;
        draft.scale += 0.5;
        assert!(!draft.matches(owner));
        draft.scale = scale;
        CONNECT.set(Some(draft));
        let modal = finish(owner, &spec, false, true).unwrap();
        assert_eq!(GetDlgItem(modal.hwnd, 202).unwrap(), protocol);
        assert_eq!(modal.children.len(), spec.fields.len() + 3);
        drop(modal);
        prepare(1);
        close(false);
        assert!(CONNECT.take().is_none());
    });
}

unsafe extern "system" fn proc(dialog: HWND, message: u32, wp: WPARAM, _: LPARAM) -> isize {
    // A hidden draft can coexist with a network or properties dialog. It must
    // never route its commands to the active modal.
    if matches!(message, WM_COMMAND | WM_CLOSE | WM_TIMER)
        && !MODAL.with(|m| {
            m.try_borrow()
                .is_ok_and(|m| m.as_ref().is_some_and(|m| m.hwnd == dialog))
        })
    {
        return 1;
    }
    match message {
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC | WM_CTLCOLORDLG | WM_CTLCOLORLISTBOX => {
            super::appearance::edit_brush(wp).0
        }
        WM_CLOSE => {
            action(Action::Cancel);
            1
        }
        WM_COMMAND => {
            let id = wp.0 as u16;
            let code = (wp.0 >> 16) as u16;
            match id {
                1 | OK | 240 => {
                    let busy = MODAL.with(|s| {
                        s.try_borrow()
                            .ok()
                            .and_then(|m| m.as_ref().map(|m| m.busy))
                            .unwrap_or(true)
                    });
                    if (!busy || is_network()) && !ime_composing() {
                        action(Action::Submit(input()));
                    }
                    1
                }
                2 | CANCEL | 241 => {
                    if !ime_composing() {
                        action(Action::Cancel);
                    }
                    1
                }
                209 if code == BN_CLICKED as u16 => {
                    action(Action::Browse);
                    1
                }
                202 | 206 if code == CBN_SELCHANGE as u16 => {
                    action(Action::Changed(input()));
                    1
                }
                243 if code == LBN_SELCHANGE as u16 || code == LBN_DBLCLK as u16 => {
                    let index = input().remove(&243).and_then(|v| {
                        if let Value::Choice(i) = v {
                            Some(i)
                        } else {
                            None
                        }
                    });
                    if let Some(index) = index {
                        action(Action::Selected(index, code == LBN_DBLCLK as u16));
                    }
                    1
                }
                link::LINKS if code == EN_CHANGE as u16 && link::active() => {
                    action(Action::Changed(input()));
                    1
                }
                program::ARGUMENTS if code == EN_CHANGE as u16 && program::active() => {
                    action(Action::Changed(input()));
                    1
                }
                242 if code == EN_CHANGE as u16 && is_network() => {
                    action(Action::Changed(input()));
                    1
                }
                _ => 0,
            }
        }
        WM_TIMER if wp.0 == SPINNER || (wp.0 == 42 && is_network()) => {
            let frame = MODAL.with(|s| {
                let mut s = s.try_borrow_mut().ok()?;
                let m = s.as_mut()?;
                m.spinner = (m.spinner + 1) % 4;
                Some(format!(
                    "{} {}",
                    ["◐", "◓", "◑", "◒"][m.spinner],
                    m.status_text
                ))
            });
            if let Some(text) = frame {
                set_value(if is_network() { 244 } else { STATUS }, &text);
            }
            1
        }
        _ => 0,
    }
}
