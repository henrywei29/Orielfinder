use super::*;
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::atomic::{AtomicU8, Ordering},
};

const RUN: u8 = 0;
const SHUTDOWN: u8 = 1;
const PAUSE: u8 = 2;
const CANCEL: u8 = 3;

/// A user-configured endpoint. The credential is protected even in queue snapshots.
#[derive(Clone)]
pub struct Aria2 {
    ipv6: bool,
    port: u16,
    secret: Vec<u8>,
    mister_dm: bool,
}

impl Aria2 {
    pub const DEFAULT_PORT: u16 = 6800;

    pub fn new(ipv6: bool, port: u16, secret: &str) -> io::Result<Self> {
        Self::build(ipv6, port, secret, false)
    }

    pub fn for_mister_dm(ipv6: bool, port: u16, secret: &str) -> io::Result<Self> {
        Self::build(ipv6, port, secret, true)
    }

    fn build(ipv6: bool, port: u16, secret: &str, mister_dm: bool) -> io::Result<Self> {
        if port == 0 || secret.trim().is_empty() || secret.chars().any(char::is_control) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(Self {
            ipv6,
            port,
            secret: fetch::protect(secret.as_bytes())?,
            mister_dm,
        })
    }

    pub fn is_mister_dm(&self) -> bool {
        self.mister_dm
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn with_port(mut self, port: u16) -> Self {
        self.port = port.max(1);
        self
    }

    pub(super) fn check_secret(&self) -> Result<(), Failure> {
        self.client().map(drop)
    }

    pub fn label(&self) -> &'static str {
        if self.mister_dm {
            "Mister DM"
        } else {
            "aria2"
        }
    }

    pub(super) fn row(&self) -> Value {
        let mut row =
            json!({"kind": "aria2", "ipv6": self.ipv6, "port": self.port, "secret": self.secret});
        if self.mister_dm {
            row["mdm"] = json!(true);
        }
        row
    }

    pub(super) fn decode(row: &Value) -> Option<Self> {
        let port = u16::try_from(row.get("port")?.as_u64()?).ok()?;
        let secret: Vec<u8> = serde_json::from_value(row.get("secret")?.clone()).ok()?;
        let mister_dm = row.get("mdm").and_then(Value::as_bool).unwrap_or(false);
        (port != 0 && !secret.is_empty()).then_some(Self {
            ipv6: row.get("ipv6")?.as_bool()?,
            port,
            secret,
            mister_dm,
        })
    }

    /// Check availability and authentication without sending a download.
    pub fn version(&self) -> Result<String, Failure> {
        self.client()?.version().map_err(RpcError::failure)
    }

    fn client(&self) -> Result<Client<'_>, Failure> {
        let secret = fetch::unprotect(&self.secret)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .ok_or(Failure::ExternalAuthentication)?;
        Ok(Client {
            config: self,
            token: format!("token:{secret}"),
        })
    }

    pub(super) fn start(&self, work: Work) -> io::Result<Box<dyn Running>> {
        let config = self.clone();
        let control = Arc::new(RemoteControl::default());
        let remote = control.clone();
        let worker = thread::Builder::new()
            .name("download-aria2".into())
            .spawn(move || execute(&config, &work, &remote))?;
        Ok(Box::new(Remote {
            control,
            worker: Some(worker),
        }))
    }

    pub(super) fn stop_transfer(&self, gid: &str, accepted: bool) -> Result<(), Failure> {
        match self.client()?.stop_transfer(gid, accepted) {
            Err(RpcError::UnknownGid) if accepted => Ok(()),
            result => result.map_err(RpcError::failure),
        }
    }
}

pub(super) fn valid_gid(gid: &str) -> bool {
    gid.len() == 16 && gid.bytes().all(|byte| byte.is_ascii_hexdigit()) && gid != "0000000000000000"
}

impl Backend for Aria2 {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            pause: true,
            resume: true,
            cancel: true,
            progress: true,
            confirm_completion: true,
        }
    }

    fn submit(&self, work: Work) -> io::Result<Box<dyn Running>> {
        if work.identity.is_some() || work.trial.is_some() || !selection::eligible_work(&work) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.start(work)
    }

    fn resume(&self, work: Work) -> io::Result<Box<dyn Running>> {
        self.submit(work)
    }
}

#[derive(Default)]
struct RemoteControl {
    action: AtomicU8,
    progress: Mutex<Progress>,
}

struct Remote {
    control: Arc<RemoteControl>,
    worker: Option<JoinHandle<Result<PathBuf, Failure>>>,
}

impl Remote {
    fn change(&self, action: u8) {
        self.control.action.fetch_max(action, Ordering::AcqRel);
        if let Some(worker) = &self.worker {
            worker.thread().unpark();
        }
    }
}

impl Running for Remote {
    fn pause(&mut self) {
        self.change(PAUSE);
    }
    fn cancel(&mut self) {
        self.change(CANCEL);
    }
    fn shutdown(&mut self) {
        self.change(SHUTDOWN);
    }
    fn progress(&self) -> Progress {
        *self.control.progress.lock().unwrap()
    }

    fn finish(&mut self) -> Option<Result<PathBuf, Failure>> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        Some(self.worker.take()?.join().unwrap_or(Err(Failure::Io)))
    }
}

enum RpcError {
    Unavailable,
    Authentication,
    UnknownGid,
    UnsupportedGid,
    UncertainAdd,
    Rejected,
    Response,
}

impl RpcError {
    fn failure(self) -> Failure {
        match self {
            Self::Unavailable => Failure::ExternalUnavailable,
            Self::Authentication => Failure::ExternalAuthentication,
            Self::UnknownGid => Failure::Missing,
            Self::UncertainAdd => Failure::ExternalUncertain,
            _ => Failure::Response,
        }
    }

    fn from_reply(error: &Value) -> Self {
        // The server can echo arguments. Classify its text here and discard it.
        let message = error["message"]
            .as_str()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if message.contains("unauthoriz")
            || message.contains("authentication")
            || message.contains("token")
            || message.contains("secret")
            || message.contains("forbidden")
        {
            Self::Authentication
        } else if (message.contains("gid")
            && (message.contains("not found")
                || message.contains("not exist")
                || message.contains("unknown gid")))
            || message == "not found"
            || message.contains("download not found")
            || message.contains("task not found")
        {
            Self::UnknownGid
        } else if message.contains("gid")
            && (message.contains("unsupported")
                || message.contains("unrecognized")
                || message.contains("not supported")
                || message.contains("unknown option")
                || message.contains("invalid option"))
        {
            Self::UnsupportedGid
        } else {
            Self::Rejected
        }
    }
}

struct Client<'a> {
    config: &'a Aria2,
    token: String,
}

impl Client<'_> {
    fn call(&self, method: &str, mut params: Vec<Value>) -> Result<Value, RpcError> {
        params.insert(0, json!(self.token));
        let request = json!({"jsonrpc":"2.0", "id":1, "method":method, "params":params});
        let (status, body) = oriel_shell::local_download_rpc(
            self.config.ipv6,
            self.config.port,
            &serde_json::to_vec(&request).map_err(|_| RpcError::Response)?,
        )
        .map_err(|error| {
            if error.kind() == io::ErrorKind::NotConnected {
                RpcError::Unavailable
            } else {
                RpcError::Response
            }
        })?;
        match status {
            200 => {}
            401 | 403 => return Err(RpcError::Authentication),
            _ => return Err(RpcError::Response),
        }
        let mut reply: Value = serde_json::from_slice(&body).map_err(|_| RpcError::Response)?;
        if reply["id"] != 1 || reply["jsonrpc"] != "2.0" {
            return Err(RpcError::Response);
        }
        if let Some(error) = reply.get("error") {
            return Err(RpcError::from_reply(error));
        }
        reply
            .as_object_mut()
            .and_then(|reply| reply.remove("result"))
            .ok_or(RpcError::Response)
    }

    fn version(&self) -> Result<String, RpcError> {
        self.call("aria2.getVersion", vec![])?["version"]
            .as_str()
            .filter(|version| {
                version.len() <= 64
                    && version
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || ".-+_".contains(ch))
            })
            .map(str::to_owned)
            .ok_or(RpcError::Response)
    }

    fn control(&self, method: &str, gid: &str) -> Result<(), RpcError> {
        self.call(method, vec![json!(gid)]).map(|_| ())
    }

    fn stop_transfer(&self, gid: &str, accepted: bool) -> Result<(), RpcError> {
        match self.control("aria2.remove", gid) {
            Ok(()) => {
                let _ = self.control("aria2.removeDownloadResult", gid);
                Ok(())
            }
            // Finished transfers may only be removed from RPC history.
            Err(RpcError::Rejected) if accepted => self.control("aria2.removeDownloadResult", gid),
            Err(error) => Err(error),
        }
    }
}

struct Transfer {
    gid: String,
    accepted: bool,
}

fn execute(config: &Aria2, work: &Work, remote: &RemoteControl) -> Result<PathBuf, Failure> {
    let client = config.client()?;
    let mut transfer = start_transfer(&client, work, remote)?;
    let mut may_unpause = true;
    loop {
        match remote.action.load(Ordering::Acquire) {
            SHUTDOWN => return Err(Failure::Stopped),
            CANCEL => return cancel(&client, work, &transfer),
            _ => {}
        }
        let status = poll_status(&client, work, remote, &mut transfer)?;
        if remote.action.load(Ordering::Acquire) == CANCEL {
            return cancel(&client, work, &transfer);
        }
        match status["status"].as_str() {
            Some("complete") => return finish_transfer(&client, work, &transfer.gid, &status),
            Some("error" | "removed") => {
                fail_transfer(work, Failure::Response)?;
                let _ = client.control("aria2.removeDownloadResult", &transfer.gid);
                return Err(Failure::Response);
            }
            Some("active" | "waiting" | "paused") => {}
            _ => return Err(Failure::Response),
        }
        update_pause(
            &client,
            work,
            remote,
            &transfer.gid,
            status["status"] == "paused",
            may_unpause,
        )?;
        may_unpause = false;
        thread::park_timeout(Duration::from_secs(1));
    }
}

fn start_transfer(
    client: &Client<'_>,
    work: &Work,
    remote: &RemoteControl,
) -> Result<Transfer, Failure> {
    let (gid, accepted, phase) = {
        let mut state = work.state.lock().unwrap();
        let task = state.task(work.id).map_err(|_| Failure::Stopped)?;
        (task.external_id.clone(), task.external_accepted, task.phase)
    };
    remote.action.fetch_max(
        match phase {
            Phase::Cancelling => CANCEL,
            Phase::Paused => PAUSE,
            _ => RUN,
        },
        Ordering::AcqRel,
    );
    if let Some(gid) = gid {
        return Ok(Transfer { gid, accepted });
    }
    if remote.action.load(Ordering::Acquire) != RUN {
        return Err(Failure::Stopped);
    }
    submit_transfer(client, work, remote)
}

fn submit_transfer(
    client: &Client<'_>,
    work: &Work,
    remote: &RemoteControl,
) -> Result<Transfer, Failure> {
    client.version().map_err(RpcError::failure)?;
    if remote.action.load(Ordering::Acquire) != RUN {
        return Err(Failure::Stopped);
    }
    let proposed = oriel_shell::new_download_rpc_id().map_err(|_| Failure::Io)?;
    save_gid(work, &proposed, false)?;
    match add(client, work, &proposed) {
        Ok(gid) => {
            save_gid(work, &gid, true)?;
            Ok(Transfer {
                gid,
                accepted: true,
            })
        }
        Err(RpcError::Unavailable | RpcError::Response) => Ok(Transfer {
            gid: proposed,
            accepted: false,
        }),
        Err(RpcError::UncertainAdd) => {
            fail_transfer(work, Failure::ExternalUncertain)?;
            Err(Failure::ExternalUncertain)
        }
        Err(error) => {
            let failure = error.failure();
            if failure == Failure::ExternalAuthentication {
                clear_gid(work)?;
            } else {
                fail_transfer(work, failure)?;
            }
            Err(failure)
        }
    }
}

fn poll_status(
    client: &Client<'_>,
    work: &Work,
    remote: &RemoteControl,
    transfer: &mut Transfer,
) -> Result<Value, Failure> {
    let status = match client.call(
        "aria2.tellStatus",
        vec![
            json!(transfer.gid),
            json!(["status", "totalLength", "completedLength", "files"]),
        ],
    ) {
        Ok(status) => status,
        Err(RpcError::UnknownGid) => {
            let reason = if transfer.accepted {
                Failure::Missing
            } else {
                Failure::ExternalUncertain
            };
            fail_transfer(work, reason)?;
            return Err(reason);
        }
        Err(error) => return Err(error.failure()),
    };
    if !transfer.accepted {
        save_gid(work, &transfer.gid, true)?;
        transfer.accepted = true;
    }
    let total = length(&status["totalLength"]);
    *remote.progress.lock().unwrap() = Progress {
        total,
        downloaded: length(&status["completedLength"]).unwrap_or_default(),
        streams: 0,
        can_resume: true,
    };
    update_status(work, &status)?;
    Ok(status)
}

fn reported_path(status: &Value) -> Option<&Path> {
    let files = status["files"].as_array()?;
    if files.len() != 1 {
        return None;
    }
    Some(Path::new(files[0]["path"].as_str()?))
}

fn update_status(work: &Work, status: &Value) -> Result<(), Failure> {
    let folder = work.part.parent().ok_or(Failure::Response)?;
    let new_name = reported_path(status).and_then(|path| {
        let parent = path.parent()?;
        let name = path.file_name()?.to_str()?;
        (path.is_absolute()
            && fetch::safe_leaf(name).as_deref() == Some(name)
            && oriel_downloads::resolve_folder(parent).ok().as_deref() == Some(folder))
        .then_some(name)
    });
    let mut state = work.state.lock().unwrap();
    let task = state.task(work.id).map_err(|_| Failure::Stopped)?;
    if task.phase == Phase::Cancelling {
        return Ok(());
    }
    task.backend_wait = None;
    let resumed = status["status"] != "paused" && task.external_paused;
    if resumed {
        task.external_paused = false;
    }
    if let Some(name) = new_name.filter(|name| task.name.as_deref() != Some(*name)) {
        task.name = Some(name.to_owned());
        let path = task.path();
        state.reserve_path(work.id, path);
        state.save().map_err(|_| Failure::Io)?;
    } else if resumed {
        state.save().map_err(|_| Failure::Io)?;
    }
    Ok(())
}

fn finish_transfer(
    client: &Client<'_>,
    work: &Work,
    gid: &str,
    status: &Value,
) -> Result<PathBuf, Failure> {
    let verified = (|| {
        let size = length(&status["totalLength"])
            .filter(|&size| length(&status["completedLength"]) == Some(size))
            .ok_or(Failure::Response)?;
        let path = reported_path(status).ok_or(Failure::Response)?;
        work.complete_external(path, size)
    })();
    match verified {
        Ok(_) => {
            let _ = client.control("aria2.removeDownloadResult", gid);
        }
        Err(reason @ (Failure::Missing | Failure::Response | Failure::AttachmentBlocked)) => {
            fail_transfer(work, reason)?;
            let _ = client.control("aria2.removeDownloadResult", gid);
        }
        Err(_) => {}
    }
    verified
}

fn update_pause(
    client: &Client<'_>,
    work: &Work,
    remote: &RemoteControl,
    gid: &str,
    paused: bool,
    may_unpause: bool,
) -> Result<(), Failure> {
    if remote.action.load(Ordering::Acquire) == PAUSE {
        if !paused {
            client
                .control("aria2.pause", gid)
                .map_err(RpcError::failure)?;
        }
        set_paused(work, true)?;
        return Err(Failure::Stopped);
    }
    if may_unpause && paused {
        client
            .control("aria2.unpause", gid)
            .map_err(RpcError::failure)?;
        set_paused(work, false)?;
    }
    Ok(())
}

fn set_paused(work: &Work, paused: bool) -> Result<(), Failure> {
    let mut state = work.state.lock().unwrap();
    let task = state.task(work.id).map_err(|_| Failure::Stopped)?;
    if task.external_paused != paused {
        task.external_paused = paused;
        state.save().map_err(|_| Failure::Io)?;
    }
    Ok(())
}
fn length(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn add(client: &Client<'_>, work: &Work, gid: &str) -> Result<String, RpcError> {
    let folder = work.part.parent().ok_or(RpcError::Rejected)?;
    // aria2 auto-renames on conflict. Compatible servers should never overwrite.
    let mut opts =
        json!({"dir":folder,"gid":gid,"allow-overwrite":"false","auto-file-renaming":"true"});
    if let Some(name) = &work.name {
        opts["out"] = json!(name);
    }
    let submit = |opts| client.call("aria2.addUri", vec![json!([work.url]), opts]);
    let result = match submit(opts.clone()) {
        Err(RpcError::UnsupportedGid) => {
            // Only an explicit rejection permits another add. A missing reply to
            // a server-assigned ID cannot be queried by GID and must not retry automatically.
            opts.as_object_mut()
                .ok_or(RpcError::Rejected)?
                .remove("gid");
            match submit(opts) {
                Ok(value) => value,
                Err(RpcError::Unavailable | RpcError::Response) => {
                    return Err(RpcError::UncertainAdd);
                }
                Err(other) => return Err(other),
            }
        }
        result => result?,
    };
    result
        .as_str()
        .filter(|id| valid_gid(id))
        .map(str::to_owned)
        .ok_or(RpcError::Response)
}

fn save_gid(work: &Work, gid: &str, accepted: bool) -> Result<(), Failure> {
    let mut state = work.state.lock().unwrap();
    let task = state.task(work.id).map_err(|_| Failure::Stopped)?;
    if !accepted && task.phase != Phase::Downloading {
        return Err(Failure::Stopped);
    }
    task.external_id = Some(gid.to_owned());
    task.external_accepted = accepted;
    if !accepted {
        task.name = work.name.clone().or_else(|| fetch::url_leaf(&work.url));
        if task.name.is_some() {
            let path = task.path();
            state.reserve_path(work.id, path);
        }
    }
    state.save().map_err(|_| Failure::Io)
}

fn clear_gid(work: &Work) -> Result<(), Failure> {
    update_gid(work, None)
}

fn fail_transfer(work: &Work, reason: Failure) -> Result<(), Failure> {
    update_gid(work, Some(reason))
}

fn update_gid(work: &Work, failure: Option<Failure>) -> Result<(), Failure> {
    let mut state = work.state.lock().unwrap();
    let task = state.task(work.id).map_err(|_| Failure::Stopped)?;
    task.external_id = None;
    task.external_accepted = false;
    task.external_paused = false;
    if let Some(failure) = failure.filter(|_| task.phase != Phase::Cancelling) {
        task.phase = Phase::Failed(failure);
    }
    state.release_path(work.id);
    state.save().map_err(|_| Failure::Io)
}

fn cancel(client: &Client<'_>, work: &Work, transfer: &Transfer) -> Result<PathBuf, Failure> {
    match client.stop_transfer(&transfer.gid, transfer.accepted) {
        Ok(()) | Err(RpcError::UnknownGid) => {}
        Err(error) => return Err(error.failure()),
    }
    clear_gid(work)?;
    Err(Failure::Stopped)
}
