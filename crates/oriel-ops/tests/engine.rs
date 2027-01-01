use oriel_ops::{
    executor::execute,
    jobs::*,
    planner::{plan, Answer, Resolution},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc, Mutex},
};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let parent = std::env::var_os("ORIEL_TEST_TMP")
            .map(PathBuf::from)
            .inspect(|p| {
                assert!(
                    oriel_core::test_root::is_run_path(p),
                    "ORIEL_TEST_TMP must stay under oriel-tests/runs"
                )
            })
            .unwrap_or_else(|| oriel_core::test_root::runs("m4-tests"));
        Self(oriel_core::test_root::create(&parent, "engine"))
    }
    fn file(&self, n: &str, b: &[u8]) -> PathBuf {
        let p = self.0.join(n);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, b).unwrap();
        p
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[derive(Default)]
struct Fake {
    root: PathBuf,
    stored: Mutex<Vec<(Vec<u8>, PathBuf, PathBuf)>>,
    batches: Mutex<Vec<Vec<PathBuf>>>,
    guarded: std::sync::atomic::AtomicBool,
    deny: std::sync::atomic::AtomicBool,
}
impl Fake {
    fn new(t: &Temp) -> Self {
        let root = t.0.join("fake-bin");
        fs::create_dir(&root).unwrap();
        Self {
            root,
            stored: Mutex::new(vec![]),
            batches: Mutex::new(vec![]),
            guarded: Default::default(),
            deny: std::sync::atomic::AtomicBool::new(true),
        }
    }
}
impl ShellOps for Fake {
    fn recycle_only(
        &self,
        paths: &[PathBuf],
        progress: &mut dyn FnMut(oriel_ops::progress::Progress),
        cancel: &dyn Fn() -> bool,
    ) -> Vec<DeleteResult> {
        self.guarded.store(true, Ordering::Relaxed);
        paths
            .iter()
            .map(|p| {
                if p.ends_with("no-bin") {
                    DeleteResult::NotRecyclable
                } else {
                    self.delete(std::slice::from_ref(p), true, progress, cancel)
                        .remove(0)
                }
            })
            .collect()
    }
    fn can_recycle(&self, _: &Path) -> bool {
        true
    }
    fn delete(
        &self,
        paths: &[PathBuf],
        recycle: bool,
        _: &mut dyn FnMut(oriel_ops::progress::Progress),
        cancel: &dyn Fn() -> bool,
    ) -> Vec<DeleteResult> {
        self.batches.lock().unwrap().push(paths.to_vec());
        paths
            .iter()
            .map(|p| {
                if cancel() {
                    return DeleteResult::Failed {
                        code: 1235,
                        message: "cancelled".into(),
                    };
                }
                if !p.exists() {
                    return DeleteResult::Missing;
                }
                if self.deny.load(Ordering::Relaxed)
                    && p.file_name().unwrap().to_string_lossy().starts_with("fail")
                {
                    return DeleteResult::Failed {
                        code: 5,
                        message: "denied".into(),
                    };
                }
                let mut s = self.stored.lock().unwrap();
                let id = (s.len() as u64).to_le_bytes().to_vec();
                let dst = self.root.join(s.len().to_string());
                fs::rename(p, &dst).unwrap();
                s.push((id.clone(), p.clone(), dst));
                DeleteResult::Deleted {
                    bin_id: recycle.then_some(id),
                }
            })
            .collect()
    }
    fn restore(&self, ids: &[Vec<u8>]) -> Vec<RestoreResult> {
        let s = self.stored.lock().unwrap();
        ids.iter()
            .map(|id| {
                let (_, p, bin) = s.iter().find(|(i, _, _)| i == id).unwrap();
                RestoreResult {
                    id: id.clone(),
                    result: if p.exists() {
                        Err(OpError::new(183, p, "taken"))
                    } else {
                        fs::rename(bin, p).unwrap();
                        Ok(p.clone())
                    },
                }
            })
            .collect()
    }
    fn create_shortcut(&self, target: &Path, lnk: &Path, _: &Path) -> Result<(), OpError> {
        fs::write(lnk, target.to_string_lossy().as_bytes())
            .map_err(|e| OpError::new(1, lnk, e.to_string()))
    }
}
fn run(spec: JobSpec, options: &Options, shell: &Fake, answers: &[Answer]) -> Outcome {
    let c = Control::default();
    let p = plan(spec, options, shell, &c).unwrap();
    execute(
        p,
        answers,
        options,
        &Texts::default(),
        shell,
        &c,
        &mut |_| {},
    )
}
#[path = "archive/otterzip.rs"]
mod otterzip;
#[path = "copy/verify.rs"]
mod verify;
fn archive_temp() -> Temp {
    let p = oriel_core::test_root::create(&oriel_core::test_root::runs("m84-job"), "archive");
    Temp(p.canonicalize().unwrap())
}

#[test]
fn archive_tree_mixed_locked_collision_log_and_selective_undo() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = archive_temp();
    let fake = Fake::new(&t);
    let tree = t.0.join("My.Project");
    let empty = tree.join("中文/empty");
    fs::create_dir_all(&empty).unwrap();
    t.file("My.Project/中文/한글.txt", b"hello");
    let locked = t.file("locked", &[42]);
    let _lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&locked)
        .unwrap();
    let extra = t.file("a.tar.gz", b"other");
    fs::create_dir(t.0.join("My.Project.zip")).unwrap();
    let go = |s| run(s, &Options::default(), &fake, &[]);
    let out = go(JobSpec::Compress {
        sources: vec![tree.clone(), extra.clone(), locked],
    });
    assert!(out.success, "{:?}", out.errors);
    assert_eq!(out.errors.len(), 1);
    assert!(out.error_summary.unwrap().contains("locked"));
    assert!(out.log.description.contains("My.Project (1).zip"));
    let zip = t.0.join("My.Project (1).zip");
    assert!(zip.is_file());
    let base = t.0.join("My.Project (1)");
    fs::write(&base, b"collision").unwrap();
    let ex = go(JobSpec::Extract {
        source: zip.clone(),
        parent: None,
        code_page: 0,
    });
    assert!(ex.success, "{:?}", ex.errors);
    let dest = t.0.join("My.Project (1) (1)");
    assert!(dest.join("My.Project/中文/empty").is_dir());
    assert_eq!(
        fs::read(dest.join("My.Project/中文/한글.txt")).unwrap(),
        b"hello"
    );
    assert_eq!(fs::read(dest.join("a.tar.gz")).unwrap(), b"other");
    fs::write(dest.join("My.Project/user-data"), b"leave").unwrap();
    let undo = go(JobSpec::Undo(Box::new(ex.record.unwrap())));
    assert!(undo.errors.is_empty(), "{:?}", undo.errors);
    assert!(dest.join("My.Project/user-data").exists());
    assert!(!dest.join("a.tar.gz").exists());
    assert!(!dest.join("My.Project/中文").exists());
    fs::write(&zip, b"modified").unwrap();
    assert!(!go(JobSpec::Undo(Box::new(out.record.unwrap())))
        .errors
        .is_empty());
    assert_eq!(fs::read(&zip).unwrap(), b"modified");
    let single = go(JobSpec::Compress {
        sources: vec![extra],
    });
    assert!(t.0.join("a.tar.zip").is_file());
    assert!(go(JobSpec::Undo(Box::new(single.record.unwrap()))).success);
    assert!(!t.0.join("a.tar.zip").exists());
}

#[test]
fn archive_crc_isolation_unsafe_names_summary_and_total_failure() {
    let t = archive_temp();
    let fake = Fake::new(&t);
    for healthy in [true, false] {
        let name = if healthy { "mixed" } else { "failed" };
        let path = t.0.join(format!("{name}.ZiP"));
        let mut writer = oriel_archive::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for entry in [
            "nested/good",
            "../outside",
            "ads:bad",
            "/absolute",
            "/",
            "badcrc",
        ] {
            if !healthy && entry == "nested/good" {
                continue;
            }
            writer
                .file(entry, (33, 0), &mut &b"bytes"[..], |_| Ok(()))
                .unwrap();
        }
        let mut bytes = writer.finish().unwrap().into_inner();
        let central = bytes.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
        bytes[central + 16] ^= 1;
        fs::write(&path, bytes).unwrap();
        let out = run(
            JobSpec::Extract {
                source: path,
                parent: None,
                code_page: 949,
            },
            &Options::default(),
            &fake,
            &[],
        );
        assert_eq!(out.success, healthy, "{:?}", out.errors);
        assert_eq!(out.errors.len(), 5);
        assert!(out.error_summary.unwrap().contains("... (+2)"));
        let dest = t.0.join(name);
        assert!(!t.0.join("outside").exists());
        assert!(!dest.join("badcrc").exists());
        if healthy {
            assert_eq!(fs::read(dest.join("nested/good")).unwrap(), b"bytes")
        } else {
            assert!(!dest.exists())
        }
    }
}
#[test]
fn archive_job_decodes_legacy_names_per_entry_and_rejects_truncation() {
    let temp = archive_temp();
    let shell = Fake::new(&temp);
    let zip = temp.0.join("names.ZIP");
    let mut writer = oriel_archive::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for name in ["xx.txt", "¡.txt"] {
        writer
            .file(name, (33, 0), &mut name.as_bytes(), |_| Ok(()))
            .unwrap();
    }
    let mut data = writer.finish().unwrap().into_inner();
    let central = data.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    // Identical UTF-8-valid bytes. Only the first member uses the caller's code page.
    for (flags, name) in [(6, 30), (central + 8, central + 46)] {
        data[flags..flags + 2].copy_from_slice(&0u16.to_le_bytes());
        data[name..name + 2].copy_from_slice(&[0xc2, 0xa1]);
    }
    fs::write(&zip, &data).unwrap();
    for (page, expected) in [(949, "징.txt"), (936, "隆.txt"), (1252, "Â¡.txt")] {
        let parent = temp.0.join(page.to_string());
        fs::create_dir(&parent).unwrap();
        let ex = JobSpec::Extract {
            source: zip.clone(),
            parent: Some(parent.clone()),
            code_page: page,
        };
        let out = run(ex, &Default::default(), &shell, &[]);
        assert!(out.success && out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!(
            fs::read(parent.join("names").join(expected)).unwrap(),
            b"xx.txt"
        );
        assert_eq!(
            fs::read(parent.join("names/¡.txt")).unwrap(),
            "¡.txt".as_bytes()
        );
    }
    data.pop();
    fs::write(&zip, data).unwrap();
    let out = run(
        JobSpec::Extract {
            source: zip,
            parent: None,
            code_page: 0,
        },
        &Default::default(),
        &shell,
        &[],
    );
    assert!(!out.success);
    assert!(!temp.0.join("names").exists());
}
#[test]
fn archive_cancel_during_stream_removes_partial_outputs() {
    let t = archive_temp();
    let fake = Fake::new(&t);
    let source = t.file("large.bin", &vec![7; 4 << 20]);
    let spec = JobSpec::Compress {
        sources: vec![source],
    };
    let cancel = |s: JobSpec| {
        let ctl = Control::default();
        let plan = plan(s, &Options::default(), &fake, &ctl).unwrap();
        execute(
            plan,
            &[],
            &Options::default(),
            &Texts::default(),
            &fake,
            &ctl,
            &mut |p| {
                if p.processed_bytes > 0 {
                    ctl.cancel()
                }
            },
        )
    };
    assert!(spec.pausable());
    let out = cancel(spec.clone());
    assert!(out.cancelled);
    let zip = t.0.join("large.zip");
    assert!(!zip.exists());
    assert!(run(spec, &Options::default(), &fake, &[]).success);
    let extract = JobSpec::Extract {
        source: zip,
        parent: None,
        code_page: 0,
    };
    assert!(extract.pausable());
    assert!(cancel(extract).cancelled);
    assert!(!t.0.join("large").exists());
    let native = JobSpec::Extract {
        source: t.0.join("x.7z"),
        parent: None,
        code_page: 0,
    };
    assert!(!native.pausable());
}

#[test]
fn archive_pause_resume_and_cancel_at_stream_checkpoint() {
    use std::{sync::mpsc, time::Duration};
    let t = archive_temp();
    let shell = Fake::new(&t);
    let source = t.file("paused.bin", &vec![7; 4 << 20]);
    let zip = t.0.join("paused.zip");
    for extract in [false, true] {
        let spec = if extract {
            JobSpec::Extract {
                source: zip.clone(),
                parent: None,
                code_page: 0,
            }
        } else {
            JobSpec::Compress {
                sources: vec![source.clone()],
            }
        };
        let control = Control::default();
        let p = plan(spec, &Options::default(), &shell, &control).unwrap();
        std::thread::scope(|s| {
            let (paused, ack) = mpsc::channel();
            let (done, result) = mpsc::channel();
            let ctl = &control;
            let shell = &shell;
            s.spawn(move || {
                let mut first = true;
                let out = execute(
                    p,
                    &[],
                    &Options::default(),
                    &Texts::default(),
                    shell,
                    ctl,
                    &mut |progress| {
                        if first && progress.processed_bytes != 0 {
                            first = false;
                            ctl.pause();
                            paused.send(()).unwrap();
                        }
                    },
                );
                done.send(out).unwrap();
            });
            ack.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(result.recv_timeout(Duration::from_millis(35)).is_err());
            if extract {
                control.cancel()
            } else {
                control.resume()
            }
            let out = result.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(out.cancelled, extract);
            if !extract {
                assert!(out.success)
            }
        });
    }
    assert!(zip.exists());
    assert!(!t.0.join("paused").exists());
}
fn all(r: Resolution) -> [Answer; 1] {
    [Answer {
        resolution: r,
        apply_to_rest: true,
    }]
}

#[test]
fn nested_merge_totals_and_batched_replace_undo() {
    let t = Temp::new();
    let src = t.file("src/tree/a", b"new");
    t.file("src/tree/n/b", b"second");
    t.file("dst/tree/a", b"old");
    t.file("dst/tree/n/b", b"older");
    t.file("dst/tree/untouched", b"keep");
    let f = Fake::new(&t);
    let o = Options::default();
    let spec = JobSpec::Copy {
        sources: vec![src.parent().unwrap().into()],
        dest: t.0.join("dst"),
    };
    let p = plan(spec.clone(), &o, &f, &Control::default()).unwrap();
    assert_eq!(p.total_bytes, 9);
    assert_eq!(p.total_files, 2);
    assert_eq!(p.conflicts.len(), 4);
    let out = run(spec, &o, &f, &all(Resolution::Replace));
    assert!(out.success, "{:?}", out.errors);
    assert_eq!(fs::read(t.0.join("dst/tree/a")).unwrap(), b"new");
    assert_eq!(f.batches.lock().unwrap().len(), 1);
    assert_eq!(f.batches.lock().unwrap()[0].len(), 2);
    assert!(!f.guarded.load(Ordering::Relaxed));
    let undo = run(JobSpec::Undo(Box::new(out.record.unwrap())), &o, &f, &[]);
    assert!(undo.success, "{:?}", undo.errors);
    assert_eq!(fs::read(t.0.join("dst/tree/a")).unwrap(), b"old");
    assert_eq!(fs::read(t.0.join("dst/tree/untouched")).unwrap(), b"keep");
}

#[test]
fn self_descendant_same_folder_and_type_mismatch() {
    let t = Temp::new();
    let source = t.file("src/tree/a", b"x");
    let folder = source.parent().unwrap().to_owned();
    let f = Fake::new(&t);
    let o = Options::default();
    for dest in [&folder, &folder.join("child")] {
        fs::create_dir_all(dest).unwrap();
        assert!(plan(
            JobSpec::Copy {
                sources: vec![folder.clone()],
                dest: dest.clone()
            },
            &o,
            &f,
            &Control::default()
        )
        .is_err());
    }
    let p = plan(
        JobSpec::Move {
            sources: vec![source.clone()],
            dest: folder.clone(),
        },
        &o,
        &f,
        &Control::default(),
    )
    .unwrap();
    assert!(p.items.is_empty());
    let p = plan(
        JobSpec::Copy {
            sources: vec![source.clone()],
            dest: folder,
        },
        &o,
        &f,
        &Control::default(),
    )
    .unwrap();
    assert!(p.conflicts.is_empty());
    assert!(p.items[0].target.ends_with("a (1)"));
    fs::create_dir_all(t.0.join("dst/a")).unwrap();
    let p = plan(
        JobSpec::Copy {
            sources: vec![source],
            dest: t.0.join("dst"),
        },
        &o,
        &f,
        &Control::default(),
    )
    .unwrap();
    assert!(!p.conflicts[0].can_merge);
}

#[test]
fn each_resolution_and_cancel_before_writes() {
    for r in [Resolution::KeepBoth, Resolution::Skip, Resolution::Replace] {
        let t = Temp::new();
        let src = t.file("s/a", b"new");
        t.file("d/a", b"old");
        let f = Fake::new(&t);
        let o = Options::default();
        let spec = JobSpec::Copy {
            sources: vec![src],
            dest: t.0.join("d"),
        };
        let p = plan(spec.clone(), &o, &f, &Control::default()).unwrap();
        let c = Control::default();
        c.cancel();
        let out = execute(p, &all(r), &o, &Texts::default(), &f, &c, &mut |_| {});
        assert!(out.cancelled);
        assert_eq!(fs::read(t.0.join("d/a")).unwrap(), b"old");
        let out = run(spec, &o, &f, &all(r));
        assert!(out.errors.is_empty());
        assert_eq!(
            fs::read(t.0.join("d/a")).unwrap(),
            if r == Resolution::Replace {
                b"new"
            } else {
                b"old"
            }
        );
        if r == Resolution::KeepBoth {
            assert_eq!(fs::read(t.0.join("d/a (1)")).unwrap(), b"new");
        }
    }
}

#[test]
fn copy_move_forced_cross_volume_and_undo() {
    for moving in [false, true] {
        for cross in [false, true] {
            let t = Temp::new();
            let source = t.file("s/tree/a", b"hello");
            fs::create_dir(t.0.join("d")).unwrap();
            let f = Fake::new(&t);
            let o = Options {
                force_cross_volume: cross,
                ..Default::default()
            };
            let sources = vec![source.parent().unwrap().into()];
            let dest = t.0.join("d");
            let out = run(
                if moving {
                    JobSpec::Move { sources, dest }
                } else {
                    JobSpec::Copy { sources, dest }
                },
                &o,
                &f,
                &[],
            );
            assert!(out.success, "{:?}", out.errors);
            assert_eq!(source.exists(), !moving);
            assert!(!f.guarded.load(Ordering::Relaxed));
            assert_eq!(fs::read(t.0.join("d/tree/a")).unwrap(), b"hello");
            let undo = run(JobSpec::Undo(Box::new(out.record.unwrap())), &o, &f, &[]);
            assert!(undo.success, "{:?}", undo.errors);
            assert_eq!(fs::read(&source).unwrap(), b"hello");
            assert!(!t.0.join("d/tree").exists());
        }
    }
}

#[test]
fn imp007_rejected_delete_keeps_file_and_only_records_actual_changes() {
    let t = Temp::new();
    let keep = t.file("no-bin", b"stay");
    let fake = Fake::new(&t);
    let delete = |paths, recycle| {
        run(
            JobSpec::Delete { paths, recycle },
            &Options::default(),
            &fake,
            &[],
        )
    };
    let out = delete(vec![keep.clone()], true);
    assert_eq!(out.errors.len(), 1);
    assert_eq!(out.errors[0].code, NOT_RECYCLABLE);
    assert_eq!(out.errors[0].path, keep);
    assert!(out.error_summary.is_none() && out.record.is_none() && out.affected_paths.is_empty());
    assert_eq!(fs::read(&keep).unwrap(), b"stay");

    let ok = t.file("ok", b"undo");
    let fail = t.file("fail", b"fail");
    let mixed = delete(vec![keep.clone(), ok.clone(), fail], true);
    assert_eq!(mixed.affected_paths, std::slice::from_ref(&ok));
    let summary = mixed.error_summary.unwrap();
    assert!(
        summary.contains("denied") && !summary.contains("no-bin"),
        "{summary}"
    );
    let record = mixed.record.unwrap();
    assert_eq!(record.spec.sources(), std::slice::from_ref(&ok));
    assert!(matches!(record.changes.as_slice(), [Change::Recycled { path, .. }] if path == &ok));
    let undo = run(
        JobSpec::Undo(Box::new(record)),
        &Options::default(),
        &fake,
        &[],
    );
    assert!(undo.success && ok.exists() && keep.exists());
    fake.guarded.store(false, Ordering::Relaxed);
    assert!(delete(vec![keep.clone()], false).success);
    assert!(!keep.exists() && !fake.guarded.load(Ordering::Relaxed));
}

#[test]
fn delete_partial_summary_ids_and_exact_restore() {
    let t = Temp::new();
    let mut paths = vec![t.file("ok", b"ok")];
    for n in 0..5 {
        paths.push(t.file(&format!("fail{n}"), b"fail"));
    }
    paths.push(t.0.join("missing"));
    let f = Fake::new(&t);
    let out = run(
        JobSpec::Delete {
            paths,
            recycle: true,
        },
        &Options::default(),
        &f,
        &[],
    );
    assert!(out.success);
    assert_eq!(out.errors.len(), 6);
    assert!(out.error_summary.as_ref().unwrap().ends_with("... (+3)"));
    let undo = run(
        JobSpec::Undo(Box::new(out.record.unwrap())),
        &Options::default(),
        &f,
        &[],
    );
    assert!(undo.success);
    assert_eq!(fs::read(t.0.join("ok")).unwrap(), b"ok");
}

#[test]
fn new_duplicate_shortcut_redo_modified_and_nonempty_undo() {
    let t = Temp::new();
    let target = t.file("a.txt", b"original");
    let f = Fake::new(&t);
    let o = Options::default();
    for spec in [
        JobSpec::NewFolder {
            parent: t.0.clone(),
            base_name: "New".into(),
        },
        JobSpec::NewFile {
            parent: t.0.clone(),
            template: NewFileTemplate::Data(vec![1, 2]),
            display_name: "Data".into(),
            ext: ".bin".into(),
        },
        JobSpec::Duplicate {
            paths: vec![target.clone()],
            suffix: " - Copy".into(),
        },
        JobSpec::Shortcut {
            targets: vec![target],
            dest: t.0.clone(),
            suffix: " - Link".into(),
        },
    ] {
        let out = run(spec, &o, &f, &[]);
        assert!(out.success, "{:?}", out.errors);
        let record = out.record.unwrap();
        let undo = run(JobSpec::Undo(Box::new(record.clone())), &o, &f, &[]);
        assert!(undo.success, "{:?}", undo.errors);
        let redo = run(JobSpec::Redo(Box::new(record)), &o, &f, &[]);
        assert!(redo.success, "{:?}", redo.errors);
        let path = redo.affected_paths[0].clone();
        if path.is_dir() {
            fs::write(path.join("child"), b"x").unwrap()
        } else {
            fs::write(&path, b"modified").unwrap()
        }
        let undo = run(JobSpec::Undo(Box::new(redo.record.unwrap())), &o, &f, &[]);
        assert!(!undo.errors.is_empty());
        assert!(path.exists());
    }
}

#[test]
fn cross_volume_failure_removes_partial_and_keeps_source() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = Temp::new();
    let source = t.file("s/tree/z", b"locked");
    t.file("s/tree/a", b"copied first");
    fs::create_dir(t.0.join("d")).unwrap();
    let _held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&source)
        .unwrap();
    let f = Fake::new(&t);
    let out = run(
        JobSpec::Move {
            sources: vec![source.parent().unwrap().into()],
            dest: t.0.join("d"),
        },
        &Options {
            force_cross_volume: true,
            ..Default::default()
        },
        &f,
        &[],
    );
    assert!(!out.success);
    assert!(source.exists());
    assert!(!t.0.join("d/tree").exists());
}

/// Cancelling a paused copy never leaves a target behind, wherever the worker is
/// blocked (between items or inside the `CopyFileExW` callback). The in-callback
/// cleanup itself is covered deterministically by `native::tests`; reacting to
/// the throttled progress closure here would race the copy (it often finishes
/// within one 100 ms throttle window).
#[test]
fn cancel_while_paused_leaves_no_target_and_keeps_source() {
    let t = Temp::new();
    let source = t.file("s/big", &vec![1; 8 * 1024 * 1024]);
    fs::create_dir(t.0.join("d")).unwrap();
    let f = Arc::new(Fake::new(&t));
    let o = Options::default();
    let c = Arc::new(Control::default());
    let p = plan(
        JobSpec::Copy {
            sources: vec![source.clone()],
            dest: t.0.join("d"),
        },
        &o,
        &*f,
        &c,
    )
    .unwrap();
    c.pause();
    let worker = {
        let (c, f) = (c.clone(), f.clone());
        std::thread::spawn(move || execute(p, &[], &o, &Texts::default(), &*f, &c, &mut |_| {}))
    };
    c.cancel();
    let out = worker.join().unwrap();
    assert!(out.cancelled);
    assert!(source.exists());
    assert!(!t.0.join("d/big").exists());
}

#[test]
fn moving_merge_undo_preserves_preexisting_children() {
    for cross in [false, true] {
        let t = Temp::new();
        let source = t.file("src/tree/n/new", b"new");
        t.file("dst/tree/n/old", b"old");
        let f = Fake::new(&t);
        let o = Options {
            force_cross_volume: cross,
            ..Default::default()
        };
        let spec = JobSpec::Move {
            sources: vec![source.parent().unwrap().parent().unwrap().into()],
            dest: t.0.join("dst"),
        };
        let out = run(spec, &o, &f, &all(Resolution::Replace));
        assert!(out.success, "{:?}", out.errors);
        let undo = run(JobSpec::Undo(Box::new(out.record.unwrap())), &o, &f, &[]);
        assert!(undo.success, "{:?}", undo.errors);
        assert_eq!(fs::read(&source).unwrap(), b"new");
        assert_eq!(fs::read(t.0.join("dst/tree/n/old")).unwrap(), b"old");
        assert!(!t.0.join("src/tree/n/old").exists());
    }
}

#[test]
fn skipped_empty_directory_is_never_removed_by_move() {
    for cross in [false, true] {
        let t = Temp::new();
        fs::create_dir_all(t.0.join("src/tree/empty")).unwrap();
        fs::create_dir_all(t.0.join("dst/tree/empty")).unwrap();
        let f = Fake::new(&t);
        let o = Options {
            force_cross_volume: cross,
            ..Default::default()
        };
        let out = run(
            JobSpec::Move {
                sources: vec![t.0.join("src/tree")],
                dest: t.0.join("dst"),
            },
            &o,
            &f,
            &[
                Answer {
                    resolution: Resolution::Replace,
                    apply_to_rest: false,
                },
                Answer {
                    resolution: Resolution::Skip,
                    apply_to_rest: false,
                },
            ],
        );
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert!(t.0.join("src/tree/empty").is_dir());
    }
}

#[test]
fn duplicate_and_shortcut_in_source_parent_keep_their_suffix() {
    let t = Temp::new();
    let source = t.file("a.txt", b"original");
    let f = Fake::new(&t);
    let o = Options::default();
    let out = run(
        JobSpec::Duplicate {
            paths: vec![source.clone()],
            suffix: " - Copy".into(),
        },
        &o,
        &f,
        &[],
    );
    assert!(out.success);
    assert!(t.0.join("a - Copy.txt").is_file());
    let out = run(
        JobSpec::Shortcut {
            targets: vec![source],
            dest: t.0.clone(),
            suffix: " - Link".into(),
        },
        &o,
        &f,
        &[],
    );
    assert!(out.success);
    assert!(t.0.join("a - Link.lnk").is_file());
}

#[test]
fn undo_keep_both_move_checks_exact_original_name() {
    let t = Temp::new();
    let source = t.file("s/a.txt", b"original");
    t.file("s/a (1).txt", b"unrelated");
    t.file("d/a.txt", b"old");
    let f = Fake::new(&t);
    let o = Options::default();
    let out = run(
        JobSpec::Move {
            sources: vec![source.clone()],
            dest: t.0.join("d"),
        },
        &o,
        &f,
        &all(Resolution::KeepBoth),
    );
    assert!(out.success);
    let undo = run(JobSpec::Undo(Box::new(out.record.unwrap())), &o, &f, &[]);
    assert!(undo.success, "{:?}", undo.errors);
    assert_eq!(fs::read(source).unwrap(), b"original");
    assert_eq!(fs::read(t.0.join("s/a (1).txt")).unwrap(), b"unrelated");
}

#[test]
fn partial_undo_returns_only_remaining_changes_and_retry_finishes() {
    let t = Temp::new();
    let f = Fake::new(&t);
    let o = Options::default();
    let mut changes = vec![];
    for display in ["ok", "fail"] {
        let out = run(
            JobSpec::NewFile {
                parent: t.0.clone(),
                template: NewFileTemplate::Empty,
                display_name: display.into(),
                ext: ".txt".into(),
            },
            &o,
            &f,
            &[],
        );
        changes.extend(out.record.unwrap().changes);
    }
    let record = Record {
        spec: Box::new(JobSpec::Copy {
            sources: vec![],
            dest: t.0.clone(),
        }),
        changes,
        answers: vec![],
    };
    let out = run(JobSpec::Undo(Box::new(record)), &o, &f, &[]);
    assert_eq!(out.errors.len(), 1);
    let remaining = out.undo_remaining.unwrap();
    assert_eq!(remaining.changes.len(), 1);
    assert!(!t.0.join("ok.txt").exists());
    f.deny.store(false, Ordering::Relaxed);
    let out = run(JobSpec::Undo(Box::new(remaining)), &o, &f, &[]);
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert!(out.undo_remaining.is_none());
    assert!(!t.0.join("fail.txt").exists());
}

#[test]
fn copy_preserves_mtime_attributes_and_handles_long_paths() {
    use std::{
        os::windows::{ffi::OsStrExt, fs::MetadataExt},
        time::{Duration, SystemTime},
    };
    use windows::{
        core::PCWSTR,
        Win32::Storage::FileSystem::{
            SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
            FILE_ATTRIBUTE_READONLY,
        },
    };
    let t = Temp::new();
    let mut parent = t.0.join("source");
    for _ in 0..6 {
        parent.push("long-component-012345678901234567890123456789");
    }
    fs::create_dir_all(&parent).unwrap();
    let source = parent.join("a.txt");
    fs::write(&source, b"timestamp").unwrap();
    let file = fs::OpenOptions::new().write(true).open(&source).unwrap();
    file.set_times(
        fs::FileTimes::new()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
    )
    .unwrap();
    drop(file);
    let wide = |p: &Path| {
        std::path::absolute(p)
            .unwrap()
            .as_os_str()
            .encode_wide()
            .collect::<Vec<_>>()
    };
    let mut src = vec![92, 92, 63, 92];
    src.extend(wide(&source));
    src.push(0);
    // SAFETY: only this test's own file under its fresh D-drive root, live terminated buffer.
    unsafe {
        SetFileAttributesW(
            PCWSTR(src.as_ptr()),
            FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_READONLY,
        )
    }
    .unwrap();
    let dest = t.0.join("dest");
    fs::create_dir(&dest).unwrap();
    let f = Fake::new(&t);
    let out = run(
        JobSpec::Copy {
            sources: vec![source.clone()],
            dest: dest.clone(),
        },
        &Options::default(),
        &f,
        &[],
    );
    assert!(out.success, "{:?}", out.errors);
    let target = dest.join("a.txt");
    let a = fs::metadata(&source).unwrap();
    let b = fs::metadata(&target).unwrap();
    assert_eq!(a.modified().unwrap(), b.modified().unwrap());
    assert_eq!(a.file_attributes() & 3, b.file_attributes() & 3);
    assert_eq!(b.file_attributes() & 3, 3);
    let mut dst = wide(&target);
    dst.push(0);
    // SAFETY: remove readonly only from this test's two files so Temp can clean up.
    unsafe {
        SetFileAttributesW(PCWSTR(src.as_ptr()), FILE_ATTRIBUTE_NORMAL).unwrap();
        SetFileAttributesW(PCWSTR(dst.as_ptr()), FILE_ATTRIBUTE_NORMAL).unwrap();
    }
}

#[test]
fn office_temporary_skip_is_copy_only_and_top_level_still_copies() {
    let t = Temp::new();
    t.file("s/tree/~$skip", b"office");
    t.file("s/tree/normal", b"normal");
    fs::create_dir(t.0.join("d")).unwrap();
    let f = Fake::new(&t);
    let o = Options::default();
    let p = plan(
        JobSpec::Copy {
            sources: vec![t.0.join("s/tree")],
            dest: t.0.join("d"),
        },
        &o,
        &f,
        &Control::default(),
    )
    .unwrap();
    assert_eq!(p.total_files, 1);
    let p = plan(
        JobSpec::Move {
            sources: vec![t.0.join("s/tree")],
            dest: t.0.join("d"),
        },
        &o,
        &f,
        &Control::default(),
    )
    .unwrap();
    assert_eq!(p.total_files, 2);
    let p = plan(
        JobSpec::Copy {
            sources: vec![t.0.join("s/tree/~$skip")],
            dest: t.0.join("d"),
        },
        &o,
        &f,
        &Control::default(),
    )
    .unwrap();
    assert_eq!(p.total_files, 1);
}

#[test]
fn rename_uses_common_undo_redo_and_legacy_log_type() {
    let t = Temp::new();
    let source = t.file("old", b"original");
    let f = Fake::new(&t);
    let o = Options::default();
    let out = run(
        JobSpec::Rename {
            source: source.clone(),
            new_name: "new".into(),
        },
        &o,
        &f,
        &[],
    );
    assert!(out.success);
    assert_eq!(out.log.operation, "Rename");
    assert_eq!(out.log.item_count, 1);
    let record = out.record.unwrap();
    let undo = run(JobSpec::Undo(Box::new(record.clone())), &o, &f, &[]);
    assert!(undo.errors.is_empty());
    assert!(source.exists());
    let redo = run(JobSpec::Redo(Box::new(record)), &o, &f, &[]);
    assert!(redo.success);
    assert_eq!(redo.log.operation, "Redo");
    assert_eq!(fs::read(t.0.join("new")).unwrap(), b"original");
}

#[test]
fn manager_waits_for_answers_and_cancel_unblocks_a_paused_job() {
    use oriel_ops::manager::{Event, JobManager, Status};
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };
    let t = Temp::new();
    let source = t.file("s/a", b"source");
    t.file("d/a", b"old");
    let shell = Arc::new(Fake::new(&t));
    let (tx, rx) = mpsc::channel();
    let mut manager = JobManager::new(shell, move || {
        let _ = tx.send(());
    });
    let id = manager
        .start(
            JobSpec::Copy {
                sources: vec![source],
                dest: t.0.join("d"),
            },
            Options::default(),
            Texts::default(),
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if manager
            .take_events()
            .iter()
            .any(|e| matches!(e,Event::Conflict{job,number:1,total:1,..} if *job==id))
        {
            break;
        }
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
    }
    manager.pause(id);
    assert_eq!(manager.snapshots()[0].status, Status::Paused);
    assert!(manager.answer(id, all(Resolution::KeepBoth)[0]));
    manager.cancel(id);
    loop {
        if manager
            .take_events()
            .iter()
            .any(|e| matches!(e,Event::Finished{job,outcome} if *job==id&&outcome.cancelled))
        {
            break;
        }
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
    }
    assert_eq!(fs::read(t.0.join("d/a")).unwrap(), b"old");
    assert!(!t.0.join("d/a (1)").exists());
    assert!(manager.shutdown(Duration::from_millis(50)));
}

#[test]
fn nested_conflicts_are_asked_only_while_their_parent_merges() {
    let t = Temp::new();
    t.file("s/tree/a", b"new a");
    t.file("s/tree/b", b"new b");
    t.file("d/tree/a", b"old a");
    t.file("d/tree/b", b"old b");
    let f = Fake::new(&t);
    let o = Options::default();
    let p = plan(
        JobSpec::Copy {
            sources: vec![t.0.join("s/tree")],
            dest: t.0.join("d"),
        },
        &o,
        &f,
        &Control::default(),
    )
    .unwrap();
    assert_eq!(p.conflicts.len(), 3);
    let ask = |answers: &[Answer]| {
        p.next_conflict(answers)
            .map(|c| c.target.strip_prefix(&t.0).unwrap().to_path_buf())
    };
    let one = |r| Answer {
        resolution: r,
        apply_to_rest: false,
    };
    assert_eq!(ask(&[]), Some(PathBuf::from("d/tree")));
    assert_eq!(p.open_conflicts(&[]), 3);
    // Skipping or keep-both on the folder hides the nested questions.
    assert_eq!(ask(&[one(Resolution::Skip)]), None);
    assert_eq!(ask(&[one(Resolution::KeepBoth)]), None);
    assert!(p.resolve(&[one(Resolution::KeepBoth)]).is_ok());
    // Merging asks each child; "apply to the rest" ends the questions.
    let merge = one(Resolution::Replace);
    assert_eq!(ask(&[merge]), Some(PathBuf::from("d/tree/a")));
    assert_eq!(p.open_conflicts(&[merge]), 2);
    assert_eq!(
        ask(&[merge, one(Resolution::Skip)]),
        Some(PathBuf::from("d/tree/b"))
    );
    assert!(p.resolve(&[merge, one(Resolution::Skip)]).is_err());
    let rest = Answer {
        resolution: Resolution::Skip,
        apply_to_rest: true,
    };
    assert_eq!(ask(&[merge, rest]), None);
    let out = execute(
        p.clone(),
        &[merge, one(Resolution::Skip), one(Resolution::KeepBoth)],
        &o,
        &Texts::default(),
        &f,
        &Control::default(),
        &mut |_| {},
    );
    assert!(out.success, "{:?}", out.errors);
    assert_eq!(fs::read(t.0.join("d/tree/a")).unwrap(), b"old a");
    assert_eq!(fs::read(t.0.join("d/tree/b (1)")).unwrap(), b"new b");
    assert_eq!(fs::read(t.0.join("d/tree/b")).unwrap(), b"old b");
}

fn set_attributes(path: &Path, add: u32) {
    use std::os::windows::fs::MetadataExt;
    let now = fs::metadata(path).unwrap().file_attributes();
    let wide: Vec<u16> = path.as_os_str().encode_wide_nul();
    // Test helper: plain Win32 call through the std fs permissions API is not
    // enough for hidden, so use attrib.exe semantics via SetFileAttributesW.
    extern "system" {
        fn SetFileAttributesW(name: *const u16, attributes: u32) -> i32;
    }
    // SAFETY: NUL-terminated path buffer alive for the call.
    assert_ne!(unsafe { SetFileAttributesW(wide.as_ptr(), now | add) }, 0);
}
trait WideNul {
    fn encode_wide_nul(&self) -> Vec<u16>;
}
impl WideNul for std::ffi::OsStr {
    fn encode_wide_nul(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain(Some(0)).collect()
    }
}
fn attributes(path: &Path) -> u32 {
    use std::os::windows::fs::MetadataExt;
    fs::metadata(path).unwrap().file_attributes()
}
const READONLY: u32 = 0x1;
const HIDDEN: u32 = 0x2;
fn clear_readonly_tree(path: &Path) {
    for e in walk(path) {
        let mut p = fs::metadata(&e).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)] // test cleanup only
        p.set_readonly(false);
        let _ = fs::set_permissions(&e, p);
    }
}
fn walk(path: &Path) -> Vec<PathBuf> {
    let mut out = vec![path.to_path_buf()];
    if path.is_dir() {
        for e in fs::read_dir(path).unwrap() {
            out.extend(walk(&e.unwrap().path()));
        }
    }
    out
}

#[test]
fn copy_skips_a_failing_file_and_keeps_the_rest_of_the_folder() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = Temp::new();
    t.file("s/tree/a", b"a");
    let locked = t.file("s/tree/b", b"b");
    t.file("s/tree/c", b"c");
    fs::create_dir(t.0.join("d")).unwrap();
    // Exclusive handle: CopyFileEx cannot read `b` (sharing violation).
    let _hold = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&locked)
        .unwrap();
    let f = Fake::new(&t);
    let out = run(
        JobSpec::Copy {
            sources: vec![t.0.join("s/tree")],
            dest: t.0.join("d"),
        },
        &Options::default(),
        &f,
        &[],
    );
    assert!(out.success, "partial copy still succeeds");
    assert_eq!(out.errors.len(), 1, "{:?}", out.errors);
    assert_eq!(out.errors[0].kind, ErrorKind::SharingViolation);
    assert_eq!(fs::read(t.0.join("d/tree/a")).unwrap(), b"a");
    assert_eq!(fs::read(t.0.join("d/tree/c")).unwrap(), b"c");
    assert!(!t.0.join("d/tree/b").exists());
}

#[test]
fn copied_and_moved_folders_keep_their_attributes() {
    let t = Temp::new();
    t.file("s/hidden/x", b"x");
    set_attributes(&t.0.join("s/hidden"), HIDDEN);
    t.file("m/hidden2/y", b"y");
    set_attributes(&t.0.join("m/hidden2"), HIDDEN);
    fs::create_dir(t.0.join("d")).unwrap();
    let f = Fake::new(&t);
    let copy = run(
        JobSpec::Copy {
            sources: vec![t.0.join("s/hidden")],
            dest: t.0.join("d"),
        },
        &Options::default(),
        &f,
        &[],
    );
    assert!(copy.success, "{:?}", copy.errors);
    assert_ne!(attributes(&t.0.join("d/hidden")) & HIDDEN, 0);
    let moved = run(
        JobSpec::Move {
            sources: vec![t.0.join("m/hidden2")],
            dest: t.0.join("d"),
        },
        &Options {
            force_cross_volume: true,
            ..Default::default()
        },
        &f,
        &[],
    );
    assert!(moved.success, "{:?}", moved.errors);
    assert_ne!(attributes(&t.0.join("d/hidden2")) & HIDDEN, 0);
    assert!(!t.0.join("m/hidden2").exists());
}

#[test]
fn cross_volume_move_removes_read_only_sources() {
    let t = Temp::new();
    let file = t.file("s/ro.txt", b"ro");
    let tree = t.file("s/rotree/inner.txt", b"inner");
    set_attributes(&file, READONLY);
    set_attributes(&tree, READONLY);
    set_attributes(&t.0.join("s/rotree"), READONLY);
    fs::create_dir(t.0.join("d")).unwrap();
    let f = Fake::new(&t);
    let out = run(
        JobSpec::Move {
            sources: vec![file.clone(), t.0.join("s/rotree")],
            dest: t.0.join("d"),
        },
        &Options {
            force_cross_volume: true,
            ..Default::default()
        },
        &f,
        &[],
    );
    assert!(out.success && out.errors.is_empty(), "{:?}", out.errors);
    assert!(!file.exists());
    assert!(!t.0.join("s/rotree").exists());
    assert_eq!(fs::read(t.0.join("d/ro.txt")).unwrap(), b"ro");
    assert_ne!(attributes(&t.0.join("d/ro.txt")) & READONLY, 0);
    assert_eq!(fs::read(t.0.join("d/rotree/inner.txt")).unwrap(), b"inner");
    clear_readonly_tree(&t.0.join("d"));
}

#[test]
fn undo_of_a_large_folder_copy_is_one_recycle_batch() {
    let t = Temp::new();
    for i in 0..200 {
        t.file(&format!("s/big/sub{}/f{i}", i % 7), b"x");
    }
    fs::create_dir(t.0.join("d")).unwrap();
    let f = Fake::new(&t);
    let out = run(
        JobSpec::Copy {
            sources: vec![t.0.join("s/big")],
            dest: t.0.join("d"),
        },
        &Options::default(),
        &f,
        &[],
    );
    assert!(out.success, "{:?}", out.errors);
    let record = out.record.unwrap();
    f.batches.lock().unwrap().clear();
    let undo = run(
        JobSpec::Undo(Box::new(record)),
        &Options::default(),
        &f,
        &[],
    );
    assert!(undo.errors.is_empty(), "{:?}", undo.errors);
    assert!(undo.undo_remaining.is_none());
    assert!(!t.0.join("d/big").exists());
    let batches = f.batches.lock().unwrap();
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0], vec![t.0.join("d/big")]);
}

#[test]
fn undo_keeps_a_copied_folder_that_gained_a_foreign_file() {
    let t = Temp::new();
    t.file("s/tree/a", b"a");
    t.file("s/tree/sub/b", b"b");
    fs::create_dir(t.0.join("d")).unwrap();
    let f = Fake::new(&t);
    let out = run(
        JobSpec::Copy {
            sources: vec![t.0.join("s/tree")],
            dest: t.0.join("d"),
        },
        &Options::default(),
        &f,
        &[],
    );
    let record = out.record.unwrap();
    t.file("d/tree/sub/mine", b"user data");
    f.batches.lock().unwrap().clear();
    let undo = run(
        JobSpec::Undo(Box::new(record)),
        &Options::default(),
        &f,
        &[],
    );
    // The copied files leave in one batch; the folders holding the user's file stay.
    assert_eq!(f.batches.lock().unwrap().len(), 1);
    assert!(!t.0.join("d/tree/a").exists());
    assert!(!t.0.join("d/tree/sub/b").exists());
    assert_eq!(fs::read(t.0.join("d/tree/sub/mine")).unwrap(), b"user data");
    assert_eq!(undo.errors.len(), 2, "{:?}", undo.errors);
    assert!(undo.undo_remaining.is_some());
}

#[test]
fn redo_reuses_the_recorded_conflict_answers_without_asking() {
    use oriel_ops::manager::{Event, JobManager};
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };
    let t = Temp::new();
    let source = t.file("s/a.txt", b"new");
    t.file("d/a.txt", b"old");
    let shell = Arc::new(Fake::new(&t));
    let (tx, rx) = mpsc::channel();
    let mut manager = JobManager::new(shell.clone(), move || {
        let _ = tx.send(());
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    let wait = |manager: &JobManager, want: &dyn Fn(&Event) -> bool| -> Vec<Event> {
        let mut seen = vec![];
        loop {
            let events = manager.take_events();
            let done = events.iter().any(want);
            seen.extend(events);
            if done {
                return seen;
            }
            rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap();
        }
    };
    let copy = manager
        .start(
            JobSpec::Copy {
                sources: vec![source],
                dest: t.0.join("d"),
            },
            Options::default(),
            Texts::default(),
        )
        .unwrap();
    wait(
        &manager,
        &|e| matches!(e, Event::Conflict { job, .. } if *job == copy),
    );
    manager.answer(
        copy,
        Answer {
            resolution: Resolution::KeepBoth,
            apply_to_rest: false,
        },
    );
    let events = wait(
        &manager,
        &|e| matches!(e, Event::Finished { job, .. } if *job == copy),
    );
    let record = events
        .into_iter()
        .find_map(|e| match e {
            Event::Finished { outcome, .. } => outcome.record,
            _ => None,
        })
        .unwrap();
    assert_eq!(record.answers.len(), 1);
    assert!(t.0.join("d/a (1).txt").exists());
    let undo = run(
        JobSpec::Undo(Box::new(record.clone())),
        &Options::default(),
        &shell,
        &[],
    );
    assert!(undo.undo_remaining.is_none(), "{:?}", undo.errors);
    assert!(!t.0.join("d/a (1).txt").exists());
    let redo = manager
        .start(
            JobSpec::Redo(Box::new(record)),
            Options::default(),
            Texts::default(),
        )
        .unwrap();
    let events = wait(
        &manager,
        &|e| matches!(e, Event::Finished { job, .. } if *job == redo),
    );
    assert!(
        !events.iter().any(|e| matches!(e, Event::Conflict { .. })),
        "redo asked again"
    );
    assert_eq!(fs::read(t.0.join("d/a (1).txt")).unwrap(), b"new");
    assert_eq!(fs::read(t.0.join("d/a.txt")).unwrap(), b"old");
    assert!(manager.shutdown(Duration::from_millis(50)));
}

fn batch(items: &[(&Path, &str)]) -> JobSpec {
    JobSpec::BatchRename {
        items: items
            .iter()
            .map(|(p, n)| BatchItem {
                source: p.to_path_buf(),
                new_name: n.to_string(),
            })
            .collect(),
    }
}
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != "fake-bin")
        .collect();
    v.sort();
    v
}

#[test]
fn batch_rename_swap_case_only_undo_redo_and_log() {
    use oriel_ops::history::{History, Op};
    let t = Temp::new();
    let a = t.file("a.txt", b"A");
    let b = t.file("b.txt", b"B");
    let c = t.file("c.txt", b"C");
    let f = Fake::new(&t);
    let o = Options::default();
    let out = run(
        batch(&[(&a, "b.txt"), (&b, "a.txt"), (&c, "C.TXT")]),
        &o,
        &f,
        &[],
    );
    assert!(out.success && out.errors.is_empty(), "{:?}", out.errors);
    assert_eq!(out.log.operation, "BatchRename");
    assert_eq!(out.log.item_count, 3);
    assert_eq!(fs::read(t.0.join("b.txt")).unwrap(), b"A");
    assert_eq!(fs::read(t.0.join("a.txt")).unwrap(), b"B");
    assert_eq!(names(&t.0), ["C.TXT", "a.txt", "b.txt"]);
    // Through the history: Op from the record, undo record from the Op.
    let op = Op::from_record(out.record.unwrap()).unwrap();
    let Op::BatchRename(rows) = &op else {
        panic!("batch op expected")
    };
    assert_eq!(rows.len(), 3);
    let mut h = History::default();
    h.push(op.clone());
    let undo = run(JobSpec::Undo(Box::new(op.record().unwrap())), &o, &f, &[]);
    assert!(undo.errors.is_empty() && undo.undo_remaining.is_none());
    assert!(h.finish_undo(&op, None));
    assert_eq!(names(&t.0), ["a.txt", "b.txt", "c.txt"]);
    assert_eq!(fs::read(&a).unwrap(), b"A");
    let redo_op = h.peek_redo().unwrap().clone();
    let redo = run(
        JobSpec::Redo(Box::new(redo_op.record().unwrap())),
        &o,
        &f,
        &[],
    );
    assert!(redo.success);
    assert_eq!(redo.log.operation, "Redo");
    assert_eq!(fs::read(t.0.join("b.txt")).unwrap(), b"A");
    assert_eq!(names(&t.0), ["C.TXT", "a.txt", "b.txt"]);
    assert!(h.finish_redo(&redo_op, redo.record.and_then(Op::from_record)));
    assert_eq!(h.len(), 1);
}

#[test]
fn batch_rename_partial_failure_keeps_completed_items_undoable() {
    use oriel_ops::history::Op;
    use std::os::windows::fs::OpenOptionsExt;
    let t = Temp::new();
    let one = t.file("one.txt", b"1");
    let two = t.file("two.txt", b"2");
    let three = t.file("three.txt", b"3");
    let f = Fake::new(&t);
    let o = Options::default();
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&two)
        .unwrap();
    let out = run(
        batch(&[(&one, "x1.txt"), (&two, "x2.txt"), (&three, "x3.txt")]),
        &o,
        &f,
        &[],
    );
    drop(held);
    assert!(out.success, "partial success");
    assert_eq!(out.errors.len(), 1);
    assert_eq!(out.errors[0].kind, ErrorKind::SharingViolation);
    assert!(out.error_summary.is_some());
    assert_eq!(out.log.item_count, 2);
    assert_eq!(names(&t.0), ["two.txt", "x1.txt", "x3.txt"]);
    let op = Op::from_record(out.record.unwrap()).unwrap();
    let Op::BatchRename(rows) = &op else {
        panic!("batch op expected")
    };
    assert_eq!(rows.len(), 2, "exactly the items that ended renamed");
    // Undo restores the renamed ones; a taken name stays on the undo stack.
    fs::write(t.0.join("three.txt"), b"foreign").unwrap();
    let undo = run(JobSpec::Undo(Box::new(op.record().unwrap())), &o, &f, &[]);
    assert_eq!(undo.errors.len(), 1);
    let left = Op::from_record(undo.undo_remaining.unwrap()).unwrap();
    let Op::BatchRename(left_rows) = &left else {
        panic!("batch op expected")
    };
    assert_eq!(left_rows.len(), 1);
    assert_eq!(left_rows[0].new_path, t.0.join("x3.txt"));
    assert_eq!(names(&t.0), ["one.txt", "three.txt", "two.txt", "x3.txt"]);
    fs::remove_file(t.0.join("three.txt")).unwrap();
    let retry = run(JobSpec::Undo(Box::new(left.record().unwrap())), &o, &f, &[]);
    assert!(retry.errors.is_empty() && retry.undo_remaining.is_none());
    assert_eq!(fs::read(&three).unwrap(), b"3");
}

#[test]
fn batch_rename_rechecks_names_and_never_overwrites() {
    let t = Temp::new();
    let a = t.file("a", b"a");
    let b = t.file("b", b"b");
    t.file("taken", b"keep");
    let f = Fake::new(&t);
    let out = run(
        batch(&[(&a, "taken"), (&b, "bad:name")]),
        &Options::default(),
        &f,
        &[],
    );
    assert!(!out.success);
    assert!(out.record.is_none());
    assert_eq!(out.errors.len(), 2);
    assert_eq!(fs::read(t.0.join("taken")).unwrap(), b"keep");
    assert_eq!(names(&t.0), ["a", "b", "taken"]);
}

/// M4.7: the walk takes children's stamps from the directory listing and checks
/// targets only below target folders that exist; the inventory must stay exact.
#[test]
fn walk_uses_listing_stamps_and_checks_targets_only_under_existing_folders() {
    let t = Temp::new();
    t.file("s/tree/top.txt", b"top");
    t.file("s/tree/sub/x.txt", b"new x");
    t.file("s/tree/sub/y.txt", b"y");
    t.file("s/tree/fresh/deep/z.txt", b"zzzz");
    t.file("d/tree/sub/x.txt", b"old x");
    let f = Fake::new(&t);
    let o = Options::default();
    let copy = |dest: &str| {
        plan(
            JobSpec::Copy {
                sources: vec![t.0.join("s/tree")],
                dest: t.0.join(dest),
            },
            &o,
            &f,
            &Control::default(),
        )
        .unwrap()
    };
    let p = copy("d");
    let mut conflicts: Vec<PathBuf> = p
        .conflicts
        .iter()
        .map(|c| c.target.strip_prefix(&t.0).unwrap().to_path_buf())
        .collect();
    conflicts.sort();
    assert_eq!(
        conflicts,
        ["d/tree", "d/tree/sub", "d/tree/sub/x.txt"].map(PathBuf::from)
    );
    assert_eq!((p.total_files, p.total_bytes), (4, 3 + 5 + 1 + 4));
    // Kind and size equal a handle-based read of the same item (what execution
    // uses). Modified times are not compared: a folder's time in its parent's
    // listing can lag its own record by a moment after a child was written.
    for item in &p.items {
        let read = Stamp::read(&item.source).unwrap();
        assert_eq!(
            (item.stamp.is_dir, item.stamp.size),
            (read.is_dir, read.size),
            "{:?}",
            item.source
        );
    }
    // A destination without the folder: no conflicts at all, same inventory.
    fs::create_dir_all(t.0.join("e")).unwrap();
    let q = copy("e");
    assert!(q.conflicts.is_empty());
    assert_eq!(q.items.len(), p.items.len());
    assert_eq!(
        (q.total_files, q.total_bytes),
        (p.total_files, p.total_bytes)
    );
}

#[test]
fn archive_password_required_before_destination_access() {
    use oriel_core::catalogue::{current, Key};
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../oriel-fs/tests/fixtures/encrypted/mixed.zip");
    let result = run(
        JobSpec::Extract {
            parent: Some(source.clone()),
            source,
            code_page: 0,
        },
        &Options::default(),
        &Fake::default(),
        &[],
    );
    assert!(!result.success);
    assert_eq!(result.errors.len(), 1);
    assert_eq!(
        result.errors[0].kind,
        oriel_ops::jobs::ErrorKind::ArchivePasswordRequired
    );
    assert_eq!(
        result.errors[0].message,
        current(Key::Op_ArchivePasswordRequired)
    );
    assert!(result.affected_paths.is_empty());
}

#[test]
fn archive_provisional_password_failure_discards_partial_output() {
    use oriel_core::catalogue::{current, Key};
    let t = archive_temp();
    let path = t.0.join("large.zip");
    let mut bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../oriel-fs/tests/fixtures/encrypted/mixed.zip"),
    )
    .unwrap();
    // Leave the AES verifier intact but make the declared length fail at extraction.
    let header = bytes
        .windows(4)
        .enumerate()
        .find(|(i, s)| *s == b"PK\x01\x02" && bytes[i + 8] & 1 != 0)
        .unwrap()
        .0;
    bytes[header + 24..header + 28].copy_from_slice(&(65u32 << 20).to_le_bytes());
    fs::write(&path, bytes).unwrap();
    oriel_fs::archive::unlock(
        &path,
        &oriel_fs::remote::Secret::new("oriel-123".into()),
        || false,
    )
    .unwrap();
    let result = run(
        JobSpec::Extract {
            source: path.clone(),
            parent: None,
            code_page: 0,
        },
        &Options::default(),
        &Fake::new(&t),
        &[],
    );
    assert!(!result.success);
    assert_eq!(result.errors.len(), 1);
    assert_eq!(
        result.errors[0].message,
        current(Key::Op_ArchivePasswordRequired)
    );
    assert!(!path.with_extension("").exists());
    assert!(!oriel_fs::archive::is_unlocked(&path));
}

#[test]
fn archive_password_before_publish() {
    use oriel_core::catalogue::{current, Key};
    for name in [
        "mixed.zip",
        "aes256.zip",
        "zipcrypto.zip",
        "data.7z",
        "names.7z",
    ] {
        let t = archive_temp();
        let fake = Fake::new(&t);
        let path = t.0.join(name);
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../oriel-fs/tests/fixtures/encrypted")
                .join(name),
            &path,
        )
        .unwrap();
        let extract = || {
            run(
                JobSpec::Extract {
                    source: path.clone(),
                    parent: None,
                    code_page: 0,
                },
                &Options::default(),
                &fake,
                &[],
            )
        };
        let locked = extract();
        assert!(!locked.success);
        assert_eq!(locked.errors.len(), 1);
        assert_eq!(
            locked.errors[0].message,
            current(Key::Op_ArchivePasswordRequired)
        );
        let dest = path.with_extension("");
        assert!(!dest.exists());
        oriel_fs::archive::unlock(
            &path,
            &oriel_fs::remote::Secret::new(
                if name == "names.7z" {
                    "密码123"
                } else {
                    "oriel-123"
                }
                .into(),
            ),
            || false,
        )
        .unwrap();
        let result = extract();
        assert!(
            result.success && result.errors.is_empty(),
            "{name} {:?}",
            result.errors
        );
        assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"alpha");
        assert_eq!(fs::read(dest.join("b.txt")).unwrap(), b"bravo ".repeat(200));
        if name != "mixed.zip" {
            assert_eq!(fs::read(dest.join("empty.txt")).unwrap(), b"");
            assert_eq!(
                fs::read(dest.join("子文件夹/中文.txt")).unwrap(),
                b"charlie"
            );
        }
    }
}
