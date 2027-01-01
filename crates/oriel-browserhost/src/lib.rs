//! Shared preparation and connection status for the settings worker.
mod deployment;
pub mod pipe;
pub use deployment::{browser_path, prepare, registered, remove, update, Browser};
use oriel_core::{identity::CURRENT, paths::AppPaths};
use serde_json::{json, Value};
use std::{
    fs, io,
    os::windows::fs::OpenOptionsExt,
    path::Path,
    time::{Duration, Instant},
};
use windows::Win32::Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION};

pub fn origin() -> String {
    format!("chrome-extension://{}/", CURRENT.extension_id)
}

pub fn version_valid(version: &str) -> bool {
    version.split('.').count() <= 4
        && version
            .split('.')
            .all(|n| n.parse::<u16>().is_ok_and(|v| v.to_string() == n))
}

fn read(path: &Path) -> Value {
    fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

pub fn disk_version(paths: &AppPaths) -> String {
    let folder = paths.data.join("browser-extension");
    if let Ok(config) = fs::read_to_string(folder.join("config.js")) {
        if let Some((_, tail)) = config.split_once(", version = '") {
            if let Some(version) = tail
                .trim_end()
                .strip_suffix("';")
                .filter(|v| version_valid(v))
            {
                return version.to_owned();
            }
        }
    }
    read(&folder.join("manifest.json"))["version"]
        .as_str()
        .filter(|v| version_valid(v))
        .unwrap_or_default()
        .to_owned()
}

pub struct Status {
    pub version: Option<String>,
    pub seen: Option<u64>,
    pub confirmed: bool,
}

pub fn status(paths: &AppPaths, browser: &str) -> Status {
    let row = &read(&paths.browser_link())[browser];
    Status {
        version: row["version"].as_str().map(str::to_owned),
        seen: row["seen"].as_u64(),
        confirmed: row["confirmed"] == true,
    }
}

// Cross-process exclusion for both browser-link and the inbox capacity check.
pub fn writer(paths: &AppPaths) -> io::Result<fs::File> {
    fs::create_dir_all(&paths.data)?;
    let mut options = fs::OpenOptions::new();
    options
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0);
    let path = paths.data.join("browser-link.lock");
    let deadline = Instant::now() + Duration::from_millis(200);
    let step = Duration::from_millis(10);
    loop {
        match options.open(&path) {
            Err(e)
                if e.raw_os_error().is_some_and(|code| {
                    code == ERROR_SHARING_VIOLATION.0 as i32
                        || code == ERROR_LOCK_VIOLATION.0 as i32
                }) && Instant::now() + step < deadline =>
            {
                std::thread::sleep(step)
            }
            result => return result,
        }
    }
}

pub fn update_link(
    paths: &AppPaths,
    browser: &str,
    version: Option<&str>,
    confirmed: Option<bool>,
) -> io::Result<()> {
    let mut links = read(&paths.browser_link());
    if !links[browser].is_object() {
        links[browser] = json!({});
    }
    let row = &mut links[browser];
    if let Some(version) = version {
        let now = oriel_downloads::browser::now_ms();
        if row["version"] == version
            && row["seen"]
                .as_u64()
                .is_some_and(|last| last <= now && now - last < 86400000)
        {
            return Ok(());
        }
        row["version"] = json!(version);
        row["seen"] = json!(now);
    }
    if let Some(value) = confirmed {
        if row["confirmed"] == value {
            return Ok(());
        }
        row["confirmed"] = json!(value);
    }
    paths.save_browser_link(&serde_json::to_vec(&links)?)
}
