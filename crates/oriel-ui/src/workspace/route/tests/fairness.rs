use super::*;
use oriel_shell::{
    IconRequest, IconService, IconSize, IconSource, ShellResult, ThumbConfig, ThumbOutcome,
    ThumbPriority, ThumbRequest, ThumbResult, ThumbSize, ThumbnailService,
};
use std::{
    collections::BTreeSet,
    fs::OpenOptions,
    io::Write,
    sync::{mpsc, Arc, Condvar, Mutex},
};

const BUDGET: Duration = Duration::from_secs(10);

/// Pause workers at the result callback while the real service accepts more batches.
struct Gate {
    entered: mpsc::Receiver<()>,
    released: Arc<(Mutex<bool>, Condvar)>,
}

impl Gate {
    fn new() -> (Self, Arc<dyn Fn() + Send + Sync>) {
        let (send, entered) = mpsc::channel();
        let released = Arc::new((Mutex::new(false), Condvar::new()));
        let state = released.clone();
        let wake = Arc::new(move || {
            let (lock, ready) = &*state;
            let released = lock.lock().unwrap();
            if !*released && send.send(()).is_ok() {
                drop(ready.wait_timeout_while(released, BUDGET, |r| !*r).unwrap());
            }
        });
        (Self { entered, released }, wake)
    }

    fn wait_for_worker(&self) {
        self.entered
            .recv_timeout(BUDGET)
            .expect("worker reached the result callback");
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        let (lock, ready) = &*self.released;
        *lock.lock().unwrap() = true;
        ready.notify_all();
    }
}

fn four_visible_owners() -> Vec<u64> {
    let mut ws = workspaces((1..=4).map(|id| fake(id, r"D:\fixture")).collect());
    let hidden = ws.insert(fake(5, r"D:\hidden"));
    ws.push_tab(Workspace::Single(hidden));
    assert_eq!(service_owners(&ws.active_tab().workspace), [1, 2, 3, 4]);
    assert!(ws.activate_tab(1));
    assert_eq!(service_owners(&ws.active_tab().workspace), [5]);
    assert!(ws.activate_tab(0));
    service_owners(&ws.active_tab().workspace)
}

fn keys(owner: u32, generation: u64) -> impl Iterator<Item = u64> {
    let first = u64::from(owner) * 100 + generation * 10;
    first..first + 3
}

fn batch_remaining(mut receive: impl FnMut(Duration) -> Option<(u64, u64)>) {
    let mut remaining: BTreeSet<_> = [(4, 1), (3, 1), (2, 2), (1, 1)]
        .into_iter()
        .flat_map(|(id, generation)| {
            keys(id, generation).map(move |key| (tag(PaneId(id), generation), key))
        })
        .collect();
    let deadline = Instant::now() + BUDGET;
    while !remaining.is_empty() {
        let item = receive(deadline.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|| panic!("unserved icon/thumbnail requests: {remaining:?}"));
        assert!(
            remaining.remove(&item),
            "unexpected or duplicate result: {item:?}"
        );
    }
    assert_eq!(
        receive(Duration::from_millis(100)),
        None,
        "retired request ran"
    );
}

#[test]
fn all_four_visible_panes_receive_icons_with_the_workers_busy() {
    let owners = four_visible_owners();
    let (send, results) = mpsc::channel();
    let (gate, wake) = Gate::new();
    let icons = IconService::start(send, wake).unwrap();
    let submit = |id, generation| {
        icons.request_batch(
            tag(PaneId(id), generation),
            IconSize::new(16),
            keys(id, generation)
                .map(|key| IconRequest::visible(key, IconSource::Folder))
                .collect(),
        );
    };
    submit(4, 1);
    gate.wait_for_worker();
    gate.wait_for_worker(); // Both icon STAs are busy before the next batches.
    for (id, generation) in [(5, 1), (3, 1), (2, 1), (1, 1), (2, 2)] {
        submit(id, generation);
    }
    icons.retain_owners(&owners);
    drop(gate);
    batch_remaining(|timeout| match results.recv_timeout(timeout).ok()? {
        ShellResult::Icon {
            generation,
            key,
            bitmap,
            ..
        } => {
            assert!(bitmap.is_ok(), "{bitmap:?}");
            Some((generation, key))
        }
        other => panic!("unexpected icon result: {other:?}"),
    });
    assert!(icons.shutdown(BUDGET));
}

struct BitmapFixture(PathBuf);

impl BitmapFixture {
    // A one-pixel 24-bit BMP with a four-byte padded row.
    const BMP: [u8; 58] = [
        66, 77, 58, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0,
        24, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9, 20, 100,
        0,
    ];

    fn new() -> Self {
        static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let name = format!(
            "oriel-four-owner-{}-{}-{}.bmp",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let path = oriel_core::test_root::runs("tmp").join(name);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let fixture = Self(path);
        file.write_all(&Self::BMP).unwrap();
        fixture
    }
}

impl Drop for BitmapFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn all_four_visible_panes_receive_thumbnails_with_a_busy_decode() {
    let owners = four_visible_owners();
    let fixture = BitmapFixture::new();
    let (send, results) = mpsc::channel();
    let (gate, wake) = Gate::new();
    let mut config = ThumbConfig::new(None);
    config.threads = 1;
    config.memory_budget = 0;
    let thumbs = ThumbnailService::start(config, send, wake).unwrap();
    // The STA queries the Windows thumbnail cache before it can take any jobs.
    assert!(
        thumbs.wait_ready(Duration::from_secs(60)),
        "thumbnail worker did not finish prewarming"
    );
    let submit = |id, generation| {
        thumbs.request_batch(
            tag(PaneId(id), generation),
            ThumbSize::for_pixels(64),
            keys(id, generation)
                .map(|key| ThumbRequest {
                    key,
                    path: fixture.0.clone(),
                    file_size: BitmapFixture::BMP.len() as u64,
                    modified: 0,
                    attributes: 0,
                    priority: ThumbPriority::Visible,
                })
                .collect(),
        );
    };
    submit(4, 1);
    gate.wait_for_worker(); // Still in the decode job's completion path.
    for (id, generation) in [(5, 1), (3, 1), (2, 1), (1, 1), (2, 2)] {
        submit(id, generation);
    }
    thumbs.retain_owners(&owners);
    drop(gate);
    batch_remaining(|timeout| match results.recv_timeout(timeout).ok()? {
        ThumbResult::Thumb {
            generation,
            key,
            outcome,
            ..
        } => {
            assert!(matches!(outcome, ThumbOutcome::Bitmap(_)), "{outcome:?}");
            Some((generation, key))
        }
        other => panic!("unexpected thumbnail result: {other:?}"),
    });
    assert!(thumbs.shutdown(BUDGET));
}
