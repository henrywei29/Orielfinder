//! Only the child has the directory override. No registry writes or live Recent directory.
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, UNIX_EPOCH},
};
use windows::{
    core::{Interface, PCWSTR},
    Win32::{
        System::Com::*,
        UI::Shell::{IShellLinkW, ShellLink},
    },
};

fn link(root: &Path, n: u64, target: Option<&Path>) {
    use std::os::windows::ffi::OsStrExt;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let path = root.join(format!("{n}.lnk"));
    // SAFETY: the fixture thread is an STA and buffers live through each call.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        if let Some(target) = target {
            link.SetPath(PCWSTR(wide(target).as_ptr())).unwrap();
        }
        let persist: IPersistFile = link.cast().unwrap();
        persist.Save(PCWSTR(wide(&path).as_ptr()), true).unwrap();
    }
    // SetPath alone can save a link without cached find data. Supply the directory
    // bit in the fixture's ShellLinkHeader (FileAttributes at byte 24).
    if n == 2 {
        let mut bytes = fs::read(&path).unwrap();
        bytes[24] |= 16;
        fs::write(&path, bytes).unwrap();
    }
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1700000000 + n))
        .unwrap();
}

#[test]
fn recent_links() {
    let root =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("recent-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "recent_worker", "--nocapture"])
        .env("ORIEL_RECENT_DIR", &root)
        .env("ORIEL_INSTANCE_SCOPE", "imp008-links")
        .status()
        .unwrap();
    fs::remove_dir_all(root).unwrap();
    assert!(status.success());
}

#[test]
fn recent_worker() {
    if std::env::var("ORIEL_INSTANCE_SCOPE").as_deref() != Ok("imp008-links") {
        return;
    }
    let root = PathBuf::from(std::env::var_os("ORIEL_RECENT_DIR").unwrap());
    assert_eq!(root.parent(), Some(Path::new(env!("CARGO_TARGET_TMPDIR"))));
    // SAFETY: dedicated test thread, balanced below after fixture objects have dropped.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap() };
    let folder = root.join("文件夹");
    fs::create_dir(&folder).unwrap();
    let file = folder.join("中文.txt");
    fs::write(&file, b"test").unwrap();
    link(&root, 1, Some(&file));
    link(&root, 2, Some(&folder));
    let raw = fs::read(root.join("2.lnk")).unwrap();
    assert_ne!(raw[24] & 16, 0, "fixture must store directory attribute");
    link(&root, 3, None);
    let gone = root.join("deleted");
    fs::write(&gone, []).unwrap();
    link(&root, 4, Some(&gone));
    fs::remove_file(gone).unwrap();
    fs::write(root.join("bad.lnk"), b"bad").unwrap();
    let unc = Path::new(r"\\127.0.0.1\imp008-missing\test.txt");
    link(&root, 5, Some(unc));
    let service = oriel_shell::home::HomeService::drives_only(|| {});
    let load = || {
        let (tx, rx) = std::sync::mpsc::channel();
        service.request_recent(Default::default(), move |items| tx.send(items).unwrap());
        rx.recv_timeout(Duration::from_secs(3)).unwrap()
    };
    let start = Instant::now();
    let items = load();
    assert!(start.elapsed() < Duration::from_secs(2));
    assert_eq!(items.len(), 3);
    assert_eq!(items[0].path, unc);
    assert_eq!(items[1].path, folder);
    assert!(items[1].is_dir);
    assert_eq!(items[2].path, file);
    assert!(!items[2].is_dir);
    assert_eq!(items[2].time, 1700000001000);
    // A plain SetPath link can have no cached attributes. It still points to a folder.
    let plain = root.join("plain");
    fs::create_dir(&plain).unwrap();
    link(&root, 6, Some(&plain));
    assert!(load()[0].is_dir);
    for n in 7..=30 {
        let path = root.join(format!("file{n}"));
        fs::write(&path, []).unwrap();
        link(&root, n, Some(&path));
    }
    link(&root, 31, Some(&root.join("file30")));
    let items = load();
    assert_eq!(items.len(), 20);
    assert_eq!(items[0].time, 1700000031000);
    assert_eq!(items[19].time, 1700000011000);
    for n in 0..100 {
        fs::write(root.join(format!("bad{n}.lnk")), []).unwrap();
    }
    assert!(load().is_empty());
    // SAFETY: matches successful STA initialization above.
    unsafe { CoUninitialize() };
}
