//! Disk usage page in private Dev instances. Messages go only to the child's own window.
#![cfg(not(feature = "release"))]
#[allow(dead_code)] // Shared helpers; this target uses a few of them.
#[path = "../../oriel-ui/src/window/uia/client_test.rs"]
mod client;
#[path = "support/m99.rs"]
mod support;

use oriel_core::json::{json, Value};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use support::{count, number, Fixture, Run};
use windows::{
    core::w,
    Win32::{
        Foundation::{BOOL, HWND, LPARAM, WPARAM},
        UI::{
            HiDpi::{
                GetDpiForWindow, SetProcessDpiAwarenessContext,
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            },
            WindowsAndMessaging::*,
        },
    },
};

const BENCH: &str = r"D:\project\Orielfolder\oriel-v2\build\m74\bench-100k";

fn launch(f: &Fixture, name: &str, disk: Option<&Path>) -> Run {
    let output = f.root.join(format!("{name}.jsonl"));
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"));
    cmd.env("LOCALAPPDATA", &f.root)
        .env("USERPROFILE", &f.root)
        .env(
            "ORIEL_INSTANCE_SCOPE",
            format!("disk-{:x}-{name}", std::process::id()),
        )
        .env("ORIEL_INDEX_ROOTS", &f.folder)
        .env("ORIEL_NO_ONBOARDING", "1")
        .env_remove("ORIEL_DEV_DISK_USAGE")
        .args(["--exit-after-ms", "90000", "--test-hook", "ops=sys:hc:0"])
        .arg("--out")
        .arg(&output)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(path) = disk {
        cmd.env("ORIEL_DEV_DISK_USAGE", path);
    }
    let mut run = Run {
        child: cmd.spawn().unwrap(),
        output,
        paths: f.paths.clone(),
    };
    run.wait(|e| count(e, "first_frame") > 0);
    run
}

fn last(events: &[Value]) -> Option<&Value> {
    events.iter().rev().find(|e| e["event"] == "disk_view")
}
fn view(run: &mut Run, ready: impl Fn(&Value) -> bool) -> Value {
    let events = run.wait(|e| last(e).is_some_and(&ready));
    last(&events).unwrap().clone()
}
fn done_at(path: &Path) -> impl Fn(&Value) -> bool + '_ {
    move |v| v["state"] == "Done" && v["path"].as_str().map(Path::new) == Some(path)
}
fn click(run: &Run, tile: &str) {
    let hwnd = run.hwnd();
    // SAFETY: reads the DPI of and posts plain mouse messages to this child's window.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let scale = GetDpiForWindow(hwnd) as f64 / 96.;
        let (x, y) = tile.split_once(',').unwrap();
        let [x, y] = [x, y].map(|v| (v.parse::<f64>().unwrap() * scale) as isize);
        let at = LPARAM(y << 16 | x);
        PostMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), at).unwrap();
        PostMessageW(hwnd, WM_LBUTTONUP, WPARAM(0), at).unwrap();
    }
}
/// Presses the first button of this child's own delete confirmation.
fn confirm(run: &Run) {
    unsafe extern "system" fn dialog(hwnd: HWND, out: LPARAM) -> BOOL {
        let mut class = [0u16; 16];
        // SAFETY: EnumWindows passes live windows; `out` is the caller's (pid, found) pair.
        unsafe {
            let found = &mut *(out.0 as *mut (u32, Option<HWND>));
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let n = GetClassNameW(hwnd, &mut class) as usize;
            if pid == found.0
                && IsWindowVisible(hwnd).as_bool()
                && class[..n] == *w!("#32770").as_wide()
            {
                found.1 = Some(hwnd);
            }
        }
        true.into()
    }
    const TDM_CLICK_BUTTON: u32 = WM_USER + 102;
    let start = Instant::now();
    let mut pressed = false;
    loop {
        let mut found = (run.child.id(), None::<HWND>);
        // SAFETY: `found` outlives the synchronous enumeration.
        unsafe {
            let _ = EnumWindows(Some(dialog), LPARAM(&mut found as *mut _ as isize));
            if let Some(hwnd) = found.1 {
                PostMessageW(hwnd, TDM_CLICK_BUTTON, WPARAM(PRIMARY), LPARAM(0)).unwrap();
                pressed = true;
            } else if pressed {
                return;
            }
        }
        assert!(start.elapsed() < Duration::from_secs(10), "no confirmation");
        std::thread::sleep(Duration::from_millis(20));
    }
}
const PRIMARY: usize = 100;

fn sample(f: &Fixture) -> std::path::PathBuf {
    let root = f.root.join("sample");
    fs::create_dir_all(root.join("big/inner")).unwrap();
    fs::create_dir_all(root.join("small")).unwrap();
    fs::write(root.join("big/inner/a.bin"), vec![1; 3_000_000]).unwrap();
    fs::write(root.join("big/b.bin"), vec![1; 1_000_000]).unwrap();
    fs::write(root.join("small/c.bin"), vec![1; 500_000]).unwrap();
    fs::write(root.join("d.txt"), vec![1; 700]).unwrap();
    root
}

/// The folder menu's entry opens a new tab that scans the clicked folder.
#[test]
fn folder_menu_opens_disk_page_in_new_tab() {
    let f = Fixture::new();
    let inner = f.folder.join("inner");
    fs::create_dir(&inner).unwrap();
    fs::write(inner.join("a.bin"), vec![1; 4096]).unwrap();
    let mut run = f.start("menupick:DiskUsage+menu:item=inner", false);
    let v = view(&mut run, done_at(&inner));
    assert_eq!((number(&v, "size"), number(&v, "files")), (4096., 1.));
    let tabs = run.event("tab:state", "tab_state");
    assert_eq!((number(&tabs, "count"), number(&tabs, "active")), (2., 1.));
    run.close();
}

#[test]
#[ignore = "requires a real interactive Windows desktop and cross-process UIA"]
fn disk_page_is_readable_and_operable_through_uia() {
    let f = Fixture::new();
    let root = sample(&f);
    let mut run = launch(&f, "uia", Some(&root));
    view(&mut run, done_at(&root));
    let client = client::Client::new(run.hwnd().0 as isize, run.child.id()).unwrap();
    let find = |name: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match client.item(name) {
                Ok(item) => return item,
                Err(e) if Instant::now() > deadline => panic!("{name}: {e}"),
                Err(_) => std::thread::sleep(Duration::from_millis(30)),
            }
        }
    };
    let big = find("big  3.8 MB  88.9%  Files: 2");
    let small = find("small  488.3 KB  11.1%  Files: 1");
    small.select().unwrap();
    assert!(small.selected().unwrap() && !big.selected().unwrap());
    big.select().unwrap();
    assert!(big.selected().unwrap() && !small.selected().unwrap());
    find("Up one level");
    find("Rescan");
    find("Disk usage treemap; big 3.8 MB 88.9%; small 488.3 KB 11.1%; d.txt 700 B 0.0%");
    // Size / Size on disk: the button of the measure in use is pressed.
    let before = count(&run.events(), "disk_view");
    find("Size on disk").toggle().unwrap();
    run.wait(|e| count(e, "disk_view") > before);
    drop((big, small, client));
    run.close();
}

#[test]
fn disk_page_navigates_deletes_and_restores() {
    let f = Fixture::new();
    let root = sample(&f);
    let mut settings =
        oriel_core::json::from_slice::<Value>(&fs::read(f.paths.settings()).unwrap()).unwrap();
    settings["Tab1StartupBehavior"] = json!(1);
    fs::write(f.paths.settings(), settings.to_string()).unwrap();

    let mut run = launch(&f, "one", Some(&root));
    let v = view(&mut run, done_at(&root));
    assert_eq!((number(&v, "size"), number(&v, "files")), (4_500_700., 4.));
    assert_eq!((number(&v, "rows"), v["top"].as_str()), (3., Some("big")));

    // Keyboard: into the largest folder and back; the folder left stays selected.
    run.hook("key:Home");
    run.hook("key:Enter");
    let v = view(&mut run, done_at(&root.join("big")));
    assert_eq!(
        (number(&v, "size"), v["top"].as_str()),
        (4_000_000., Some("inner"))
    );
    run.hook("key:Backspace");
    let v = view(&mut run, done_at(&root));
    assert_eq!(v["selected"], "big");

    // Pointing at a treemap folder describes it in the status bar.
    let tile = v["tile"].as_str().unwrap().to_owned();
    let hover = run.event(&format!("anim:demo:disk:{tile}"), "disk_hover");
    let status = hover["status"].as_str().unwrap();
    assert!(
        status.starts_with("3.8 MB   Files: 2") && status.ends_with(r"sample\big"),
        "{status}"
    );

    // Mouse: a treemap folder opens it.
    click(&run, v["tile"].as_str().unwrap());
    view(&mut run, done_at(&root.join("big")));
    run.hook("key:Alt+Up");
    view(&mut run, done_at(&root));

    // Another tab and back: same results, no new scan.
    let elapsed = last(&run.events()).unwrap()["elapsed_ms"].clone();
    run.hook("key:Ctrl+T");
    run.wait(|e| count(e, "tab_new") > 0);
    run.hook("key:Ctrl+Tab");
    assert_eq!(number(&run.event("tab:state", "tab_state"), "active"), 0.);
    run.hook("key:Home");
    run.hook("key:Enter");
    let v = view(&mut run, done_at(&root.join("big")));
    assert_eq!(v["elapsed_ms"], elapsed);
    run.hook("key:Backspace");
    view(&mut run, done_at(&root));

    // The normal permanent delete, with its confirmation, leaves the totals.
    run.hook("key:Home");
    run.hook("key:Shift+Delete");
    confirm(&run);
    let v = view(&mut run, |v| number(v, "size") < 4_500_700.);
    assert_eq!((number(&v, "size"), number(&v, "files")), (500_700., 2.));
    assert_eq!(v["top"], "small");
    assert!(!root.join("big").exists());
    run.close();

    // Restored without a scan until asked for one.
    let mut run = launch(&f, "two", None);
    assert_eq!(number(&run.event("tab:state", "tab_state"), "count"), 2.);
    run.hook("key:Ctrl+Tab");
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(count(&run.events(), "disk_view"), 0);
    run.hook("key:Enter");
    let v = view(&mut run, done_at(&root));
    assert_eq!(number(&v, "size"), 500_700.);
    run.close();
}

#[test]
fn disk_scan_cancels_and_stops_with_its_tab() {
    if !Path::new(BENCH).is_dir() {
        eprintln!("SKIP: {BENCH} is missing");
        return;
    }
    let f = Fixture::new();
    let mut run = launch(&f, "cancel", Some(Path::new(BENCH)));
    let full = number(&view(&mut run, done_at(Path::new(BENCH))), "files");
    run.hook("key:F5");
    run.hook("key:Esc");
    let start = Instant::now();
    let v = view(&mut run, |v| v["state"] == "Cancelled");
    let took = start.elapsed();
    assert!(took < Duration::from_millis(200), "cancel took {took:?}");
    assert!(number(&v, "files") < full);

    run.hook("key:Ctrl+T");
    run.wait(|e| count(e, "tab_new") > 0);
    run.hook("key:Ctrl+Tab");
    run.hook("key:F5");
    run.hook("key:Ctrl+W");
    run.wait(|e| count(e, "tab_close") > 0);
    let before = count(&run.events(), "disk_view");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(count(&run.events(), "disk_view"), before);
    assert_eq!(number(&run.event("tab:state", "tab_state"), "count"), 1.);
    run.close();
}
