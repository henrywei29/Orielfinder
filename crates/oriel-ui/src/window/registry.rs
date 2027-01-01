//! Pure process-wide window registry and activation queue (M5.3, prd decision
//! 2): window numbers, most-recently-activated dispatch target, primary flag,
//! session owner, tab-strip rects (M5.4 docking), and the queue of forwarded
//! requests that arrive before the primary window is ready (in order, with a
//! safety valve). No Win32 here; `hub.rs` owns the locking and the messages.
use std::{collections::VecDeque, path::PathBuf};

pub type WindowNo = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Main,
    Tool(ToolKind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    ActionLog,
    QuickLook,
    Settings,
    Onboarding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenTool {
    Spawn,
    Activate(isize),
    Starting,
}

pub fn open_tool<T>(registry: &Registry<T>, kind: ToolKind) -> OpenTool {
    match registry.tool(kind) {
        None => OpenTool::Spawn,
        Some(entry) if entry.hwnd == 0 => OpenTool::Starting,
        Some(entry) => OpenTool::Activate(entry.hwnd),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub no: WindowNo,
    /// Raw HWND (0 until the window exists).
    pub hwnd: isize,
    pub thread: u32,
    pub kind: Kind,
    pub primary: bool,
    /// Activation order; the highest non-closed main window receives requests.
    pub activated: u64,
    /// Tab-strip viewport in screen pixels `[left, top, right, bottom]`.
    pub strip: [i32; 4],
    /// The folder that is open in a main window. Empty if it shows something else.
    pub folder: PathBuf,
    pub closed: bool,
    pub hidden: bool,
    closing: bool,
}

impl Entry {
    fn open_main(&self) -> bool {
        self.kind == Kind::Main && self.hwnd != 0 && !self.closed && !self.closing
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CloseToTray {
    Hide,
    Close,
}

pub(super) fn close_to_tray(
    setting: bool,
    available: bool,
    exiting: bool,
    kind: Kind,
    other_visible: usize,
) -> CloseToTray {
    if setting && available && !exiting && kind == Kind::Main && other_visible == 0 {
        CloseToTray::Hide
    } else {
        CloseToTray::Close
    }
}

/// Requests held before the primary window is ready are bounded; the oldest
/// survive (order matters more than the newest duplicate launch).
pub const QUEUE_LIMIT: usize = 64;

#[derive(Debug)]
pub struct Registry<T> {
    entries: Vec<Entry>,
    next_no: WindowNo,
    clock: u64,
    ready: bool,
    session_owner: Option<WindowNo>,
    pub(super) exiting: bool,
    queue: VecDeque<T>,
}

impl<T> Default for Registry<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            next_no: 1,
            clock: 0,
            ready: false,
            session_owner: None,
            exiting: false,
            queue: VecDeque::new(),
        }
    }
}

impl<T> Registry<T> {
    /// A number for a window about to be created (the primary gets 1).
    pub fn reserve(&mut self) -> WindowNo {
        let no = self.next_no;
        self.next_no += 1;
        no
    }
    /// Registers a created window as the most recently activated one.
    pub fn register(&mut self, no: WindowNo, hwnd: isize, thread: u32, primary: bool, kind: Kind) {
        let primary = primary && kind == Kind::Main;
        if primary {
            self.session_owner = Some(no);
        }
        self.clock += 1;
        self.entries.retain(|e| e.no != no);
        self.entries.push(Entry {
            no,
            hwnd,
            thread,
            kind,
            primary,
            activated: self.clock,
            strip: [0; 4],
            folder: PathBuf::new(),
            closed: false,
            hidden: false,
            closing: false,
        });
    }
    pub fn activated(&mut self, no: WindowNo) {
        self.clock += 1;
        let clock = self.clock;
        if let Some(e) = self.entries.iter_mut().find(|e| e.no == no) {
            e.activated = clock;
        }
    }
    pub fn set_strip(&mut self, no: WindowNo, strip: [i32; 4]) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.no == no) {
            e.strip = strip;
        }
    }
    pub(super) fn set_folder(&mut self, no: WindowNo, folder: PathBuf) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.no == no) {
            entry.folder = folder;
        }
    }
    /// The folder in the main window that was used last. Another window that was used
    /// before does not count.
    pub(super) fn last_folder(&self) -> Option<PathBuf> {
        let folder = self.targets().into_iter().next()?.folder;
        (!folder.as_os_str().is_empty()).then_some(folder)
    }
    pub(super) fn set_hidden(&mut self, no: WindowNo, hidden: bool) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.no == no) {
            entry.hidden = hidden;
        }
    }
    pub(super) fn session_owner(&self) -> Option<WindowNo> {
        self.session_owner
    }

    fn transfer_session_owner(&mut self, from: WindowNo) -> Option<WindowNo> {
        if self.session_owner != Some(from) {
            return None;
        }
        self.session_owner = if self.exiting {
            None
        } else {
            self.entries
                .iter()
                .filter(|e| e.open_main())
                .max_by_key(|e| e.activated)
                .map(|e| e.no)
        };
        self.session_owner
    }

    /// Reserve this close under the registry lock so simultaneous closes
    /// agree on the last visible main window.
    pub(super) fn begin_close(
        &mut self,
        no: WindowNo,
        setting: bool,
        available: bool,
    ) -> CloseToTray {
        let other_visible = self
            .entries
            .iter()
            .filter(|e| e.no != no && !e.hidden && e.open_main())
            .count();
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.no == no && !e.closed && !e.closing)
        else {
            return CloseToTray::Close;
        };
        let setting = setting || super::downloads::direct::active();
        let answer = close_to_tray(setting, available, self.exiting, entry.kind, other_visible);
        match answer {
            CloseToTray::Hide => entry.hidden = true,
            CloseToTray::Close => entry.closing = true,
        }
        if answer == CloseToTray::Close
            && !self
                .entries
                .iter()
                .any(|e| e.kind == Kind::Main && !e.closed && !e.closing)
        {
            self.exiting = true;
        }
        answer
    }
    /// The window finished saving before destruction. Only now hand off ownership.
    pub(super) fn close(&mut self, no: WindowNo) -> Option<WindowNo> {
        if let Some(e) = self.entries.iter_mut().find(|e| e.no == no) {
            e.closed = true;
        }
        self.transfer_session_owner(no)
    }
    /// Return whether cleanup left the registry empty and any fallback transfer.
    pub(super) fn remove(&mut self, no: WindowNo) -> (bool, Option<WindowNo>) {
        self.entries.retain(|e| e.no != no);
        (self.entries.is_empty(), self.transfer_session_owner(no))
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn get(&self, no: WindowNo) -> Option<&Entry> {
        self.entries.iter().find(|e| e.no == no)
    }
    pub(super) fn window_for_hwnd(&self, hwnd: isize) -> Option<WindowNo> {
        self.entries
            .iter()
            .find(|e| e.hwnd == hwnd && hwnd != 0 && !e.closed && !e.closing)
            .map(|e| e.no)
    }
    pub fn open_count(&self) -> usize {
        self.entries.iter().filter(|e| !e.closed).count()
    }
    pub fn tool(&self, kind: ToolKind) -> Option<Entry> {
        self.entries
            .iter()
            .find(|e| !e.closed && e.kind == Kind::Tool(kind))
            .cloned()
    }
    pub fn main_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| !e.closed && e.kind == Kind::Main)
            .count()
    }
    pub fn tools_to_close_after_main_closed(&self) -> Vec<isize> {
        if self.main_count() != 0 {
            return Vec::new();
        }
        self.entries
            .iter()
            .filter(|e| !e.closed && matches!(e.kind, Kind::Tool(_)) && e.hwnd != 0)
            .map(|e| e.hwnd)
            .collect()
    }
    pub(super) fn shortcut_windows(&self) -> Vec<isize> {
        self.entries
            .iter()
            .filter(|entry| entry.hwnd != 0 && !entry.closing)
            .map(|entry| entry.hwnd)
            .collect()
    }

    /// A secondary reserves its number before its thread creates the HWND.
    pub(super) fn starting_main(&self) -> Option<WindowNo> {
        self.entries
            .iter()
            .rev()
            .find(|e| e.kind == Kind::Main && e.hwnd == 0 && !e.closed && !e.closing)
            .map(|e| e.no)
    }

    /// Dispatch targets, most recently activated first (open main windows).
    pub fn targets(&self) -> Vec<Entry> {
        let mut open: Vec<_> = self
            .entries
            .iter()
            .filter(|e| e.open_main())
            .cloned()
            .collect();
        open.sort_by_key(|e| std::cmp::Reverse(e.activated));
        open
    }

    pub(super) fn settings_targets(&self) -> Vec<Entry> {
        self.entries
            .iter()
            .filter(|e| e.hwnd != 0 && !e.closed && !e.closing)
            .cloned()
            .collect()
    }
    #[cfg(test)]
    pub fn most_recent(&self) -> Option<Entry> {
        self.targets().into_iter().next()
    }
    /// HWND of an open, created window.
    pub fn hwnd_of(&self, no: WindowNo) -> Option<isize> {
        self.entries
            .iter()
            .find(|e| e.no == no && !e.closed && e.hwnd != 0)
            .map(|e| e.hwnd)
    }
    #[cfg(test)]
    pub fn is_open(&self, no: WindowNo) -> bool {
        self.hwnd_of(no).is_some()
    }
    /// Dock target under a screen point (M5.4, fixes 02 #11): the open main
    /// window whose real tab-strip rect contains it, `exclude` (the dragged
    /// window) skipped; overlapping strips → the most recently activated.
    pub fn window_at(&self, point: [i32; 2], exclude: WindowNo) -> Option<Entry> {
        self.entries
            .iter()
            .filter(|e| {
                let r = e.strip;
                e.no != exclude
                    && !e.closed
                    && !e.closing
                    && !e.hidden
                    && e.hwnd != 0
                    && e.kind == Kind::Main
                    && r[2] > r[0]
                    && r[3] > r[1]
                    && point[0] >= r[0]
                    && point[0] < r[2]
                    && point[1] >= r[1]
                    && point[1] < r[3]
            })
            .max_by_key(|e| e.activated)
            .cloned()
    }
    pub fn is_ready(&self) -> bool {
        self.ready
    }
    /// A forwarded request: `Some` = dispatch now, `None` = queued (or dropped
    /// past the bound) until the primary window is ready.
    pub fn submit(&mut self, request: T) -> Option<T> {
        if self.ready {
            return Some(request);
        }
        if self.queue.len() < QUEUE_LIMIT {
            self.queue.push_back(request);
        }
        None
    }
    /// The primary window consumed its startup arguments (or the 15 s valve
    /// fired): every queued request, in arrival order, exactly once.
    pub fn mark_ready(&mut self) -> Vec<T> {
        if self.ready {
            return Vec::new();
        }
        self.ready = true;
        self.queue.drain(..).collect()
    }
    pub fn queued(&self) -> usize {
        self.queue.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_main_window_that_is_starting_can_be_waited_for() {
        let mut r = Registry::<()>::default();
        r.register(1, 10, 1, true, Kind::Main);
        r.register(2, 0, 0, false, Kind::Main);
        assert_eq!(r.starting_main(), Some(2));
        r.begin_close(2, false, false);
        assert_eq!(r.starting_main(), None);
        r.register(3, 0, 0, false, Kind::Tool(ToolKind::Settings));
        assert_eq!(r.starting_main(), None);
    }

    #[test]
    fn final_close_stops_forwarding_but_a_starting_secondary_keeps_the_hub_live() {
        let mut r = Registry::<()>::default();
        r.register(1, 10, 1, true, Kind::Main);
        r.register(2, 0, 0, false, Kind::Main);
        assert_eq!(r.begin_close(1, false, false), CloseToTray::Close);
        assert!(!r.exiting, "a reserved secondary is still starting");
        r.register(2, 20, 2, false, Kind::Main);
        assert_eq!(r.begin_close(2, false, false), CloseToTray::Close);
        assert!(r.exiting);
        assert!(r.targets().is_empty());
    }

    #[test]
    fn numbers_primary_first_and_most_recent_activation_wins() {
        let mut r = Registry::<u32>::default();
        let a = r.reserve();
        let b = r.reserve();
        let c = r.reserve();
        assert_eq!((a, b, c), (1, 2, 3));
        r.register(a, 10, 1, true, Kind::Main);
        r.register(b, 20, 2, false, Kind::Main);
        assert_eq!(r.most_recent().unwrap().no, b, "newest window is active");
        r.activated(a);
        assert_eq!(r.most_recent().unwrap().no, a);
        r.register(c, 30, 3, false, Kind::Main);
        assert_eq!(
            r.targets().iter().map(|e| e.no).collect::<Vec<_>>(),
            [3, 1, 2]
        );
        assert!(r.get(a).unwrap().primary);
        assert!(!r.get(c).unwrap().primary);
        // A window without an HWND yet is never a target.
        let d = r.reserve();
        r.register(d, 0, 4, false, Kind::Main);
        assert_eq!(r.most_recent().unwrap().no, c);
    }

    #[test]
    fn session_owner_transfers_after_the_closing_owner_can_save() {
        let mut r = Registry::<()>::default();
        let primary = r.reserve();
        let secondary = r.reserve();
        r.register(primary, 10, 1, true, Kind::Main);
        r.register(secondary, 20, 2, false, Kind::Main);
        assert_eq!(r.session_owner(), Some(1));
        assert_eq!(r.begin_close(primary, true, true), CloseToTray::Close);
        assert_eq!(r.session_owner(), Some(primary));
        assert_eq!(r.close(primary), Some(secondary));
        assert_eq!(r.session_owner(), Some(secondary));
        r.register(3, 30, 3, false, Kind::Tool(ToolKind::ActionLog));
        r.register(4, 0, 4, false, Kind::Main);
        assert_eq!(r.close(secondary), None);
        assert_eq!(r.session_owner(), None);
    }

    #[test]
    fn session_owner_transfer_uses_activation_and_includes_hidden_main_windows() {
        let mut r = Registry::<()>::default();
        r.register(1, 10, 1, true, Kind::Main);
        r.register(2, 20, 2, false, Kind::Main);
        r.register(3, 30, 3, false, Kind::Main);
        r.register(4, 40, 4, false, Kind::Tool(ToolKind::ActionLog));
        r.activated(2);
        r.set_hidden(2, true);
        r.activated(4);
        assert_eq!(r.remove(1), (false, Some(2)));
        assert_eq!(r.session_owner(), Some(2));
    }

    #[test]
    fn session_owner_transfer_skips_closing_windows_and_ignores_non_owner_closes() {
        let mut r = Registry::<()>::default();
        r.register(1, 10, 1, true, Kind::Main);
        r.register(2, 20, 2, false, Kind::Main);
        r.register(3, 30, 3, false, Kind::Main);
        r.register(4, 40, 4, false, Kind::Main);
        assert_eq!(r.begin_close(4, true, true), CloseToTray::Close);
        assert_eq!(r.close(3), None);
        assert_eq!(r.session_owner(), Some(1));
        assert_eq!(r.close(1), Some(2));
        assert_eq!(r.session_owner(), Some(2));
    }

    #[test]
    fn session_owner_stays_on_hide_and_does_not_transfer_during_exit() {
        let mut r = Registry::<()>::default();
        r.register(1, 10, 1, true, Kind::Main);
        assert_eq!(r.begin_close(1, true, true), CloseToTray::Hide);
        assert_eq!(r.session_owner(), Some(1));
        r.register(2, 20, 2, false, Kind::Main);
        r.exiting = true;
        assert_eq!(r.begin_close(1, true, true), CloseToTray::Close);
        assert_eq!(r.session_owner(), Some(1));
        assert_eq!(r.close(1), None);
        assert_eq!(r.session_owner(), None);
    }

    #[test]
    fn closed_windows_are_skipped_and_the_last_removal_reports_empty() {
        let mut r = Registry::<u32>::default();
        r.register(1, 10, 1, true, Kind::Main);
        r.register(2, 20, 2, false, Kind::Main);
        r.close(2);
        assert_eq!(r.most_recent().unwrap().no, 1);
        assert_eq!(r.open_count(), 1);
        // The primary closes first: the secondary keeps the process alive.
        r.close(1);
        assert!(r.most_recent().is_none());
        assert_eq!(r.remove(1), (false, None));
        assert_eq!(r.remove(2), (true, None));
        assert!(r.is_empty());
    }

    #[test]
    fn the_last_folder_is_the_one_of_the_main_window_that_was_used_last() {
        let mut r = Registry::<u32>::default();
        assert_eq!(r.last_folder(), None);
        r.register(1, 10, 1, true, Kind::Main);
        r.register(2, 20, 2, false, Kind::Main);
        r.register(3, 30, 3, false, Kind::Tool(ToolKind::Settings));
        r.set_folder(1, r"D:\first".into());
        assert_eq!(r.last_folder(), None, "the second window shows no folder");
        r.set_folder(2, r"D:\second".into());
        assert_eq!(r.last_folder(), Some(r"D:\second".into()));
        r.activated(1);
        assert_eq!(r.last_folder(), Some(r"D:\first".into()));
        r.close(1);
        assert_eq!(r.last_folder(), Some(r"D:\second".into()));
    }

    #[test]
    fn strip_rects_follow_their_window() {
        let mut r = Registry::<u32>::default();
        r.register(1, 10, 1, true, Kind::Main);
        r.set_strip(1, [8, 0, 500, 40]);
        r.set_strip(9, [1, 1, 1, 1]); // unknown window: ignored
        assert_eq!(r.get(1).unwrap().strip, [8, 0, 500, 40]);
    }

    #[test]
    fn dock_target_lookup_uses_real_strips_skips_self_and_closed_and_prefers_recent() {
        let mut r = Registry::<u32>::default();
        r.register(1, 10, 1, true, Kind::Main);
        r.register(2, 20, 2, false, Kind::Main);
        r.register(3, 30, 3, false, Kind::Main);
        r.set_strip(1, [8, 0, 800, 60]);
        r.set_strip(2, [500, 30, 1300, 90]);
        r.set_strip(3, [2000, 0, 2600, 60]);
        // Outside every strip (incl. the caption buttons right of a strip).
        assert!(r.window_at([900, 10], 0).is_none());
        assert!(r.window_at([100, 60], 0).is_none(), "bottom edge exclusive");
        assert_eq!(r.window_at([100, 10], 0).unwrap().no, 1);
        // Overlap of 1 and 2: the most recently activated (2) wins…
        assert_eq!(r.window_at([600, 40], 0).unwrap().no, 2);
        r.activated(1);
        assert_eq!(r.window_at([600, 40], 0).unwrap().no, 1);
        // …the dragged window itself is excluded.
        assert_eq!(r.window_at([600, 40], 1).unwrap().no, 2);
        // Closed windows and windows without HWND / strip are never targets.
        r.close(2);
        assert!(r.window_at([1200, 40], 0).is_none());
        assert!(!r.is_open(2) && r.is_open(3));
        let d = r.reserve();
        r.register(d, 0, 4, false, Kind::Main);
        r.set_strip(d, [0, 0, 3000, 3000]);
        assert_eq!(r.window_at([2100, 10], 0).unwrap().no, 3);
        assert_eq!(r.hwnd_of(3), Some(30));
        assert_eq!(r.hwnd_of(d), None);
        r.register(5, 50, 5, false, Kind::Main);
        assert!(r.window_at([5, 5], 0).is_none(), "no strip published yet");
    }

    #[test]
    fn forwarding_still_targets_a_main_window_in_the_tray() {
        let mut registry = Registry::<()>::default();
        let no = registry.reserve();
        registry.register(no, 7, 1, true, Kind::Main);
        registry.set_hidden(no, true);
        assert_eq!(registry.targets()[0].no, no);
    }

    #[test]
    fn activation_queue_keeps_order_until_ready_then_dispatches_directly() {
        let mut r = Registry::<u32>::default();
        assert_eq!(r.submit(1), None);
        assert_eq!(r.submit(2), None);
        assert_eq!(r.submit(3), None);
        assert_eq!(r.queued(), 3);
        assert_eq!(r.mark_ready(), vec![1, 2, 3]);
        // Ready gate (or the 15 s valve) applies only once.
        assert!(r.mark_ready().is_empty());
        assert_eq!(r.submit(4), Some(4));
        assert_eq!(r.queued(), 0);
    }

    #[test]
    fn activation_queue_is_bounded_and_keeps_the_oldest() {
        let mut r = Registry::<usize>::default();
        for i in 0..QUEUE_LIMIT + 5 {
            assert_eq!(r.submit(i), None);
        }
        let drained = r.mark_ready();
        assert_eq!(drained.len(), QUEUE_LIMIT);
        assert_eq!(drained[0], 0);
        assert_eq!(*drained.last().unwrap(), QUEUE_LIMIT - 1);
    }
}

#[cfg(test)]
mod tool_tests {
    use super::*;

    #[test]
    fn singleton_reservation_becomes_activatable_and_tools_are_never_targets() {
        let mut r = Registry::<()>::default();
        let main = r.reserve();
        r.register(main, 10, 1, true, Kind::Main);
        r.set_strip(main, [0, 0, 100, 100]);
        let kind = ToolKind::ActionLog;
        assert_eq!(open_tool(&r, kind), OpenTool::Spawn);
        let tool = r.reserve();
        r.register(tool, 0, 0, false, Kind::Tool(kind));
        assert_eq!(r.tool(kind).unwrap().hwnd, 0);
        assert_eq!(open_tool(&r, kind), OpenTool::Starting);
        r.register(tool, 20, 2, false, Kind::Tool(kind));
        r.set_strip(tool, [0, 0, 100, 100]);
        r.activated(tool);
        assert_eq!(open_tool(&r, kind), OpenTool::Activate(20));
        assert_eq!(r.targets().len(), 1);
        assert_eq!(r.most_recent().unwrap().no, main);
        assert_eq!(r.window_at([50, 50], 0).unwrap().no, main);
        assert!(r.window_at([50, 50], main).is_none());
    }

    #[test]
    fn m91_settings_include_tools_and_hidden_windows_but_skip_uncreated_and_closed() {
        let mut registry = Registry::<()>::default();
        registry.register(1, 10, 1, true, Kind::Main);
        registry.register(2, 20, 2, false, Kind::Tool(ToolKind::ActionLog));
        registry.register(3, 0, 3, false, Kind::Main);
        registry.set_hidden(1, true);
        assert_eq!(registry.settings_targets().len(), 2);
        registry.close(2);
        assert_eq!(
            registry
                .settings_targets()
                .iter()
                .map(|e| e.no)
                .collect::<Vec<_>>(),
            [1]
        );
    }

    #[test]
    fn only_the_last_main_close_requests_tool_shutdown() {
        let mut r = Registry::<()>::default();
        r.register(1, 10, 1, true, Kind::Main);
        r.register(2, 20, 2, false, Kind::Main);
        r.register(3, 30, 3, false, Kind::Tool(ToolKind::ActionLog));
        r.close(1);
        assert_eq!(r.main_count(), 1);
        assert!(r.tools_to_close_after_main_closed().is_empty());
        r.remove(2);
        assert_eq!(r.main_count(), 0);
        assert_eq!(r.tools_to_close_after_main_closed(), [30]);
        r.register(4, 40, 4, false, Kind::Main);
        assert!(r.tools_to_close_after_main_closed().is_empty());
        r.close(4);
        assert_eq!(r.tools_to_close_after_main_closed(), [30]);
        r.close(3);
        assert!(r.tools_to_close_after_main_closed().is_empty());
        assert_eq!(open_tool(&r, ToolKind::ActionLog), OpenTool::Spawn);
    }
}
