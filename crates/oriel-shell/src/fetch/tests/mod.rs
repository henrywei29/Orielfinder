use super::*;
use oriel_core::test_root::TestDir;
use std::{
    fs,
    ops::Range,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};
mod revision;
mod server;
use server::{body, Reply::*, Server, LARGE, MAX};

#[test]
#[ignore = "local Windows Attachment Services probe, writes two 300 MiB fixtures"]
fn attachment_save_probe() {
    use std::io::Write;
    use windows::{
        core::HSTRING,
        Win32::{
            System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
            UI::Shell::{AttachmentServices, IAttachmentExecute},
        },
    };

    let dir = TestDir::new("attachment-save", "probe");
    let origin = ["https:", "//portal.test/"].concat();
    let _apartment = crate::native::Apartment::initialize().unwrap();
    let chunk = vec![b'a'; 1024 * 1024];
    for (n, source, mib, premarked) in [
        (1, origin.as_str(), 0, false),
        (2, origin.as_str(), 0, true),
        (3, "about:internet", 0, false),
        (4, "about:internet", 0, true),
        (5, origin.as_str(), 300, true),
        (6, "about:internet", 300, true),
    ] {
        let path = dir.path().join(format!("fixture-{n}.txt"));
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        let mut file = fs::File::create(&path).unwrap();
        if mib == 0 {
            file.write_all(b"Synthetic attachment.").unwrap();
        }
        for _ in 0..mib {
            file.write_all(&chunk).unwrap();
        }
        drop(file);
        if premarked {
            fs::write(
                &stream,
                format!("[ZoneTransfer]\r\nZoneId=3\r\nHostUrl={origin}\r\nOrielDownload=1\r\n"),
            )
            .unwrap();
        }

        let start = Instant::now();
        // SAFETY: The local fixture and strings stay live through the calls.
        // The in-process interface is used and dropped on this STA.
        let result = unsafe {
            (|| {
                let save: IAttachmentExecute =
                    CoCreateInstance(&AttachmentServices, None, CLSCTX_INPROC_SERVER)?;
                save.SetLocalPath(&HSTRING::from(path.as_os_str()))?;
                save.SetSource(&HSTRING::from(source))?;
                save.Save()
            })()
        };
        let elapsed = start.elapsed();
        let mark = fs::read_to_string(&stream);
        let fields = mark
            .as_deref()
            .unwrap_or_default()
            .trim_end_matches('\0')
            .lines()
            .filter_map(|line| match line.split_once('=')? {
                ("ZoneId", value @ ("0" | "1" | "2" | "3" | "4")) => Some(("ZoneId", value)),
                (name @ ("HostUrl" | "ReferrerUrl"), value) => Some((
                    name,
                    if value == origin {
                        "site root"
                    } else if value == "about:internet" {
                        "internet zone"
                    } else {
                        "other"
                    },
                )),
                ("OrielDownload", "1") => Some(("OrielDownload", "1")),
                _ => None,
            })
            .collect::<Vec<_>>();
        eprintln!(
            "site_root={} premarked={premarked} MiB={mib} result={:#010x} elapsed={elapsed:?} file_present={} ads_present={} fields={fields:?}",
            source == origin,
            result.map_or_else(|e: windows::core::Error| e.code().0 as u32, |_| 0),
            path.is_file(),
            mark.is_ok(),
        );
    }
}

struct Files {
    _dir: TestDir,
    part: PathBuf,
    dest: PathBuf,
}

impl Files {
    fn new() -> Self {
        let dir = TestDir::new("fetch", "test");
        Self {
            part: dir.path().join("part"),
            dest: dir.path().join("final"),
            _dir: dir,
        }
    }

    fn get(&self, server: &Server, resume: Option<&Resume>) -> Result<Outcome, Error> {
        run(
            server.url().as_str().into(),
            &self.part,
            &self.dest,
            resume,
            &Control::default(),
            |_| {},
            &FastClock::default(),
        )
    }

    fn verify(&self, size: usize) {
        assert!(fs::read(&self.dest).unwrap() == body()[..size]);
        assert!(!self.part.exists());
    }
}

#[derive(Default)]
struct FastClock(std::sync::Mutex<Vec<Duration>>);

impl Clock for FastClock {
    fn now(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(784111777)
    }
    fn wait(&self, _: &Control, duration: Duration) {
        self.0.lock().unwrap().push(duration);
    }
}

#[test]
fn four_parts_and_every_bad_secondary_keep_the_first_response() {
    for fault in [
        Normal,
        Full,
        WrongRange,
        WrongSize,
        Changed,
        Headers(b"Content-Encoding: br\r\n"),
        Status(410, ""),
    ] {
        let server = Server::new(LARGE, move |i, r| {
            if i == 0 {
                Normal
            } else if r.range.start == LARGE / 2 || matches!(fault, Status(..)) {
                fault
            } else {
                Normal
            }
        });
        let files = Files::new();
        files.get(&server, None).unwrap();
        files.verify(LARGE);
        let seen = server.seen();
        if matches!(fault, Status(..)) {
            // One conditional request and at most one renewal per peer.
            assert!((3..=7).contains(&seen.len()));
            assert_eq!(seen.iter().filter(|r| r.open_end).count(), 1);
            assert!(seen[1..].iter().any(|r| !r.conditional));
            continue;
        }
        assert!(seen[0].open_end && !seen[0].conditional && seen[0].range == (0..LARGE));
        assert!(seen[1..].iter().all(|r| r.conditional && !r.open_end));
        if !matches!(fault, Normal) {
            // Immediate rejection can close a peer before the server sees it.
            assert!((2..=4).contains(&seen.len()));
            assert!(seen.iter().any(|r| r.range.start == LARGE / 2));
            continue;
        }
        assert_eq!(seen.len(), 4);
        for i in 1..4 {
            assert!(seen
                .iter()
                .any(|r| r.range == (i * LARGE / 4..(i + 1) * LARGE / 4)));
        }
    }
}

fn pause(files: &Files, server: &Server) -> Resume {
    let control = Control::default();
    control.set_limit(512 * 1024);
    let result = download(
        &server.url(),
        &files.part,
        &files.dest,
        None,
        &control,
        |p| {
            if p.downloaded > 0 {
                control.pause()
            }
        },
    )
    .unwrap();
    let Outcome::Paused(info) = result else {
        panic!("pause missed")
    };
    assert!(!files.dest.exists());
    assert!(!info.ranges.is_empty());
    assert!(!format!("{info:?}").contains("canary"));
    *info
}

#[test]
fn same_tag_on_a_different_resource_cannot_fill_holes() {
    let files = Files::new();
    let server = Server::new(400_000, |_, _| Normal);
    let info = pause(&files, &server);
    let other = Server::new(400_000, |_, _| Normal);
    assert_eq!(files.get(&other, Some(&info)).unwrap_err(), Error::Changed);
    assert!(other.seen().is_empty());
    assert!(!files.dest.exists());
}

#[test]
fn retry_count_resets_on_new_bytes_and_continues_at_the_gap() {
    let files = Files::new();
    let server = Server::new(3_000_000, |i, _| match i {
        0 | 1 | 3 => Status(503, ""),
        2 => Cut,
        _ => Normal,
    });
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
    files.verify(3_000_000);
    assert_eq!(
        *clock.0.lock().unwrap(),
        [1, 2, 1, 2].map(Duration::from_secs)
    );
    assert_eq!(server.seen()[4].range, 800_000..3_000_000);
}

#[test]
fn refuse_initial_range_that_does_not_cover_the_object() {
    for reply in [WrongRange, WrongSize] {
        let files = Files::new();
        let server = Server::new(10_000, move |_, _| reply);
        assert_eq!(
            files.get(&server, None).unwrap_err(),
            Error::InvalidResponse
        );
        assert!(!files.part.exists() && !files.dest.exists());
    }
}

#[test]
fn separate_downloads_share_one_rate_budget_but_cancel_independently() {
    let first = Control::default();
    let other = first.sharing_limit();
    first.set_limit(1);
    first.cancel();
    assert!(other.check().is_ok());
    let before = Instant::now();
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(60));
            first.set_limit(0);
        });
        // While limited, a slow computer may still earn the one byte of a full second.
        while other.allowance(10).unwrap() < 10 {}
        assert!(before.elapsed() >= Duration::from_millis(50));
    });
}

#[test]
fn protected_checkpoint_round_trip_rejects_bytes_beyond_the_file() {
    let files = Files::new();
    let server = Server::new(400_000, |_, _| Normal);
    let mut resume = pause(&files, &server);
    let restored = Resume::decode(&resume.encode().unwrap()).unwrap();
    assert_eq!(resume.completed_ranges(), restored.completed_ranges());
    assert_eq!(restored.source, resume.source);
    assert_eq!(restored.resource, resume.resource);
    resume.length = 0;
    assert!(Resume::decode(&resume.encode().unwrap()).is_err());
}

#[test]
fn resumes_only_the_holes_and_refuses_changed_responses() {
    for next in [Normal, Changed, WrongSize, Full, Status(416, "")] {
        let files = Files::new();
        let server = Server::new(400_000, move |i, _| if i == 0 { Normal } else { next });
        let info = pause(&files, &server);
        assert!(info.can_resume());
        let saved = fs::read(&files.part).unwrap();
        let result = files.get(&server, Some(&info));
        let seen = server.seen();
        assert_eq!(seen.len(), 2);
        assert!(seen[1].conditional);
        assert_eq!(seen[1].range, saved.len()..400_000);
        if matches!(next, Normal) {
            result.unwrap();
            files.verify(400_000);
        } else {
            assert_eq!(result.unwrap_err(), Error::Changed);
            assert!(fs::read(&files.part).unwrap() == saved && !files.dest.exists());
        }
    }
}

#[test]
fn parallel_pause_preserves_disjoint_writes() {
    let files = Files::new();
    let server = Server::new(LARGE, |_, _| Normal);
    let info = pause(&files, &server);
    let count = server.seen().len();
    let missing = info.missing();
    files.get(&server, Some(&info)).unwrap();
    files.verify(LARGE);
    let requests = server.seen();
    let mut actual: Vec<_> = requests[count..]
        .iter()
        .map(|r| r.range.start as u64..r.range.end as u64)
        .collect();
    assert_eq!(actual.first(), missing.first());
    actual.sort_by_key(|r| r.start);
    assert_eq!(actual, missing);
}

#[test]
fn weak_or_unknown_or_ignored_range_requires_restart() {
    for reply in [Weak, Unknown, Full] {
        let server = Server::new(LARGE, move |_, _| reply);
        let files = Files::new();
        let info = pause(&files, &server);
        assert!(!info.can_resume());
        assert_eq!(
            files.get(&server, Some(&info)).unwrap_err(),
            Error::RestartRequired
        );
        assert_eq!(server.seen().len(), 1);
    }
    let server = Server::new(8192, |_, _| Unknown);
    let files = Files::new();
    files.get(&server, None).unwrap();
    files.verify(8192);
}

#[test]
fn short_body_never_publishes() {
    let files = Files::new();
    let server = Server::new(3_000_000, |_, _| Cut);
    assert_eq!(files.get(&server, None).unwrap_err(), Error::Transient);
    assert!(!files.dest.exists());
    assert_eq!(fs::metadata(&files.part).unwrap().len(), 800_000);
}

#[test]
fn replacement_or_truncation_stops_before_request() {
    for replace in [true, false] {
        let files = Files::new();
        let server = Server::new(400_000, |_, _| Normal);
        let info = pause(&files, &server);
        let saved = fs::read(&files.part).unwrap();
        if replace {
            fs::rename(&files.part, files.part.with_extension("saved")).unwrap();
            fs::write(&files.part, &saved).unwrap();
        } else {
            fs::write(&files.part, []).unwrap();
        }
        assert_eq!(
            files.get(&server, Some(&info)).unwrap_err(),
            Error::TemporaryChanged
        );
        assert_eq!(server.seen().len(), 1);
    }
}

#[test]
fn no_clobber_and_mark_precedes_publication() {
    let files = Files::new();
    let server = Server::new(2048, |_, _| Normal);
    fs::write(&files.dest, b"keep").unwrap();
    assert_eq!(files.get(&server, None).unwrap_err(), Error::NameTaken);
    assert_eq!(fs::read(&files.dest).unwrap(), b"keep");
    assert!(fs::read(&files.part).unwrap() == body()[..2048]);
    check_mark(&files.part);
    assert_eq!(
        files.get(&server, None).unwrap_err(),
        Error::TemporaryExists
    );
    assert!(fs::read(&files.part).unwrap() == body()[..2048]);
    let other = Files::new();
    let outcome = other.get(&server, None).unwrap();
    check_mark(&other.dest);
    assert!(!format!("{outcome:?}").contains("canary"));
}

fn check_mark(path: &Path) {
    let mark = fs::read_to_string(path.with_file_name(format!(
        "{}:Zone.Identifier",
        path.file_name().unwrap().to_str().unwrap()
    )))
    .unwrap();
    assert_eq!(
        mark,
        "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=http://127.0.0.1/\r\n"
    );
}

#[test]
fn statuses_respect_retry_schedule_and_redaction() {
    for code in [408, 429, 500, 502, 503, 504, 401, 403, 404, 410, 501, 400] {
        let server = Server::new(1, move |_, _| Status(code, ""));
        let files = Files::new();
        let clock = FastClock::default();
        let error = run(
            server.url().as_str().into(),
            &files.part,
            &files.dest,
            None,
            &Control::default(),
            |_| {},
            &clock,
        )
        .unwrap_err();
        assert_eq!(error, Error::Http(code));
        assert!(!format!(
            "{error} {error:?} {:?}",
            Address::parse(&server.url()).unwrap()
        )
        .contains("canary"));
        let retry = matches!(code, 408 | 429 | 500 | 502 | 503 | 504);
        assert_eq!(server.seen().len(), if retry { 6 } else { 1 });
        if retry {
            assert_eq!(
                *clock.0.lock().unwrap(),
                [1, 2, 4, 8, 16].map(Duration::from_secs)
            );
        }
    }
}

#[test]
fn retry_after_dates_seconds_and_long_deferral() {
    for header in [
        "Retry-After: 7\r\n",
        "Retry-After: Sun, 06 Nov 1994 08:49:44 GMT\r\n",
        "Retry-After: 601\r\n",
    ] {
        let server = Server::new(
            10,
            move |i, _| if i == 0 { Status(429, header) } else { Normal },
        );
        let files = Files::new();
        let clock = FastClock::default();
        let result = run(
            server.url().as_str().into(),
            &files.part,
            &files.dest,
            None,
            &Control::default(),
            |_| {},
            &clock,
        );
        if header.contains("601") {
            assert_eq!(
                result.unwrap_err(),
                Error::RetryAt(clock.now() + Duration::from_secs(601))
            );
            assert_eq!(server.seen().len(), 1);
        } else {
            result.unwrap();
            assert_eq!(*clock.0.lock().unwrap(), [Duration::from_secs(7)]);
            files.verify(10);
        }
    }
}

#[test]
fn stop_interrupts_read_backoff_and_throttle() {
    for (reply, limit) in [
        (NoHeaders, 0),
        (Stall, 0),
        (Stall, 1_000_000),
        (Status(503, ""), 0),
        (Normal, 1),
    ] {
        for pause in [false, true] {
            let files = Files::new();
            let server = Server::new(400_000, move |_, _| reply);
            let control = Control::default();
            control.set_limit(limit);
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
                while server.seen().is_empty()
                    && !handle.is_finished()
                    && start.elapsed() < Duration::from_secs(3)
                {
                    std::thread::sleep(Duration::from_millis(2));
                }
                assert!(!server.seen().is_empty());
                std::thread::sleep(Duration::from_millis(40));
                let stop = Instant::now();
                if pause {
                    control.pause()
                } else {
                    control.cancel()
                }
                let result = handle.join().unwrap();
                assert!(
                    stop.elapsed() < Duration::from_millis(200),
                    "{reply:?} {:?}",
                    stop.elapsed()
                );
                if pause {
                    assert!(matches!(result, Ok(Outcome::Paused(_))))
                } else {
                    assert_eq!(result.unwrap_err(), Error::Cancelled)
                }
                assert!(!files.dest.exists());
            });
        }
    }
}

#[test]
fn relative_redirects_follow_the_standard() {
    let base = Address::parse("http://portal.test:81/a/b/file?old=1").unwrap();
    for (location, target) in [
        ("next", "/a/b/next"),
        ("./next?x=../y", "/a/b/next?x=../y"),
        ("../next", "/a/next"),
        ("../../../next", "/next"),
        ("..", "/a/"),
        (".", "/a/b/"),
        ("/top/./x/../y", "/top/y"),
        ("?new=2", "/a/b/file?new=2"),
        ("#part", "/a/b/file?old=1"),
        ("/signed%2Fkey?sig=a%2Bb#part", "/signed%2Fkey?sig=a%2Bb"),
        ("/folder//file", "/folder//file"),
        ("/\u{6587}", "/%E6%96%87"),
    ] {
        let next = base.redirect(location).unwrap();
        assert_eq!(next.target, target, "{location}");
        assert_eq!((next.host.as_str(), next.port), ("portal.test", 81));
    }
}

#[test]
fn redirects_credentials_html_and_names() {
    let secure = Address::parse("https://portal.test").unwrap();
    assert!(secure.redirect("http://portal.test").is_err());
    assert!(secure.redirect("//u:p@portal.test/").is_err());
    assert!(Address::parse("http://u:p@portal.test/").is_err());
    assert!(Address::parse("file:///").is_err());
    let server = Server::new(10, |_, _| Status(302, "Location: /loop\r\n"));
    assert_eq!(
        Files::new().get(&server, None).unwrap_err(),
        Error::RedirectLimit
    );
    assert_eq!(server.seen().len(), 11);
    let server = Server::new(10, |_, _| {
        Status(200, "Content-Type: text/html; charset=UTF-8\r\n")
    });
    let files = Files::new();
    assert_eq!(files.get(&server, None).unwrap_err(), Error::UseBrowser);
    assert!(!files.dest.exists() && !files.part.exists());
    assert_eq!(
        suggested_name(
            Some("attachment; filename=wrong; filename*=UTF-8''..%2Fx%3Ay%00.txt"),
            "/fallback"
        ),
        "xy.txt"
    );
    assert_eq!(
        suggested_name(Some("attachment; filename=\"..\\dir\\a;b.txt. \""), "/"),
        "a;b.txt"
    );
    assert_eq!(suggested_name(None, "/con.txt?q"), "download");
    assert_eq!(suggested_name(None, "/x%20y.txt?q"), "x y.txt");
    let long = suggested_name(None, &format!("/{}.zip", "界".repeat(400)));
    assert!(long.encode_utf16().count() <= 255 && long.ends_with(".zip"));
}

#[test]
fn progress_is_bounded_and_limit_can_change_mid_transfer() {
    let files = Files::new();
    let server = Server::new(LARGE, |_, _| Normal);
    let control = Control::default();
    control.set_limit(1_000_000);
    let mut events = Vec::new();
    let start = Instant::now();
    let result = download(
        &server.url(),
        &files.part,
        &files.dest,
        None,
        &control,
        |p| {
            events.push((start.elapsed(), p));
            if p.downloaded > 0 {
                control.set_limit(0);
            }
        },
    )
    .unwrap();
    let Outcome::Complete(done) = result else {
        panic!()
    };
    assert_eq!(done.mark, Mark::Written);
    assert_eq!(done.suggested_name, "blob.bin");
    assert!(events.len() >= 3);
    assert_eq!(events[0].1.streams, 4);
    assert!(events[0].1.can_resume);
    let (elapsed, progress) = events[1];
    assert!(
        progress.downloaded > 0
            && progress.downloaded as f64 <= elapsed.as_secs_f64() * 1_000_000.0 + 1.0
    );
    for pair in events[..events.len() - 1].windows(2) {
        assert!(pair[1].0 - pair[0].0 >= Duration::from_millis(99));
    }
    let last = events.last().unwrap().1;
    assert_eq!(last.total, Some(LARGE as u64));
    assert_eq!(last.downloaded, LARGE as u64);
    assert_eq!(last.streams, 0);
    files.verify(LARGE);
}

#[test]
fn contiguous_coverage_and_storage_errors() {
    let mut info = Resume {
        ranges: vec![0..10, 11..21],
        ..Resume::default()
    };
    assert!(!info.covers(21));
    info.ranges = vec![0..9, 8..20];
    assert!(!info.covers(20));
    assert_eq!(
        Error::from(io::Error::from_raw_os_error(112)),
        Error::DiskFull
    );
    assert_eq!(
        Error::from(io::Error::from_raw_os_error(5)),
        Error::PermissionDenied
    );
}

#[test]
fn loopback_bypasses_the_system_proxy_outside_tests() {
    assert!(matches!(
        request::proxy_for("127.0.0.1", false),
        crate::http::Proxy::Direct
    ));
    assert!(matches!(
        request::proxy_for("portal.test", false),
        crate::http::Proxy::System
    ));
}

#[test]
fn slow_chunks_report_before_half_a_second_and_resume_at_the_first_missing_byte() {
    let files = Files::new();
    let size = 300_000;
    let server = Server::new(size, |i, _| if i == 0 { SlowCut } else { Normal });
    let start = Instant::now();
    let mut first_data = None;
    run(
        server.url().as_str().into(),
        &files.part,
        &files.dest,
        None,
        &Control::default(),
        |progress| {
            if progress.downloaded > 0 {
                first_data.get_or_insert((start.elapsed(), progress.downloaded));
            }
        },
        &FastClock::default(),
    )
    .unwrap();
    let (delay, bytes) = first_data.unwrap();
    assert!(delay < Duration::from_millis(500), "{delay:?}");
    assert!((8192..=3 * 8192).contains(&bytes), "{bytes}");
    let requests = server.seen();
    assert_eq!(requests.len(), 2);
    assert!(requests[1].conditional);
    assert_eq!(requests[1].range, 3 * 8192..size);
    files.verify(size);
}

#[test]
fn paced_chunks_report_before_the_read_buffer_fills() {
    let files = Files::new();
    let size = 320 * 1024;
    let server = Server::new(size, |_, _| Slow);
    let control = Control::default();
    let start = Instant::now();
    let mut first_data = None;
    let result = download(
        &server.url(),
        &files.part,
        &files.dest,
        None,
        &control,
        |progress| {
            if progress.downloaded > 0 && first_data.is_none() {
                first_data = Some((start.elapsed(), progress.downloaded));
                control.pause();
            }
        },
    );
    assert!(matches!(result, Ok(Outcome::Paused(_))));
    let (delay, bytes) = first_data.unwrap();
    println!(
        "first nonzero progress after {} ms ({bytes} bytes)",
        delay.as_millis()
    );
    assert!(delay < Duration::from_millis(500), "{delay:?}");
    assert!((8192..256 * 1024).contains(&bytes), "{bytes}");
}

#[test]
fn pacing_uses_available_bytes_without_wasting_the_download_limit() {
    let files = Files::new();
    let size = 64 * 1024;
    let server = Server::new(size, |_, _| Slow);
    let control = Control::default();
    control.set_limit(48 * 1024);
    let start = Instant::now();
    download(
        &server.url(),
        &files.part,
        &files.dest,
        None,
        &control,
        |progress| {
            let maximum = start.elapsed().as_secs_f64() * (48. * 1024.);
            assert!(progress.downloaded as f64 <= maximum);
        },
    )
    .unwrap();
    assert!(start.elapsed() < Duration::from_secs(2));
    files.verify(size);
}

#[test]
#[ignore = "manual loopback throughput measurement"]
fn benchmark_200_mb() {
    let size = 200_000_000;
    let single = Server::new(size, |_, _| Full);
    let multi = Server::new(size, |_, _| Normal);
    let mut timings = [Vec::new(), Vec::new()];
    for round in 0..5 {
        for mode in [round % 2, 1 - round % 2] {
            let server = [&single, &multi][mode];
            let files = Files::new();
            let url = server.url();
            let start = Instant::now();
            assert!(matches!(
                download(
                    &url,
                    &files.part,
                    &files.dest,
                    None,
                    &Control::default(),
                    |_| {}
                ),
                Ok(Outcome::Complete(_))
            ));
            timings[mode].push(start.elapsed().as_micros());
            assert_eq!(fs::metadata(&files.dest).unwrap().len(), size as u64);
        }
    }
    assert_eq!(single.seen().len(), 5);
    assert_eq!(multi.seen().len(), 20);
    for (label, mut runs) in ["one", "four"].into_iter().zip(timings) {
        println!("{label} us {runs:?}");
        runs.sort_unstable();
        println!("{label} median {} us", runs[2]);
    }
}

#[test]
#[ignore = "manual local throughput measurement"]
fn benchmark_32_mib() {
    use std::process::Command;
    let single = Server::new(MAX, |_, _| Full);
    let multi = Server::new(MAX, |_, _| Normal);
    let mut timings = [Vec::new(), Vec::new(), Vec::new()];
    for round in 0..5 {
        for offset in 0..3 {
            let mode = (round + offset) % 3;
            let server = if mode == 1 { &multi } else { &single };
            let files = Files::new();
            let url = server.url();
            let start = Instant::now();
            if mode == 2 {
                let result = Command::new("curl.exe")
                    .args([
                        "--disable",
                        "--noproxy",
                        "*",
                        "--http1.1",
                        "--silent",
                        "--fail",
                        "--output",
                    ])
                    .arg(&files.dest)
                    .arg(&url)
                    .status()
                    .unwrap();
                assert!(result.success());
            } else {
                download(
                    &url,
                    &files.part,
                    &files.dest,
                    None,
                    &Control::default(),
                    |_| {},
                )
                .unwrap();
            }
            timings[mode].push(start.elapsed().as_micros());
            files.verify(MAX);
        }
    }
    assert_eq!(single.seen().len(), 10);
    assert_eq!(multi.seen().len(), 20);
    for (label, mut runs) in ["one", "four", "curl"].into_iter().zip(timings) {
        println!("{label} us {runs:?}");
        runs.sort_unstable();
        println!("{label} median {} us", runs[2]);
    }
}
