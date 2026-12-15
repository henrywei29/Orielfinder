use super::{
    export::{ExportJob, ExportOp, ExportReply},
    launch::{self, Connection, LOW_RID, MEDIUM_RID},
    section::{Section, View},
    snapshot::{Snapshot, SourceId},
    Command, Control, DocumentKey, ErrorCode, Event, Operation, Output, PdfError, Rotation, Source,
    Ticket,
};
use crate::{lock, IconBitmap};
use oriel_core::{identity, log};
use oriel_preview::pdf::{
    fit_page, pixel_bytes, slot_range, Frame, Message, MAX_PDF_BYTES, MAX_SLOT_BYTES,
};
use std::{
    collections::{HashMap, VecDeque},
    io,
    path::{Path, PathBuf},
    sync::{atomic::Ordering, mpsc, Arc},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{
        Memory::{FILE_MAP_READ, FILE_MAP_WRITE},
        Threading::INFINITE,
    },
};

struct Worker {
    control: Arc<Control>,
    exe: Option<PathBuf>,
    allow_test: bool,
    transport: Option<Connection>,
    pixels: Option<Pixels>,
    documents: HashMap<u64, Document>,
    failures: VecDeque<Instant>,
    document_deaths: HashMap<FaultKey, u8>,
    disabled: bool,
    fallback: Option<String>,
    fallback_logged: bool,
    next_req: u64,
}

struct Pixels {
    _section: Section,
    view: View,
    capacity: u32,
    slot: u8,
}

struct Document {
    key: Arc<DocumentKey>,
    source: Input,
    pages: Option<Vec<[f32; 2]>>,
    fault: FaultKey,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum FaultKey {
    File(SourceId),
    Handle(u64),
}

struct DeferredSnapshot(Option<Snapshot>);

impl Drop for DeferredSnapshot {
    fn drop(&mut self) {
        let snapshot = self.0.take();
        let _ = std::thread::Builder::new()
            .name("oriel-pdf-cleanup".into())
            .spawn(move || drop(snapshot));
    }
}

enum Input {
    Snapshot(DeferredSnapshot),
    Section(Section),
}

impl Input {
    fn prepare(source: Source) -> Result<Self, PdfError> {
        match source {
            Source::Snapshot(snapshot) => Ok(Self::Snapshot(DeferredSnapshot(Some(snapshot)))),
            Source::Bytes(bytes) if bytes.len() > MAX_PDF_BYTES as usize => {
                Err(PdfError::Document(ErrorCode::TooLarge))
            }
            Source::Bytes(bytes) if bytes.is_empty() => Err(PdfError::Document(ErrorCode::Corrupt)),
            Source::Bytes(bytes) => Ok(Self::Section(
                Section::from_bytes(&bytes).map_err(PdfError::Source)?,
            )),
        }
    }

    fn section(&self) -> &Section {
        match self {
            Self::Snapshot(snapshot) => snapshot.0.as_ref().expect("live snapshot").section(),
            Self::Section(section) => section,
        }
    }

    fn fault_key(&self, id: u64) -> FaultKey {
        match self {
            Self::Snapshot(snapshot) => snapshot
                .0
                .as_ref()
                .and_then(Snapshot::source_id)
                .map_or(FaultKey::Handle(id), FaultKey::File),
            Self::Section(_) => FaultKey::Handle(id),
        }
    }
}

enum Failure {
    Public(PdfError),
    Broken(io::Error),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Broken(error)
    }
}

fn unexpected() -> Failure {
    Failure::Broken(io::Error::new(
        io::ErrorKind::InvalidData,
        "unexpected PDF host response",
    ))
}

pub(super) fn run(
    control: Arc<Control>,
    rx: mpsc::Receiver<Command>,
    exe: Option<PathBuf>,
    allow_test: bool,
) {
    let mut worker = Worker {
        control,
        exe,
        allow_test,
        transport: None,
        pixels: None,
        documents: HashMap::new(),
        failures: VecDeque::new(),
        document_deaths: HashMap::new(),
        disabled: false,
        fallback: None,
        fallback_logged: false,
        next_req: 1,
    };
    worker.run(rx);
    worker.disconnect();
}

impl Worker {
    fn run(&mut self, rx: mpsc::Receiver<Command>) {
        let control = Arc::clone(&self.control);
        let quit = control.quit.raw();
        let ready = control.ready.raw();
        while !control.stopped.load(Ordering::Acquire) {
            if let Some(host) = &self.transport {
                if launch::wait(&[host.process()], 0) != WAIT_TIMEOUT {
                    self.lost(None, None);
                }
            }
            match rx.try_recv() {
                Ok(command) => self.command(command),
                Err(mpsc::TryRecvError::Disconnected) => break,
                Err(mpsc::TryRecvError::Empty) => {
                    let result = if let Some(host) = &self.transport {
                        launch::wait(&[quit, host.process(), ready], INFINITE)
                    } else {
                        launch::wait(&[quit, ready], INFINITE)
                    };
                    if result == WAIT_OBJECT_0 || result.0 > WAIT_OBJECT_0.0 + 2 {
                        break;
                    }
                }
            }
        }
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Prespawn => {
                let _ = self.ensure_host();
            }
            Command::Open(key, source) => {
                let result = self.open(Arc::clone(&key), source);
                self.finish(&key, Ticket(key.id), result);
            }
            Command::Request(key, ticket, op) if !key.cancelled() => {
                let cancel = match &op {
                    Operation::Render { cancel, .. } => cancel.clone(),
                    _ => None,
                };
                if cancel
                    .as_ref()
                    .is_some_and(|flag| flag.load(Ordering::Acquire))
                {
                    return;
                }
                let result = self.request(&key, op);
                if matches!(&result, Err(Failure::Broken(_)))
                    || !cancel
                        .as_ref()
                        .is_some_and(|flag| flag.load(Ordering::Acquire))
                {
                    self.finish(&key, ticket, result);
                }
            }
            Command::Close(id) => self.close(id),
            Command::Export(job) => self.export(*job),
            Command::Cancel => {
                let ids: Vec<_> = self
                    .documents
                    .values()
                    .filter(|doc| doc.key.cancelled())
                    .map(|doc| doc.key.id)
                    .collect();
                for id in ids {
                    self.close(id);
                }
            }
            #[cfg(debug_assertions)]
            Command::Crash if self.transport.is_some() => match self.exchange(Message::Crash) {
                Err(Failure::Broken(e)) => {
                    self.lost(Some(e), None);
                }
                Err(Failure::Public(PdfError::Document(ErrorCode::Unsupported))) => {}
                _ => {
                    self.lost(Some(io::Error::other("invalid crash response")), None);
                }
            },
            _ => {}
        }
    }

    fn open(&mut self, key: Arc<DocumentKey>, source: Source) -> Result<Output, Failure> {
        let source = Input::prepare(source).map_err(Failure::Public)?;
        let fault = source.fault_key(key.id);
        if key.cancelled() {
            return Err(Failure::Public(PdfError::HostUnavailable));
        }
        if self.poisoned(fault) {
            return Err(Failure::Public(PdfError::Document(ErrorCode::Corrupt)));
        }
        let result = self
            .ensure_host()
            .and_then(|()| self.open_section(key.id, source.section()));
        // The caller already owns a DocHandle. Keep its input after a host
        // failure even if the first Open had no successful response.
        if !matches!(&result, Err(Failure::Public(PdfError::Document(_)))) {
            self.documents.insert(
                key.id,
                Document {
                    key,
                    source,
                    pages: result.as_ref().ok().cloned(),
                    fault,
                },
            );
        }
        result.map(|pages| Output::Opened { pages })
    }

    fn request(&mut self, key: &DocumentKey, op: Operation) -> Result<Output, Failure> {
        let Some(mut doc) = self.documents.remove(&key.id) else {
            return Err(Failure::Public(PdfError::HostUnavailable));
        };
        let result = (|| {
            if self.poisoned(doc.fault) {
                return Err(Failure::Public(PdfError::Document(ErrorCode::Corrupt)));
            }
            self.ensure_host()?;
            if doc.pages.is_none() {
                doc.pages = Some(self.open_section(key.id, doc.source.section())?);
            }
            let pages = doc.pages.as_ref().ok_or_else(unexpected)?;
            match op {
                #[cfg(debug_assertions)]
                Operation::Hang => {
                    self.exchange(Message::Hang)?;
                    Err(unexpected())
                }
                Operation::Reopen => Ok(Output::Opened {
                    pages: pages.clone(),
                }),
                Operation::Text { page } if page as usize >= pages.len() => {
                    Err(Failure::Public(PdfError::InvalidPage))
                }
                Operation::Text { page } => match self.exchange(Message::Text {
                    doc_id: key.id,
                    page,
                })? {
                    Message::TextReply { chars } => Ok(Output::Text { page, chars }),
                    _ => Err(unexpected()),
                },
                Operation::Render {
                    page,
                    bound,
                    rotation,
                    ..
                } => {
                    let size = pages
                        .get(page as usize)
                        .copied()
                        .ok_or(Failure::Public(PdfError::InvalidPage))?;
                    let size = fit_page(size, bound, rotation)
                        .ok_or(Failure::Public(PdfError::InvalidSize))?;
                    self.render(key.id, page, size, rotation)
                }
            }
        })();
        self.documents.insert(key.id, doc);
        result
    }

    fn render(
        &mut self,
        doc_id: u64,
        page: u32,
        size: [u32; 2],
        rotation: Rotation,
    ) -> Result<Output, Failure> {
        let bytes = pixel_bytes(size).ok_or(Failure::Public(PdfError::InvalidSize))?;
        if self
            .pixels
            .as_ref()
            .is_none_or(|pixels| pixels.capacity < bytes)
        {
            let capacity = bytes.next_power_of_two().min(MAX_SLOT_BYTES);
            let section =
                Section::new(2 * capacity).map_err(|e| Failure::Public(PdfError::Source(e)))?;
            let view = section
                .map(false)
                .map_err(|e| Failure::Public(PdfError::Source(e)))?;
            let remote = self
                .connection()?
                .duplicate(section.raw(), (FILE_MAP_READ | FILE_MAP_WRITE).0)?;
            match self.exchange(Message::PixelSection {
                section: remote,
                slot_bytes: capacity,
            })? {
                Message::Ack => {}
                _ => return Err(unexpected()),
            }
            self.pixels = Some(Pixels {
                _section: section,
                view,
                capacity,
                slot: 0,
            });
        }
        let slot = self.pixels.as_ref().ok_or_else(unexpected)?.slot;
        let message = self.exchange(Message::Render {
            doc_id,
            page,
            size,
            rotation,
            slot,
        })?;
        let Message::Rendered {
            slot: received,
            size: actual,
            stride,
        } = message
        else {
            return Err(unexpected());
        };
        if received != slot || actual != size || stride != size[0] * 4 {
            return Err(unexpected());
        }
        let pixels = self.pixels.as_mut().ok_or_else(unexpected)?;
        let range = slot_range(slot, pixels.capacity, bytes).ok_or_else(unexpected)?;
        let copy = pixels.view.copy(range).ok_or_else(unexpected)?;
        pixels.slot ^= 1;
        Ok(Output::Rendered {
            page,
            rotation,
            bitmap: IconBitmap {
                width: size[0],
                height: size[1],
                stride,
                pixels: copy.into(),
            },
        })
    }

    fn export(&mut self, job: ExportJob) {
        let ExportJob { id, op, reply } = job;
        let closing = matches!(op, ExportOp::Close);
        if closing && self.transport.is_none() {
            return;
        }
        let result = self.export_step(id, op);
        let result = match result {
            Ok(reply) => Ok(reply),
            Err(Failure::Public(error)) => Err(error),
            Err(Failure::Broken(error)) => Err(self.lost(Some(error), None)),
        };
        if let Some(reply) = reply {
            let _ = reply.send(result);
        }
    }

    fn export_step(&mut self, export_id: u64, op: ExportOp) -> Result<ExportReply, Failure> {
        let public = |e: io::Error| Failure::Public(PdfError::Source(e));
        if !matches!(op, ExportOp::Close) {
            self.ensure_host()?;
        }
        let rw = (FILE_MAP_READ | FILE_MAP_WRITE).0;
        let message = match op {
            ExportOp::Open { doc, rebuild } => {
                let source = self
                    .documents
                    .get(&doc)
                    .map(|doc| doc.source.section().raw())
                    .ok_or(Failure::Public(PdfError::HostUnavailable))?;
                let len = self
                    .documents
                    .get(&doc)
                    .map_or(0, |doc| doc.source.section().len());
                let section = self.connection()?.duplicate(source, FILE_MAP_READ.0)?;
                Message::ExportOpen {
                    export_id,
                    section,
                    section_len: len,
                    rebuild,
                }
            }
            ExportOp::Image { pixels, size, page } => {
                let section = self.connection()?.duplicate(pixels.raw(), rw)?;
                Message::ExportImage {
                    export_id,
                    section,
                    size,
                    page,
                }
            }
            ExportOp::Annotate { page, data } => {
                let section = self.connection()?.duplicate(data.raw(), FILE_MAP_READ.0)?;
                Message::ExportAnnotate {
                    export_id,
                    page,
                    section,
                    len: data.len(),
                }
            }
            ExportOp::Render { page, size } => {
                let bytes = pixel_bytes(size).ok_or(Failure::Public(PdfError::InvalidSize))?;
                let output = Section::new(bytes).map_err(public)?;
                let section = self.connection()?.duplicate(output.raw(), rw)?;
                match self.exchange(Message::ExportRender {
                    export_id,
                    page,
                    size,
                    section,
                })? {
                    Message::Ack => {}
                    _ => return Err(unexpected()),
                }
                let view = output.map(false).map_err(public)?;
                let pixels = view.copy(0..bytes as usize).ok_or_else(unexpected)?;
                return Ok(ExportReply::Bytes(pixels));
            }
            ExportOp::Replace { page, size, pixels } => {
                let section = self.connection()?.duplicate(pixels.raw(), rw)?;
                Message::ExportReplace {
                    export_id,
                    page,
                    size,
                    section,
                }
            }
            ExportOp::Flatten { page } => Message::ExportFlatten { export_id, page },
            ExportOp::Save => {
                let Message::ExportSaved { len } =
                    self.exchange(Message::ExportSave { export_id })?
                else {
                    return Err(unexpected());
                };
                let output = Section::new(len).map_err(public)?;
                let section = self.connection()?.duplicate(output.raw(), rw)?;
                match self.exchange(Message::ExportRead {
                    export_id,
                    section,
                    len,
                })? {
                    Message::Ack => {}
                    _ => return Err(unexpected()),
                }
                let view = output.map(false).map_err(public)?;
                let bytes = view.copy(0..len as usize).ok_or_else(unexpected)?;
                return Ok(ExportReply::Bytes(bytes));
            }
            ExportOp::Close => Message::ExportClose { export_id },
        };
        match self.exchange(message)? {
            Message::Opened { pages } => Ok(ExportReply::Opened(pages)),
            Message::Ack => Ok(ExportReply::Done),
            _ => Err(unexpected()),
        }
    }

    fn open_section(&mut self, doc_id: u64, section: &Section) -> Result<Vec<[f32; 2]>, Failure> {
        let remote = self
            .connection()?
            .duplicate(section.raw(), FILE_MAP_READ.0)?;
        match self.exchange(Message::Open {
            doc_id,
            section: remote,
            section_len: section.len(),
        })? {
            Message::Opened { pages } => Ok(pages),
            _ => Err(unexpected()),
        }
    }

    fn close(&mut self, id: u64) {
        if let Some(doc) = self
            .documents
            .remove(&id)
            .filter(|doc| doc.pages.is_some() && self.transport.is_some())
        {
            let active = Some((id, doc.fault));
            match self.exchange(Message::Close { doc_id: id }) {
                Ok(Message::Ack) => {}
                Err(Failure::Broken(e)) => {
                    self.lost(Some(e), active);
                }
                _ => {
                    self.lost(Some(io::Error::other("invalid close response")), active);
                }
            }
        }
        self.document_deaths.remove(&FaultKey::Handle(id));
    }

    fn connection(&mut self) -> Result<&mut Connection, Failure> {
        self.transport
            .as_mut()
            .ok_or(Failure::Public(PdfError::HostUnavailable))
    }

    fn exchange(&mut self, message: Message) -> Result<Message, Failure> {
        let id = self.next_req;
        self.next_req = id.wrapping_add(1);
        match self.connection()?.exchange(id, message)? {
            Message::Error(code) => Err(Failure::Public(PdfError::Document(code))),
            reply => Ok(reply),
        }
    }

    fn finish(&mut self, key: &DocumentKey, ticket: Ticket, result: Result<Output, Failure>) {
        let result = match result {
            Ok(output) => Ok(output),
            Err(Failure::Public(error)) => Err(error),
            Err(Failure::Broken(error)) => {
                let active = self.documents.get(&key.id).map(|doc| (key.id, doc.fault));
                Err(self.lost(Some(error), active))
            }
        };
        self.emit(key, Some(ticket), result);
    }

    fn emit(&self, key: &DocumentKey, ticket: Option<Ticket>, result: Result<Output, PdfError>) {
        if !key.cancelled() && !self.control.stopped.load(Ordering::Acquire) {
            (key.callback)(Event {
                owner: key.owner,
                doc_id: key.id,
                ticket,
                at: Instant::now(),
                result,
            });
        }
    }

    fn disconnect(&mut self) {
        self.control.pid.store(0, Ordering::Release);
        let job = lock(&self.control.job).take();
        drop(job);
        self.transport.take();
        self.pixels.take();
    }

    fn poisoned(&self, fault: FaultKey) -> bool {
        self.document_deaths
            .get(&fault)
            .is_some_and(|deaths| *deaths >= 2)
    }

    fn lost(&mut self, error: Option<io::Error>, active: Option<(u64, FaultKey)>) -> PdfError {
        let at = Instant::now();
        self.disconnect();
        if self.control.stopped.load(Ordering::Acquire) {
            return PdfError::HostLost;
        }
        self.control.deaths.fetch_add(1, Ordering::Relaxed);
        if let Some(error) = error {
            log::warn(&format!("pdfhost_lost {error}"));
        }
        let test_killed = self.control.test_killed.swap(false, Ordering::AcqRel);
        let fault = active.map(|(_, fault)| fault);
        let poisoned = if let Some(fault) = fault.filter(|_| !test_killed) {
            let deaths = self.document_deaths.entry(fault).or_default();
            *deaths = deaths.saturating_add(1);
            (*deaths >= 2).then_some(fault)
        } else {
            if !test_killed {
                self.record_failure();
            }
            None
        };
        for doc in self.documents.values_mut() {
            let was_open = doc.pages.take().is_some();
            let corrupt = poisoned == Some(doc.fault);
            if (was_open || corrupt)
                && active.is_none_or(|(id, _)| id != doc.key.id)
                && !doc.key.cancelled()
                && !self.control.stopped.load(Ordering::Acquire)
            {
                (doc.key.callback)(Event {
                    owner: doc.key.owner,
                    doc_id: doc.key.id,
                    ticket: None,
                    at,
                    result: Err(if corrupt {
                        PdfError::Document(ErrorCode::Corrupt)
                    } else {
                        PdfError::HostLost
                    }),
                });
            }
        }
        self.notify_disabled();
        if poisoned.is_some() {
            PdfError::Document(ErrorCode::Corrupt)
        } else {
            PdfError::HostLost
        }
    }

    fn notify_disabled(&self) {
        if self.disabled {
            for doc in self.documents.values() {
                self.emit(&doc.key, None, Err(PdfError::HostUnavailable));
            }
        }
    }

    fn record_failure(&mut self) {
        let now = Instant::now();
        self.failures.push_back(now);
        self.failures
            .retain(|failure| now.duration_since(*failure) <= Duration::from_secs(10));
        self.disabled = self.failures.len() >= 3;
    }

    fn ensure_host(&mut self) -> Result<(), Failure> {
        let unavailable = || Failure::Public(PdfError::HostUnavailable);
        if self.disabled || self.control.stopped.load(Ordering::Acquire) {
            return Err(unavailable());
        }
        if self.transport.is_some() {
            return Ok(());
        }
        if let Some(last) = self.failures.back() {
            let delay = Duration::from_millis(if self.failures.len() >= 2 { 100 } else { 50 });
            let remaining = delay.saturating_sub(last.elapsed());
            if launch::wait(&[self.control.quit.raw()], remaining.as_millis() as u32)
                != WAIT_TIMEOUT
            {
                return Err(unavailable());
            }
        }
        let started = Instant::now();
        match self.start_host() {
            Ok((transport, pid, rid)) => {
                self.control
                    .last_ready_ms
                    .store(started.elapsed().as_millis() as u64, Ordering::Release);
                self.control
                    .integrity_fallback
                    .store(self.fallback.is_some(), Ordering::Release);
                self.control.integrity_rid.store(rid, Ordering::Release);
                self.control.pid.store(pid, Ordering::Release);
                self.transport = Some(transport);
                Ok(())
            }
            Err(error) => {
                self.disconnect();
                if !self.control.stopped.load(Ordering::Acquire) {
                    log::warn(&format!("pdfhost_start_failed {error}"));
                    self.record_failure();
                    self.notify_disabled();
                }
                Err(unavailable())
            }
        }
    }

    fn start_host(&mut self) -> io::Result<(Connection, u32, u32)> {
        let exe = match self.exe.clone() {
            Some(exe) => exe,
            None => {
                let current = std::env::current_exe()?;
                host_exe(
                    current
                        .parent()
                        .ok_or_else(|| io::Error::other("missing executable directory"))?,
                )?
            }
        };
        let start = |this: &mut Self, medium| {
            let started = Instant::now();
            let spawned = launch::spawn(
                &exe,
                Arc::clone(&this.control.quit),
                this.allow_test,
                medium,
            )?;
            this.control
                .last_spawn_ms
                .store(started.elapsed().as_millis() as u64, Ordering::Release);
            this.control.spawns.fetch_add(1, Ordering::Relaxed);
            let mut connection = spawned.connection;
            let mut job = lock(&this.control.job);
            if this.control.stopped.load(Ordering::Acquire) {
                return Err(io::Error::other("PDF host shutdown"));
            }
            *job = Some(spawned.job);
            drop(job);
            let frame = Frame::read_from(&mut connection)?;
            match frame {
                Frame {
                    req_id: 0,
                    message: Message::Ready { integrity_rid },
                } if integrity_rid == if medium { MEDIUM_RID } else { LOW_RID } => {
                    Ok((connection, spawned.pid, integrity_rid))
                }
                Frame {
                    req_id: 0,
                    message:
                        Message::InitFailed {
                            integrity_rid: LOW_RID,
                            os_error: 1114,
                        },
                } if !medium => Err(io::Error::from_raw_os_error(1114)),
                Frame {
                    req_id: 0,
                    message: Message::InitFailed { os_error, .. },
                } => Err(io::Error::other(format!(
                    "PDFium initialization failed (OS error {os_error})"
                ))),
                _ => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid PDF host ready frame",
                )),
            }
        };
        if self.fallback.is_none() {
            match start(self, false) {
                Ok(host) => return Ok(host),
                Err(error)
                    if error.raw_os_error() == Some(1114)
                        || error
                            .get_ref()
                            .is_some_and(|error| error.is::<launch::LowLaunch>()) =>
                {
                    self.disconnect();
                    self.fallback = Some(error.to_string());
                }
                Err(error) => return Err(error),
            }
        }
        if !self.fallback_logged {
            if let Some(error) = &self.fallback {
                log::warn(&format!(
                    "pdfhost_integrity {{rid: {MEDIUM_RID}, fallback: true, error: {error}}}"
                ));
            }
            self.fallback_logged = true;
        }
        start(self, true)
    }
}

fn host_exe(dir: &Path) -> io::Result<PathBuf> {
    let packaged = dir.join(identity::CURRENT.pdfhost_exe_name);
    if packaged.is_file() {
        return Ok(packaged);
    }
    let cargo = dir.join(identity::CARGO_PDFHOST);
    if cargo.is_file() {
        return Ok(cargo);
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "PDF host executable is missing",
    ))
}

#[test]
fn pdf_host_prefers_identity_then_cargo_fallback() {
    use std::fs;
    let dir = std::env::temp_dir().join(format!("oriel-pdf-resolver-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let cargo = dir.join("OrielFolderDev-PdfHost.exe");
    let packaged = dir.join(identity::CURRENT.pdfhost_exe_name);
    assert_eq!(host_exe(&dir).unwrap_err().kind(), io::ErrorKind::NotFound);
    fs::write(&cargo, []).unwrap();
    assert_eq!(host_exe(&dir).unwrap(), cargo);
    fs::write(&packaged, []).unwrap();
    assert_eq!(host_exe(&dir).unwrap(), packaged);
    fs::remove_file(cargo).unwrap();
    fs::remove_file(packaged).unwrap();
    fs::remove_dir(dir).unwrap();
}
