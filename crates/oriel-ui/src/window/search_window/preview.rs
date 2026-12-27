//! The preview beside the window. A main window shows it with Quick Look, on its own
//! thread. This side only says which item and where, and learns what became of it.

use super::{native, opening::Closing, report_failure, rows::Row, thread::SearchWindow};
use crate::{
    geometry::Rect,
    window::{
        hub::{self, Forward},
        platform,
        preview::quicklook::{can_show, Answer, Ask, Caller, Item, SearchPreview},
        registry::WindowNo,
    },
};
use oriel_preview::DEBOUNCE_MS;
use windows::Win32::Foundation::HWND;

/// While the user holds a key down, only the item where they stop is read.
pub(super) const CHANGE_PREVIEW: usize = 0x5C04;
/// Windows needs a moment until the next window is the one in front.
pub(super) const CHECK_FRONT: usize = 0x5C05;
const CHECK_FRONT_MS: u32 = 100;

#[derive(Debug, Default)]
pub(super) struct Preview {
    /// While the user wants to see the selected items.
    on: Option<On>,
    /// Of the last preview that was opened.
    ticket: u32,
}

#[derive(Debug)]
struct On {
    /// `None` if nothing is selected, or something without a preview.
    selected: Option<Item>,
    shown: Option<Shown>,
}

#[derive(Debug)]
struct Shown {
    ticket: u32,
    place: Rect,
    item: Item,
    /// The main window that shows it.
    main: WindowNo,
    /// Once it is on the screen.
    hwnd: Option<isize>,
}

/// Where the next preview can open.
#[derive(Clone, Copy, Debug)]
struct Host {
    main: WindowNo,
    place: Rect,
}

/// What a main window has to be told.
#[derive(Debug)]
struct Order {
    main: WindowNo,
    ticket: u32,
    ask: Ask,
}

impl Preview {
    pub fn is_on(&self) -> bool {
        self.on.is_some()
    }

    pub fn turn_on(&mut self, selected: Item) {
        self.on = Some(On {
            selected: Some(selected),
            shown: None,
        });
    }

    fn turn_off(&mut self) -> Option<Order> {
        self.on.take()?.close()
    }

    /// True if this is another item than before.
    fn select(&mut self, item: Option<Item>) -> bool {
        let Some(on) = &mut self.on else {
            return false;
        };
        let is_new = on.selected != item;
        on.selected = item;
        is_new
    }

    /// Brings the preview up to date. Without an item its window goes away, and comes back
    /// with the next one.
    fn follow(&mut self, host: Option<Host>) -> Option<Order> {
        let on = self.on.as_mut()?;
        let Some(item) = on.selected.clone() else {
            return on.close();
        };
        if let Some(shown) = &mut on.shown {
            if shown.item == item {
                return None;
            }
            shown.item = item.clone();
            return Some(shown.order(Ask::Show(item)));
        }
        let Host { main, place } = host?;
        self.ticket = self.ticket.wrapping_add(1);
        let shown = Shown {
            ticket: self.ticket,
            item: item.clone(),
            main,
            place,
            hwnd: None,
        };
        let order = shown.order(Ask::Open { item, place });
        on.shown = Some(shown);
        Some(order)
    }

    fn move_to(&mut self, place: Rect) -> Option<Order> {
        let shown = self.on.as_mut()?.shown.as_mut()?;
        if shown.place == place {
            return None;
        }
        shown.place = place;
        Some(shown.order(Ask::MoveTo(place)))
    }

    /// Notes the answer, unless it is about an earlier preview.
    fn answered(&mut self, ticket: u32, answer: Answer) -> bool {
        let shown = self.on.as_mut().and_then(|on| on.shown.as_mut());
        let Some(shown) = shown.filter(|shown| shown.ticket == ticket) else {
            return false;
        };
        match answer {
            Answer::Shown { hwnd } => shown.hwnd = Some(hwnd),
            Answer::LostFront => {}
            Answer::Closed => self.on = None,
        }
        true
    }

    fn is_window(&self, hwnd: HWND) -> bool {
        let shown = self.on.as_ref().and_then(|on| on.shown.as_ref());
        shown.is_some_and(|shown| shown.hwnd == Some(hwnd.0 as isize))
    }
}

impl On {
    fn close(&mut self) -> Option<Order> {
        self.shown.take().map(|shown| shown.order(Ask::Close))
    }
}

impl Shown {
    fn order(&self, ask: Ask) -> Order {
        Order {
            main: self.main,
            ticket: self.ticket,
            ask,
        }
    }
}

/// Programs and settings have nothing to look into.
fn item(row: &Row) -> Option<Item> {
    let file = row.file().filter(|file| can_show(&file.path))?;
    Some(Item {
        path: file.path.clone(),
        is_dir: file.is_dir,
    })
}

impl SearchWindow {
    pub fn toggle_preview(&mut self) {
        if self.preview.is_on() {
            self.turn_preview_off();
            return;
        }
        let settings = self.store.snapshot();
        let is_allowed = settings.bool_value("EnableQuickLook").unwrap_or(true);
        if !is_allowed || hub::last_main().is_none() {
            return;
        }
        if let Some(item) = self.selected_item() {
            self.preview.turn_on(item);
            self.place_again();
            self.change_preview();
        }
    }

    pub fn turn_preview_off(&mut self) {
        self.close_preview();
        self.place_again();
    }

    /// In the middle of the screen, or beside the preview.
    pub fn place_again(&mut self) {
        if let Err(error) = self.follow_changes(self.surface.screen()) {
            report_failure(&error.to_string());
        }
    }

    /// The window itself stays where it is.
    pub fn close_preview(&mut self) {
        platform::kill_timer(self.hwnd, CHANGE_PREVIEW);
        platform::kill_timer(self.hwnd, CHECK_FRONT);
        if let Some(order) = self.preview.turn_off() {
            self.send(order);
        }
    }

    /// The selection changes for many reasons, so this runs after every turn.
    pub fn follow_selection(&mut self) {
        if self.preview.is_on() && self.preview.select(self.selected_item()) {
            platform::set_timer(self.hwnd, CHANGE_PREVIEW, DEBOUNCE_MS as u32);
        }
    }

    /// The user has stopped at an item.
    pub fn change_preview(&mut self) {
        platform::kill_timer(self.hwnd, CHANGE_PREVIEW);
        let host = hub::last_main()
            .zip(self.surface.preview_place)
            .map(|(main, place)| Host { main, place });
        let was_sent = self
            .preview
            .follow(host)
            .is_none_or(|order| self.send(order));
        if !was_sent {
            // That main window has just been closed.
            self.turn_preview_off();
        }
    }

    pub fn move_preview(&mut self) {
        let Some(place) = self.surface.preview_place else {
            return;
        };
        if let Some(order) = self.preview.move_to(place) {
            if !self.send(order) {
                self.turn_preview_off();
            }
        }
    }

    fn send(&self, Order { main, ticket, ask }: Order) -> bool {
        let caller = Caller {
            hwnd: self.hwnd.0 as isize,
            ticket,
        };
        hub::deliver(main, Forward::SearchPreview(SearchPreview { caller, ask }))
    }

    pub fn preview_answered(&mut self, ticket: u32, answer: Answer) {
        if !self.preview.answered(ticket, answer) {
            return;
        }
        if !self.preview.is_on() {
            self.turn_preview_off();
        } else if answer == Answer::LostFront {
            self.check_front();
        }
    }

    fn selected_item(&self) -> Option<Item> {
        self.rows().get(self.list.selected).and_then(item)
    }

    /// Whether the user is working in this window or in its preview.
    pub fn is_in_front(&self) -> bool {
        let front = native::foreground();
        front == self.hwnd || self.preview.is_window(front)
    }

    /// One of the two windows is no longer in front. The user may have gone to the other.
    pub fn check_front(&mut self) {
        if self.should_stay_open() {
            return;
        }
        if self.preview.is_on() {
            platform::set_timer(self.hwnd, CHECK_FRONT, CHECK_FRONT_MS);
        } else {
            self.close(Closing::ClickedElsewhere);
        }
    }

    pub fn check_front_at_last(&mut self) {
        platform::kill_timer(self.hwnd, CHECK_FRONT);
        if !self.should_stay_open() {
            self.close(Closing::ClickedElsewhere);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACE: Rect = Rect::new(900, 200, 1700, 800);
    const HOST: Option<Host> = Some(Host {
        main: 1,
        place: PLACE,
    });
    const WINDOW: isize = 77;

    fn file(name: &str) -> Item {
        Item {
            path: format!(r"D:\{name}").into(),
            is_dir: false,
        }
    }

    /// With a preview of this file on the screen.
    fn showing(name: &str) -> Preview {
        let mut preview = Preview::default();
        preview.turn_on(file(name));
        let order = preview.follow(HOST).unwrap();
        preview.answered(order.ticket, Answer::Shown { hwnd: WINDOW });
        preview
    }

    fn is_window(preview: &Preview, hwnd: isize) -> bool {
        preview.is_window(HWND(hwnd as *mut _))
    }

    fn shows(order: Option<Order>, name: &str) -> bool {
        matches!(order, Some(Order { ask: Ask::Show(item), .. }) if item == file(name))
    }

    #[test]
    fn moving_reuses_the_ticket_and_only_sends_a_changed_place_once() {
        let mut preview = showing("a");
        let place = Rect::new(-900, 0, -100, 600);
        assert!(preview.move_to(PLACE).is_none());
        let order = preview.move_to(place).unwrap();
        assert_eq!(order.ticket, preview.ticket);
        assert_eq!(order.main, 1);
        assert!(matches!(order.ask, Ask::MoveTo(rect) if rect == place));
        assert!(preview.move_to(place).is_none());
    }

    #[test]
    fn nothing_moves_until_an_open_has_been_sent() {
        let mut preview = Preview::default();
        assert!(preview.move_to(PLACE).is_none());
        preview.turn_on(file("a"));
        assert!(preview.move_to(PLACE).is_none());
    }

    #[test]
    fn it_opens_with_the_selected_file_at_its_place() {
        let mut preview = Preview::default();
        assert!(preview.follow(HOST).is_none());
        preview.turn_on(file("a"));
        let order = preview.follow(HOST).unwrap();
        assert_eq!(order.main, 1);
        assert!(
            matches!(order.ask, Ask::Open { item, place } if item == file("a") && place == PLACE)
        );
        assert!(preview.follow(HOST).is_none(), "once is enough");
    }

    #[test]
    fn only_the_item_where_the_user_stops_is_shown() {
        let mut preview = showing("a");
        for name in ["b", "c", "d"] {
            assert!(preview.select(Some(file(name))));
        }
        assert!(!preview.select(Some(file("d"))), "the same item again");
        assert!(shows(preview.follow(HOST), "d"));
        assert!(preview.follow(HOST).is_none());
    }

    #[test]
    fn going_away_and_back_again_reads_nothing() {
        let mut preview = showing("a");
        assert!(preview.select(Some(file("b"))));
        assert!(preview.select(Some(file("a"))));
        assert!(preview.follow(HOST).is_none());
    }

    #[test]
    fn without_an_item_the_window_goes_and_comes_back_with_the_next_one() {
        let mut preview = showing("a");
        assert!(preview.select(None));
        assert!(matches!(preview.follow(HOST).unwrap().ask, Ask::Close));
        assert!(preview.is_on() && !is_window(&preview, WINDOW));
        assert!(preview.follow(HOST).is_none());

        preview.select(Some(file("b")));
        let order = preview.follow(HOST).unwrap();
        assert!(matches!(order.ask, Ask::Open { item, .. } if item == file("b")));
    }

    #[test]
    fn a_change_goes_to_the_main_window_that_shows_the_preview() {
        let mut preview = showing("a");
        preview.select(Some(file("b")));
        let another = Host {
            main: 2,
            place: PLACE,
        };
        assert_eq!(preview.follow(Some(another)).unwrap().main, 1);
        assert_eq!(preview.turn_off().unwrap().main, 1);
    }

    #[test]
    fn turning_it_off_closes_only_what_is_there() {
        assert!(Preview::default().turn_off().is_none());
        let mut preview = showing("a");
        assert!(matches!(preview.turn_off().unwrap().ask, Ask::Close));
        assert!(!preview.is_on());
    }

    #[test]
    fn it_is_off_when_the_user_has_closed_it() {
        let mut preview = showing("a");
        let ticket = preview.ticket;
        preview.answered(ticket, Answer::LostFront);
        assert!(preview.is_on());
        preview.answered(ticket, Answer::Closed);
        assert!(!preview.is_on());
    }

    #[test]
    fn an_answer_about_an_earlier_preview_changes_nothing() {
        let mut preview = showing("a");
        let earlier = preview.ticket;
        preview.turn_off();
        preview.turn_on(file("a"));
        preview.follow(HOST);
        assert!(!preview.answered(earlier, Answer::Shown { hwnd: 5 }));
        assert!(!preview.answered(earlier, Answer::LostFront));
        assert!(!preview.answered(earlier, Answer::Closed));
        assert!(preview.is_on() && !is_window(&preview, 5));
        let ticket = preview.ticket;
        preview.answered(ticket, Answer::Shown { hwnd: WINDOW });
        assert!(is_window(&preview, WINDOW));
        assert!(!is_window(&preview, 5));
    }

    #[test]
    fn unc_preview_uses_the_main_window_rule() {
        let path = r"\\localhost\D$\report.txt";
        let row = Row::at(path, 0);
        assert_eq!(item(&row).is_some(), can_show(std::path::Path::new(path)));
        assert_eq!(row.file().unwrap().folder_display, r"\\localhost\D$");
    }

    #[test]
    fn files_that_would_have_to_be_downloaded_have_no_preview() {
        assert_eq!(item(&Row::at(r"D:\a", 0)), Some(file("a")));
        assert_eq!(item(&Row::at("sftp://host/a", 0)), None);
    }
}
