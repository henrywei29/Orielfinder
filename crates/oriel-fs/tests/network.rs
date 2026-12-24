use oriel_core::location::VirtualLocation;
use oriel_fs::{network, CancellationToken, ErrorKind};
use std::{
    path::Path,
    time::{Duration, Instant},
};

#[test]
fn localhost_and_loopback_shares_filter_admin_shares() {
    let mut errors = Vec::new();
    for server in [r"\\localhost", r"\\127.0.0.1"] {
        let location = VirtualLocation::parse(server).unwrap();
        match network::shares(&location, &CancellationToken::default()) {
            Ok(Some(names)) => {
                assert!(names.iter().all(|n| !n.ends_with('$')));
                eprintln!("{server}: {} visible disk shares", names.len());
            }
            other => errors.push(format!("{server}: {other:?}")),
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("; "));
}
#[test]
fn test_net_dead_server_finishes_in_two_and_a_half_seconds() {
    let start = Instant::now();
    let result = network::probe_path(
        Path::new(r"\\192.0.2.1\unreachable"),
        &CancellationToken::default(),
    );
    assert_eq!(result.unwrap_err().kind, ErrorKind::ServerNoAnswer);
    assert!(
        start.elapsed() <= Duration::from_millis(2500),
        "{:?}",
        start.elapsed()
    );
    eprintln!(
        "TEST-NET no answer: {:.3} ms",
        start.elapsed().as_secs_f64() * 1000.
    );
}
