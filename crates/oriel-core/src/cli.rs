//! Command-line options, preserving native Windows paths.

use std::{ffi::OsString, path::PathBuf};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cli {
    pub folder: Option<PathBuf>,
    pub out: Option<PathBuf>,
    pub exit_after_ms: Option<u64>,
    pub exit_after_first_frame: bool,
    pub mica: bool,
}

impl Cli {
    /// Parse arguments after the executable name.
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let mut cli = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--out" | "--exit-after-ms") => {
                    let flag = arg.to_str().unwrap();
                    let value = args
                        .next()
                        .filter(|v| !v.is_empty() && !v.to_string_lossy().starts_with('-'))
                        .ok_or_else(|| format!("{flag} requires a value"))?;
                    if flag == "--out" {
                        cli.out = Some(value.into());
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
                _ if arg.to_string_lossy().starts_with('-') => {
                    return Err(format!("unknown flag: {}", arg.to_string_lossy()));
                }
                _ if cli.folder.is_some() => return Err("only one folder is accepted".into()),
                _ => cli.folder = Some(arg.into()),
            }
        }
        Ok(cli)
    }
}
