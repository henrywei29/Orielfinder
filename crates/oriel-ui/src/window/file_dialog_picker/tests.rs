use super::{layout::*, model::*, *};
use oriel_core::file_dialog::FileTypeFilter;
use oriel_fs::Entry;
use std::sync::atomic::AtomicBool;

#[cfg(not(feature = "release"))]
mod list_icons;

pub(super) struct FakeBin {
    dir: oriel_core::test_root::TestDir,
    allow_volume: AtomicBool,
    refused: std::sync::Mutex<std::collections::HashSet<PathBuf>>,
    recycled: std::sync::Mutex<Vec<String>>,
}

impl FakeBin {
    pub(super) fn new() -> Self {
        Self::with_volume(true)
    }

    fn with_volume(allow_volume: bool) -> Self {
        Self {
            dir: oriel_core::test_root::TestDir::new("picker-tests", "fake-bin"),
            allow_volume: AtomicBool::new(allow_volume),
            refused: Default::default(),
            recycled: Default::default(),
        }
    }

    pub(super) fn refuse(&self, path: PathBuf) {
        self.refused.lock().unwrap().insert(path);
    }

    pub(super) fn contains(&self, name: &str) -> bool {
        self.recycled
            .lock()
            .unwrap()
            .iter()
            .any(|item| item == name)
    }
}

impl oriel_ops::jobs::ShellOps for FakeBin {
    fn delete(
        &self,
        _: &[PathBuf],
        _: bool,
        _: &mut dyn FnMut(oriel_ops::progress::Progress),
        _: &dyn Fn() -> bool,
    ) -> Vec<oriel_ops::jobs::DeleteResult> {
        panic!("unexpected permanent delete")
    }

    fn recycle_only(
        &self,
        paths: &[PathBuf],
        _: &mut dyn FnMut(oriel_ops::progress::Progress),
        _: &dyn Fn() -> bool,
    ) -> Vec<oriel_ops::jobs::DeleteResult> {
        use oriel_ops::jobs::DeleteResult;
        let refused = self.refused.lock().unwrap();
        let mut recycled = self.recycled.lock().unwrap();
        paths
            .iter()
            .map(|path| {
                assert!(oriel_core::test_root::is_run_path(path));
                if refused.contains(path) {
                    return DeleteResult::NotRecyclable;
                }
                if !path.exists() {
                    return DeleteResult::Missing;
                }
                let leaf = path.file_name().unwrap().to_string_lossy().into_owned();
                let target = self.dir.path().join(format!("{}-{leaf}", recycled.len()));
                assert!(oriel_core::test_root::is_run_path(&target));
                std::fs::rename(path, &target).unwrap();
                recycled.push(leaf);
                DeleteResult::Deleted { bin_id: None }
            })
            .collect()
    }

    fn restore(&self, _: &[Vec<u8>]) -> Vec<oriel_ops::jobs::RestoreResult> {
        unreachable!()
    }

    fn can_recycle(&self, path: &Path) -> bool {
        assert!(oriel_core::test_root::is_run_path(path));
        self.allow_volume.load(Ordering::Relaxed)
    }

    fn create_shortcut(
        &self,
        _: &Path,
        _: &Path,
        _: &Path,
    ) -> std::result::Result<(), oriel_ops::jobs::OpError> {
        unreachable!()
    }
}

#[test]
fn refusal_never_falls_back_to_permanent_deletion() {
    let dir = oriel_core::test_root::TestDir::new("picker-tests", "refuse");
    let path = dir.path().join("keep.txt");
    std::fs::write(&path, b"keep").unwrap();

    let unsupported = FakeBin::with_volume(false);
    assert_eq!(
        deletion::recycle_selection(&unsupported, std::slice::from_ref(&path)),
        1
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"keep");

    let bin = FakeBin::new();
    bin.refuse(path.clone());
    assert_eq!(
        deletion::recycle_selection(&bin, std::slice::from_ref(&path)),
        1
    );
    assert_eq!(std::fs::read(path).unwrap(), b"keep");
}

#[test]
fn picker_delete_respects_confirmation_and_cancellation() {
    let mut settings = Settings::default();
    assert!(!deletion::confirmed(&settings, || false));
    settings.set_bool("ConfirmDelete", false);
    assert!(deletion::confirmed(&settings, || panic!(
        "unexpected prompt"
    )));
    settings.set_bool("ConfirmDelete", true);
    assert!(deletion::confirmed(&settings, || true));
}

fn model(mode: PickerMode) -> Model {
    let mut m = Model::new(
        PickerRequest {
            mode,
            options: 0,
            title: None,
            ok_label: None,
            file_name_label: None,
            initial_folder: Some(r"D:\work".into()),
            initial_file_name: String::new(),
            default_ext: None,
            file_type_index: 1,
            owner_hwnd: 0,
            file_types: ["*.txt", "*.png"]
                .into_iter()
                .map(|spec| FileTypeFilter {
                    label: spec.into(),
                    spec: spec.into(),
                })
                .collect(),
        },
        PathBuf::new(),
    );
    m.replace(
        ["sub", "a.txt", "b.txt", "c.txt", "d.png"]
            .iter()
            .enumerate()
            .map(|(i, name)| {
                Entry::unkeyed(
                    &name.encode_utf16().collect::<Vec<_>>(),
                    if i == 0 { 16 } else { 0 },
                    0,
                    0,
                )
            })
            .collect(),
    );
    m
}

#[test]
fn compact_geometry_and_hit_targets_scale() {
    use oriel_core::view_mode::Density;
    for dpi in [96, 144, 192] {
        for (w, h) in [DEFAULT, MINIMUM] {
            for density in Density::ALL {
                for zoom in [0., 2.5, 5.] {
                    for split in [true, false] {
                        let metrics = Metrics::new(density.spacing(), zoom);
                        let scale = dpi as f32 / 96.;
                        let g = Layout::new(
                            ((w * scale) as i32, (h * scale) as i32),
                            dpi,
                            split,
                            true,
                            metrics,
                            None,
                            LabelWidths {
                                name: 132.,
                                ok: 202.,
                                cancel: 104.,
                                jump: 152.,
                                native: 184.,
                            },
                        );
                        assert_eq!(g.row, metrics.row);
                        assert!(g.side[2] >= 168. && g.side[2] <= 188.);
                        assert_eq!(g.side[2], g.list[0]);
                        assert!(g.address[2] - g.address[0] >= 100.);
                        assert!(g.back[1] >= 30. && g.back[3] < g.side[1]);
                        assert!(g.list[1] > g.side[1] && g.list[3] - g.list[1] > 2. * g.row);
                        assert!(g.back[2] <= g.up[0] && g.up[2] <= g.new_folder[0]);
                        for (left, right) in [(g.new_folder, g.rename), (g.rename, g.delete)] {
                            assert_eq!(left[2] + 4., right[0]);
                            assert_eq!(right[2] - right[0], g.up[2] - g.up[0]);
                        }
                        assert!(g.delete[2] + 8. <= g.address[0]);
                        assert_eq!(g.native[0] - g.address[2], 6.);
                        assert_eq!(g.address[0], g.side[2].max(g.delete[2] + 8.));
                        assert_eq!(g.side[2], 168. + 4. * metrics.level() as f32);
                        assert_eq!(g.jump[2], g.arrow[0]);
                        assert_eq!(g.arrow[2] > g.arrow[0], split);
                        assert_eq!(g.cancel[0] - g.arrow[2], 8.);
                        assert!(g.jump[0] > 22. && g.jump[2] - g.jump[0] >= 78.);
                        for r in [g.jump, g.arrow, g.cancel] {
                            assert_eq!((r[1], r[3]), (g.ok[1], g.ok[3]));
                        }
                        assert!(g.native[2] <= w && g.name[1] > g.list[3]);
                        assert!(g.name[2] < g.filter[0] && g.name[2] - g.name[0] > 120.);
                        assert!(g.name[3] < g.ok[1] && g.filter[3] < g.cancel[1]);
                        assert_eq!(g.ok[0] - g.cancel[2], 8.);
                        for r in [g.cancel, g.ok] {
                            assert!(
                                r[2] - r[0] >= 84. && r[3] - r[1] >= 30. && r[3] <= h && r[2] <= w
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn german_150_dpi_narrow_toolbar_never_overlaps() {
    let mut settings = Settings::default();
    settings.set_string("Language", "de");
    language::initialize(&settings);
    let labels = PickerText::current();
    let engine = TextEngine::new().unwrap();
    let dpi = 144u32;
    let scale = dpi as f32 / 96.;
    let px = (
        (MINIMUM.0 * scale).round() as i32,
        (MINIMUM.1 * scale).round() as i32,
    );
    for mode in [
        PickerMode::PickFolders,
        PickerMode::OpenSingle,
        PickerMode::OpenMulti,
        PickerMode::Save,
    ] {
        let m = model(mode);
        for zoom in [0., 2.5, 5.] {
            let metrics = Metrics::new(oriel_core::view_mode::Density::Spacious.spacing(), zoom);
            let widths = LabelWidths::measure(&engine, &m.req, &labels, metrics.item_font);
            let g = Layout::new(px, dpi, true, m.filters(), metrics, None, widths);
            let top_bar = [
                g.back,
                g.up,
                g.new_folder,
                g.rename,
                g.delete,
                g.address,
                g.native,
            ];
            for pair in top_bar.windows(2) {
                assert!(pair[0][2] < pair[1][0], "{mode:?} zoom={zoom}: {top_bar:?}");
            }
            assert!(g.delete[2] + 8. <= g.address[0]);
            assert_eq!(g.address[0], g.side[2].max(g.delete[2] + 8.));
            assert!(g.address[2] - g.address[0] >= 100.);
            assert!(g.native[2] <= g.width);
            assert!(g.status[2] < g.jump[0] && g.jump[2] == g.arrow[0]);
            assert!(g.arrow[2] < g.cancel[0] && g.cancel[2] < g.ok[0] && g.ok[2] <= g.width);
        }
    }
}

#[test]
fn sidebar_clamps_and_keeps_address_and_columns_aligned() {
    for dpi in [96, 144, 192] {
        for w in [560, 1200] {
            for density in oriel_core::view_mode::Density::ALL {
                for zoom in [0., 2.5, 5.] {
                    for (requested, expected) in [
                        (-100., 136.),
                        (223.5, 223.5),
                        (900., if w == 560 { 300. } else { 360. }),
                    ] {
                        let g = Layout::new(
                            (w * dpi / 96, 360 * dpi / 96),
                            dpi as u32,
                            true,
                            true,
                            Metrics::new(density.spacing(), zoom),
                            Some(requested),
                            LabelWidths {
                                name: 500.,
                                ok: 500.,
                                cancel: 500.,
                                jump: 500.,
                                native: 500.,
                            },
                        );
                        assert_eq!(g.side[2], expected);
                        assert_eq!(g.list[0], expected);
                        assert_eq!(g.columns[0].1[0], expected);
                        assert_eq!(g.address[0], expected.max(g.delete[2] + 8.));
                        assert_eq!(
                            g.splitter,
                            [expected - 4., g.side[1], expected + 4., g.side[3]]
                        );
                        assert!(g.delete[2] + 8. <= g.address[0]);
                        assert!(g.list[2] - expected >= 260.);
                        assert!(g.address[2] - g.address[0] >= 100.);
                        assert_eq!(g.native[0] - g.address[2], 6.);
                        assert!(g.status[0] < g.status[2]);
                        assert_eq!(g.status[2], g.jump[0] - 10.);
                        assert!(g.jump[2] - g.jump[0] >= 78.);
                        assert!(g.arrow[2] < g.cancel[0] && g.cancel[2] < g.ok[0]);
                    }
                }
            }
        }
    }
}

#[test]
fn jump_and_arrow_share_cancel_idle_fill_and_hover_independently() {
    let p = crate::theme::palette();
    let jump = [10., 10., 110., 40.];
    let arrow = [110., 10., 134., 40.];
    for (r, other) in [(jump, arrow), (arrow, jump)] {
        let hover = Some([r[0], 20.]);
        assert_eq!(paint::secondary_fill(r, hover, None), p.bg_hover);
        assert_eq!(paint::secondary_fill(r, hover, Some(r)), p.bg_active);
        assert_eq!(paint::secondary_fill(other, hover, Some(r)), p.bg_layer2);
        assert_eq!(paint::secondary_fill(r, None, Some(r)), p.bg_layer2);
        assert_eq!(paint::secondary_fill(r, None, None), p.bg_layer2);
    }
}

#[test]
fn compact_caption_owns_only_title_and_resize_edges() {
    for dpi in [96, 144, 192] {
        let px = |v: i32| v * dpi as i32 / 96;
        let g = frame_geometry(px(720), px(460), dpi);
        let hit = |x, y| native_hit(hit_test(&g, px(x), px(y), false, &[]));
        assert_eq!(hit(1, 1), HTTOPLEFT);
        assert_eq!(hit(2, 110), HTLEFT);
        assert_eq!(hit(300, 459), HTBOTTOM);
        assert_eq!(hit(300, 15), HTCAPTION);
        for (x, code) in [(600, HTMINBUTTON), (650, HTMAXBUTTON), (700, HTCLOSE)] {
            assert_eq!(hit(x, 15), code);
        }
        for x in [20, 55, 150, 430, 590, 670] {
            assert_eq!(hit(x, 39), HTCLIENT);
        }
        assert_eq!(hit_test(&g, 1, 1, true, &[]), Hit::Caption);
    }
}

#[test]
fn live_preferences_use_canonical_keys_and_preserve_real_filename() {
    let mut settings = Settings::default();
    let mut prefs = Preferences::read(&settings);
    settings.set_string("density", "spacious");
    settings.set_number("iconFontScale", 3.);
    settings.set_bool("AnimationsEnabled", false);
    settings.set_bool("showFileExtensions", false);
    settings.set_bool("showHiddenFiles", true);
    assert!(prefs.reload(&settings));
    assert_eq!(prefs.metrics.row, 35.);
    assert!(prefs.hidden && !prefs.animate && !prefs.show_extensions);
    assert!(!prefs.reload(&settings));
    let mut m = model(PickerMode::OpenSingle);
    assert_eq!(
        String::from_utf16_lossy(m.entry(1).unwrap().display_name(prefs.show_extensions)),
        "a"
    );
    let text = m.select(1, false, false).unwrap();
    assert_eq!(text, "a.txt");
    assert_eq!(m.targets(&text).unwrap(), [m.folder.join("a.txt")]);
}

#[test]
fn sort_keeps_folders_first_and_selection_attached_to_files() {
    use oriel_fs::SortColumn::*;
    let mut m = model(PickerMode::OpenMulti);
    m.select(1, false, false);
    m.select(2, true, false);
    for col in [Name, Modified, Size] {
        m.sort_by(col);
        if m.sort.direction == oriel_fs::SortDirection::Ascending {
            m.sort_by(col);
        }
        assert!(m.entry(0).unwrap().is_dir());
        assert_eq!(m.entry(m.focus.unwrap()).unwrap().name_string(), "b.txt");
        assert!(m
            .selected
            .iter()
            .all(|&r| m.entry(r).unwrap().name_string() != "c.txt"));
        if col == Name {
            assert_eq!(m.entry(1).unwrap().name_string(), "c.txt");
        }
    }
}

#[test]
fn live_filter_switch_keeps_directories_and_updates_save_only() {
    let mut m = model(PickerMode::Save);
    assert_eq!(m.rows.len(), 4);
    assert_eq!(m.change_filter(2, "a.txt"), "a.png");
    assert_eq!(m.rows, vec![0, 4]);
    m.req.mode = PickerMode::OpenSingle;
    assert_eq!(m.change_filter(1, "a.png"), "a.png");
    assert_eq!(m.rows.len(), 4);
}

#[test]
fn wheel_retarget_carries_velocity_and_touchpad_moves_in_same_turn() {
    let mut a = scroll::Axis::default();
    wheel(&mut a, -120, 3, (200., 28.), 100, 0., true);
    a.tick(119.);
    let before = a.position;
    a.tick(120.);
    let at = a.position;
    wheel(&mut a, -120, 3, (200., 28.), 100, 120., true);
    a.tick(121.);
    assert!(at > before && a.position - at >= (at - before) * 0.9);
    let old = a.position;
    wheel(&mut a, -20, 3, (200., 28.), 100, 122., true);
    assert!((a.position - old - 14.).abs() < 0.01);
    assert!(a.target > a.position);
}

#[test]
fn ctrl_toggle_shift_range_and_manual_multi_names() {
    let mut m = model(PickerMode::OpenMulti);
    assert_eq!(m.select(1, false, false).as_deref(), Some("a.txt"));
    assert_eq!(
        m.select(2, true, false).as_deref(),
        Some(r#""a.txt" "b.txt""#)
    );
    assert_eq!(m.select(2, true, false).as_deref(), Some("a.txt"));
    m.select(1, false, false);
    let names = m.select(3, false, true).unwrap();
    assert_eq!(parse_names(&names), Some(vec!["a.txt", "b.txt", "c.txt"]));
    assert_eq!(
        parse_names(r#""a file.txt" "b.txt""#),
        Some(vec!["a file.txt", "b.txt"])
    );
    assert!(parse_names(r#""a.txt" "b"#).is_none());
    assert_eq!(
        m.targets(r#""a.txt" "b.txt""#).unwrap(),
        vec![m.folder.join("a.txt"), m.folder.join("b.txt")]
    );
}

#[test]
fn folders_only_and_pick_current_or_selected() {
    let mut m = model(PickerMode::PickFolders);
    assert_eq!(m.rows, vec![0]);
    assert_eq!(m.targets("").unwrap(), vec![m.folder.clone()]);
    let name = m.select(0, false, false).unwrap();
    assert_eq!(m.targets(&name).unwrap(), vec![m.folder.join("sub")]);
}

#[test]
fn fallback_uses_live_fields() {
    let mut m = model(PickerMode::Save);
    m.folder = r"D:\elsewhere".into();
    m.change_filter(2, "a.txt");
    assert_eq!(
        m.fallback("edited.png".into()),
        PickerResponse::FallbackToNative {
            folder: Some(m.folder),
            file_name: "edited.png".into(),
            file_type_index: 2
        }
    );
}

#[test]
fn active_paths_keep_z_order_and_ignore_case_and_missing() {
    let v = unique_dirs(
        [r"D:\Z", r"D:\missing", r"D:\a", r"d:\z\"].map(PathBuf::from),
        |p| !p.ends_with("missing"),
    );
    assert_eq!(v, vec![PathBuf::from(r"D:\Z"), PathBuf::from(r"D:\a")]);
}

#[test]
fn session_name_and_framing_are_bounded() {
    assert!(ipc::valid_name(r"\\.\pipe\test.12.0"));
    for bad in [
        "",
        r"\\server\pipe\test",
        r"\\.\pipe\",
        "\\\\.\\pipe\\test\0x",
    ] {
        assert!(!ipc::valid_name(bad));
    }
    assert!(!ipc::valid_name(&format!(r"\\.\pipe\{}", "a".repeat(504))));
    let mut data = Vec::new();
    ipc::write_frame(&mut data, "你好").unwrap();
    assert_eq!(&data[..4], &6u32.to_le_bytes());
    assert_eq!(ipc::read_frame(&mut data.as_slice(), 512).unwrap(), "你好");
    for bytes in [&[0u8; 4], &[1, 2, 0, 0], &[1, 0, 0, 0]] {
        assert!(ipc::read_frame(&mut bytes.as_slice(), 512).is_err());
    }
}

#[test]
fn reply_reaches_owner_while_picker_is_alive() {
    use std::io::{Read, Write};
    struct Wire<'a>(io::Cursor<Vec<u8>>, &'a Cell<bool>);
    impl Read for Wire<'_> {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            self.0.read(bytes)
        }
    }
    impl Write for Wire<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.0.position() != 0 {
                assert!(
                    self.1.get(),
                    "disabled owner gets the reply after destruction"
                );
            }
            self.0.write(bytes)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let m = model(PickerMode::PickFolders);
    for reply in [
        PickerResponse::Accepted {
            paths: vec![m.folder.clone()],
            file_type_index: 1,
        },
        PickerResponse::Cancelled,
        m.fallback(String::new()),
    ] {
        let alive = Cell::new(false);
        let mut data = vec![0];
        ipc::write_frame(&mut data, &m.req.to_json_string()).unwrap();
        let mut pipe = Wire(io::Cursor::new(data), &alive);
        ipc::exchange(&mut pipe, |_, send| {
            alive.set(true);
            let result = send(reply);
            alive.set(false);
            result
        })
        .unwrap();
    }
}

#[test]
fn ready_precedes_request_and_failed_window_preserves_native_state() {
    let mut m = model(PickerMode::Save);
    m.req.initial_file_name = "文档.txt".into();
    let mut data = vec![0]; // space for READY, followed by the proxy request
    ipc::write_frame(&mut data, &m.req.to_json_string()).unwrap();
    let reply = data.len();
    let mut wire = io::Cursor::new(data);
    ipc::exchange(&mut wire, |req, _| {
        assert_eq!(req, m.req);
        Err(io::Error::other("window creation failed"))
    })
    .unwrap();
    let bytes = wire.into_inner();
    assert_eq!(bytes[0], 1);
    let json = ipc::read_frame(&mut &bytes[reply..], oriel_core::file_dialog::MAX_FRAME).unwrap();
    assert_eq!(
        PickerResponse::from_json_str(&json).unwrap(),
        m.fallback("文档.txt".into())
    );
}

#[test]
fn confirmation_handles_parent_directory_overwrite_and_missing_files() {
    let mut m = model(PickerMode::Save);
    m.folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    m.req.file_types.clear();
    m.req.options = 2;
    let labels = PickerText::current();
    let check = |m: &Model, text: &str| {
        validate(&m.req, &m.folder, text, m.targets(text).unwrap(), &labels)
    };
    assert!(matches!(check(&m, "Cargo.toml"), Action::Accept(_, true)));
    assert!(matches!(check(&m,"src"),Action::Navigate(p) if p==m.folder.join("src")));
    assert!(matches!(check(&m,".."),Action::Navigate(p) if Some(p.as_path())==m.folder.parent()));
    m.req.default_ext = Some("pdf".into());
    assert!(
        matches!(check(&m,"report"),Action::Accept(paths,false) if paths==[m.folder.join("report.pdf")])
    );
    assert!(
        matches!(check(&m,"\"report\""),Action::Accept(paths,false) if paths==[m.folder.join("report")])
    );
    m.req.mode = PickerMode::OpenMulti;
    m.req.options = 0x1000;
    assert!(
        matches!(check(&m,r#""Cargo.toml" "missing.test""#),Action::Error(_,p) if p.ends_with("missing.test"))
    );
    m.req.mode = PickerMode::PickFolders;
    m.req.options = 0x800;
    assert!(matches!(check(&m, "Cargo.toml"), Action::Error(_, _)));
    assert!(matches!(check(&m,""),Action::Accept(paths,false) if paths==[m.folder.clone()]));
}

#[test]
fn cold_watcher_follows_atomic_settings_replacement_and_stops() {
    const CHILD: &str = "ORIEL_PICKER_SETTINGS_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let root = oriel_core::test_root::runs("picker-tests")
            .canonicalize()
            .unwrap();
        assert!(std::env::current_dir()
            .unwrap()
            .canonicalize()
            .unwrap()
            .starts_with(root));
        let mut settings = Settings::default();
        settings.set_string("Theme", "nord");
        settings.save(Path::new("settings.json")).unwrap();
        return;
    }
    let root_guard = oriel_core::test_root::TestDir::new("picker-tests", "watch");
    let root = root_guard.path();
    let paths = AppPaths::from_local_app_data(root);
    let file = paths.settings();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let mut settings = Settings::default();
    settings.set_string("Theme", "light");
    settings.save(&file).unwrap();
    let (tx, rx) = mpsc::channel();
    let guard = watch::Watch::start(paths.clone(), move |s, sidebar| {
        let _ = tx.send((s.get_string("Theme").unwrap(), sidebar));
    })
    .unwrap();
    let timeout = Duration::from_secs(5);
    assert_eq!(rx.recv_timeout(timeout).unwrap(), ("light".into(), false));
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .current_dir(file.parent().unwrap())
        .env(CHILD, "1")
        .args(["--exact", std::thread::current().name().unwrap()])
        .status()
        .unwrap();
    assert!(result.success());
    assert_eq!(rx.recv_timeout(timeout).unwrap(), ("nord".into(), false));
    std::fs::write(paths.favorites_snapshot(), "[]").unwrap();
    // One filesystem operation may emit several directory notifications.
    let deadline = Instant::now() + timeout;
    loop {
        let (theme, changed) = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        assert_eq!(theme, "nord");
        if changed {
            break;
        }
    }
    drop(guard);
    loop {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(e) => panic!("watcher did not stop: {e}"),
            Ok((theme, _)) => assert_eq!(theme, "nord"),
        }
    }
}

#[test]
fn sidebar_visibility_and_order_follow_preferences() {
    let paths =
        AppPaths::from_local_app_data(oriel_core::test_root::runs("picker-tests").join("empty"));
    let mut s = Settings::default();
    for key in [
        "SidebarShowFavorites",
        "SidebarShowLocalDrives",
        "SidebarShowCloud",
        "SidebarShowNetwork",
    ] {
        s.set_bool(key, false);
    }
    assert!(folders::sidebar(&folders::Options::read(&s), &s, &paths).is_empty());
    s.set_bool("SidebarShowFavorites", true);
    s.set_string("FavoritesOrderJson", r#"["D:\\Two","D:\\One"]"#);
    let rows = folders::sidebar(&folders::Options::read(&s), &s, &paths);
    let links: Vec<_> = rows
        .iter()
        .filter_map(|row| match row {
            folders::SideRow::Link(_, item) => Some(item.path.as_path()),
            _ => None,
        })
        .take(2)
        .collect();
    assert_eq!(links, [Path::new(r"D:\Two"), Path::new(r"D:\One")]);
}

fn check_splitter_drag(picker: &mut Picker) {
    let hwnd = picker.hwnd;
    let scale = picker.dpi as f32 / 96.;
    let mouse = |message, x: f32| MSG {
        hwnd,
        message,
        lParam: LPARAM(((120. * scale).round() as isize) << 16 | (x * scale).round() as isize),
        ..Default::default()
    };
    let editor_left = |child| {
        let mut r = RECT::default();
        // SAFETY: read the bounds of our live child EDIT into a stack rectangle.
        unsafe { GetWindowRect(child, &mut r) }.unwrap();
        r.left
    };
    let initial = picker.geo.side[2];
    let initial_address = picker.geo.address[0];
    let left = editor_left(picker.address.hwnd);
    picker.dispatch(&mouse(WM_LBUTTONDOWN, initial + 3.));
    assert!(picker.dragging_splitter.is_some());
    picker.dispatch(&mouse(WM_MOUSEMOVE, initial + 51.));
    assert!((picker.geo.side[2] - initial - 48.).abs() <= 1.);
    assert_eq!(picker.geo.side[2], picker.geo.address[0]);
    let address_shift = ((picker.geo.address[0] - initial_address) * scale).round() as i32;
    assert!((editor_left(picker.address.hwnd) - left - address_shift).abs() <= 1);
    picker.paint().unwrap();
    picker.dispatch(&mouse(WM_LBUTTONUP, initial + 51.));
    assert!(picker.dragging_splitter.is_none() && picker.dirty);
    let moved = picker.geo.side[2];
    picker.dispatch(&mouse(WM_LBUTTONDOWN, moved));
    // SAFETY: simulate losing our hidden picker's capture between queued messages.
    unsafe { ReleaseCapture() }.unwrap();
    picker.dispatch(&mouse(WM_MOUSEMOVE, 10.));
    assert!(picker.dragging_splitter.is_none());
    assert_eq!(picker.side_width, Some(moved));
    picker.dispatch(&mouse(WM_LBUTTONDBLCLK, moved));
    assert_eq!(picker.side_width, None);
    assert_eq!(picker.geo.side[2], initial);
    assert_eq!(picker.geo.address[0], initial_address);
    assert_eq!(editor_left(picker.address.hwnd), left);
}

#[test]
fn standalone_sta_receives_asset_wakes_and_draws_all_icon_packs() {
    // Isolate process-global asset requests from concurrent UI tests.
    const CHILD: &str = "ORIEL_PICKER_ASSET_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .env(CHILD, "1")
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .status()
            .unwrap();
        assert!(result.success());
        return;
    }
    // SAFETY: this isolated test thread creates an apartment before any UI resources.
    unsafe { OleInitialize(None) }.unwrap();
    THREAD.set(true);
    let hwnd = native::create(0, "Picker test").unwrap();
    let registration = hub::register_picker(hwnd);
    let settings = Settings::default();
    let dir = oriel_core::test_root::TestDir::new("picker-tests", "sta");
    let paths = AppPaths::from_local_app_data(dir.path());
    std::fs::create_dir_all(paths.logs()).unwrap();
    let clock = ProcessClock::new().unwrap();
    let diag = Rc::new(RefCell::new(Diagnostics::new(
        Logger::open(&paths, clock).unwrap(),
        None,
        clock,
    )));
    appearance::initialize(&settings, &diag);
    let mut picker = Picker::new(
        hwnd,
        model(PickerMode::Save),
        PickerText::current(),
        &settings,
    )
    .unwrap();
    picker.sync(true, false).unwrap();
    picker.paint().unwrap();
    for message in [WM_NCMOUSEMOVE, WM_MOUSELEAVE] {
        picker.hover = Some([picker.geo.jump[0] + 1., picker.geo.jump[1] + 1.]);
        picker.dirty = false;
        picker.dispatch(&MSG {
            hwnd,
            message,
            wParam: WPARAM(HTCAPTION as usize),
            ..Default::default()
        });
        assert_eq!(picker.hover, None);
        assert!(picker.dirty);
    }
    check_splitter_drag(&mut picker);
    let received = |message| {
        let mut msg = MSG::default();
        // SAFETY: only remove test notifications on our hidden HWND.
        unsafe { PeekMessageW(&mut msg, hwnd, message, message, PM_REMOVE).as_bool() }
    };
    let store = SettingsStore::new(&settings, paths.settings());
    store.on_change(settings::publish);
    store.set("density", "compact".into()).unwrap();
    store.set("iconFontScale", 2.into()).unwrap();
    assert!(received(settings::WM_SETTINGS_CHANGED));
    while received(settings::WM_SETTINGS_CHANGED) {}
    let settings = store.snapshot();
    store.close().unwrap();
    picker.settings = settings;
    picker.sync(false, false).unwrap();
    assert_eq!(picker.geo.row, 26.);
    picker.settings.set_string("Language", "zh-Hans");
    picker.settings.set_string("ProductIcon", "classic");
    picker.settings.set_bool("UseCustomAccent", true);
    picker.settings.set_string("CustomAccentColor", "#2050B0");
    picker.settings.set_bool("showFileExtensions", false);
    picker.model.folder = PathBuf::from(r"D:\Documents\Very long folder name\项目文档\Downloads");
    picker.sync(true, false).unwrap();
    assert!(!picker.prefs.show_extensions);
    assert_eq!(picker.product, Some(ProductIconId::Classic));
    picker.paint().unwrap();
    assert!(!picker.cache.crumbs.is_empty());
    assert!(picker
        .cache
        .crumbs
        .iter()
        .all(|(r, _)| r[0] >= picker.geo.address[0] && r[2] <= picker.geo.address[2]));
    while received(appearance::WM_PALETTE_CHANGED) {}

    for name in [
        "dark",
        "solarized-light",
        "nord",
        "onedark",
        "dracula",
        "tokyonight",
        "catppuccin",
        "gruvbox",
        "monokai",
        "light",
        "system",
    ] {
        picker.settings.set_string("Theme", name);
        picker.sync(true, false).unwrap();
        assert_eq!(appearance::current().unwrap().name, name);
        assert!(received(appearance::WM_PALETTE_CHANGED));
        picker.paint().unwrap();
    }
    for name in ["remix", "phosphor", "tabler", "system"] {
        picker.settings.set_string("IconPack", name);
        let start = Instant::now();
        picker.sync(true, false).unwrap();
        while appearance_assets::snapshot()
            .icon
            .as_ref()
            .map_or("system", |i| i.map.id.as_str())
            != name
            || appearance_assets::has_icon_pack() != (name != "system")
        {
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "timed out waiting for {name}"
            );
            if received(appearance_assets::WM_APPEARANCE_ASSET_READY) {
                picker.sync(true, false).unwrap();
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        picker.sync(true, false).unwrap();
        picker.paint().unwrap();
        assert_eq!(appearance_assets::metrics().row, 26.);
        let packed = name != "system";
        assert_eq!(appearance_assets::has_icon_pack(), packed);
        let r = [8., 8., 32., 32.];
        let mut results = [false; 3];
        picker
            .g
            .draw(
                |f| {
                    results = [
                        appearance_assets::file_icon(f, &[112, 110, 103], false, false, r, 0, 1.),
                        appearance_assets::folder_icon(f, 16., r, 0, 1.),
                        appearance_assets::structural_icon(f, |i| i.drive, 16., r, 0, 1.),
                    ];
                },
                false,
            )
            .map_err(|e| e.error)
            .unwrap();
        assert_eq!(results, [packed; 3], "{name}");
    }
    drop(registration);
    hub::notify_pickers(settings::WM_SETTINGS_CHANGED);
    assert!(!received(settings::WM_SETTINGS_CHANGED));
    picker.icons.detach(hwnd);
    picker.slot.store(0, Ordering::Release);
    picker.g.shutdown_quick_look(None);
    native::destroy(hwnd);
    drop(picker.name);
    drop(picker.address);
    drop(picker.engine);
    drop(picker.cache);
    THREAD.set(false);
    // SAFETY: the hidden window and D2D target have been released.
    unsafe { OleUninitialize() };
}
