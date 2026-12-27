//! `picker:<step>` lets a test use the card without the real mouse:
//!
//! - `open|D:\games|E:\` as if chosen from the menu of these places
//! - `click:cell,12`, `click:page,1`, `click:color,3`, `click:usual`,
//!   `click:browse`, `click:close` or `click:outside`
//! - `wheel:-3` turns the mouse wheel by that many notches
//! - `type:🎮` puts text into the box for emoji
//! - `file:D:\icons\game.ico` as if picked in the file dialog
//! - `state` writes the event `icon_picker_state`
use super::*;
use std::collections::VecDeque;

thread_local! {
    static STEPS: RefCell<VecDeque<String>> = const { RefCell::new(VecDeque::new()) };
}

/// The step runs when the App borrow of the caller has ended.
pub fn schedule(hwnd: HWND, step: &str) {
    STEPS.with_borrow_mut(|steps| steps.push_back(step.into()));
    let _ = platform::post_with(hwnd, WM_ICON_PICKER, TEST);
}

pub fn run_next(hwnd: HWND) {
    let Some(step) = STEPS.with_borrow_mut(VecDeque::pop_front) else {
        return;
    };
    let (action, value) = step.split_once([':', '|']).unwrap_or((&step, ""));
    match action {
        "open" => {
            let places = value.split('|').map(PathBuf::from).collect();
            with_app(|a| a.open_icon_picker(places));
        }
        "click" => click(hwnd, value),
        "wheel" => turn_wheel(hwnd, value.parse().unwrap_or(0)),
        "type" => type_text(value),
        "file" => {
            with_picker(|picker| picker.show_file(value.into()));
        }
        "state" => report_state(),
        _ => {}
    }
}

fn click(hwnd: HWND, target: &str) {
    let area = with_app(|a| {
        let picker = a.icon_picker.as_ref()?;
        let area = match parse(target) {
            Some(spot) => picker.area_of(spot),
            // Left of the card.
            None => [0.0, 0.0, picker.layout.card[0], picker.layout.card[1]],
        };
        let scale = a.g.dpi().max(96.0) / 96.0;
        Some(area.map(|edge| edge * scale))
    });
    let Some([left, top, right, bottom]) = area.flatten() else {
        return;
    };
    let x = ((left + right) * 0.5) as i32;
    let y = ((top + bottom) * 0.5) as i32;
    let point = LPARAM(((y << 16) | (x & 0xffff)) as isize);
    // SAFETY: messages to the Dev window of this thread.
    unsafe {
        let _ = PostMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), point);
        let _ = PostMessageW(hwnd, WM_LBUTTONUP, WPARAM(0), point);
    }
}

fn parse(target: &str) -> Option<Spot> {
    let (kind, index) = target.split_once(',').unwrap_or((target, "0"));
    let index: usize = index.parse().ok()?;
    match kind {
        "page" => Page::ALL.get(index).copied().map(Spot::Page),
        "color" => Some(Spot::Color(index)),
        "cell" => Some(Spot::Cell(index)),
        "usual" => Some(Spot::Usual),
        "browse" => Some(Spot::Browse),
        "close" => Some(Spot::Close),
        _ => None,
    }
}

fn turn_wheel(hwnd: HWND, notches: i32) {
    let delta = notches * WHEEL_DELTA as i32;
    let wp = WPARAM(((delta as u16 as u32) << 16) as usize);
    // SAFETY: a message to the Dev window of this thread.
    unsafe {
        let _ = PostMessageW(hwnd, WM_MOUSEWHEEL, wp, LPARAM(0));
    }
}

fn type_text(text: &str) {
    let emoji_box = with_app(|a| Some(a.icon_picker.as_ref()?.emoji_box.as_ref()?.hwnd));
    if let Some(hwnd) = emoji_box.flatten() {
        // SAFETY: a control of this thread; the App borrow has ended.
        unsafe {
            let _ = SetWindowTextW(hwnd, &HSTRING::from(text));
        }
    }
}

fn report_state() {
    // SAFETY: only reads the focus of this thread.
    let focused_window = unsafe { GetFocus() };
    with_app(|a| {
        let Some(picker) = &a.icon_picker else {
            record(&a.diag, "icon_picker_state", &[("open", "false")]);
            return;
        };
        let box_has_keys = picker
            .emoji_box
            .as_ref()
            .is_some_and(|emoji_box| emoji_box.hwnd == focused_window);
        let title = picker.title(a.win.active().model.strings);
        record(
            &a.diag,
            "icon_picker_state",
            &[
                ("open", "true"),
                ("title", &title),
                ("page", &format!("{:?}", picker.page)),
                ("color", picker.color.as_str()),
                ("cells", &picker.cell_count().to_string()),
                ("chosen", &format!("{:?}", picker.current_cell())),
                ("changed", &picker.current.is_changed.to_string()),
                ("focus", &format!("{:?}", picker.focus)),
                ("shows_focus", &picker.shows_focus.to_string()),
                ("scroll", &format!("{:.1}", picker.scroll)),
                ("box_has_keys", &box_has_keys.to_string()),
                ("error", picker.error.as_deref().unwrap_or_default()),
            ],
        );
    });
}
