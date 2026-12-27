//! Isolated Dev UI, auto-check, and pending-update integration tests.
//! All network traffic stays on 127.0.0.1; no real system dialogs or installers run.
#![cfg(not(feature = "release"))]

#[allow(dead_code)]
#[path = "../../oriel-ui/src/window/uia/client_test.rs"]
mod client;
#[path = "support/m99.rs"]
mod m99;
#[path = "support/update_server.rs"]
mod update_server;

use m99::{count, number, object, Run};
use oriel_core::{
    build_info,
    json::{self, json, Value},
    paths::AppPaths,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use update_server::{LocalUpdateServer, Reply};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct UpdateFixture {
    root: PathBuf,
    folder: PathBuf,
    paths: AppPaths,
}

impl UpdateFixture {
    fn new(extra_settings: Value) -> Self {
        let parent = std::env::var_os("ORIEL_TEST_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| oriel_core::test_root::runs("m10-4/ui-tests"));
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "u-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let folder = root.join("folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("sample.txt"), b"m10-4").unwrap();
        let paths = AppPaths::from_local_app_data(&root);
        fs::create_dir(&paths.data).unwrap();
        let mut settings = json!({
            "version": 1,
            "Language": "en",
            "Theme": "light",
            "MinimizeToTray": false,
            "RestoreTabsOnStartup": false,
            "PersistentIndexEnabled": false,
            "ShowGitIntegration": false,
            "DefaultPreviewEnabled": false,
            "showThumbnails": false
        });
        if let (Some(dst), Some(src)) = (settings.as_object_mut(), extra_settings.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        fs::write(paths.settings(), settings.to_string()).unwrap();
        Self {
            root,
            folder,
            paths,
        }
    }

    fn start(&self, ops: &str, envs: &[(&str, &str)]) -> Run {
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let scope = format!("m104-{:x}-{serial:x}", std::process::id());
        assert!(oriel_core::identity::valid_scope(&scope));
        let output = self.root.join(format!("events-{serial}.jsonl"));
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"));
        cmd.env("LOCALAPPDATA", &self.root)
            .env("USERPROFILE", &self.root)
            .env("ORIEL_INSTANCE_SCOPE", &scope)
            .env("ORIEL_INDEX_ROOTS", &self.folder)
            .env("ORIEL_NO_ONBOARDING", "1")
            .env_remove("ORIEL_TEST_UPDATE_URL")
            .env_remove("ORIEL_TEST_UPDATE_SIGNERS")
            .env_remove("ORIEL_TEST_UPDATE_INSTALL_DIR")
            .env_remove("ORIEL_TEST_UPDATE_AUTOCONFIRM")
            .env_remove("ORIEL_TEST_UPDATE_LAUNCH_STUB")
            .env_remove("ORIEL_TEST_UPDATE_LAUNCH_EXE")
            .env_remove("ORIEL_TEST_UPDATE_INSTALLER_ARGS")
            .env_remove("ORIEL_TEST_UPDATE_FIRST_DELAY_MS")
            .env_remove("ORIEL_TEST_UPDATE_INTERVAL_MS")
            .arg("--new-instance")
            .arg(&self.folder)
            .arg("--out")
            .arg(&output)
            .arg("--test-hook")
            .arg(format!("ops=sys:hc:0+{ops}"))
            .args(["--exit-after-ms", "90000"])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let child = cmd.spawn().unwrap();
        let mut run = Run {
            child,
            output,
            paths: self.paths.clone(),
        };
        run.wait(|e| count(e, "first_frame") > 0 && count(e, "crash_check") > 0);
        run
    }
}

impl Drop for UpdateFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    // Pure SHA-256 test helper (FIPS 180-4) so oriel-app tests need no extra crate dependency.
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (bytes.len() as u64) * 8;
    let mut msg = bytes.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    h.iter().map(|v| format!("{v:08x}")).collect()
}

fn next_version() -> String {
    let (major_minor, patch) = build_info::VERSION.rsplit_once('.').unwrap();
    let next_patch = patch.parse::<u16>().unwrap().checked_add(1).unwrap();
    format!("{major_minor}.{next_patch}")
}

fn installer_name(version: &str) -> String {
    format!("OrielFolderDev-{version}-x64-Setup.exe")
}

fn manifest_bytes(url: &str, version: &str, size: u64, sha: &str) -> Vec<u8> {
    json!({
        "schema": 1,
        "version": version,
        "released": "2027-01-10",
        "notes": {
            "en": format!("Release notes for {version}"),
            "zh-Hans": format!("版本 {version} 更新内容")
        },
        "installer": {
            "url": url,
            "size": size,
            "sha256": sha
        }
    })
    .to_string()
    .into_bytes()
}

fn control_ids(state: &Value) -> Vec<String> {
    object(state, "control_details")
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn about_dev_unconfigured_shows_notice_without_networking() {
    let f = UpdateFixture::new(json!({"UpdateAutoCheck": false}));
    let mut run = f.start("settings:open:about", &[]);
    run.wait(|e| count(e, "about_icon") == 1 && count(e, "update_pending_none") == 1);

    let state = run.state();
    let about = object(&state, "about");
    assert_eq!(about["update"]["state"], "dev_unconfigured");
    let details = object(&state, "control_details");
    let check = details
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "about.update.check")
        .unwrap();
    assert_eq!(check["enabled"], false);
    assert_eq!(count(&run.events(), "update_check_begin"), 0);
    run.close();
}

#[test]
fn about_up_to_date_and_available_from_build_has_download_without_install_button() {
    let srv = LocalUpdateServer::start();
    let payload = b"dev-installer-payload-from-build".to_vec();
    let sha = sha256_hex(&payload);
    srv.set_default(
        "/setup.exe",
        Reply::Ok {
            body: payload.clone(),
            content_type: "application/octet-stream",
        },
    );
    // First check returns the current version, then the next patch.
    let next = next_version();
    srv.push_once(
        "/update.json",
        Reply::Ok {
            body: manifest_bytes(
                &srv.url("/setup.exe"),
                build_info::VERSION,
                payload.len() as u64,
                &sha,
            ),
            content_type: "application/json",
        },
    );
    srv.set_default(
        "/update.json",
        Reply::Ok {
            body: manifest_bytes(&srv.url("/setup.exe"), &next, payload.len() as u64, &sha),
            content_type: "application/json",
        },
    );

    let f = UpdateFixture::new(json!({"UpdateAutoCheck": false}));
    let url = srv.url("/update.json");
    let mut run = f.start(
        "settings:open:about",
        &[
            ("ORIEL_TEST_UPDATE_URL", &url),
            // Explicit non-matching dir guarantees running from build\ is treated as not installed.
            (
                "ORIEL_TEST_UPDATE_INSTALL_DIR",
                r"D:\project\Orielfolder\oriel-tests\runs\cargo\m10-4\not-installed-dir",
            ),
        ],
    );
    run.wait(|e| count(e, "about_icon") == 1);
    // Opening About must NOT hit the network automatically.
    assert_eq!(srv.total_hits(), 0);

    // 1. Check -> up to date
    run.hook("settings:click:about.update.check");
    run.wait(|e| count(e, "update_check_ok") == 1);
    let st = run.state();
    assert_eq!(object(&st, "about")["update"]["state"], "up_to_date");

    // 2. Check again -> update available, NO install button, ONLY Download button
    run.hook("settings:click:about.update.check");
    run.wait(|e| count(e, "update_check_ok") == 2);
    let st = run.state();
    let upd = &object(&st, "about")["update"];
    assert_eq!(upd["state"], "available");
    assert_eq!(upd["version"], next);
    assert_eq!(upd["can_install"], false);
    let ids = control_ids(&st);
    assert!(ids.contains(&"about.update.download".to_owned()), "{ids:?}");
    assert!(
        !ids.contains(&"about.update.downloadInstall".to_owned()),
        "build\\ copy must not show install button: {ids:?}"
    );

    // 3. Click Download -> saves to updates\ and exposes Open containing folder
    run.hook("settings:click:about.update.download");
    run.wait(|e| count(e, "update_download_ok") == 1);
    let st = run.state();
    assert_eq!(object(&st, "about")["update"]["state"], "downloaded");
    let ids = control_ids(&st);
    assert!(
        ids.contains(&"about.update.openFolder".to_owned()),
        "{ids:?}"
    );
    assert!(f.paths.updates().join(installer_name(&next)).is_file());

    run.close();
}

#[test]
fn about_check_failure_and_download_interruption_retry_to_installed_stub_launch() {
    let srv = LocalUpdateServer::start();
    let payload: Vec<u8> = (0..16384).map(|i| (i % 239) as u8).collect();
    let sha = sha256_hex(&payload);

    // Check 1 -> HTTP 500; Check 2 -> valid update manifest
    let next = next_version();
    let installer = installer_name(&next);
    srv.push_once("/update.json", Reply::Status(500));
    srv.set_default(
        "/update.json",
        Reply::Ok {
            body: manifest_bytes(&srv.url("/setup.exe"), &next, payload.len() as u64, &sha),
            content_type: "application/json",
        },
    );
    // Download 1 -> drop midway; Download 2 -> full payload
    srv.push_once(
        "/setup.exe",
        Reply::DropMidway {
            partial: payload[..4096].to_vec(),
            declared_len: payload.len() as u64,
        },
    );
    srv.set_default(
        "/setup.exe",
        Reply::Ok {
            body: payload.clone(),
            content_type: "application/octet-stream",
        },
    );

    let f = UpdateFixture::new(json!({"UpdateAutoCheck": false}));
    let url = srv.url("/update.json");
    let stub = f.root.join("launch-stub.txt");
    let stub_str = stub.to_string_lossy().into_owned();
    let mut run = f.start(
        "settings:open:about",
        &[
            ("ORIEL_TEST_UPDATE_URL", &url),
            ("ORIEL_TEST_UPDATE_INSTALL_DIR", "SELF"),
            ("ORIEL_TEST_UPDATE_AUTOCONFIRM", "1"),
            ("ORIEL_TEST_UPDATE_LAUNCH_STUB", &stub_str),
        ],
    );
    run.wait(|e| count(e, "about_icon") == 1);

    // 1. First check fails with 500 -> shows Retry
    run.hook("settings:click:about.update.check");
    run.wait(|e| count(e, "update_check_fail") == 1);
    let st = run.state();
    assert_eq!(object(&st, "about")["update"]["state"], "check_failed");
    assert!(control_ids(&st).contains(&"about.update.retry".to_owned()));

    // 2. Click Retry -> succeeds, shows Download and install
    run.hook("settings:click:about.update.retry");
    run.wait(|e| count(e, "update_check_ok") == 1);
    let st = run.state();
    assert_eq!(object(&st, "about")["update"]["state"], "available");
    assert_eq!(object(&st, "about")["update"]["can_install"], true);
    assert!(control_ids(&st).contains(&"about.update.downloadInstall".to_owned()));

    // 3. Click Download and install -> first download drops midway -> clean updates\, shows Retry
    run.hook("settings:click:about.update.downloadInstall");
    run.wait(|e| count(e, "update_verify_fail") + count(e, "update_download_fail") == 1);
    let st = run.state();
    let state_name = object(&st, "about")["update"]["state"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        state_name == "download_failed" || state_name == "verify_failed",
        "{state_name}"
    );
    assert!(!f.paths.updates().join(format!("{installer}.part")).exists());

    // 4. Click Retry -> downloads, verifies, auto-confirms, writes pending.json + launch stub!
    run.hook("settings:click:about.update.retry");
    run.wait(|e| count(e, "update_launch") == 1);

    let cmdline = fs::read_to_string(&stub).unwrap();
    for required in [
        installer.as_str(),
        "/VERYSILENT",
        "/SUPPRESSMSGBOXES",
        "/NORESTART",
        "/SP-",
        "/CLOSEAPP",
        "/UPDATE",
        "/LOG=",
        &format!("install-{next}.log"),
    ] {
        assert!(
            cmdline.contains(required),
            "missing {required} in {cmdline}"
        );
    }

    let pending: Value =
        json::from_slice(&fs::read(f.paths.updates().join("pending.json")).unwrap()).unwrap();
    assert_eq!(pending["from"], build_info::VERSION);
    assert_eq!(pending["to"], next);
    assert_eq!(pending["installer"], installer);
    assert_eq!(pending["sha256"], sha);
    assert_eq!(pending["size"], payload.len() as u64);

    run.close();
}

fn invoke_notice(client: &client::Client, text: &str, action: &str) {
    use windows::Win32::UI::Accessibility::{UIA_ButtonControlTypeId, UIA_TextControlTypeId};
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(toast) = client.find(&client.root(), UIA_TextControlTypeId, Some(text)) {
            if let Ok(button) = client.find(&toast, UIA_ButtonControlTypeId, Some(action)) {
                button.invoke().unwrap();
                return;
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "missing toast action {action}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn update_notice_downloads_once_and_waits_for_confirmation() {
    check_update_notice(false);
}

#[test]
fn closing_settings_during_download_offers_install_without_launching() {
    check_update_notice(true);
}

fn check_update_notice(close_settings: bool) {
    use std::sync::{atomic::AtomicBool, Arc};
    let server = LocalUpdateServer::start();
    let next = next_version();
    let body = b"not an executable".to_vec();
    let release = Arc::new(AtomicBool::new(false));
    server.set_default(
        "/update.json",
        Reply::Ok {
            body: manifest_bytes(
                &server.url("/setup.exe"),
                &next,
                body.len() as u64,
                &sha256_hex(&body),
            ),
            content_type: "application/json",
        },
    );
    server.set_default(
        "/setup.exe",
        Reply::Held {
            body,
            release: release.clone(),
        },
    );
    let fixture =
        UpdateFixture::new(json!({"UpdateAutoCheck": true, "UpdateNotifiedVersion": next.clone()}));
    let stub = fixture.root.join("stub.txt");
    let mut run = fixture.start(
        "uia:state",
        &[
            ("ORIEL_TEST_UPDATE_URL", &server.url("/update.json")),
            ("ORIEL_TEST_UPDATE_INSTALL_DIR", "SELF"),
            ("ORIEL_TEST_UPDATE_FIRST_DELAY_MS", "150"),
            ("ORIEL_TEST_UPDATE_LAUNCH_STUB", stub.to_str().unwrap()),
        ],
    );
    let client = client::Client::new(run.hwnd().0 as isize, run.child.id()).unwrap();
    run.wait(|e| count(e, "update_toast") == 1);
    assert_eq!(server.hits_for("/setup.exe"), 0);
    invoke_notice(&client, &format!("Version {next} is available."), "Update");
    run.wait(|e| count(e, "about_icon") == 1 && server.hits_for("/setup.exe") == 1);
    assert_eq!(
        object(&run.state(), "about")["update"]["state"],
        "downloading"
    );
    if close_settings {
        run.hook("settings:close");
        run.wait(|e| count(e, "settings_window_closed") == 1);
    }
    release.store(true, Ordering::Release);
    if close_settings {
        let events = run.wait(|e| count(e, "update_toast") == 2);
        assert_eq!(count(&events, "update_confirm_shown"), 0);
        invoke_notice(
            &client,
            &format!("Version {next} has been downloaded."),
            "Install",
        );
    }
    let events = run.wait(|e| {
        count(e, "update_confirm_shown") == 1
            && count(e, "about_icon") == if close_settings { 2 } else { 1 }
    });
    assert_eq!(count(&events, "update_launch"), 0);
    assert_eq!(count(&events, "update_balloon"), 0);
    assert_eq!(server.hits_for("/setup.exe"), 1);
    assert!(control_ids(&run.state()).contains(&"about.update.confirm".to_owned()));
    assert!(!stub.exists());
    drop(client);
    run.close();
}

#[test]
fn auto_check_respects_toggle_interval_and_notifies_once_per_version() {
    let next = next_version();
    let srv = LocalUpdateServer::start();
    let payload = b"auto-check-payload".to_vec();
    let sha = sha256_hex(&payload);
    srv.set_default(
        "/update.json",
        Reply::Ok {
            body: manifest_bytes(&srv.url("/setup.exe"), &next, payload.len() as u64, &sha),
            content_type: "application/json",
        },
    );
    let url = srv.url("/update.json");

    // A. Auto-check enabled with short delay + interval:
    //    checks at least twice across interval, writes UpdateLastCheck, notifies ONLY ONCE per version.
    {
        let f = UpdateFixture::new(json!({"UpdateAutoCheck": true}));
        let mut run = f.start(
            "settings:open:about",
            &[
                ("ORIEL_TEST_UPDATE_URL", &url),
                ("ORIEL_TEST_UPDATE_FIRST_DELAY_MS", "80"),
                ("ORIEL_TEST_UPDATE_INTERVAL_MS", "350"),
            ],
        );
        let events = run.wait(|e| count(e, "about_icon") == 1 && count(e, "update_check_ok") >= 2);
        assert_eq!(
            count(&events, "update_notify"),
            1,
            "same version must notify only once"
        );
        let mut st = run.state();
        for _ in 0..20 {
            if object(&st, "about")["update"]["state"] == "available" {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
            st = run.state();
        }
        assert_eq!(object(&st, "about")["update"]["state"], "available");
        assert_eq!(object(&st, "about")["update"]["version"], next);
        run.close();
        let saved: Value = json::from_slice(&fs::read(f.paths.settings()).unwrap()).unwrap();
        assert!(saved["UpdateLastCheck"].as_i64().unwrap_or(0) > 0);
        assert_eq!(saved["UpdateNotifiedVersion"], next);
    }

    // B. Recent UpdateLastCheck within interval -> skips check without hitting network.
    {
        let hits_before = srv.hits_for("/update.json");
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let f = UpdateFixture::new(json!({
            "UpdateAutoCheck": true,
            "UpdateLastCheck": now_ms
        }));
        let mut run = f.start(
            "settings:open:about",
            &[
                ("ORIEL_TEST_UPDATE_URL", &url),
                ("ORIEL_TEST_UPDATE_FIRST_DELAY_MS", "60"),
                ("ORIEL_TEST_UPDATE_INTERVAL_MS", "60000"),
            ],
        );
        run.wait(|e| {
            e.iter()
                .any(|ev| ev["event"] == "update_auto_skip" && ev["reason"] == "interval")
        });
        assert_eq!(srv.hits_for("/update.json"), hits_before);
        run.close();
    }

    // C. UpdateAutoCheck disabled -> skips check without hitting network.
    {
        let hits_before = srv.hits_for("/update.json");
        let f = UpdateFixture::new(json!({"UpdateAutoCheck": false}));
        let mut run = f.start(
            "settings:open:about",
            &[
                ("ORIEL_TEST_UPDATE_URL", &url),
                ("ORIEL_TEST_UPDATE_FIRST_DELAY_MS", "60"),
                ("ORIEL_TEST_UPDATE_INTERVAL_MS", "60000"),
            ],
        );
        run.wait(|e| {
            e.iter()
                .any(|ev| ev["event"] == "update_auto_skip" && ev["reason"] == "disabled")
        });
        assert_eq!(srv.hits_for("/update.json"), hits_before);
        run.close();
    }
}

#[test]
fn pending_marker_cleans_up_on_match_and_shows_incomplete_on_mismatch() {
    // 1. Version matches current -> cleans up pending.json & installer strictly after first_frame.
    {
        let f = UpdateFixture::new(json!({"UpdateAutoCheck": false}));
        fs::create_dir_all(f.paths.updates()).unwrap();
        let installer_name = installer_name(build_info::VERSION);
        fs::write(f.paths.updates().join(&installer_name), b"old-setup").unwrap();
        fs::write(
            f.paths.updates().join("pending.json"),
            json!({
                "from": "1.9.9",
                "to": build_info::VERSION,
                "installer": installer_name,
                "sha256": "0".repeat(64),
                "size": 9,
                "started_at": 1700000000,
                "log": f.paths.updates().join("install.log").to_string_lossy()
            })
            .to_string(),
        )
        .unwrap();

        let mut run = f.start("settings:open:about", &[]);
        let events = run.wait(|e| count(e, "update_pending_done") == 1);
        let frame = events.iter().find(|e| e["event"] == "first_frame").unwrap();
        let done = events
            .iter()
            .find(|e| e["event"] == "update_pending_done")
            .unwrap();
        assert!(
            number(done, "t_ms") >= number(frame, "t_ms"),
            "pending check must run after first_frame"
        );
        assert!(!f.paths.updates().join("pending.json").exists());
        assert!(!f.paths.updates().join(&installer_name).exists());
        run.close();
    }

    // 2. Version mismatch -> About page shows pending_incomplete + Retry button + log path.
    {
        let f = UpdateFixture::new(json!({"UpdateAutoCheck": false}));
        fs::create_dir_all(f.paths.updates()).unwrap();
        let next = next_version();
        let log_path = f.paths.updates().join(format!("install-{next}.log"));
        fs::write(
            f.paths.updates().join("pending.json"),
            json!({
                "from": build_info::VERSION,
                "to": next,
                "installer": installer_name(&next),
                "sha256": "0".repeat(64),
                "size": 100,
                "started_at": 1700000000,
                "log": log_path.to_string_lossy()
            })
            .to_string(),
        )
        .unwrap();

        let mut run = f.start("settings:open:about", &[]);
        run.wait(|e| count(e, "update_pending_incomplete") == 1 && count(e, "about_icon") == 1);
        // Re-query state once Settings has drained UpdaterChanged.
        let mut st = run.state();
        for _ in 0..20 {
            if object(&st, "about")["update"]["state"] == "pending_incomplete" {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
            st = run.state();
        }
        let upd = &object(&st, "about")["update"];
        assert_eq!(upd["state"], "pending_incomplete");
        assert_eq!(upd["to"], next);
        assert_eq!(Path::new(upd["log"].as_str().unwrap()), log_path.as_path());
        assert!(control_ids(&st).contains(&"about.update.retry".to_owned()));
        run.close();
    }
}

#[test]
fn launch_process_exit_recovers_from_launching_to_pending_incomplete() {
    let next = next_version();
    let srv = LocalUpdateServer::start();
    let payload: Vec<u8> = b"launch-exit-recovery-payload-0123456789".to_vec();
    let sha = sha256_hex(&payload);
    srv.set_default(
        "/update.json",
        Reply::Ok {
            body: manifest_bytes(&srv.url("/setup.exe"), &next, payload.len() as u64, &sha),
            content_type: "application/json",
        },
    );
    srv.set_default(
        "/setup.exe",
        Reply::Ok {
            body: payload.clone(),
            content_type: "application/octet-stream",
        },
    );

    let f = UpdateFixture::new(json!({"UpdateAutoCheck": false}));
    let url = srv.url("/update.json");
    // Use `where.exe` as a harmless non-GUI process that exits immediately with non-zero code
    // when handed Inno switches, never popping a dialog or touching the system.
    let mut run = f.start(
        "settings:open:about",
        &[
            ("ORIEL_TEST_UPDATE_URL", &url),
            ("ORIEL_TEST_UPDATE_INSTALL_DIR", "SELF"),
            ("ORIEL_TEST_UPDATE_AUTOCONFIRM", "1"),
            (
                "ORIEL_TEST_UPDATE_LAUNCH_EXE",
                r"C:\Windows\System32\where.exe",
            ),
        ],
    );
    run.wait(|e| count(e, "about_icon") == 1);

    run.hook("settings:click:about.update.check");
    run.wait(|e| count(e, "update_check_ok") == 1);
    for _ in 0..30 {
        let st = run.state();
        if control_ids(&st).contains(&"about.update.downloadInstall".to_owned()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }

    run.hook("settings:click:about.update.downloadInstall");
    let events =
        run.wait(|e| count(e, "update_launch") == 1 && count(e, "update_launch_exit") == 1);
    let launched = events
        .iter()
        .find(|ev| ev["event"] == "update_launch")
        .unwrap();
    assert_eq!(launched["mode"], "launched");
    let exited = events
        .iter()
        .find(|ev| ev["event"] == "update_launch_exit")
        .unwrap();
    assert_eq!(exited["version"], next);
    let code = exited["code"].as_str().unwrap_or("");
    assert!(
        !code.is_empty() && code != "0" && code != "unknown",
        "expected non-zero exit code from where.exe, got {code:?}"
    );

    let mut st = run.state();
    for _ in 0..30 {
        if object(&st, "about")["update"]["state"] == "pending_incomplete" {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
        st = run.state();
    }
    let upd = &object(&st, "about")["update"];
    assert_eq!(upd["state"], "pending_incomplete");
    assert_eq!(upd["to"], next);
    assert!(control_ids(&st).contains(&"about.update.retry".to_owned()));
    assert!(f.paths.updates().join("pending.json").is_file());

    run.close();
}

#[test]
fn auto_check_preserves_downloaded_and_skips_during_confirming_install() {
    fn check_and_start_download(run: &mut Run, button: &str) {
        run.hook("settings:click:about.update.check");
        // An auto-check may already have succeeded. Wait for the manual check
        // and the matching UI, since the controls can lag behind the status.
        run.wait(|events| {
            events.iter().any(|ev| {
                ev["event"] == "update_check_ok"
                    && ev["source"] == "manual"
                    && ev["result"] == "available"
            })
        });
        for _ in 0..30 {
            let st = run.state();
            if object(&st, "about")["update"]["state"] == "available"
                && object(&st, "control_details")
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|c| c["id"] == button && c["visible"] == true && c["enabled"] == true)
            {
                run.event(&format!("settings:click:{button}"), "update_download_begin");
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("{button} was not ready after the manual check");
    }

    let next = next_version();
    let srv = LocalUpdateServer::start();
    let payload: Vec<u8> = b"auto-check-guard-payload-abcdef".to_vec();
    let sha = sha256_hex(&payload);
    srv.set_default(
        "/update.json",
        Reply::Ok {
            body: manifest_bytes(&srv.url("/setup.exe"), &next, payload.len() as u64, &sha),
            content_type: "application/json",
        },
    );
    srv.set_default(
        "/setup.exe",
        Reply::Ok {
            body: payload.clone(),
            content_type: "application/octet-stream",
        },
    );
    let url = srv.url("/update.json");

    // A. In `Downloaded` state, a subsequent auto-check must NOT overwrite status back to `Available`.
    {
        let f = UpdateFixture::new(json!({"UpdateAutoCheck": true}));
        let mut run = f.start(
            "settings:open:about",
            &[
                ("ORIEL_TEST_UPDATE_URL", &url),
                (
                    "ORIEL_TEST_UPDATE_INSTALL_DIR",
                    r"D:\project\Orielfolder\oriel-tests\runs\cargo\m10-4\not-installed-dir",
                ),
                ("ORIEL_TEST_UPDATE_FIRST_DELAY_MS", "900"),
                ("ORIEL_TEST_UPDATE_INTERVAL_MS", "200"),
            ],
        );
        run.wait(|e| count(e, "about_icon") == 1);

        check_and_start_download(&mut run, "about.update.download");
        run.wait(|e| count(e, "update_download_ok") == 1);

        // Wait for an automatic check that completes AFTER download finished.
        run.wait(|e| {
            let Some(dl_idx) = e.iter().position(|ev| ev["event"] == "update_download_ok") else {
                return false;
            };
            e[dl_idx + 1..]
                .iter()
                .any(|ev| ev["event"] == "update_check_ok" && ev["source"] == "auto")
        });
        std::thread::sleep(Duration::from_millis(60));
        let st = run.state();
        assert_eq!(object(&st, "about")["update"]["state"], "downloaded");
        assert!(control_ids(&st).contains(&"about.update.openFolder".to_owned()));
        run.close();
    }

    // B. In `ConfirmingInstall` state, auto-check must skip with reason=busy and keep confirmation open.
    {
        let f = UpdateFixture::new(json!({"UpdateAutoCheck": true}));
        let mut run = f.start(
            "settings:open:about",
            &[
                ("ORIEL_TEST_UPDATE_URL", &url),
                ("ORIEL_TEST_UPDATE_INSTALL_DIR", "SELF"),
                ("ORIEL_TEST_UPDATE_FIRST_DELAY_MS", "900"),
                ("ORIEL_TEST_UPDATE_INTERVAL_MS", "200"),
            ],
        );
        run.wait(|e| count(e, "about_icon") == 1);

        check_and_start_download(&mut run, "about.update.downloadInstall");
        run.wait(|e| count(e, "update_confirm_shown") == 1);

        // Wait for an auto-check skip occurring AFTER the confirmation card appeared.
        run.wait(|e| {
            let Some(confirm_idx) = e
                .iter()
                .position(|ev| ev["event"] == "update_confirm_shown")
            else {
                return false;
            };
            e[confirm_idx + 1..]
                .iter()
                .any(|ev| ev["event"] == "update_auto_skip" && ev["reason"] == "busy")
        });
        std::thread::sleep(Duration::from_millis(60));
        let st = run.state();
        assert_eq!(
            object(&st, "about")["update"]["state"],
            "confirming_install"
        );
        assert!(control_ids(&st).contains(&"about.update.confirm".to_owned()));
        assert!(control_ids(&st).contains(&"about.update.cancelConfirm".to_owned()));
        run.close();
    }
}
