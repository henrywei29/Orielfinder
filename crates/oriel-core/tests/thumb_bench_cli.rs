use oriel_core::{cli::Cli, view_mode::ViewMode};
use std::ffi::OsString;
fn parse(args: &[&str]) -> Result<Cli, String> {
    Cli::parse(args.iter().map(OsString::from))
}
#[test]
fn thumbnail_ui_bench_requires_isolation_output_folder_and_icon_view() {
    let c = parse(&[
        "--new-instance",
        "--thumb-bench-ui",
        "D:/photos",
        "--out",
        "o.jsonl",
    ])
    .unwrap();
    assert_eq!(c.thumb_bench_ui, Some("D:/photos".into()));
    assert_eq!(c.view, Some(ViewMode::IconMedium));
    assert!(c.folder.is_none());
    for (name, mode) in [
        ("small", ViewMode::IconSmall),
        ("medium", ViewMode::IconMedium),
        ("large", ViewMode::IconLarge),
        ("xlarge", ViewMode::IconExtraLarge),
        ("5", ViewMode::IconExtraLarge),
    ] {
        assert_eq!(
            parse(&[
                "--view",
                name,
                "--thumb-bench-ui",
                "D:/photos",
                "--out",
                "o",
                "--new-instance"
            ])
            .unwrap()
            .view,
            Some(mode)
        );
    }
    for args in [
        vec!["--thumb-bench-ui"],
        vec!["--thumb-bench-ui", "D:/photos", "--out", "o"],
        vec!["--thumb-bench-ui", "D:/photos", "--new-instance"],
        vec![
            "--new-instance",
            "--thumb-bench-ui",
            "D:/photos",
            "--out",
            "o",
            "--view",
            "details",
        ],
        vec![
            "--new-instance",
            "--thumb-bench-ui",
            "D:/photos",
            "--out",
            "o",
            "D:/other",
        ],
        vec![
            "--new-instance",
            "--thumb-bench-ui",
            "D:/photos",
            "--out",
            "o",
            "--scroll-bench",
            "D:/other",
        ],
        vec![
            "--new-instance",
            "--thumb-bench-ui",
            "D:/photos",
            "--out",
            "o",
            "--nav-bench",
            "D:/other",
        ],
        vec![
            "--new-instance",
            "--thumb-bench-ui",
            "D:/photos",
            "--out",
            "o",
            "--exit-after-ms",
            "1",
        ],
        vec![
            "--new-instance",
            "--thumb-bench-ui",
            "D:/photos",
            "--out",
            "o",
            "--exit-after-first-frame",
        ],
        vec![
            "--new-instance",
            "--thumb-bench-ui",
            "D:/photos",
            "--out",
            "o",
            "--thumb-bench-ui",
            "D:/other",
        ],
    ] {
        assert!(parse(&args).is_err(), "{args:?}");
    }
}
