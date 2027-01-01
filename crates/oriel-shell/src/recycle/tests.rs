use super::*;
use crate::lock;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

#[test]
fn skipped_cancelled_and_pending_shell_statuses_are_not_success() {
    use windows::Win32::{
        Foundation::{E_FAIL, S_FALSE, S_OK},
        UI::Shell::{
            COPYENGINE_E_USER_CANCELLED, COPYENGINE_S_COLLISIONRESOLVED,
            COPYENGINE_S_DONT_PROCESS_CHILDREN, COPYENGINE_S_PENDING, COPYENGINE_S_USER_IGNORED,
        },
    };
    for (status, expected) in [
        (S_OK, Ok(())),
        // Windows 11 reports a whole-item restore out of the bin with this code.
        (COPYENGINE_S_DONT_PROCESS_CHILDREN, Ok(())),
        (COPYENGINE_S_COLLISIONRESOLVED, Ok(())),
        (E_FAIL, Err(BinError::Failed(E_FAIL.0))),
        (COPYENGINE_S_USER_IGNORED, Err(BinError::Aborted)),
        (COPYENGINE_E_USER_CANCELLED, Err(BinError::Aborted)),
        (
            COPYENGINE_S_PENDING,
            Err(BinError::Failed(COPYENGINE_S_PENDING.0)),
        ),
        (S_FALSE, Err(BinError::Failed(S_FALSE.0))),
    ] {
        assert_eq!(operation_status(status.0), expected);
    }
}

fn id(n: u8) -> BinItemId {
    BinItemId(Arc::from([n]))
}
fn item(n: u8, name: &str, deleted: Option<u64>) -> BinItem {
    BinItem {
        id: id(n),
        name: name.into(),
        original_folder: "D:\\original".into(),
        deleted,
        size: Some(12),
        type_text: String::new(),
        modified: None,
        is_folder: false,
    }
}

#[derive(Default)]
struct Fake {
    calls: Arc<Mutex<Vec<String>>>,
    touched: Arc<Mutex<Vec<BinItemId>>>,
    items: Vec<BinItem>,
    block: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
}
impl BinBackend for Fake {
    fn enumerate(&mut self, cancel: &dyn Fn() -> bool) -> Result<Vec<BinItem>, BinError> {
        lock(&self.calls).push("enumerate".into());
        if let Some((entered, release)) = self.block.take() {
            entered.send(()).unwrap();
            release.recv().unwrap();
        }
        if cancel() {
            lock(&self.calls).push("cancelled".into());
            Err(BinError::Cancelled)
        } else {
            Ok(self.items.clone())
        }
    }
    fn restore(&mut self, ids: &[BinItemId]) -> Vec<ItemResult> {
        self.mutate("restore", ids)
    }
    fn delete(&mut self, ids: &[BinItemId]) -> Vec<ItemResult> {
        self.mutate("delete", ids)
    }
    fn empty(&mut self, _: isize) -> Result<(), BinError> {
        lock(&self.calls).push("empty".into());
        Err(BinError::Failed(-7))
    }
    fn totals(&mut self) -> Result<BinTotals, BinError> {
        lock(&self.calls).push("totals".into());
        Ok(BinTotals {
            bytes: 24,
            items: 2,
        })
    }
    fn properties(&mut self, _: &BinItemId, _: isize) -> Result<(), BinError> {
        lock(&self.calls).push("properties".into());
        Err(BinError::Stale)
    }
    fn skipped(&self) -> usize {
        2
    }
}
impl Fake {
    fn mutate(&mut self, call: &str, ids: &[BinItemId]) -> Vec<ItemResult> {
        lock(&self.calls).push(call.into());
        lock(&self.touched).extend_from_slice(ids);
        ids.iter()
            .map(|id| ItemResult {
                id: id.clone(),
                result: match id.0.first() {
                    Some(1) => Ok(Some("D:\\original\\one.txt".into())),
                    Some(2) => Err(BinError::Stale),
                    _ => Err(BinError::Failed(-9)),
                },
            })
            .collect()
    }
}
fn service(fake: Fake) -> (RecycleService, mpsc::Receiver<()>) {
    let (tx, rx) = mpsc::channel();
    (
        RecycleService::start(Box::new(move || Ok(Box::new(fake))), move || {
            let _ = tx.send(());
        }),
        rx,
    )
}
fn events(service: &RecycleService, wake: &mpsc::Receiver<()>, count: usize) -> Vec<BinEvent> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut result = Vec::new();
    loop {
        result.extend(service.take_results());
        if result.len() >= count {
            return result;
        }
        wake.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
    }
}

#[test]
fn listing_is_sorted_and_lazy_and_reports_skips() {
    let (s, wake) = service(Fake {
        items: vec![
            item(1, "z", None),
            item(2, "b", Some(4)),
            item(3, "A", Some(4)),
            item(4, "c", Some(8)),
        ],
        ..Fake::default()
    });
    assert!(!s.is_started());
    let generation = s.enumerate();
    assert!(s.is_started());
    let results = events(&s, &wake, 1);
    let BinEvent::Listing {
        generation: g,
        items,
        skipped,
    } = &results[0]
    else {
        panic!("listing")
    };
    assert_eq!(*g, generation);
    assert_eq!(*skipped, 2);
    assert_eq!(
        items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
        ["c", "A", "b", "z"]
    );
    assert!(s.shutdown(Duration::from_secs(1)));
    assert!(s.shutdown(Duration::ZERO));
}

#[test]
fn empty_returns_before_the_ui_requests_totals() {
    let fake = Fake::default();
    let calls = fake.calls.clone();
    let (s, wake) = service(fake);
    s.empty(0);
    let result = events(&s, &wake, 1);
    assert!(matches!(
        result.as_slice(),
        [BinEvent::Emptied(Err(BinError::Failed(-7)))]
    ));
    assert_eq!(*lock(&calls), ["empty"]);
    s.totals();
    assert!(matches!(
        events(&s, &wake, 1).as_slice(),
        [BinEvent::Totals(Ok(_))]
    ));
}

#[test]
fn partial_mutations_and_requests_keep_order_and_refresh_totals() {
    let fake = Fake::default();
    let calls = fake.calls.clone();
    let (s, wake) = service(fake);
    s.restore(vec![id(1), id(2), id(3)]);
    s.delete(vec![id(1), id(2), id(3)]);
    s.empty(0);
    s.properties(id(1), 0);
    s.totals();
    let out = events(&s, &wake, 7);
    for (index, restore) in [(0, true), (2, false)] {
        let rows = match &out[index] {
            BinEvent::Restored(r) if restore => r,
            BinEvent::Deleted(r) if !restore => r,
            _ => panic!("mutation"),
        };
        assert_eq!(
            rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
            [id(1), id(2), id(3)]
        );
        assert!(rows[0].result.is_ok());
        assert_eq!(rows[1].result, Err(BinError::Stale));
        assert_eq!(rows[2].result, Err(BinError::Failed(-9)));
        assert!(matches!(out[index + 1], BinEvent::Totals(Ok(_))));
    }
    assert!(matches!(
        out[4],
        BinEvent::Emptied(Err(BinError::Failed(-7)))
    ));
    assert!(matches!(
        out[5],
        BinEvent::PropertiesFailed(BinError::Stale)
    ));
    assert!(matches!(out[6], BinEvent::Totals(Ok(_))));
    assert_eq!(
        *lock(&calls),
        [
            "restore",
            "totals",
            "delete",
            "totals",
            "empty",
            "properties",
            "totals"
        ]
    );
}

#[test]
fn factory_failure_answers_every_request() {
    let (tx, rx) = mpsc::channel();
    let s = RecycleService::start(Box::new(|| Err(BinError::Failed(-42))), move || {
        let _ = tx.send(());
    });
    s.restore(vec![id(1)]);
    s.delete(vec![id(2)]);
    s.empty(0);
    s.totals();
    s.properties(id(1), 0);
    s.enumerate();
    let out = events(&s, &rx, 8);
    for event in out {
        match event {
            BinEvent::Restored(rows) | BinEvent::Deleted(rows) => {
                assert_eq!(rows[0].result, Err(BinError::Unavailable(-42)))
            }
            BinEvent::Emptied(r) => assert_eq!(r, Err(BinError::Unavailable(-42))),
            BinEvent::Totals(r) => assert_eq!(r, Err(BinError::Unavailable(-42))),
            BinEvent::PropertiesFailed(e) | BinEvent::ListingFailed { error: e, .. } => {
                assert_eq!(e, BinError::Unavailable(-42))
            }
            _ => panic!("unexpected success"),
        }
    }
}

#[test]
fn second_enumeration_cancels_first() {
    let (entered, ready) = mpsc::channel();
    let (release, blocked) = mpsc::channel();
    let fake = Fake {
        items: vec![item(1, "a", Some(1))],
        block: Some((entered, blocked)),
        ..Fake::default()
    };
    let calls = fake.calls.clone();
    let (s, wake) = service(fake);
    s.enumerate();
    ready.recv_timeout(Duration::from_secs(2)).unwrap();
    let newest = s.enumerate();
    release.send(()).unwrap();
    let out = events(&s, &wake, 1);
    assert_eq!(out.len(), 1);
    assert!(matches!(out[0],BinEvent::Listing { generation,.. } if generation==newest));
    assert_eq!(*lock(&calls), ["enumerate", "cancelled", "enumerate"]);
}

#[test]
fn newer_request_drops_a_completed_undrained_listing() {
    let (s, wake) = service(Fake::default());
    s.enumerate();
    // Wake happens after insertion: the first result is certainly undrained.
    wake.recv_timeout(Duration::from_secs(2)).unwrap();
    let newest = s.enumerate();
    let out = events(&s, &wake, 1);
    assert_eq!(out.len(), 1);
    assert!(matches!(out[0],BinEvent::Listing{generation,..} if generation==newest));
}

#[test]
fn mutation_cancels_running_enumeration_and_keeps_its_own_results() {
    let (entered, ready) = mpsc::channel();
    let (release, blocked) = mpsc::channel();
    let fake = Fake {
        block: Some((entered, blocked)),
        ..Fake::default()
    };
    let calls = fake.calls.clone();
    let (s, wake) = service(fake);
    s.enumerate();
    ready.recv_timeout(Duration::from_secs(2)).unwrap();
    s.restore(vec![id(1)]);
    release.send(()).unwrap();
    let out = events(&s, &wake, 2);
    assert_eq!(out.len(), 2);
    assert!(matches!(out[0], BinEvent::Restored(_)));
    assert!(matches!(out[1], BinEvent::Totals(Ok(_))));
    assert_eq!(
        *lock(&calls),
        ["enumerate", "cancelled", "restore", "totals"]
    );
}

#[test]
fn shutdown_is_bounded_and_rejects_later_requests() {
    let (entered, ready) = mpsc::channel();
    let (release, blocked) = mpsc::channel();
    let (s, _) = service(Fake {
        block: Some((entered, blocked)),
        ..Fake::default()
    });
    s.enumerate();
    ready.recv_timeout(Duration::from_secs(2)).unwrap();
    let start = Instant::now();
    assert!(!s.shutdown(Duration::from_millis(15)));
    assert!(start.elapsed() < Duration::from_millis(250));
    s.restore(vec![id(1)]);
    release.send(()).unwrap();
    assert!(s.take_results().is_empty());
}

#[test]
fn equal_names_and_folders_keep_exact_identity_and_empty_original_path() {
    let a = item(1, "one.txt", Some(1));
    let b = item(2, "one.txt", Some(1));
    assert_ne!(a.id, b.id);
    assert_eq!(a.original_path(), b.original_path());
    let mut unknown = b.clone();
    unknown.original_folder = PathBuf::new();
    assert_eq!(unknown.original_path(), PathBuf::from("one.txt"));
    let fake = Fake {
        items: vec![a.clone(), b],
        ..Fake::default()
    };
    let touched = fake.touched.clone();
    let (s, wake) = service(fake);
    s.restore(vec![a.id.clone()]);
    let out = events(&s, &wake, 2);
    let BinEvent::Restored(rows) = &out[0] else {
        panic!("restore")
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, a.id);
    assert_eq!(*lock(&touched), [a.id]);
}

#[test]
fn only_well_formed_item_id_lists_reach_the_shell() {
    // Empty list (terminator only), one 4-byte item + terminator.
    assert!(BinItemId::from_bytes(&[0, 0]).is_well_formed());
    assert!(BinItemId::from_bytes(&[4, 0, 9, 9, 0, 0]).is_well_formed());
    for bad in [
        &[][..],
        &[0][..],
        &[1, 0, 0, 0][..],          // cb < 2
        &[4, 0, 9, 9][..],          // no terminator
        &[4, 0, 9, 9, 0, 0, 7][..], // trailing bytes
        &[9, 0, 1, 2, 3, 0, 0][..], // cb runs past the end
        &(5u64).to_le_bytes()[..],  // a fake backend id
    ] {
        assert!(!BinItemId::from_bytes(bad).is_well_formed(), "{bad:?}");
    }
}
