//! One Native Messaging exchange. No console, logging, network client or resident loop.
#![windows_subsystem = "windows"]
use oriel_browserhost::{disk_version, origin, pipe, status, update_link, writer};
use oriel_core::{
    download_rules::{ExcludedSites, WM_DOWNLOAD_RELOAD},
    identity::{instance_scope, scoped, CURRENT},
    paths::AppPaths,
    settings::{
        KEY_DOWNLOAD_EXCLUDED_JSON, KEY_DOWNLOAD_RULES_ENABLED, KEY_DOWNLOAD_RULES_JSON,
        KEY_DOWNLOAD_TAKEOVER,
    },
};
use oriel_downloads::{
    browser::{self, Report},
    Rules,
};
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Read, Write},
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::{
            Com::CoTaskMemFree,
            LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32},
            Threading::CREATE_BREAKAWAY_FROM_JOB,
        },
        UI::{
            Shell::{FOLDERID_Downloads, SHGetKnownFolderPath, KF_FLAG_DONT_VERIFY},
            WindowsAndMessaging::*,
        },
    },
};
use zeroize::Zeroizing;

const PIPE_CONNECT_TIMEOUT: Duration = Duration::from_millis(300);
const PIPE_TAKE_TIMEOUT: Duration = Duration::from_secs(6);
const PIPE_DEFAULT_TIMEOUT: Duration = Duration::from_secs(2);

fn allowed(arg: &str) -> bool {
    arg == origin()
}

fn main() {
    // SAFETY: first action, restrict all subsequent implicit DLL searches to System32.
    if unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) }.is_err() {
        return;
    }
    if !std::env::args_os()
        .nth(1)
        .and_then(|s| s.into_string().ok())
        .is_some_and(|a| allowed(&a))
    {
        return;
    }
    let Ok((raw, msg)) = read_raw_message(io::stdin().lock()) else {
        return;
    };
    let Ok(paths) = AppPaths::new() else { return };
    let settings = LoadedSettings::load(&paths);
    let mut reply = dispatch_inner(&paths, &settings, &raw, &msg, None)
        .unwrap_or_else(|_| json!({"status":"error"}));
    drop(raw);
    add_takeover(&mut reply, &settings);
    reply["v"] = json!(1);
    reply["disk"] = json!(disk_version(&paths));
    let _ = write_message(io::stdout().lock(), &reply);
}

fn read_raw_message(mut input: impl Read) -> io::Result<(Zeroizing<Vec<u8>>, Value)> {
    let mut len = [0; 4];
    input.read_exact(&mut len)?;
    let n = u32::from_ne_bytes(len) as usize;
    if !(1..=pipe::MAX_FRAME).contains(&n) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Zeroizing::new(vec![0; n]);
    input.read_exact(&mut bytes)?;
    // `serde_json::Value` owns heap strings that cannot be zeroized in place; this one-shot
    // process exits right after replying, and forwarded messages send `bytes` directly
    // without re-serializing `Value`.
    let value = serde_json::from_slice(&bytes)?;
    Ok((bytes, value))
}

#[cfg(test)]
fn read_message(input: impl Read) -> io::Result<Value> {
    read_raw_message(input).map(|(_, v)| v)
}

fn write_message(mut out: impl Write, value: &Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() > 1024 * 1024 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    out.write_all(&(bytes.len() as u32).to_ne_bytes())?;
    out.write_all(&bytes)?;
    out.flush()
}

fn downloads(paths: &AppPaths) -> io::Result<PathBuf> {
    #[cfg(not(feature = "release"))]
    if oriel_core::test_root::is_test_path(&paths.data) {
        return Ok(paths.data.join("Downloads"));
    }
    let _ = paths;
    // SAFETY: request only the path, no creation or network verification. Free the copied result once.
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DONT_VERIFY, None)?;
        let path = PathBuf::from(std::ffi::OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0.cast()));
        Ok(path)
    }
}

fn notify() {
    let scope = instance_scope();
    let class = HSTRING::from(scoped(CURRENT.hub_class, scope.as_deref()));
    let owner = HSTRING::from(scoped(CURRENT.mutex_name, scope.as_deref()));
    // SAFETY: same owner check as Instance::forward. Parameterless RELOAD carries no pointer.
    unsafe {
        let mut after = HWND::default();
        while let Ok(hwnd) = FindWindowExW(HWND_MESSAGE, after, &class, PCWSTR::null()) {
            after = hwnd;
            if !GetPropW(hwnd, &owner).is_invalid() {
                let _ = PostMessageW(hwnd, WM_DOWNLOAD_RELOAD, WPARAM(0), LPARAM(0));
                break;
            }
        }
    }
}

fn field<'a>(msg: &'a Value, key: &str) -> io::Result<&'a str> {
    msg[key].as_str().ok_or(io::ErrorKind::InvalidInput.into())
}

fn source<'a>(rules: &Rules, msg: &'a Value) -> io::Result<Option<&'a str>> {
    let site = |key| field(msg, key).map(|s| browser::host(s).unwrap_or_default());
    Ok(browser::source(
        rules,
        site("referrer")?,
        site("initial")?,
        site("final")?,
    ))
}

// Read settings.json at most once per invocation so `takeover` and rule lookup share it.
// Settings::load may initiate recovery on a damaged file, so read raw JSON directly.
struct LoadedSettings {
    raw: io::Result<Option<Value>>,
}

impl LoadedSettings {
    fn load(paths: &AppPaths) -> Self {
        let raw = match fs::read(paths.settings()) {
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
                .map(Some)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        };
        Self { raw }
    }

    fn takeover(&self) -> bool {
        self.raw
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .and_then(|v| v[KEY_DOWNLOAD_TAKEOVER].as_bool())
            .unwrap_or(false)
    }

    fn excluded_sites(&self) -> ExcludedSites {
        self.raw
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .map(|settings| ExcludedSites::from_value(&settings[KEY_DOWNLOAD_EXCLUDED_JSON]))
            .unwrap_or_default()
    }

    fn rules(&self, require_enabled: bool) -> io::Result<Rules> {
        let Some(settings) = self
            .raw
            .as_ref()
            .map_err(|e| io::Error::new(e.kind(), "settings"))?
        else {
            return Ok(Rules::default());
        };
        if require_enabled && settings[KEY_DOWNLOAD_RULES_ENABLED] != true {
            return Ok(Rules::default());
        }
        Ok(Rules::from_json(
            settings[KEY_DOWNLOAD_RULES_JSON]
                .as_str()
                .unwrap_or_default(),
        ))
    }
}

/// What the extension has to know before it touches a download. If the program has just changed
/// it, its own answer is newer than the file that was read before.
fn add_takeover(reply: &mut Value, settings: &LoadedSettings) {
    if !reply["takeover"].is_boolean() {
        reply["takeover"] = json!(settings.takeover());
    }
    if !reply["excluded"].is_array() {
        reply["excluded"] = json!(settings.excluded_sites().entries());
    }
}

#[cfg(test)]
fn dispatch(paths: &AppPaths, msg: &Value) -> io::Result<Value> {
    let raw = Zeroizing::new(serde_json::to_vec(msg)?);
    dispatch_with_pipe(paths, &raw, msg, None)
}

#[cfg(test)]
fn dispatch_with_pipe(
    paths: &AppPaths,
    raw: &[u8],
    msg: &Value,
    pipe_target: Option<(&str, &Path)>,
) -> io::Result<Value> {
    let settings = LoadedSettings::load(paths);
    let mut reply = dispatch_inner(paths, &settings, raw, msg, pipe_target)?;
    add_takeover(&mut reply, &settings);
    Ok(reply)
}

fn dispatch_inner(
    paths: &AppPaths,
    settings: &LoadedSettings,
    raw: &[u8],
    msg: &Value,
    pipe_target: Option<(&str, &Path)>,
) -> io::Result<Value> {
    let kind = field(msg, "type")?;
    if msg["v"] != 1 {
        return Ok(json!({"status":"unsupported"}));
    }
    if matches!(
        kind,
        "ready"
            | "take"
            | "adopt"
            | "confirm"
            | "drop"
            | "tasks"
            | "cookies"
            | "kept"
            | "recent"
            | "progress"
            | "act"
            | "drag"
            | "links"
            | "exclude"
            | "enable"
    ) {
        if !msg["browser"]
            .as_str()
            .is_some_and(|b| matches!(b, "edge" | "chrome"))
        {
            return Ok(json!({"status":"none"}));
        }
        if kind == "act" {
            let_others_come_to_front();
        }
        return Ok(forward_to_app(raw, kind, pipe_target));
    }
    if !matches!(kind, "hello" | "where" | "done" | "choose") {
        return Ok(json!({"status":"unsupported"}));
    }
    let agent = field(msg, "browser")?;
    if !matches!(agent, "edge" | "chrome") {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    match kind {
        "choose" => choose(msg),
        "hello" => hello(paths, settings, agent, msg),
        "where" => where_request(paths, settings, agent, msg),
        "done" => {
            Ok(done(paths, settings, agent, msg).unwrap_or_else(|_| json!({"status":"refused"})))
        }
        _ => unreachable!(),
    }
}

fn forward_to_app(raw: &[u8], kind: &str, pipe_target: Option<(&str, &Path)>) -> Value {
    let none = || json!({"status":"none"});
    let total_timeout = if kind == "take" {
        PIPE_TAKE_TIMEOUT
    } else {
        PIPE_DEFAULT_TIMEOUT
    };
    let reply = match pipe_target {
        Some((name, exe)) => {
            pipe::request_named(name, exe, raw, PIPE_CONNECT_TIMEOUT, total_timeout)
        }
        None => {
            let Ok(exe) = std::env::current_exe().map(|p| p.with_file_name(CURRENT.exe_name))
            else {
                return none();
            };
            pipe::request(&exe, raw, PIPE_CONNECT_TIMEOUT, total_timeout)
        }
    };
    let Ok(payload) = reply else {
        return none();
    };
    match serde_json::from_slice::<Value>(payload.as_bytes()) {
        Ok(value) if value.is_object() && value["status"].is_string() => value,
        _ => none(),
    }
}

/// The user has just clicked in the browser, so the window or file that opens now may come to
/// the front. If Windows does not allow it, it still opens.
fn let_others_come_to_front() {
    // SAFETY: no pointers. It lasts until the user presses another key.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

fn spawn_main(mut spawn: impl FnMut(u32) -> io::Result<()>) -> io::Result<()> {
    match spawn(CREATE_BREAKAWAY_FROM_JOB.0) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => spawn(0),
        result => result,
    }
}

fn choose(msg: &Value) -> io::Result<Value> {
    let host = browser::host(field(msg, "host")?).ok_or(io::ErrorKind::InvalidInput)?;
    let exe = std::env::current_exe()?.with_file_name(CURRENT.exe_name);
    let mut command = Command::new(exe);
    command
        .arg(oriel_core::cli::OPEN_DOWNLOADS)
        .arg(host)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let_others_come_to_front();
    spawn_main(|flags| command.creation_flags(flags).spawn().map(|_| ()))?;
    Ok(json!({"status":"ok"}))
}

fn hello(
    paths: &AppPaths,
    settings: &LoadedSettings,
    agent: &str,
    msg: &Value,
) -> io::Result<Value> {
    let host = msg.get("host").map_or(Ok(""), |_| field(msg, "host"))?;
    let version = field(msg, "version")?;
    if !oriel_browserhost::version_valid(version) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let rules = settings.rules(false).unwrap_or_default();
    let _guard = writer(paths)?;
    update_link(paths, agent, Some(version), None)?;
    let folders = browser::host(host)
        .and_then(|site| rules.matching(site))
        .map(|rule| rule.folders())
        .unwrap_or_default();
    Ok(json!({"status":"ok","folders":folders}))
}

fn where_request(
    paths: &AppPaths,
    settings: &LoadedSettings,
    agent: &str,
    msg: &Value,
) -> io::Result<Value> {
    let rules = settings.rules(true).unwrap_or_default();
    let Some(host) = source(&rules, msg)? else {
        return Ok(json!({"status":"none"}));
    };
    let mut reply = json!({"status":"match","host":host});
    if status(paths, agent).confirmed {
        if let Some(folder) = rules
            .matching(host)
            .and_then(|r| r.folders().first())
            .and_then(|folder| browser::relative(&downloads(paths).ok()?, folder))
        {
            reply["folder"] = json!(folder);
        }
    }
    Ok(reply)
}

fn done(
    paths: &AppPaths,
    settings: &LoadedSettings,
    agent: &str,
    msg: &Value,
) -> io::Result<Value> {
    let none = json!({"status":"none"});
    let Some(report) = Report::parse(msg) else {
        return Ok(none);
    };
    let rules = settings.rules(true)?;
    let Some(rule) = rules.matching(report.host) else {
        return Ok(none);
    };
    let root = downloads(paths)?;
    let _guard = writer(paths)?;
    if !report.path.starts_with(&root) {
        update_link(paths, agent, None, Some(false))?;
        if report.path.parent() != rule.folders().first().map(PathBuf::as_path) {
            return Ok(none);
        }
    }
    let inside = match report.submit(paths, &root, rule) {
        Ok(inside) => inside,
        Err(e) if e.kind() == io::ErrorKind::InvalidInput => return Ok(none),
        Err(e) => return Err(e),
    };
    let _ = update_link(paths, agent, None, Some(inside));
    if !cfg!(test) {
        notify();
    }
    Ok(json!({"status":"received"}))
}

#[cfg(test)]
mod tests;
