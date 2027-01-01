//! Opens an archive from the path Windows recorded for it. Explorer can block
//! every Shell call for seconds while it reads a large one, so this never makes any.
use super::*;
use oriel_shell::recent_opens::RecentOpens;
use std::time::SystemTime;

// Measured 80 ms before to 400 ms after the window. Leave room for a busy system.
const BEFORE_SHOW: Duration = Duration::from_secs(1);
const AFTER_SHOW: Duration = Duration::from_secs(2);

type Page = (Target, Option<Visual>);

/// Only one side may open a page: this thread or the candidate's own STA.
pub(super) struct Recorded {
    claimed: Arc<AtomicBool>,
    page: mpsc::Receiver<Check<Page>>,
}

impl Recorded {
    pub(super) fn watch(candidate: &Candidate, started: Instant) -> Self {
        let id = candidate.id;
        let expect_hide = candidate.expect_hide.clone();
        let claimed = Arc::new(AtomicBool::new(false));
        let (send, page) = mpsc::channel();
        let (theirs, lease) = (claimed.clone(), candidate.lease.clone());
        let opened = SystemTime::now() - candidate.shown.elapsed() - BEFORE_SHOW;
        // Without the thread the channel closes and the normal path carries on.
        let _ = thread::Builder::new()
            .name("oriel-explorer-recent".into())
            .spawn(move || {
                let Some(recent) = RecentOpens::open() else {
                    return;
                };
                while started.elapsed() < AFTER_SHOW
                    && !theirs.load(Ordering::Acquire)
                    && lease.current()
                {
                    let target = recent.newest(opened, &title(HWND(id as _)), |path| {
                        let target = Target::archive(path.to_path_buf(), 0)?;
                        (local_kind(path) == Ok(false)).then_some(target)
                    });
                    let Some(target) = target else {
                        thread::sleep(QUICK_CHECK);
                        continue;
                    };
                    if theirs.swap(true, Ordering::AcqRel) {
                        return;
                    }
                    trace("recorded", "", 0, Some(started));
                    let page = deliver(&target, &lease, || {
                        lease.native_guard().map_err(|reason| (reason, 0))
                    });
                    if page.is_ok() {
                        let _ = lease.displayed.set(target.clone());
                        trace("displayed", "", 0, Some(started));
                        // From here on a new SHOW is handled by its event. One that
                        // came just before is still waiting for the blocked STA.
                        // SAFETY: read-only query, opened_again checks the owner.
                        if unsafe { IsWindowVisible(HWND(id as _)).as_bool() } {
                            cover::opened_again(id, expect_hide);
                        }
                    } else {
                        // Return Explorer now, even if the STA is still blocked in it.
                        lease.live.store(false, Ordering::Release);
                    }
                    let _ = send.send(page.map(|visual| (target, visual)));
                    return;
                }
            });
        Self { claimed, page }
    }

    /// Stops looking, or waits for a page that is already on its way.
    pub(super) fn finish(&self, mut guard: impl FnMut() -> Check<()>) -> Check<Option<Page>> {
        if !self.claimed.swap(true, Ordering::AcqRel) {
            return Ok(None);
        }
        loop {
            match self.page.recv_timeout(QUICK_CHECK) {
                Ok(page) => return page.map(Some),
                Err(mpsc::RecvTimeoutError::Timeout) => guard()?,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(None),
            }
        }
    }
}

pub(super) fn deliver(
    target: &Target,
    lease: &Lease,
    mut guard: impl FnMut() -> Check<()>,
) -> Check<Option<Visual>> {
    let receipt = match navigate(target, lease, &mut guard) {
        // Windows can still be moving the foreground after our HIDE, which
        // cancels the first delivery. A user switch ends the takeover elsewhere.
        Err(None) if lease.current() => {
            trace("retry", "no_ack", 0, None);
            guard()?;
            navigate(target, lease, &mut guard)
        }
        other => other,
    };
    receipt.map_err(|stopped| stopped.unwrap_or(("no_ack", 0)))
}

fn title(hwnd: HWND) -> String {
    let mut buf = [0; 300];
    // SAFETY: bounded output. Reads the stored caption without any message.
    let n = unsafe { InternalGetWindowText(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

#[test]
fn bug068_only_one_side_opens_the_page() {
    let (send, page) = mpsc::channel();
    let recorded = Recorded {
        claimed: Arc::default(),
        page,
    };
    let guard = || Ok(());
    assert_eq!(recorded.finish(guard), Ok(None), "nothing recorded in time");
    assert!(recorded.claimed.load(Ordering::Acquire));
    // The thread claimed it first: wait for its page, but keep watching Explorer.
    let mut polls = 0;
    let stopped = recorded.finish(|| {
        polls += 1;
        (polls < 3).then_some(()).ok_or(("window_changed", 0))
    });
    assert_eq!((stopped, polls), (Err(("window_changed", 0)), 3));
    let target = Target::archive(r"D:\a.zip".into(), 0).unwrap();
    send.send(Ok((target.clone(), None))).unwrap();
    assert_eq!(recorded.finish(guard), Ok(Some((target, None))));
    send.send(Err(("no_ack", 0))).unwrap();
    assert_eq!(recorded.finish(guard), Err(("no_ack", 0)));
    drop(send);
    assert_eq!(recorded.finish(guard), Ok(None));
}
