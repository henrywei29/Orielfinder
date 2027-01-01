use super::*;

#[test]
fn truncated_chunked_transfer_is_not_complete() {
    let files = Files::new();
    let server = Server::new(10, |_, _| BrokenChunks);
    assert!(files.get(&server, None).is_err());
    assert!(!files.dest.exists());
}

#[test]
fn chinese_address() {
    let address = Address::parse(" https://例子.TEST/中 %20?文 ").unwrap();
    assert_eq!(address.host, "xn--fsqu00a.test");
    assert!(address.target == "/%E4%B8%AD%20%20?%E6%96%87");
}

#[test]
fn raw_chinese_headers() {
    for name in [
        "Content-Disposition: attachment; filename=\"中文.bin\"\r\n".as_bytes(),
        b"Content-Disposition: attachment; filename=\"\xd6\xd0\xce\xc4.bin\"\r\n",
    ] {
        let server = Server::new(20, move |i, _| match i {
            0 => Status(302, "Location: /中文%20图\r\n"),
            _ => Headers(name),
        });
        let files = Files::new();
        let Outcome::Complete(done) = files.get(&server, None).unwrap() else {
            panic!()
        };
        assert!(server.seen()[1].target == "/%E4%B8%AD%E6%96%87%20%E5%9B%BE");
        assert_eq!(done.suggested_name, "中文.bin");
        files.verify(20);
    }
}

#[test]
fn initial_416_retries_once_without_range() {
    for size in [0, LARGE] {
        let server = Server::new(size, |_, r| if r.ranged { Status(416, "") } else { Full });
        let files = Files::new();
        files.get(&server, None).unwrap();
        files.verify(size);
        let log = server.seen();
        assert!(log.len() == 2 && log[0].ranged && !log[1].ranged);
    }
    let server = Server::new(1, |_, _| Status(416, ""));
    assert_eq!(
        Files::new().get(&server, None).unwrap_err(),
        Error::Http(416)
    );
    assert_eq!(server.seen().len(), 2);
}

#[test]
fn only_gzip_archives_accept_compressed_bytes() {
    for fields in [
        "Content-Encoding: identity\r\n",
        "Content-Encoding: gzip\r\nContent-Disposition: attachment; filename=x.tar.GZ\r\n",
        "Content-Encoding: x-gzip\r\nContent-Disposition: attachment; filename=x.tgz\r\n",
    ] {
        let server = Server::new(LARGE, move |_, _| Headers(fields.as_bytes()));
        let files = Files::new();
        files.get(&server, None).unwrap();
        files.verify(LARGE);
        assert_eq!(server.seen().len(), 4);
    }
    for fields in ["Content-Encoding: gzip\r\n", "Content-Encoding: br\r\n"] {
        let server = Server::new(10, move |_, _| Headers(fields.as_bytes()));
        let files = Files::new();
        assert_eq!(files.get(&server, None).unwrap_err(), Error::UseBrowser);
        assert!(!files.part.exists());
    }
}

#[test]
fn encoding_must_match_on_resume() {
    let server = Server::new(400_000, |i, _| {
        if i == 0 {
            Headers(b"Content-Encoding: gzip\r\nContent-Disposition: attachment; filename=x.gz\r\n")
        } else {
            Normal
        }
    });
    let files = Files::new();
    let info = pause(&files, &server);
    assert_eq!(files.get(&server, Some(&info)).unwrap_err(), Error::Changed);
    assert!(!files.dest.exists());
}

#[test]
fn broken_segment_retries_only_its_unwritten_tail() {
    let server = Server::new(LARGE, |_, r| {
        if r.range.start == LARGE / 2 {
            Cut
        } else {
            Normal
        }
    });
    let files = Files::new();
    let clock = FastClock::default();
    run(
        server.url().as_str().into(),
        &files.part,
        &files.dest,
        None,
        &Control::default(),
        |_| {},
        &clock,
    )
    .unwrap();
    files.verify(LARGE);
    let log = server.seen();
    assert_eq!(log.len(), 5);
    assert!(log[4].conditional);
    assert_eq!(log[4].range, LARGE * 5 / 8..LARGE * 3 / 4);
    assert_eq!(*clock.0.lock().unwrap(), [Duration::from_secs(1)]);
}

#[test]
fn rejected_segment_stops_other_probes_and_keeps_original_stream() {
    let server = Server::new(LARGE, |i, r| {
        if i == 0 {
            Normal
        } else if r.range.start == LARGE / 2 {
            Status(410, "")
        } else {
            NoHeaders
        }
    });
    let files = Files::new();
    let start = Instant::now();
    files.get(&server, None).unwrap();
    assert!(start.elapsed() < Duration::from_secs(3));
    files.verify(LARGE);
    assert_eq!(server.seen().iter().filter(|r| r.open_end).count(), 1);
}

#[test]
fn resume_starts_other_holes_while_the_first_body_is_blocked() {
    let files = Files::new();
    let server = Server::new(LARGE, |i, r| {
        if (i < 4 && r.range.start != LARGE / 4) || i == 4 {
            Stall
        } else {
            Normal
        }
    });
    let info = pause(&files, &server);
    assert_eq!(info.missing().len(), 2);
    let control = Control::default();
    std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            download(
                &server.url(),
                &files.part,
                &files.dest,
                Some(&info),
                &control,
                |_| {},
            )
        });
        let start = Instant::now();
        while server.seen().len() < 6 && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(2));
        }
        control.cancel();
        assert_eq!(handle.join().unwrap().unwrap_err(), Error::Cancelled);
        assert_eq!(server.seen().len(), 6);
    });
}

#[test]
fn stop_at_boundary_interrupts_pending_headers() {
    for pause in [true, false] {
        let files = Files::new();
        let server = Server::new(LARGE, |i, _| if i == 0 { Normal } else { NoHeaders });
        let control = Control::default();
        std::thread::scope(|scope| {
            let handle = scope.spawn(|| {
                download(
                    &server.url(),
                    &files.part,
                    &files.dest,
                    None,
                    &control,
                    |_| {},
                )
            });
            let start = Instant::now();
            let boundary = LARGE as u64 / 4;
            while fs::metadata(&files.part).map(|m| m.len()).ok() != Some(boundary)
                && start.elapsed() < Duration::from_secs(2)
            {
                std::thread::sleep(Duration::from_millis(2));
            }
            let stop = Instant::now();
            if pause {
                control.pause()
            } else {
                control.cancel()
            }
            let result = handle.join().unwrap();
            assert!(stop.elapsed() < Duration::from_millis(200));
            assert_eq!(fs::metadata(&files.part).unwrap().len(), boundary);
            if pause {
                assert!(matches!(result, Ok(Outcome::Paused(_))));
            } else {
                assert_eq!(result.unwrap_err(), Error::Cancelled);
            }
        });
    }
}

#[test]
fn signed_segments_resume_directly_and_refresh_expired_target() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let expired = std::sync::Arc::new(AtomicBool::new(false));
    let flag = expired.clone();
    let server = Server::new(LARGE, move |i, r| {
        if r.target.starts_with("/private-") {
            Signed(i)
        } else if flag.load(Ordering::Acquire) && r.target == "/file?0" {
            Status(403, "")
        } else {
            Normal
        }
    });
    let files = Files::new();
    let info = pause(&files, &server);
    let log = server.seen();
    assert_eq!(log.len(), 5);
    assert!(log[2..]
        .iter()
        .all(|r| r.conditional && r.target == "/file?0"));
    expired.store(true, Ordering::Release);
    files.get(&server, Some(&info)).unwrap();
    files.verify(LARGE);
    let log = server.seen();
    assert!(log[5].conditional && log[5].target == "/file?0");
    assert!(log[6].target.starts_with("/private-") && !log[6].conditional);
    assert!(log[7..].iter().all(|r| r.target == "/file?6"));
}

#[test]
fn expired_direct_address_can_start_redirecting_on_refresh() {
    for status in [401, 403, 404, 410] {
        let server = Server::new(400_000, move |i, _| match i {
            0 => Normal,
            1 => Status(status, ""),
            2 => Status(302, "Location: /private-canary/blob.bin?renewed\r\n"),
            _ => Normal,
        });
        let files = Files::new();
        let info = pause(&files, &server);
        files.get(&server, Some(&info)).unwrap();
        files.verify(400_000);
        let log = server.seen();
        assert_eq!(log.len(), 4);
        assert!(log[1].conditional && !log[2].conditional);
        assert!(log[3].target.ends_with("?renewed"));
    }
}

#[test]
fn renewal_retries_busy_origin_and_resumes_the_same_gap() {
    for status in [503, 429] {
        let server = Server::new(400_000, move |i, r| match i {
            0 => Signed(0),
            1 => Normal,
            _ if r.target == "/file?0" => Status(403, ""),
            3 => Status(status, "Retry-After: 7\r\n"),
            _ if r.target.starts_with("/private-") => Signed(i),
            _ => Normal,
        });
        let files = Files::new();
        let info = pause(&files, &server);
        let clock = FastClock::default();
        run(
            server.url().as_str().into(),
            &files.part,
            &files.dest,
            Some(&info),
            &Control::default(),
            |_| {},
            &clock,
        )
        .unwrap();
        assert_eq!(*clock.0.lock().unwrap(), [Duration::from_secs(7)]);
        let log = server.seen();
        assert!(log[3].target == log[0].target && !log[3].conditional);
        let gap = info.length as usize..400_000;
        assert!(log[2..].iter().all(|r| r.range == gap));
        files.verify(400_000);
    }
}

#[test]
fn renewal_reports_expired_origin_without_changing_the_part() {
    for status in [410, 401, 403, 404] {
        let server = Server::new(400_000, move |i, _| match i {
            0 => Signed(0),
            1 => Normal,
            2 => Status(403, ""),
            3 => Status(status, "Content-Type: text/html\r\n"),
            _ => Normal,
        });
        let files = Files::new();
        let info = pause(&files, &server);
        let saved = fs::read(&files.part).unwrap();
        assert_eq!(
            files.get(&server, Some(&info)).unwrap_err(),
            Error::Http(status)
        );
        assert_eq!(server.seen().len(), 4);
        assert!(fs::read(&files.part).unwrap() == saved && !files.dest.exists());
        files.get(&server, Some(&info)).unwrap();
        files.verify(400_000);
    }
}

#[test]
fn renewal_redirected_to_login_requires_browser() {
    let server = Server::new(400_000, |i, _| match i {
        0 => Signed(0),
        1 => Normal,
        2 => Status(403, ""),
        3 => Status(302, "Location: /login\r\n"),
        _ => Status(200, "Content-Type: text/html; charset=utf-8\r\n"),
    });
    let files = Files::new();
    let info = pause(&files, &server);
    let saved = fs::read(&files.part).unwrap();
    assert_eq!(
        files.get(&server, Some(&info)).unwrap_err(),
        Error::UseBrowser
    );
    assert!(fs::read(&files.part).unwrap() == saved && !files.dest.exists());
}

#[test]
fn renewal_checks_version_before_using_the_new_address() {
    for next in [Changed, WrongSize] {
        let server = Server::new(400_000, move |i, _| match i {
            0 | 3 => Signed(i),
            1 => Normal,
            2 => Status(403, ""),
            _ => next,
        });
        let files = Files::new();
        let info = pause(&files, &server);
        let saved = fs::read(&files.part).unwrap();
        assert_eq!(files.get(&server, Some(&info)).unwrap_err(), Error::Changed);
        assert!(fs::read(&files.part).unwrap() == saved && !files.dest.exists());
    }
}

#[test]
fn refreshed_path_change_cannot_reuse_same_tag() {
    let server = Server::new(400_000, |i, r| match i {
        0 => Signed(0),
        1 => Normal,
        _ if r.target == "/file?0" => Status(302, "Location: /elsewhere\r\n"),
        _ if r.target.starts_with("/private-") => Status(302, "Location: /other\r\n"),
        _ => Normal,
    });
    let files = Files::new();
    let info = pause(&files, &server);
    let saved = fs::read(&files.part).unwrap();
    assert_eq!(files.get(&server, Some(&info)).unwrap_err(), Error::Changed);
    assert!(server.seen()[2].conditional);
    assert!(server.seen()[3..].iter().all(|r| !r.conditional));
    assert!(fs::read(&files.part).unwrap() == saved && !files.dest.exists());
}

#[test]
fn sparse_partial_file_leaves_holes_and_finishes_as_regular_file() {
    use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
    use windows::{
        core::PCWSTR,
        Win32::Storage::FileSystem::{GetCompressedFileSizeW, FILE_ATTRIBUTE_SPARSE_FILE},
    };
    let files = Files::new();
    let server = Server::new(LARGE, |i, r| {
        if i < 4 && r.range.start < LARGE * 3 / 4 {
            Stall
        } else {
            Normal
        }
    });
    let info = pause(&files, &server);
    let sparse =
        |p: &Path| fs::metadata(p).unwrap().file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE.0 != 0;
    assert!(sparse(&files.part));
    assert!(info.length > (LARGE * 3 / 4) as u64);
    let wide: Vec<_> = files
        .part
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    // SAFETY: path is terminated and the test object fits in the low DWORD.
    let allocated = unsafe { GetCompressedFileSizeW(PCWSTR(wide.as_ptr()), None) };
    assert!(allocated < LARGE as u32 / 2);
    files.get(&server, Some(&info)).unwrap();
    files.verify(LARGE);
    assert!(!sparse(&files.dest));
}
