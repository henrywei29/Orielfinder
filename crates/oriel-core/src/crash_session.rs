//! Local previous-session inspection. Call only on a post-first-frame worker.
use crate::paths::AppPaths;
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const CLEAN_EXIT: &str = "clean_exit";
const TAIL_BYTES: u64 = 8192;

/// The new marker must be the last complete line. Legacy logs used a timestamped
/// marker and checked the last five lines; preserve that compatibility only there.
pub fn has_clean_exit(tail: Option<&[u8]>) -> bool {
    let Some(tail) = tail.filter(|s| s.ends_with(b"\n")) else {
        return false;
    };
    let text = String::from_utf8_lossy(tail);
    let mut lines = text.lines().rev();
    if lines.clone().next() == Some(CLEAN_EXIT) {
        return true;
    }
    lines
        .by_ref()
        .take(5)
        .any(|line| line.ends_with("[Shutdown] clean exit"))
}

#[derive(Clone, Copy, Debug)]
pub struct SessionFile {
    pub started: SystemTime,
    pub pid: u32,
}

pub fn session_file(name: &str, extension: &str) -> Option<SessionFile> {
    let stem = name.strip_suffix(extension)?;
    let (date, rest) = stem.split_once('-')?;
    let (time, pid) = rest.split_once('-')?;
    if date.len() != 8
        || time.len() != 6
        || pid.is_empty()
        || !date
            .bytes()
            .chain(time.bytes())
            .chain(pid.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let number = |s: &str| s.parse::<i64>().ok();
    let year = number(&date[..4])?;
    let month = number(&date[4..6])?;
    let day = number(&date[6..])?;
    let hour = number(&time[..2])?;
    let minute = number(&time[2..4])?;
    let second = number(&time[4..])?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if year < 1970
        || !(1..=12).contains(&month)
        || !(1..=days[(month - 1) as usize]).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let y = year - i64::from(month <= 2);
    let era = y / 400;
    let yoe = y - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    let days =
        era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * m + 2) / 5 + day - 1 - 719468;
    let seconds = u64::try_from(days * 86400 + hour * 3600 + minute * 60 + second).ok()?;
    let pid = pid.parse().ok().filter(|pid| *pid != 0)?;
    Some(SessionFile {
        started: UNIX_EPOCH + Duration::from_secs(seconds),
        pid,
    })
}

pub fn eligible(pid: u32, own_pid: u32, live: bool) -> bool {
    pid != own_pid && !live
}

/// Dumps name the faulting process, including dumps produced by the helper.
/// Matching that PID also disambiguates launches within the same filename second:
/// a clean successor cannot announce an already-announced dump again.
pub fn dump_belongs_to_session(session: SessionFile, name: &str, modified: SystemTime) -> bool {
    session_file(name, ".dmp")
        .is_some_and(|dump| dump.pid == session.pid && modified > session.started)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    NoMarker,
    Dump,
}
impl Reason {
    pub fn decide(clean: bool, dump: bool) -> Option<Self> {
        if dump {
            Some(Self::Dump)
        } else if !clean {
            Some(Self::NoMarker)
        } else {
            None
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::NoMarker => "no_marker",
            Self::Dump => "dump",
        }
    }
}
#[derive(Debug)]
pub struct Notice {
    pub reason: Reason,
    pub log: PathBuf,
    pub dump: Option<PathBuf>,
}

fn tail(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))?;
    let mut bytes = Vec::with_capacity(len.min(TAIL_BYTES) as usize);
    file.take(TAIL_BYTES).read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub fn inspect_previous(
    paths: &AppPaths,
    own_log: &Path,
    mut live: impl FnMut(u32) -> bool,
) -> io::Result<Option<Notice>> {
    let mut sessions = Vec::new();
    for entry in fs::read_dir(paths.logs())? {
        let entry = entry?;
        if entry.path() == own_log || !entry.file_type()?.is_file() {
            continue;
        }
        let Some(session) = session_file(&entry.file_name().to_string_lossy(), ".log") else {
            continue;
        };
        if eligible(session.pid, std::process::id(), live(session.pid)) {
            sessions.push((session, entry.metadata()?.modified()?, entry.path()));
        }
    }
    sessions.sort_by_key(|(session, modified, _)| (session.started, *modified));
    while let Some((session, _, path)) = sessions.pop() {
        let bytes = match tail(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        // Forwarders have a log but no browsing session. Do not let them mask the
        // most recent main-window session (or confuse a concurrently running one).
        let text = String::from_utf8_lossy(&bytes);
        if [
            "INFO forwarded_to_existing",
            "INFO startup_forward_skipped",
            "INFO delegated_to_explorer",
        ]
        .iter()
        .any(|m| text.contains(m))
        {
            continue;
        }
        let mut newest = None;
        match fs::read_dir(paths.dumps()) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry?;
                    if entry.file_type()?.is_file() {
                        let modified = entry.metadata()?.modified()?;
                        if dump_belongs_to_session(
                            session,
                            &entry.file_name().to_string_lossy(),
                            modified,
                        ) && newest.as_ref().is_none_or(|(time, _)| modified > *time)
                        {
                            newest = Some((modified, entry.path()));
                        }
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let dump = newest.map(|(_, path)| path);
        return Ok(
            Reason::decide(has_clean_exit(Some(&bytes)), dump.is_some()).map(|reason| Notice {
                reason,
                log: path,
                dump,
            }),
        );
    }
    Ok(None)
}
