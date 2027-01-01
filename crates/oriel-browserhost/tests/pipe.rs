#![cfg(not(feature = "release"))]
use oriel_core::{paths::AppPaths, test_root::TestDir};
use serde_json::{json, Value};
use std::{
    fs,
    io::{Read, Write},
    process::{Command, Stdio},
    time::Instant,
};

#[test]
fn native_pipe() {
    let dir = TestDir::new("browser", "pipe");
    let paths = AppPaths::from_local_app_data(dir.path());
    fs::create_dir_all(&paths.data).unwrap();
    let rules = json!([["portal.test", [paths.data.join("Downloads")], true]]).to_string();
    fs::write(
        paths.settings(),
        json!({"DownloadRulesEnabled":true,"DownloadRulesJson":rules}).to_string(),
    )
    .unwrap();
    let bytes=serde_json::to_vec(&json!({"type":"where","v":1,"browser":"chrome","initial":"portal.test","final":"cdn.test","referrer":""})).unwrap();
    let mut times = Vec::new();
    let mut command = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev-BrowserHost"));
    command
        .env("LOCALAPPDATA", dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.arg(oriel_browserhost::origin());
    for _ in 0..if cfg!(debug_assertions) { 1 } else { 50 } {
        let start = Instant::now();
        let mut child = command.spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        input
            .write_all(&(bytes.len() as u32).to_ne_bytes())
            .unwrap();
        input.write_all(&bytes).unwrap();
        let mut out = child.stdout.take().unwrap();
        let mut len = [0; 4];
        out.read_exact(&mut len).unwrap();
        let n = u32::from_ne_bytes(len);
        assert!(n <= 1024 * 1024);
        let mut reply = vec![0; n as usize];
        out.read_exact(&mut reply).unwrap();
        times.push(start.elapsed().as_secs_f64() * 1000.);
        drop(input);
        assert_eq!(
            serde_json::from_slice::<Value>(&reply).unwrap()["status"],
            "match"
        );
        assert!(child.wait().unwrap().success());
        assert_eq!(out.read(&mut len).unwrap(), 0);
    }
    times.sort_by(f64::total_cmp);
    println!(
        "samples={} median_ms={:.3}",
        times.len(),
        (times[(times.len() - 1) / 2] + times[times.len() / 2]) / 2.
    );
}

#[test]
fn unrunning_app_answers_none_under_one_second_without_starting_or_writing() {
    let dir = TestDir::new("browser", "no_app");
    let paths = AppPaths::from_local_app_data(dir.path());
    let run_host = |payload: &Value| -> (Value, f64) {
        let bytes = serde_json::to_vec(payload).unwrap();
        let start = Instant::now();
        let mut child = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev-BrowserHost"))
            .env("LOCALAPPDATA", dir.path())
            .env("ORIEL_INSTANCE_SCOPE", "noapp-8b-test")
            .arg(oriel_browserhost::origin())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        {
            let mut input = child.stdin.take().unwrap();
            input
                .write_all(&(bytes.len() as u32).to_ne_bytes())
                .unwrap();
            input.write_all(&bytes).unwrap();
        }
        let mut out = child.stdout.take().unwrap();
        let mut len = [0; 4];
        out.read_exact(&mut len).unwrap();
        let n = u32::from_ne_bytes(len);
        let mut reply = vec![0; n as usize];
        out.read_exact(&mut reply).unwrap();
        let elapsed = start.elapsed().as_secs_f64();
        assert!(child.wait().unwrap().success());
        (serde_json::from_slice(&reply).unwrap(), elapsed)
    };

    for msg in [
        json!({"v":1,"browser":"chrome","type":"ready"}),
        json!({
            "v":1,
            "browser":"edge",
            "type":"take",
            "task":42,
            "url":"https://portal.test/private?token=canary8b",
            "cookies":[{
                "name":"sid_8b",
                "value":"secret_8b",
                "domain":"portal.test",
                "hostOnly":true,
                "path":"/",
                "secure":true
            }]
        }),
    ] {
        let (reply, secs) = run_host(&msg);
        assert!(secs < 1.0, "took {secs:.3}s");
        assert_eq!(reply["status"], "none");
        assert_eq!(reply["takeover"], false);
        assert_eq!(reply["v"], 1);
    }
    assert!(!paths.data.exists(), "must not create data dir or files");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

    // Invalid choose requests still get a takeover flag without launching the app.
    fs::create_dir_all(&paths.data).unwrap();
    fs::write(paths.settings(), r#"{"DownloadTakeover":true}"#).unwrap();
    let (reply, _) = run_host(&json!({"v":1,"browser":"chrome","type":"choose","host":""}));
    assert_eq!(reply["status"], "error");
    assert_eq!(reply["takeover"], true);
}
