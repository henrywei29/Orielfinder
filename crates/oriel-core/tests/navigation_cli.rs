use oriel_core::cli::Cli;
fn parse(args: &[&str]) -> Result<Cli, String> {
    Cli::parse(args.iter().map(Into::into))
}
#[test]
fn nav_bench_requires_evidence_and_exclusive_exit_mode() {
    let c = parse(&["--nav-bench", "C:\\one;D:\\中文", "--out", "evidence.jsonl"]).unwrap();
    assert_eq!(c.nav_bench.len(), 2);
    for args in [
        vec!["--nav-bench", "C:\\one"],
        vec![
            "--nav-bench",
            "C:\\one",
            "--out",
            "x",
            "--exit-after-ms",
            "1",
        ],
        vec![
            "--nav-bench",
            "C:\\one",
            "--out",
            "x",
            "--exit-after-first-frame",
        ],
        vec![
            "--nav-bench",
            "C:\\one",
            "--out",
            "x",
            "--scroll-bench",
            "D:\\two",
        ],
        vec!["--nav-bench", "C:\\one;", "--out", "x"],
    ] {
        assert!(parse(&args).is_err());
    }
}
#[cfg(not(feature = "release"))]
#[test]
fn one_opt_in_test_hook_is_strictly_parsed() {
    let c = parse(&[
        "--test-hook",
        "select=中文.txt;refresh_after_ms=500;no_watch",
    ])
    .unwrap();
    let hook = c.test_hook.unwrap();
    assert_eq!(hook.select.as_deref(), Some("中文.txt"));
    assert_eq!(hook.refresh_after_ms, Some(500));
    assert!(hook.no_watch);
    assert!(parse(&["--test-hook", "unknown=1"]).is_err());
}
