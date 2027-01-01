use super::*;
use oriel_core::product_icon::ProductIconId;
use oriel_fs::{CancellationToken, Entry};

pub(super) fn wake(slot: &AtomicIsize) {
    let hwnd = HWND(slot.load(Ordering::Acquire) as _);
    if !hwnd.is_invalid() {
        let _ = platform::post(hwnd, WAKE);
    }
}

pub(super) enum Update {
    Folders(u64, Vec<PathBuf>, Option<u64>),
    Sidebar(u64, Vec<folders::SideRow>),
    Product(ProductIconId, Option<crate::controls::ControlImage>),
    Settings(Box<Settings>, bool),
    Icons(u64, IconMap),
    Tags(u64, Arc<oriel_core::tags::FolderTagStore>),
    Listing(u64, PathBuf, Option<Vec<Entry>>, bool),
    Confirm(u64, model::Action),
    Changed(u64, bool, std::result::Result<PathBuf, String>),
    Deleted(PathBuf, usize, usize),
    Found(FoundItem),
}

pub(super) struct Jobs {
    slot: Arc<AtomicIsize>,
    tx: mpsc::Sender<Update>,
    pub rx: mpsc::Receiver<Update>,
    cancel: CancellationToken,
    pub generation: u64,
    pub discovery: u64,
    pub sidebar: u64,
    pub revision: u64,
}
impl Jobs {
    pub fn new(slot: Arc<AtomicIsize>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            slot,
            tx,
            rx,
            cancel: Default::default(),
            generation: 0,
            discovery: 0,
            sidebar: 0,
            revision: 0,
        }
    }
    // Only the owned channel carries data. The HWND receives a pointer-free wake.
    pub fn sender(&self) -> impl Fn(Update) + Send + 'static {
        let tx = self.tx.clone();
        let slot = self.slot.clone();
        move |update| {
            if tx.send(update).is_ok() {
                wake(&slot);
            }
        }
    }
    pub fn load_icons(&self, worker: &oriel_shell::quick_access::Worker, paths: Vec<PathBuf>) {
        let send = self.sender();
        let slot = self.slot.clone();
        let id = self.sidebar;
        let _ = worker.submit(move |shell| {
            let mut icons = IconMap::new();
            for path in paths {
                if slot.load(Ordering::Acquire) == 0 {
                    return;
                }
                if let Some(icon) = shell.custom_icon(&path) {
                    icons.insert(path, icon);
                }
            }
            send(Update::Icons(id, icons));
        });
    }
    pub fn watch(&self, paths: AppPaths) -> io::Result<watch::Watch> {
        let send = self.sender();
        watch::Watch::start(paths, move |s, sidebar| {
            send(Update::Settings(Box::new(s), sidebar))
        })
    }
    pub fn spawn(&self, run: impl FnOnce() -> Update + Send + 'static) -> io::Result<()> {
        let send = self.sender();
        std::thread::Builder::new()
            .name("oriel-filedlg-io".into())
            .spawn(move || send(run()))?;
        Ok(())
    }
    pub fn load(&mut self, folder: PathBuf, back: bool, hidden: bool) -> io::Result<()> {
        self.cancel.cancel();
        self.cancel = CancellationToken::default();
        self.generation = self.generation.wrapping_add(1);
        self.changed();
        let generation = self.generation;
        let token = self.cancel.clone();
        self.spawn(move || {
            let entries = oriel_fs::read_folder(&folder, hidden, &token)
                .ok()
                .flatten()
                .map(|list| list.entries);
            Update::Listing(generation, folder, entries, back)
        })
    }
    pub fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}
impl Drop for Jobs {
    fn drop(&mut self) {
        self.slot.store(0, Ordering::Release);
        self.cancel.cancel();
    }
}
