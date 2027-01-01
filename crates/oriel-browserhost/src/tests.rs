use super::*;
use oriel_core::test_root::TestDir;
use oriel_downloads::Rule;
use std::{os::windows::fs::OpenOptionsExt, time::Duration};

#[test]
fn adopt_is_recognized_but_does_not_forward_an_unknown_browser() {
    let dir = TestDir::new("browser", "adopt");
    let paths = AppPaths::from_local_app_data(dir.path());
    let msg = json!({"v":1,"type":"adopt","browser":"unknown"});
    assert_eq!(dispatch(&paths, &msg).unwrap()["status"], "none");
}

#[test]
fn drag_is_recognized_but_does_not_forward_an_unknown_browser() {
    let dir = TestDir::new("browser", "drag");
    let paths = AppPaths::from_local_app_data(dir.path());
    let msg = json!({"v":1,"type":"drag","browser":"unknown","id":"1"});
    assert_eq!(dispatch(&paths, &msg).unwrap()["status"], "none");
}

#[test]
fn invalid_site_does_not_cancel_other_fields_or_greeting() {
    let mut rules = Rules::default();
    rules
        .add(Rule::new("portal.test", vec![r"D:\one".into()], true).unwrap())
        .unwrap();
    let mut query = json!({"referrer":"portal.test","initial":"","final":"localhost"});
    assert_eq!(source(&rules, &query).unwrap(), Some("portal.test"));
    query["referrer"] = json!("localhost");
    query["initial"] = json!("portal.test");
    assert_eq!(source(&rules, &query).unwrap(), None);
    query["final"] = json!("cdn.test");
    assert_eq!(source(&rules, &query).unwrap(), Some("portal.test"));
    let dir = TestDir::new("browser", "greeting");
    let paths = AppPaths::from_local_app_data(dir.path());
    let mut msg = json!({"v":1,"type":"hello","browser":"edge","version":"1","host":"localhost"});
    assert_eq!(
        dispatch(&paths, &msg).unwrap(),
        json!({"status":"ok","folders":[],"takeover":false,"excluded":[]})
    );
    assert_eq!(status(&paths, "edge").version.as_deref(), Some("1"));
    msg["type"] = json!("choose");
    assert!(dispatch(&paths, &msg).is_err());
}

#[test]
fn breakaway_retries_only_when_denied() {
    for (kind, expected) in [
        (
            io::ErrorKind::PermissionDenied,
            vec![CREATE_BREAKAWAY_FROM_JOB.0, 0],
        ),
        (io::ErrorKind::NotFound, vec![CREATE_BREAKAWAY_FROM_JOB.0]),
    ] {
        let mut flags = Vec::new();
        let result = spawn_main(|flag| {
            flags.push(flag);
            if flag == 0 {
                Ok(())
            } else {
                Err(kind.into())
            }
        });
        assert_eq!(flags, expected);
        assert_eq!(result.is_ok(), kind == io::ErrorKind::PermissionDenied);
    }
}

#[test]
fn writer_waits_for_short_contention() {
    let dir = TestDir::new("browser", "writer");
    let paths = AppPaths::from_local_app_data(dir.path());
    let held = writer(&paths).unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(40));
        drop(held);
    });
    let result = writer(&paths);
    release.join().unwrap();
    assert!(result.is_ok());
}

#[test]
fn done_distinguishes_mismatch_from_busy_and_full() {
    let dir = TestDir::new("browser", "done");
    let paths = AppPaths::from_local_app_data(dir.path());
    let root = paths.data.join("Downloads");
    fs::create_dir_all(&root).unwrap();
    let rules = json!([["portal.test", [root], true]]).to_string();
    fs::write(
        paths.settings(),
        json!({"DownloadRulesEnabled":true,"DownloadRulesJson":rules}).to_string(),
    )
    .unwrap();
    let file = root.join("item");
    fs::write(&file, b"x").unwrap();
    let mut done = json!({"v":1,"browser":"edge","type":"done","path":file,"host":"portal.test","start":browser::now_ms()-1000,"end":browser::now_ms(),"size":1});
    let ask = |msg: &Value| dispatch(&paths, msg).unwrap()["status"].clone();
    assert_eq!(ask(&done), "none");
    fs::write(
        root.join("item:Zone.Identifier"),
        b"[ZoneTransfer]\r\nZoneId=3",
    )
    .unwrap();
    done["size"] = json!(2);
    assert_eq!(ask(&done), "none");
    done["size"] = json!(1);
    let lock = fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&file)
        .unwrap();
    assert_eq!(ask(&done), "refused");
    drop(lock);
    let guard = writer(&paths).unwrap();
    assert_eq!(ask(&done), "refused");
    let query = json!({"v":1,"type":"where","browser":"edge","referrer":"portal.test","initial":"","final":""});
    assert_eq!(ask(&query), "match");
    drop(guard);
    assert_eq!(ask(&done), "received");
    for n in 1..500 {
        fs::write(paths.download_inbox().join(format!("{n}.json")), b"{").unwrap();
    }
    assert_eq!(ask(&done), "refused");
}

#[test]
fn framing_origins_and_untrusted_fields() {
    assert!(allowed(&origin()));
    assert!(!allowed(&format!("{}x", origin())));
    let mut bytes = Vec::new();
    write_message(&mut bytes, &json!({"v":1, "extra":"测试"})).unwrap();
    assert_eq!(read_message(&bytes[..]).unwrap()["extra"], "测试");
    assert!(read_message(&bytes[..bytes.len() - 1]).is_err());
    assert!(read_message(&(4 * 1024 * 1024 + 1u32).to_ne_bytes()[..]).is_err());
    assert!(read_message(&[1, 0, 0, 0, 255][..]).is_err());
    let dir = TestDir::new("browser", "fields");
    let paths = AppPaths::from_local_app_data(dir.path());
    for value in [
        "portal.test/secret",
        "user@portal.test",
        "portal.test:80",
        "--bad",
    ] {
        assert!(dispatch(
            &paths,
            &json!({"v":1,"browser":"edge","type":"choose","host":value})
        )
        .is_err());
    }
    assert_eq!(
        dispatch(&paths, &json!({"v":1,"type":"future"})).unwrap()["status"],
        "unsupported"
    );
}

#[test]
fn native_frame_accepts_exactly_four_mib() {
    const LIMIT: usize = 4 * 1024 * 1024;
    let mut frame = (LIMIT as u32).to_ne_bytes().to_vec();
    frame.push(b'"');
    frame.resize(4 + LIMIT - 1, b'x');
    frame.push(b'"');
    assert_eq!(
        read_raw_message(&frame[..]).expect("4 MiB frame").0.len(),
        LIMIT
    );

    // No body follows. InvalidData proves the length was checked before reading it.
    assert_eq!(
        read_raw_message(&((LIMIT + 1) as u32).to_ne_bytes()[..])
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData,
    );
}

#[test]
fn match_referrer_then_redirect_never_final() {
    let mut rules = Rules::default();
    for site in ["ref.test", "portal.test", "files.test"] {
        rules
            .add(Rule::new(site, vec![r"D:\one".into()], true).unwrap())
            .unwrap();
    }
    let mut msg = json!({"referrer":"ref.test","initial":"portal.test","final":"files.test"});
    assert_eq!(source(&rules, &msg).unwrap(), Some("ref.test"));
    msg["referrer"] = json!("");
    assert_eq!(source(&rules, &msg).unwrap(), Some("portal.test"));
    msg["initial"] = json!("files.test");
    assert_eq!(source(&rules, &msg).unwrap(), None);
    msg["initial"] = json!("portal.test");
    msg["final"] = json!("");
    assert_eq!(source(&rules, &msg).unwrap(), None);
}

#[test]
fn separate_browsers_and_stop_suggesting_after_external_save() {
    let dir = TestDir::new("browser", "default");
    let paths = AppPaths::from_local_app_data(dir.path());
    let root = paths.data.join("Downloads");
    let folder = root.join("one");
    fs::create_dir_all(&folder).unwrap();
    let rules = json!([["portal.test", [folder], true]]).to_string();
    let settings = |enabled| {
        fs::write(
            paths.settings(),
            json!({"DownloadRulesEnabled":enabled,"DownloadRulesJson":rules}).to_string(),
        )
        .unwrap()
    };
    settings(false);
    let mut query = json!({"v":1,"browser":"edge","type":"where","referrer":"portal.test","initial":"","final":""});
    let ask = |q: &Value| dispatch(&paths, q).unwrap();
    assert_eq!(ask(&query)["status"], "none");
    settings(true);
    assert_eq!(ask(&query)["status"], "match");
    assert!(ask(&query)["folder"].is_null());
    let file = root.join("item");
    let start = browser::now_ms() - 1000;
    fs::write(&file, b"x").unwrap();
    fs::write(
        root.join("item:Zone.Identifier"),
        b"[ZoneTransfer]\r\nZoneId=3",
    )
    .unwrap();
    let mut done = json!({"v":1,"browser":"edge","type":"done","path":file,"host":"portal.test","start":start,"end":browser::now_ms(),"size":1});
    let marker = ["Probe4a", "Private"].concat();
    done["unknown"] = json!(marker);
    assert_eq!(ask(&done)["status"], "received");
    for entry in fs::read_dir(paths.download_inbox()).unwrap() {
        let bytes = fs::read_to_string(entry.unwrap().path()).unwrap();
        assert!(!bytes.contains(&marker));
        let row: Value = serde_json::from_str(&bytes).unwrap();
        assert_eq!(row.as_object().unwrap().len(), 6);
    }
    assert!(!fs::read_to_string(paths.browser_link())
        .unwrap()
        .contains(&marker));
    assert!(!paths.logs().exists());
    assert_eq!(ask(&query)["folder"], "one");
    query["browser"] = json!("chrome");
    assert!(ask(&query)["folder"].is_null());
    query["browser"] = json!("edge");
    done["path"] = json!(dir.path().join("other"));
    let _ = ask(&done);
    assert!(ask(&query)["folder"].is_null());
    let hello =
        json!({"type":"hello","v":1,"browser":"chrome","version":"1.0","host":"portal.test"});
    assert_eq!(ask(&hello)["folders"][0], json!(folder));
    let before = paths.browser_link().metadata().unwrap().modified().unwrap();
    assert_eq!(ask(&hello)["status"], "ok");
    assert_eq!(
        paths.browser_link().metadata().unwrap().modified().unwrap(),
        before
    );
}

#[test]
fn takeover_flag_and_raw_forwarding_across_every_message_and_corrupt_settings() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    let dir = TestDir::new("browser", "takeover");
    let paths = AppPaths::from_local_app_data(dir.path());
    fs::create_dir_all(&paths.data).unwrap();
    let pipe_name = format!(r"\\.\pipe\OrielTest.HostForward.{}", std::process::id());
    let exe = std::env::current_exe().unwrap();
    let received_raw = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = received_raw.clone();
    let count = hits.clone();
    let server = pipe::Server::bind(&pipe_name, exe.clone(), move |bytes, _| {
        count.fetch_add(1, Ordering::Relaxed);
        seen.lock().unwrap().push(bytes.to_vec());
        let msg: Value = serde_json::from_slice(bytes).unwrap();
        let reply = match msg["type"].as_str().unwrap() {
            "ready" | "drop" | "cookies" | "kept" | "recent" | "progress" | "act" | "drag" => {
                json!({"status":"ok"})
            }
            "take" => json!({"status":"held"}),
            "adopt" => json!({"status":"adopted"}),
            "confirm" => json!({"status":"taken"}),
            "tasks" | "links" => json!({"status":"ok","tasks":[{"task":9,"state":"working"}]}),
            // The program has already changed what the file still says.
            "exclude" => json!({"status":"ok","excluded":["other.test"]}),
            "enable" => json!({"status":"ok","takeover":true}),
            _ => json!({"status":"unsupported"}),
        };
        serde_json::to_vec(&reply).unwrap()
    })
    .unwrap();

    let call = |raw_str: &str| {
        let val: Value = serde_json::from_str(raw_str).unwrap();
        dispatch_with_pipe(&paths, raw_str.as_bytes(), &val, Some((&pipe_name, &exe))).unwrap()
    };

    // Missing settings.json -> takeover is false; raw JSON formatting is preserved verbatim.
    let spaced_ready = "{ \"v\" : 1 , \"browser\" : \"chrome\" , \"type\" : \"ready\" }";
    let reply = call(spaced_ready);
    assert_eq!(reply, json!({"status":"ok","takeover":false,"excluded":[]}));
    assert_eq!(
        received_raw.lock().unwrap().last().unwrap().as_slice(),
        spaced_ready.as_bytes()
    );

    // Enable DownloadTakeover and verify every message type carries takeover=true.
    fs::write(
        paths.settings(),
        json!({
            "DownloadTakeover":true,
            "DownloadRulesEnabled":false,
            "DownloadTakeoverExcludedJson":"[\"portal.test\"]",
        })
        .to_string(),
    )
    .unwrap();
    for (msg, expected_status) in [
        (
            json!({"v":1,"browser":"edge","type":"hello","version":"1.0"}),
            "ok",
        ),
        (
            json!({"v":1,"browser":"edge","type":"where","referrer":"portal.test","initial":"","final":""}),
            "none",
        ),
        (
            json!({"v":1,"browser":"edge","type":"done","path":r"D:\none","host":"portal.test","start":1,"end":1,"size":1}),
            "none",
        ),
        (json!({"v":1,"browser":"edge","type":"ready"}), "ok"),
        (
            json!({"v":1,"browser":"edge","type":"adopt","task":10}),
            "adopted",
        ),
        (
            json!({"v":1,"browser":"chrome","type":"take","task":9,"url":"https://portal.test/a"}),
            "held",
        ),
        (
            json!({"v":1,"browser":"chrome","type":"confirm","task":9}),
            "taken",
        ),
        (
            json!({"v":1,"browser":"chrome","type":"drop","task":9}),
            "ok",
        ),
        (
            json!({"v":1,"browser":"chrome","type":"tasks","tasks":[9]}),
            "ok",
        ),
        (
            json!({"v":1,"browser":"chrome","type":"cookies","task":9,"cookies":[]}),
            "ok",
        ),
        (
            json!({"v":1,"browser":"chrome","type":"kept","how":"finished","path":r"D:\Atlas.pdf"}),
            "ok",
        ),
        (json!({"v":1,"browser":"chrome","type":"recent"}), "ok"),
        (json!({"v":1,"browser":"chrome","type":"progress"}), "ok"),
        (
            json!({"v":1,"browser":"chrome","type":"act","id":"9","action":"pause"}),
            "ok",
        ),
        (json!({"v":1,"browser":"edge","type":"drag","id":"9"}), "ok"),
        (
            json!({"v":1,"browser":"chrome","type":"links","host":"portal.test","tasks":[9]}),
            "ok",
        ),
        (
            json!({"v":1,"browser":"chrome","type":"exclude","host":"other.test","excluded":true}),
            "ok",
        ),
        (
            json!({"v":1,"browser":"chrome","type":"unknown_future"}),
            "unsupported",
        ),
    ] {
        let raw = serde_json::to_string(&msg).unwrap();
        let out = call(&raw);
        assert_eq!(out["status"], expected_status, "{msg}");
        assert_eq!(out["takeover"], json!(true), "{msg}");
        let sites = if msg["type"] == "exclude" {
            json!(["other.test"])
        } else {
            json!(["portal.test"])
        };
        assert_eq!(out["excluded"], sites, "{msg}");
    }

    // Corrupt settings.json and wrong-typed DownloadTakeover both yield takeover=false.
    for bad in ["{broken json", r#"{"DownloadTakeover":"yes"}"#] {
        fs::write(paths.settings(), bad).unwrap();
        let reply = call(spaced_ready);
        assert_eq!(
            (&reply["takeover"], &reply["excluded"]),
            (&json!(false), &json!([]))
        );
        let enable = r#"{"v":1,"browser":"chrome","type":"enable"}"#;
        assert_eq!(
            call(enable)["takeover"],
            json!(true),
            "the program has just changed it"
        );
        assert_eq!(
            dispatch(
                &paths,
                &json!({"v":1,"browser":"edge","type":"hello","version":"1.0"})
            )
            .unwrap()["takeover"],
            json!(false)
        );
    }

    // Unreadable reply from server falls back to {"status":"none"}.
    drop(server);
    let bad_pipe = format!(r"\\.\pipe\OrielTest.HostBadReply.{}", std::process::id());
    let _bad_server =
        pipe::Server::bind(&bad_pipe, exe.clone(), |_, _| b"not-json".to_vec()).unwrap();
    let val: Value = serde_json::from_str(spaced_ready).unwrap();
    let fallback = dispatch_with_pipe(
        &paths,
        spaced_ready.as_bytes(),
        &val,
        Some((&bad_pipe, &exe)),
    )
    .unwrap();
    assert_eq!(fallback["status"], "none");
    assert_eq!(fallback["takeover"], false);
}
