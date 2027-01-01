use super::*;
use oriel_downloads::Rule;

#[test]
fn browser_start_is_idle_without_preparation_and_consumes_one_request() {
    let dir = oriel_core::test_root::TestDir::new("browser", "startup");
    let paths = AppPaths::from_local_app_data(dir.path());
    assert!(!check_browser_setup(&paths));
    assert!(!paths.data.exists());
    std::fs::create_dir_all(&paths.data).unwrap();
    std::fs::write(paths.data.join("browser-setup-pending"), []).unwrap();
    assert!(check_browser_setup(&paths));
    assert!(!check_browser_setup(&paths));
    assert_eq!(std::fs::read_dir(&paths.data).unwrap().count(), 0);
    let pending = std::sync::atomic::AtomicBool::new(true);
    assert!(!take_setup(&pending, true));
    assert!(take_setup(&pending, false));
    assert!(!take_setup(&pending, false));
}

fn config() -> Settings {
    let mut s = Settings::default();
    let mut rules = Rules::default();
    rules
        .add(Rule::new("portal.test", vec![PathBuf::from(r"D:\sample")], true).unwrap())
        .unwrap();
    s.set_string("DownloadRulesJson", &rules.to_json());
    s
}

#[test]
fn disabling_preserves_retention_for_an_immediate_undo() {
    let mut session = Session {
        days: 90,
        ..Session::default()
    };
    session.disable();
    assert_eq!(session.days, 90);
}

#[test]
fn disabled_start_does_no_io_and_import_changes_the_running_rules() {
    let mut s = config();
    let mut process = Owner::default();
    assert!(!process.configure(true, Config::enabled(&s)));
    assert!(process.queue.is_none());
    assert!(Config::enabled(&s).is_none());
    s.set_bool("DownloadRulesEnabled", true);
    let first = Config::enabled(&s).unwrap();
    assert!(first.rules.matching("portal.test").is_some());
    assert!(affects(&["DownloadRulesJson".into()]));
    assert!(affects(&["DownloadHistoryDays".into()]));
    assert!(affects(&["DownloadRulesEnabled".into()]));
    s.set_string(
        "DownloadRulesJson",
        &first.rules.to_json().replace("portal.test", "images.test"),
    );
    let next = Config::enabled(&s).unwrap();
    assert!(next.rules.matching("portal.test").is_none());
    assert!(next.rules.matching("images.test").is_some());
    s.set_string("DownloadRulesJson", "[]");
    assert!(Config::enabled(&s).is_none());
}

#[test]
fn two_windows_share_one_start_and_closing_one_does_not_stop_the_other() {
    let mut s = config();
    s.set_bool("DownloadRulesEnabled", true);
    let config = Config::enabled(&s);
    let mut process = Owner::default();
    assert!(!process.configure(false, config.clone()));
    assert!(process.configure(true, config.clone()));
    assert!(!process.configure(true, config.clone()));
    assert_eq!(process.config, config);
    assert!(!process.configure(true, config));
}

#[test]
fn tray_reconnect_is_independent_of_window_visibility() {
    let (tx, rx) = mpsc::channel();
    let process = Owner {
        queue: Some(tx),
        ready: true,
        ..Default::default()
    };
    process.drives_changed();
    assert!(matches!(rx.try_recv(), Ok(Request::Volumes)));
    assert!(rx.try_recv().is_err());
}

fn sample(phase: Phase) -> Snapshot {
    Snapshot {
        id: FileId {
            volume: 4,
            number: [7; 16],
        },
        name: "sample".into(),
        original: "sample".into(),
        size: 10,
        targets: vec![oriel_downloads::Destination {
            folder: "backup".into(),
            phase,
            issue: None,
            path: None,
            marked: None,
            bytes: 0,
            sampled: Instant::now(),
        }],
        moved: false,
        retained: None,
        restore: None,
        finished: phase == Phase::Done,
    }
}

#[test]
fn panel_only_opens_for_current_activity() {
    let mut panel = Visibility::default();
    let now = Instant::now();
    let done = sample(Phase::Done);
    let completed = |task: &Snapshot| Event::Completed(Box::new(task.clone()));
    assert!(!panel.update(std::slice::from_ref(&done), &[completed(&done)], now));
    assert!(panel.collapse.is_none());

    let mut undo = done.clone();
    undo.restore = Some(done.targets[0].clone());
    let undo_tasks = std::slice::from_ref(&undo);
    assert!(panel.update(undo_tasks, &[completed(&undo)], now));
    let deadline = now + Duration::from_secs(4);
    assert_eq!(panel.collapse, Some(deadline));
    for task in [&done, &undo] {
        assert!(panel.update(
            std::slice::from_ref(task),
            &[completed(task)],
            now + Duration::from_secs(2)
        ));
        assert_eq!(panel.collapse, Some(deadline));
    }
    assert!(!panel.update(undo_tasks, &[], deadline));
    assert!(panel.update(&[sample(Phase::Copying)], &[], deadline));
    assert!(panel.update(std::slice::from_ref(&done), &[completed(&done)], deadline));
    assert_eq!(panel.collapse, Some(deadline + Duration::from_secs(4)));

    let mut panel = Visibility::default();
    for phase in [Phase::Offline, Phase::Failed, Phase::Paused] {
        assert!(!panel.update(&[sample(phase)], &[], now));
    }
    assert!(panel.update(&[sample(Phase::Copying)], &[], now));
    let offline = sample(Phase::Offline);
    assert!(panel.update(std::slice::from_ref(&offline), &[Event::Offline], now));
    assert_eq!(panel.collapse, Some(now + Duration::from_secs(4)));
    assert!(!panel.update(&[offline], &[], now + Duration::from_secs(5)));
    let failed = sample(Phase::Failed);
    assert!(panel.update(
        std::slice::from_ref(&failed),
        &[Event::NeedsAttention(Box::new(failed.clone()))],
        now
    ));
    assert!(panel.update(&[failed], &[], now + Duration::from_secs(20)));
    assert!(panel.collapse.is_none());
    assert!(panel.update(&[sample(Phase::Done)], &[], now));
    assert!(panel.collapse.is_some());
    let paused = sample(Phase::Paused);
    panel.paused.insert(paused.id);
    assert!(panel.update(&[paused], &[], now));
    assert!(panel.collapse.is_none());
}

#[test]
fn lock_retry_stops_on_success_or_after_one_minute() {
    let now = Instant::now();
    let mut retry = None;
    for seconds in (0..60).step_by(3) {
        let at = now + Duration::from_secs(seconds);
        retry = lock_retry(retry, io::ErrorKind::AlreadyExists, at);
        assert_eq!(retry.unwrap().due, at + Duration::from_secs(3));
    }
    assert!(lock_retry(
        retry,
        io::ErrorKind::AlreadyExists,
        now + Duration::from_secs(60)
    )
    .is_none());
    assert!(lock_retry(retry, io::ErrorKind::NotFound, now).is_none());
    let mut session = Session {
        retry,
        ..Default::default()
    };
    session.disable();
    assert!(session.retry.is_none());
}

#[test]
fn mixed_row_offsets_are_indexed_once() {
    let mut feed = Feed {
        tasks: vec![sample(Phase::Copying); 1000],
        ..Default::default()
    };
    feed.index();
    assert_eq!(feed.lines.len(), 2000);
    assert_eq!(feed.lines[0].bottom, 36.);
    assert_eq!(feed.lines[1].bottom, 94.);
    assert_eq!(feed.lines.last().unwrap().bottom, 94000.);
    assert_eq!(
        feed.lines
            .partition_point(|line| line.bottom <= 94036. - 94.),
        1999
    );
}

#[test]
fn organizer_processes_browser_download_when_queue_is_unreadable() {
    let dir = oriel_core::test_root::TestDir::new("downloads", "unreadable-queue");
    let paths = AppPaths::from_local_app_data(dir.path());
    let root = folder(&paths).unwrap();
    let backup = dir.path().join("backup");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir(&backup).unwrap();
    std::fs::create_dir(paths.downloader_queue()).unwrap();
    let mut rules = Rules::default();
    rules
        .add(Rule::new("portal.test", vec![root.clone(), backup.clone()], true).unwrap())
        .unwrap();
    let config = Config { rules, days: 7 };
    let (tx, _rx) = mpsc::channel();
    let startup = Startup {
        root: folder,
        paths,
        tx,
    };
    let mut direct = direct::Worker::default();
    let mut storage_alert = false;
    let service = startup
        .start(&config, &mut direct, |notice| {
            storage_alert = matches!(notice, Notice::Attention(Alert::Storage));
        })
        .unwrap();
    assert!(storage_alert);

    // Windows file creation times can lag the precise clock used to reject pre-start downloads.
    let after_start = std::time::SystemTime::now();
    let probe_deadline = Instant::now() + Duration::from_secs(2);
    for attempt in 0.. {
        let path = dir.path().join(format!("clock-probe-{attempt}"));
        let probe = std::fs::File::create_new(path).unwrap();
        if probe.metadata().unwrap().created().unwrap() > after_start {
            break;
        }
        assert!(
            Instant::now() < probe_deadline,
            "file clock did not advance"
        );
        std::thread::sleep(Duration::from_millis(1));
    }

    let file = root.join("sample.bin");
    std::fs::write(&file, b"sample").unwrap();
    let mut stream = file.into_os_string();
    stream.push(":Zone.Identifier");
    std::fs::write(
        stream,
        ["[ZoneTransfer]\nZoneId=3\nHostUrl=https:", "//portal.test/"].concat(),
    )
    .unwrap();
    let copied = backup.join("sample.bin");
    let deadline = Instant::now() + Duration::from_secs(8);
    while !service.snapshot().0.iter().any(|task| task.finished) {
        assert!(
            Instant::now() < deadline,
            "browser download was not organized"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(std::fs::read(copied).unwrap(), b"sample");
    service.shutdown().unwrap();
}

#[test]
fn retry_acquires_released_journal_lock() {
    let dir = oriel_core::test_root::TestDir::new("downloads", "restart");
    let paths = AppPaths::from_local_app_data(dir.path());
    std::fs::create_dir_all(paths.data.join("Downloads")).unwrap();
    let (tx, rx) = mpsc::channel();
    let startup = Startup {
        root: folder,
        paths,
        tx,
    };
    let mut state = Session::default();
    let locked = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(startup.paths.data.join("download-tasks.lock"))
        .unwrap();
    state.start(&startup);
    assert!(state.retry.is_some() && state.service.is_none());
    drop(locked);
    state.retry.as_mut().unwrap().due = Instant::now();
    let request = state.next(&rx).unwrap();
    assert!(matches!(request, Request::Retry));
    state.dispatch(&startup, request);
    assert!(state.service.is_some() && state.retry.is_none());
}

#[test]
fn the_name_of_a_panel_button_waits_for_the_mouse_and_leaves_with_it() {
    super::super::startup::activation_test::with_hidden_app(|app| {
        app.with_pane(|pane, ctx| {
            let panel = &mut pane.w.ops.panel;
            panel.area = [0., 0., 800., 600.];
            let row = direct::Row::sample(1, oriel_downloader::Phase::Downloading);
            panel.transfers(Arc::new(vec![row]), true);
            let engine = oriel_render::TextEngine::new().unwrap();
            panel.prepare(&engine, language::strings()).unwrap();
            let button = panel.download_parts().iter().rfind(|part| part.is_icon());
            let [left, top, right, bottom] = button.unwrap().rect;

            let scale = ctx.g.dpi().max(96.) / 96.;
            let on_the_button = windows::Win32::Foundation::POINT {
                x: ((left + right) / 2. * scale) as i32,
                y: ((top + bottom) / 2. * scale) as i32,
            };
            pane.mouse_move(ctx, on_the_button);
            assert!(!pane.w.ops.panel.tip_is_due(), "the mouse has just arrived");
            pane.tooltip_tick(ctx);
            assert!(pane.w.ops.panel.tip_is_due());
            pane.mouse_move(ctx, on_the_button);
            assert!(pane.w.ops.panel.tip_is_due(), "the mouse has not left");

            pane.overlay_pointer_down(ctx, on_the_button);
            assert!(!pane.w.ops.panel.tip_is_due(), "the button is in use");

            pane.tooltip_tick(ctx);
            pane.mouse_leave(ctx);
            assert!(!pane.w.ops.panel.tip_is_due());
            assert_eq!(pane.w.ops.panel.hover, None);
        });
    });
}
