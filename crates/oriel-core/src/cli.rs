//! Command-line options, preserving native Windows paths.

use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::{ffi::OsString, path::PathBuf};
#[cfg(not(feature = "release"))]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TestHook {
    pub select: Option<String>,
    pub refresh_after_ms: Option<u64>,
    pub no_watch: bool,
    /// Opens the nav bar view menu after the first listing (screenshots).
    pub open_menu: bool,
    /// Expands every top-level folder of the first listing in Details (inline
    /// tree benchmarks / screenshots); a scroll bench waits for the children.
    pub expand_all: bool,
    /// Opens the F2 rename editor on the focused item after the first listing
    /// (rename smoke runs drive the EDIT with posted messages, no real input).
    pub rename: bool,
    /// Opens the Action Log page after the first listing (screenshots).
    pub action_log: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct Cli {
    pub nav_bench: Vec<PathBuf>,
    pub thumb_bench_ui: Option<PathBuf>,
    #[cfg(not(feature = "release"))]
    pub test_hook: Option<TestHook>,
    pub folder: Option<PathBuf>,
    pub out: Option<PathBuf>,
    pub exit_after_ms: Option<u64>,
    pub exit_after_first_frame: bool,
    pub mica: bool,
    pub new_instance: bool,
    pub scroll_bench: bool,
    pub scroll_frames: Option<usize>,
    pub scroll_speed: Option<f64>,
    /// `--view <details|list|miller|0..10>`: view for this run only (benchmarks); never persisted.
    pub view: Option<crate::view_mode::ViewMode>,
    #[cfg(not(feature = "release"))]
    pub crash_test: Option<String>,
}

impl Cli {
    /// Parse arguments after the executable name.
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let mut cli = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--nav-bench") => {
                    if !cli.nav_bench.is_empty() {
                        return Err("--nav-bench specified twice".into());
                    }
                    let value = args
                        .next()
                        .filter(|s| !s.to_string_lossy().starts_with('-'))
                        .ok_or("--nav-bench requires folders")?;
                    let units: Vec<_> = value.encode_wide().collect();
                    for path in units.split(|u| *u == 59) {
                        if path.is_empty() {
                            return Err("--nav-bench contains an empty folder".into());
                        }
                        cli.nav_bench.push(OsString::from_wide(path).into());
                    }
                }
                #[cfg(not(feature = "release"))]
                Some("--test-hook") => {
                    if cli.test_hook.is_some() {
                        return Err("--test-hook specified twice".into());
                    }
                    let value = args
                        .next()
                        .and_then(|v| v.into_string().ok())
                        .ok_or("--test-hook requires UTF-8 actions")?;
                    let mut hook = TestHook::default();
                    for action in value.split(';') {
                        if let Some(name) = action.strip_prefix("select=") {
                            hook.select = Some(name.into());
                        } else if let Some(ms) = action.strip_prefix("refresh_after_ms=") {
                            hook.refresh_after_ms =
                                Some(ms.parse().map_err(|_| "invalid test refresh delay")?);
                        } else if action == "no_watch" {
                            hook.no_watch = true;
                        } else if action == "open_menu" {
                            hook.open_menu = true;
                        } else if action == "expand_all" {
                            hook.expand_all = true;
                        } else if action == "rename" {
                            hook.rename = true;
                        } else if action == "action_log" {
                            hook.action_log = true;
                        } else {
                            return Err("unknown test hook action".into());
                        }
                    }
                    cli.test_hook = Some(hook);
                }
                Some(
                    "--out" | "--exit-after-ms" | "--scroll-bench" | "--scroll-frames"
                    | "--scroll-speed" | "--view" | "--thumb-bench-ui",
                ) => {
                    let flag = arg.to_str().unwrap();
                    let value = args
                        .next()
                        .filter(|v| !v.is_empty() && !v.to_string_lossy().starts_with('-'))
                        .ok_or_else(|| format!("{flag} requires a value"))?;
                    if flag == "--thumb-bench-ui" {
                        if cli.thumb_bench_ui.is_some() {
                            return Err("--thumb-bench-ui specified twice".into());
                        }
                        cli.thumb_bench_ui = Some(value.into());
                    } else if flag == "--out" {
                        cli.out = Some(value.into());
                    } else if flag == "--scroll-bench" {
                        if cli.folder.is_some() {
                            return Err("only one folder is accepted".into());
                        }
                        cli.folder = Some(value.into());
                        cli.scroll_bench = true;
                    } else if flag == "--scroll-frames" {
                        cli.scroll_frames = Some(
                            value
                                .to_str()
                                .and_then(|s| s.parse::<usize>().ok())
                                .filter(|n| *n >= 2)
                                .ok_or("--scroll-frames requires an integer >= 2")?,
                        );
                    } else if flag == "--view" {
                        if cli.view.is_some() {
                            return Err("--view specified twice".into());
                        }
                        cli.view = Some(
                            value
                                .to_str()
                                .and_then(parse_view)
                                .ok_or("--view requires details, list, miller, icon or 0..10")?,
                        );
                    } else if flag == "--scroll-speed" {
                        cli.scroll_speed = Some(
                            value
                                .to_str()
                                .and_then(|s| s.parse::<f64>().ok())
                                .filter(|v| v.is_finite() && *v > 0.0)
                                .ok_or("--scroll-speed requires positive finite DIP/s")?,
                        );
                    } else {
                        cli.exit_after_ms = Some(
                            value
                                .to_str()
                                .and_then(|s| s.parse::<u64>().ok())
                                .ok_or_else(|| {
                                    "--exit-after-ms requires an unsigned integer in milliseconds"
                                        .to_string()
                                })?,
                        );
                    }
                }
                Some("--exit-after-first-frame") => cli.exit_after_first_frame = true,
                Some("--mica") => cli.mica = true,
                Some("--new-instance") => cli.new_instance = true,
                #[cfg(not(feature = "release"))]
                Some("--crash-test") => {
                    let kind = args.next().ok_or("--crash-test requires panic or av")?;
                    match kind.to_str() {
                        Some("panic" | "av") => cli.crash_test = kind.into_string().ok(),
                        _ => return Err("--crash-test requires panic or av".into()),
                    }
                }
                _ if arg.to_string_lossy().starts_with('-') => {
                    return Err(format!("unknown flag: {}", arg.to_string_lossy()));
                }
                _ if cli.folder.is_some() => return Err("only one folder is accepted".into()),
                _ => cli.folder = Some(arg.into()),
            }
        }
        if !cli.nav_bench.is_empty()
            && (cli.out.is_none()
                || cli.scroll_bench
                || cli.folder.is_some()
                || cli.exit_after_ms.is_some()
                || cli.exit_after_first_frame)
        {
            return Err(
                "--nav-bench requires --out and cannot combine with folder, exit or scroll flags"
                    .into(),
            );
        }
        if cli.scroll_bench
            && (cli.out.is_none() || cli.exit_after_first_frame || cli.exit_after_ms.is_some())
        {
            return Err(
                "--scroll-bench requires --out and cannot be combined with exit flags".into(),
            );
        }
        if cli.scroll_frames.is_some() && !cli.scroll_bench {
            return Err("--scroll-frames requires --scroll-bench".into());
        }
        if cli.scroll_speed.is_some() && !cli.scroll_bench {
            return Err("--scroll-speed requires --scroll-bench".into());
        }
        if cli.view.is_some_and(|v| !v.is_folder_view()) {
            return Err("--view requires a folder view".into());
        }
        if cli.thumb_bench_ui.is_some() {
            if !cli.new_instance
                || cli.out.is_none()
                || cli.folder.is_some()
                || cli.scroll_bench
                || !cli.nav_bench.is_empty()
                || cli.exit_after_ms.is_some()
                || cli.exit_after_first_frame
            {
                return Err("--thumb-bench-ui requires --new-instance and --out; cannot combine with folder, exit or other benches".into());
            }
            if cli.view.is_some_and(|v| !v.is_icon()) {
                return Err("--thumb-bench-ui requires an icon view".into());
            }
            #[cfg(not(feature = "release"))]
            if cli.crash_test.is_some() || cli.test_hook.is_some() {
                return Err("--thumb-bench-ui cannot combine with test/crash hooks".into());
            }
            cli.view = Some(cli.view.unwrap_or(crate::view_mode::ViewMode::IconMedium));
        }
        Ok(cli)
    }
}
fn parse_view(value: &str) -> Option<crate::view_mode::ViewMode> {
    use crate::view_mode::ViewMode;
    match value.to_ascii_lowercase().as_str() {
        "details" => Some(ViewMode::Details),
        "list" => Some(ViewMode::List),
        "miller" => Some(ViewMode::MillerColumns),
        "icon" => Some(ViewMode::IconMedium),
        "small" => Some(ViewMode::IconSmall),
        "medium" => Some(ViewMode::IconMedium),
        "large" => Some(ViewMode::IconLarge),
        "xlarge" => Some(ViewMode::IconExtraLarge),
        v => v.parse::<i64>().ok().and_then(ViewMode::from_i64),
    }
}
