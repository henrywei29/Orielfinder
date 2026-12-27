use super::test_client::{find, on_sta, select};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

const LIMIT: Duration = Duration::from_secs(5);

fn receive(folder: &Path, limit: Duration) -> mpsc::Receiver<Vec<PathBuf>> {
    let (tx, rx) = mpsc::channel();
    super::listen(
        folder.into(),
        limit,
        |event| {
            if let super::Event::Failed(step, code) = event {
                eprintln!("{step}: {code:#x}");
            }
        },
        || {},
        move |paths| {
            let _ = tx.send(paths);
        },
    );
    rx
}

#[test]
fn bug069_only_first_document_signals_contact() {
    use super::{view::View, Listener};
    use std::{sync::Arc, time::Instant};
    use windows::{
        core::Interface,
        Win32::{System::Com::IDispatch, UI::Shell::IWebBrowserApp},
    };

    on_sta(|| {
        let listener = Arc::new(Listener::default());
        let browser: IWebBrowserApp = View(listener.clone()).into();
        let start = Instant::now();
        let _: IDispatch = browser.cast().unwrap();
        // SAFETY: all calls are on the owning STA, using the live test view.
        unsafe {
            assert_eq!(browser.HWND().unwrap().0, 0);
            browser.Application().unwrap();
            browser.Parent().unwrap();
            browser.Container().unwrap();
            assert!(listener.contacted.get().is_none());
            browser.Document().unwrap();
            let first = *listener.contacted.get().unwrap();
            browser.Document().unwrap();
            assert_eq!(listener.contacted.get(), Some(&first));
        }
        let mut contacts = Vec::new();
        super::pump(&listener, start, Duration::from_millis(10), |elapsed| {
            contacts.push(elapsed)
        })
        .unwrap();
        assert_eq!(
            contacts,
            [listener.contacted.get().unwrap().duration_since(start)]
        );
    });
}

#[test]
fn bug069_local_view_filters_and_batches_real_pidls() {
    use super::{test_client::shell_view, view::View, Listener, Pidl};
    use std::{sync::Arc, time::Instant};
    use windows::{
        core::HSTRING,
        Win32::UI::Shell::{IWebBrowserApp, SHParseDisplayName},
    };

    let dir = oriel_core::test_root::TestDir::new("bug069", "local");
    let folder = dir.path();
    fs::create_dir(folder.join("sub")).unwrap();
    for name in ["a", "中文 & b", "sub/ignored"] {
        fs::write(folder.join(name), []).unwrap();
    }
    on_sta(|| {
        let listener = Arc::new(Listener::default());
        let browser: IWebBrowserApp = View(listener.clone()).into();
        let view = shell_view(&browser.into());
        let mut pidl = std::ptr::null_mut();
        // SAFETY: live path and out pointer, the guard frees the parsed PIDL.
        unsafe { SHParseDisplayName(&HSTRING::from(folder), None, &mut pidl, 0, None).unwrap() };
        let root = Pidl(pidl);
        select(&view, folder, "a", 1);
        select(&view, folder, "中文 & b", 0x1d);
        select(&view, folder, "a", 0x1c);
        select(&view, folder, r"sub\ignored", 1);
        select(&view, folder, "中文 & b", 1);
        let start = Instant::now();
        select(&view, folder, "a", 1);
        select(&view, folder, r"sub\ignored", 0x1d);
        let children = super::pump(&listener, start, LIMIT, |_| {}).unwrap();
        assert!(start.elapsed() >= Duration::from_millis(30));
        assert_eq!(
            super::resolve_children(folder, &root, &listener, children),
            [folder.join("中文 & b"), folder.join("a")]
        );
    });
}

#[test]
fn bug089_slow_client_keeps_the_batch_open_until_the_last_selection() {
    let mut batch = super::Batch {
        last: Some(std::time::Instant::now() - Duration::from_millis(80)),
        client_selecting: true,
        ..Default::default()
    };
    assert_eq!(batch.quiet_remaining(), None);
    batch.client_selecting = false;
    assert_eq!(batch.quiet_remaining(), Some(Duration::ZERO));
}

#[test]
fn bug069_folder_window_shell_round_trip_and_lifetime() {
    let dir = oriel_core::test_root::TestDir::new("bug069", "folder");
    let root = dir.path();
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    let names = ["中文 空格 &.txt", "b.txt", "a.txt"];
    for name in names.into_iter().chain(["sub/nested.txt", "ignore.txt"]) {
        fs::write(root.join(name), []).unwrap();
    }
    on_sta(|| {
        let rx = receive(root, LIMIT);
        let view = find(root, LIMIT).expect("registered folder window");
        select(&view, root, names[0], 0x1d);
        drop(view);
        assert_eq!(rx.recv_timeout(LIMIT).unwrap(), [root.join(names[0])]);
        assert!(find(root, Duration::ZERO).is_none());

        let rx = receive(root, LIMIT);
        let view = find(root, LIMIT).unwrap();
        // Only the client knows when all seven synchronous COM calls have returned.
        let listener = super::ACTIVE.lock().unwrap().upgrade().unwrap();
        listener.batch.lock().unwrap().client_selecting = true;
        select(&view, root, "ignore.txt", 1);
        select(&view, root, names[0], 0x1d);
        select(&view, root, "ignore.txt", 0x1c);
        select(&view, root, r"sub\nested.txt", 1);
        for i in [1, 0, 2] {
            select(&view, root, names[i], 1);
        }
        listener.batch.lock().unwrap().client_selecting = false;
        listener.wake();
        drop(listener);
        drop(view);
        assert_eq!(rx.recv_timeout(LIMIT).unwrap(), names.map(|n| root.join(n)));
        assert!(find(root, Duration::ZERO).is_none());

        let first = receive(root, LIMIT);
        assert!(find(root, LIMIT).is_some());
        let second = receive(&sub, Duration::from_millis(750));
        assert!(find(&sub, LIMIT).is_some());
        assert_eq!(
            first.recv_timeout(Duration::from_secs(1)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        assert!(find(root, Duration::ZERO).is_none());
        assert_eq!(
            second.recv_timeout(LIMIT),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        assert!(find(&sub, Duration::ZERO).is_none());
    });
}
