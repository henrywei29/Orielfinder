use super::*;

#[test]
fn git_display_cached_logs_follow_language_and_reject_bad_records() {
    static CACHE: LazyLock<Discovery> = LazyLock::new(Discovery::default);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let folder = root.join("src");
    let mut service = Service::new(Control::new(), |_| {});
    service.discovery = &CACHE;
    service.repos.put(
        key(&folder),
        Some(Repo {
            root: root.into(),
            git_dir: root.join(".git"),
            common_dir: root.join(".git"),
        }),
    );
    service.fake_git = Some(|args| {
        let has = |s: &str| args.iter().any(|arg| arg == s);
        if has("status") {
            return if has("-sb") { "## main\0" } else { "" };
        }
        if has("-1") {
            assert!(has("--format=%ct%x00%s%x00%an"));
            return if has("src/bad") {
                "bad\0hidden\0fixture\n"
            } else if has("src/incomplete") {
                "42\0hidden\n"
            } else {
                "4102444800\0a|b\0fixture|author\n"
            };
        }
        assert!(has("--format=%h|%ct|%s"));
        if has("--") {
            "abcdef1|4102444800|a|b\nabcdef2|bad|hidden\n|42|hidden\nmissing\n"
        } else {
            "abcdef3|4102444800|root\n"
        }
    });
    let bar = service.bar(&folder).unwrap().unwrap();
    assert_eq!(bar.folder_commits.len(), 1);
    assert_eq!(bar.flyout(Lang::En)[1], "abcdef1  just now\n  a|b");
    assert_eq!(bar.flyout(Lang::ZhHans)[2], "abcdef3  刚刚\n  root");
    let file = service.last_commit(&folder.join("ok")).unwrap().unwrap();
    assert_eq!(file.subject, "a|b");
    assert_eq!(file.author, "fixture|author");
    assert_eq!(file.text(Lang::En), "just now · a|b · fixture|author");
    assert_eq!(file.text(Lang::ZhHans), "刚刚 · a|b · fixture|author");
    assert!(service.last_commit(&folder.join("bad")).unwrap().is_none());
    assert!(service
        .last_commit(&folder.join("incomplete"))
        .unwrap()
        .is_none());
}

#[test]
fn git_display_time_boundaries_and_plurals() {
    let day = 86_400;
    let now = 1000 * day;
    for (age, expected) in [
        (0, "just now"),
        (59, "just now"),
        (60, "1 minute ago"),
        (120, "2 minutes ago"),
        (3599, "59 minutes ago"),
        (3600, "1 hour ago"),
        (7200, "2 hours ago"),
        (day - 1, "23 hours ago"),
        (day, "1 day ago"),
        (3 * day, "3 days ago"),
        (30 * day - 1, "29 days ago"),
        (30 * day, "1 month ago"),
        (60 * day, "2 months ago"),
        (365 * day - 1, "12 months ago"),
        (365 * day, "1 year ago"),
        (730 * day, "2 years ago"),
    ] {
        assert_eq!(relative_time(Lang::En, now - age, now), expected);
    }
    assert_eq!(relative_time(Lang::En, now + 1, now), "just now");
    assert_eq!(relative_time(Lang::ZhHans, 0, 3 * day), "3 天前");
    assert_eq!(relative_time(Lang::Pl, 0, 22 * 60), "22 minuty temu");
    assert_eq!(relative_time(Lang::Pl, 0, 12 * 60), "12 minut temu");
    for lang in Lang::ALL {
        for age in [0, 60, 3600, day, 30 * day, 365 * day] {
            for count in [1, 2, 5] {
                let text = relative_time(lang, 0, age * count);
                assert!(!text.is_empty() && !text.contains("{0}"));
                if lang != Lang::En {
                    assert_ne!(text, relative_time(Lang::En, 0, age * count));
                }
            }
        }
    }
}

#[test]
fn xy_table_including_conflict_and_worktree_precedence() {
    for (xy, expected) in [
        (b" M", State::Modified),
        (b"M ", State::Modified),
        (b"A ", State::Added),
        (b" D", State::Deleted),
        (b"D ", State::Deleted),
        (b"R ", State::Renamed),
        (b"RM", State::Modified),
        (b"AD", State::Deleted),
        (b"??", State::Untracked),
        (b"!!", State::Ignored),
        (b"UU", State::Conflicted),
        (b"AA", State::Conflicted),
        (b"DD", State::Conflicted),
        (b"AU", State::Conflicted),
        (b"UA", State::Conflicted),
        (b"  ", State::Clean),
        (b"C ", State::Clean),
    ] {
        assert_eq!(State::from_xy(*xy), expected, "{xy:?}");
    }
}

#[test]
fn porcelain_stream_crosses_every_chunk_boundary_and_skips_rename_copy_sources() {
    let bytes = "R  新目录/新 名.txt\0旧名.txt\0C  copy.txt\0source.txt\0UU conflict\0AA add-add\0DD del-del\0?? 未跟踪/\0 M nested/deep/file\0".as_bytes();
    for size in 1..bytes.len() {
        let mut parser = Parser::default();
        for chunk in bytes.chunks(size) {
            parser.push(chunk).unwrap();
        }
        let changes = parser.finish().unwrap();
        assert_eq!(changes.len(), 7);
        assert_eq!(changes[0].path, "新目录/新 名.txt");
        assert_eq!(changes[1].path, "copy.txt");
        assert_eq!(changes[5].path, "未跟踪/");
        assert!(changes
            .iter()
            .all(|c| c.path != "source.txt" && c.path != "旧名.txt"));
    }
    let mut p = Parser::default();
    p.push(b"R  dest\0").unwrap();
    assert!(
        p.finish().is_err(),
        "missing rename source is not a valid partial result"
    );
    let mut p = Parser::default();
    p.push(b" M incomplete").unwrap();
    assert!(p.finish().is_err());
}

#[test]
fn aggregation_is_component_bounded_case_insensitive_and_has_explicit_precedence() {
    let changes = vec![
        Change::new("dir/a", State::Untracked),
        Change::new("dir/b", State::Added),
        Change::new("dir/sub/c", State::Modified),
        Change::new("dir2/a", State::Conflicted),
        Change::new("loose/", State::Untracked),
    ];
    let snapshot = Status::new(PathBuf::from(r"D:\repo"), changes, true);
    assert!(snapshot.has_changes_under(Path::new(r"d:\REPO")));
    assert!(snapshot.has_changes_under(Path::new(r"D:\repo\DIR")));
    assert!(snapshot.has_changes_under(Path::new(r"D:\repo\dir\sub")));
    assert!(!snapshot.has_changes_under(Path::new(r"D:\repo\di")));
    assert!(!snapshot.has_changes_under(Path::new(r"D:\repo\dir\clean")));
    assert!(!snapshot.has_changes_under(Path::new(r"D:\repo2\dir")));
    assert_eq!(snapshot.state("DIR", true), State::Modified);
    assert_eq!(snapshot.state("dir/sub", true), State::Modified);
    assert_eq!(snapshot.state("dir2", true), State::Conflicted);
    assert_eq!(snapshot.state("loose", true), State::Untracked);
    assert_eq!(snapshot.state("di", true), State::Clean);
    let precedence = [
        State::Clean,
        State::Ignored,
        State::Untracked,
        State::Renamed,
        State::Deleted,
        State::Added,
        State::Modified,
        State::Conflicted,
    ];
    for (i, &a) in precedence.iter().enumerate() {
        for &b in &precedence[..=i] {
            assert_eq!(a.aggregate(b), a);
            assert_eq!(b.aggregate(a), a);
        }
    }
}

#[test]
fn width_thresholds_and_flyout_count_each_changed_path_once() {
    let status = Arc::new(Status::new(
        PathBuf::from(r"D:\repo"),
        (0..24)
            .map(|n| Change::new(&format!("sub/{n}"), State::Modified))
            .collect(),
        true,
    ));
    let bar = Bar {
        repo: status.repo.clone(),
        relative: "sub".into(),
        branch: "main".into(),
        status,
        commits: vec![],
        folder_commits: vec![],
        created: Instant::now(),
    };
    assert_eq!(bar.text(349., oriel_core::language::Lang::En), "main");
    assert_eq!(
        bar.text(350., oriel_core::language::Lang::En),
        "main · 24 changes"
    );
    assert_eq!(
        bar.text(499., oriel_core::language::Lang::En),
        "main · 24 changes"
    );
    assert_eq!(
        bar.text(500., oriel_core::language::Lang::En),
        "main · 24 modified"
    );
    assert!(bar
        .flyout(oriel_core::language::Lang::En)
        .last()
        .unwrap()
        .contains("4 more"));
    assert_eq!(bar.folder_counts().total(), 24);
}

#[test]
fn watcher_rules_ignore_git_read_noise_but_keep_index_head_refs_and_worktree_changes() {
    for path in [
        "a.txt",
        ".git/index",
        ".git/HEAD",
        ".git/refs/heads/main",
        ".git",
        ".git/config",
        ".git/packed-refs",
    ] {
        assert!(affects_status(Path::new(path)), "{path}");
    }
    for path in [
        ".git/index.lock",
        ".git/objects/ab/cd",
        ".git/logs/HEAD",
        ".git/COMMIT_EDITMSG",
        "nested/.git/objects/a",
    ] {
        assert!(!affects_status(Path::new(path)), "{path}");
    }
}

#[test]
fn lru_expiry_and_invalidation_remove_status_bar_commit_and_negative_repo_results() {
    let mut cache = Cache::new(2);
    let now = Instant::now();
    cache.put_at("one".into(), 1, now);
    cache.put_at("two".into(), 2, now);
    assert_eq!(cache.get_at("one", now), Some(1));
    cache.put_at("three".into(), 3, now);
    assert_eq!(cache.get_at("two", now), None);
    assert_eq!(cache.get_at("one", now + TTL), None);
    let mut service = Service::new(Control::new(), |_| {});
    service.repos.put("negative".into(), None);
    service.status.put(
        "repo".into(),
        Ok(Arc::new(Status::new("repo".into(), vec![], true))),
    );
    service.invalidate(&["repo/file".into()]);
    assert!(service.repos.items.is_empty());
    assert!(service.status.items.is_empty());
    assert!(service.bars.items.is_empty());
    assert!(service.commits.items.is_empty());
}

struct Fixture {
    root: PathBuf,
    exe: PathBuf,
}
impl Fixture {
    fn commit_file(&self, name: &str) {
        self.git(&["config", "user.name", "Oriel fixture"]).unwrap();
        self.git(&["config", "user.email", "fixture@invalid.local"])
            .unwrap();
        std::fs::write(self.root.join(name), "base\n").unwrap();
        self.git(&["add", "--", name]).unwrap();
        self.git(&[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "fixture base",
        ])
        .unwrap();
    }
    fn new() -> Option<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let base = std::env::var_os("ORIEL_GIT_TEST_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = base.join(format!(
            "oriel-m89-git-{}-{nonce}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let worktree = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        assert!(
            !key(&root).starts_with(&key(worktree)),
            "fixture must be outside the worktree"
        );
        if let Err(e) = std::fs::create_dir_all(&base).and_then(|_| std::fs::create_dir(&root)) {
            eprintln!("SKIP Git fixture: cannot create isolated root: {e}");
            return None;
        }
        let fixture = Self {
            root,
            exe: PathBuf::from(r"C:\Program Files\Git\cmd\git.exe"),
        };
        if let Err(e) = fixture.git(&["init", "-q"]) {
            eprintln!("SKIP Git fixture: git init unavailable in sandbox: {e}");
            return None;
        }
        Some(fixture)
    }
    fn git(&self, args: &[&str]) -> io::Result<String> {
        let mut command: Vec<std::ffi::OsString> = vec![
            "--no-optional-locks".into(),
            "-C".into(),
            self.root.as_os_str().into(),
        ];
        command.extend(args.iter().map(Into::into));
        process::run(
            &self.exe,
            &command,
            &Control::new(),
            Duration::from_secs(8),
            &|_| {},
            |_| Ok(()),
        )
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        // Only the uniquely named directory created by this fixture is removed.
        assert!(self
            .root
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("oriel-m89-git-"));
        if let Err(e) = std::fs::remove_dir_all(&self.root) {
            eprintln!("Git fixture cleanup {}: {e}", self.root.display());
        }
    }
}

#[test]
fn first_status_precedes_the_optional_version_probe() {
    static CACHE: LazyLock<Discovery> = LazyLock::new(Discovery::default);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut service = Service::new(Control::new(), |_| {});
    service.discovery = &CACHE;
    service.repos.put(
        key(root),
        Some(Repo {
            root: root.into(),
            git_dir: root.join(".git"),
            common_dir: root.join(".git"),
        }),
    );
    service.fake_git = Some(|args| {
        assert!(
            args.iter().any(|arg| arg == "status"),
            "unexpected {args:?}"
        );
        "?? new.txt\0"
    });
    let status = service.status(root).unwrap().expect("fixture repo");
    assert_eq!(status.state("new.txt", false), State::Untracked);
    assert!(service.version.is_none());

    // Advanced settings still requests the version, cached across workers.
    service.fake_git = Some(|args| {
        assert_eq!(args, ["--version"]);
        "git version 2.40.0\n"
    });
    assert!(service.discover().unwrap());
    assert_eq!(service.version.as_deref(), Some("git version 2.40.0"));
    let mut settings = Service::new(Control::new(), |_| {});
    settings.discovery = &CACHE;
    settings.fake_git = Some(|_| panic!("version should be cached"));
    assert!(settings.discover().unwrap());
    assert_eq!(settings.version, service.version);
}

#[test]
fn real_repo_service_status_cache_invalidation_worktree_detection_and_large_index_guard() {
    let Some(f) = Fixture::new() else {
        return;
    };
    f.git(&["config", "user.name", "Oriel fixture"]).unwrap();
    f.git(&["config", "user.email", "fixture@invalid.local"])
        .unwrap();
    std::fs::create_dir(f.root.join("sub")).unwrap();
    for name in [
        "modified.txt",
        "deleted.txt",
        "rename.txt",
        "sub/tracked.txt",
        "sub/a[1].txt",
    ] {
        std::fs::write(f.root.join(name), "original\n").unwrap();
    }
    f.git(&["add", "--", "."]).unwrap();
    f.git(&["-c", "commit.gpgsign=false", "commit", "-qm", "fixture"])
        .unwrap();
    std::fs::write(f.root.join("modified.txt"), "changed\n").unwrap();
    std::fs::remove_file(f.root.join("deleted.txt")).unwrap();
    f.git(&["mv", "--", "rename.txt", "renamed.txt"]).unwrap();
    std::fs::write(f.root.join("added.txt"), "added").unwrap();
    f.git(&["add", "--", "added.txt"]).unwrap();
    std::fs::create_dir(f.root.join("未跟踪")).unwrap();
    std::fs::write(f.root.join("未跟踪/中文.txt"), "untracked").unwrap();
    f.git(&["config", "color.status", "always"]).unwrap();
    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed = events.clone();
    let mut service = Service::new(Control::new(), move |e| observed.lock().unwrap().push(e));
    service
        .watch_folders(std::slice::from_ref(&f.root))
        .unwrap();
    let status = service.status(&f.root).unwrap().expect("fixture repo");
    assert_eq!(status.state("modified.txt", false), State::Modified);
    assert_eq!(status.state("added.txt", false), State::Added);
    assert_eq!(status.state("deleted.txt", false), State::Deleted);
    assert_eq!(status.state("renamed.txt", false), State::Renamed);
    assert_eq!(status.state("未跟踪", true), State::Untracked);
    assert!(Arc::ptr_eq(
        &status,
        &service.status(&f.root).unwrap().unwrap()
    ));
    let bar = service.bar(&f.root.join("sub")).unwrap().unwrap();
    assert_eq!(bar.commits.len(), 1);
    assert_eq!(bar.folder_commits.len(), 1);
    assert_eq!(
        service
            .last_commit(&f.root.join("sub/tracked.txt"))
            .unwrap()
            .unwrap()
            .subject,
        "fixture"
    );
    assert!(bar.commits[0].when.parse::<u64>().is_ok());
    assert_eq!(bar.folder_commits[0].when, bar.commits[0].when);
    let file = service
        .last_commit(&f.root.join("sub/tracked.txt"))
        .unwrap()
        .unwrap();
    assert_eq!(file.when, bar.commits[0].when);
    assert_eq!(
        service
            .last_commit(&f.root.join("sub/a[1].txt"))
            .unwrap()
            .unwrap()
            .subject,
        "fixture"
    );
    assert_eq!(
        events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, Event::Discovery { .. }))
            .count(),
        1
    );
    // A read-only status must not itself generate a relevant watcher event.
    std::thread::sleep(Duration::from_millis(380));
    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .all(|e| !matches!(e, Event::Invalidated { .. })),
        "status re-triggered its own watcher"
    );
    std::fs::write(f.root.join("sub/tracked.txt"), "changed after cache").unwrap();
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(2)
        && events
            .lock()
            .unwrap()
            .iter()
            .all(|e| !matches!(e, Event::Invalidated { .. }))
    {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, Event::Invalidated { .. })),
        "subtree file write invalidates status"
    );
    service.invalidate(&[f.root.join("sub")]);
    let refreshed = service.status(&f.root).unwrap().unwrap();
    assert_eq!(refreshed.state("sub", true), State::Modified);
    assert!(!Arc::ptr_eq(&status, &refreshed));
    service.watch_folders(&[]).unwrap();
    assert!(
        service.watchers.is_empty(),
        "leaving visible repos retires their watchers"
    );
    service
        .watch_folders(std::slice::from_ref(&f.root))
        .unwrap();
    assert_eq!(service.watchers.len(), 1);
    assert!(
        !Arc::ptr_eq(&refreshed, &service.status(&f.root).unwrap().unwrap()),
        "re-entry invalidates snapshots collected while unwatched"
    );
    let linked = f.root.join("linked");
    std::fs::create_dir(&linked).unwrap();
    std::fs::write(linked.join(".git"), "gitdir: ../.git\n").unwrap();
    assert_eq!(service.repo(&linked).unwrap().unwrap().root, linked);
    service.invalidate(std::slice::from_ref(&f.root));
    // Fake a large index only in this disposable fixture; the service must skip
    // badge commands before Git could reject the intentionally invalid index.
    std::fs::File::create(f.root.join(".git/index"))
        .unwrap()
        .set_len(INDEX_LIMIT + 1)
        .unwrap();
    let guarded = service.status(&f.root).unwrap().unwrap();
    assert!(!guarded.badges);
    assert!(guarded.changes.is_empty());
}

#[test]
fn real_repo_detection_stops_after_fifteen_levels_and_skips_virtual_locations() {
    let Some(f) = Fixture::new() else {
        return;
    };
    let mut path = f.root.clone();
    let mut service = Service::new(Control::new(), |_| {});
    let bar = service.bar(&f.root).unwrap().unwrap();
    assert!(!bar.branch.contains("No commits"));
    assert!(bar.commits.is_empty());
    for n in 1..=15 {
        path.push(format!("d{n}"));
        std::fs::create_dir(&path).unwrap();
        let repo = service.repo(&path).unwrap();
        assert_eq!(repo.is_some(), n < 15, "depth {n}");
    }
    for p in [
        r"\\server\share",
        r"\\wsl.localhost\test",
        "archive://D:/a.zip!/",
        "ftp://host/path",
        "Home",
        "relative",
    ] {
        assert!(service.repo(Path::new(p)).unwrap().is_none());
    }
}

#[test]
fn real_git_timeout_and_shutdown_kill_without_joining() {
    let Some(f) = Fixture::new() else {
        return;
    };
    let events = std::sync::Mutex::new(Vec::new());
    // stdin remains open and empty in the runner. This real read-only Git command
    // waits indefinitely without a helper executable, shell, sleep or test hook.
    let args: Vec<_> = ["hash-object", "--stdin"].map(Into::into).into();
    let result = process::run(
        &f.exe,
        &args,
        &Control::new(),
        Duration::from_millis(80),
        &|e| events.lock().unwrap().push(e),
        |_| Ok(()),
    );
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert!(events.lock().unwrap().iter().any(|e| matches!(
        e,
        Event::Killed {
            reason: "timeout",
            ..
        }
    )));
    let control = Control::new();
    let stopping = control.clone();
    let exe = f.exe.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let result = process::run(
            &exe,
            &args,
            &stopping,
            Duration::from_secs(8),
            &move |e| {
                if matches!(e, Event::Spawned { .. } | Event::Killed { .. }) {
                    let _ = tx.send(e);
                }
            },
            |_| Ok(()),
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
    });
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(3)).unwrap(),
        Event::Spawned { .. }
    ));
    let started = Instant::now();
    control.stop();
    let signal = started.elapsed();
    assert!(signal < Duration::from_millis(20));
    let event = rx.recv_timeout(Duration::from_millis(500)).unwrap();
    assert!(matches!(
        event,
        Event::Killed {
            reason: "shutdown",
            ..
        }
    ));
    worker.join().unwrap(); // Test harness only; product shutdown never joins.
    eprintln!(
        "Git shutdown signal {:?}; shutdown kill observed in {:?}",
        signal,
        started.elapsed()
    );
}

#[test]
fn porcelain_larger_than_legacy_128k_is_complete_and_malformed_input_is_rejected() {
    let mut parser = Parser::default();
    for n in 0..20_000 {
        parser
            .push(format!(" M directory/file-{n:06}.txt\0").as_bytes())
            .unwrap();
    }
    let changes = parser.finish().unwrap();
    assert_eq!(changes.len(), 20_000);
    assert_eq!(changes.last().unwrap().path, "directory/file-019999.txt");
    let mut parser = Parser::default();
    assert!(parser.push(&vec![b'x'; RECORD_LIMIT + 1]).is_err());
    let mut parser = Parser::default();
    assert!(parser.push(b" M \xff\0").is_err());
    let mut parser = Parser::default();
    assert!(parser.push(b"broken\0").is_err());
}

#[test]
fn job_crash_probe() {
    let Some(marker) = std::env::var_os("ORIEL_M89_CRASH_MARKER") else {
        return;
    };
    let args: Vec<_> = ["hash-object", "--stdin"].map(Into::into).into();
    let _ = process::run(
        Path::new(r"C:\Program Files\Git\cmd\git.exe"),
        &args,
        &Control::new(),
        Duration::from_secs(8),
        &move |event| {
            if let Event::Spawned { pid } = event {
                std::fs::write(&marker, pid.to_string()).unwrap();
                // Deliberately skips all Rust destructors and Control::stop. Only
                // the OS closing the process-wide Job can terminate the Git child.
                std::process::exit(0);
            }
        },
        |_| Ok(()),
    );
    panic!("probe did not reach process creation");
}

#[test]
fn real_git_job_kills_child_when_parent_exits_without_cleanup() {
    use std::{os::windows::process::CommandExt, process::Command};
    use windows::Win32::{
        Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0},
        System::Threading::{
            OpenProcess, WaitForSingleObject, CREATE_NO_WINDOW, PROCESS_SYNCHRONIZE,
        },
    };
    let Some(f) = Fixture::new() else {
        return;
    };
    let marker = f.root.join("job-child-pid.txt");
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "git::tests::job_crash_probe", "--nocapture"])
        .env("ORIEL_M89_CRASH_MARKER", &marker)
        .creation_flags(CREATE_NO_WINDOW.0)
        .status()
        .unwrap();
    assert!(status.success());
    let pid = std::fs::read_to_string(marker)
        .unwrap()
        .parse::<u32>()
        .unwrap();
    let started = Instant::now();
    // SAFETY: SYNCHRONIZE only, for the PID our private child wrote. A retained
    // handle is used for the wait; no process is terminated by this test parent.
    match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
        Ok(handle) => {
            // SAFETY: live synchronization handle, bounded test-only wait.
            let result = unsafe { WaitForSingleObject(handle, 1000) };
            // SAFETY: the test uniquely owns this returned process handle.
            let _ = unsafe { CloseHandle(handle) };
            assert_eq!(
                result, WAIT_OBJECT_0,
                "Git outlived its parent despite kill-on-close Job"
            );
        }
        Err(e) => assert_eq!(
            e.code(),
            ERROR_INVALID_PARAMETER.to_hresult(),
            "could not observe fixture Git process"
        ),
    }
    eprintln!(
        "Git job backstop: child dead after parent exit; observation {:?}",
        started.elapsed()
    );
}

#[test]
fn r2_broken_marker_above_fixture_bounds_miller_queries_and_does_not_watch_parent_logs() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let Some(f) = Fixture::new() else {
        return;
    };
    // Both source and destination belong to this uniquely created fixture.
    // Turn its root into the desktop's empty-marker/non-repo shape.
    let marker = f.root.join(".git");
    let saved = f.root.join("saved-git");
    assert!(marker.starts_with(&f.root) && saved.starts_with(&f.root));
    std::fs::rename(&marker, saved).unwrap();
    std::fs::create_dir(marker).unwrap();
    let parent = f.root.join("m8-git");
    let repo = parent.join("fixture");
    std::fs::create_dir(&parent).unwrap();
    f.git(&["init", "-q", repo.to_str().unwrap()]).unwrap();
    std::fs::write(repo.join("changed.txt"), "untracked").unwrap();
    let spawns = Arc::new(AtomicUsize::new(0));
    let observed = spawns.clone();
    let invalidated = Arc::new(AtomicBool::new(false));
    let changes = invalidated.clone();
    let mut service = Service::new(Control::new(), move |e| match e {
        Event::Spawned { .. } => {
            observed.fetch_add(1, Ordering::Relaxed);
        }
        Event::Invalidated { .. } => {
            changes.store(true, Ordering::Release);
        }
        _ => {}
    });
    let folders = vec![f.root.clone(), parent.clone(), repo.clone()];
    service.watch_folders(&folders).unwrap();
    for n in 0..15 {
        for folder in &folders {
            let _ = service.status(folder);
        }
        let _ = service.bar(&repo);
        // Perf/diagnostic output is outside the valid repo. Watching the broken
        // ancestor incorrectly turns each of these writes into another cycle.
        std::fs::write(f.root.join("app-events.log"), n.to_string()).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        if invalidated.swap(false, Ordering::AcqRel) {
            service.invalidate(&[]);
            service.watch_folders(&folders).unwrap();
        }
    }
    let count = spawns.load(Ordering::Relaxed);
    eprintln!("R2 Miller fixture: {count} Git spawns across 15 cycles / >=3 seconds");
    assert!(
        count <= 3,
        "broken ancestor caused {count} Git spawns instead of cached discovery/status/bar"
    );
    assert!(service.repo(&f.root).unwrap().is_none());
    assert!(service.repo(&parent).unwrap().is_none());
    let status = service.status(&repo).unwrap().unwrap();
    assert_eq!(status.repo, repo);
    assert_eq!(status.state("changed.txt", false), State::Untracked);
    assert!(service.bar(&repo).unwrap().is_some());
    assert_eq!(service.watchers.len(), 1);
}

#[test]
fn r2_invalid_git_directory_keeps_walking_to_valid_parent() {
    let Some(f) = Fixture::new() else {
        return;
    };
    let child = f.root.join("nested");
    std::fs::create_dir(&child).unwrap();
    std::fs::create_dir(child.join(".git")).unwrap();
    let mut service = Service::new(Control::new(), |_| {});
    assert_eq!(service.repo(&child).unwrap().unwrap().root, f.root);
    std::fs::write(child.join(".git/HEAD"), "not a valid HEAD\n").unwrap();
    std::fs::create_dir(child.join(".git/objects")).unwrap();
    std::fs::create_dir(child.join(".git/refs")).unwrap();
    service.invalidate(std::slice::from_ref(&child));
    assert_eq!(service.repo(&child).unwrap().unwrap().root, f.root);
}

#[test]
fn r2_real_linked_worktree_accepts_forward_absolute_and_relative_gitdir_and_common_paths() {
    let Some(f) = Fixture::new() else {
        return;
    };
    f.commit_file("tracked.txt");
    let linked = f.root.join("linked");
    f.git(&[
        "worktree",
        "add",
        "--detach",
        linked.to_str().unwrap(),
        "HEAD",
    ])
    .unwrap();
    let marker = linked.join(".git");
    let original = std::fs::read_to_string(&marker).unwrap();
    assert!(original.starts_with("gitdir: "));
    let forward = original.replace('\\', "/");
    std::fs::write(&marker, &forward).unwrap();
    std::fs::write(linked.join("tracked.txt"), "modified in linked worktree\n").unwrap();
    let mut service = Service::new(Control::new(), |_| {});
    let status = service
        .status(&linked)
        .unwrap()
        .expect("linked worktree with absolute forward-slash gitdir");
    assert_eq!(status.repo, linked);
    assert_eq!(status.state("tracked.txt", false), State::Modified);
    assert!(service.bar(&linked).unwrap().is_some());
    let git_dir = service.repo(&linked).unwrap().unwrap().git_dir;
    let common = git_dir.join("commondir");
    let original_common = std::fs::read_to_string(&common).unwrap();
    std::fs::write(
        &common,
        format!(
            "{}\n",
            f.root.join(".git").to_string_lossy().replace('\\', "/")
        ),
    )
    .unwrap();
    service.invalidate(std::slice::from_ref(&linked));
    assert!(service.bar(&linked).unwrap().is_some());
    std::fs::write(&common, original_common).unwrap();
    std::fs::write(&marker, "gitdir: ../.git/worktrees/linked\n").unwrap();
    service.invalidate(std::slice::from_ref(&linked));
    assert_eq!(
        service
            .status(&linked)
            .unwrap()
            .unwrap()
            .state("tracked.txt", false),
        State::Modified
    );
    service
        .watch_folders(std::slice::from_ref(&linked))
        .unwrap();
    assert!(
        service.watchers.len() >= 2,
        "linked and common metadata are watched"
    );
    std::fs::write(&marker, "this is not a gitdir pointer\n").unwrap();
    service.invalidate(std::slice::from_ref(&linked));
    assert_ne!(service.repo(&linked).unwrap().map(|r| r.root), Some(linked));
}

#[test]
fn r2_status_bar_and_commit_failures_are_cooled_down_expire_and_invalidate() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let Some(f) = Fixture::new() else {
        return;
    };
    f.commit_file("tracked.txt");
    let file = f.root.join("tracked.txt");
    let config = f.root.join(".git/config");
    let valid = std::fs::read_to_string(&config).unwrap();
    let spawns = Arc::new(AtomicUsize::new(0));
    let observed = spawns.clone();
    let mut service = Service::new(Control::new(), move |e| {
        if matches!(e, Event::Spawned { .. }) {
            observed.fetch_add(1, Ordering::Relaxed);
        }
    });
    assert!(service.status(&f.root).unwrap().is_some());
    std::fs::write(&config, "[broken config\n").unwrap();
    let before = spawns.load(Ordering::Relaxed);
    for _ in 0..8 {
        assert!(service.bar(&f.root).is_err());
        assert!(service.last_commit(&file).is_err());
    }
    assert_eq!(
        spawns.load(Ordering::Relaxed) - before,
        2,
        "failed bar/log commands must be cached for 30 seconds"
    );
    for (_, time, _) in &mut service.bars.items {
        *time = Instant::now() - TTL;
    }
    for (_, time, _) in &mut service.commits.items {
        *time = Instant::now() - TTL;
    }
    assert!(service.bar(&f.root).is_err());
    assert!(service.last_commit(&file).is_err());
    assert_eq!(
        spawns.load(Ordering::Relaxed) - before,
        4,
        "expired failures permit exactly one retry each"
    );
    std::fs::write(&config, &valid).unwrap();
    service.invalidate(std::slice::from_ref(&f.root));
    assert!(service.bar(&f.root).unwrap().is_some());
    assert!(service.last_commit(&file).unwrap().is_some());
    std::fs::write(&config, "[broken again\n").unwrap();
    service.invalidate(std::slice::from_ref(&f.root));
    let before = spawns.load(Ordering::Relaxed);
    for _ in 0..8 {
        assert!(service.status(&f.root).is_err());
        assert!(service.bar(&f.root).is_err());
        assert!(service.last_commit(&file).is_err());
    }
    assert_eq!(
        spawns.load(Ordering::Relaxed) - before,
        2,
        "status failure and file-log failure are both bounded"
    );
    std::fs::write(&config, valid).unwrap();
    service.invalidate(std::slice::from_ref(&f.root));
    assert!(service.status(&f.root).unwrap().is_some());
}

#[test]
fn r2_flyout_labels_repo_and_nested_folder_by_name() {
    let status = Arc::new(Status::new(r"D:\parent\fixture".into(), vec![], true));
    let mut bar = Bar {
        repo: status.repo.clone(),
        relative: String::new(),
        branch: "main".into(),
        status,
        commits: vec![],
        folder_commits: vec![],
        created: Instant::now(),
    };
    assert!(bar.flyout(oriel_core::language::Lang::En)[0].starts_with("fixture: "));
    bar.relative = "src/nested".into();
    assert!(bar.flyout(oriel_core::language::Lang::En)[0].starts_with("nested: "));
}
