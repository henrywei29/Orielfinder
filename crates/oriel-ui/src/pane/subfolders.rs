//! M9.12 folder-only navigation queries. Worker and memory-only cache are lazy.
mod model;
use crate::workspace::PaneId;
pub(crate) use model::*;
use oriel_core::location::{LocationKind, VirtualLocation};
use oriel_fs::{CancellationToken, FolderListing};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    time::Instant,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListKind {
    Crumb,
    Suggest,
}
impl ListKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Crumb => "crumb",
            Self::Suggest => "suggest",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Ready,
    Missing,
    Offline,
}
pub(crate) struct Request {
    pub pane: PaneId,
    pub generation: u64,
    pub parent: PathBuf,
    pub kind: ListKind,
    pub seed: Option<Arc<FolderListing>>,
}
pub(crate) struct Reply {
    pub pane: PaneId,
    pub generation: u64,
    pub kind: ListKind,
    pub rows: Arc<[SubFolder]>,
    pub status: Status,
    pub source: &'static str,
    pub ms: f64,
    pub cancelled: bool,
}
pub(crate) fn offline(parent: &Path) -> bool {
    let text = parent.to_string_lossy();
    if let Some(l) = VirtualLocation::from_path(parent) {
        return l.kind() != LocationKind::Archive || l.uri_prefix().starts_with(r"\\");
    }
    text.starts_with(r"\\") || text.contains("://")
}
fn source(parent: &Path) -> &'static str {
    let text = parent.to_string_lossy();
    if text.starts_with(r"\\") {
        "unc"
    } else if offline(parent) {
        "remote"
    } else if oriel_core::location::mentions_browsable_archive(&text) {
        "archive"
    } else {
        "local"
    }
}
pub(crate) fn folders(parent: &Path, listing: &FolderListing) -> Arc<[SubFolder]> {
    let virtual_parent = VirtualLocation::from_path(parent);
    let mut rows: Vec<_> = listing
        .entries
        .iter()
        .filter(|e| e.is_dir())
        .map(|e| {
            let name = e.name_string();
            let path = virtual_parent
                .as_ref()
                .and_then(|l| l.child_path(&name))
                .unwrap_or_else(|| {
                    use std::os::windows::ffi::OsStringExt;
                    parent.join(std::ffi::OsString::from_wide(e.name()))
                });
            SubFolder::new(&name, path, e.is_hidden(), e.attributes & 4 != 0)
        })
        .collect();
    sort(&mut rows);
    rows.into()
}
pub(crate) struct Service {
    send: mpsc::Sender<(Request, CancellationToken)>,
    cache: Arc<Mutex<Cache>>,
    cancel: CancellationToken,
}
impl Service {
    pub fn new(deliver: impl Fn(Reply) + Send + 'static) -> io::Result<Self> {
        let (send, recv) = mpsc::channel::<(Request, CancellationToken)>();
        let cache = Arc::new(Mutex::new(Cache::default()));
        let worker_cache = cache.clone();
        std::thread::Builder::new()
            .name("nav-subfolders".into())
            .spawn(move || {
                while let Ok((request, cancel)) = recv.recv() {
                    let started = Instant::now();
                    let mut reply = Reply {
                        pane: request.pane,
                        generation: request.generation,
                        kind: request.kind,
                        rows: Arc::from([]),
                        status: Status::Missing,
                        source: source(&request.parent),
                        ms: 0.,
                        cancelled: cancel.is_cancelled(),
                    };
                    if !reply.cancelled {
                        let cached = worker_cache.lock().unwrap_or_else(|e| e.into_inner()).get(
                            &request.parent,
                            started,
                            offline(&request.parent),
                        );
                        if let Some(rows) = cached {
                            reply.rows = rows;
                            reply.status = Status::Ready;
                            reply.source = "cache";
                        } else if !request.parent.as_os_str().is_empty() {
                            if offline(&request.parent) {
                                reply.status = Status::Offline;
                                if let Some(seed) = request.seed {
                                    reply.rows = folders(&request.parent, &seed);
                                    reply.status = Status::Ready;
                                }
                            } else {
                                // Never probe or enumerate a mapped network drive either.
                                let lexical = VirtualLocation::from_path(&request.parent);
                                let real = lexical
                                    .as_ref()
                                    .map(|l| Path::new(l.uri_prefix()))
                                    .unwrap_or(&request.parent);
                                if !oriel_fs::archive::local_item(real) {
                                    reply.source = "unc";
                                    reply.status = Status::Offline;
                                } else {
                                    let archive = lexical.or_else(|| {
                                        oriel_core::location::try_build_archive(
                                            &request.parent.to_string_lossy(),
                                            Path::is_file,
                                        )
                                    });
                                    let listing = if let Some(l) =
                                        archive.filter(|l| l.kind() == LocationKind::Archive)
                                    {
                                        reply.source = "archive";
                                        oriel_fs::archive::ensure_registered();
                                        oriel_fs::route::Registry::shared()
                                            .list(
                                                &l,
                                                oriel_fs::LoadOptions {
                                                    show_hidden: true,
                                                    ..Default::default()
                                                },
                                                &cancel,
                                                request.generation,
                                            )
                                            .map(|listing| {
                                                listing.map(|listing| {
                                                    folders(Path::new(&l.identity()), &listing)
                                                })
                                            })
                                    } else {
                                        reply.source = "local";
                                        oriel_fs::read_subfolders(&request.parent, &cancel).map(
                                            |listing| {
                                                listing.map(|listing| {
                                                    folders(&request.parent, &listing)
                                                })
                                            },
                                        )
                                    };
                                    if let Ok(Some(rows)) = listing {
                                        reply.rows = rows;
                                        reply.status = Status::Ready;
                                    }
                                }
                            }
                            if reply.status == Status::Ready && !cancel.is_cancelled() {
                                worker_cache.lock().unwrap_or_else(|e| e.into_inner()).put(
                                    &request.parent,
                                    reply.rows.clone(),
                                    Instant::now(),
                                );
                            }
                        }
                    }
                    reply.cancelled = cancel.is_cancelled();
                    reply.ms = started.elapsed().as_secs_f64() * 1000.;
                    deliver(reply);
                }
            })?;
        Ok(Self {
            send,
            cache,
            cancel: CancellationToken::default(),
        })
    }
    /// A nonblocking memory-only lookup permits cache-hit rows in the trigger frame.
    pub fn cached(&self, parent: &Path) -> Option<Arc<[SubFolder]>> {
        self.cache
            .try_lock()
            .ok()?
            .get(parent, Instant::now(), offline(parent))
    }
    pub fn request(&mut self, request: Request) -> io::Result<()> {
        self.cancel();
        self.cancel = CancellationToken::default();
        self.send
            .send((request, self.cancel.clone()))
            .map_err(io::Error::other)
    }
    pub fn cancel(&self) {
        self.cancel.cancel();
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn remote_seed_is_reused_and_unc_misses_never_start_a_provider() {
        let (send, recv) = mpsc::channel();
        let mut service = Service::new(move |reply| {
            let _ = send.send(reply);
        })
        .unwrap();
        let remote = PathBuf::from("sftp://test@invalid/dir");
        let seed = Arc::new(FolderListing {
            entries: vec![oriel_fs::Entry::new(vec![98], 0x10, 0, 0).unwrap()],
            directory_mtime: 0,
            timings: Default::default(),
        });
        service
            .request(Request {
                pane: PaneId(1),
                generation: 1,
                parent: remote.clone(),
                kind: ListKind::Crumb,
                seed: Some(seed),
            })
            .unwrap();
        let reply = recv.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(reply.status, Status::Ready);
        assert_eq!(reply.source, "remote");
        assert_eq!(reply.rows[0].name, "b");
        assert_eq!(service.cached(&remote).unwrap().len(), 1);
        service
            .request(Request {
                pane: PaneId(1),
                generation: 2,
                parent: r"\\oriel-nonexistent-912.invalid\share\x".into(),
                kind: ListKind::Suggest,
                seed: None,
            })
            .unwrap();
        let reply = recv.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(reply.status, Status::Offline);
        assert_eq!(reply.source, "unc");
        assert!(reply.rows.is_empty());
        let cancel = CancellationToken::default();
        cancel.cancel();
        service
            .send
            .send((
                Request {
                    pane: PaneId(1),
                    generation: 3,
                    parent: r"C:\never-enumerate-cancelled".into(),
                    kind: ListKind::Suggest,
                    seed: None,
                },
                cancel,
            ))
            .unwrap();
        let reply = recv.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(reply.cancelled);
        assert!(reply.rows.is_empty());
    }
}
