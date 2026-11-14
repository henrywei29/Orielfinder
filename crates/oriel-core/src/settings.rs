//! Versioned JSON, unknown-key preservation, atomic Windows replacement and DIP placement.
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            FlushFileBuffers, MoveFileExW, ReplaceFileW, MOVEFILE_REPLACE_EXISTING,
            MOVEFILE_WRITE_THROUGH, REPLACE_FILE_FLAGS,
        },
    },
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub maximized: bool,
}

impl Placement {
    pub fn clamp(self, work: [f64; 4]) -> Self {
        let finite = |v: f64, fallback| if v.is_finite() { v } else { fallback };
        let width = finite(self.width, 1120.0)
            .max(320.0)
            .min((work[2] - work[0]).max(1.0));
        let height = finite(self.height, 740.0)
            .max(200.0)
            .min((work[3] - work[1]).max(1.0));
        Self {
            x: finite(self.x, work[0]).clamp(work[0], work[2] - width),
            y: finite(self.y, work[1]).clamp(work[1], work[3] - height),
            width,
            height,
            maximized: self.maximized,
        }
    }
}

const MILLER_WIDTHS: &str = "millerColumnWidthsJson";

#[derive(Default)]
pub struct MillerWidths(BTreeMap<String, f32>);

impl MillerWidths {
    fn key(path: &Path) -> Option<String> {
        Some(
            path.to_str()?
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_lowercase(),
        )
    }

    pub fn get(&self, path: &Path) -> Option<f32> {
        self.0.get(&Self::key(path)?).copied()
    }

    pub fn set(&mut self, path: &Path, width: f32) {
        if let Some(key) = Self::key(path).filter(|_| (120.0..=600.0).contains(&width)) {
            self.0.insert(key, width);
        }
    }
}

pub struct Settings {
    values: Map<String, Value>,
    save_allowed: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            values: Map::new(),
            save_allowed: true,
        }
    }
}
impl Settings {
    /// Failed reads/backup renames degrade to defaults without granting permission
    /// to overwrite the unread file later in this session.
    pub fn from_load_result(result: io::Result<(Self, Option<String>)>) -> (Self, Option<String>) {
        match result {
            Ok(loaded) => loaded,
            Err(error) => (
                Self {
                    save_allowed: false,
                    ..Self::default()
                },
                Some(format!(
                    "settings load failed; saving disabled for this session: {error}"
                )),
            ),
        }
    }
    pub fn can_save(&self) -> bool {
        self.save_allowed
    }
    pub fn load(path: &Path) -> io::Result<(Self, Option<String>)> {
        let bytes = match fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((Self::default(), None)),
            Err(e) => return Err(e),
        };
        let parsed = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .filter(|v| v.get("version").is_none_or(|v| v.as_u64().is_some()));
        if let Some(mut values) = parsed {
            if values.get("version").and_then(Value::as_u64).unwrap_or(0) <= 1 {
                values.insert("version".into(), 1.into());
            }
            return Ok((
                Self {
                    values,
                    save_allowed: true,
                },
                None,
            ));
        }
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let backup = path.with_file_name(format!("settings.json.corrupt-{stamp}"));
        fs::rename(path, &backup)?;
        Ok((
            Self::default(),
            Some(format!(
                "corrupt settings preserved at {}",
                backup.display()
            )),
        ))
    }
    pub fn placement(&self) -> Option<Placement> {
        let p = self.values.get("placement")?;
        let p = Placement {
            x: p.get("x")?.as_f64()?,
            y: p.get("y")?.as_f64()?,
            width: p.get("width")?.as_f64()?,
            height: p.get("height")?.as_f64()?,
            maximized: p.get("maximized")?.as_bool()?,
        };
        (p.x.is_finite()
            && p.y.is_finite()
            && p.width.is_finite()
            && p.height.is_finite()
            && p.width > 0.0
            && p.height > 0.0)
            .then_some(p)
    }
    pub fn set_placement(&mut self, p: Placement) {
        let placement = self
            .values
            .entry("placement")
            .or_insert_with(|| Value::Object(Map::new()));
        if !placement.is_object() {
            *placement = Value::Object(Map::new());
        }
        if let Some(values) = placement.as_object_mut() {
            for (key, value) in [
                ("x", Value::from(p.x)),
                ("y", p.y.into()),
                ("width", p.width.into()),
                ("height", p.height.into()),
                ("maximized", p.maximized.into()),
            ] {
                values.insert(key.into(), value);
            }
        }
    }
    /// Flat typed values; a key holding another JSON type reads as absent and is
    /// replaced on the next set. Unrelated and unknown keys are never touched.
    pub fn bool_value(&self, key: &str) -> Option<bool> {
        self.values.get(key)?.as_bool()
    }
    pub fn set_bool(&mut self, key: &str, value: bool) {
        self.values.insert(key.into(), value.into());
    }
    pub fn string_value(&self, key: &str) -> Option<&str> {
        self.values.get(key)?.as_str()
    }
    pub fn set_string(&mut self, key: &str, value: &str) {
        self.values.insert(key.into(), value.into());
    }
    pub fn object_string(&self, object: &str, key: &str) -> Option<&str> {
        self.values.get(object)?.get(key)?.as_str()
    }
    pub fn set_object_string(&mut self, object: &str, key: &str, value: &str) {
        self.object_mut(object).insert(key.into(), value.into());
    }
    pub fn object_bool(&self, object: &str, key: &str) -> Option<bool> {
        self.values.get(object)?.get(key)?.as_bool()
    }
    pub fn set_object_bool(&mut self, object: &str, key: &str, value: bool) {
        self.object_mut(object).insert(key.into(), value.into());
    }
    fn object_mut(&mut self, key: &str) -> &mut Map<String, Value> {
        let value = self.values.entry(key).or_insert(Value::Null);
        if !value.is_object() {
            *value = Value::Object(Map::new());
        }
        value.as_object_mut().expect("object initialized above")
    }
    pub fn number_value(&self, key: &str) -> Option<f64> {
        self.values.get(key)?.as_f64()
    }
    /// Integral values are stored as JSON integers; non-finite values are ignored.
    pub fn set_number(&mut self, key: &str, value: f64) {
        let value = if value.fract() == 0.0 && value.abs() < 9.0e15 {
            Value::from(value as i64)
        } else if let Some(n) = serde_json::Number::from_f64(value) {
            Value::Number(n)
        } else {
            return;
        };
        self.values.insert(key.into(), value);
    }
    pub fn miller_widths(&self) -> MillerWidths {
        let mut widths = MillerWidths::default();
        if let Some(values) = self
            .string_value(MILLER_WIDTHS)
            .or_else(|| self.string_value("MillerColumnWidthsJson"))
            .and_then(|json| serde_json::from_str::<BTreeMap<String, Value>>(json).ok())
        {
            for (path, value) in values {
                if let Some(width) = value.as_f64().filter(|v| (120.0..=600.0).contains(v)) {
                    widths.set(Path::new(&path), width as f32);
                }
            }
        }
        widths
    }

    pub fn set_miller_widths(&mut self, widths: &MillerWidths) {
        if let Ok(json) = serde_json::to_string(&widths.0) {
            self.set_string(MILLER_WIDTHS, &json);
        }
    }

    pub fn save(&mut self, path: &Path) -> io::Result<()> {
        if !self.save_allowed {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "settings save disabled after failed load",
            ));
        }
        self.values.entry("version").or_insert(1.into());
        let temp = path.with_file_name("settings.json.tmp");
        let mut file = OpenOptions::new()
            .write(true)
            // Exclude other writers and deny renaming while a write is live.
            // A concurrent bypass instance reports a save error instead of
            // truncating this temp or modifying an already-published file.
            .share_mode(0)
            .create(true)
            .truncate(true)
            .open(&temp)?;
        file.write_all(&serde_json::to_vec(&self.values)?)?;
        // SAFETY: borrowed handle of the live file, synchronous flush, no ownership transfer.
        unsafe {
            FlushFileBuffers(HANDLE(file.as_raw_handle())).map_err(io::Error::other)?;
        }
        drop(file);
        let wide = |p: &Path| {
            p.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        let src = wide(&temp);
        let dst = wide(path);
        // SAFETY: NUL-terminated paths stay live through synchronous atomic replacement.
        unsafe {
            if path.exists() {
                ReplaceFileW(
                    PCWSTR(dst.as_ptr()),
                    PCWSTR(src.as_ptr()),
                    PCWSTR::null(),
                    REPLACE_FILE_FLAGS(0),
                    None,
                    None,
                )
            } else {
                MoveFileExW(
                    PCWSTR(src.as_ptr()),
                    PCWSTR(dst.as_ptr()),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            }
        }
        .map_err(io::Error::other)
    }
}
