//! Thumbnail worker NamedPipe protocol (spec 13 § NamedPipe IPC 协议规范), shared by the main
//! process and `oriel-thumbhost` so the two ends cannot drift. Pure: no I/O.
//!
//! JSON Lines, UTF-8 without BOM; the writer emits `\n`, the reader accepts `\n` and `\r\n`.
//! Property names are matched case-insensitively, unknown properties are ignored, null
//! properties are never written, zero / false values are written.
//!
//! Extension to 13 (documented in m3.2-notes.md): `gen` also carries `fileSize` and `mtime`
//! (FILETIME ticks) so the worker can stamp the cache entry header the main process validates.
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// Maximum line length in bytes (13 counts UTF-16 units; bytes is stricter and unambiguous).
pub const MAX_LINE: usize = 65536;
/// Worker-side per-task deadline.
pub const WORKER_TASK_TIMEOUT_MS: u64 = 7000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gen {
    pub id: u64,
    pub path: String,
    pub size: i32,
    pub mode: String,
    pub is_cloud_only: bool,
    pub apply_exif: bool,
    pub theme: String,
    pub dpi: u32,
    pub cache_path: String,
    pub file_size: u64,
    pub mtime: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Gen(Gen),
    Ok {
        id: u64,
        cache_path: String,
        width: i32,
        height: i32,
        applied_exif: bool,
    },
    Err {
        id: u64,
        error: String,
        retryable: bool,
    },
    Cancel {
        id: u64,
    },
    CancelBatch {
        min_id: u64,
        max_id: u64,
    },
    Ping,
    Pong {
        mem_mb: i64,
        completed: i64,
    },
    Shutdown,
}

/// Worker error codes (13 § gen 处理顺序与错误码).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ErrorCode {
    CancelledPreStart,
    CancelledPostRegister,
    MissingPath,
    MissingCachePath,
    CachePathOutOfRoot,
    NoThumbnail,
    MoveFailed,
    Cancelled,
    Internal(String),
}

impl ErrorCode {
    pub fn as_string(&self) -> String {
        match self {
            Self::CancelledPreStart => "cancelled-pre-start".into(),
            Self::CancelledPostRegister => "cancelled-post-register".into(),
            Self::MissingPath => "missing-path".into(),
            Self::MissingCachePath => "missing-cache-path".into(),
            Self::CachePathOutOfRoot => "cache-path-out-of-root".into(),
            Self::NoThumbnail => "no-thumbnail".into(),
            Self::MoveFailed => "move-failed".into(),
            Self::Cancelled => "cancelled".into(),
            Self::Internal(kind) => format!("internal:{kind}"),
        }
    }
    pub fn parse(text: &str) -> Self {
        match text {
            "cancelled-pre-start" => Self::CancelledPreStart,
            "cancelled-post-register" => Self::CancelledPostRegister,
            "missing-path" => Self::MissingPath,
            "missing-cache-path" => Self::MissingCachePath,
            "cache-path-out-of-root" => Self::CachePathOutOfRoot,
            "no-thumbnail" => Self::NoThumbnail,
            "move-failed" => Self::MoveFailed,
            "cancelled" => Self::Cancelled,
            other => Self::Internal(other.strip_prefix("internal:").unwrap_or(other).into()),
        }
    }
    /// Only `move-failed` is retryable.
    pub fn retryable(&self) -> bool {
        matches!(self, Self::MoveFailed)
    }
    pub fn reply(&self, id: u64) -> Message {
        Message::Err {
            id,
            error: self.as_string(),
            retryable: self.retryable(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeError {
    Json,
    NotAnObject,
    MissingType,
    UnknownType(String),
    InvalidId,
    InvalidField(&'static str),
}

/// Request ids are positive and fit an int64 (13).
fn valid_id(id: u64) -> bool {
    (1..=i64::MAX as u64).contains(&id)
}

pub fn encode(message: &Message) -> String {
    let mut map = Map::new();
    let mut put = |key: &str, value: Value| {
        map.insert(key.into(), value);
    };
    match message {
        Message::Gen(g) => {
            put("type", "gen".into());
            put("id", g.id.into());
            put("path", g.path.clone().into());
            put("size", g.size.into());
            put("mode", g.mode.clone().into());
            put("isCloudOnly", g.is_cloud_only.into());
            put("applyExif", g.apply_exif.into());
            put("theme", g.theme.clone().into());
            put("dpi", g.dpi.into());
            put("cachePath", g.cache_path.clone().into());
            put("fileSize", g.file_size.into());
            put("mtime", g.mtime.into());
        }
        Message::Ok {
            id,
            cache_path,
            width,
            height,
            applied_exif,
        } => {
            put("type", "ok".into());
            put("id", (*id).into());
            put("cachePath", cache_path.clone().into());
            put("width", (*width).into());
            put("height", (*height).into());
            put("appliedExif", (*applied_exif).into());
        }
        Message::Err {
            id,
            error,
            retryable,
        } => {
            put("type", "err".into());
            put("id", (*id).into());
            put("error", error.clone().into());
            put("retryable", (*retryable).into());
        }
        Message::Cancel { id } => {
            put("type", "cancel".into());
            put("id", (*id).into());
        }
        Message::CancelBatch { min_id, max_id } => {
            put("type", "cancel-batch".into());
            put("id", 0.into());
            put("minId", (*min_id).into());
            put("maxId", (*max_id).into());
        }
        Message::Ping => {
            put("type", "ping".into());
            put("id", 0.into());
        }
        Message::Pong { mem_mb, completed } => {
            put("type", "pong".into());
            put("id", 0.into());
            put("memMB", (*mem_mb).into());
            put("completed", (*completed).into());
        }
        Message::Shutdown => {
            put("type", "shutdown".into());
            put("id", 0.into());
        }
    }
    let mut line = Value::Object(map).to_string();
    line.push('\n');
    line
}

/// Case-insensitive view of a JSON object; the first spelling of a key wins.
struct Fields<'a>(Vec<(String, &'a Value)>);

impl<'a> Fields<'a> {
    fn new(map: &'a Map<String, Value>) -> Self {
        Self(
            map.iter()
                .map(|(k, v)| (k.to_ascii_lowercase(), v))
                .collect(),
        )
    }
    fn get(&self, key: &str) -> Option<&'a Value> {
        self.0
            .iter()
            .find(|(k, v)| k == key && !v.is_null())
            .map(|(_, v)| *v)
    }
    fn string(&self, key: &str) -> String {
        self.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    }
    fn boolean(&self, key: &str, default: bool) -> bool {
        self.get(key).and_then(Value::as_bool).unwrap_or(default)
    }
    fn unsigned(&self, key: &'static str) -> Result<u64, DecodeError> {
        match self.get(key) {
            None => Ok(0),
            Some(v) => v.as_u64().ok_or(DecodeError::InvalidField(key)),
        }
    }
    fn signed(&self, key: &'static str) -> Result<i64, DecodeError> {
        match self.get(key) {
            None => Ok(0),
            Some(v) => v.as_i64().ok_or(DecodeError::InvalidField(key)),
        }
    }
    fn int32(&self, key: &'static str) -> Result<i32, DecodeError> {
        i32::try_from(self.signed(key)?).map_err(|_| DecodeError::InvalidField(key))
    }
    fn id(&self) -> Result<u64, DecodeError> {
        let id = self
            .get("id")
            .and_then(Value::as_u64)
            .ok_or(DecodeError::InvalidId)?;
        if valid_id(id) {
            Ok(id)
        } else {
            Err(DecodeError::InvalidId)
        }
    }
}

/// `Ok(None)` for an empty / whitespace-only line (ignored by both ends).
pub fn decode(line: &str) -> Result<Option<Message>, DecodeError> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.trim().is_empty() {
        return Ok(None);
    }
    let value: Value = serde_json::from_str(line).map_err(|_| DecodeError::Json)?;
    let Value::Object(map) = &value else {
        return Err(DecodeError::NotAnObject);
    };
    let f = Fields::new(map);
    let kind = f
        .get("type")
        .and_then(Value::as_str)
        .ok_or(DecodeError::MissingType)?;
    let message = match kind {
        "gen" => Message::Gen(Gen {
            id: f.id()?,
            path: f.string("path"),
            size: f.int32("size")?,
            mode: f.string("mode"),
            is_cloud_only: f.boolean("iscloudonly", false),
            apply_exif: f.boolean("applyexif", true),
            theme: f.string("theme"),
            dpi: u32::try_from(f.unsigned("dpi")?).map_err(|_| DecodeError::InvalidField("dpi"))?,
            cache_path: f.string("cachepath"),
            file_size: f.unsigned("filesize")?,
            mtime: f.unsigned("mtime")?,
        }),
        "ok" => Message::Ok {
            id: f.id()?,
            cache_path: f.string("cachepath"),
            width: f.int32("width")?,
            height: f.int32("height")?,
            applied_exif: f.boolean("appliedexif", false),
        },
        "err" => Message::Err {
            id: f.id()?,
            error: f.string("error"),
            retryable: f.boolean("retryable", false),
        },
        "cancel" => Message::Cancel { id: f.id()? },
        "cancel-batch" => Message::CancelBatch {
            min_id: f.unsigned("minid")?,
            max_id: f.unsigned("maxid")?,
        },
        "ping" => Message::Ping,
        "pong" => Message::Pong {
            mem_mb: f.signed("memmb")?,
            completed: f.signed("completed")?,
        },
        "shutdown" => Message::Shutdown,
        other => return Err(DecodeError::UnknownType(other.into())),
    };
    Ok(Some(message))
}

#[derive(Debug, PartialEq, Eq)]
pub enum LineEvent {
    Line(String),
    /// A line longer than [`MAX_LINE`] bytes was discarded; the stream resynchronised at `\n`.
    Oversized,
    InvalidUtf8,
}

/// Splits a byte stream into lines without ever buffering more than [`MAX_LINE`] bytes.
#[derive(Default)]
pub struct LineReader {
    buffer: Vec<u8>,
    discarding: bool,
}

impl LineReader {
    pub fn push(&mut self, mut data: &[u8]) -> Vec<LineEvent> {
        let mut events = Vec::new();
        while !data.is_empty() {
            let newline = data.iter().position(|&b| b == b'\n');
            let (chunk, rest, complete) = match newline {
                Some(n) => (&data[..n], &data[n + 1..], true),
                None => (data, &data[data.len()..], false),
            };
            data = rest;
            if !self.discarding {
                // One byte of slack for the '\r' of a CRLF line of exactly MAX_LINE bytes;
                // the exact limit is enforced once the line is complete.
                if self.buffer.len() + chunk.len() > MAX_LINE + 1 {
                    self.buffer.clear();
                    self.discarding = true;
                    events.push(LineEvent::Oversized);
                } else {
                    self.buffer.extend_from_slice(chunk);
                }
            }
            if complete {
                if !self.discarding {
                    let mut line = std::mem::take(&mut self.buffer);
                    if line.last() == Some(&b'\r') {
                        line.pop();
                    }
                    if line.len() > MAX_LINE {
                        events.push(LineEvent::Oversized);
                    } else {
                        match String::from_utf8(line) {
                            Ok(text) => events.push(LineEvent::Line(text)),
                            Err(_) => events.push(LineEvent::InvalidUtf8),
                        }
                    }
                }
                self.discarding = false;
            }
        }
        events
    }
}

/// Validates a worker `cachePath` against the cache root (13 step 3, hardened): the normalized
/// full path must lie under `root + '\'` (case-insensitive) and have the shape
/// `{2 hex}\{40 hex}.thm` with the prefix matching the hash. Returns the normalized path.
pub fn check_cache_path(root: &Path, cache_path: &str) -> Option<PathBuf> {
    let root = std::path::absolute(root).ok()?;
    let candidate = std::path::absolute(Path::new(cache_path)).ok()?;
    let root_text = root.to_str()?.trim_end_matches(['\\', '/']).to_lowercase() + "\\";
    let text = candidate.to_str()?;
    let lower = text.to_lowercase();
    let rest = lower.strip_prefix(&root_text)?;
    let (prefix, name) = rest.split_once('\\')?;
    let hash = name.strip_suffix(".thm")?;
    let hex = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    (prefix.len() == 2 && hash.len() == 40 && hex(prefix) && hex(hash) && hash.starts_with(prefix))
        .then_some(candidate)
}

/// `{base}.Thumbs.{main pid}.{worker id}.{32 hex}` (13 § 传输层; base = identity data dir name).
pub fn pipe_name(base: &str, main_pid: u32, worker: usize, random: u128) -> String {
    format!("{base}.Thumbs.{main_pid}.{worker}.{random:032x}")
}

/// Quotes one argument for `CreateProcessW` / `CommandLineToArgvW` rules.
pub fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.into();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gen() -> Gen {
        Gen {
            id: 7,
            path: "C:\\a b\\x.mp4".into(),
            size: 96,
            mode: "SingleItem".into(),
            is_cloud_only: false,
            apply_exif: true,
            theme: "Default".into(),
            dpi: 96,
            cache_path: "C:\\c\\ab\\ab.thm".into(),
            file_size: 0,
            mtime: 5,
        }
    }

    #[test]
    fn every_message_round_trips_and_ends_with_newline() {
        let all = [
            Message::Gen(gen()),
            Message::Ok {
                id: 1,
                cache_path: "p".into(),
                width: 0,
                height: 3,
                applied_exif: false,
            },
            ErrorCode::MoveFailed.reply(2),
            Message::Cancel { id: 3 },
            Message::CancelBatch {
                min_id: 0,
                max_id: 9,
            },
            Message::Ping,
            Message::Pong {
                mem_mb: 12,
                completed: 0,
            },
            Message::Shutdown,
        ];
        for message in all {
            let line = encode(&message);
            assert!(line.ends_with('\n') && !line.ends_with("\r\n"));
            assert_eq!(line.matches('\n').count(), 1);
            assert_eq!(decode(&line), Ok(Some(message)));
        }
    }

    #[test]
    fn zeros_written_nulls_ignored_defaults_applied() {
        let line = encode(&Message::Gen(gen()));
        assert!(line.contains("\"fileSize\":0") && line.contains("\"isCloudOnly\":false"));
        assert!(!line.contains("null"));
        let decoded = decode(r#"{"type":"gen","id":4,"path":"x","applyExif":null}"#)
            .unwrap()
            .unwrap();
        let Message::Gen(g) = decoded else { panic!() };
        assert!(g.apply_exif, "applyExif defaults to true");
        assert_eq!((g.cache_path.as_str(), g.size, g.dpi), ("", 0, 0));
    }

    #[test]
    fn keys_case_insensitive_unknown_fields_and_types() {
        let m = decode(
            r#"{"TYPE":"ok","Id":5,"CACHEPATH":"z","Width":2,"height":3,"appliedexif":true,"extra":[1]}"#,
        );
        assert_eq!(
            m,
            Ok(Some(Message::Ok {
                id: 5,
                cache_path: "z".into(),
                width: 2,
                height: 3,
                applied_exif: true
            }))
        );
        assert_eq!(
            decode(r#"{"type":"bogus","id":1}"#),
            Err(DecodeError::UnknownType("bogus".into()))
        );
        assert_eq!(decode("{}"), Err(DecodeError::MissingType));
        assert_eq!(decode("[1]"), Err(DecodeError::NotAnObject));
        assert_eq!(decode("{not json"), Err(DecodeError::Json));
        assert_eq!(decode("   \r\n"), Ok(None));
        for bad in [
            r#"{"type":"gen","id":0}"#,
            r#"{"type":"gen","id":-1}"#,
            r#"{"type":"gen"}"#,
            r#"{"type":"cancel","id":9223372036854775808}"#,
        ] {
            assert_eq!(decode(bad), Err(DecodeError::InvalidId), "{bad}");
        }
        assert_eq!(
            decode(r#"{"type":"gen","id":1,"size":4294967296}"#),
            Err(DecodeError::InvalidField("size"))
        );
        assert_eq!(decode(r#"{"type":"ping","id":0}"#), Ok(Some(Message::Ping)));
        assert_eq!(
            decode("{\"type\":\"shutdown\"}\r\n"),
            Ok(Some(Message::Shutdown))
        );
    }

    #[test]
    fn error_codes_strings_and_retryable() {
        let all = [
            (ErrorCode::CancelledPreStart, "cancelled-pre-start"),
            (ErrorCode::CancelledPostRegister, "cancelled-post-register"),
            (ErrorCode::MissingPath, "missing-path"),
            (ErrorCode::MissingCachePath, "missing-cache-path"),
            (ErrorCode::CachePathOutOfRoot, "cache-path-out-of-root"),
            (ErrorCode::NoThumbnail, "no-thumbnail"),
            (ErrorCode::MoveFailed, "move-failed"),
            (ErrorCode::Cancelled, "cancelled"),
            (ErrorCode::Internal("Com".into()), "internal:Com"),
        ];
        for (code, text) in all {
            assert_eq!(code.as_string(), text);
            assert_eq!(ErrorCode::parse(text), code);
            assert_eq!(code.retryable(), text == "move-failed");
        }
    }

    #[test]
    fn line_reader_splits_crlf_limits_and_resyncs() {
        let mut r = LineReader::default();
        assert_eq!(r.push(b"ab"), vec![]);
        assert_eq!(
            r.push(b"c\r\nd\n\n"),
            vec![
                LineEvent::Line("abc".into()),
                LineEvent::Line("d".into()),
                LineEvent::Line(String::new())
            ]
        );
        let exact = vec![b'x'; MAX_LINE];
        let mut data = exact.clone();
        data.extend_from_slice(b"\r\n");
        assert_eq!(r.push(&data), vec![LineEvent::Line("x".repeat(MAX_LINE))]);
        // Oversized arrives in pieces; nothing beyond MAX_LINE is buffered and the next line is intact.
        assert_eq!(r.push(&vec![b'y'; MAX_LINE]), vec![]);
        assert_eq!(r.push(b"yy"), vec![LineEvent::Oversized]);
        assert!(r.buffer.is_empty());
        assert_eq!(r.push(&vec![b'y'; 3 * MAX_LINE]), vec![]);
        assert_eq!(r.push(b"\nok\n"), vec![LineEvent::Line("ok".into())]);
        assert_eq!(r.push(b"\xff\xfe\n"), vec![LineEvent::InvalidUtf8]);
    }

    #[test]
    fn cache_path_must_stay_under_root_with_exact_shape() {
        let root = Path::new("C:\\Data\\ThumbCacheV2");
        let hash = format!("ab{}", "c".repeat(38));
        let good = format!("C:\\Data\\ThumbCacheV2\\ab\\{hash}.thm");
        assert!(check_cache_path(root, &good).is_some());
        assert!(
            check_cache_path(Path::new("c:\\data\\thumbcachev2\\"), &good.to_uppercase()).is_some()
        );
        for bad in [
            format!("C:\\Data\\ThumbCacheV2\\ab\\..\\..\\ab\\{hash}.thm"),
            format!("C:\\Data\\ThumbCacheV2x\\ab\\{hash}.thm"),
            format!("C:\\Data\\ThumbCache\\ab\\{hash}.thm"),
            format!("D:\\Data\\ThumbCacheV2\\ab\\{hash}.thm"),
            format!("C:\\Data\\ThumbCacheV2\\cd\\{hash}.thm"),
            format!("C:\\Data\\ThumbCacheV2\\ab\\{hash}.png"),
            format!("C:\\Data\\ThumbCacheV2\\{hash}.thm"),
            format!("C:\\Data\\ThumbCacheV2\\ab\\x\\{hash}.thm"),
            "relative\\ab\\x.thm".into(),
            String::new(),
        ] {
            assert!(check_cache_path(root, &bad).is_none(), "{bad}");
        }
        // `..` that stays inside the root is normalized and accepted.
        let inside = format!("C:\\Data\\ThumbCacheV2\\zz\\..\\ab\\{hash}.thm");
        assert_eq!(check_cache_path(root, &inside), Some(PathBuf::from(&good)));
    }

    #[test]
    fn pipe_names_and_argument_quoting() {
        assert_eq!(
            pipe_name("OrielFolderDev", 42, 1, 0xabc),
            format!("OrielFolderDev.Thumbs.42.1.{}abc", "0".repeat(29))
        );
        assert_eq!(quote_arg("plain"), "plain");
        assert_eq!(quote_arg(""), "\"\"");
        assert_eq!(quote_arg("C:\\a b\\"), "\"C:\\a b\\\\\"");
        assert_eq!(quote_arg("a\"b"), "\"a\\\"b\"");
        assert_eq!(quote_arg("x\\\\\"y z"), "\"x\\\\\\\\\\\"y z\"");
    }
}
