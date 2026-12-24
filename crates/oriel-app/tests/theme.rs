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

// Keep the two Dev processes from competing for CPU/GPU during timed repaints.
static THEME_TIMING: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
fn fixture() -> (PathBuf, String) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let index = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "m93-theme-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        index
    ));
    fs::create_dir(&root).unwrap();
    // At most 29 ASCII bytes, including the full u32 PID and u64 counter.
    // Longer fixture-directory names are invalid instance scopes (max 32).
    let scope = format!("m94-{:x}-{index:x}", std::process::id());
    (root, scope)
}
#[test]
fn all_themes_and_custom_accent_repaint_open_quick_look_in_order() {
    let _timing = THEME_TIMING.lock().unwrap_or_else(|e| e.into_inner());
    let (root, scope) = fixture();
    let folder = root.join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("sample.txt"), b"M9.4 theme generation preview").unwrap();
    let data = root.join("OrielFolderDev");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("settings.json"), br#"{"version":1,"Theme":"dark","Language":"en","MinimizeToTray":false,"RestoreTabsOnStartup":false,"ShowGitIntegration":false,"DefaultViewMode":1}"#).unwrap();
    let themes = [
        "system",
        "light",
        "dark",
        "dracula",
        "tokyonight",
        "catppuccin",
        "gruvbox",
        "nord",
        "onedark",
        "monokai",
        "solarized-light",
    ];
    let mut ops = String::from("select:sample.txt+ql:open+ql:wait");
    for (i, name) in themes.into_iter().enumerate() {
        let accent = if i % 2 == 0 {
            "accent:set:#FF5722"
        } else {
            "theme:accent:#FF5722"
        };
        let system = if i == 0 { "+sys:dark:1" } else { "" };
        ops.push_str(&format!(
            "+theme:set:{name}+{accent}{system}+theme:state+accent:set:off+theme:state"
        ));
    }
    let output = root.join("custom-theme-events.jsonl");
    let child = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
        .env("ORIEL_NO_ONBOARDING", "1")
        .env("LOCALAPPDATA", &root)
        .env("USERPROFILE", &root)
        .env("ORIEL_INDEX_ROOTS", &folder)
        .env("ORIEL_INSTANCE_SCOPE", scope)
        .arg(&folder)
        .arg("--out")
        .arg(&output)
        .arg("--test-hook")
        .arg(format!("ops={ops}"))
        .args(["--exit-after-ms", "120000"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut run = Run { child, output };
    // The established Dev-ops timer runs one step per 1500 ms. This sequence
    // needs ~90 s; the per-palette 100 ms assertion below remains independent.
    let until = Instant::now() + Duration::from_secs(115);
    let events = loop {
        let events = run.events();
        let done = events
            .iter()
            .rfind(|e| e["event"] == "theme_state")
            .filter(|e| e["name"] == "solarized-light" && e["accent_override"] == "false");
        if done.is_some_and(|s| {
            events.iter().any(|e| {
                e["event"] == "theme_painted"
                    && e["generation"] == s["generation"]
                    && e["target"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("quicklook:"))
            })
        }) {
            break events;
        }
        assert!(
            Instant::now() < until,
            "theme cycle timed out; profile={} states={}",
            root.display(),
            events
                .iter()
                .filter(|e| e["event"] == "theme_state")
                .count()
        );
        assert!(
            run.child.try_wait().unwrap().is_none(),
            "Dev exited during theme cycle; {events:?}"
        );
        std::thread::sleep(Duration::from_millis(25));
    };
    let states: Vec<_> = events
        .iter()
        .filter(|e| e["event"] == "theme_state")
        .collect();
    assert_eq!(states.len(), 22, "{events:?}");
    let paints: Vec<_> = events
        .iter()
        .filter(|e| {
            e["event"] == "theme_painted"
                && e["target"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("quicklook:"))
        })
        .collect();
    let mut previous = 0;
    for (i, state) in states.iter().enumerate() {
        let name = themes[i / 2];
        assert_eq!(state["name"], name);
        assert_eq!(state["hc"], "false");
        assert_eq!(
            state["accent_override"],
            if i % 2 == 0 { "true" } else { "false" }
        );
        assert_eq!(
            state["path_alpha"],
            if i % 2 == 0 || i >= 6 { "32" } else { "96" }
        );
        if i % 2 == 0 {
            assert_eq!(state["accent"], "#FF5722");
        }
        if i >= 6 {
            assert_eq!(state["custom_theme"], name);
        }
        let generation = state["generation"]
            .as_str()
            .unwrap()
            .parse::<u64>()
            .unwrap();
        assert!(generation > previous, "{state}");
        previous = generation;
        let paint = paints
            .iter()
            .position(|e| e["generation"] == state["generation"])
            .expect("each generation painted in open Quick Look");
        if i > 0 {
            let prior = paints
                .iter()
                .position(|e| e["generation"] == states[i - 1]["generation"])
                .unwrap();
            assert!(
                paint > prior,
                "Quick Look skipped/reordered a palette generation"
            );
        }
    }
    let mut count = 0;
    let mut max_ms = 0f64;
    for applied in events.iter().filter(|e| e["event"] == "theme_applied") {
        let ms = applied["ms"].as_str().unwrap().parse::<f64>().unwrap();
        assert!(ms <= 100., "{applied}");
        max_ms = max_ms.max(ms);
        count += 1;
    }
    let quick_generations: Vec<_> = paints
        .iter()
        .map(|e| e["generation"].as_str().unwrap().parse::<u64>().unwrap())
        .collect();
    assert!(
        quick_generations.windows(2).all(|g| g[0] < g[1]),
        "Quick Look paint generations must increase: {quick_generations:?}"
    );
    for applied in events
        .iter()
        .filter(|e| e["event"] == "theme_applied" && e["windows"] == "2")
    {
        assert!(
            paints
                .iter()
                .any(|p| p["generation"] == applied["generation"]),
            "Quick Look skipped generation: {applied}"
        );
    }
    assert!(
        count >= 22,
        "every palette change must be acknowledged; {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| e["event"] == "error" || e["event"] == "device_lost" || e["event"] == "panic"),
        "{events:?}"
    );
    println!("M9.4: 11 themes x accent on/off; {} state generations painted in order; {count} theme_applied; max {max_ms:.3} ms",states.len());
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
    let resolved = root.canonicalize().unwrap();
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .canonicalize()
        .unwrap();
    assert!(resolved.starts_with(&base) && resolved != base);
    fs::remove_dir_all(resolved).unwrap();
}
#[test]
fn dark_start_hc_simulation_and_three_surface_light_switch() {
    let _timing = THEME_TIMING.lock().unwrap_or_else(|e| e.into_inner());
    let (root, scope) = fixture();
    let folder = root.join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("sample.txt"), b"M9.3 preview text").unwrap();
    let data = root.join("OrielFolderDev");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("settings.json"),br#"{"version":1,"Theme":"dark","Language":"en","MinimizeToTray":false,"RestoreTabsOnStartup":false}"#).unwrap();
    let output = root.join("theme-events.jsonl");
    let child=Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
        .env("ORIEL_NO_ONBOARDING", "1")
            .env("LOCALAPPDATA",&root).env("USERPROFILE",&root).env("ORIEL_INDEX_ROOTS",&folder)
        .env("ORIEL_INSTANCE_SCOPE",scope)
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
