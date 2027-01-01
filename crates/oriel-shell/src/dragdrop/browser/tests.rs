use super::*;
use crate::dragdrop::{resolve_effect, Keys, DOWNLOAD_EFFECTS, DROPEFFECT_NONE};
use std::{cell::RefCell, panic::catch_unwind};
use windows::Win32::Foundation::E_FAIL;

#[test]
fn fresh_press_must_still_be_held_over_the_same_browser_thread() {
    let age = Duration::from_millis(300);
    assert!(ready(2, 2, true, age));
    assert!(!ready(2, 2, false, age));
    assert!(!ready(2, 3, true, age));
    assert!(!ready(0, 0, true, age));
    assert!(!ready(2, 2, true, age + Duration::from_nanos(1)));
}

struct MarkDrop<'a>(&'a RefCell<Vec<&'static str>>, &'static str);

impl Drop for MarkDrop<'_> {
    fn drop(&mut self) {
        self.0.borrow_mut().push(self.1);
    }
}

#[test]
fn data_and_input_are_released_in_order_even_after_a_drag_error_or_panic() {
    let calls = RefCell::new(Vec::new());
    let busy = AtomicBool::new(false);
    for outcome in ["copy", "cancel", "error", "panic"] {
        calls.borrow_mut().clear();
        let result = catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _active = ActiveDrag::claim(&busy).unwrap();
            run_attached(
                || {
                    calls.borrow_mut().push("prepare");
                    Ok(MarkDrop(&calls, "release data"))
                },
                || {
                    calls.borrow_mut().push("recheck");
                    true
                },
                || {
                    calls.borrow_mut().push("attach");
                    Some(MarkDrop(&calls, "detach"))
                },
                |_| {
                    calls.borrow_mut().push("drag");
                    assert!(ActiveDrag::claim(&busy).is_none());
                    match outcome {
                        "copy" => Ok(DOWNLOAD_EFFECTS),
                        "cancel" => Ok(DROPEFFECT_NONE),
                        "error" => Err(E_FAIL.into()),
                        _ => panic!("a drag panicked"),
                    }
                },
            )
        }));
        match outcome {
            "copy" => assert_eq!(result.unwrap(), Ok(Some(DOWNLOAD_EFFECTS))),
            "cancel" => assert_eq!(result.unwrap(), Ok(Some(0))),
            "error" => assert_eq!(result.unwrap(), Err(E_FAIL.into())),
            _ => assert!(result.is_err()),
        }
        assert_eq!(
            *calls.borrow(),
            [
                "prepare",
                "recheck",
                "attach",
                "drag",
                "detach",
                "release data"
            ]
        );
        assert!(ActiveDrag::claim(&busy).is_some());
    }
}

#[test]
fn failed_preparation_recheck_or_attach_never_runs_the_drag() {
    for stop in ["prepare", "recheck", "attach"] {
        let calls = RefCell::new(Vec::new());
        let result = run_attached(
            || {
                calls.borrow_mut().push("prepare");
                if stop == "prepare" {
                    Err(E_FAIL.into())
                } else {
                    Ok(())
                }
            },
            || {
                calls.borrow_mut().push("recheck");
                stop != "recheck"
            },
            || {
                calls.borrow_mut().push("attach");
                (stop != "attach").then_some(())
            },
            |_| panic!("an invalid drag must not reach OLE"),
        );
        match stop {
            "prepare" => {
                assert!(result.is_err());
                assert_eq!(*calls.borrow(), ["prepare"]);
            }
            "recheck" => {
                assert_eq!(result, Ok(None));
                assert_eq!(*calls.borrow(), ["prepare", "recheck"]);
            }
            _ => {
                assert_eq!(result, Ok(None));
                assert_eq!(*calls.borrow(), ["prepare", "recheck", "attach"]);
            }
        }
    }
}

#[test]
fn source_drops_on_release_and_cancels_on_escape_or_watchdog_timeout() {
    let state = Arc::<ButtonState>::default();
    let source: IDropSource = DropSource(state.clone()).into();
    // SAFETY: calls the local test COM object directly, with no hook or native drag.
    unsafe {
        assert_eq!(source.QueryContinueDrag(false, MK_LBUTTON), S_OK);
        assert_eq!(
            source.QueryContinueDrag(false, MODIFIERKEYS_FLAGS(0)),
            DRAGDROP_S_DROP
        );
        assert_eq!(
            source.QueryContinueDrag(true, MK_LBUTTON),
            DRAGDROP_S_CANCEL
        );
        state.timed_out.store(true, Ordering::Release);
        assert_eq!(
            source.QueryContinueDrag(false, MK_LBUTTON),
            DRAGDROP_S_CANCEL
        );
    }
}

#[test]
fn watchdog_waits_for_four_hundred_milliseconds_of_release() {
    let start = Instant::now();
    let mut released = None;
    let mut sample =
        |ms, left| release_timed_out(&mut released, left, start + Duration::from_millis(ms));
    assert!(!sample(0, true));
    assert!(!sample(1, false));
    assert!(!sample(400, false));
    assert!(!sample(401, true));
    assert!(!sample(402, false));
    assert!(!sample(801, false));
    assert!(sample(802, false));
}

#[test]
fn downloads_offer_only_copy_even_on_the_same_volume() {
    assert_eq!(DOWNLOAD_EFFECTS, crate::clipboard::DROPEFFECT_COPY);
    for same_volume in [true, false] {
        assert_eq!(
            resolve_effect(Keys::default(), same_volume, DOWNLOAD_EFFECTS),
            DOWNLOAD_EFFECTS
        );
        assert_eq!(
            resolve_effect(
                Keys {
                    shift: true,
                    ..Keys::default()
                },
                same_volume,
                DOWNLOAD_EFFECTS
            ),
            DROPEFFECT_NONE
        );
    }
}
