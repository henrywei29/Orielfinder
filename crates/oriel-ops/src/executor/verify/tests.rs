use super::*;
use crate::{manager::remote_exit_tests::Unused, planner::plan, test_support::Temp};

thread_local! {
    static OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) fn record_open() {
    OPENS.set(OPENS.get() + 1);
}

pub(super) fn record_read() {
    READS.set(READS.get() + 1);
}

#[test]
fn verification_io_only_when_enabled() {
    let temp = Temp::new();
    let source = temp.0.join("source");
    fs::write(&source, b"abc").unwrap();
    for enabled in [false, true] {
        let dest = temp.0.join(enabled.to_string());
        fs::create_dir(&dest).unwrap();
        let spec = JobSpec::Copy {
            sources: vec![source.clone()],
            dest,
        };
        let options = Options {
            verify_after_copy: enabled,
            ..Default::default()
        };
        let control = Control::default();
        let p = plan(spec, &options, &Unused, &control).unwrap();
        OPENS.set(0);
        READS.set(0);
        let out = execute(
            p,
            &[],
            &options,
            &Texts::default(),
            &Unused,
            &control,
            &mut |_| {},
        );
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        if enabled {
            assert!(OPENS.get() >= 2 && READS.get() >= 2);
        } else {
            assert_eq!((OPENS.get(), READS.get()), (0, 0));
        }
    }
}

#[test]
fn writable_source_does_not_block_verification_or_unlock_copy() {
    let temp = Temp::new();
    let source = temp.0.join("source");
    let copy = temp.0.join("copy");
    fs::write(&source, b"abc").unwrap();
    fs::copy(&source, &copy).unwrap();
    let _writer = OpenOptions::new().write(true).open(&source).unwrap();
    let stamp = Stamp::read(&source).unwrap();
    Buffers::default()
        .check(&source, &copy, &stamp, true, &Control::default(), |_| {
            let err = OpenOptions::new().write(true).open(&copy).unwrap_err();
            assert_eq!(err.raw_os_error(), Some(32));
        })
        .unwrap();
}

#[test]
fn growing_source_between_blocks_is_reported_as_modified() {
    let temp = Temp::new();
    let source = temp.0.join("source");
    let copy = temp.0.join("copy");
    fs::write(&source, vec![7; BLOCK + 1]).unwrap();
    fs::copy(&source, &copy).unwrap();
    let stamp = Stamp::read(&source).unwrap();
    let control = Control::default();
    let err = Buffers::default()
        .check(&source, &copy, &stamp, true, &control, |offset| {
            if offset == BLOCK as u64 {
                OpenOptions::new()
                    .append(true)
                    .open(&source)
                    .unwrap()
                    .write_all(b"x")
                    .unwrap();
            }
        })
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Modified);
    assert_eq!(err.path, source);
    assert_eq!(err.message, current(Key::Op_CopySourceChanged));
}

#[test]
fn both_eofs_and_every_block_matter() {
    let temp = Temp::new();
    let source = temp.0.join("s");
    let copy = temp.0.join("d");
    let mut buffers = Buffers::default();
    let mut compare = || buffers.compare(&source, &copy, &Control::default(), |_| {});
    for size in [0, 3, 511, 4096, BLOCK, BLOCK + 513] {
        let bytes = vec![42; size];
        fs::write(&source, &bytes).unwrap();
        fs::write(&copy, &bytes).unwrap();
        compare().unwrap();
    }
    for pos in [0, BLOCK - 1, BLOCK, BLOCK + 512] {
        let mut bytes = vec![42; BLOCK + 513];
        bytes[pos] ^= 1;
        fs::write(&copy, &bytes).unwrap();
        assert_eq!(compare().unwrap_err().kind, ErrorKind::ContentMismatch);
    }
    for size in [BLOCK, BLOCK + 512, BLOCK + 514] {
        fs::write(&copy, vec![42; size]).unwrap();
        assert_eq!(compare().unwrap_err().kind, ErrorKind::ContentMismatch);
    }
    for (src_len, dst_len) in [(0, 1), (1, 0), (BLOCK, BLOCK + 1)] {
        fs::write(&source, vec![42; src_len]).unwrap();
        fs::write(&copy, vec![42; dst_len]).unwrap();
        assert_eq!(compare().unwrap_err().kind, ErrorKind::ContentMismatch);
    }
}

#[test]
fn pause_between_blocks_then_resume_or_cancel() {
    for cancel in [false, true] {
        let temp = Temp::new();
        let source = temp.0.join("s");
        let copy = temp.0.join("d");
        fs::write(&source, vec![7; BLOCK + 1]).unwrap();
        fs::copy(&source, &copy).unwrap();
        let control = Control::default();
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::scope(|threads| {
            let worker = threads.spawn(|| {
                Buffers::default().compare(&source, &copy, &control, |bytes| {
                    if bytes == BLOCK as u64 {
                        control.pause();
                    }
                    send.send(bytes).unwrap();
                })
            });
            assert_eq!(
                receive.recv_timeout(Duration::from_secs(5)).unwrap(),
                BLOCK as u64
            );
            assert!(control.paused());
            assert!(receive.recv_timeout(Duration::from_millis(50)).is_err());
            if cancel {
                control.cancel();
                assert_eq!(
                    worker.join().unwrap().unwrap_err().kind,
                    ErrorKind::Cancelled
                );
            } else {
                control.resume();
                worker.join().unwrap().unwrap();
                assert_eq!(receive.recv().unwrap(), BLOCK as u64 + 1);
            }
        });
    }
}

#[test]
fn skip_cloud_placeholders_and_network_paths() {
    for flag in [
        FILE_ATTRIBUTE_OFFLINE,
        FILE_ATTRIBUTE_RECALL_ON_OPEN,
        FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    ] {
        assert!(!resident(flag.0));
    }
    assert!(resident(0));
    assert!(!native::local_disk(Path::new(r"\\server\share\file")).unwrap());
    assert!(!native::local_disk(Path::new(r"\\?\UNC\server\share\file")).unwrap());
}

#[test]
fn only_unsupported_direct_io_can_fall_back() {
    assert!(unsupported(&io::Error::from_raw_os_error(87)));
    assert!(unsupported(&io::Error::from_raw_os_error(50)));
    for code in [5, 23, 32, 1117] {
        assert!(!unsupported(&io::Error::from_raw_os_error(code)));
    }
    assert_eq!(aligned(&mut Vec::new()).as_ptr() as usize % ALIGN, 0);
}
