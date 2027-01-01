use super::*;
use std::{
    fs::OpenOptions,
    io::{Read, Write},
};

#[test]
fn only_the_owned_foreground_picker_returns_activation() {
    let owner = HWND(1 as _);
    let front = HWND(2 as _);
    let none = HWND::default();
    assert!(may_activate(owner, front, owner, 42, 42));
    assert!(may_activate(owner, none, none, 0, 42));
    assert!(may_activate(owner, owner, none, 1, 42));
    assert!(!may_activate(owner, front, none, 42, 42));
    assert!(!may_activate(owner, front, owner, 77, 42));
    assert!(!may_activate(owner, front, none, 77, 42));
}

fn session() -> String {
    format!(
        r"\\.\pipe\Oriel-Test-{}.{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}
#[test]
fn split_frame_round_trip_and_peer_identity() -> Result<()> {
    let name = session();
    let pipe = server(&name)?;
    assert!(server(&name).is_err());
    let mut file = OpenOptions::new().read(true).write(true).open(name)?;
    let client = std::thread::spawn(move || {
        file.write_all(&[PICKER_READY]).unwrap();
        let mut bytes = [0; 7];
        file.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes, b"\x03\0\0\0abc");
        file.write_all(&[4, 0]).unwrap();
        file.write_all(&[0, 0, 1, 2, 3, 4]).unwrap();
    });
    let end = Some(Instant::now() + Duration::from_millis(1500));
    connect(pipe.0, end)?;
    verify_client(pipe.0, std::process::id())?;
    assert!(verify_client(pipe.0, 0).is_err());
    let mut ready = [0];
    read(pipe.0, &mut ready, end)?;
    assert_eq!(ready, [PICKER_READY]);
    send(pipe.0, b"abc", end)?;
    assert_eq!(receive(pipe.0)?, [1, 2, 3, 4]);
    client.join().unwrap();
    Ok(())
}

#[test]
fn no_peer_times_out_and_cancels_io() -> Result<()> {
    let pipe = server(&session())?;
    let error = connect(pipe.0, Some(Instant::now() + Duration::from_millis(15))).unwrap_err();
    assert_eq!(error.code(), ERROR_TIMEOUT.to_hresult());
    Ok(())
}
#[test]
fn missing_companion_in_our_process_never_repairs_registration() {
    for name in [
        oriel_core::identity::DEV.exe_name,
        oriel_core::identity::RELEASE.exe_name,
    ] {
        let app = Path::new(name);
        repair_if_external(Some(app), || panic!("unexpected registry write"));
    }
    repair_if_external(None, || panic!("unknown caller must not write"));
    let mut calls = 0;
    repair_if_external(Some(Path::new("external.exe")), || calls += 1);
    assert_eq!(calls, 1);
}

#[test]
fn missing_module_never_launches_a_picker() {
    assert!(host().is_err());
    let req = PickerRequest {
        mode: PickerMode::Save,
        options: 0,
        title: None,
        ok_label: None,
        file_name_label: None,
        initial_folder: None,
        initial_file_name: String::new(),
        default_ext: None,
        file_types: vec![],
        file_type_index: 1,
        owner_hwnd: 0,
    };
    assert!(run(&req).is_err());
}
