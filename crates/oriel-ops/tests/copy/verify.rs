use super::*;
use oriel_ops::progress::Progress;
use std::{io::Write, os::windows::fs::OpenOptionsExt, time::Instant};

fn checked() -> Options {
    Options {
        verify_after_copy: true,
        force_cross_volume: true,
        ..Default::default()
    }
}

fn transfer(
    spec: JobSpec,
    options: &Options,
    shell: &Fake,
    control: &Control,
    mut progress: impl FnMut(Progress) + Send,
) -> Outcome {
    let plan = plan(spec, options, shell, control).unwrap();
    execute(
        plan,
        &[],
        options,
        &Texts::default(),
        shell,
        control,
        &mut progress,
    )
}

#[test]
fn mismatch_keeps_both_and_undo_removes_only_copies() {
    for moving in [false, true] {
        let t = Temp::new();
        let shell = Fake::new(&t);
        let original = t.file("s/a", b"abcd");
        let dest = t.0.join("d");
        fs::create_dir(&dest).unwrap();
        let copy = dest.join("a");
        let sources = vec![original.clone()];
        let spec = if moving {
            JobSpec::Move { sources, dest }
        } else {
            JobSpec::Copy { sources, dest }
        };
        let mut changed = false;
        let out = transfer(spec, &checked(), &shell, &Control::default(), |p| {
            if p.verifying && !changed {
                assert!(p.percent <= 50.0);
                fs::write(&copy, b"abXd").unwrap();
                changed = true;
            }
        });
        assert!(changed && !out.success, "{:?}", out.errors);
        assert_eq!(out.errors.len(), 1);
        assert_eq!(out.errors[0].kind, ErrorKind::ContentMismatch);
        assert_eq!(out.log.item_count, 0);
        assert_eq!(fs::read(&original).unwrap(), b"abcd");
        assert_eq!(fs::read(&copy).unwrap(), b"abXd");
        let undo = run(
            JobSpec::Undo(Box::new(out.record.unwrap())),
            &checked(),
            &shell,
            &[],
        );
        assert!(undo.success && !copy.exists() && original.exists());
    }
}

#[test]
fn only_one_bad_copy_in_batch_and_undo_respects_later_edits() {
    let t = Temp::new();
    let shell = Fake::new(&t);
    let dest = t.0.join("d");
    fs::create_dir(&dest).unwrap();
    let sources = vec![t.file("a", b"one"), t.file("b", b"two"), t.file("c", b"")];
    let copy = dest.join("a");
    let mut changed = false;
    let out = transfer(
        JobSpec::Copy {
            sources,
            dest: dest.clone(),
        },
        &checked(),
        &shell,
        &Control::default(),
        |p| {
            if p.verifying && !changed {
                fs::write(&copy, b"bad").unwrap();
                changed = true;
            }
        },
    );
    assert!(out.success);
    assert_eq!(out.log.item_count, 2);
    assert_eq!(out.errors.len(), 1);
    assert_eq!(out.errors[0].path, copy);
    assert_eq!(fs::read(dest.join("b")).unwrap(), b"two");
    assert!(dest.join("c").exists());
    fs::write(&copy, b"edited later").unwrap();
    let undo = run(
        JobSpec::Undo(Box::new(out.record.unwrap())),
        &checked(),
        &shell,
        &[],
    );
    assert_eq!(undo.errors[0].kind, ErrorKind::Modified);
    assert!(copy.exists() && !dest.join("b").exists() && !dest.join("c").exists());
}

#[test]
fn read_failure_source_change_and_cancel_never_remove_move_source() {
    for case in ["locked", "changed", "cancel"] {
        let t = Temp::new();
        let shell = Fake::new(&t);
        let original = t.file("s/a", b"abcd");
        let dest = t.0.join("d");
        fs::create_dir(&dest).unwrap();
        let copy = dest.join("a");
        let control = Control::default();
        let mut lock = None;
        let mut started = false;
        let out = transfer(
            JobSpec::Move {
                sources: vec![original.clone()],
                dest,
            },
            &checked(),
            &shell,
            &control,
            |p| {
                if p.verifying && !started {
                    started = true;
                    match case {
                        "locked" => {
                            lock = Some(
                                fs::OpenOptions::new()
                                    .read(true)
                                    .share_mode(0)
                                    .open(&original)
                                    .unwrap(),
                            )
                        }
                        "changed" => fs::write(&original, b"changed").unwrap(),
                        _ => control.cancel(),
                    }
                }
            },
        );
        assert!(started && original.exists());
        drop(lock);
        match case {
            "locked" => assert_eq!(out.errors[0].kind, ErrorKind::VerificationRead),
            "changed" => assert_eq!(out.errors[0].kind, ErrorKind::Modified),
            _ => assert!(out.cancelled),
        }
        if !out.cancelled {
            assert!(copy.exists() && out.record.is_some());
        }
    }
}

#[test]
fn disabled_and_same_volume_move_skip_verification() {
    for moving in [false, true] {
        let t = Temp::new();
        let shell = Fake::new(&t);
        let sources = vec![t.file("a", b"abc")];
        let dest = t.0.join("d");
        fs::create_dir(&dest).unwrap();
        let spec = if moving {
            JobSpec::Move { sources, dest }
        } else {
            JobSpec::Copy { sources, dest }
        };
        let options = Options {
            verify_after_copy: moving,
            ..Default::default()
        };
        let out = transfer(spec, &options, &shell, &Control::default(), |p| {
            assert!(!p.verifying)
        });
        assert!(out.errors.is_empty());
    }
}

#[test]
fn verified_move_handles_read_only_and_empty_files() {
    let t = Temp::new();
    let shell = Fake::new(&t);
    let source = t.file("s/ro", b"abc");
    set_attributes(&source, READONLY);
    t.file("s/empty", b"");
    let dest = t.0.join("d");
    fs::create_dir(&dest).unwrap();
    let spec = JobSpec::Move {
        sources: vec![t.0.join("s")],
        dest: dest.clone(),
    };
    let out = run(spec, &checked(), &shell, &[]);
    clear_readonly_tree(&t.0);
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert_eq!(fs::read(dest.join("s/ro")).unwrap(), b"abc");
    assert!(dest.join("s/empty").exists() && !source.exists());
}

#[test]
fn failed_folder_move_keeps_all_originals_and_reports_zero_moved() {
    let t = Temp::new();
    let shell = Fake::new(&t);
    let first = t.file("s/first", b"good");
    let second = t.file("s/second", b"abcd");
    let dest = t.0.join("d");
    fs::create_dir(&dest).unwrap();
    let bad_copy = dest.join("s/second");
    let mut changed = false;
    let out = transfer(
        JobSpec::Move {
            sources: vec![t.0.join("s")],
            dest: dest.clone(),
        },
        &checked(),
        &shell,
        &Control::default(),
        |p| {
            if !changed {
                if p.verifying && p.current_file == second {
                    fs::write(&bad_copy, b"abXd").unwrap();
                    changed = true;
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(110));
                }
            }
        },
    );
    assert!(changed && !out.success, "{:?}", out.errors);
    assert_eq!(out.log.item_count, 0);
    assert_eq!(out.errors.len(), 1);
    assert_eq!(out.errors[0].kind, ErrorKind::ContentMismatch);
    assert_eq!(fs::read(&first).unwrap(), b"good");
    assert_eq!(fs::read(&second).unwrap(), b"abcd");
    assert!(dest.join("s/first").exists() && bad_copy.exists());
    let undo = run(
        JobSpec::Undo(Box::new(out.record.unwrap())),
        &checked(),
        &shell,
        &[],
    );
    assert!(undo.success && !dest.join("s").exists());
    assert!(first.exists() && second.exists());
}

#[test]
#[ignore = "manual 1 GB copy timing"]
fn time_one_gb() {
    let t = Temp::new();
    let shell = Fake::new(&t);
    let src = t.0.join("data");
    let mut file = fs::File::create(&src).unwrap();
    let block = vec![0x5a; 1_000_000];
    for _ in 0..1000 {
        file.write_all(&block).unwrap();
    }
    file.sync_all().unwrap();
    drop(file);
    for verify_after_copy in [false, true] {
        let dest = t.0.join(verify_after_copy.to_string());
        fs::create_dir(&dest).unwrap();
        let options = Options {
            verify_after_copy,
            ..Default::default()
        };
        let spec = JobSpec::Copy {
            sources: vec![src.clone()],
            dest,
        };
        let start = Instant::now();
        let mut verifying = false;
        let out = transfer(spec, &options, &shell, &Control::default(), |p| {
            if p.verifying {
                assert!(p.percent < 99.5);
                verifying = true;
            }
        });
        println!("verify={verify_after_copy} elapsed={:?}", start.elapsed());
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!(verifying, verify_after_copy);
    }
}
