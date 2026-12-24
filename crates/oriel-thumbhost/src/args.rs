//! Command line: `--pipe <name> [--cache <dir>] [--logs <dir>] [--parent <pid>]`
//! (+ hidden `--connect-timeout-ms <n>` for tests). Pure.
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

/// Spec 13: the worker waits 30 s for the main process to connect.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, PartialEq, Eq)]
pub struct Args {
    pub pipe: String,
    pub cache: Option<PathBuf>,
    pub logs: Option<PathBuf>,
    pub parent: Option<u32>,
    pub connect_timeout: Duration,
}

/// Any failure maps to exit code 2 (13 defines 2 for a missing `--pipe`).
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Args, String> {
    let mut pipe = None;
    let mut cache = None;
    let mut logs = None;
    let mut parent = None;
    let mut connect_timeout = CONNECT_TIMEOUT;
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        let flag = flag.to_string_lossy().into_owned();
        let mut value = || {
            args.next()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag.as_str() {
            "--pipe" => pipe = Some(value()?.to_string_lossy().into_owned()),
            "--cache" => cache = Some(PathBuf::from(value()?)),
            "--logs" => logs = Some(PathBuf::from(value()?)),
            "--parent" => {
                parent = Some(
                    value()?
                        .to_string_lossy()
                        .parse()
                        .map_err(|_| "--parent must be a process id".to_string())?,
                )
            }
            "--connect-timeout-ms" => {
                let ms: u64 = value()?
                    .to_string_lossy()
                    .parse()
                    .map_err(|_| "--connect-timeout-ms must be a number".to_string())?;
                connect_timeout = Duration::from_millis(ms);
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let pipe = pipe.ok_or("--pipe is required")?;
    if pipe.contains(['\\', '/']) {
        return Err("--pipe must be a bare pipe name".into());
    }
    Ok(Args {
        pipe,
        cache,
        logs,
        parent,
        connect_timeout,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_all_flags_and_requires_pipe() {
        let a = parse(os(&[
            "--pipe", "P.1", "--cache", "C:\\c d", "--logs", "L", "--parent", "42",
        ]))
        .unwrap();
        assert_eq!(a.pipe, "P.1");
        assert_eq!(a.cache, Some(PathBuf::from("C:\\c d")));
        assert_eq!(a.logs, Some(PathBuf::from("L")));
        assert_eq!(a.parent, Some(42));
        assert_eq!(a.connect_timeout, CONNECT_TIMEOUT);
        let t = parse(os(&["--connect-timeout-ms", "250", "--pipe", "x"])).unwrap();
        assert_eq!(t.connect_timeout, Duration::from_millis(250));
        for bad in [
            &[][..],
            &["--cache", "c"],
            &["--pipe"],
            &["--pipe", ""],
            &["--pipe", "a\\b"],
            &["--pipe", "x", "--parent", "me"],
            &["--pipe", "x", "--bogus"],
        ] {
            assert!(parse(os(bad)).is_err(), "{bad:?}");
        }
    }
}
