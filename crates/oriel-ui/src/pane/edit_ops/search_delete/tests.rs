use super::*;
use oriel_ops::jobs::NOT_RECYCLABLE;
use std::cell::Cell;

const FILE: &str = r"D:\somewhere\notes.txt";

thread_local! {
    static ANSWER: Cell<Option<(u64, DeleteAnswer)>> = const { Cell::new(None) };
}

fn request() -> SearchDelete {
    ANSWER.set(None);
    SearchDelete::new(7, FILE.into(), false, |ticket, answer| {
        assert!(ANSWER.replace(Some((ticket, answer))).is_none());
    })
}

fn finish(success: bool, cancelled: bool, errors: &[OpError]) -> Option<(Target, SearchDelete)> {
    request().finish(
        crate::workspace::PaneId(1),
        ViewMode::Details,
        success,
        cancelled,
        errors,
    )
}

#[test]
fn the_main_window_receives_only_a_recycle_job_for_the_confirmed_path() {
    let job = request().start(|spec| {
        let JobSpec::Delete { paths, recycle } = spec else {
            panic!("unexpected operation");
        };
        assert!(recycle);
        assert_eq!(paths, [PathBuf::from(FILE)]);
        Some(9)
    });
    assert_eq!(job.unwrap().0, 9);
}

#[test]
fn success_is_reported_without_a_selection_or_retry() {
    assert!(finish(true, false, &[]).is_none());
    assert_eq!(ANSWER.get(), Some((7, DeleteAnswer::Deleted)));
}

#[test]
fn a_failed_job_is_reported() {
    assert!(finish(false, false, &[OpError::new(5, FILE, "")]).is_none());
    assert_eq!(ANSWER.get(), Some((7, DeleteAnswer::Failed)));
}

#[test]
fn failure_to_start_is_reported() {
    assert!(request().start(|_| None).is_none());
    assert_eq!(ANSWER.get(), Some((7, DeleteAnswer::Failed)));
}

#[test]
fn cancellation_cannot_prompt_for_permanent_deletion() {
    let refused = OpError::new(NOT_RECYCLABLE, FILE, "");
    assert!(finish(false, true, &[refused]).is_none());
    assert_eq!(ANSWER.get(), Some((7, DeleteAnswer::Cancelled)));
}

#[test]
fn refusal_for_a_different_path_cannot_authorize_a_retry() {
    let other = OpError::new(NOT_RECYCLABLE, r"D:\other", "");
    assert!(finish(false, false, &[other]).is_none());
    assert_eq!(ANSWER.get(), Some((7, DeleteAnswer::Failed)));
}

fn retry() -> SearchDelete {
    let error = OpError::new(NOT_RECYCLABLE, FILE, "");
    let (target, retry) = finish(false, false, &[error]).unwrap();
    assert_eq!(target.paths(), [PathBuf::from(FILE)]);
    assert!(target.first_position.is_none());
    assert_eq!(ANSWER.get(), None);
    retry
}

#[test]
fn cancelling_the_second_prompt_is_not_reported_as_a_failure() {
    drop(retry());
    assert_eq!(ANSWER.get(), Some((7, DeleteAnswer::Cancelled)));
}

#[test]
fn a_confirmed_retry_that_cannot_start_is_a_failure() {
    assert!(retry().start(|_| None).is_none());
    assert_eq!(ANSWER.get(), Some((7, DeleteAnswer::Failed)));
}

#[test]
fn only_the_confirmed_retry_is_permanent() {
    let job = retry().start(|spec| {
        assert!(matches!(spec, JobSpec::Delete { recycle: false, .. }));
        Some(10)
    });
    assert_eq!(job.unwrap().0, 10);
}
