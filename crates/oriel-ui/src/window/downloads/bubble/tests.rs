use super::*;
use oriel_core::language::Lang;
use oriel_downloader::Failure;

const FAILED: Phase = Phase::Failed(Failure::Network);

#[test]
fn only_a_completed_download_with_no_copy_pending_offers_a_drag_path() {
    let dir = oriel_core::test_root::TestDir::new("downloads", "bubble-drag");
    let path = dir.path().join("Atlas.pdf");
    let mut item = Row {
        folder: dir.path().into(),
        ..row(1, Phase::Complete)
    };
    assert_eq!(drag_file(&item, &[]), Some(path.clone()));
    let list = look(&Mutex::new(Watch::new()), &[item.clone()]);
    assert_eq!(list["rows"][0]["drag"], Value::Null);
    assert_eq!(list["rows"][0]["gone"], true);
    std::fs::write(&path, b"download").unwrap();
    for phase in [
        Phase::Queued,
        Phase::Downloading,
        Phase::HandedOff {
            likely_complete: true,
        },
        Phase::Paused,
        Phase::RetryAt(1),
        Phase::WaitingForBrowser,
        FAILED,
        Phase::Cancelling,
    ] {
        item.phase = phase;
        assert_eq!(drag_file(&item, &[]), None, "{phase:?}");
    }
    item.phase = Phase::Complete;
    item.pending_copy = true;
    assert_eq!(drag_file(&item, &[]), None);
    item.pending_copy = false;
    assert_eq!(drag_file(&item, &[]), Some(path));
    let list = look(&Mutex::new(Watch::new()), &[item]);
    assert_eq!(list["rows"][0]["drag"], true);
}

fn row(id: u64, phase: Phase) -> Row {
    Row::sample(id, phase)
}

fn strings() -> &'static Strings {
    crate::strings::for_language(Lang::ZhHans)
}

fn ids(rows: &[Row]) -> Vec<u64> {
    newest_first(rows).iter().map(|row| row.id).collect()
}

fn news(watch: &Mutex<Watch>, rows: &[Row]) -> Value {
    progress(watch, rows.to_vec())["news"].clone()
}

fn look(watch: &Mutex<Watch>, rows: &[Row]) -> Value {
    recent(watch, rows.to_vec(), strings(), Instant::now())
}

#[test]
fn the_newest_come_first_and_old_ones_only_while_they_go_on() {
    let mut rows = vec![row(1, Phase::Downloading), row(2, FAILED)];
    rows.extend((3..=22).map(|id| row(id, Phase::Complete)));
    rows.push(row(23, Phase::Paused));

    let mut expected = vec![23];
    expected.extend((5..=22).rev());
    expected.push(1);
    assert_eq!(expected.len(), MOST_ROWS);
    assert_eq!(ids(&rows), expected);
}

#[test]
fn a_cancelled_download_is_not_listed() {
    let watch = Mutex::new(Watch::new());
    let rows = [row(1, Phase::Cancelling), row(2, Phase::Downloading)];
    let list = look(&watch, &rows);
    let listed = list["rows"].as_array().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], "2");
}

#[test]
fn a_row_says_everything_that_the_extension_draws() {
    let shown = describe(&row(u64::MAX, Phase::Downloading), false, false, strings());
    assert_eq!(
        shown,
        json!({
            "id": "18446744073709551615",
            "name": "Atlas.pdf",
            "text": "100 B / 500 B · 10 B/s · 剩余 40 秒",
            "tone": "plain",
            "size": null,
            "bar": 0.2_f32,
            "buttons": [
                {"action": "pause", "label": strings().panel_pause(), "icon": "\u{e769}"},
                {"action": "cancel", "label": strings().panel_cancel(), "icon": "\u{e711}"},
            ],
        })
    );

    let failed = describe(&row(1, FAILED), false, false, strings());
    assert_eq!(failed["tone"], "bad");
    assert_eq!(failed["buttons"][0]["icon"], Value::Null, "it has text");

    let missing = describe(&row(1, Phase::Complete), true, false, strings());
    assert_eq!(missing["text"], "找不到这个文件");
    assert_eq!(missing["gone"], true);
    assert_eq!(missing["buttons"], json!([]));
}

#[test]
fn only_a_file_that_should_be_there_can_be_missing() {
    let dir = oriel_core::test_root::TestDir::new("downloads", "bubble-missing");
    let in_folder = |phase| Row {
        folder: dir.path().into(),
        ..row(1, phase)
    };
    let missing =
        |row: &Row| describe_row(row, &[], strings(), |path| fs::metadata(path))["gone"] == true;
    assert!(missing(&in_folder(Phase::Complete)));
    assert!(!missing(&in_folder(Phase::Downloading)));
    let copying = Row {
        pending_copy: true,
        ..in_folder(Phase::Complete)
    };
    assert!(!missing(&copying));
    std::fs::write(dir.path().join("Atlas.pdf"), b"1").unwrap();
    assert!(!missing(&in_folder(Phase::Complete)));
}

#[test]
fn a_network_download_is_listed_as_draggable_without_reading_its_metadata() {
    let item = Row {
        folder: PathBuf::from(r"\\server\share\downloads"),
        ..row(1, Phase::Complete)
    };
    let shown = describe_row(&item, &[], strings(), |_| panic!("network metadata read"));
    assert_eq!(shown["drag"], true);
    assert_eq!(shown["gone"], Value::Null);
}

#[test]
fn a_download_moved_to_a_network_share_uses_the_rule_destination() {
    let item = Row {
        folder: PathBuf::from(r"D:\Downloads"),
        ..row(1, Phase::Complete)
    };
    let folder = PathBuf::from(r"\\server\share\rule");
    let path = folder.join(&item.name);
    let mut tasks = [oriel_downloads::Snapshot {
        id: oriel_downloads::FileId {
            volume: 1,
            number: [2; 16],
        },
        name: item.name.clone().into(),
        original: item.folder.join(&item.name),
        size: item.bytes,
        targets: vec![oriel_downloads::Destination {
            folder,
            phase: oriel_downloads::Phase::Done,
            issue: None,
            path: Some(path.clone()),
            marked: None,
            bytes: item.bytes,
            sampled: Instant::now(),
        }],
        moved: true,
        retained: None,
        restore: None,
        finished: true,
    }];
    assert_eq!(file_of(&item, &tasks), path);
    let shown = describe_row(&item, &tasks, strings(), |_| {
        panic!("network metadata read")
    });
    assert_eq!(shown["drag"], true);
    assert_eq!(shown["gone"], Value::Null);

    tasks[0].finished = false;
    let shown = describe_row(&item, &tasks, strings(), |_| {
        panic!("network metadata read")
    });
    assert_eq!(shown["drag"], Value::Null);
    assert_eq!(shown["gone"], Value::Null);
}

#[test]
fn a_missing_local_download_is_listed_without_drag_after_one_metadata_read() {
    let item = Row {
        folder: PathBuf::from(r"D:\Downloads"),
        ..row(1, Phase::Complete)
    };
    let mut reads = 0;
    let shown = describe_row(&item, &[], strings(), |path| {
        assert_eq!(path, item.folder.join(&item.name));
        reads += 1;
        Err(io::ErrorKind::NotFound.into())
    });
    assert_eq!(reads, 1);
    assert_eq!(shown["drag"], Value::Null);
    assert_eq!(shown["gone"], true);
    assert_eq!(shown["text"], presentation::file_missing(strings()));
}

#[test]
fn the_icon_tells_how_a_download_ended_until_the_user_looks() {
    let watch = Mutex::new(Watch::new());
    let mut rows = vec![row(1, Phase::Downloading), row(2, Phase::Downloading)];
    look(&watch, &rows);
    assert_eq!(news(&watch, &rows), Value::Null);

    rows[0].phase = Phase::Complete;
    assert_eq!(news(&watch, &rows), "done");
    rows[1].phase = FAILED;
    assert_eq!(news(&watch, &rows), "failed");
    assert_eq!(news(&watch, &rows), "failed", "asking is not looking");

    look(&watch, &rows);
    assert_eq!(news(&watch, &rows), Value::Null);

    // Tried again, it fails again.
    rows[1].phase = Phase::Downloading;
    look(&watch, &rows);
    rows[1].phase = FAILED;
    assert_eq!(news(&watch, &rows), "failed");
}

#[test]
fn what_ended_before_the_program_started_is_no_news() {
    let watch = Mutex::new(Watch::new());
    let old = |phase| Row {
        from_last_run: true,
        ..row(1, phase)
    };
    assert_eq!(news(&watch, &[old(Phase::Complete)]), Value::Null);
    assert_eq!(news(&watch, &[old(FAILED)]), Value::Null);
    assert_eq!(news(&watch, &[row(1, Phase::Complete)]), "done");
}

#[test]
fn the_icon_counts_what_goes_on_and_knows_when_to_ask_again() {
    let watch = Mutex::new(Watch::new());
    let ask = |rows: &[Row]| {
        let reply = progress(&watch, rows.to_vec());
        (reply["working"].as_u64().unwrap(), reply["next"].as_u64())
    };
    let left = |bytes| Row {
        bytes: 0,
        total: Some(bytes),
        ..row(1, Phase::Downloading)
    };
    assert_eq!(ask(&[]), (0, None));
    assert_eq!(ask(&[row(1, Phase::Paused), row(2, FAILED)]), (0, None));
    // Ten bytes come every second.
    assert_eq!(ask(&[left(70)]), (1, Some(7000)));
    assert_eq!(ask(&[left(1)]), (1, Some(1000)));
    assert_eq!(ask(&[left(u64::MAX)]), (1, Some(20_000)));
    assert_eq!(ask(&[left(100), left(30)]), (2, Some(3000)));
    assert_eq!(
        ask(&[Row {
            speed: 0.,
            ..left(70)
        }]),
        (1, Some(5000))
    );
    assert_eq!(ask(&[row(1, Phase::Queued)]).0, 1);
    let unknown_end = Row {
        total: None,
        ..row(1, Phase::Downloading)
    };
    assert_eq!(ask(&[unknown_end]), (1, Some(5000)));
}

#[test]
fn the_program_stays_until_the_extension_must_have_asked() {
    let start = Instant::now();
    let after = |seconds| start + Duration::from_secs(seconds);
    let mut linger = Linger::default();
    assert!(!linger.stays(start, false, false), "nothing was downloaded");
    assert!(linger.stays(after(10), true, false));
    assert!(linger.stays(after(34), false, false));
    assert!(LINGER > LONGEST_WAIT);
    assert!(!linger.stays(after(35), false, false));
    assert!(linger.stays(after(36), false, true), "the bubble is open");
}

#[test]
fn a_bubble_that_asks_no_more_is_closed() {
    let watch = Mutex::new(Watch::new());
    let start = Instant::now();
    let is_open = |seconds| {
        let now = start + Duration::from_secs(seconds);
        watch.lock().unwrap().is_bubble_open(now)
    };
    assert!(!is_open(0));
    recent(&watch, Vec::new(), strings(), start);
    assert!(is_open(2));
    assert!(!is_open(3));
}
