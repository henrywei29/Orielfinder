//! Command-line options, preserving native Windows paths.

use std::{ffi::OsString, path::PathBuf};

#[derive(Debug, Default, PartialEq)]
pub struct Cli {
    pub folder: Option<PathBuf>,
    pub out: Option<PathBuf>,
    pub exit_after_ms: Option<u64>,
    pub exit_after_first_frame: bool,
    pub mica: bool,
    pub new_instance: bool,
    pub scroll_bench: bool,
    pub scroll_frames: Option<usize>,
    pub scroll_speed: Option<f64>,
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
                Some(
                    "--out" | "--exit-after-ms" | "--scroll-bench" | "--scroll-frames"
                    | "--scroll-speed",
                ) => {
                    let flag = arg.to_str().unwrap();
                    let value = args
                        .next()
                        .filter(|v| !v.is_empty() && !v.to_string_lossy().starts_with('-'))
                        .ok_or_else(|| format!("{flag} requires a value"))?;
                    if flag == "--out" {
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
        Ok(cli)
    }
}
