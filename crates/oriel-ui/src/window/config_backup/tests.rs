use super::*;
#[test]
fn busy_lease_release_never_clears_a_later_job() {
    let mut m = Model::default();
    let first = m.begin().unwrap();
    assert!(m.begin().is_none());
    m.release(first);
    let second = m.begin().unwrap();
    m.release(first);
    assert_eq!(m.current, Some(second));
    m.release(second);
    assert!(m.current.is_none());
}
#[test]
fn backup_controls_follow_busy_state_and_localized_results() {
    let mut controls = vec![
        crate::controls::Control::new(
            "general.backupExport",
            "Export",
            crate::controls::Kind::Button(crate::controls::ButtonStyle::Normal),
        ),
        crate::controls::Control::new(
            "general.backupImport",
            "Import",
            crate::controls::Kind::Button(crate::controls::ButtonStyle::Normal),
        ),
    ];
    // Exercise decoration using the real process model, then release this lease.
    let id = model().begin().unwrap();
    decorate(&mut controls);
    assert!(controls.iter().all(|c| !c.enabled));
    model().release(id);
    decorate(&mut controls);
    assert!(controls.iter().all(|c| c.enabled));
}
