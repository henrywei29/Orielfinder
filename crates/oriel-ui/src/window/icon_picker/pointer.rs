//! While the card is open, it gets everything the mouse does.
use super::*;

/// How many rows one notch of the wheel moves.
const ROWS_PER_NOTCH: f32 = 2.0;

pub(in crate::window) fn pointer(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let is_about_the_mouse = matches!(
        msg,
        WM_MOUSEFIRST..=WM_MOUSELAST | WM_MOUSELEAVE | WM_CONTEXTMENU | WM_CAPTURECHANGED
    );
    let is_cursor = msg == WM_SETCURSOR && lp.0 as u16 == HTCLIENT as u16;
    if !(is_about_the_mouse || is_cursor) || !is_open() {
        return None;
    }
    match msg {
        WM_SETCURSOR => return Some(show_cursor(hwnd, wp)),
        WM_MOUSEMOVE => moved(hwnd, position(lp)),
        WM_MOUSELEAVE => hover(None),
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => left_down(hwnd, position(lp)),
        WM_LBUTTONUP => left_up(hwnd, position(lp)),
        WM_RBUTTONDOWN | WM_MBUTTONDOWN => close_if_outside(position(lp)),
        WM_MOUSEWHEEL => {
            let notches = f32::from((wp.0 >> 16) as u16 as i16) / WHEEL_DELTA as f32;
            with_picker(|picker| picker.scroll_by(-notches * ROWS_PER_NOTCH));
        }
        WM_CAPTURECHANGED => {
            with_picker(|picker| picker.pressed = None);
        }
        _ => {}
    }
    Some(LRESULT(0))
}

/// The splitters below the card would show their arrows. The text box asks its
/// parent first, and 0 lets it show its own cursor.
fn show_cursor(hwnd: HWND, wp: WPARAM) -> LRESULT {
    if wp.0 != hwnd.0 as usize {
        return LRESULT(0);
    }
    // SAFETY: a cursor of the system, which nobody has to free.
    unsafe {
        SetCursor(LoadCursorW(None, IDC_ARROW).unwrap_or_default());
    }
    LRESULT(1)
}

/// In DIP.
fn position(lp: LPARAM) -> [f32; 2] {
    let point = screen_point(lp);
    let scale = with_app(|a| a.g.dpi().max(96.0) / 96.0).unwrap_or(1.0);
    [point.x as f32 / scale, point.y as f32 / scale]
}

fn moved(hwnd: HWND, [x, y]: [f32; 2]) {
    let pressed = with_app(|a| a.icon_picker.as_ref()?.pressed).flatten();
    if let Some(Pressed::Thumb(grip)) = pressed {
        with_picker(|picker| picker.scroll_thumb_to(y - grip));
        return;
    }
    let spot = with_app(|a| a.icon_picker.as_ref()?.spot_at(x, y)).flatten();
    hover(spot);
    let mut request = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    // SAFETY: only asks for WM_MOUSELEAVE. Without it, the last part of the
    // card stays highlighted after the mouse has left the window.
    unsafe {
        let _ = TrackMouseEvent(&mut request);
    }
}

fn hover(spot: Option<Spot>) {
    with_app(|a| {
        if let Some(picker) = a.icon_picker.as_deref_mut() {
            let is_new = picker.hover != spot;
            picker.hover = spot;
            changed(a, is_new);
        }
    });
}

fn left_down(hwnd: HWND, [x, y]: [f32; 2]) {
    let is_inside = with_picker(|picker| {
        let is_inside = contains(picker.layout.card, x, y);
        picker.press(x, y);
        is_inside
    });
    if is_inside == Some(false) {
        close();
    } else {
        // SAFETY: this thread owns the window. The App borrow has ended, as
        // the call sends WM_CAPTURECHANGED to who had the mouse before.
        unsafe {
            SetCapture(hwnd);
        }
    }
}

fn left_up(hwnd: HWND, [x, y]: [f32; 2]) {
    let clicked = with_picker(|picker| {
        let pressed = picker.pressed.take()?;
        let spot = picker.spot_at(x, y)?;
        (pressed == Pressed::Spot(spot)).then_some(spot)
    });
    release_capture(hwnd);
    if let Some(spot) = clicked.flatten() {
        activate(spot);
    }
}

fn close_if_outside([x, y]: [f32; 2]) {
    let is_inside = with_app(|a| Some(contains(a.icon_picker.as_ref()?.layout.card, x, y)));
    if is_inside.flatten() == Some(false) {
        close();
    }
}

/// The card is closed, perhaps with a mouse button still down.
pub(super) fn release(picker: &Picker) {
    if picker.pressed.is_some() {
        release_capture(picker.window);
    }
}

fn release_capture(hwnd: HWND) {
    // SAFETY: gives up only the capture of this window. The App borrow has
    // ended, as the call sends WM_CAPTURECHANGED.
    unsafe {
        if GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
    }
}

impl Picker {
    pub(super) fn spot_at(&self, x: f32, y: f32) -> Option<Spot> {
        let is_at = |spot: &Spot| contains(self.area_of(*spot), x, y);
        if let Some(index) = self.layout.cell_at(x, y, self.scroll, self.cell_count()) {
            return Some(Spot::Cell(index));
        }
        let tools: Vec<Spot> = match self.page {
            Page::Presets => (0..COLORS.len()).map(Spot::Color).collect(),
            Page::Emoji => vec![Spot::EmojiBox],
            Page::Files => vec![Spot::Browse],
        };
        let usual = self.current.is_changed.then_some(Spot::Usual);
        Page::ALL
            .map(Spot::Page)
            .into_iter()
            .chain(tools)
            .chain(usual)
            .chain([Spot::Close])
            .find(is_at)
    }

    pub(super) fn area_of(&self, spot: Spot) -> Area {
        match spot {
            Spot::Page(page) => self.layout.pages[page as usize],
            Spot::Color(index) => self.layout.color(index),
            Spot::EmojiBox => self.layout.tools,
            Spot::Browse => self.layout.browse,
            Spot::Cell(index) => self.layout.cell(index, self.scroll),
            Spot::Usual => self.layout.usual,
            Spot::Close => self.layout.close,
        }
    }

    fn press(&mut self, x: f32, y: f32) {
        self.shows_focus = false;
        let thumb = self.layout.thumb(self.scroll, self.cell_count());
        let thumb = thumb.filter(|thumb| contains(*thumb, x, y));
        self.pressed = if let Some(thumb) = thumb {
            Some(Pressed::Thumb(y - thumb[1]))
        } else {
            self.spot_at(x, y).map(Pressed::Spot)
        };
        if let Some(Pressed::Spot(spot)) = self.pressed {
            self.focus = spot;
        }
    }

    fn scroll_by(&mut self, rows: f32) {
        self.set_scroll(self.scroll + rows * self.layout.cell);
    }

    fn scroll_thumb_to(&mut self, top: f32) {
        self.set_scroll(self.layout.scroll_for_thumb(top, self.cell_count()));
    }

    pub(super) fn set_scroll(&mut self, scroll: f32) {
        let max_scroll = self.layout.max_scroll(self.cell_count());
        self.scroll = scroll.clamp(0.0, max_scroll);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picker(page: Page) -> Picker {
        let mut picker = Picker::new(HWND::default(), vec![r"D:\games".into()]);
        picker.layout = Layout::new([1100.0, 420.0], 90.0, 70.0);
        picker.show_page(page);
        picker
    }

    fn middle([left, top, right, bottom]: Area) -> [f32; 2] {
        [(left + right) * 0.5, (top + bottom) * 0.5]
    }

    #[test]
    fn every_part_is_found_where_it_is_drawn() {
        for page in Page::ALL {
            let mut picker = picker(page);
            picker.current.is_changed = true;
            let tool = match page {
                Page::Presets => Spot::Color(3),
                Page::Emoji => Spot::EmojiBox,
                Page::Files => Spot::Browse,
            };
            for spot in [Spot::Page(Page::Files), tool, Spot::Usual, Spot::Close] {
                let [x, y] = middle(picker.area_of(spot));
                assert_eq!(picker.spot_at(x, y), Some(spot));
            }
        }
        let mut picker = picker(Page::Presets);
        let [x, y] = middle(picker.area_of(Spot::Cell(9)));
        assert_eq!(picker.spot_at(x, y), Some(Spot::Cell(9)));
        let [x, y] = middle(picker.area_of(Spot::Usual));
        assert_eq!(picker.spot_at(x, y), None, "there is nothing to restore");
        picker.set_scroll(20.0);
        let [x, y] = middle(picker.area_of(Spot::Cell(9)));
        assert_eq!(picker.spot_at(x, y), Some(Spot::Cell(9)));
    }

    #[test]
    fn the_wheel_and_the_thumb_scroll_no_further_than_the_icons() {
        let mut picker = picker(Page::Presets);
        let max_scroll = picker.layout.max_scroll(picker.cell_count());
        assert!(max_scroll > 0.0);
        picker.scroll_by(1.0);
        assert_eq!(picker.scroll, picker.layout.cell);
        picker.scroll_by(1000.0);
        assert_eq!(picker.scroll, max_scroll);

        let [x, y] = middle(
            picker
                .layout
                .thumb(max_scroll, picker.cell_count())
                .unwrap(),
        );
        picker.press(x, y);
        let Some(Pressed::Thumb(grip)) = picker.pressed else {
            panic!("{:?}", picker.pressed);
        };
        picker.scroll_thumb_to(y - grip);
        assert!((picker.scroll - max_scroll).abs() < 0.1, "it does not jump");
        picker.scroll_thumb_to(-1000.0);
        assert_eq!(picker.scroll, 0.0);
    }
}
