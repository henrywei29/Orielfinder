//! M8.8: worker-only discovery, shared by the sidebar, Home and listing models.
use super::*;
use oriel_fs::cloud::{CloudRoot, RootSet};
use oriel_shell::home::{DriveInfo, DriveKind};
use std::{
    path::Path,
    sync::{mpsc, Mutex},
};

/// M8 PRD id: payload-free wake for cloud detection results (no timer).
pub(super) const WM_CLOUD: u32 = WM_APP + 83;
thread_local! {
    static ROOTS: RefCell<Option<Arc<RootSet>>> = const { RefCell::new(None) };
}
pub(crate) fn is_root(path: &Path) -> bool {
    ROOTS.with_borrow(|roots| roots.as_ref().is_some_and(|r| r.is_root(path)))
}
pub(crate) fn contains(path: &Path) -> bool {
    ROOTS.with_borrow(|roots| roots.as_ref().is_some_and(|r| r.contains(path)))
}
pub(crate) fn drives() -> Vec<DriveInfo> {
    ROOTS.with_borrow(|roots| {
        roots
            .as_ref()
            .map_or_else(Vec::new, |r| r.roots.iter().map(drive).collect())
    })
}
fn drive(root: &CloudRoot) -> DriveInfo {
    DriveInfo {
        root: root.path.clone(),
        letter: '\0',
        kind: DriveKind::Other,
        label: root.label.clone(),
        unc: None,
        total: None,
        free: None,
    }
}
type Detection = (RootSet, Vec<(oriel_fs::cloud::Layer, String)>);
struct Worker {
    request: mpsc::Sender<()>,
    results: mpsc::Receiver<Detection>,
    address: Arc<Mutex<isize>>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        // Serialize posting with window close, without waiting for detection.
        *self.address.lock().unwrap_or_else(|e| e.into_inner()) = 0;
    }
}
#[derive(Default)]
pub(super) struct State {
    worker: Option<Worker>,
    #[cfg(not(feature = "release"))]
    injected: bool,
}
impl State {
    pub(super) fn close(&mut self) {
        self.worker = None;
    }
    #[cfg(not(feature = "release"))]
    fn inject_roots(&mut self, json: &str, diag: &SharedDiagnostics) -> Option<RootSet> {
        match injected_roots(json) {
            Ok(roots) => {
                self.injected = true;
                self.close();
                record(
                    diag,
                    "cloud_roots_injected",
                    &[("count", &roots.roots.len().to_string())],
                );
                Some(roots)
            }
            Err(e) => {
                record(diag, "cloud_roots_error", &[("error", &e)]);
                error(diag, &format!("cloud hook: {e}"));
                None
            }
        }
    }
}
impl App {
    pub(super) fn start_cloud(&mut self) {
        #[cfg(not(feature = "release"))]
        if let Some(step) = self.with_pane(|p, _| p.take_cloud_roots_hook()) {
            self.test_cloud_step(&step);
        }
        self.request_cloud();
    }
    pub(super) fn request_cloud(&mut self) {
        if !self.first_frame || self.closing {
            return;
        }
        #[cfg(not(feature = "release"))]
        if self.cloud.injected {
            return;
        }
        if self.cloud.worker.is_none() {
            let (request, requests) = mpsc::channel();
            let (results, receive) = mpsc::channel();
            let address = Arc::new(Mutex::new(self.hwnd.0 as isize));
            let window = address.clone();
            match std::thread::Builder::new()
                .name("oriel-cloud".into())
                .spawn(move || {
                    while requests.recv().is_ok() {
                        for _ in requests.try_iter() {}
                        // SAFETY: read-only bitmask query on this worker, no handles retained.
                        let mask =
                            unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() };
                        let physical: Vec<_> = oriel_shell::home::letters_from_mask(mask)
                            .into_iter()
                            .map(|c| std::path::PathBuf::from(format!("{c}:\\")))
                            .collect();
                        let mut errors = Vec::new();
                        let roots = oriel_fs::cloud::detect(&physical, &mut |layer, message| {
                            errors.push((layer, message.into()))
                        });
                        let hwnd = window.lock().unwrap_or_else(|e| e.into_inner());
                        if *hwnd == 0 || results.send((roots, errors)).is_err() {
                            break;
                        }
                        let _ = platform::post(HWND(*hwnd as *mut _), WM_CLOUD);
                    }
                }) {
                Ok(_) => {
                    self.cloud.worker = Some(Worker {
                        request,
                        results: receive,
                        address,
                    })
                }
                Err(e) => {
                    error(&self.diag, &format!("cloud worker: {e}"));
                    return;
                }
            }
        }
        if let Some(worker) = &self.cloud.worker {
            let _ = worker.request.send(());
        }
    }
    pub(super) fn poll_cloud(&mut self) {
        if self.closing {
            return;
        }
        let result = self
            .cloud
            .worker
            .as_ref()
            .and_then(|w| w.results.try_iter().last());
        if let Some((roots, errors)) = result {
            for (layer, message) in errors {
                error(&self.diag, &format!("cloud {}: {message}", layer.name()));
            }
            #[cfg(not(feature = "release"))]
            if self.cloud.injected {
                return;
            }
            record(
                &self.diag,
                "cloud_detected",
                &[("roots", &roots.roots.len().to_string())],
            );
            self.set_cloud(roots);
        }
    }
    fn set_cloud(&mut self, roots: RootSet) {
        ROOTS.with_borrow_mut(|slot| *slot = Some(Arc::new(roots)));
        self.sidebar_cloud_changed(drives());
        for pane in self.win.panes.iter_mut() {
            pane.address.invalidate_text();
            pane.model.refresh_cloud();
            pane.views.miller.refresh_cloud();
            pane.home_page.set_cloud(drives());
        }
        relayout(self);
        changed(self, true);
    }
    #[cfg(not(feature = "release"))]
    pub(super) fn test_cloud_step(&mut self, step: &str) {
        if let Some(json) = step.strip_prefix("roots:") {
            if let Some(roots) = self.cloud.inject_roots(json, &self.diag) {
                self.set_cloud(roots);
            }
        } else if step == "state" {
            let pane = self.win.active();
            let model = if pane.views.mode == oriel_core::view_mode::ViewMode::MillerColumns {
                pane.views.miller.active_model(&pane.model)
            } else {
                &pane.model
            };
            let mut counts = [0usize; 4];
            if pane.location == crate::pane::special::Location::Folder && !pane.log_page.open {
                for &id in &model.indices {
                    counts[match model.cloud_state(id) {
                        Some(oriel_fs::cloud::CloudState::CloudOnly) => 0,
                        Some(oriel_fs::cloud::CloudState::AlwaysAvailable) => 1,
                        Some(oriel_fs::cloud::CloudState::Synced) => 2,
                        None => 3,
                    }] += 1;
                }
            }
            let roots = ROOTS.with_borrow(|roots| roots.as_ref().map_or_else(Vec::new, |r| r.roots.iter().map(|r| oriel_core::perf::json!({"path": r.path, "label": r.label, "layer": r.layer.name()})).collect::<Vec<_>>()));
            record(
                &self.diag,
                "cloud_state",
                &[
                    ("roots", &oriel_core::perf::json!(roots).to_string()),
                    ("view", &format!("{:?}", pane.views.mode)),
                    ("cloud_only", &counts[0].to_string()),
                    ("always_available", &counts[1].to_string()),
                    ("synced", &counts[2].to_string()),
                    ("none", &counts[3].to_string()),
                ],
            );
        }
    }
}
#[cfg(not(feature = "release"))]
fn injected_roots(json: &str) -> std::result::Result<RootSet, String> {
    use oriel_fs::cloud::Layer;
    let parsed = oriel_core::json::from_str::<oriel_core::json::Value>(json);
    let control_path = parsed
        .as_ref()
        .ok()
        .and_then(|v| v.as_array())
        .is_some_and(|roots| {
            roots
                .iter()
                .filter_map(|r| r.get("path")?.as_str())
                .any(|p| p.chars().any(char::is_control))
        });
    let json = match parsed {
        Ok(value) if !control_path => value,
        _ => oriel_core::json::from_str(&escape_windows_paths(json)).map_err(|e| e.to_string())?,
    };
    let roots = json
        .as_array()
        .ok_or("expected an array of cloud roots")?
        .iter()
        .map(|r| {
            let path = r
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or("missing path")?;
            if oriel_core::location::VirtualLocation::from_path(Path::new(path)).is_some()
                || !oriel_fs::is_local_drive_path(Path::new(&path.replace('/', "\\")))
            {
                return Err("cloud roots require a local path");
            }
            Ok(CloudRoot::new(
                path.into(),
                r.get("label")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Cloud")
                    .into(),
                Layer::Injected,
            ))
        })
        .collect::<std::result::Result<Vec<_>, &str>>()?;
    // Pure hook, including when used at launch: no filesystem/registry access.
    let physical: Vec<_> = ('A'..='Z')
        .map(|c| std::path::PathBuf::from(format!("{c}:\\")))
        .collect();
    Ok(RootSet::new(roots, &physical, None))
}

#[cfg(not(feature = "release"))]
fn escape_windows_paths(mut json: &str) -> String {
    // Dev argv also arrives with literal Windows separators. Repair only drive
    // paths, leaving JSON syntax and escapes in labels subject to strict parsing.
    let mut result = String::with_capacity(json.len());
    while let Some(key) = json.find("\"path\"") {
        let end = key + "\"path\"".len();
        result.push_str(&json[..end]);
        json = &json[end..];
        let Some(value) = json
            .trim_start()
            .strip_prefix(':')
            .map(str::trim_start)
            .and_then(|v| v.strip_prefix('"'))
        else {
            continue;
        };
        let bytes = value.as_bytes();
        if !bytes.first().is_some_and(u8::is_ascii_alphabetic) || bytes.get(1..3) != Some(b":\\") {
            continue;
        }
        result.push_str(&json[..json.len() - value.len()]);
        let end = value.find('"').unwrap_or(value.len());
        let mut path = value[..end].chars().peekable();
        while let Some(c) = path.next() {
            result.push(c);
            if c == '\\' {
                result.push('\\');
                if path.peek() == Some(&'\\') {
                    path.next();
                }
            }
        }
        json = &value[end..];
    }
    result.push_str(json);
    result
}

#[cfg(all(test, not(feature = "release")))]
mod tests {
    use super::*;
    #[test]
    fn cloud_breadcrumbs_keep_full_names_and_targets_only_at_registered_roots() {
        use crate::pane::address::AddressBar;
        let engine = oriel_render::TextEngine::new().unwrap();
        let ui = crate::demo::Demo::new((1200, 600), 96);
        let mut bar = AddressBar::default();
        for name in ["OneDrive", "iCloud Drive"] {
            let root = std::path::PathBuf::from(r"D:\Users\Example").join(name);
            let path = root.join("Ordinary Folder");
            let roots = RootSet::new(
                vec![CloudRoot::new(
                    root.clone(),
                    name.into(),
                    oriel_fs::cloud::Layer::Injected,
                )],
                &[],
                None,
            );
            ROOTS.with_borrow_mut(|r| *r = Some(Arc::new(roots)));
            bar.invalidate_text();
            bar.prepare(&engine, &path, &ui, true, &crate::strings::EN)
                .unwrap();
            ROOTS.with_borrow_mut(|r| *r = None);
            let pieces = bar.accessibility_pieces();
            let (index, label, rect, enabled) = &pieces[3];
            assert_eq!(label, name);
            assert!(*enabled);
            assert_eq!(rect[2] - rect[0], 28.);
            assert_eq!(bar.target(*index), Some(root));
            assert!(pieces[4].2[2] - pieces[4].2[0] > 28.);
            bar.invalidate_text();
            bar.prepare(&engine, &path, &ui, true, &crate::strings::EN)
                .unwrap();
            let r = bar.accessibility_pieces()[3].2;
            assert!(r[2] - r[0] > 28.);
        }
    }
    #[test]
    fn injection_is_pure_and_rejects_virtual_locations() {
        let roots = injected_roots(r#"[{"path":"D:\\project\\Orielfolder\\oriel-tests\\runs\\cargo\\m8-cloud\\root","label":"FakeCloud"}]"#)
            .unwrap();
        assert!(roots.contains(Path::new(
            r"D:\project\Orielfolder\oriel-tests\runs\cargo\m8-cloud\root\child"
        )));
        assert_eq!(roots.roots[0].label, "FakeCloud");
        assert!(injected_roots(r#"[{"path":"ftp://host/folder"}]"#).is_err());
        assert!(injected_roots("broken").is_err());
    }

    #[test]
    fn injection_accepts_the_desktop_argument_and_standard_json_path_escaping() {
        for json in [
            r#"[{"path":"D:\project\Orielfolder\oriel-tests\runs\cargo\m8-cloud\root","label":"FakeCloud"}]"#,
            r#"[{"path":"D:\\project\\Orielfolder\\oriel-tests\\runs\\cargo\\m8-cloud\\root","label":"FakeCloud"}]"#,
            r#"[{"path":"D:\new\test\root","label":"FakeCloud"}]"#,
        ] {
            let roots = injected_roots(json).unwrap();
            let path = &roots.roots[0].path;
            assert!(!path.to_string_lossy().chars().any(char::is_control));
            assert!(path.to_string_lossy().contains(r"\root"));
            assert_eq!(roots.roots[0].label, "FakeCloud");
        }
        assert!(injected_roots(r#"[{"path":"D:\\cloud","label":"bad\q"}]"#).is_err());
    }

    #[test]
    fn actual_pane_queue_keeps_running_after_launch_mid_queue_and_failed_injection() {
        use crate::pane::{
            browse::{StartupLoad, Wake},
            parts::OwnedPane,
        };
        use oriel_core::{
            cli::Cli,
            perf::{PerfWriter, ProcessClock},
            settings::Settings,
        };
        let root_guard = oriel_core::test_root::TestDir::new("m88-target", "cloud-hook");
        let root = root_guard.path().to_owned();
        assert!(oriel_core::location::VirtualLocation::from_path(&root).is_none());
        oriel_fs::route::write_gate(&root).unwrap();
        let paths = AppPaths::from_local_app_data(&root);
        let clock = ProcessClock::new().unwrap();
        let events_path = root.join("events.jsonl");
        let diag = Rc::new(RefCell::new(Diagnostics::new(
            oriel_core::log::Logger::open(&paths, clock).unwrap(),
            Some(PerfWriter::create(&events_path).unwrap()),
            clock,
        )));
        let raw = r#"cloud:roots:[{"path":"D:\project\Orielfolder\oriel-tests\runs\cargo\m8-cloud\root","label":"FakeCloud"}]"#;
        let escaped = r#"cloud:roots:[{"path":"D:\\project\\Orielfolder\\oriel-tests\\runs\\cargo\\m8-cloud\\root","label":"FakeCloud"}]"#;
        for (actions, launch, expected_states) in [
            (
                format!("{raw}+cloud:state+cloud:state"),
                true,
                vec![true, true],
            ),
            (format!("{escaped}+cloud:state"), true, vec![true]),
            (
                format!("cloud:state+{raw}+cloud:state"),
                false,
                vec![false, true],
            ),
            (
                format!("cloud:roots:broken+cloud:state+{escaped}+cloud:state"),
                true,
                vec![false, true],
            ),
            (
                "cloud:state+cloud:roots:broken+cloud:state".into(),
                false,
                vec![false, false],
            ),
        ] {
            let cli = Cli::parse(["--test-hook".into(), format!("ops={actions}").into()]).unwrap();
            let settings = Settings::default();
            let (tx, rx) = mpsc::channel();
            let wake = Wake::default();
            let load = StartupLoad {
                loader: oriel_fs::FolderLoader::new(move |r| {
                    let _ = tx.send(r);
                })
                .unwrap(),
                results: rx,
                wake: wake.clone(),
                generation: 0,
                path: r"D:\project\Orielfolder\oriel-tests\runs\cargo\m8-cloud\root".into(),
                initial_error: None,
                fallback: None,
            };
            let mut pane = OwnedPane::new(&cli, &settings, load, wake.window, paths.action_log());
            let mut cloud = State::default();
            let start = pane.as_pane().take_cloud_roots_hook();
            assert_eq!(start.is_some(), launch);
            if let Some(start) = start {
                cloud.inject_roots(start.strip_prefix("roots:").unwrap(), &diag);
            }
            let mut states = Vec::new();
            while let Some(step) = pane.as_pane().take_test_op() {
                if let Some(json) = step.strip_prefix("cloud:roots:") {
                    if let Some(roots) = cloud.inject_roots(json, &diag) {
                        assert_eq!(
                            roots.roots[0].path,
                            std::path::PathBuf::from(
                                r"D:\project\Orielfolder\oriel-tests\runs\cargo\m8-cloud\root"
                            )
                        );
                    }
                } else {
                    assert_eq!(step, "cloud:state");
                    states.push(cloud.injected);
                }
            }
            assert_eq!(states, expected_states, "{actions}");
            assert!(pane.w.test_hook.as_ref().unwrap().ops.is_empty());
            assert_eq!(pane.as_pane().take_test_op(), None);
        }
        diag.borrow_mut().finish().unwrap();
        drop(diag);
        let events: Vec<oriel_core::json::Value> = std::fs::read_to_string(events_path)
            .unwrap()
            .lines()
            .map(|line| oriel_core::json::from_str(line).unwrap())
            .collect();
        let injections: Vec<_> = events
            .iter()
            .filter(|e| e["event"] == "cloud_roots_injected")
            .collect();
        assert_eq!(injections.len(), 4);
        assert!(injections.iter().all(|e| e["count"] == "1"));
        assert_eq!(
            events
                .iter()
                .filter(|e| e["event"] == "cloud_roots_error")
                .count(),
            2
        );
    }

    #[test]
    fn listing_badges_follow_attributes_on_refresh_and_disappear_outside_local_roots() {
        use crate::pane::model::FolderModel;
        use oriel_fs::{cloud::CloudState, Entry, FolderListing};
        let roots = injected_roots(r#"[{"path":"D:\\cloud","label":"FakeCloud"}]"#).unwrap();
        ROOTS.with_borrow_mut(|r| *r = Some(Arc::new(roots)));
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                ROOTS.with_borrow_mut(|r| *r = None);
            }
        }
        let _reset = Reset;
        let listing = |attributes| {
            Arc::new(FolderListing {
                entries: vec![
                    Entry::new("item.txt".encode_utf16().collect(), attributes, 10, 42).unwrap(),
                ],
                directory_mtime: 0,
                timings: Default::default(),
            })
        };
        let mut model = FolderModel::new(&crate::strings::EN);
        model.root = r"D:\cloud\folder".into();
        model.set_listing(listing(0x400000));
        assert_eq!(model.cloud_state(0), Some(CloudState::CloudOnly));
        model.selection.click(&model.indices, 0, false, false);
        let root = model.root.clone();
        model.sync_listing(listing(0x80000), &root, &root);
        assert_eq!(model.cloud_state(0), Some(CloudState::AlwaysAvailable));
        assert!(model.selection.selected.contains(&0));
        model.sync_listing(listing(0x180020), &root, &root);
        assert_eq!(model.cloud_state(0), None);
        model.sync_listing(listing(0x100000), &root, &root);
        assert_eq!(model.cloud_state(0), Some(CloudState::Synced));
        for root in [
            r"D:\cloudX",
            "archive://D:/cloud/a.zip!/",
            "ftp://host/cloud",
            r"\\server\cloud",
        ] {
            model.root = root.into();
            model.set_listing(listing(0x400000));
            assert_eq!(model.cloud_state(0), None, "{root}");
        }
    }

    #[test]
    fn cloud_status_layout_follows_late_detection_and_navigation_per_pane() {
        use crate::views::{details::columns::Column, testing::Harness, View};
        use oriel_fs::{cloud::CloudState, Entry, FolderListing};
        let listing = Arc::new(FolderListing {
            entries: vec![Entry::new("item".encode_utf16().collect(), 0x100000, 0, 0).unwrap()],
            directory_mtime: 0,
            timings: Default::default(),
        });
        let mut pane = Harness::details(&crate::strings::EN);
        let mut other = Harness::details(&crate::strings::EN);
        other.v = crate::views::details::Details::with_prefs(pane.v.prefs().clone());
        pane.m.root = r"D:\cloud".into();
        other.m.root = r"D:\local".into();
        for d in [&mut pane, &mut other] {
            d.layout([0., 0., 760., 400.], 96);
            d.set_listing(listing.clone());
            assert!(!d.v.columns.shows(Column::CloudStatus));
            assert!(!d.v.bars.iter().any(|b| b.horizontal));
        }

        let roots = injected_roots(r#"[{"path":"D:\\cloud"}]"#).unwrap();
        ROOTS.with_borrow_mut(|r| *r = Some(Arc::new(roots)));
        for d in [&mut pane, &mut other] {
            d.m.refresh_cloud();
            d.v.refresh(&d.m);
        }
        assert!(pane.v.columns.shows(Column::CloudStatus));
        assert_eq!(pane.v.columns.width(Column::CloudStatus), 72.);
        assert_eq!(pane.m.cloud_state(0), Some(CloudState::Synced));
        assert!(!pane.v.bars.iter().any(|b| b.horizontal));
        // The minimum is 388 px locally and 430 px with the cloud column.
        for d in [&mut pane, &mut other] {
            d.layout([0., 0., 410., 400.], 96);
        }
        assert!(pane.v.bars.iter().any(|b| b.horizontal));
        assert!(!other.v.columns.shows(Column::CloudStatus));
        assert!(!other.v.bars.iter().any(|b| b.horizontal));

        pane.v.horizontal_key(true);
        assert!(pane.v.x.position > 0.);
        pane.m.root = other.m.root.clone();
        pane.set_listing(listing.clone());
        assert!(!pane.v.columns.shows(Column::CloudStatus));
        assert_eq!(pane.v.x.position, 0.);
        pane.m.root = r"D:\cloud".into();
        pane.set_listing(listing);
        assert!(pane.v.columns.shows(Column::CloudStatus));
        assert!(!pane.v.take_prefs_dirty());
        assert_eq!(pane.v.prefs().borrow().generation, 1);
        ROOTS.with_borrow_mut(|r| *r = None);
    }

    #[test]
    fn inline_tree_classifies_each_child_listing_at_the_cloud_root_boundary() {
        use crate::pane::{model::FolderModel, tree::BASE};
        use oriel_fs::{cloud::CloudState, Entry, FolderListing};
        ROOTS.with_borrow_mut(|r| {
            *r = Some(Arc::new(
                injected_roots(r#"[{"path":"D:\\cloud"}]"#).unwrap(),
            ))
        });
        let mut model = FolderModel::new(&crate::strings::EN);
        model.root = r"D:\".into();
        let listing = |name: &str, attributes| {
            Arc::new(FolderListing {
                entries: vec![Entry::new(name.encode_utf16().collect(), attributes, 0, 0).unwrap()],
                directory_mtime: 0,
                timings: Default::default(),
            })
        };
        model.set_tree_enabled(true);
        model.set_listing(listing("cloud", 0x10));
        let path = model.toggle_expanded(0).unwrap();
        assert!(model.tree_loaded(&path, Ok(listing("local.txt", 0x100000))));
        assert_eq!(model.cloud_state(0), None);
        assert_eq!(model.cloud_state(BASE), Some(CloudState::Synced));
        use crate::views::{details::columns::Column, View};
        let mut details = crate::views::details::Details::new();
        details.layout(&model, [0., 0., 760., 400.], 96, Default::default());
        assert!(!details.columns.shows(Column::CloudStatus));
        assert!(details.columns.shows(Column::Name), "child badge on icon");
        ROOTS.with_borrow_mut(|r| *r = None);
    }
}
