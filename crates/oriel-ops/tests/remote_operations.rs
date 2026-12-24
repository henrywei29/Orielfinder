//! Explicit loopback fixture only. All generated data belongs to the isolated temp directory.
use oriel_core::{
    connections::{ConnectionInfo, FtpsMode, Protocol},
    location::{LocationKind, VirtualLocation},
};
use oriel_fs::{
    remote::{Secret, Table, Timeouts},
    route::{Provider, Registry},
    CancellationToken, LoadOptions,
};
use oriel_ops::{
    executor::execute,
    jobs::*,
    manager::{Event, JobManager},
    planner::{plan, Answer, Resolution},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex, Once,
    },
    time::{Duration, Instant},
};

static LOCK: Mutex<()> = Mutex::new(());
struct Backend(Arc<Table>);
impl ShellOps for Backend {
    fn remote_connections(&self) -> Option<Arc<Table>> {
        Some(self.0.clone())
    }
    fn delete(
        &self,
        paths: &[PathBuf],
        _: bool,
        _: &mut dyn FnMut(oriel_ops::progress::Progress),
        _: &dyn Fn() -> bool,
    ) -> Vec<DeleteResult> {
        paths
            .iter()
            .map(|p| {
                assert!(VirtualLocation::from_path(p).is_none());
                let r = if p.is_dir() {
                    fs::remove_dir_all(p)
                } else {
                    fs::remove_file(p)
                };
                match r {
                    Ok(()) => DeleteResult::Deleted { bin_id: None },
                    Err(e) => DeleteResult::Failed {
                        code: 1,
                        message: e.to_string(),
                    },
                }
            })
            .collect()
    }
    fn restore(&self, _: &[Vec<u8>]) -> Vec<RestoreResult> {
        vec![]
    }
    fn create_shortcut(&self, _: &Path, _: &Path, _: &Path) -> Result<(), OpError> {
        unreachable!()
    }
    fn can_recycle(&self, _: &Path) -> bool {
        false
    }
}
struct Fixture {
    backend: Arc<Backend>,
    ftp: PathBuf,
    sftp: PathBuf,
    local: PathBuf,
}
impl Fixture {
    fn new() -> Option<Self> {
        Self::with_ftp("ftp")
    }
    fn with_ftp(ftp: &str) -> Option<Self> {
        let Some(path) = std::env::var_os("ORIEL_M85_SERVERS") else {
            static SKIP: Once = Once::new();
            SKIP.call_once(|| {
                println!("SKIP: local M8.5 test servers not running (set ORIEL_M85_SERVERS)")
            });
            return None;
        };
        assert!(VirtualLocation::from_path(Path::new(&path)).is_none());
        let bytes = Secret::from_bytes(fs::read(path).expect("server description readable"));
        let mut value: serde_json::Value =
            serde_json::from_slice(bytes.expose()).expect("valid server description");
        assert_eq!(value["host"].as_str(), Some("127.0.0.1"));
        let password = Secret::new(
            value["password"]
                .take()
                .as_str()
                .expect("test credential")
                .to_owned(),
        );
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = format!(
            "m86-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let local = std::env::temp_dir().join(&id);
        assert!(VirtualLocation::from_path(&local).is_none());
        fs::create_dir_all(local.parent().unwrap()).unwrap();
        fs::create_dir(&local).unwrap();
        let table = Arc::new(Table::with_data_dir(local.join("profile")));
        let mut prefixes = Vec::new();
        let (protocol, mode) = match ftp {
            "ftp" => (Protocol::Ftp, FtpsMode::Explicit),
            "ftps_explicit" => (Protocol::Ftps, FtpsMode::Explicit),
            "ftps_implicit" => (Protocol::Ftps, FtpsMode::Implicit),
            _ => unreachable!(),
        };
        for (name, protocol, ftps_mode) in [
            (ftp, protocol, mode),
            ("sftp", Protocol::Sftp, FtpsMode::Explicit),
        ] {
            let info = ConnectionInfo {
                host: "127.0.0.1".into(),
                username: value["user"].as_str().unwrap().into(),
                port: value["ports"][name].as_u64().unwrap() as u16,
                protocol,
                ftps_mode,
                ..Default::default()
            };
            let (tx, rx) = mpsc::channel();
            let conn = table
                .connect(
                    info,
                    password.duplicate(),
                    Secret::default(),
                    Timeouts::default(),
                    move |r| {
                        let _ = tx.send(r);
                    },
                    Arc::new(|_, _| {}),
                )
                .unwrap();
            let info = rx.recv_timeout(Duration::from_secs(25)).unwrap().unwrap();
            let prefix = info.prefix().unwrap();
            table.register(&prefix, conn);
            prefixes.push(prefix);
        }
        for kind in [LocationKind::Ftp, LocationKind::Ftps, LocationKind::Sftp] {
            Registry::shared().register(kind, table.clone());
        }
        let ftp = PathBuf::from(format!("{}/{id}-{ftp}", prefixes[0]));
        let sftp = PathBuf::from(format!("{}/{id}-sftp", prefixes[1]));
        let f = Self {
            backend: Arc::new(Backend(table)),
            ftp,
            sftp,
            local,
        };
        for root in [&f.ftp, &f.sftp] {
            f.ok(JobSpec::NewFolder {
                parent: oriel_ops::remote::parent(root).unwrap(),
                base_name: oriel_ops::remote::file_name(root),
            });
        }
        Some(f)
    }
    fn run(&self, spec: JobSpec, answers: &[Answer]) -> Outcome {
        let c = Control::default();
        let p = plan(spec, &Options::default(), self.backend.as_ref(), &c).unwrap();
        execute(
            p,
            answers,
            &Options::default(),
            &Texts::default(),
            self.backend.as_ref(),
            &c,
            &mut |_| {},
        )
    }
    fn ok(&self, spec: JobSpec) {
        let r = self.run(spec, &[]);
        assert!(r.success, "{:?}", r.errors);
        assert!(r.record.is_none());
        assert!(r.log.description.contains("cannot undo"));
    }
    fn child(&self, root: &Path, name: &str) -> PathBuf {
        oriel_ops::remote::child(root, name).unwrap()
    }
    fn exists(&self, path: &Path) -> bool {
        let l = VirtualLocation::from_path(path).unwrap();
        let mut session = self
            .backend
            .0
            .get(&l.identity())
            .unwrap()
            .transfer_session(&CancellationToken::default())
            .unwrap();
        session
            .stat(&l.remote_path().unwrap(), &CancellationToken::default())
            .unwrap()
            .is_some()
    }
    fn mkdir(&self, parent: &Path, name: &str) -> PathBuf {
        self.ok(JobSpec::NewFolder {
            parent: parent.into(),
            base_name: name.into(),
        });
        self.child(parent, name)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        for root in [&self.ftp, &self.sftp] {
            let _ = self.run(
                JobSpec::Delete {
                    paths: vec![root.clone()],
                    recycle: false,
                },
                &[],
            );
        }
        self.backend.0.shutdown();
        assert_eq!(self.local.parent(), Some(std::env::temp_dir().as_path()));
        assert!(self
            .local
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("m86-"));
        let _ = fs::remove_dir_all(&self.local);
    }
}
#[test]
fn trees_all_directions_moves_conflicts_and_mutations() {
    tree_case("ftp");
}
#[test]
fn ftps_explicit_trees_moves_conflicts_and_mutations() {
    tree_case("ftps_explicit");
}
#[test]
fn ftps_implicit_trees_moves_conflicts_and_mutations() {
    tree_case("ftps_implicit");
}
fn tree_case(protocol: &str) {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(f) = Fixture::with_ftp(protocol) else {
        return;
    };
    for remote in [&f.ftp, &f.sftp] {
        let local = f.local.join(if remote == &f.ftp { "ftp" } else { "sftp" });
        fs::create_dir(&local).unwrap();
        let tree = local.join("tree");
        fs::create_dir_all(tree.join("sub")).unwrap();
        fs::write(tree.join("a.txt"), b"hello world").unwrap();
        fs::write(tree.join("sub/b.txt"), b"bytes").unwrap();
        fs::write(tree.join("~$office.docx"), b"skip").unwrap();
        let spec = JobSpec::Copy {
            sources: vec![tree.clone()],
            dest: remote.clone(),
        };
        let p = plan(
            spec.clone(),
            &Options::default(),
            f.backend.as_ref(),
            &Control::default(),
        )
        .unwrap();
        assert_eq!(p.total_bytes, 16);
        assert_eq!(p.total_files, 2);
        f.ok(spec);
        let uploaded = f.child(remote, "tree");
        assert!(!f.exists(&f.child(&uploaded, "~$office.docx")));
        let down = local.join("down");
        fs::create_dir(&down).unwrap();
        f.ok(JobSpec::Copy {
            sources: vec![uploaded.clone()],
            dest: down.clone(),
        });
        assert_eq!(fs::read(down.join("tree/sub/b.txt")).unwrap(), b"bytes");
        let clone = f.mkdir(remote, "clone");
        f.ok(JobSpec::Copy {
            sources: vec![uploaded.clone()],
            dest: clone.clone(),
        });
        let moved = f.mkdir(remote, "moved");
        f.ok(JobSpec::Move {
            sources: vec![f.child(&clone, "tree")],
            dest: moved.clone(),
        });
        assert!(!f.exists(&f.child(&clone, "tree")));
        assert!(f.exists(&f.child(&moved, "tree")));
        let down_move = local.join("move-down");
        fs::create_dir(&down_move).unwrap();
        f.ok(JobSpec::Move {
            sources: vec![uploaded.clone()],
            dest: down_move.clone(),
        });
        assert!(!f.exists(&uploaded));
        let new = f.mkdir(remote, "collision");
        let collision = f.run(
            JobSpec::NewFolder {
                parent: remote.clone(),
                base_name: "collision".into(),
            },
            &[],
        );
        assert!(!collision.success);
        assert_eq!(collision.errors[0].kind, ErrorKind::Exists);
        f.ok(JobSpec::Rename {
            source: new.clone(),
            new_name: "renamed".into(),
        });
        assert!(!f.exists(&new));
        let rename_collision = f.run(
            JobSpec::Rename {
                source: f.child(remote, "renamed"),
                new_name: "moved".into(),
            },
            &[],
        );
        assert!(!rename_collision.success);
        fs::write(local.join("upload.txt"), b"upload move").unwrap();
        f.ok(JobSpec::Move {
            sources: vec![local.join("upload.txt")],
            dest: remote.clone(),
        });
        assert!(!local.join("upload.txt").exists());
        let spec = JobSpec::Copy {
            sources: vec![down.join("tree")],
            dest: moved.clone(),
        };
        let p = plan(
            spec.clone(),
            &Options::default(),
            f.backend.as_ref(),
            &Control::default(),
        )
        .unwrap();
        assert!(!p.conflicts.is_empty());
        let keep = f.run(
            spec,
            &[Answer {
                resolution: Resolution::KeepBoth,
                apply_to_rest: true,
            }],
        );
        assert!(keep.success, "{:?}", keep.errors);
        f.ok(JobSpec::Delete {
            paths: vec![moved],
            recycle: true,
        });
    }
    let src = f.child(&f.ftp, "upload.txt");
    let copy = f.mkdir(&f.sftp, "cross-copy");
    f.ok(JobSpec::Copy {
        sources: vec![src.clone()],
        dest: copy,
    });
    let dest = f.mkdir(&f.sftp, "cross");
    f.ok(JobSpec::Move {
        sources: vec![src.clone()],
        dest,
    });
    assert!(!f.exists(&src));
    let local_tree = f.local.join("ftp/tree");
    f.ok(JobSpec::Copy {
        sources: vec![local_tree],
        dest: f.ftp.clone(),
    });
    let remote_tree = f.child(&f.ftp, "tree");
    let copy = f.mkdir(&f.sftp, "cross-tree-copy");
    f.ok(JobSpec::Copy {
        sources: vec![remote_tree.clone()],
        dest: copy.clone(),
    });
    assert!(f.exists(&f.child(&f.child(&f.child(&copy, "tree"), "sub"), "b.txt")));
    let moved = f.mkdir(&f.sftp, "cross-tree-move");
    f.ok(JobSpec::Move {
        sources: vec![remote_tree.clone()],
        dest: moved.clone(),
    });
    assert!(!f.exists(&remote_tree));
    assert!(f.exists(&f.child(&f.child(&f.child(&moved, "tree"), "sub"), "b.txt")));
}
#[test]
fn cancel_mid_file_cleans_both_targets_and_browsing_stays_available() {
    cancel_case("ftp");
}
#[test]
fn ftps_explicit_cancel_cleans_both_targets_and_keeps_browsing_available() {
    cancel_case("ftps_explicit");
}
#[test]
fn ftps_implicit_cancel_cleans_both_targets_and_keeps_browsing_available() {
    cancel_case("ftps_implicit");
}
fn cancel_case(protocol: &str) {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(f) = Fixture::with_ftp(protocol) else {
        return;
    };
    for root in [&f.ftp, &f.sftp] {
        let source = f.local.join("payload.bin");
        fs::File::create(&source)
            .unwrap()
            .set_len(8 * 1024 * 1024)
            .unwrap();
        for download in [false, true] {
            if download {
                f.ok(JobSpec::Copy {
                    sources: vec![source.clone()],
                    dest: root.clone(),
                });
            }
            let dest = if download {
                f.local.join("download")
            } else {
                root.clone()
            };
            if download {
                fs::create_dir_all(&dest).unwrap();
            }
            let sources = vec![if download {
                f.child(root, "payload.bin")
            } else {
                source.clone()
            }];
            let c = Arc::new(Control::default());
            let spec = JobSpec::Copy {
                sources,
                dest: dest.clone(),
            };
            let p = plan(spec, &Options::default(), f.backend.as_ref(), &c).unwrap();
            let backend = f.backend.clone();
            let control = c.clone();
            let (tx, rx) = mpsc::channel();
            let (go, proceed) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                let mut first = true;
                let cancel = control.clone();
                execute(
                    p,
                    &[],
                    &Options::default(),
                    &Texts::default(),
                    backend.as_ref(),
                    &control,
                    &mut move |p| {
                        if first && p.processed_bytes > 0 {
                            first = false;
                            tx.send(()).unwrap();
                            proceed.recv_timeout(Duration::from_secs(5)).unwrap();
                            cancel.cancel();
                        }
                    },
                )
            });
            rx.recv_timeout(Duration::from_secs(10)).unwrap();
            let start = Instant::now();
            let loc = VirtualLocation::from_path(root).unwrap();
            let listing = Provider::list(
                f.backend.0.as_ref(),
                &loc,
                LoadOptions::default(),
                &CancellationToken::default(),
                1,
            )
            .unwrap();
            assert!(listing
                .unwrap()
                .entries
                .iter()
                .all(|e| !oriel_fs::remote::is_part(e.name())));
            let journal = f.local.join("profile/transfers-pending.json");
            let pending: serde_json::Value =
                serde_json::from_slice(&fs::read(&journal).unwrap()).unwrap();
            assert_eq!(pending.as_array().unwrap().len(), 1);
            if download {
                assert!(!dest.join("payload.bin").exists());
            } else {
                assert!(!f.exists(&f.child(&dest, "payload.bin")));
            }
            assert!(start.elapsed() < Duration::from_secs(1));
            go.send(()).unwrap();
            let r = worker.join().unwrap();
            assert!(r.cancelled);
            assert_eq!(fs::read(&journal).unwrap(), b"[]");
            assert!(r.record.is_none());
            if download {
                assert!(!dest.join("payload.bin").exists());
            } else {
                assert!(!f.exists(&f.child(root, "payload.bin")));
            }
        }
    }
}
#[test]
fn manager_always_shows_remote_panel_and_waits_for_conflict_answer() {
    conflict_case("ftp");
}
#[test]
fn ftps_explicit_manager_waits_for_conflict_answer() {
    conflict_case("ftps_explicit");
}
#[test]
fn ftps_implicit_manager_waits_for_conflict_answer() {
    conflict_case("ftps_implicit");
}
fn conflict_case(protocol: &str) {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(f) = Fixture::with_ftp(protocol) else {
        return;
    };
    let p = f.local.join("a.txt");
    fs::write(&p, b"small").unwrap();
    f.ok(JobSpec::Copy {
        sources: vec![p.clone()],
        dest: f.ftp.clone(),
    });
    let mut m = JobManager::new(f.backend.clone(), || {});
    let id = m
        .start(
            JobSpec::Copy {
                sources: vec![p],
                dest: f.ftp.clone(),
            },
            Options::default(),
            Texts::default(),
        )
        .unwrap();
    assert!(m.snapshots()[0].visible);
    let start = Instant::now();
    let mut saw_conflict = false;
    loop {
        for e in m.take_events() {
            match e {
                Event::Conflict { job, .. } => {
                    assert_eq!(job, id);
                    saw_conflict = true;
                    m.answer(
                        job,
                        Answer {
                            resolution: Resolution::Replace,
                            apply_to_rest: true,
                        },
                    );
                }
                Event::Finished { outcome, .. } => {
                    assert!(saw_conflict);
                    assert!(outcome.success, "{:?}", outcome.errors);
                    return;
                }
                Event::Failed { error, .. } => panic!("{error:?}"),
                _ => {}
            }
        }
        assert!(start.elapsed() < Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn same_connection_move_leaves_skipped_office_files_at_source() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(f) = Fixture::new() else {
        return;
    };
    let tree = f.local.join("office-tree");
    fs::create_dir(&tree).unwrap();
    fs::write(tree.join("ordinary.txt"), b"move this").unwrap();
    fs::write(tree.join("~$locked.docx"), b"leave this").unwrap();
    for root in [&f.ftp, &f.sftp] {
        let control = Control::default();
        let options = Options {
            skip_office_temporary: false,
            ..Options::default()
        };
        let spec = JobSpec::Copy {
            sources: vec![tree.clone()],
            dest: root.clone(),
        };
        let planned = plan(spec, &options, f.backend.as_ref(), &control).unwrap();
        let uploaded = execute(
            planned,
            &[],
            &options,
            &Texts::default(),
            f.backend.as_ref(),
            &control,
            &mut |_| {},
        );
        assert!(uploaded.success, "{:?}", uploaded.errors);
        let source = f.child(root, "office-tree");
        let destination = f.mkdir(root, "office-destination");
        f.ok(JobSpec::Move {
            sources: vec![source.clone()],
            dest: destination.clone(),
        });
        assert!(f.exists(&f.child(&source, "~$locked.docx")));
        assert!(!f.exists(&f.child(&source, "ordinary.txt")));
        let moved = f.child(&destination, "office-tree");
        assert!(f.exists(&f.child(&moved, "ordinary.txt")));
        assert!(!f.exists(&f.child(&moved, "~$locked.docx")));
    }
}

#[test]
fn targets_created_after_planning_require_a_new_conflict_decision() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(f) = Fixture::new() else {
        return;
    };
    let source = f.local.join("race-tree");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("a.txt"), b"do not merge silently").unwrap();
    for root in [&f.ftp, &f.sftp] {
        let control = Control::default();
        let planned = plan(
            JobSpec::Copy {
                sources: vec![source.clone()],
                dest: root.clone(),
            },
            &Options::default(),
            f.backend.as_ref(),
            &control,
        )
        .unwrap();
        assert!(planned.conflicts.is_empty());
        let appeared = f.mkdir(root, "race-tree");
        let result = execute(
            planned,
            &[],
            &Options::default(),
            &Texts::default(),
            f.backend.as_ref(),
            &control,
            &mut |_| {},
        );
        assert!(
            !result.success,
            "a new target was merged without confirmation"
        );
        assert!(!f.exists(&f.child(&appeared, "a.txt")));
    }
}

#[test]
fn server_case_aliases_are_conflicts_instead_of_silent_overwrites() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(f) = Fixture::new() else {
        return;
    };
    let source = f.local.join("UpperCase.txt");
    fs::write(&source, b"original").unwrap();
    let alternate = f.local.join("other");
    fs::create_dir(&alternate).unwrap();
    fs::write(alternate.join("uppercase.txt"), b"replacement").unwrap();
    for root in [&f.ftp, &f.sftp] {
        f.ok(JobSpec::Copy {
            sources: vec![source.clone()],
            dest: root.clone(),
        });
        // The supplied Windows fixtures resolve this casing to the same item.
        let spec = JobSpec::Copy {
            sources: vec![alternate.join("uppercase.txt")],
            dest: root.clone(),
        };
        let planned = plan(
            spec,
            &Options::default(),
            f.backend.as_ref(),
            &Control::default(),
        )
        .unwrap();
        assert_eq!(planned.conflicts.len(), 1, "existing case alias was missed");
    }
}
#[test]
#[ignore = "streams 1 GiB up and down over FTP and SFTP; run explicitly against ORIEL_M85_SERVERS"]
fn one_gib_streaming_peak_working_set() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(f) = Fixture::new() else { return };
    let source = f.local.join("one-gib.bin");
    fs::File::create(&source).unwrap().set_len(1 << 30).unwrap();
    for root in [&f.ftp, &f.sftp] {
        let start = Instant::now();
        f.ok(JobSpec::Copy {
            sources: vec![source.clone()],
            dest: root.clone(),
        });
        let up = start.elapsed();
        let down = f.local.join("gib-down");
        fs::create_dir_all(&down).unwrap();
        let start = Instant::now();
        f.ok(JobSpec::Copy {
            sources: vec![f.child(root, "one-gib.bin")],
            dest: down.clone(),
        });
        assert_eq!(
            fs::metadata(down.join("one-gib.bin")).unwrap().len(),
            1 << 30
        );
        use windows::Win32::System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::GetCurrentProcess,
        };
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        // SAFETY: the current-process pseudo-handle is borrowed; counters is a live writable buffer.
        unsafe {
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut counters,
                std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            )
            .unwrap();
        }
        println!("1GiB protocol={} upload_ms={} download_ms={} peak_working_set_bytes={} working_set_bytes={}",VirtualLocation::from_path(root).unwrap().uri_prefix().split(':').next().unwrap(),up.as_millis(),start.elapsed().as_millis(),counters.PeakWorkingSetSize,counters.WorkingSetSize);
        fs::remove_file(down.join("one-gib.bin")).unwrap();
        f.ok(JobSpec::Delete {
            paths: vec![f.child(root, "one-gib.bin")],
            recycle: false,
        });
    }
    fs::remove_file(source).unwrap();
}

// No external service is needed for the download transaction. Exercise the
// real FTP transport, including the final reply before local publication.
#[test]
fn loopback_download_publishes_only_complete_files() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root_guard = oriel_core::test_root::TestDir::new("tmp", "m86");
    let root = root_guard.path().to_owned();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let info = ConnectionInfo {
        host: "127.0.0.1".into(),
        protocol: Protocol::Ftp,
        port: listener.local_addr().unwrap().port(),
        ..Default::default()
    };
    let server = std::thread::spawn(move || {
        // One browser plus a metadata and a read connection per copy.
        let handlers: Vec<_> = (0..7)
            .map(|_| {
                let (mut socket, _) = listener.accept().unwrap();
                std::thread::spawn(move || -> std::io::Result<()> {
                    socket.set_read_timeout(Some(Duration::from_secs(10)))?;
                    socket.write_all(b"220 loopback\r\n")?;
                    let mut passive = None;
                    for line in BufReader::new(socket.try_clone()?).lines() {
                        let line = line?;
                        match line.split_whitespace().next().unwrap_or("") {
                            "USER" => socket.write_all(b"230 OK\r\n")?,
                            "NOOP" | "TYPE" => socket.write_all(b"200 OK\r\n")?,
                            "PASV" => {
                                let l = TcpListener::bind(("127.0.0.1", 0))?;
                                let port = l.local_addr()?.port();
                                write!(
                                    socket,
                                    "227 Passive (127,0,0,1,{},{})\r\n",
                                    port / 256,
                                    port % 256
                                )?;
                                passive = Some(l);
                            }
                            cmd @ ("LIST" | "RETR") => {
                                let (mut stream, _) = passive.take().unwrap().accept()?;
                                socket.write_all(b"150 Data\r\n")?;
                                if cmd == "LIST" {
                                    stream.write_all(
                                        b"-rw-r--r-- 1 ftp ftp 262144 Jan 02 2025 item.bin\r\n",
                                    )?;
                                } else {
                                    stream.write_all(&vec![42; 262144])?;
                                }
                                drop(stream);
                                socket.write_all(b"226 Done\r\n")?;
                            }
                            _ => socket.write_all(b"502 Unsupported\r\n")?,
                        }
                    }
                    Ok(())
                })
            })
            .collect();
        for h in handlers {
            let _ = h.join().unwrap();
        }
    });
    let table = Arc::new(Table::with_data_dir(root.clone()));
    let prefix = info.prefix().unwrap();
    let (tx, rx) = mpsc::channel();
    let conn = table
        .connect(
            info,
            Secret::default(),
            Secret::default(),
            Timeouts::default(),
            move |r| tx.send(r).unwrap(),
            Arc::new(|_, _| {}),
        )
        .unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    table.register(&prefix, conn);
    let backend = Backend(table);
    for mode in ["cancel", "raced", "complete"] {
        let dest = root.join(mode);
        fs::create_dir_all(&dest).unwrap();
        let target = dest.join("item.bin");
        let control = Control::default();
        let spec = JobSpec::Copy {
            sources: vec![format!("{prefix}/item.bin").into()],
            dest: dest.clone(),
        };
        let plan = plan(spec, &Options::default(), &backend, &control).unwrap();
        let journal = root.join("transfers-pending.json");
        let mut observed = false;
        let result = execute(
            plan,
            &[],
            &Options::default(),
            &Texts::default(),
            &backend,
            &control,
            &mut |p| {
                if !observed && p.processed_bytes > 0 {
                    observed = true;
                    assert!(!target.exists());
                    let rows: serde_json::Value =
                        serde_json::from_slice(&fs::read(&journal).unwrap()).unwrap();
                    assert!(Path::new(rows[0]["path"].as_str().unwrap()).exists());
                    match mode {
                        "cancel" => control.cancel(),
                        "raced" => fs::write(&target, b"existing").unwrap(),
                        _ => {}
                    }
                }
            },
        );
        assert!(observed);
        assert_eq!(result.success, mode == "complete", "{:?}", result.errors);
        assert_eq!(result.cancelled, mode == "cancel");
        assert_eq!(fs::read(&journal).unwrap(), b"[]");
        assert_eq!(
            fs::read_dir(&dest).unwrap().count(),
            usize::from(mode != "cancel")
        );
        match mode {
            "raced" => assert_eq!(fs::read(target).unwrap(), b"existing"),
            "complete" => assert_eq!(fs::read(target).unwrap(), vec![42; 262144]),
            _ => assert!(!target.exists()),
        }
    }
    backend.0.shutdown();
    server.join().unwrap();
}
