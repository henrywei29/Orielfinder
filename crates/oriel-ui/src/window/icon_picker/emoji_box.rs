//! The text box for emoji that are not in the list. It is a native one, so
//! input methods and the emoji panel of Windows (Win + .) work in it.
use super::*;
use windows::Win32::UI::{
    Controls::EM_SETLIMITTEXT,
    Shell::{DefSubclassProc, RemoveWindowSubclass},
};

/// The other text boxes of the window have 101 to 117.
const CONTROL_ID: usize = 120;
const FONT_SIZE: f32 = 14.0;
/// Enough for a few of the longest emoji.
const MAX_LENGTH: usize = 100;

/// What the native control has to look like.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoxState {
    pub is_shown: bool,
    pub is_focused: bool,
    /// In pixels.
    pub outline: [i32; 4],
    pub dpi: u32,
    pub hint: &'static str,
    pub name: &'static str,
}

pub fn sync() {
    let taken = with_app(|a| {
        let picker = a.icon_picker.as_deref_mut()?;
        let state = picker.box_state.clone();
        Some((picker.window, picker.emoji_box.take(), state))
    });
    let Some((window, emoji_box, state)) = taken.flatten() else {
        return;
    };
    overlay::hide_text_boxes();
    let emoji_box = match emoji_box {
        None if state.is_shown => create(window, &state),
        existing => existing,
    };
    if let Some(emoji_box) = emoji_box {
        let hwnd = emoji_box.hwnd;
        let emoji_box = update(emoji_box, &state);
        put_back(emoji_box);
        focus(window, (state.is_shown && state.is_focused).then_some(hwnd));
    } else {
        focus(window, None);
    }
}

fn create(window: HWND, state: &BoxState) -> Option<edit::EditHost> {
    let outline = rect_of(state.outline);
    let empty = [0];
    let created = edit::EditHost::create_borderless(
        window, outline, state.dpi, &empty, CONTROL_ID, subclass, FONT_SIZE,
    );
    match created {
        Ok(emoji_box) => {
            // SAFETY: a control this thread owns; no App borrow is held.
            unsafe {
                SendMessageW(
                    emoji_box.hwnd,
                    EM_SETLIMITTEXT,
                    WPARAM(MAX_LENGTH),
                    LPARAM(0),
                );
            }
            Some(emoji_box)
        }
        Err(error) => {
            report(&error);
            None
        }
    }
}

fn update(mut emoji_box: edit::EditHost, state: &BoxState) -> edit::EditHost {
    let hwnd = emoji_box.hwnd;
    if state.is_shown {
        let outline = rect_of(state.outline);
        let padding = crate::theme::metrics::FIELD_PADDING;
        let updated = emoji_box
            .update_line(outline, state.dpi, FONT_SIZE, padding)
            .and_then(|()| emoji_box.set_accessible_name(state.name));
        if let Err(error) = updated {
            report(&error);
        }
        edit::set_cue_banner(hwnd, state.hint);
    }
    let show = if state.is_shown { SW_SHOWNA } else { SW_HIDE };
    // SAFETY: a control this thread owns; no App borrow is held.
    unsafe {
        let _ = ShowWindow(hwnd, show);
    }
    emoji_box
}

fn put_back(emoji_box: edit::EditHost) {
    let mut emoji_box = Some(emoji_box);
    with_app(|a| {
        if let Some(picker) = a.icon_picker.as_deref_mut() {
            picker.emoji_box = emoji_box.take();
        }
    });
    if let Some(emoji_box) = emoji_box {
        // The card was closed in the meantime.
        destroy(emoji_box);
    }
}

/// The keys go to the text box, or to the window if `emoji_box` is `None`.
fn focus(window: HWND, emoji_box: Option<HWND>) {
    // SAFETY: only reads which window of this thread is active. To focus a
    // window in the background would bring it to the front.
    if unsafe { GetActiveWindow() } == window {
        edit::focus(emoji_box.unwrap_or(window), false);
    }
}

pub fn destroy(emoji_box: edit::EditHost) {
    edit::cancel_composition(emoji_box.hwnd);
    // SAFETY: a control this thread owns; no App borrow is held.
    unsafe {
        let _ = DestroyWindow(emoji_box.hwnd);
    }
}

fn rect_of([left, top, right, bottom]: [i32; 4]) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

fn report(problem: &windows::core::Error) {
    with_app(|a| error(&a.diag, &format!("emoji text box: {problem}")));
}

/// Whether this `WM_COMMAND` says that the text has changed.
pub(in crate::window) fn is_change(wp: WPARAM) -> bool {
    wp.0 & 0xffff == CONTROL_ID && (wp.0 >> 16) & 0xffff == EN_CHANGE as usize
}

/// Most emoji arrive in several pieces. They are all there when the message
/// posted here arrives.
pub(in crate::window) fn typed(hwnd: HWND) {
    let _ = platform::post_with(hwnd, WM_ICON_PICKER, TYPED);
}

pub fn use_text() {
    let emoji_box = with_app(|a| Some(a.icon_picker.as_ref()?.emoji_box.as_ref()?.hwnd));
    let Some(hwnd) = emoji_box.flatten() else {
        return;
    };
    if let Some(emoji) = last_emoji(&edit::text(hwnd)) {
        with_picker(|picker| picker.choose_icon(FolderIcon::Emoji(emoji)));
    }
}

/// The emoji at the end of the text, where the newest one is.
fn last_emoji(text: &str) -> Option<Emoji> {
    let text = text.trim_end();
    // The longest one first: a family also ends with a single child.
    let mut ends = text.char_indices().map(|(start, _)| &text[start..]);
    ends.find_map(Emoji::parse)
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN if handle_key(hwnd, msg, wp, lp) => return LRESULT(0),
        WM_CHAR | WM_SYSCHAR if suppress_char(hwnd, msg, wp, lp) => return LRESULT(0),
        WM_SETFOCUS => tell_window(hwnd, BOX_FOCUSED),
        WM_DESTROY => uia::annotation::clear(hwnd),
        WM_NCDESTROY => {
            // SAFETY: removes exactly this callback while the control goes away.
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(subclass), 1);
            }
        }
        _ => {}
    }
    // SAFETY: everything else is up to the control.
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

pub fn tell_window(emoji_box: HWND, about: usize) {
    // SAFETY: only asks for the parent of a control this thread owns.
    if let Ok(window) = unsafe { GetParent(emoji_box) } {
        let _ = platform::post_with(window, WM_ICON_PICKER, about);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_emoji_is_used_and_long_ones_are_not_cut() {
        for (text, expected) in [
            ("🎮", Some("🎮")),
            ("🎮🎵", Some("🎵")),
            ("🎵 👨‍👩‍👧 ", Some("👨‍👩‍👧")),
            ("music 🎵", Some("🎵")),
            ("🎵 music", None),
            ("", None),
        ] {
            let emoji = last_emoji(text);
            assert_eq!(emoji.as_ref().map(Emoji::as_str), expected, "{text}");
        }
    }
}
