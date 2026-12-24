//! Reversible hides on the candidate STA. No Shell call, wait or hub lock under ACTIVE.
use super::*;
use windows::{core::w, Win32::Foundation::HANDLE};

// A property dies with the window, unlike the numerical HWND (even within the
// same Explorer thread). Never follow a recycled HWND or overwrite another hide.
const MARK: windows::core::PCWSTR = w!("OrielFolder.ExplorerTemporaryHide");
// A busy Explorer needed more than 80 ms to destroy a detached placeholder. Everything
// else is still checked on each poll, so waiting only delays giving the window back.
const DETACH: Duration = Duration::from_secs(2);
static NEXT: AtomicUsize = AtomicUsize::new(1);
static ACTIVE: Mutex<Vec<Arc<Cover>>> = Mutex::new(Vec::new());

pub(super) struct Cover {
    id: isize,
    pid: u32,
    tid: u32,
    tab: isize,
    token: usize,
    lease: Lease,
    hiding: AtomicBool,
    returned: AtomicBool,
}

// Local to one guard loop on the candidate STA. Never renew the deadline.
pub(super) struct Detached {
    new_view: isize,
    deadline: Instant,
}

impl Children {
    fn checked_ready(
        &self,
        tab: isize,
        placeholder: Option<isize>,
        detached: &mut Option<Detached>,
        is_child: impl Fn(isize) -> bool,
        exists: impl Fn(isize) -> bool,
        rescan: impl FnOnce() -> Children,
    ) -> Check<bool> {
        let ready = self.covered_ready(tab, placeholder)?;
        let Some(old) = placeholder else {
            return Ok(ready);
        };
        if let Some(wait) = detached {
            if self.single_tab() != Ok(tab)
                || self.view != Some(wait.new_view)
                || !is_child(wait.new_view)
                || Instant::now() >= wait.deadline
            {
                return Err(("window_changed", 0));
            }
            return Ok(!exists(old));
        }
        let new = match (self.view, self.second_view) {
            // covered_ready proved this pair includes the preloaded view.
            (Some(a), Some(b)) if a == old => b,
            (Some(a), Some(_)) => a,
            // Detachment can also fall between two guard polls.
            (Some(a), None) if a != old && exists(old) => a,
            _ => return Ok(ready),
        };
        if !is_child(new) {
            return Err(("window_changed", 0));
        }
        if is_child(old) {
            return if self.second_view.is_some() {
                Ok(false)
            } else {
                Err(("window_changed", 0))
            };
        }
        // Explorer can detach the placeholder before destroying it. Pin the
        // replacement and let the normal guard poll recheck input and lease.
        let alive = exists(old);
        let current = rescan();
        if current.single_tab() != Ok(tab) || current.view != Some(new) || !is_child(new) {
            return Err(("window_changed", 0));
        }
        if exists(old) {
            if !alive {
                return Err(("window_changed", 0));
            }
            *detached = Some(Detached {
                new_view: new,
                deadline: Instant::now() + DETACH,
            });
        }
        Ok(false)
    }
}

pub(super) fn marked(hwnd: HWND) -> bool {
    // SAFETY: read-only property lookup. The value is an opaque number.
    unsafe { !GetPropW(hwnd, MARK).0.is_null() }
}

impl Cover {
    fn hwnd(&self) -> HWND {
        HWND(self.id as _)
    }

    fn owns_frame(&self) -> bool {
        let mut pid = 0;
        let hwnd = self.hwnd();
        // SAFETY: read-only queries. The property value is an opaque number.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid)) == self.tid
                && pid == self.pid
                && GetPropW(hwnd, MARK).0 as usize == self.token
        }
    }

    pub(super) fn current(
        &self,
        placeholder: Option<isize>,
        detached: &mut Option<Detached>,
    ) -> Check<(bool, bool)> {
        if !self.owns_frame() {
            return Err(("window_changed", 0));
        }
        let visible = !Candidate::same_frame(self.hwnd(), self.pid, self.tid, false);
        if visible && !Candidate::same_window(self.hwnd(), self.pid, self.tid) {
            return Err(("window_changed", 0));
        }
        let ready = children(self.hwnd()).checked_ready(
            self.tab,
            placeholder,
            detached,
            // SAFETY: read-only queries on enumerated handles.
            |view| unsafe { IsChild(HWND(self.tab as _), HWND(view as _)).as_bool() },
            |view| unsafe { IsWindow(HWND(view as _)).as_bool() },
            || children(self.hwnd()),
        )?;
        Ok((ready, visible))
    }

    fn start_watch(self: &Arc<Self>) -> Check<()> {
        let watch = self.clone();
        thread::Builder::new()
            .name("oriel-explorer-restore".into())
            .spawn(move || loop {
                // Keep trying while a revoked worker is blocked, without
                // flooding a stalled Explorer queue with SHOW requests.
                let delay = if !watch.lease.live.load(Ordering::Acquire) {
                    250
                } else if watch.lease.displayed.get().is_some() {
                    100
                } else {
                    20
                };
                thread::sleep(Duration::from_millis(delay));
                let mut pending = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
                let Some(i) = pending.iter().position(|c| Arc::ptr_eq(c, &watch)) else {
                    return;
                };
                if watch.finished() {
                    pending.swap_remove(i);
                    return;
                }
            })
            .map_err(|_| ("watchdog", 0))?;
        Ok(())
    }

    // Candidate STA only, after publishing the record and releasing ACTIVE.
    fn hide(&self) -> bool {
        // SAFETY: the worker checked the tagged frame immediately before
        // calling. The return value describes the *previous* visibility.
        let was_visible = unsafe { ShowWindow(self.hwnd(), SW_HIDE).as_bool() };
        self.hiding.store(false, Ordering::Release);
        was_visible
    }

    pub(super) fn returned(&self, gone: bool) -> bool {
        // Once IsWindow fails, serialize with any SHOW still in flight
        // so its result cannot arrive after the delivery decision.
        let _active = gone.then(|| ACTIVE.lock().unwrap_or_else(|e| e.into_inner()));
        self.returned.load(Ordering::Acquire)
    }

    fn finished(&self) -> bool {
        // Snapshot BEFORE posting. A HIDE that completes during an early
        // SHOW still needs a final SHOW ordered after its return.
        let hiding = self.hiding.load(Ordering::Acquire);
        let done = recover(&self.lease, self.owns_frame(), hiding, || {
            // SAFETY: only this marked lifetime. An already visible frame
            // counts even if the final SHOW fails. Keep late-HIDE recovery.
            if self.owns_frame() && unsafe { IsWindowVisible(self.hwnd()).as_bool() } {
                self.returned.store(true, Ordering::Release);
            }
            post_restore(&self.lease, &self.returned, || {
                self.owns_frame() && unsafe { ShowWindowAsync(self.hwnd(), SW_SHOWNA).as_bool() }
            })
        });
        if done && self.owns_frame() {
            // SAFETY: ACTIVE serializes removal of our own property.
            unsafe {
                let _ = RemovePropW(self.hwnd(), MARK);
            }
        }
        done
    }
}

fn post_restore(lease: &Lease, returned: &AtomicBool, post: impl FnOnce() -> bool) -> bool {
    // DESTROY can precede IsWindow becoming false. Still issue the safety
    // SHOW, but queuing it on a dying frame is not evidence of a fallback.
    // after_quit independently requires successful Quit and actual destruction.
    let destroyed = lease.destroyed.load(Ordering::Acquire);
    let posted = post();
    if posted && !destroyed {
        returned.store(true, Ordering::Release);
    }
    posted
}

#[test]
fn bug054_destroy_before_queued_show_is_not_a_return() {
    let mut events = Events::default();
    let lease = Lease {
        displayed: Arc::default(),
        live: events.shown(7, 10, 11, 1).unwrap(),
        destroyed: events.births[&7].destroyed.clone(),
        epoch: EPOCH.load(Ordering::Acquire),
        deadline: Instant::now() + Duration::from_secs(4),
    };
    events.destroyed(7);
    let returned = AtomicBool::new(false);
    assert!(recover(&lease, true, false, || post_restore(
        &lease,
        &returned,
        || true
    )));
    assert!(!returned.load(Ordering::Acquire));
}

#[test]
fn bug054_repeat_show_before_destroy_still_counts_as_fallback() {
    let mut events = Events::default();
    let lease = Lease {
        displayed: Arc::default(),
        live: events.shown(7, 10, 11, 1).unwrap(),
        destroyed: events.births[&7].destroyed.clone(),
        epoch: EPOCH.load(Ordering::Acquire),
        deadline: Instant::now() + Duration::from_secs(4),
    };
    assert!(events.shown(7, 10, 11, 2).is_none());
    events.destroyed(7);
    let returned = AtomicBool::new(false);
    assert!(recover(&lease, true, false, || post_restore(
        &lease,
        &returned,
        || true
    )));
    assert!(returned.load(Ordering::Acquire));
}

#[test]
fn bug054_destroy_during_restore_does_not_count_as_a_successful_show() {
    let lease = Lease {
        displayed: Arc::default(),
        live: Arc::new(AtomicBool::new(false)),
        destroyed: Arc::default(),
        epoch: EPOCH.load(Ordering::Acquire),
        deadline: Instant::now() + Duration::from_secs(4),
    };
    let returned = AtomicBool::new(false);
    assert!(!recover(&lease, true, false, || post_restore(
        &lease,
        &returned,
        || false
    )));
    assert!(recover(&lease, false, false, || panic!("window gone")));
    assert!(!returned.load(Ordering::Acquire));
}

#[test]
fn bug054_successful_restore_survives_a_late_hide_and_failed_retry() {
    let lease = Lease {
        displayed: Arc::default(),
        live: Arc::new(AtomicBool::new(false)),
        destroyed: Arc::default(),
        epoch: EPOCH.load(Ordering::Acquire),
        deadline: Instant::now() + Duration::from_secs(4),
    };
    let returned = AtomicBool::new(false);
    assert!(post_restore(&lease, &returned, || true));
    assert!(!post_restore(&lease, &returned, || false));
    assert!(returned.load(Ordering::Acquire));
}

// Keep the record on a failed post so a full Explorer queue can drain.
// Revocation is permanent even if the STA later returns from a blocked call.
fn recover(lease: &Lease, owned: bool, hiding: bool, show: impl FnOnce() -> bool) -> bool {
    if owned && lease.native_guard().is_ok() {
        return false;
    }
    lease.live.store(false, Ordering::Release);
    !owned || (show() && !hiding)
}

pub(in crate::window::explorer) fn restore_cancelled() {
    let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    active.retain(|c| !c.finished());
}

// The candidate STA can be blocked in Explorer for seconds. Hide the raised window
// and bring the page back from a thread of its own.
pub(super) fn opened_again(id: isize, expect_hide: Arc<AtomicBool>) {
    let cover = {
        let active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        active.iter().find(|c| c.id == id).cloned()
    };
    let Some(cover) = cover else {
        return;
    };
    let _ = thread::Builder::new()
        .name("oriel-explorer-again".into())
        .spawn(move || {
            {
                // Same order as rehide(): publish before the synchronous HIDE.
                let _active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
                if cover.lease.native_guard().is_err() || !cover.owns_frame() {
                    return;
                }
                // Whoever sets the flag owns this HIDE and its event.
                if expect_hide.swap(true, Ordering::AcqRel) {
                    return;
                }
                cover.hiding.store(true, Ordering::Release);
            }
            if !cover.hide() {
                expect_hide.store(false, Ordering::Release);
            }
            if let Some(target) = cover.lease.displayed.get() {
                let shown = recorded::deliver(target, &cover.lease, || {
                    cover.lease.native_guard().map_err(|reason| (reason, 0))
                });
                trace("again", if shown.is_ok() { "" } else { "no_ack" }, 0, None);
            }
        });
}

impl Reshow {
    fn matches_layout(
        &self,
        layout: &Children,
        tab: isize,
        in_tab: impl FnOnce(isize) -> bool,
    ) -> bool {
        layout.single_tab() == Ok(tab)
            && (self.preloaded
                || layout
                    .view
                    .is_some_and(|v| self.first_view.get() == Some(&v) && in_tab(v)))
    }
}

impl Candidate {
    pub(super) fn rehide(&self, cover: &Cover, reshow: &Reshow) -> Check<()> {
        {
            // Serialize publication with finished(), including a concurrent
            // cancellation. The watchdog must cover this synchronous call too.
            let _active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
            self.lease.native_guard().map_err(|s| (s, 0))?;
            if !cover.owns_frame() || !Self::same_window(self.hwnd(), self.pid, self.tid) {
                return Err(("window_changed", 0));
            }
            let layout = children(self.hwnd());
            if !reshow.matches_layout(&layout, cover.tab, |view| {
                // SAFETY: the original view must still belong to the sole tab.
                unsafe { IsChild(HWND(cover.tab as _), HWND(view as _)).as_bool() }
            }) {
                return Err(("reshow_layout", 0));
            }
            // opened_again() may have taken over in the meantime.
            if self.expect_hide.swap(true, Ordering::AcqRel) {
                return Ok(());
            }
            cover.hiding.store(true, Ordering::Release);
        }
        if !cover.hide() {
            self.expect_hide.store(false, Ordering::Release);
            return Err(("rehide", 0));
        }
        Ok(())
    }

    pub(super) fn hide_for_takeover(&mut self) -> Check<()> {
        // The observer receives unrelated SHOWs too. It must never tag or
        // change any window, even before it can read the fixture's caption.
        #[cfg(all(test, not(feature = "release")))]
        if self.probe.is_some() {
            return Ok(());
        }
        // A frame can be shown a little before its first Shell tab exists.
        let tab = loop {
            self.guard()?;
            match single_tab(self.hwnd()) {
                Err(("no_ShellTabWindowClass", _)) if self.tab.is_none() => {
                    thread::sleep(QUICK_CHECK);
                }
                other => break other?,
            }
        };
        if self.tab.is_some_and(|old| old != tab) {
            return Err(("tab_changed", 0));
        }
        let cover = Arc::new(Cover {
            id: self.id,
            pid: self.pid,
            tid: self.tid,
            tab,
            token: ((std::process::id() as usize) << 32) | NEXT.fetch_add(1, Ordering::Relaxed),
            lease: self.lease.clone(),
            hiding: AtomicBool::new(true),
            returned: AtomicBool::new(false),
        });
        let hwnd = self.hwnd();
        self.guard()?;
        self.front
            .borrow_mut()
            .expect(ReturnWindow::first(hwnd).map(|w| w.pid));
        {
            let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
            self.lease.native_guard().map_err(|s| (s, 0))?;
            if cover.token == 0
                || !Self::same_window(hwnd, self.pid, self.tid)
                || single_tab(hwnd)? != tab
            {
                return Err(("frame_changed", 0));
            }
            // Start independent recovery before doing anything to Explorer.
            // Even a successful Quit can be asynchronous or leave a live frame.
            cover.start_watch()?;
            // SAFETY: foreign top-level frame, checked above. SetProp copies
            // the integer. No pointer into this process is published.
            unsafe {
                if !GetPropW(hwnd, MARK).0.is_null() {
                    return Err(("already_owned", 0));
                }
                checked!("mark", SetPropW(hwnd, MARK, HANDLE(cover.token as _)));
            }
            active.push(cover.clone());
        }
        // The worker may have been descheduled during publication. Check the
        // still-visible frame, input and ownership again outside ACTIVE.
        if self.guard().is_err()
            || single_tab(hwnd).ok() != Some(tab)
            || !cover.owns_frame()
            || self.lease.native_guard().is_err()
        {
            let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
            active.retain(|c| !Arc::ptr_eq(c, &cover));
            if cover.owns_frame() {
                // SAFETY: no HIDE was issued, just discard our own marker.
                unsafe {
                    let _ = RemovePropW(hwnd, MARK);
                }
            }
            return Err(("hide", 0));
        }
        self.expect_hide.store(true, Ordering::Release);
        if let Some(r) = &self.reshow {
            r.state.store(Reshow::ARMED, Ordering::Release);
        }
        let was_visible = cover.hide();
        self.covered = Some(cover);
        if !was_visible {
            self.expect_hide.store(false, Ordering::Release);
            return Err(("hide", 0));
        }
        // Require actual invisibility and recheck input, tab and lease.
        self.guard()
    }
}

#[test]
fn bug054_fresh_reshow_requires_the_same_single_tab_and_view() {
    let r = Reshow::new(120, false);
    let mut layout = Children::default();
    layout.record(41, true);
    let matches = |layout: &Children| r.matches_layout(layout, 41, |_| true);
    assert!(!matches(&layout));
    layout.record(42, false);
    assert!(!matches(&layout));
    r.first_view.set(42).unwrap();
    assert!(matches(&layout));
    assert!(!r.matches_layout(&layout, 41, |_| false));
    assert!(!r.matches_layout(&layout, 44, |_| true));
    layout.view = Some(43);
    assert!(!matches(&layout));
    assert!(Reshow::new(120, true).matches_layout(&layout, 41, |_| unreachable!()));
    layout.record(42, false);
    assert!(!matches(&layout));
    layout.second_view = None;
    layout.view = Some(42);
    layout.record(44, true);
    assert!(!matches(&layout));
}

#[test]
fn bug053_detached_placeholder_waits_for_destruction() {
    let mut pair = Children::default();
    pair.record(41, true);
    pair.record(42, false);
    pair.record(43, false);
    let current = || {
        let mut layout = Children::default();
        layout.record(41, true);
        layout.record(43, false);
        layout
    };
    let mut wait = None;
    assert_eq!(
        pair.checked_ready(41, Some(42), &mut wait, |v| v == 43, |_| true, current),
        Ok(false)
    );
    for alive in [true, true, false] {
        assert_eq!(
            current().checked_ready(41, Some(42), &mut wait, |v| v == 43, |_| alive, current),
            Ok(!alive)
        );
    }
}

#[test]
fn bug068_busy_explorer_may_destroy_the_detached_placeholder_late() {
    let layout = || {
        let mut layout = Children::default();
        layout.record(41, true);
        layout.record(43, false);
        layout
    };
    let mut wait = None;
    let poll = |alive, wait: &mut Option<Detached>| {
        layout().checked_ready(41, Some(42), wait, |v| v == 43, |_| alive, layout)
    };
    assert_eq!(poll(true, &mut wait), Ok(false));
    thread::sleep(Duration::from_millis(200));
    assert_eq!(poll(true, &mut wait), Ok(false));
    assert_eq!(poll(false, &mut wait), Ok(true));
}

#[test]
fn bug053_detached_placeholder_rejects_timeout_or_changed_successor() {
    let mut current = Children::default();
    current.record(41, true);
    current.record(43, false);
    let mut wait = None;
    let rescan = || {
        let mut layout = Children::default();
        layout.record(41, true);
        layout.record(43, false);
        layout
    };
    assert_eq!(
        current.checked_ready(41, Some(42), &mut wait, |v| v == 43, |_| true, rescan),
        Ok(false)
    );
    let poll = |layout: &Children, child, alive, pending: &mut Option<Detached>| {
        layout.checked_ready(41, Some(42), pending, |_| child, |_| alive, || panic!())
    };
    let changed = Err(("window_changed", 0));
    assert_eq!(poll(&current, false, false, &mut wait), changed);
    for (tab, view) in [(44, 43), (41, 44), (41, 42)] {
        let mut other = Children::default();
        other.record(tab, true);
        other.record(view, false);
        assert_eq!(poll(&other, true, false, &mut wait), changed);
    }
    let mut extra = rescan();
    extra.record(44, true);
    assert_eq!(poll(&extra, true, false, &mut wait), changed);
    let mut pair = rescan();
    pair.record(42, false);
    assert_eq!(poll(&pair, true, true, &mut wait), changed);
    wait.as_mut().unwrap().deadline = Instant::now();
    assert_eq!(poll(&current, true, true, &mut wait), changed);
}

#[test]
fn bug053_destroyed_placeholder_during_ancestry_check() {
    for (a, b) in [(42, 43), (43, 42)] {
        let mut layout = Children::default();
        layout.record(41, true);
        layout.record(a, false);
        layout.record(b, false);
        let ready = layout.checked_ready(
            41,
            Some(42),
            &mut None,
            |v| v == 43,
            |v| v != 42,
            || {
                let mut current = Children::default();
                current.record(41, true);
                current.record(43, false);
                current
            },
        );
        // Re-enter the existing guard, never accept a snapshot from the overlap.
        assert_eq!(ready, Ok(false));
    }
}

#[test]
fn bug053_destroyed_placeholder_rejects_unproven_handoffs() {
    let mut pair = Children::default();
    pair.record(41, true);
    pair.record(42, false);
    pair.record(43, false);
    let changed = Err(("window_changed", 0));
    for (tab, views) in [
        (44, &[43][..]),
        (41, &[44]),
        (41, &[]),
        (41, &[42, 43]),
        (41, &[43, 44]),
    ] {
        let mut current = Children::default();
        current.record(tab, true);
        for &view in views {
            current.record(view, false);
        }
        assert_eq!(
            pair.checked_ready(41, Some(42), &mut None, |v| v == 43, |_| false, || current),
            changed
        );
    }
    let no_rescan = || panic!("unexpected second enumeration");
    assert_eq!(
        pair.checked_ready(
            41,
            Some(42),
            &mut None,
            |v| v == 43,
            |_| true,
            Children::default
        ),
        changed
    );
    assert_eq!(
        pair.checked_ready(41, Some(42), &mut None, |v| v == 42, |_| false, no_rescan),
        changed
    );
    assert_eq!(
        pair.checked_ready(41, None, &mut None, |_| true, |_| false, no_rescan),
        changed
    );
}

#[test]
fn bug053_sync_hide_outlives_first_successful_restore() {
    let lease = Lease {
        displayed: Arc::default(),
        live: Arc::new(AtomicBool::new(true)),
        destroyed: Arc::default(),
        epoch: EPOCH.load(Ordering::Acquire),
        deadline: Instant::now(),
    };
    let mut posts = 0;
    let mut post = || {
        posts += 1;
        true
    };
    // Explorer can process the first SHOW before the blocked HIDE takes effect.
    assert!(
        !recover(&lease, true, true, &mut post),
        "lost the pending hide"
    );
    assert_eq!(lease.native_guard(), Err("revoked"));
    assert!(!recover(&lease, true, true, &mut post), "still blocked");
    // HIDE returned late. A failed final SHOW must still be retried.
    assert!(!recover(&lease, true, false, || false));
    assert!(recover(&lease, true, false, &mut post));
    assert_eq!(posts, 3);
}

#[test]
fn bug053_recover_without_waiting_for_shell_or_following_reused_handles() {
    let fresh = || Lease {
        displayed: Arc::default(),
        live: Arc::new(AtomicBool::new(true)),
        destroyed: Arc::default(),
        epoch: EPOCH.load(Ordering::Acquire),
        deadline: Instant::now() + Duration::from_secs(4),
    };
    let active = fresh();
    assert!(!recover(&active, true, true, || panic!(
        "still in progress"
    )));
    assert!(recover(&active, false, true, || panic!("recycled HWND")));
    assert_eq!(active.native_guard(), Err("revoked"));
    let mut timeout = fresh();
    timeout.deadline = Instant::now();
    let mut disabled = fresh();
    disabled.epoch = disabled.epoch.wrapping_add(1);
    let changed = fresh();
    changed.live.store(false, Ordering::Release);
    for lease in [timeout, disabled, changed] {
        let stale_worker = lease.clone();
        assert!(!recover(&lease, true, false, || false));
        assert_eq!(stale_worker.native_guard(), Err("revoked"));
        assert!(recover(&lease, true, false, || true));
    }
}

#[cfg(all(test, not(feature = "release")))]
#[test]
#[ignore = "desktop, creates only private STATIC windows; no Explorer or hooks"]
fn bug053_desktop_private_restore() {
    // SAFETY: create our own off-screen windows, never search for a target.
    // All HWNDs here belong to this test thread, including both descendants.
    unsafe {
        let root = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            -30000,
            -30000,
            1,
            1,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let child = |parent| {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!(""),
                WS_VISIBLE | WS_CHILD,
                0,
                0,
                1,
                1,
                parent,
                None,
                None,
                None,
            )
            .unwrap()
        };
        let tab = child(root);
        let view = child(tab);
        assert!(!view_visible(root, view, false));
        assert!(view_visible(root, view, true));
        let _ = ShowWindow(tab, SW_HIDE);
        assert!(!view_visible(root, view, true));
        let _ = ShowWindow(tab, SW_SHOWNA);
        let mut pid = 0;
        let tid = GetWindowThreadProcessId(root, Some(&mut pid));
        assert_eq!(pid, std::process::id());
        for timeout in [true, false] {
            let _ = ShowWindow(root, SW_SHOWNA);
            assert!(IsWindowVisible(view).as_bool());
            let cover = Arc::new(Cover {
                id: root.0 as isize,
                pid,
                tid,
                tab: tab.0 as isize,
                token: 7,
                hiding: AtomicBool::new(true),
                returned: AtomicBool::new(false),
                lease: Lease {
                    displayed: Arc::default(),
                    epoch: EPOCH.load(Ordering::Acquire),
                    live: Arc::new(AtomicBool::new(true)),
                    destroyed: Arc::default(),
                    deadline: Instant::now()
                        + Duration::from_millis(if timeout { 150 } else { 4000 }),
                },
            });
            SetPropW(root, MARK, HANDLE(8 as _)).unwrap();
            assert!(!cover.owns_frame(), "reused HWND with identical PID/TID");
            SetPropW(root, MARK, HANDLE(cover.token as _)).unwrap();
            {
                let mut active = ACTIVE.lock().unwrap();
                cover.start_watch().unwrap();
                active.push(cover.clone());
            }
            if !timeout {
                // Cancel after publication, before the worker reaches HIDE.
                thread::spawn(cancel_pending).join().unwrap();
                assert!(cover.owns_frame());
            }
            let worker = cover.clone();
            let hide = thread::spawn(move || {
                let was_visible = worker.hide();
                restore_cancelled();
                was_visible
            });
            let until = Instant::now() + Duration::from_secs(2);
            let mut saw_hidden = false;
            while Instant::now() < until {
                let mut msg = MSG::default();
                if PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                saw_hidden |= !IsWindowVisible(root).as_bool();
                if !cover.owns_frame() && IsWindowVisible(view).as_bool() {
                    break;
                }
                thread::sleep(Duration::from_millis(2));
            }
            assert!(!timeout || saw_hidden);
            assert!(!cover.lease.live.load(Ordering::Acquire));
            assert!(!cover.owns_frame() && IsWindowVisible(view).as_bool());
            assert!(hide.join().unwrap());
        }
        DestroyWindow(root).unwrap();
    }
}
