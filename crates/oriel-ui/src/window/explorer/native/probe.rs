use super::*;
use std::{fs, process::Command};
use windows::Win32::System::Com::CoCreateGuid;

const FILE: &str = "示例 046.txt";
const SECOND: &str = "示例 053.txt";

fn select_command(exe: &Path, file: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.arg("/select,").arg(file);
    cmd
}

fn track(old: bool, initial_hidden: bool, visible: bool) -> bool {
    visible && (!old || initial_hidden)
}

fn stop(reason: &'static str) -> Check<()> {
    println!("046 stop={reason}");
    Err((reason, 0))
}

fn stable_result(guard: &'static str) -> Check<()> {
    if guard != "ok" {
        return stop(guard);
    }
    println!("046 stop=stable_exact");
    Ok(())
}

struct Initial {
    owner: (u32, u32),
    hidden: bool,
}

fn owner(hwnd: HWND) -> (u32, u32) {
    let mut pid = 0;
    // SAFETY: only reads window metadata into local storage.
    let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    (pid, tid)
}

fn visible(hwnd: HWND) -> bool {
    // SAFETY: read-only query on an enumerated top-level window.
    unsafe { IsWindowVisible(hwnd).as_bool() }
}

fn in_scope(dir: &Path, folder: &Path) -> bool {
    folder == dir
}

fn expected(dir: &Path, target: &Target, multi: bool) -> bool {
    let contains = |name: &str| {
        target
            .selected
            .contains(&name.encode_utf16().collect::<Vec<_>>())
    };
    in_scope(dir, &target.folder)
        && target.selected.len() == 1 + usize::from(multi)
        && contains(FILE)
        && (!multi || contains(SECOND))
}

pub(super) struct Fixture {
    pub(super) dir: PathBuf,
    multi: bool,
    shown: Instant,
    pub(super) done: mpsc::Sender<Check<()>>,
}
impl Fixture {
    pub(super) fn marked(&self, hwnd: HWND) -> bool {
        self.dir
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|leaf| marked(hwnd, leaf))
    }
    pub(super) fn confirm(&self, hwnd: HWND, target: &Target) -> Check<()> {
        let exact = self.marked(hwnd) && expected(&self.dir, target, self.multi);
        println!("053 show_to_stable_ms={}", self.shown.elapsed().as_millis());
        println!(
            "046 production=stable selection={} exact={exact}",
            target.selected.len()
        );
        if exact {
            Ok(())
        } else {
            Err(("wrong_selection", 0))
        }
    }
}

type Observation = ((u32, u32), mpsc::Receiver<Check<()>>);

#[derive(Default)]
struct Trace {
    events: Vec<(Instant, &'static str, &'static str)>,
    candidate: Option<Observation>,
}

impl Trace {
    fn report(&self, started: Instant, printed: &mut usize) {
        for &(at, event, reason) in self.events.iter().skip(*printed) {
            println!(
                "046 +{}ms {event}={reason}",
                at.duration_since(started).as_millis()
            );
        }
        *printed = self.events.len();
    }

    fn result(&self, pid: u32, tid: u32) -> Option<Check<()>> {
        let Some((owner, rx)) = &self.candidate else {
            return self
                .events
                .iter()
                .any(|e| e.1 == "SHOW")
                .then_some(Err(("no_candidate", 0)));
        };
        if *owner != (pid, tid) {
            return Some(Err(("identity_changed", 0)));
        }
        match rx.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(("worker_unavailable", 0))),
        }
    }
}

thread_local! {
    static ACTIVE: RefCell<Option<(PathBuf, bool)>> = const { RefCell::new(None) };
    static TRACE: RefCell<HashMap<isize, Trace>> = RefCell::default();
}

pub(super) fn active() -> bool {
    ACTIVE.with_borrow(|dir| dir.is_some())
}

pub(super) fn child(id: isize, tab: bool) {
    if active() {
        TRACE.with_borrow_mut(|all| {
            if let Some(t) = all.get_mut(&id) {
                t.events
                    .push((Instant::now(), "create", if tab { "tab" } else { "view" }));
            }
        });
    }
}

pub(super) fn record(id: isize, kind: u32, result: Result<Candidate, &'static str>) {
    if matches!(result, Err("class" | "child" | "reentrant" | "hook")) {
        return;
    }
    TRACE.with_borrow_mut(|all| {
        if kind == EVENT_OBJECT_DESTROY && !all.contains_key(&id) {
            return;
        }
        let t = all.entry(id).or_default();
        let event = match kind {
            EVENT_OBJECT_CREATE => "CREATE",
            EVENT_OBJECT_SHOW => "SHOW",
            EVENT_OBJECT_HIDE => "HIDE",
            _ => "DESTROY",
        };
        let reason = match result {
            Ok(mut c) => {
                let Some((dir, multi)) = ACTIVE.with_borrow(Clone::clone) else {
                    return;
                };
                let (done, rx) = mpsc::channel();
                t.candidate = Some(((c.pid, c.tid), rx));
                c.probe = Some(Fixture {
                    dir,
                    multi,
                    shown: Instant::now(),
                    done,
                });
                let kind = if c.reshow.as_ref().is_some_and(|r| r.preloaded) {
                    "candidate_preloaded"
                } else {
                    "candidate"
                };
                c.start();
                kind
            }
            Err("show_rejected")
                if LISTENER.with_borrow(|listener| {
                    listener.as_ref().is_some_and(|l| {
                        l.events.existing.contains(&id) && !l.events.births.contains_key(&id)
                    })
                }) =>
            {
                "reject_existing"
            }
            Err(reason) => reason,
        };
        t.events.push((Instant::now(), event, reason));
    });
}

fn pump() {
    let mut msg = MSG::default();
    // SAFETY: dispatch only our STA's messages so WinEvent can deliver callbacks.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

// Use the random ASCII leaf only to shortlist newly visible Explorer windows. Check
// the exact Shell directory again before any filesystem or selection reads.
fn marked(hwnd: HWND, leaf: &str) -> bool {
    let mut text = [0; 512];
    // SAFETY: local buffer. For a foreign top-level window this reads the caption.
    let n = unsafe { GetWindowTextW(hwnd, &mut text) }.max(0) as usize;
    String::from_utf16_lossy(&text[..n]).contains(leaf)
}

fn report_window(initial: Option<&Initial>, trace: Option<&Trace>, status: &str) {
    let count = |kind| trace.map_or(0, |t| t.events.iter().filter(|e| e.1 == kind).count());
    println!(
        "046 window={status} old={} initial_hidden={} CREATE_count={} SHOW_count={}",
        initial.is_some(),
        initial.is_some_and(|w| w.hidden),
        count("CREATE"),
        count("SHOW"),
    );
}

fn observe(leaf: &str, started: Instant, old: &HashMap<isize, Initial>) -> Check<()> {
    let mut rejected = HashMap::new();
    let mut printed = 0;
    let mut bound = None;
    while started.elapsed() < Duration::from_secs(6) {
        pump();
        thread::sleep(Duration::from_millis(5));
        if bound.is_none() {
            // Poll visibility independently. Win11 can show a pre-created
            // hidden window without sending CREATE during the observation.
            let mut now = Events::default();
            // SAFETY: existing writes into this stack record synchronously.
            unsafe {
                checked!(
                    "EnumWindows",
                    EnumWindows(Some(existing), LPARAM(&mut now as *mut _ as isize))
                )
            };
            for &id in &now.existing {
                let hwnd = HWND(id as _);
                let initial = old.get(&id);
                if !track(
                    initial.is_some(),
                    initial.is_some_and(|w| w.hidden),
                    visible(hwnd),
                ) {
                    continue;
                }
                let (pid, tid) = owner(hwnd);
                let reason = if tid == 0 || initial.is_some_and(|w| w.owner != (pid, tid)) {
                    "reject_identity"
                } else if system_explorer(pid) != Some(true) {
                    "reject_image"
                } else if !marked(hwnd, leaf) {
                    "reject_title_marker"
                } else {
                    TRACE.with_borrow(|all| report_window(initial, all.get(&id), "bound"));
                    bound = Some((id, pid, tid));
                    break;
                };
                rejected.insert(id, reason);
            }
        }
        let Some((id, pid, tid)) = bound else {
            continue;
        };
        let result = TRACE.with_borrow(|all| {
            let t = all.get(&id)?;
            t.report(started, &mut printed);
            t.result(pid, tid)
        });
        if let Some(result) = result {
            if let Err((reason, hr)) = result {
                println!("046 reject={reason} hr=0x{hr:08X}");
                return stop(reason);
            }
            if !Candidate::same_window(HWND(id as _), pid, tid) || !marked(HWND(id as _), leaf) {
                return stop("window_changed");
            }
            return stable_result("ok");
        }
    }
    if bound.is_none() {
        TRACE.with_borrow(|all| {
            for (id, t) in all {
                let reason =
                    rejected
                        .remove(id)
                        .unwrap_or(if old.get(id).is_some_and(|w| !w.hidden) {
                            "reject_initial_visible"
                        } else {
                            "not_seen_visible"
                        });
                report_window(old.get(id), Some(t), reason);
                t.report(started, &mut 0);
            }
            for (id, reason) in rejected {
                report_window(old.get(&id), None, reason);
            }
        });
        stop("no_visible_marked_CabinetWClass")
    } else {
        stop("observation_timeout")
    }
}

fn wait_initial() -> Check<()> {
    let checks: Vec<_> = LISTENER.with_borrow(|l| {
        l.iter()
            .flat_map(|l| l.events.births.values())
            .filter_map(|b| b.initial_check.clone())
            .collect()
    });
    let deadline = Instant::now() + Duration::from_secs(4);
    while checks.iter().any(|c| c.get().is_none()) {
        if Instant::now() >= deadline {
            return Err(("initial_timeout", 0));
        }
        pump();
        thread::sleep(Duration::from_millis(5));
    }
    for check in checks {
        match check.get() {
            Some(Ok(_)) => println!("046 initial_check=unregistered"),
            Some(Err(reason)) => println!("046 initial_check={reason}"),
            None => return Err(("initial_timeout", 0)),
        }
    }
    Ok(())
}

fn run(shell: bool, multi: bool) -> Check<()> {
    let parent = Path::new(oriel_core::test_root::ROOT).join(r"runs\cargo");
    let resolved = parent.canonicalize().map_err(|_| ("parent", 0))?;
    if !oriel_core::test_root::is_run_path(&resolved) {
        return Err(("unsafe_parent", 0));
    }
    // SAFETY: creates a fresh GUID without using any user-supplied name.
    let guid = unsafe { checked!("guid", CoCreateGuid()) };
    let leaf = format!("b046-{:032x}", guid.to_u128());
    let dir = parent.join(&leaf);
    fs::create_dir(&dir).map_err(|_| ("create_dir", 0))?;
    if dir.canonicalize().ok() != Some(resolved.join(&leaf)) {
        return Err(("redirected_fixture", 0));
    }
    let file = dir.join(FILE);
    fs::File::create_new(&file).map_err(|_| ("create_file", 0))?;

    let second = dir.join(SECOND);
    if multi {
        fs::File::create_new(&second).map_err(|_| ("second_file", 0))?;
    }
    ACTIVE.replace(Some((dir.clone(), multi)));
    listen(true);
    let existing = LISTENER
        .with_borrow(|l| l.as_ref().map(|l| l.events.existing.clone()))
        .ok_or(("listen", 0))?;
    let old: HashMap<_, _> = existing
        .into_iter()
        .map(|id| {
            let hwnd = HWND(id as _);
            (
                id,
                Initial {
                    owner: owner(hwnd),
                    hidden: !visible(hwnd),
                },
            )
        })
        .collect();
    println!(
        "046 initial={} hidden={}",
        old.len(),
        old.values().filter(|w| w.hidden).count()
    );
    wait_initial()?;
    let started = Instant::now();
    if multi {
        println!("053 hook=ready route=SHOpenFolderAndSelectItems selection=2");
        let mut ids = [std::ptr::null_mut(); 3];
        // SAFETY: all three PIDLs belong to this STA and outlive both
        // relative child pointers. Free partial results on parse failure.
        unsafe {
            let result = (|| -> Check<()> {
                for (out, path) in ids.iter_mut().zip([&dir, &file, &second]) {
                    checked!(
                        "parse",
                        SHParseDisplayName(&HSTRING::from(path.as_os_str()), None, out, 0, None)
                    );
                    if out.is_null() {
                        return Err(("null_pidl", 0));
                    }
                }
                let children = [
                    ILFindLastID(ids[1]).cast_const(),
                    ILFindLastID(ids[2]).cast_const(),
                ];
                checked!(
                    "reveal",
                    SHOpenFolderAndSelectItems(ids[0], Some(&children), 0)
                );
                Ok(())
            })();
            for id in ids {
                CoTaskMemFree(Some(id.cast()));
            }
            result?;
        }
    } else if shell {
        println!("046 hook=ready route=SHOpenFolderAndSelectItems");
        // SAFETY: with zero children the absolute PIDL names the file to select.
        // Its allocation belongs to this STA until the call has completed.
        unsafe {
            let mut pidl = std::ptr::null_mut();
            checked!(
                "parse",
                SHParseDisplayName(&HSTRING::from(file.as_os_str()), None, &mut pidl, 0, None)
            );
            if pidl.is_null() {
                return Err(("null_pidl", 0));
            }
            let result = SHOpenFolderAndSelectItems(pidl, None, 0);
            CoTaskMemFree(Some(pidl.cast()));
            checked!("reveal", result);
        }
    } else {
        println!("046 hook=ready route=select");
        let mut buf = [0u16; 1024];
        // SAFETY: bounded local buffer. Do not search PATH for explorer.exe.
        let n = unsafe { GetWindowsDirectoryW(Some(&mut buf)) } as usize;
        if n == 0 || n >= buf.len() {
            return Err(("windows_dir", 0));
        }
        let exe = PathBuf::from(OsString::from_wide(&buf[..n])).join("explorer.exe");
        select_command(&exe, &file)
            .spawn()
            .map_err(|_| ("spawn", 0))?;
    }
    observe(&leaf, started, &old)
}

fn desktop(shell: bool, multi: bool) -> Check<()> {
    // SAFETY: isolated test thread. Release the hook and all STA objects here.
    unsafe { checked!("STA", CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()) };
    let result = run(shell, multi);
    listen(false);
    ACTIVE.take();
    // SAFETY: successful initialization above, run's COM objects already dropped.
    unsafe { CoUninitialize() };
    result
}

#[test]
#[ignore = "real desktop, leaves a new Explorer window open"]
fn bug046_desktop_select() -> Check<()> {
    desktop(false, false)
}

#[test]
#[ignore = "real desktop, leaves a new Explorer window open"]
fn bug046_desktop_shell() -> Check<()> {
    desktop(true, false)
}

#[test]
#[ignore = "read-only observer, leaves a new Explorer window open"]
fn bug053_desktop_multi() -> Check<()> {
    desktop(true, true)
}

#[test]
fn bug046_probe_select_quotes_only_path() {
    let file = Path::new(r"D:\test folder\示例 046.txt");
    let cmd = select_command(Path::new("explorer.exe"), file);
    assert!(cmd
        .get_args()
        .eq([std::ffi::OsStr::new("/select,"), file.as_os_str()]));
}

#[test]
fn bug046_probe_tracks_hidden_first_show_but_skips_visible_old_windows() {
    assert!(track(true, true, true));
    assert!(!track(true, true, false));
    assert!(!track(true, false, true));
    assert!(track(false, false, true));
    assert!(!track(false, false, false));
}

#[test]
fn bug046_probe_existing_show_without_create_is_reported_and_fails_even_if_stable() {
    let mut events = Events::default();
    events.existing.insert(7);
    assert!(events.shown(7, 10, 11, 50).is_none());
    // Simulate delivery to the probe only. No system hook or window calls.
    LISTENER.replace(Some(Listener {
        hook: HWINEVENTHOOK::default(),
        events,
    }));
    record(7, EVENT_OBJECT_SHOW, Err("show_rejected"));
    LISTENER.take();
    let traces = TRACE.take();
    let trace = &traces[&7];
    assert!(matches!(
        trace.events.as_slice(),
        [(_, "SHOW", "reject_existing")]
    ));
    assert_eq!(trace.result(10, 11).unwrap(), Err(("no_candidate", 0)));
    assert_eq!(stable_result("ok"), Ok(()));
}

#[test]
fn bug046_probe_missing_or_incomplete_observation_fails() {
    for reason in [
        "no_visible_marked_CabinetWClass",
        "observation_timeout",
        "changed",
    ] {
        assert_eq!(stop(reason), Err((reason, 0)));
    }
}

#[test]
fn bug046_probe_rejects_other_folders_and_changed_selection() {
    let dir = Path::new(r"D:\test\unique");
    assert!(in_scope(dir, dir));
    for path in [
        r"D:\test\unique2",
        r"D:\test\unique\nested",
        r"D:\test\unique\..",
    ] {
        assert!(!in_scope(dir, Path::new(path)));
    }
    let target = Target::new(dir.into(), vec![dir.join(FILE)]).unwrap();
    assert!(expected(dir, &target, false));
    assert!(!expected(dir, &target, true));
    let two = Target::new(dir.into(), vec![dir.join(SECOND), dir.join(FILE)]).unwrap();
    assert!(expected(dir, &two, true));
    assert!(!expected(dir, &two, false));
    assert!(!expected(
        dir,
        &Target::new(dir.into(), vec![]).unwrap(),
        false
    ));
    assert!(!expected(
        dir,
        &Target::new(dir.into(), vec![dir.join("other")]).unwrap(),
        false
    ));
}

#[test]
fn bug053_motion_between_cursor_and_tick_does_not_mix_samples() {
    let time = Cell::new(90);
    let (next, first) = Input::sample(
        || {
            let before_move = time.replace(91);
            Some(if before_move == 90 {
                (100, 100)
            } else {
                (101, 100)
            })
        },
        || Some(time.get()),
    )
    .unwrap();
    assert_eq!(first, 90);
    assert_eq!(next.tick, 91);
    assert_eq!(next.pos, (101, 100));
}

#[test]
fn bug053_motion_unstable_or_missing_read_cannot_be_used() {
    let mut ticks = [90, 91, 92].into_iter();
    assert!(Input::sample(|| Some((10, 10)), || ticks.next()).is_none());
    assert!(Input::sample(|| None, || Some(90)).is_none());
    assert!(Input::sample(|| Some((10, 10)), || None).is_none());
}

fn motion(x: i32, y: i32, time: u32) -> MOUSEMOVEPOINT {
    MOUSEMOVEPOINT {
        x,
        y,
        time,
        ..Default::default()
    }
}

#[test]
fn bug053_lookback_cursor_has_already_moved_past_input_tick() {
    let old = Input {
        tick: 90,
        pos: (100, 100),
    };
    let next = Input {
        tick: 92,
        pos: (104, 100),
    };
    let result = old.check_history(
        next,
        90,
        false,
        || None,
        |point, history| {
            // No event has both the sampled cursor position and the input time.
            if point.time != 0 || point.x != 104 || history.len() < 4 {
                return -1;
            }
            history[..4].copy_from_slice(&[
                motion(104, 100, 94),
                motion(103, 100, 93),
                motion(102, 100, 92),
                motion(101, 100, 91),
            ]);
            4
        },
    );
    assert!(result.is_ok());
}

#[test]
fn bug053_nonempty_history_missing_tick_retries_after_delay() {
    let old = Input {
        tick: 90,
        pos: (100, 100),
    };
    let next = Input {
        tick: 92,
        pos: (102, 100),
    };
    let mut calls = 0;
    let mut missed = None;
    let result = old.check_history(
        next,
        90,
        false,
        || Some(next.pos),
        |point, history| {
            assert_eq!(point.time, 0);
            calls += 1;
            let start = missed.get_or_insert_with(Instant::now);
            history[0] = motion(102, 100, 89);
            if calls == 2 && start.elapsed() >= Duration::from_millis(3) {
                history[0].time = 92;
            }
            1
        },
    );
    assert_eq!(calls, 2);
    assert_eq!(result.map(|sample| sample.tick), Ok(92));
}

#[test]
fn bug053_delayed_history_becomes_available_on_second_query() {
    let old = Input {
        tick: 90,
        pos: (100, 100),
    };
    let next = Input {
        tick: 92,
        pos: (102, 100),
    };
    let mut missed = None;
    let result = old.check_history(
        next,
        90,
        false,
        || Some(next.pos),
        |_, history| {
            let Some(start) = missed.replace(Instant::now()) else {
                return -1;
            };
            if start.elapsed() < Duration::from_millis(3) {
                return -1;
            }
            history[0] = motion(102, 100, 92);
            1
        },
    );
    assert!(result.is_ok());
}

#[test]
fn bug053_lookback_refreshes_only_the_anchor_once_on_miss() {
    let old = Input {
        tick: 90,
        pos: (100, 100),
    };
    let next = Input {
        tick: 92,
        pos: (102, 100),
    };
    let mut calls = 0;
    let result = old.check_history(
        next,
        91,
        false,
        || Some((-1, 100)),
        |point, history| {
            calls += 1;
            assert_eq!(point.time, 0);
            if calls == 1 {
                assert_eq!(point.x, 102);
                return -1;
            }
            assert_eq!(point.x, 0xffff);
            history[..3].copy_from_slice(&[
                motion(-1, 100, 93),
                motion(102, 100, 92),
                motion(101, 100, 91),
            ]);
            3
        },
    );
    assert_eq!(result.unwrap().tick, 92);
    assert_eq!(calls, 2);
}

#[test]
fn bug053_lookback_checks_both_observed_ticks_inside_history() {
    let old = Input {
        tick: 90,
        pos: (100, 100),
    };
    let next = Input {
        tick: 94,
        pos: (105, 100),
    };
    let moves = [
        motion(105, 100, 95),
        motion(104, 100, 94),
        motion(103, 100, 93),
        motion(101, 100, 91),
    ];
    assert!(old.verify(next, 91, &moves, false).is_ok());
    assert!(old.verify(next, 92, &moves, false).is_err());
    assert!(old.verify(next, 91, &moves, true).is_err());
    assert!(old
        .verify(Input { tick: 92, ..next }, 91, &moves, false)
        .is_err());
}

#[test]
fn bug053_motion_same_pixel_requires_continuous_history() {
    let old = Input {
        tick: 90,
        pos: (100, 100),
    };
    let next = Input { tick: 92, ..old };
    let current = motion(100, 100, 92);
    assert!(!old.permits(next, &[current], false));
    assert!(!old.permits(next, &[current, motion(100, 100, 89)], false));
    assert!(old.permits(next, &[current, motion(100, 100, 91)], false));
    assert!(old.permits(next, &[current, motion(101, 100, 91)], false));
    assert!(!old.permits(next, &[current, motion(101, 100, 91)], true));
    assert!(!old.permits(next, &[current, motion(100, 100, 93)], false));
    let wrapping = Input {
        tick: u32::MAX,
        ..old
    };
    let after = Input { tick: 1, ..old };
    assert!(wrapping.permits(after, &[motion(100, 100, 1), motion(100, 100, 0)], false));
    assert!(!next.permits(old, &[motion(100, 100, 90), current], false));
}

#[test]
fn bug053_motion_does_not_cover_an_unexplained_intermediate_tick() {
    let old = Input {
        tick: 90,
        pos: (100, 100),
    };
    let next = Input {
        tick: 92,
        pos: (102, 100),
    };
    let moves = [motion(102, 100, 92), motion(101, 100, 91)];
    assert!(old.verify(next, 91, &moves, false).is_ok());
    assert!(old.verify(next, 91, &moves[..1], false).is_err());
    assert!(old.verify(next, 91, &moves, true).is_err());
    let stale = [moves[0], motion(101, 100, 89)];
    assert!(old.verify(next, 89, &stale, false).is_err());
}

#[test]
fn bug053_motion_requires_exact_display_point_and_time() {
    let old = Input {
        tick: 90,
        pos: (100, 100),
    };
    let next = Input {
        tick: 91,
        pos: (-150, 300),
    };
    assert!(old.permits(next, &[motion(-150 & 0xffff, 300, 91)], false));
    assert!(!old.permits(next, &[motion(-100, 200, 91)], false));
    assert!(!old.permits(next, &[motion(-150, 300, 90)], false));
    assert!(!old.permits(next, &[], false));
    assert!(!old.permits(old, &[], true));
}

#[test]
fn bug046_probe_reports_input_and_revocation_separately() {
    let lease = Lease {
        displayed: Arc::default(),
        live: Arc::new(AtomicBool::new(true)),
        destroyed: Arc::default(),
        epoch: EPOCH.load(Ordering::Acquire),
        deadline: Instant::now() + Duration::from_secs(4),
    };
    assert_eq!(lease.native_guard(), Ok(()));
    let old = Input {
        tick: 90,
        pos: (100, 100),
    };
    let moved = Input {
        tick: 91,
        pos: (101, 100),
    };
    assert!(old.permits(moved, &[motion(101, 100, 91)], false));
    assert!(!old.permits(moved, &[], false));
    assert!(!old.permits(moved, &[motion(101, 100, 90)], false));
    assert!(!old.permits(moved, &[motion(101, 100, 91)], true));
    assert!(!old.permits(Input { tick: 91, ..old }, &[motion(100, 100, 91)], false));
    lease.live.store(false, Ordering::Release);
    assert_eq!(lease.native_guard(), Err("revoked"));
    lease.live.store(true, Ordering::Release);
    let expired = Lease {
        displayed: Arc::default(),
        deadline: Instant::now(),
        ..lease
    };
    assert_eq!(expired.native_guard(), Err("timeout"));
}

#[test]
fn bug046_marker_not_ready_is_retryable_only_before_binding() {
    assert!(retry_initial("marker_not_ready"));
    assert!(!retry_initial("outside_fixture"));
    assert!(!retry_initial("wrong_selection"));
}

/// Invalid window and revoked lease: every check of the real takeover would fail.
fn candidate_without_window(probe: Option<Fixture>) -> Candidate {
    Candidate {
        id: 0,
        pid: 0,
        tid: 0,
        input: Cell::new(Input {
            tick: 0,
            pos: (0, 0),
        }),
        front: RefCell::default(),
        shown: Instant::now(),
        placeholder: Arc::default(),
        had_view: false,
        preloaded_view: None,
        reshow: None,
        expect_hide: Arc::default(),
        tab: None,
        covered: None,
        probe,
        lease: Lease {
            displayed: Arc::default(),
            live: Arc::default(),
            destroyed: Arc::default(),
            epoch: 0,
            deadline: Instant::now(),
        },
    }
}

#[test]
fn bug053_observer_skips_cover_even_before_marker_is_available() {
    let mut observer = candidate_without_window(Some(Fixture {
        dir: PathBuf::new(),
        multi: false,
        shown: Instant::now(),
        done: mpsc::channel().0,
    }));
    assert_eq!(observer.hide_for_takeover(), Ok(()));
    assert!(observer.covered.is_none());
    assert!(!observer.expect_hide.load(Ordering::Acquire));
}

#[test]
fn input_right_after_the_window_appears_was_not_meant_for_it() {
    let mut candidate = candidate_without_window(None);
    // No mouse move explains a jump of the input clock.
    let unexplained = || Input {
        tick: Input::last_tick().unwrap().wrapping_add(1000),
        pos: (0, 0),
    };
    candidate.input.set(unexplained());
    assert_eq!(candidate.check_input(), Ok(()));
    candidate.input.set(unexplained());
    candidate.shown = Instant::now() - Duration::from_millis(150);
    assert_eq!(candidate.check_input(), Err(("input_changed", 0)));
}

#[test]
fn bug053_handoff_waits_only_for_the_original_preloaded_tab() {
    let mut layout = Children::default();
    layout.record(41, true);
    layout.record(42, false);
    assert_eq!(layout.covered_ready(41, Some(42)), Ok(true));
    layout.record(43, false);
    assert!(layout.single_tab().is_err(), "no snapshot during overlap");
    assert!(
        layout.covered_ready(41, None).is_err(),
        "cold or already read"
    );
    assert!(layout.covered_ready(44, Some(42)).is_err());
    assert!(layout.covered_ready(41, Some(45)).is_err());
    assert_eq!(layout.covered_ready(41, Some(42)), Ok(false));
    layout.record(44, true);
    assert!(layout.covered_ready(41, Some(42)).is_err());
    assert!(layout.covered_ready(44, Some(42)).is_err());
    assert!(layout.single_tab().is_err());
}

#[test]
fn bug053_handoff_resumes_on_one_view_regardless_of_enumeration_order() {
    for views in [&[43, 42][..], &[43], &[42, 43, 44], &[]] {
        let mut layout = Children::default();
        for &view in views {
            layout.record(view, false);
        }
        layout.record(41, true);
        let ready = layout.covered_ready(41, Some(42));
        match views.len() {
            1 => assert_eq!(ready, Ok(true)),
            0 | 2 => assert_eq!(ready, Ok(false)),
            _ => assert!(ready.is_err()),
        }
    }
}

#[test]
fn bug053_folder_preloaded_stable_empty_or_late_selection() {
    let empty = Snapshot {
        tab: 41,
        view: 43,
        target: Target::new(r"D:\sample".into(), vec![]).unwrap(),
    };
    let mut late = empty.clone();
    late.target = Target::new(
        r"D:\sample".into(),
        vec![r"D:\sample\a".into(), r"D:\sample\b".into()],
    )
    .unwrap();
    let ms = Duration::from_millis;
    for old in [Some(42), None] {
        assert_eq!(
            initial_ready(old, &empty, Duration::ZERO, |_| unreachable!()),
            Ok(())
        );
    }
    for warm in [true, false] {
        assert!(!empty_ready(warm, ms(459), ms(350)));
        assert!(!empty_ready(warm, ms(1200), ms(279)));
        let require = !empty_ready(warm, ms(1200), ms(450));
        assert_eq!(settled(&empty, &empty, require), Ok(true));
        assert_eq!(settled(&empty, &late, require), Ok(false));
        assert_eq!(settled(&late, &late, require), Ok(true));
        assert!(!can_close(&empty, &late, true, true));
    }
}

#[test]
fn bug053_same_view_folder_already_loaded_at_show() {
    let snapshot = Snapshot {
        tab: 41,
        view: 42,
        target: Target::new(r"D:\sample".into(), vec![]).unwrap(),
    };
    let matches = |folder: &Path| location_matches("file:///D:/sample", folder);
    assert_eq!(
        initial_ready(Some(42), &snapshot, Duration::from_millis(999), matches),
        Err(("same_view_grace", 0))
    );
    assert_eq!(
        initial_ready(Some(42), &snapshot, Duration::from_secs(1), matches),
        Ok(())
    );
    assert!(empty_ready(
        true,
        Duration::from_secs(1),
        Duration::from_millis(280)
    ));
    assert_eq!(settled(&snapshot, &snapshot, false), Ok(true));
}

#[test]
fn bug053_folder_placeholder_is_not_a_folder_target() {
    let mut snapshot = Snapshot {
        tab: 41,
        view: 42,
        target: Target::new(r"D:\sample".into(), vec![]).unwrap(),
    };
    for url in ["", "shell:Home", "file://server/share", "file:///D:/other"] {
        let result = initial_ready(Some(42), &snapshot, Duration::from_secs(3), |folder| {
            location_matches(url, folder)
        });
        assert_eq!(result, Err(("same_view_location", 0)));
    }
    snapshot.target = Target::new(r"D:\sample".into(), vec![r"D:\sample\a".into()]).unwrap();
    assert_eq!(
        initial_ready(Some(42), &snapshot, Duration::ZERO, |_| unreachable!()),
        Ok(())
    );
}

#[test]
fn bug053_same_view_url_decodes_local_folder() {
    assert!(location_matches(
        "file:///D:/示例%20053",
        Path::new(r"D:\示例 053")
    ));
}

#[test]
fn bug054_reshow_after_reading_the_selection_does_not_extend_folder_grace() {
    for preloaded in [false, true] {
        let mut e = Events::default();
        e.created(7, 10, 11, 100);
        e.births.get_mut(&7).unwrap().hidden = preloaded;
        let live = e.shown(7, 10, 11, 120).unwrap();
        let b = &e.births[&7];
        let r = b.reshow.clone().unwrap();
        b.expect_hide.store(true, Ordering::Release);
        r.state.store(Reshow::ARMED, Ordering::Release);
        e.hidden(7, 11);
        assert_eq!(
            empty_ready(r.preloaded, EMPTY_GRACE, Duration::from_millis(280)),
            !preloaded
        );
        // The path and selection are read again before the window is closed.
        assert!(e.shown(7, 10, 11, 433).is_none());
        assert!(live.load(Ordering::Acquire));
        assert_eq!(r.take(), Ok(true));
        assert!(!r.notify(440), "only once");
    }
}

#[test]
fn bug053_late_multiselect_is_polled_without_quarter_second_gaps() {
    let mut retry = QUICK_CHECK;
    let mut elapsed = Duration::ZERO;
    for _ in 0..16 {
        let delay = selection_delay(false, elapsed, &mut retry);
        assert!(
            delay <= Duration::from_millis(64),
            "selection blind spot {delay:?}"
        );
        elapsed += delay;
    }
    assert!(elapsed >= EMPTY_GRACE);
}

#[test]
fn bug053_delay_tracks_readiness_without_accepting_an_empty_selection_early() {
    let mut wait = Duration::from_millis(24);
    let mut elapsed = Duration::ZERO;
    let mut reads = 0;
    while elapsed < Duration::from_millis(460) {
        let delay = selection_delay(false, elapsed, &mut wait);
        assert!(!delay.is_zero());
        elapsed += delay;
        reads += 1;
        if reads == 1 {
            assert!(elapsed < Duration::from_millis(100));
        }
        assert!(reads < 10);
    }
    assert_eq!(elapsed, Duration::from_millis(460));
    // The first real selection should skip the backoff accumulated while empty.
    let selected = selection_delay(true, elapsed, &mut wait);
    assert!(!selected.is_zero() && selected < Duration::from_millis(50));
}

#[test]
fn bug046_probe_uses_bounded_startup_retries_only() {
    for stage in [
        "no_browser",
        "busy",
        "QueryActiveShellView",
        "no_ShellTabWindowClass",
        "view_hidden",
    ] {
        assert!(retry_initial(stage));
    }
    for stage in [
        "identity_changed",
        "window_changed",
        "multiple_tabs",
        "multiple_browsers",
        "snapshot_changed",
        "selection_changed",
        "redirected",
        "outside_fixture",
    ] {
        assert!(!retry_initial(stage));
    }
}
