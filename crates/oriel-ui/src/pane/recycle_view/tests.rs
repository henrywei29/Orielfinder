use super::*;
use crate::pane::recycle_page::RecyclePage;
use oriel_core::view_mode::Metrics;

#[test]
fn recycle_header_uses_the_user_sort_reset() {
    crate::window::marquee_tests::with_pane(|owned, ctx| {
        let mut pane = owned.as_pane();
        pane.s.location = super::super::special::Location::RecycleBin;
        pane.s.recycle.set_items(fake::items(100), vec![None; 100]);
        pane.s.recycle.layout([0., 0., 1000., 260.], pane.s.metrics);
        pane.s.recycle.bench_scroll(300.);
        assert_eq!(pane.s.recycle.hit(60., 10.), Hit::Header(Column::Name));
        pane.bin_press(ctx, 60., 10., 0, false);
        assert_eq!(pane.s.recycle.scroll, 0.);
        assert_eq!(pane.s.user_sort_revision, 1);
    });
}

fn chord(ctrl: bool, alt: bool, shift: bool, vk: u16) -> KeyChord {
    KeyChord {
        ctrl,
        alt,
        shift,
        vk,
    }
}

#[test]
fn key_table_matches_the_spec() {
    assert_eq!(
        key_action(chord(false, false, false, 0x0D)),
        Some(BinKey::Properties)
    );
    assert_eq!(
        key_action(chord(false, false, false, 0x2E)),
        Some(BinKey::Delete)
    );
    assert_eq!(
        key_action(chord(false, false, true, 0x2E)),
        Some(BinKey::Delete)
    );
    assert_eq!(
        key_action(chord(true, false, false, 0x5A)),
        Some(BinKey::Restore)
    );
    assert_eq!(
        key_action(chord(true, false, false, 0x41)),
        Some(BinKey::SelectAll)
    );
    for vk in [0x43, 0x58, 0x56] {
        assert_eq!(
            key_action(chord(true, false, false, vk)),
            Some(BinKey::Swallow)
        );
    }
    assert_eq!(
        key_action(chord(false, false, false, 0x1B)),
        Some(BinKey::ClearFilter)
    );
    for vk in [0x21, 0x22, 0x23, 0x24, 0x26, 0x28] {
        assert_eq!(
            key_action(chord(false, false, true, vk)),
            Some(BinKey::Move)
        );
    }
    // Not bin keys: the special-location routing / keymap decides.
    for c in [
        chord(true, false, false, 0x31),  // Ctrl+1 leaves to Miller
        chord(true, false, false, 0x4C),  // Ctrl+L
        chord(false, false, false, 0x74), // F5 reload
        chord(false, false, false, 0x75), // F6
        chord(false, false, false, 9),    // Tab
        chord(false, true, false, 0x25),  // Alt+Left (inert via routing)
        chord(true, false, true, 0x46),   // Ctrl+Shift+F filter bar
        chord(false, false, false, 0x71), // F2 (swallowed by routing)
        chord(true, false, false, 0x5A + 1),
    ] {
        assert_eq!(key_action(c), None, "{c:?}");
    }
    // Ctrl+Shift+Z is not restore.
    assert_eq!(key_action(chord(true, false, true, 0x5A)), None);
}

fn bin() -> Bin {
    Bin::new(crate::workspace::test_wake())
}
fn id(n: u64) -> BinItemId {
    BinItemId::from_bytes(&n.to_le_bytes())
}

#[test]
fn confirmations_run_only_for_ok_on_the_current_serial_inside_the_bin() {
    let mut b = bin();
    let texts = || std::array::from_fn(|_| String::new());
    // OK on the current serial → the ids captured at request time.
    b.confirm = Some(Confirm {
        serial: 3,
        kind: ConfirmKind::Delete(vec![id(1), id(2)]),
        texts: texts(),
    });
    b.dialog_open = true;
    assert_eq!(
        b.resolve_confirm(3, true, true),
        Some(ConfirmKind::Delete(vec![id(1), id(2)]))
    );
    assert!(!b.dialog_open && b.confirm.is_none());
    // Cancel (the default button) does nothing and forgets the names.
    b.names.insert(id(1), "a".into());
    b.confirm = Some(Confirm {
        serial: 4,
        kind: ConfirmKind::Delete(vec![id(1)]),
        texts: texts(),
    });
    assert_eq!(b.resolve_confirm(4, true, false), None);
    assert!(b.names.is_empty());
    // A stale serial or having left the bin does nothing.
    for (serial, in_bin) in [(5, true), (6, false)] {
        b.confirm = Some(Confirm {
            serial: 6,
            kind: ConfirmKind::Empty,
            texts: texts(),
        });
        assert_eq!(b.resolve_confirm(serial, in_bin, true), None);
    }
    // Nothing pending.
    assert_eq!(b.resolve_confirm(6, true, true), None);
    // Empty only after confirmation.
    b.confirm = Some(Confirm {
        serial: 7,
        kind: ConfirmKind::Empty,
        texts: texts(),
    });
    assert_eq!(b.resolve_confirm(7, true, true), Some(ConfirmKind::Empty));
}

#[test]
fn dialog_texts_and_result_messages() {
    let en = &crate::strings::EN;
    let zh = &crate::strings::ZH;
    let one = en.bin_delete_dialog(&["a.txt"]);
    assert_eq!(one[1], "Permanently delete this item?");
    assert!(one[2].contains("\"a.txt\""));
    assert_eq!((one[3].as_str(), one[4].as_str()), ("Delete", "Cancel"));
    let many = zh.bin_delete_dialog(&["a", "b", "c"]);
    assert_eq!(many[1], "永久删除这 3 项？");
    let long = "x".repeat(300);
    assert!(en.bin_delete_dialog(&[long.as_str()])[2].contains(&long));
    let empty = en.bin_empty_dialog();
    assert_eq!(empty[3], "Empty Recycle Bin");
    assert_eq!(zh.bin_empty_dialog()[1], "清空回收站？");
    // Failures are shown (the legacy hid permanent-delete errors).
    let names: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
    assert_eq!(
        en.bin_restored(2, &names[..1]),
        "2 items restored; 1 could not be restored: a"
    );
    assert_eq!(
        en.bin_deleted(0, &names),
        "0 items permanently deleted; 4 could not be deleted: a, b, c…"
    );
    assert_eq!(zh.bin_restored(1, &[]), "已还原 1 项");
    assert_eq!(en.bin_emptied(None), "Recycle Bin emptied");
    assert!(en.bin_emptied(Some(-2147467259)).contains("0x80004005"));
    assert_eq!(
        zh.bin_location_missing(r"D:\gone"),
        "找不到原位置：D:\\gone"
    );
}

#[test]
fn status_segments_show_counts_selection_and_sizes() {
    let en = &crate::strings::EN;
    let info = status::Info {
        view: Some("Recycle Bin"),
        bin: Some(crate::pane::recycle_page::Status {
            visible: 1200,
            total: 3000,
            visible_bytes: 3 * 1024 * 1024,
            selected: 2,
            selected_bytes: 2048,
            filtered: true,
        }),
        ..Default::default()
    };
    let s = status::segments(en, &info, ",", ".");
    assert_eq!(
        s.left,
        ["1,200 of 3,000 items (3.0 MB)", "2 selected (2.0 KB)"]
    );
    // No disk-space segment in the bin.
    assert_eq!(s.right, ["Recycle Bin"]);
}

/// Service + page without a window: enter → enumerate; a partially failing
/// restore reports per-item results; stale ids fail; the listing reloads.
#[test]
fn fake_backend_flow_through_the_service_and_the_page() {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    let (tx, rx) = mpsc::channel();
    let service = RecycleService::start(
        Box::new(|| {
            Ok(Box::new(fake::FakeBin {
                items: fake::items(20),
            }) as Box<dyn BinBackend>)
        }),
        move || {
            let _ = tx.send(());
        },
    );
    let next = |want: &dyn Fn(&BinEvent) -> bool| -> BinEvent {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            for e in service.take_results() {
                if want(&e) {
                    return e;
                }
            }
            assert!(Instant::now() < deadline);
            let _ = rx.recv_timeout(Duration::from_millis(50));
        }
    };
    let mut page = RecyclePage::default();
    page.layout([0.0, 0.0, 900.0, 500.0], Metrics::new(2.0, 0.0));
    service.enumerate();
    let BinEvent::Listing { items, .. } = next(&|e| matches!(e, BinEvent::Listing { .. })) else {
        unreachable!()
    };
    page.set_items(items, vec![None; 20]);
    assert_eq!(page.view.len(), 20);
    let view = page.view.clone();
    page.selection.click(&view, view[0], false, false);
    page.selection.click(&view, view[1], true, false);
    let mut ids = page.selected_ids();
    ids.push(id(999)); // not in the bin → Stale
    service.restore(ids);
    let BinEvent::Restored(results) = next(&|e| matches!(e, BinEvent::Restored(_))) else {
        unreachable!()
    };
    assert_eq!(results.len(), 3);
    assert!(results[0].result.as_ref().is_ok_and(|p| p.is_some()));
    assert!(results[1].result.is_ok());
    assert_eq!(results[2].result, Err(BinError::Stale));
    assert_eq!(
        crate::strings::EN.bin_restored(2, &["x".into()]),
        "2 items restored; 1 could not be restored: x"
    );
    service.enumerate();
    let BinEvent::Listing { items, .. } = next(&|e| matches!(e, BinEvent::Listing { .. })) else {
        unreachable!()
    };
    page.set_items(items, vec![None; 18]);
    assert_eq!(page.view.len(), 18);
    assert!(
        page.selection.selected.is_empty(),
        "restored items left the selection"
    );
    assert!(service.shutdown(Duration::from_secs(1)));
}

// Never construct NativeBin. The fake can hold the STA until the test has
// inspected progress, closed the owner or attempted a second confirmation.
type Contents = Arc<std::sync::Mutex<Vec<oriel_shell::BinItem>>>;

struct SlowBin {
    started: mpsc::Sender<()>,
    finish: mpsc::Receiver<Result<(), BinError>>,
    items: Contents,
}

impl BinBackend for SlowBin {
    fn empty(&mut self, _: isize) -> Result<(), BinError> {
        self.started.send(()).unwrap();
        self.finish.recv_timeout(Duration::from_secs(5)).unwrap()
    }
    fn enumerate(&mut self, _: &dyn Fn() -> bool) -> Result<Vec<oriel_shell::BinItem>, BinError> {
        Ok(self.items.lock().unwrap().clone())
    }
    fn restore(&mut self, _: &[BinItemId]) -> Vec<oriel_shell::ItemResult> {
        panic!("unexpected restore")
    }
    fn delete(&mut self, _: &[BinItemId]) -> Vec<oriel_shell::ItemResult> {
        panic!("unexpected delete")
    }
    fn totals(&mut self) -> Result<oriel_shell::BinTotals, BinError> {
        panic!("the page must not wait for a totals query")
    }
    fn properties(&mut self, _: &BinItemId, _: isize) -> Result<(), BinError> {
        panic!("unexpected properties")
    }
}

fn slow_bin(items: Contents) -> (Bin, mpsc::Receiver<()>, mpsc::Sender<Result<(), BinError>>) {
    let (started, entered) = mpsc::channel();
    let (release, finish) = mpsc::channel();
    let mut bin = bin();
    bin.factory = Some(Box::new(move || {
        Ok(Box::new(SlowBin {
            started,
            finish,
            items,
        }))
    }));
    (bin, entered, release)
}

fn wait_for<T>(mut read: impl FnMut() -> Option<T>) -> T {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(value) = read() {
            return value;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn slow_empty_keeps_progress_and_owns_the_result_after_tab_close() {
    use crate::pane::progress::Panel;
    use crate::workspace::PaneId;

    let (mut owner, entered, release) = slow_bin(Contents::default());
    let (mut other, _, _) = slow_bin(Contents::default());
    let mut panel = Panel::default();
    panel.area = [0., 0., 900., 600.];
    let items = fake::items(3);
    assert!(owner.remember_epoch());
    assert!(other.remember_epoch());
    let mut job = Emptying::begin(&mut owner, PaneId(1), &items);
    panel.set_jobs(vec![], job.is_some(), &crate::strings::ZH);
    assert_eq!(panel.rows[0].description, "正在清空回收站");
    assert!(panel.animating() && !panel.any_cancellable());
    assert!(!panel.rows[0].can_pause() && !panel.rows[0].show_pause);
    assert!(!panel.show_cancel_all());
    let task = job.as_ref().unwrap();
    assert_eq!(task.before.len(), 3);
    task.submit(0);
    entered.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(emptying());
    assert!(Emptying::begin(&mut other, PaneId(2), &items).is_none());
    assert!(task.poll_closed_pane().is_none());
    panel.set_jobs(vec![], true, &crate::strings::EN);
    assert_eq!(panel.rows.len(), 1);
    assert!(crate::window::defer_close(job.as_mut(), 1));
    owner.shutdown();
    release.send(Ok(())).unwrap();
    let mut task = job.take().unwrap();
    assert_eq!(wait_for(|| task.poll_closed_pane()), Ok(()));
    assert!(task.elapsed() > Duration::ZERO);
    assert_eq!(task.close, Some(1));
    let check = task.verify();
    drop(task);
    assert!(!emptying());
    assert!(wait_for(|| check.poll_closed_pane()));
    assert!(!crate::window::defer_close(job.as_mut(), 0));
    assert!(Emptying::begin(&mut other, PaneId(2), &items).is_none());
    panel.set_jobs(vec![], false, &crate::strings::EN);
    assert!(!panel.visible());
}

#[test]
fn failed_empty_keeps_the_page_until_the_fresh_listing_arrives() {
    let (mut bin, entered, release) = slow_bin(Arc::new(std::sync::Mutex::new(fake::items(1))));
    let mut page = RecyclePage::default();
    page.set_items(fake::items(3), vec![]);
    bin.service().empty(0);
    entered.recv_timeout(Duration::from_secs(5)).unwrap();
    release.send(Err(BinError::Failed(-7))).unwrap();
    let result = wait_for(|| bin.service().take_results().pop());
    assert!(matches!(
        result,
        BinEvent::Emptied(Err(BinError::Failed(-7)))
    ));
    bin.after_empty(&mut page, false, true);
    assert_eq!(page.items.len(), 3);
    let BinEvent::Listing { items, .. } = wait_for(|| bin.service().take_results().pop()) else {
        panic!("missing reload")
    };
    assert_eq!(items.len(), 1);
}

#[test]
fn two_bin_windows_clear_old_rows_and_only_accept_the_new_generation() {
    let old = fake::items(2);
    let shared = Arc::new(std::sync::Mutex::new(old.clone()));
    let (mut owner, entered, release) = slow_bin(shared.clone());
    let (mut other, _, _) = slow_bin(shared.clone());
    let stale = other.service().enumerate();
    owner.service().empty(0);
    entered.recv_timeout(Duration::from_secs(5)).unwrap();
    let mut arrival = old[0].clone();
    arrival.id = id(99); // Same name as a deleted item, different Shell identity.
    *shared.lock().unwrap() = vec![arrival.clone()];
    release.send(Ok(())).unwrap();
    assert!(matches!(
        wait_for(|| owner.service().take_results().pop()),
        BinEvent::Emptied(Ok(()))
    ));

    let ids = old.iter().map(|item| item.id.clone()).collect::<Vec<_>>();
    for (window, before) in [(&mut owner, Some(ids)), (&mut other, None)] {
        let mut page = RecyclePage::default();
        page.set_items(old.clone(), vec![]);
        let check = before.map(|ids| {
            EmptyCheck::start(window.worker().clone(), crate::workspace::PaneId(1), ids)
        });
        window.after_empty(&mut page, true, check.is_none());
        assert!(page.items.is_empty() && page.loaded);
        let events = wait_for(|| {
            let events = window.service().take_results();
            (!events.is_empty()).then_some(events)
        });
        let [BinEvent::Listing {
            generation, items, ..
        }] = events.as_slice()
        else {
            panic!("expected just the fresh listing")
        };
        assert!(*generation > stale);
        if let Some(check) = check {
            assert_eq!(check.outcome(&events[0]), Some(true));
        }
        page.set_items(items.clone(), vec![]);
        assert_eq!(page.items[0].id, arrival.id);
    }
}

#[test]
fn partial_empty_is_checked_even_after_leaving_the_bin() {
    let mut window = bin();
    window.factory = Some(Box::new(|| {
        Ok(Box::new(fake::FakeBin {
            items: fake::items(1),
        }))
    }));
    let check = EmptyCheck::start(
        window.worker().clone(),
        crate::workspace::PaneId(1),
        vec![id(0)],
    );
    window.shutdown();
    assert!(!wait_for(|| check.poll_closed_pane()));
}

#[test]
fn partial_empty_reports_a_surviving_identity_even_after_shell_success() {
    let mut window = bin();
    window.factory = Some(Box::new(|| {
        Ok(Box::new(fake::FakeBin {
            items: fake::items(1),
        }))
    }));
    let mut page = RecyclePage::default();
    page.set_items(fake::items(2), vec![]);
    let check = EmptyCheck::start(
        window.worker().clone(),
        crate::workspace::PaneId(1),
        vec![id(0), id(1)],
    );
    window.after_empty(&mut page, true, false);
    let event = wait_for(|| window.service().take_results().pop());
    assert_eq!(check.outcome(&event), Some(false));
    let BinEvent::Listing { items, .. } = event else {
        panic!("missing reload")
    };
    page.set_items(items, vec![]);
    assert_eq!(page.items.len(), 1);
}
