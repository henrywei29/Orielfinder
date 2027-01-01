//! Named-pipe receiver for browser download handoff. Runs strictly on pipe worker threads;
//! the window thread and hub loop never wait on pipe or network I/O.
use super::{
    browser_files,
    bubble::{self, FileStatus, Watch},
    direct::{self, BrowserFile, Row},
    hub,
    presentation::BubbleAction,
};
use crate::{pane::model::same_folder, strings::Strings, window::language};
use oriel_browserhost::pipe::{self, Stop, Zeroizing};
use oriel_core::{
    download_rules::{covers, normalize_host, ExcludedSites},
    json::{self, json, Value},
    paths::AppPaths,
    settings::{Settings, KEY_DOWNLOAD_TAKEOVER},
};
use oriel_downloader::{BrowserLink, Click, Request};
use oriel_shell::fetch::{Cookie, FormSubmission, Identity};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::Security::Cryptography::{
    CryptStringToBinaryA, CRYPT_STRING, CRYPT_STRING_BASE64, CRYPT_STRING_STRICT,
};

const MAX_TASK_ID: u64 = (1 << 53) - 1;
const MAX_TASKS_QUERY: usize = 200;
pub(super) const OFFER_TIMEOUT: Duration = Duration::from_secs(5);
pub(super) const REPLY_TIMEOUT: Duration = Duration::from_millis(1500);

static SERVER: Mutex<Option<pipe::Server>> = Mutex::new(None);

/// Starts the single browser pipe server when this is the main process and the extension
/// host manifest has been prepared. No pipe or thread is created otherwise.
pub(in crate::window) fn ensure_started(paths: &AppPaths) {
    if !hub::is_owner() || hub::process_exiting() || !super::is_ready() {
        return;
    }
    if !paths.data.join("browser-host.json").is_file() {
        return;
    }
    let Some(expected_client) = super::browser_host() else {
        return;
    };
    let mut guard = SERVER.lock().unwrap();
    if guard.is_some() || !super::is_ready() || hub::process_exiting() {
        return;
    }
    // If another instance already occupies the pipe name (FILE_FLAG_FIRST_PIPE_INSTANCE),
    // leave the service stopped so browser downloads fall back cleanly to the browser.
    if let Ok(server) = pipe::Server::start(expected_client, handle_live) {
        *guard = Some(server);
    }
}

pub(super) fn shutdown() {
    let running = SERVER.lock().unwrap().take();
    drop(running);
}

/// Whether the browser extension can ask this program something.
pub(super) fn is_running() -> bool {
    SERVER.lock().unwrap().is_some()
}

pub(super) trait HostEnv {
    fn is_ready(&self) -> bool;
    fn destination(
        &self,
        page: Option<&str>,
        url: &str,
        last_url: Option<&str>,
    ) -> Option<(PathBuf, Option<String>)>;
    fn send(&self, command: direct::Command) -> bool;
    fn downloads_folder(&self) -> Option<PathBuf>;
    /// Remembers a file that the browser has kept, for the bubble of the extension.
    fn add_file(&self, file: Row);
    /// Every download, the oldest first.
    fn rows(&self) -> Vec<Row>;
    fn watch(&self) -> &Mutex<Watch>;
    fn strings(&self) -> &'static Strings;
    fn run(&self, row: &Row, action: BubbleAction);
    fn drag(&self, _browser: &str, _path: PathBuf, _received: Instant) -> bool {
        false
    }
    /// The sites whose downloads stay with the browser.
    fn excluded_sites(&self) -> ExcludedSites;
    fn set_excluded(&self, host: &str, excluded: bool) -> bool;
    fn turn_on_takeover(&self) -> bool;
    fn offer_timeout(&self) -> Duration {
        OFFER_TIMEOUT
    }
    fn reply_timeout(&self) -> Duration {
        REPLY_TIMEOUT
    }
}

struct LiveEnv;

impl HostEnv for LiveEnv {
    fn is_ready(&self) -> bool {
        hub::is_owner() && !hub::process_exiting() && super::is_ready()
    }

    fn destination(
        &self,
        page: Option<&str>,
        url: &str,
        last_url: Option<&str>,
    ) -> Option<(PathBuf, Option<String>)> {
        let shared = hub::shared()?;
        let settings = shared.store.snapshot();
        resolve_destination(&shared.paths, &settings, super::folder, page, url, last_url)
    }

    fn send(&self, command: direct::Command) -> bool {
        super::send_direct(command)
    }

    fn downloads_folder(&self) -> Option<PathBuf> {
        super::folder(&hub::shared()?.paths)
    }

    fn add_file(&self, file: Row) {
        browser_files::add(file);
    }

    fn rows(&self) -> Vec<Row> {
        bubble::all_rows()
    }

    fn watch(&self) -> &Mutex<Watch> {
        &bubble::WATCH
    }

    fn strings(&self) -> &'static Strings {
        // Each thread has to choose its language.
        if let Some(shared) = hub::shared() {
            language::initialize(&shared.store.snapshot());
        }
        language::strings()
    }

    fn run(&self, row: &Row, action: BubbleAction) {
        bubble::run(row, action);
    }

    fn drag(&self, browser: &str, path: PathBuf, received: Instant) -> bool {
        let Some(thread) = browser_thread_at_pointer(browser) else {
            return false;
        };
        let diagnostics =
            hub::shared().and_then(|shared| shared.perf.map(|perf| (perf, shared.clock)));
        oriel_shell::dragdrop::start_browser_drag(path, thread, received, move |started, result| {
            let Some((mut perf, clock)) = diagnostics else {
                return;
            };
            if let Some(started) = started {
                let _ = perf.event_at(
                    "browser_download_drag_start",
                    clock.elapsed().saturating_sub(started.elapsed()),
                    &[],
                );
            }
            let outcome = match result {
                Ok(Some(effect)) if effect == oriel_shell::clipboard::DROPEFFECT_COPY => "copy",
                Ok(Some(_)) => "cancelled",
                Ok(None) => "discarded",
                Err(_) => "error",
            };
            let _ = perf.event_at(
                "browser_download_drag_done",
                clock.elapsed(),
                &[("result", outcome)],
            );
        })
    }

    fn excluded_sites(&self) -> ExcludedSites {
        hub::shared()
            .map(|shared| shared.store.snapshot().download_excluded_sites())
            .unwrap_or_default()
    }

    fn set_excluded(&self, host: &str, excluded: bool) -> bool {
        hub::shared().is_some_and(|shared| {
            let saved = shared.store.set_download_site_excluded(host, excluded);
            saved.is_ok()
        })
    }

    fn turn_on_takeover(&self) -> bool {
        hub::shared()
            .is_some_and(|shared| shared.store.set(KEY_DOWNLOAD_TAKEOVER, true.into()).is_ok())
    }
}

fn handle_live(raw: &[u8], stop: &Stop) -> Vec<u8> {
    handle_with_env(raw, stop, &LiveEnv)
}

fn url_site(url: &str) -> Option<String> {
    let host = oriel_shell::fetch::host(url).ok()?;
    normalize_host(&host).ok()
}

pub(super) fn resolve_destination(
    paths: &AppPaths,
    settings: &Settings,
    downloads_folder: fn(&AppPaths) -> Option<PathBuf>,
    page: Option<&str>,
    url: &str,
    last_url: Option<&str>,
) -> Option<(PathBuf, Option<String>)> {
    let rules = super::Config::enabled(settings)
        .map(|c| c.rules)
        .unwrap_or_default();
    let page_site = page.and_then(url_site);
    let initial_site = url_site(url);
    let final_site = last_url.and_then(url_site);
    let matched = oriel_downloads::browser::source(
        &rules,
        page_site.as_deref().unwrap_or(""),
        initial_site.as_deref().unwrap_or(""),
        final_site.as_deref().unwrap_or(""),
    );
    let rule_folder = matched
        .and_then(|host| rules.matching(host))
        .and_then(|rule| rule.folders().first())
        .filter(|path| super::link::real_folder(path))
        .cloned();
    let folder = match rule_folder {
        Some(folder) => folder,
        None => downloads_folder(paths).filter(|path| super::link::real_folder(path))?,
    };
    let site = matched.map(str::to_owned).or(page_site).or(initial_site);
    Some((folder, site))
}

/// Splits the path that the user picked in the browser's save window. `None` leaves the
/// download to the browser: it can use places that we cannot, and only the browser knows
/// that the user agreed to replace an existing file.
fn picked_place(path: &str) -> Option<(PathBuf, String)> {
    let path = Path::new(path);
    let name = path.file_name()?.to_str()?;
    let folder = path.parent()?;
    let usable = super::link::real_folder(folder)
        && folder.is_dir()
        && oriel_shell::fetch::safe_leaf(name).as_deref() == Some(name)
        && matches!(path.try_exists(), Ok(false));
    usable.then(|| (folder.to_owned(), name.to_owned()))
}

fn reply_status(status: &str) -> Vec<u8> {
    json::to_vec(&json!({"status": status})).unwrap_or_default()
}

fn parse_id_value(value: &Value) -> Option<u64> {
    value.as_u64().filter(|id| (1..=MAX_TASK_ID).contains(id))
}

fn parse_task_id(msg: &Value) -> Option<u64> {
    parse_id_value(msg.get("task")?)
}

fn parse_task_list(msg: &Value) -> Option<Vec<u64>> {
    let items = msg.get("tasks")?.as_array()?;
    if items.len() > MAX_TASKS_QUERY {
        return None;
    }
    items.iter().map(parse_id_value).collect()
}

fn take_required_string(msg: &mut Value, key: &str) -> Option<Zeroizing<String>> {
    match msg.get_mut(key)?.take() {
        Value::String(s) if !s.is_empty() => Some(Zeroizing::new(s)),
        _ => None,
    }
}

fn take_opt_string(msg: &mut Value, key: &str) -> Result<Option<Zeroizing<String>>, ()> {
    let Some(slot) = msg.get_mut(key) else {
        return Ok(None);
    };
    match slot.take() {
        Value::Null => Ok(None),
        Value::String(s) if s.is_empty() => Ok(None),
        Value::String(s) => Ok(Some(Zeroizing::new(s))),
        _ => Err(()),
    }
}

fn parse_expires(value: Option<&Value>) -> Result<Option<SystemTime>, ()> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let Some(seconds) = value.as_f64().filter(|n| n.is_finite()) else {
        return Err(());
    };
    if seconds <= 0.0 {
        return Ok(Some(UNIX_EPOCH));
    }
    let far_future = || UNIX_EPOCH + Duration::from_secs(u64::from(u32::MAX) * 2);
    let time = Duration::try_from_secs_f64(seconds)
        .ok()
        .and_then(|d| UNIX_EPOCH.checked_add(d))
        .unwrap_or_else(far_future);
    Ok(Some(time))
}

fn take_string(item: &mut Value, key: &str) -> Result<Zeroizing<String>, ()> {
    match item.get_mut(key).map(Value::take) {
        Some(Value::String(s)) => Ok(Zeroizing::new(s)),
        _ => Err(()),
    }
}

fn parse_cookie(item: &mut Value) -> Result<Cookie, ()> {
    if !item.is_object() {
        return Err(());
    }
    let name = take_string(item, "name")?;
    let value = take_string(item, "value")?;
    let domain = match item.get_mut("domain").map(Value::take) {
        Some(Value::String(s)) => s,
        _ => return Err(()),
    };
    let host_only = item.get("hostOnly").and_then(Value::as_bool).ok_or(())?;
    let path = match item.get_mut("path").map(Value::take) {
        Some(Value::String(s)) => s,
        _ => return Err(()),
    };
    let secure = item.get("secure").and_then(Value::as_bool).ok_or(())?;
    let expires = parse_expires(item.get("expires"))?;
    Ok(Cookie {
        name,
        value,
        domain,
        host_only,
        path,
        secure,
        expires,
    })
}

fn take_cookies(msg: &mut Value, required: bool) -> Result<Vec<Cookie>, ()> {
    let Some(slot) = msg.get_mut("cookies") else {
        return if required { Err(()) } else { Ok(Vec::new()) };
    };
    match slot.take() {
        Value::Null if !required => Ok(Vec::new()),
        Value::Array(mut items) => items.iter_mut().map(parse_cookie).collect(),
        _ => Err(()),
    }
}

fn decode_form_body(encoded: &str) -> Result<Zeroizing<Vec<u8>>, ()> {
    if encoded.is_empty() {
        return Ok(Zeroizing::new(Vec::new()));
    }
    if encoded.len() > FormSubmission::MAX_BODY.div_ceil(3) * 4 || !encoded.len().is_multiple_of(4)
    {
        return Err(());
    }
    let data = encoded.trim_end_matches('=');
    let padding = encoded.len() - data.len();
    if padding > 2
        || !data
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+/".contains(&b))
    {
        return Err(());
    }
    let len = encoded.len() / 4 * 3 - padding;
    if len > FormSubmission::MAX_BODY {
        return Err(());
    }
    let mut bytes = Zeroizing::new(vec![0; len]);
    let mut written = len as u32;
    let flags = CRYPT_STRING(CRYPT_STRING_BASE64.0 | CRYPT_STRING_STRICT.0);
    // SAFETY: the input length is bounded and the output buffer holds `written` bytes.
    unsafe {
        CryptStringToBinaryA(
            encoded.as_bytes(),
            flags,
            Some(bytes.as_mut_ptr()),
            &mut written,
            None,
            None,
        )
    }
    .map_err(|_| ())?;
    if written as usize != len {
        return Err(());
    }
    Ok(bytes)
}

fn take_form(msg: &mut Value) -> Result<Option<FormSubmission>, ()> {
    let Some(form) = msg.get_mut("form") else {
        return Ok(None);
    };
    // Move every field into zeroizing storage before rejecting any malformed field.
    let content_type = take_string(form, "type");
    let origin = take_string(form, "origin");
    let encoded = take_string(form, "body");
    let body = decode_form_body(&encoded?)?;
    FormSubmission::new(content_type?, origin?, body)
        .map(Some)
        .map_err(|_| ())
}

pub(super) fn handle_with_env(raw: &[u8], stop: &Stop, env: &dyn HostEnv) -> Vec<u8> {
    dispatch_message(raw, stop, env).unwrap_or_else(|| reply_status("none"))
}

fn dispatch_message(raw: &[u8], stop: &Stop, env: &dyn HostEnv) -> Option<Vec<u8>> {
    let received = Instant::now();
    let mut msg = json::from_slice::<Value>(raw).ok()?;
    if !msg.is_object() || msg.get("v")?.as_u64() != Some(1) {
        return None;
    }
    let kind = msg.get("type")?.as_str()?;
    if !matches!(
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
        return Some(reply_status("unsupported"));
    }
    let browser = msg.get("browser")?.as_str()?;
    if !matches!(browser, "edge" | "chrome") {
        return None;
    }
    match kind {
        "ready" => ready(env),
        "take" => take(&mut msg, stop, env),
        "adopt" => {
            let reply = adopt(&mut msg, env)?;
            stop.recv_timeout(&reply, env.reply_timeout())
                .ok()
                .map(reply_status)
        }
        "confirm" => confirm(&msg, stop, env),
        "drop" => drop_offer(&msg, stop, env),
        "tasks" => tasks(&msg, stop, env),
        "cookies" => cookies(&mut msg, stop, env),
        "kept" => kept(&msg, env),
        "recent" => recent(env),
        "progress" => progress(env),
        "act" => act(&msg, env),
        "drag" => drag(&msg, browser, env, received),
        "links" => links(&msg, stop, env),
        "exclude" => exclude(&msg, env),
        "enable" => enable(env),
        _ => unreachable!(),
    }
}

fn ready(env: &dyn HostEnv) -> Option<Vec<u8>> {
    env.is_ready().then(|| reply_status("ok"))
}

/// The browser has a file that it did not hand over, and says nothing about it itself.
fn kept(msg: &Value, env: &dyn HostEnv) -> Option<Vec<u8>> {
    let path = Path::new(msg.get("path")?.as_str()?);
    let name = path.file_name()?.to_str()?.to_owned();
    let folder = path.parent().filter(|folder| folder.is_absolute())?;
    if !env.is_ready() {
        return None;
    }
    let file = match msg.get("how")?.as_str()? {
        "finished" => {
            // Every reply may have been lost even though the queue already saved this task.
            if parse_task_id(msg).is_some_and(|id| env.rows().iter().any(|row| row.id == id)) {
                return Some(reply_status("ok"));
            }
            BrowserFile::Finished
        }
        // The browser only gave up. That the file is there is our conclusion.
        "already" if path.is_file() => {
            let downloads = env.downloads_folder();
            BrowserFile::AlreadyThere {
                in_downloads: downloads.is_some_and(|downloads| same_folder(&downloads, folder)),
            }
        }
        _ => return None,
    };
    let size = msg.get("size").and_then(Value::as_u64);
    env.add_file(Row::of_browser(file, folder.to_owned(), name, size));
    Some(reply_status("ok"))
}

/// The list for the open bubble of the extension.
fn recent(env: &dyn HostEnv) -> Option<Vec<u8>> {
    if !env.is_ready() {
        return None;
    }
    let list = bubble::recent(env.watch(), env.rows(), env.strings(), Instant::now());
    json::to_vec(&list).ok()
}

/// For the icon of the extension.
fn progress(env: &dyn HostEnv) -> Option<Vec<u8>> {
    if !env.is_ready() {
        return None;
    }
    json::to_vec(&bubble::progress(env.watch(), env.rows())).ok()
}

/// The user has pressed a button in the bubble.
fn act(msg: &Value, env: &dyn HostEnv) -> Option<Vec<u8>> {
    let id: u64 = msg.get("id")?.as_str()?.parse().ok()?;
    let action = msg.get("action")?.as_str()?;
    if !env.is_ready() {
        return None;
    }
    let row = env.rows().into_iter().find(|row| row.id == id)?;
    let action = bubble::offered(&row, action, env.strings())?;
    env.run(&row, action);
    Some(reply_status("ok"))
}

fn drag(msg: &Value, browser: &str, env: &dyn HostEnv, received: Instant) -> Option<Vec<u8>> {
    use oriel_shell::dragdrop::BROWSER_DRAG_TIMEOUT;
    let id: u64 = msg.get("id")?.as_str()?.parse().ok()?;
    if !env.is_ready() || received.elapsed() > BROWSER_DRAG_TIMEOUT {
        return None;
    }
    let row = env.rows().into_iter().find(|row| row.id == id)?;
    let path = bubble::drag_file(&row, &super::current().tasks)?;
    if bubble::file_status(&path, |path| std::fs::metadata(path)) != FileStatus::Available {
        return None;
    }
    (received.elapsed() <= BROWSER_DRAG_TIMEOUT && env.drag(browser, path, received))
        .then(|| reply_status("ok"))
}

fn browser_thread_at_pointer(browser: &str) -> Option<u32> {
    use windows::Win32::{
        Foundation::POINT,
        System::Threading::GetCurrentProcessId,
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON},
            WindowsAndMessaging::{GetCursorPos, GetWindowThreadProcessId, WindowFromPoint},
        },
    };
    let mut point = POINT::default();
    let mut pid = 0;
    // SAFETY: read-only mouse and owner queries; bounded POINT and PID outputs.
    let thread = unsafe {
        if GetAsyncKeyState(VK_LBUTTON.0.into()) >= 0 {
            return None;
        }
        GetCursorPos(&mut point).ok()?;
        let thread = GetWindowThreadProcessId(WindowFromPoint(point), Some(&mut pid));
        if thread == 0 || pid == GetCurrentProcessId() {
            return None;
        }
        thread
    };
    let image = crate::window::platform::process_image(pid)?;
    browser_matches_image(browser, &image).then_some(thread)
}

fn browser_matches_image(browser: &str, path: &std::path::Path) -> bool {
    let expected = match browser {
        "chrome" => "chrome.exe",
        "edge" => "msedge.exe",
        _ => return false,
    };
    path.file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(expected))
}

fn drop_offer(msg: &Value, stop: &Stop, env: &dyn HostEnv) -> Option<Vec<u8>> {
    let id = parse_task_id(msg)?;
    let (tx, rx) = mpsc::channel();
    if !env.is_ready() || !env.send(direct::Command::Decline(id, Some(tx))) {
        return Some(reply_status("ok"));
    }
    let taken = stop.recv_timeout(&rx, env.reply_timeout()).ok()?;
    Some(reply_status(if taken { "taken" } else { "ok" }))
}

fn confirm(msg: &Value, stop: &Stop, env: &dyn HostEnv) -> Option<Vec<u8>> {
    let id = parse_task_id(msg)?;
    let (tx, rx) = mpsc::channel();
    if !env.is_ready() || !env.send(direct::Command::Take(id, tx)) {
        return None;
    }
    stop.recv_timeout(&rx, env.reply_timeout())
        .ok()?
        .then(|| reply_status("taken"))
}

fn tasks(msg: &Value, stop: &Stop, env: &dyn HostEnv) -> Option<Vec<u8>> {
    let ids = parse_task_list(msg)?;
    let (tx, rx) = mpsc::channel();
    if !env.is_ready() || !env.send(direct::Command::Tasks(ids, tx)) {
        return None;
    }
    let rows = stop.recv_timeout(&rx, env.reply_timeout()).ok()?;
    let list: Vec<Value> = rows
        .into_iter()
        .map(|(task, state)| json!({"task": task, "state": state.as_str()}))
        .collect();
    json::to_vec(&json!({"status": "ok", "tasks": list})).ok()
}

/// The user wants the browser to download from this site. `tasks` are the downloads that the
/// asking browser has handed over. A form has no `url`, because only a new click on the page
/// can send it again.
fn links(msg: &Value, stop: &Stop, env: &dyn HostEnv) -> Option<Vec<u8>> {
    let host = normalize_host(msg.get("host")?.as_str()?).ok()?;
    let ids = parse_task_list(msg)?;
    let (tx, rx) = mpsc::channel();
    if !env.is_ready() || !env.send(direct::Command::Links(ids, tx)) {
        return None;
    }
    let found = stop.recv_timeout(&rx, env.reply_timeout()).ok()?;
    let list: Vec<Value> = found
        .into_iter()
        .filter(|link| is_from(&host, link))
        .map(|link| json!({"task": link.id, "url": link.url}))
        .collect();
    json::to_vec(&json!({"status": "ok", "tasks": list})).ok()
}

/// A rule for a site also names the downloads of its subdomains, so the site of the download
/// may be above or below the one that the user is on.
fn is_from(host: &str, link: &BrowserLink) -> bool {
    [&link.site, &link.host]
        .into_iter()
        .any(|site| covers(host, site) || covers(site, host))
}

fn exclude(msg: &Value, env: &dyn HostEnv) -> Option<Vec<u8>> {
    let host = normalize_host(msg.get("host")?.as_str()?).ok()?;
    let excluded = msg.get("excluded")?.as_bool()?;
    if !env.is_ready() || !env.set_excluded(&host, excluded) {
        return None;
    }
    let sites = env.excluded_sites();
    json::to_vec(&json!({"status": "ok", "excluded": sites.entries()})).ok()
}

/// The user has allowed the extension to take over the downloads of all sites.
fn enable(env: &dyn HostEnv) -> Option<Vec<u8>> {
    let is_on = env.is_ready() && env.turn_on_takeover();
    is_on.then(|| json::to_vec(&json!({"status": "ok", "takeover": true})).unwrap_or_default())
}

fn cookies(msg: &mut Value, stop: &Stop, env: &dyn HostEnv) -> Option<Vec<u8>> {
    let id = parse_task_id(msg)?;
    let agent = take_opt_string(msg, "agent").ok()?;
    let page = take_opt_string(msg, "page").ok()?;
    let cookies = take_cookies(msg, true).ok()?;
    if !env.is_ready() {
        return None;
    }
    let identity = Identity::new(
        agent.as_deref().map_or("", String::as_str),
        page.as_deref().map_or("", String::as_str),
        cookies,
    );
    let (tx, rx) = mpsc::channel();
    if !env.send(direct::Command::Supply(id, identity, tx)) {
        return None;
    }
    stop.recv_timeout(&rx, env.reply_timeout())
        .ok()?
        .then(|| reply_status("ok"))
}

fn sites_allowed(
    env: &dyn HostEnv,
    url: &str,
    page: Option<&Zeroizing<String>>,
    last_url: Option<&Zeroizing<String>>,
) -> bool {
    let excluded = env.excluded_sites();
    let blocked = [
        page.map(|s| s.as_str()),
        Some(url),
        last_url.map(|s| s.as_str()),
    ]
    .into_iter()
    .flatten()
    .filter_map(url_site)
    .any(|site| excluded.contains(&site));
    !blocked
}

pub(super) struct Adoption {
    pub id: u64,
    pub path: PathBuf,
    pub size: u64,
    pub site: String,
}

fn adopt(msg: &mut Value, env: &dyn HostEnv) -> Option<mpsc::Receiver<&'static str>> {
    if !env.is_ready() {
        return None;
    }
    let id = parse_task_id(msg)?;
    let url = take_required_string(msg, "url")?;
    let initial = url_site(&url)?;
    let last_url = take_opt_string(msg, "final").ok()?;
    if let Some(last) = &last_url {
        oriel_shell::fetch::host(last).ok()?;
    }
    let page = take_opt_string(msg, "page").ok()?;
    if !sites_allowed(env, &url, page.as_ref(), last_url.as_ref()) {
        return None;
    }
    let site = page.as_ref().and_then(|p| url_site(p)).unwrap_or(initial);
    let path = take_required_string(msg, "path")?;
    let path = Path::new(path.as_str());
    if !super::link::real_folder(path.parent()?)
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return None;
    }
    let file = Adoption {
        id,
        path: path.to_owned(),
        size: msg.get("size")?.as_u64()?,
        site,
    };
    let (tx, rx) = mpsc::channel();
    env.send(direct::Command::Adopt(file, tx)).then_some(rx)
}

fn take(msg: &mut Value, stop: &Stop, env: &dyn HostEnv) -> Option<Vec<u8>> {
    let form = take_form(msg).ok()?;
    let id = parse_task_id(msg)?;
    let url = take_required_string(msg, "url")?;
    oriel_shell::fetch::host(&url).ok()?;
    let mut last_url = take_opt_string(msg, "final").ok()?;
    if last_url
        .as_ref()
        .is_some_and(|u| oriel_shell::fetch::host(u).is_err())
    {
        if form.is_some() {
            return None;
        }
        last_url = None;
    }
    let page = take_opt_string(msg, "page").ok()?;
    let picked = match take_opt_string(msg, "place").ok()? {
        Some(place) => Some(picked_place(&place)?),
        None => None,
    };
    let raw_name = take_opt_string(msg, "name").ok()?;
    let name = raw_name
        .as_deref()
        .and_then(|s| oriel_shell::fetch::safe_leaf(s));
    let size = msg.get("size").and_then(Value::as_u64).filter(|&n| n > 0);
    let mime = take_opt_string(msg, "mime").ok()?;
    let agent = take_opt_string(msg, "agent").ok()?;
    let cookies = take_cookies(msg, false).ok()?;
    if !env.is_ready() {
        return None;
    }
    // The extension checks this first. Its list may be older than what another browser changed.
    let was_asked_for = msg.get("asked").and_then(Value::as_bool) == Some(true);
    if !was_asked_for && !sites_allowed(env, &url, page.as_ref(), last_url.as_ref()) {
        return None;
    }
    let (folder, site) = env.destination(
        page.as_deref().map(String::as_str),
        &url,
        last_url.as_deref().map(String::as_str),
    )?;
    // The rules of the site still apply: they add their copies to the picked folder.
    let (folder, name) = match picked {
        Some((folder, name)) => (folder, Some(name)),
        None => (folder, name),
    };
    let identity = Identity::new(
        agent.as_deref().map_or("", String::as_str),
        page.as_deref().map_or("", String::as_str),
        cookies,
    );
    let identity = match form {
        Some(form) => identity.with_form(form),
        None => identity,
    };
    let click = Box::new(Click {
        request: Request {
            id,
            url: (*url).clone(),
            folder,
            name,
            site,
        },
        last_url: last_url.as_deref().cloned(),
        size,
        content_type: mime.as_deref().cloned(),
        identity,
    });
    drop(url);
    drop(last_url);
    drop(page);
    drop(agent);

    let (held_tx, held_rx) = mpsc::channel();
    let abandoned = Arc::new(AtomicBool::new(false));
    if !env.send(direct::Command::Offer {
        click,
        held: held_tx,
        abandoned: abandoned.clone(),
    }) {
        return None;
    }
    match stop.recv_timeout(&held_rx, env.offer_timeout()) {
        Ok(()) => return Some(reply_status("held")),
        Err(mpsc::RecvTimeoutError::Timeout) => {}
        Err(mpsc::RecvTimeoutError::Disconnected) if stop.is_stopped() => {}
        Err(mpsc::RecvTimeoutError::Disconnected) => return None,
    }
    abandoned.store(true, Ordering::Release);
    let _ = env.send(direct::Command::Decline(id, None));
    None
}

#[cfg(test)]
mod tests;
