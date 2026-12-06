//! M9.3: real Dev HWNDs, isolated profile/scope/index, no Windows settings writes.
#![cfg(not(feature = "release"))]
use oriel_core::json::{self, Value};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::{GetWindowThreadProcessId, PostMessageW, WM_CLOSE},
};

struct Run {
    child: Child,
    output: PathBuf,
}
impl Run {
    fn events(&self) -> Vec<Value> {
        fs::read_to_string(&self.output)
            .unwrap_or_default()
            .lines()
            .filter_map(|s| json::from_str(s).ok())
            .collect()
    }
    fn close(&mut self) {
        for e in self
            .events()
            .iter()
            .filter(|e| e["event"] == "window_created")
        {
            let Some(hwnd) = e["hwnd"].as_str().and_then(|s| s.parse::<isize>().ok()) else {
                continue;
            };
            let hwnd = HWND(hwnd as _);
            let mut owner = 0;
            // SAFETY: post only to HWNDs proven to belong to this test's child process.
            unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut owner));
                if owner == self.child.id() {
                    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(2), LPARAM(0));
                }
            }
        }
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        self.close();
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
fn fixture() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "m93-theme-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).unwrap();
    root
}
#[test]
fn dark_start_hc_simulation_and_three_surface_light_switch() {
    let root = fixture();
    let folder = root.join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("sample.txt"), b"M9.3 preview text").unwrap();
    let data = root.join("OrielFolderDev");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("settings.json"),br#"{"version":1,"Theme":"dark","Language":"en","MinimizeToTray":false,"RestoreTabsOnStartup":false}"#).unwrap();
    let output = root.join("theme-events.jsonl");
    let child=Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
        .env("LOCALAPPDATA",&root).env("USERPROFILE",&root).env("ORIEL_INDEX_ROOTS",&folder)
        .env("ORIEL_INSTANCE_SCOPE",format!("m93-{}",root.file_name().unwrap().to_string_lossy()))
        .arg(&folder).arg("--out").arg(&output)
        .args(["--test-hook","ops=theme:state+sys:hc:1+theme:state+sys:accent:#123456+theme:state+sys:hc:0+tab:window+select:sample.txt+ql:open+ql:wait+theme:set:light+theme:state","--exit-after-ms","45000"])
        .stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let mut run = Run { child, output };
    let until = Instant::now() + Duration::from_secs(42);
    let events = loop {
        let events = run.events();
        let light = events
            .iter()
            .find(|e| e["event"] == "theme_state" && e["name"] == "light" && e["hc"] == "false");
        let painted = light.map(|state| {
            events
                .iter()
                .filter(|e| e["event"] == "theme_painted" && e["generation"] == state["generation"])
                .filter_map(|e| e["target"].as_str())
                .collect::<HashSet<_>>()
        });
        if painted.as_ref().is_some_and(|s| s.len() == 3)
            && events.iter().any(|e| {
                e["event"] == "theme_applied" && e["theme"] == "light" && e["windows"] == "3"
            })
        {
            break events;
        }
        assert!(
            Instant::now() < until,
            "three-surface theme switch missing; profile={} events={events:?}",
            root.display()
        );
        if let Some(status) = run.child.try_wait().unwrap() {
            panic!("Dev exited before theme verification: {status}; {events:?}");
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    assert!(events
        .iter()
        .any(|e| e["event"] == "theme_applied" && e["theme"] == "dark"));
    assert!(events
        .iter()
        .any(|e| e["event"] == "theme_state" && e["base"] == "dark" && e["hc"] == "false"));
    let hc: Vec<_> = events
        .iter()
        .filter(|e| e["event"] == "theme_state" && e["hc"] == "true")
        .collect();
    assert_eq!(hc.len(), 2, "{events:?}");
    assert!(hc.iter().all(|e| e["zebra"] == "false"));
    assert_eq!(
        hc[0]["accent"], hc[1]["accent"],
        "HC must ignore the simulated accent"
    );
    assert_eq!(
        hc[0]["generation"], hc[1]["generation"],
        "ineffective accent change must not invalidate HC"
    );
    let applied = events
        .iter()
        .find(|e| e["event"] == "theme_applied" && e["theme"] == "light" && e["windows"] == "3")
        .unwrap();
    assert!(
        applied["ms"].as_str().unwrap().parse::<f64>().unwrap() < 100.,
        "{applied}"
    );
    let request = events
        .iter()
        .find(|e| e["event"] == "test_ops_step" && e["step"] == "theme:set:light")
        .unwrap()["t_ms"]
        .as_f64()
        .unwrap();
    let generation = events
        .iter()
        .find(|e| e["event"] == "theme_state" && e["name"] == "light" && e["hc"] == "false")
        .unwrap()["generation"]
        .clone();
    let paint_ms = events
        .iter()
        .filter(|e| e["event"] == "theme_painted" && e["generation"] == generation)
        .map(|e| e["t_ms"].as_f64().unwrap() - request)
        .fold(0f64, f64::max);
    assert!(
        paint_ms < 100.,
        "all three surfaces must repaint within 100 ms; measured {paint_ms:.3} ms"
    );
    println!(
        "M9.3 three targets: applied={} ms; all painted={paint_ms:.3} ms",
        applied["ms"]
    );
    run.close();
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = run.child.try_wait().unwrap() {
            assert!(status.success(), "{status}");
            break;
        }
        assert!(Instant::now() < until, "isolated Dev did not close");
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(run);
    // The directory was created exclusively above and must stay inside Cargo's test root.
    let resolved = root.canonicalize().unwrap();
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .canonicalize()
        .unwrap();
    assert!(resolved.starts_with(&base) && resolved != base);
    fs::remove_dir_all(resolved).unwrap();
}
