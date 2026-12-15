use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn override_root_is_confined_to_the_private_dev_subtree() {
    for root in [
        r"Software\OrielFolderDevTest\one",
        r"software\orielfolderdevtest\a\b",
    ] {
        let keys = RunKeys::test_root(root).unwrap();
        assert_eq!(keys.run, format!(r"{root}\Run"));
        assert_eq!(keys.approved, format!(r"{root}\StartupApproved\Run"));
        assert_eq!(keys.policy_hkcu, format!(r"{root}\UserPolicy"));
        assert_eq!(keys.policy_hklm.unwrap().0, HKEY_CURRENT_USER);
    }
    for root in [
        RUN,
        r"Software\OrielFolderDevTest",
        r"Software\OrielFolderDevTest\",
        r"Software\OrielFolderDevTestX\x",
        r"Software\OrielFolderDevTest\..\Run",
        r"Software/OrielFolderDevTest/a",
        "Software\\OrielFolderDevTest\\a\0b",
    ] {
        assert!(RunKeys::test_root(root).is_err());
    }
}

struct TestKey(HSTRING);

impl Drop for TestKey {
    fn drop(&mut self) {
        // SAFETY: the unique fixture is the only subtree this test deletes.
        let result = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &self.0) };
        if !std::thread::panicking() && !absent(result) {
            result.ok().expect("delete autostart fixture");
        }
    }
}

fn set_fixture_value(path: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) {
    // SAFETY: every caller passes a path inside this test's unique HKCU fixture.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(path),
            &HSTRING::from(name),
            kind.0,
            Some(data.as_ptr().cast()),
            data.len() as u32,
        )
    }
    .ok()
    .unwrap_or_else(|error| panic!("write isolated registry fixture {path}: {error}"));
}

#[test]
fn isolated_registry_state_and_run_value_round_trip() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base = format!(
        r"Software\OrielFolderDevTest\m59b-{}-{unique}",
        std::process::id()
    );
    let _cleanup = TestKey(HSTRING::from(base.as_str()));
    let keys = RunKeys::test_root(&base).unwrap();
    let exe = std::env::current_exe().unwrap();
    let args =
        crate::identity::self_launch_args(Some("test59"), Some(Path::new(r"D:\isolated profile")))
            .unwrap();
    let expected = if cfg!(feature = "release") {
        assert_eq!(CURRENT.run_value_name, "OrielFolder");
        ""
    } else {
        assert_eq!(CURRENT.run_value_name, "OrielFolderDev");
        r#" --dev-scope test59 --dev-localappdata "D:\isolated profile""#
    };
    assert_eq!(args, expected);
    assert_eq!(keys.state(true).state, State::Disabled);
    keys.disable().unwrap();
    keys.enable(&exe, &args).unwrap();
    let status = keys.state(true);
    assert_eq!(status.state, State::Enabled);
    assert_eq!(
        status.command,
        Some(format!("\"{}\" --startup{expected}", exe.display()))
    );
    keys.disable().unwrap();
    assert_eq!(keys.state(true).state, State::Disabled);

    let unrelated = "OtherValue";
    set_fixture_value(&keys.run, unrelated, REG_BINARY, &[4]);
    set_fixture_value(&keys.run, CURRENT.run_value_name, REG_SZ, &[b'x', 0, 0, 0]);
    assert_eq!(keys.state(true).state, State::Enabled);
    keys.enable(&exe, &args).unwrap();
    assert_eq!(keys.state(true).command, status.command);

    set_fixture_value(&keys.approved, CURRENT.run_value_name, REG_BINARY, &[0x06]);
    assert_eq!(keys.state(true).state, State::Enabled);
    set_fixture_value(&keys.approved, CURRENT.run_value_name, REG_BINARY, &[0x03]);
    assert_eq!(keys.state(true).state, State::DisabledByUser);
    assert_eq!(
        keys.enable(&exe, &args).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(keys.state(true).command, status.command);

    let (_, machine) = keys.policy_hklm.as_ref().unwrap();
    set_fixture_value(
        &format!(r"{machine}\Run"),
        CURRENT.run_value_name,
        REG_SZ,
        &[b'x', 0, 0, 0],
    );
    assert_eq!(keys.state(true).state, State::EnabledByPolicy);
    set_fixture_value(
        &keys.policy_hkcu,
        "DisableCurrentUserRun",
        REG_DWORD,
        &1u32.to_le_bytes(),
    );
    assert_eq!(keys.state(true).state, State::DisabledByPolicy);
    assert_eq!(keys.state(false).state, State::Unavailable);

    keys.disable().unwrap();
    keys.disable().unwrap();
    assert!(keys.state(true).command.is_none());
    assert_eq!(
        read_value(HKEY_CURRENT_USER, &keys.run, unrelated, RRF_RT_REG_BINARY).unwrap(),
        Some(vec![4])
    );
}
