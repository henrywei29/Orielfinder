use oriel_preview::media::{
    aspect_fit, duration_label, is_ended, kind, progress, seek_time, time_label, Kind, Phase,
    Player, Transport,
};
use std::{path::Path, time::Duration};

#[test]
fn formats_metadata_duration_and_transport_time() {
    for (seconds, metadata, transport) in [
        (0, "00:00:00", "0:00"),
        (59, "00:00:59", "0:59"),
        (60, "00:01:00", "1:00"),
        (3599, "00:59:59", "59:59"),
        (3600, "01:00:00", "1:00:00"),
        (40_001, "11:06:41", "11:06:41"),
    ] {
        assert_eq!(duration_label(seconds), metadata);
        assert_eq!(time_label(seconds as f64 + 0.75), transport);
    }
}

#[test]
fn content_type_takes_precedence_over_extension() {
    assert_eq!(
        kind(Path::new("clip.MOV"), "application/octet-stream"),
        Kind::Video
    );
    assert_eq!(kind(Path::new("clip.mp4"), "audio/mp4"), Kind::Audio);
    assert_eq!(kind(Path::new("track.mp3"), "VIDEO/mp4"), Kind::Video);
    assert_eq!(kind(Path::new("track.wav"), ""), Kind::Audio);
}

#[test]
fn fits_video_without_stretching_or_exceeding_panel_height() {
    assert_eq!(
        aspect_fit([1920, 1080], [0.0, 0.0, 800.0, 500.0], 360.0),
        [80.0, 70.0, 720.0, 430.0]
    );
    assert_eq!(
        aspect_fit([0, 0], [0.0, 0.0, 100.0, 100.0], 360.0),
        [0.0; 4]
    );
}

#[test]
fn clamps_progress_and_uses_the_paused_end_fallback() {
    assert_eq!(progress(2.5, 10.0), 0.25);
    assert_eq!(progress(11.0, 10.0), 1.0);
    assert_eq!(progress(f64::NAN, 10.0), 0.0);
    assert_eq!(seek_time(500.0, 100.0, 300.0, 10.0), 10.0);
    assert_eq!(seek_time(200.0, 100.0, 300.0, 10.0), 5.0);
    assert!(!is_ended(false, 10.0, 10.0));
    assert!(!is_ended(true, 9.99, 10.0));
    assert!(!is_ended(true, 0.0, 0.0));
    assert!(is_ended(true, 10.0, 10.0));
}

#[test]
fn player_transitions_follow_transport_events_and_an_injected_clock() {
    let mut p = Player::default();
    let mut engine = FakeEngine::default();
    assert_eq!(p.phase(), Phase::Poster);
    engine.send(p.play());
    assert_eq!(p.phase(), Phase::Loading);
    engine.send(p.play());
    p.playing();
    assert!(p.sample_due(Duration::ZERO));
    assert!(!p.sample_due(Duration::from_millis(499)));
    assert!(p.sample_due(Duration::from_millis(500)));
    engine.send(p.pause());
    p.paused();
    assert_eq!(p.phase(), Phase::Paused);
    assert!(!p.sample_due(Duration::from_secs(1)));
    engine.send(p.play());
    p.playing();
    p.ended();
    assert_eq!(p.phase(), Phase::Ended);
    engine.send(p.release());
    assert_eq!(p.phase(), Phase::Poster);
    assert_eq!(
        engine.0,
        [
            Transport::Open,
            Transport::Pause,
            Transport::Resume,
            Transport::Release
        ]
    );
}

#[test]
fn paused_seek_can_finish_before_pending_play_resumes() {
    let mut player = Player::default();
    let mut engine = FakeEngine::default();
    engine.send(player.play());
    player.playing();
    engine.send(player.pause());
    player.paused();

    assert_eq!(player.seek(10.0, 20.0), Some(Transport::Seek(10.0)));
    assert_eq!(player.phase(), Phase::Paused);
    assert_eq!(player.seek(11.0, 20.0), None);
    assert_eq!(player.seek(12.0, 20.0), None);
    engine.send(player.play());
    assert_eq!(engine.0, [Transport::Open, Transport::Pause]);
    assert_eq!(player.seeked(), Some(Transport::Seek(12.0)));
    assert_eq!(player.phase(), Phase::Paused);
    assert_eq!(player.seeked(), Some(Transport::Resume));
    player.playing();
    assert_eq!(player.phase(), Phase::Playing);
    assert!(player.sample_due(Duration::from_secs(2)));
}

#[test]
fn selection_releases_from_every_state_and_discards_late_playing() {
    for phase in [
        Phase::Poster,
        Phase::Loading,
        Phase::Playing,
        Phase::Paused,
        Phase::Ended,
        Phase::Error,
    ] {
        let mut p = Player::default();
        if phase != Phase::Poster {
            p.play();
        }
        match phase {
            Phase::Playing => p.playing(),
            Phase::Paused => {
                p.playing();
                p.paused();
            }
            Phase::Ended => p.ended(),
            Phase::Error => p.failed(),
            _ => (),
        }
        assert_eq!(p.phase(), phase);
        assert_eq!(
            p.release(),
            (phase != Phase::Poster).then_some(Transport::Release)
        );
        p.playing();
        assert_eq!(p.phase(), Phase::Poster);
    }
}

#[derive(Default)]
struct FakeEngine(Vec<Transport>);

impl FakeEngine {
    fn send(&mut self, command: Option<Transport>) {
        self.0.extend(command);
    }
}
