use super::*;

#[test]
fn progress_is_monotonic_and_generation_scoped() {
    let mut p = Progress::new(11);
    assert!(p.apply(11, Stage::Copying(25, 100)));
    assert_eq!(p.stage.value(), 0.25);
    assert!(p.apply(11, Stage::Checking));
    assert!(!p.apply(11, Stage::Copying(100, 100)));
    assert!(!p.apply(10, Stage::Ready));
    assert!(p.apply(11, Stage::Queued));
    assert!(p.apply(11, Stage::Converting));
    assert!(p.apply(11, Stage::Opening));
    assert!(p.apply(11, Stage::Exporting(16)));
    assert!(!p.apply(11, Stage::Exporting(8)));
    assert_eq!(p.stage.detail(), Detail::Exported(16));
    assert!(p.apply(11, Stage::Ready));
    assert_eq!(p.stage.value(), 5.);
}

#[test]
fn timeout_and_failure_selection() {
    assert!(!timed_out(Duration::from_millis(44_999)));
    assert!(timed_out(Duration::from_secs(45)));
    for (reason, modern, legacy) in [
        (Failure::Convert, FailureText::Modern, FailureText::Legacy),
        (
            Failure::UserAppRunning,
            FailureText::UserAppRunning(App::Word),
            FailureText::UserAppRunning(App::PowerPoint),
        ),
        (
            Failure::TooLarge,
            FailureText::TooLarge,
            FailureText::TooLarge,
        ),
        (Failure::Unsafe, FailureText::Unsafe, FailureText::Unsafe),
        (Failure::Timeout, FailureText::Modern, FailureText::Legacy),
    ] {
        assert_eq!(reason.text(Format::Docx), modern);
        assert_eq!(reason.text(Format::Ppt), legacy);
    }
    assert!(Failure::HostLost.retry());
    assert!(Failure::Timeout.retry());
    assert!(Failure::UserAppRunning.retry());
    assert!(!Failure::Convert.retry());
}

#[test]
fn only_the_newest_warm_session_keeps_the_long_idle() {
    let newest = Instant::now();
    let older = newest - Duration::from_secs(5);
    assert_eq!(idle_limit(newest, newest, IDLE), IDLE);
    assert_eq!(idle_limit(older, newest, IDLE), SECONDARY_IDLE);
    // A Dev test idle shorter than the secondary limit applies to every session.
    let short = Duration::from_millis(500);
    assert_eq!(idle_limit(older, newest, short), short);
    assert_eq!(idle_limit(newest, newest, short), short);
}

#[test]
fn ownership_policy_covers_activation_reuse_and_quit() {
    use Decision::*;
    for app in App::ALL {
        assert_eq!(activation(app, false), Create);
        assert_eq!(
            activation(app, true),
            if app == App::PowerPoint {
                Refuse
            } else {
                Create
            }
        );
        for quitting in [false, true] {
            assert_eq!(retained(false, quitting), ReleaseWithoutQuit);
            assert_eq!(
                retained(true, quitting),
                if quitting { Quit } else { Reuse }
            );
        }
    }
}

#[test]
fn cache_shares_jobs_invalidates_and_evicts_four_idle_lru() {
    let mut c = Cache::<u32>::default();
    let key = |name: &str, size| Key::new(name.into(), size, 11);
    let a = key("C:\\A.doc", 1);
    assert_eq!(a, key("c:\\a.DOC", 1));
    assert_ne!(a, key("c:\\a.DOC", 2));
    assert_ne!(a, Key::new("C:\\A.doc".into(), 1, 12));
    assert!(c.request(a.clone()).1);
    assert!(!c.request(a.clone()).1);
    assert_eq!(c.release(&a), None);
    assert_eq!(c.release(&a), Some(Phase::Queued));
    assert!(c.request(a.clone()).1);
    assert!(c.start(&a));
    assert_eq!(c.release(&a), Some(Phase::Started));
    assert_eq!(c.finish(&a, Some(0)), Vec::<u32>::new());
    assert_eq!(c.get(&a), Some(&0));
    for i in 1..=5 {
        let k = key(&format!("C:\\{i}.doc"), 1);
        c.request(k.clone());
        c.start(&k);
        assert!(c.finish(&k, Some(i)).is_empty());
        let (_, removed) = c.trim_after_release(&k);
        if i <= 3 {
            assert!(removed.is_empty());
        } else {
            assert_eq!(removed, vec![i - 4]);
        }
    }
    assert_eq!(c.invalidate(&key("C:\\5.doc", 2)), vec![5]);
    assert!(c.get(&key("C:\\5.doc", 1)).is_none());
    let bad = key("C:\\bad.doc", 1);
    c.request(bad.clone());
    c.start(&bad);
    assert!(c.finish(&bad, None).is_empty());
    assert!(c.request(bad).1);
}

#[test]
fn active_reader_does_not_use_an_idle_cache_slot() {
    let mut cache = Cache::default();
    let active = Key::new(r"C:\active.docx".into(), 1, 1);
    cache.request(active.clone());
    cache.start(&active);
    cache.finish(&active, Some(0));
    for index in 1..=4 {
        let key = Key::new(format!("C:\\{index}.docx"), 1, 1);
        cache.request(key.clone());
        cache.start(&key);
        cache.finish(&key, Some(index));
        assert!(cache.trim_after_release(&key).1.is_empty());
    }
    assert_eq!(cache.get(&active), Some(&0));
    assert_eq!(cache.trim_after_release(&active).1, [0]);
}
