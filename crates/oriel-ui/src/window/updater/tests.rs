use super::*;

fn version(patch: u16) -> Version {
    Version {
        major: 2,
        minor: 0,
        patch,
    }
}

#[test]
fn manual_install_during_a_transfer_opens_confirmation_immediately() {
    assert!(!dev_auto_confirm());
    let dir = oriel_core::test_root::TestDir::new("imp065", "manual");
    let path = dir.path().join("package.test");
    std::fs::write(&path, []).unwrap();
    let manifest = test_manifest();
    let transfer = Transfer::track(&oriel_ops::jobs::JobSpec::Copy {
        sources: vec![],
        dest: dir.path().to_owned(),
    })
    .unwrap();
    {
        let mut s = lock_state();
        s.notices.pending = Some(UpdateNotice::Downloaded(manifest.version));
        s.status = Status::Downloaded {
            manifest,
            path: path.clone(),
            can_install: true,
        };
    }
    start_download_or_install();
    let mut s = lock_state();
    let status = std::mem::replace(&mut s.status, Status::Unchecked);
    let pending = s.notices.pending.take();
    drop(s);
    drop(transfer);
    assert!(matches!(status, Status::ConfirmingInstall { path: p, .. } if p == path));
    assert_eq!(pending, None);
}

#[test]
fn manual_checks_are_silent() {
    let mut notices = Notices::new();
    notices.available(version(6), false);
    assert_eq!(notices.pending, None);
}

#[test]
fn another_auto_check_only_notifies_for_a_new_version() {
    let mut notices = Notices::new();
    notices.available(version(6), true);
    let offer = UpdateNotice::Available(version(6));
    assert_eq!(notices.next(false), Some(Prompt::Notify(offer)));
    assert_eq!(notices.next(false), None);
    notices.available(version(6), true);
    assert_eq!(notices.next(false), None);
    notices.available(version(7), true);
    assert_eq!(notices.pending, Some(UpdateNotice::Available(version(7))));
}

#[test]
fn verified_update_waits_for_last_transfer_then_uses_current_destination() {
    let mut notices = Notices::new();
    for settings_open in [true, false] {
        let ready = UpdateNotice::Downloaded(version(6));
        notices.pending = Some(ready);
        notices.transfers = 2;
        assert_eq!(notices.next(!settings_open), None);
        notices.transfers = 1;
        assert_eq!(notices.next(settings_open), None);
        notices.transfers = 0;
        let expected = if settings_open {
            Prompt::Confirm
        } else {
            Prompt::Notify(ready)
        };
        assert_eq!(notices.next(settings_open), Some(expected));
        assert_eq!(notices.next(settings_open), None);
    }
}

#[test]
fn dismissed_version_stays_quiet_even_if_downloaded_from_settings() {
    let mut notices = Notices::new();
    notices.dismiss(UpdateNotice::Available(version(6)));
    notices.pending = Some(UpdateNotice::Downloaded(version(6)));
    assert_eq!(notices.next(false), None);
    notices.pending = Some(UpdateNotice::Downloaded(version(6)));
    assert_eq!(notices.next(true), Some(Prompt::Confirm));
}

#[test]
fn copy_move_and_extraction_are_tracked_until_the_job_is_dropped() {
    use oriel_ops::jobs::JobSpec;
    for spec in [
        JobSpec::Copy {
            sources: vec![],
            dest: "target".into(),
        },
        JobSpec::Move {
            sources: vec![],
            dest: "target".into(),
        },
        JobSpec::Extract {
            source: "archive".into(),
            parent: None,
            code_page: 0,
        },
    ] {
        assert!(Transfer::track(&spec).is_some());
    }
}

#[test]
fn ready_with_settings_open_goes_only_to_confirmation() {
    let mut notices = Notices::new();
    notices.pending = Some(UpdateNotice::Downloaded(version(6)));
    assert_eq!(notices.next(true), Some(Prompt::Confirm));
    assert_eq!(notices.next(false), None);
}

#[test]
fn only_the_latest_visible_main_receives_the_notice() {
    assert_eq!(notice_target([(8, false), (7, true), (2, true)]), Some(7));
    assert_eq!(notice_target([(8, false), (7, false)]), None);
}

fn test_manifest() -> Manifest {
    let data = br#"{"schema":1,"version":"2.0.6","released":"2027-01-10","notes":{"en":"Test"},
        "installer":{"url":"http://127.0.0.1:8123/setup.exe","size":1,
        "sha256":"0000000000000000000000000000000000000000000000000000000000000000"}}"#;
    update::manifest::parse_manifest(data, update::active_policy(false)).unwrap()
}

#[test]
fn clicks_only_act_on_matching_status_and_version() {
    let offer = UpdateNotice::Available(version(6));
    let ready = UpdateNotice::Downloaded(version(6));
    let manifest = test_manifest();
    let available = Status::Available {
        manifest: manifest.clone(),
        can_install: true,
    };
    assert_eq!(click_action(offer, &available), Some(Click::Download));
    assert_eq!(click_action(ready, &available), None);
    assert_eq!(
        click_action(UpdateNotice::Available(version(7)), &available),
        None
    );
    let downloaded = Status::Downloaded {
        manifest: manifest.clone(),
        path: "fixture".into(),
        can_install: true,
    };
    assert_eq!(click_action(offer, &downloaded), None);
    assert_eq!(click_action(ready, &downloaded), Some(Click::Confirm));
    for failure in [
        Status::VerifyFailed {
            manifest: manifest.clone(),
            can_install: true,
            reason: FailKind::Hash,
            detail: String::new(),
        },
        Status::DownloadFailed {
            manifest,
            can_install: true,
            reason: FailKind::Network,
            detail: String::new(),
        },
    ] {
        assert_eq!(click_action(offer, &failure), None);
        assert_eq!(click_action(ready, &failure), None);
    }
}
