//! Native Shell context menu host (10 §9–§10, prd decision 9) and the Shell commands
//! of the app menus that may block (open with, run as administrator, open in
//! Explorer, drive verbs, terminal). Every Shell menu runs on its **own STA thread**
//! (`OleInitialize`, hidden owner window, message pump of `TrackPopupMenuEx`), at most
//! [`MAX_STAS`] at a time; a request that cannot get a slot within [`SLOT_WAIT`]
//! reports [`Outcome::Busy`]. The UI thread only submits plain data and drains
//! [`Event`]s after the posted wake; no COM object or HWND crosses the boundary
//! (raw window values are used only for cancellation and returning focus).
use crate::{lock, system_items::ItemId};
use std::{
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};

/// Shell STA threads (menus, pre-warm, actions) that have not finished yet. The UI
/// thread skips its final `OleUninitialize` while one runs: a stuck extension may
/// wait on the main STA, and the uninitialize would then never return (exit hang).
static ACTIVE_THREADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub fn active_threads() -> usize {
    ACTIVE_THREADS.load(Ordering::Acquire)
}
/// Counts one running Shell thread for its lifetime.
struct Running;
impl Running {
    fn start() -> Self {
        ACTIVE_THREADS.fetch_add(1, Ordering::AcqRel);
        Self
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        ACTIVE_THREADS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// At most two Shell STAs at once (legacy `SemaphoreSlim(2, 2)`, 10 §10.1).
pub const MAX_STAS: usize = 2;
/// How long a request waits for a free STA slot (10 §9.1).
pub const SLOT_WAIT: Duration = Duration::from_millis(500);

/// Counting slots for the Shell STAs. A slot is released only when its thread really
/// ends, so a stuck extension keeps its slot (10 §10.1).
pub struct Slots {
    used: Mutex<usize>,
    freed: Condvar,
    capacity: usize,
}
/// One taken slot; dropping it frees the slot.
pub struct Slot(Arc<Slots>);
impl Slots {
    pub fn new(capacity: usize) -> Arc<Self> {
        Arc::new(Self {
            used: Mutex::new(0),
            freed: Condvar::new(),
            capacity: capacity.max(1),
        })
    }
    /// Takes a slot, waiting at most `wait` for one to be freed.
    pub fn acquire(self: &Arc<Self>, wait: Duration) -> Option<Slot> {
        let deadline = Instant::now() + wait;
        let mut used = lock(&self.used);
        while *used >= self.capacity {
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            used = match self.freed.wait_timeout(used, deadline - now) {
                Ok((guard, _)) => guard,
                Err(e) => e.into_inner().0,
            };
        }
        *used += 1;
        Some(Slot(self.clone()))
    }
    pub fn in_use(&self) -> usize {
        *lock(&self.used)
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        let mut used = lock(&self.0.used);
        *used = used.saturating_sub(1);
        drop(used);
        self.0.freed.notify_one();
    }
}

/// What the Shell menu is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Items of **one** parent folder (multi-selection, fixes 91 §10 #17).
    Items(Vec<PathBuf>),
    /// The folder's background menu (`CreateViewObject`, fixes 91 §10 #16).
    Background(PathBuf),
}
#[derive(Clone, Debug)]
pub struct Request {
    pub id: u64,
    pub target: Target,
    /// Screen point (physical px) of the menu's top-left corner.
    pub point: (i32, i32),
    /// Shift+right-click: `CMF_EXTENDEDVERBS`.
    pub extended: bool,
    /// Only a caller with a rename editor can handle the rename verb.
    pub can_rename: bool,
    /// A transient caller that would otherwise close when the menu owner goes away.
    pub return_focus: Option<isize>,
    /// When the UI asked (perf: request → menu visible).
    pub requested: Instant,
    /// Automated smoke runs only: once visible, choose the top-level item with this
    /// canonical verb (as if clicked) instead of waiting for input.
    #[doc(hidden)]
    pub pick: Option<String>,
    /// Runs on the menu STA after the user's choice, just before Shell dispatch.
    pub before_invoke: Option<fn()>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Cancelled,
    /// A command ran (`InvokeCommand`); its canonical verb when the handler names one.
    Invoked(Option<String>),
    /// The "rename" verb: the app's own rename editor takes over.
    Rename,
    /// No STA slot within 500 ms.
    Busy,
    Failed(String),
}
#[derive(Debug)]
pub enum Event {
    /// The menu is on screen: `elapsed` since the request, `build` = until
    /// `QueryContextMenu` returned, `warm` = handlers were loaded before.
    Shown {
        id: u64,
        elapsed: Duration,
        build: Duration,
        warm: bool,
    },
    Closed {
        id: u64,
        outcome: Outcome,
    },
    Prewarmed {
        elapsed: Duration,
        menus: usize,
        error: Option<String>,
    },
    /// A Shell action finished; `Err` carries a message (a cancelled UAC prompt is `Ok`).
    Action {
        id: u64,
        result: Result<(), String>,
    },
}

/// Shell commands of the app menus that may block (dialogs, UAC, process start).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    OpenWith(PathBuf),
    RunAsAdmin(PathBuf),
    /// Explorer with these items selected (`SHOpenFolderAndSelectItems`).
    Reveal(Vec<PathBuf>),
    /// `ShellExecuteEx` with a verb on an item (drive `eject`, `format`).
    Verb {
        path: PathBuf,
        verb: String,
    },
    /// Starts a program (`ShellExecuteEx`, like legacy `UseShellExecute = true`).
    Launch {
        file: String,
        params: String,
        dir: Option<PathBuf>,
        /// Only when this folder exists (terminal: local existing folders only).
        require_dir: bool,
        as_admin: bool,
    },
    /// Something that Windows knows without a path, such as a program from the Store.
    OpenItem {
        item: ItemId,
        as_admin: bool,
    },
    /// Disconnects a mapped network drive (`WNetCancelConnection2W`).
    Disconnect(String),
    /// The Windows format dialog for a drive letter (`SHFormatDrive`).
    Format(char),
}

/// `DefaultTerminal` (10 §12.1): `wt` (default and every unknown value), `powershell`, `cmd`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terminal {
    Wt,
    PowerShell,
    Cmd,
}
impl Terminal {
    pub fn from_setting(value: Option<&str>) -> Self {
        match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("powershell") => Self::PowerShell,
            Some("cmd") => Self::Cmd,
            _ => Self::Wt,
        }
    }
    pub fn program(self) -> &'static str {
        match self {
            Self::Wt => "wt.exe",
            Self::PowerShell => "powershell.exe",
            Self::Cmd => "cmd.exe",
        }
    }
    /// Program and arguments that open this terminal in `path`.
    pub fn command(self, path: &Path) -> (String, String) {
        let text = path.to_string_lossy();
        let arguments = match self {
            Self::Wt => {
                // Quotes stripped (spec); trailing backslashes doubled so `"D:\"` does not
                // escape the closing quote under the C runtime's argv rules. Even inside of
                // quotes, ";" starts another command unless there is a backslash before it.
                let clean = text.replace('"', "").replace(';', "\\;");
                let trailing = clean.len() - clean.trim_end_matches('\\').len();
                format!("-d \"{clean}{}\"", "\\".repeat(trailing))
            }
            Self::PowerShell => format!(
                "-NoExit -Command \"Set-Location -LiteralPath '{}'\"",
                doubled_quotes(&text)
            ),
            Self::Cmd => format!("/K cd /d \"{}\"", text.replace('"', "\"\"")),
        };
        (self.program().into(), arguments)
    }
    /// Starts this terminal in `folder`, as long as the folder is still there.
    pub fn open_in(self, folder: &Path) -> Action {
        let (file, params) = self.command(folder);
        Action::Launch {
            file,
            params,
            dir: Some(folder.to_path_buf()),
            require_dir: true,
            as_admin: false,
        }
    }
}

/// For a text in single quotes. PowerShell also takes the curly ones for its end, and what
/// comes after that is code.
fn doubled_quotes(text: &str) -> String {
    let mut doubled = String::new();
    for letter in text.chars() {
        if matches!(letter, '\'' | '\u{2018}'..='\u{201B}') {
            doubled.push(letter);
        }
        doubled.push(letter);
    }
    doubled
}

type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct MenuOwners {
    open: Vec<isize>,
    // Search has one menu at a time. Remember it through teardown until Closed
    // reaches the caller, even if the user has already chosen a command.
    last_tracked: Option<(u64, isize)>,
    last_choice: Option<u64>,
    generation: u64,
}

impl MenuOwners {
    fn register(&mut self, id: u64, owner: isize, generation: u64) -> bool {
        if generation != self.generation {
            return false;
        }
        self.open.push(owner);
        self.last_tracked = Some((id, owner));
        true
    }

    fn unregister(&mut self, id: u64, owner: isize, generation: u64, chosen: bool) -> bool {
        self.open.retain(|&open| open != owner);
        if generation != self.generation {
            return false;
        }
        // InvokeCommand can block past the caller's timeout. Record the choice
        // before any extension runs, under the same lock as cancellation.
        if chosen {
            self.last_choice = Some(id);
        }
        true
    }

    fn dismiss(&mut self, id: u64, post_close: impl FnOnce(isize)) -> bool {
        let Some((_, owner)) = self.last_tracked.filter(|&(tracked, _)| tracked == id) else {
            // Under the same lock as register, so a late menu cannot take focus.
            self.cancel_all();
            return false;
        };
        if self.open.contains(&owner) {
            post_close(owner);
        }
        true
    }

    fn cancel_unless_chosen(&mut self, id: u64) -> bool {
        if self.last_choice == Some(id) {
            return false;
        }
        self.cancel_all();
        true
    }

    fn cancel_all(&mut self) {
        // Menus still waiting for a slot or a slow extension have no owner to post to.
        self.generation += 1;
        for &owner in &self.open {
            native::post_close(owner);
        }
    }
}

/// Runs Shell menus and Shell actions on their own STA threads.
pub struct ShellMenus {
    slots: Arc<Slots>,
    tx: mpsc::Sender<Event>,
    rx: mpsc::Receiver<Event>,
    wake: Wake,
    warm: Arc<AtomicBool>,
    /// Owner windows of open Shell menus (raw HWND values; only posted to).
    owners: Arc<Mutex<MenuOwners>>,
}
impl ShellMenus {
    /// No thread starts here; the first request starts one.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            slots: Slots::new(MAX_STAS),
            tx,
            rx,
            wake: Arc::new(wake),
            warm: Arc::new(AtomicBool::new(false)),
            owners: Arc::default(),
        }
    }
    fn sender(&self) -> impl Fn(Event) + Send + Clone + 'static {
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        move |event| {
            if tx.send(event).is_ok() {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| wake()));
            }
        }
    }
    /// Shows the native Shell menu; the result arrives as `Shown` + `Closed` events.
    pub fn show(&self, request: Request) {
        let (slots, warm, owners) = (self.slots.clone(), self.warm.clone(), self.owners.clone());
        let generation = lock(&owners).generation;
        let other_app_when_asked = native::other_app_in_front();
        let send = self.sender();
        let id = request.id;
        let spawned = std::thread::Builder::new()
            .name("oriel-shell-menu".into())
            .spawn({
                let send = send.clone();
                move || {
                    let _running = Running::start();
                    let Some(slot) = slots.acquire(SLOT_WAIT) else {
                        send(Event::Closed {
                            id,
                            outcome: Outcome::Busy,
                        });
                        return;
                    };
                    let outcome = native::show(
                        &request,
                        &warm,
                        &owners,
                        generation,
                        other_app_when_asked,
                        &send,
                    );
                    // The slot is freed only after COM teardown on this thread.
                    drop(slot);
                    send(Event::Closed { id, outcome });
                }
            });
        if spawned.is_err() {
            send(Event::Closed {
                id,
                outcome: Outcome::Failed("thread".into()),
            });
        }
    }
    /// Builds and discards Shell menus for `items` (one each) at low priority, so
    /// the common handlers are loaded before the first real menu.
    pub fn prewarm(&self, items: Vec<PathBuf>) {
        if items.is_empty() {
            return;
        }
        let (slots, warm) = (self.slots.clone(), self.warm.clone());
        let send = self.sender();
        let _ = std::thread::Builder::new()
            .name("oriel-shell-prewarm".into())
            .spawn(move || {
                let _running = Running::start();
                let Some(slot) = slots.acquire(SLOT_WAIT) else {
                    return;
                };
                let start = Instant::now();
                let (menus, error) = native::prewarm(&items);
                if menus > 0 {
                    warm.store(true, Ordering::Release);
                }
                drop(slot);
                send(Event::Prewarmed {
                    elapsed: start.elapsed(),
                    menus,
                    error,
                });
            });
    }
    /// Runs a Shell action on its own short-lived STA (no slot: no menu, no extension).
    pub fn run(&self, id: u64, action: Action) {
        let send = self.sender();
        let spawned = std::thread::Builder::new()
            .name("oriel-shell-action".into())
            .spawn({
                let send = send.clone();
                move || {
                    let _running = Running::start();
                    let result = native::action(&action);
                    send(Event::Action { id, result });
                }
            });
        if spawned.is_err() {
            send(Event::Action {
                id,
                result: Err("thread".into()),
            });
        }
    }
    /// Closes every open Shell menu (`EndMenu` on its own thread; Dev hook / exit).
    pub fn cancel_all(&self) {
        lock(&self.owners).cancel_all();
    }
    /// For a caller with one menu at a time and distinct request IDs. True if
    /// the caller should wait for Closed so the owner can return focus as on Esc.
    pub fn dismiss(&self, id: u64) -> bool {
        lock(&self.owners).dismiss(id, native::post_close)
    }
    /// After a timed-out dismissal, leave an already chosen command in charge.
    pub fn cancel_unless_chosen(&self, id: u64) -> bool {
        lock(&self.owners).cancel_unless_chosen(id)
    }
    pub fn take_events(&self) -> Vec<Event> {
        self.rx.try_iter().collect()
    }
    pub fn is_warm(&self) -> bool {
        self.warm.load(Ordering::Acquire)
    }
    pub fn slots_in_use(&self) -> usize {
        self.slots.in_use()
    }
}

fn wide(text: &OsStr) -> Option<Vec<u16>> {
    let mut out: Vec<u16> = text.encode_wide().collect();
    if out.contains(&0) {
        return None;
    }
    out.push(0);
    Some(out)
}
/// Absolute path with `\` separators (Shell parsing rejects mixed separators).
fn shell_path(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    PathBuf::from(absolute.to_string_lossy().replace('/', "\\"))
}

mod slow_handlers;

mod native {
    use super::*;
    use std::cell::Cell;
    use windows::{
        core::{w, Interface, PCSTR, PCWSTR, PSTR},
        Win32::{
            Foundation::{
                ERROR_CANCELLED, E_ABORT, E_INVALIDARG, HWND, LPARAM, LRESULT, POINT, WPARAM,
            },
            NetworkManagement::WNet::{WNetCancelConnection2W, CONNECT_UPDATE_PROFILE},
            System::{
                Com::CoTaskMemFree,
                Diagnostics::Debug::{
                    SetThreadErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
                    SEM_NOOPENFILEERRORBOX, THREAD_ERROR_MODE,
                },
                LibraryLoader::GetModuleHandleW,
                Ole::{OleInitialize, OleUninitialize},
                Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL},
            },
            UI::{
                Shell::{Common::ITEMIDLIST, *},
                WindowsAndMessaging::*,
            },
        },
    };

    /// Asks the owner window of an open Shell menu to end it (on its own thread).
    const WM_CLOSE_MENU: u32 = WM_APP + 1;
    const MSGF_MENU: usize = 2;
    const CMIC_MASK_NOASYNC: u32 = 0x0000_0100;
    const CMIC_MASK_UNICODE: u32 = 0x0000_4000;

    pub(super) fn post_close(owner: isize) {
        // SAFETY: posting to a window of another thread copies only two integers; a
        // window destroyed meanwhile makes the call fail harmlessly.
        unsafe {
            let _ = PostMessageW(HWND(owner as *mut _), WM_CLOSE_MENU, WPARAM(0), LPARAM(0));
        }
    }

    /// `OleInitialize` for this thread; `OleUninitialize` when dropped (last).
    pub(super) struct Ole {
        initialized: bool,
        _language: crate::ui_language::SystemUiLanguage,
    }
    impl Ole {
        pub(super) fn init() -> Self {
            // Dedicated Shell STA: keep its entire resource fallback in the OS language.
            let language = crate::ui_language::SystemUiLanguage::enter();
            slow_handlers::skip();
            // SAFETY: called once at the start of a fresh Shell thread.
            Self {
                initialized: unsafe { OleInitialize(None) }.is_ok(),
                _language: language,
            }
        }
    }
    impl Drop for Ole {
        fn drop(&mut self) {
            if self.initialized {
                // SAFETY: balanced with a successful OleInitialize on this thread; every
                // COM object of the thread was dropped before this guard.
                unsafe { OleUninitialize() };
            }
        }
    }
    /// Suppresses the system error boxes of extensions on this thread.
    struct ErrorMode(THREAD_ERROR_MODE);
    impl ErrorMode {
        fn quiet() -> Self {
            let mut old = THREAD_ERROR_MODE(0);
            // SAFETY: thread-local mode, live output.
            let _ = unsafe {
                SetThreadErrorMode(
                    SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX,
                    Some(&mut old),
                )
            };
            Self(old)
        }
    }
    impl Drop for ErrorMode {
        fn drop(&mut self) {
            // SAFETY: restores this thread's previous mode.
            let _ = unsafe { SetThreadErrorMode(self.0, None) };
        }
    }
    /// An owned absolute PIDL.
    struct Pidl(*mut ITEMIDLIST);
    impl Drop for Pidl {
        fn drop(&mut self) {
            // SAFETY: SHParseDisplayName allocated it with the COM allocator; freed once.
            unsafe { CoTaskMemFree(Some(self.0 as *const _)) };
        }
    }
    fn parse(path: &Path) -> windows::core::Result<Pidl> {
        let text = wide(shell_path(path).as_os_str()).ok_or(E_INVALIDARG)?;
        let mut pidl = std::ptr::null_mut();
        // SAFETY: terminated path, live output; STA initialised on this thread.
        unsafe { SHParseDisplayName(PCWSTR(text.as_ptr()), None, &mut pidl, 0, None)? };
        if pidl.is_null() {
            return Err(E_INVALIDARG.into());
        }
        Ok(Pidl(pidl))
    }
    /// Hidden `STATIC` popup owned by this thread: menu owner and message target.
    struct Owner(HWND);
    impl Owner {
        fn create() -> windows::core::Result<Self> {
            // SAFETY: system class, this thread owns the window; destroyed in Drop.
            unsafe {
                let module = GetModuleHandleW(None)?;
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    w!(""),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    HWND::default(),
                    HMENU::default(),
                    module,
                    None,
                )?;
                crate::dark_mode::apply_window(hwnd, crate::dark_mode::is_active());
                Ok(Self(hwnd))
            }
        }
    }
    impl Drop for Owner {
        fn drop(&mut self) {
            // SAFETY: our own window on this thread.
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }
    struct Menu(HMENU);
    impl Drop for Menu {
        fn drop(&mut self) {
            // SAFETY: created by CreatePopupMenu here; destroyed on every path.
            let _ = unsafe { DestroyMenu(self.0) };
        }
    }

    /// The context menu object of a target, built for `owner`.
    fn context_menu(target: &Target, owner: HWND) -> windows::core::Result<IContextMenu> {
        match target {
            Target::Items(paths) => {
                let pidls = paths
                    .iter()
                    .map(|p| parse(p))
                    .collect::<windows::core::Result<Vec<_>>>()?;
                let first = pidls.first().ok_or(E_INVALIDARG)?;
                // SAFETY: valid absolute PIDLs kept alive in `pidls` through the call;
                // the child pointers point into them (ILFindLastID, no allocation).
                unsafe {
                    let parent: IShellFolder = SHBindToParent(first.0, None)?;
                    let children: Vec<*const ITEMIDLIST> = pidls
                        .iter()
                        .map(|p| ILFindLastID(p.0) as *const ITEMIDLIST)
                        .collect();
                    parent.GetUIObjectOf(owner, &children, None)
                }
            }
            Target::Background(folder) => {
                let pidl = parse(folder)?;
                // SAFETY: desktop folder and the bound folder stay on this STA; the
                // PIDL lives through BindToObject.
                unsafe {
                    let desktop = SHGetDesktopFolder()?;
                    let folder: IShellFolder = if il_is_empty(pidl.0) {
                        desktop
                    } else {
                        desktop.BindToObject(pidl.0, None)?
                    };
                    folder.CreateViewObject(owner)
                }
            }
        }
    }
    /// # Safety
    /// `pidl` is null or a valid PIDL.
    unsafe fn il_is_empty(pidl: *const ITEMIDLIST) -> bool {
        // SAFETY (caller): a valid PIDL; an empty one starts with a zero cb.
        pidl.is_null() || unsafe { (*pidl).mkid.cb } == 0
    }

    /// State the owner's subclass sees while the menu is open.
    struct Hook {
        cm: IContextMenu,
        cm2: Option<IContextMenu2>,
        cm3: Option<IContextMenu3>,
        menu: HMENU,
        shown: Cell<bool>,
        on_shown: Box<dyn Fn()>,
        pick: Option<String>,
        picked: Cell<u32>,
    }
    /// The id of the top-level item whose verb is `verb` (smoke runs).
    fn find_verb(hook: &Hook, verb: &str) -> u32 {
        // SAFETY: the open menu of this thread; ids are plain integers.
        let count = unsafe { GetMenuItemCount(hook.menu) };
        for i in 0..count.max(0) {
            // SAFETY: as above.
            let id = unsafe { GetMenuItemID(hook.menu, i) };
            if id == u32::MAX || id == 0 {
                continue;
            }
            if verb_of(&hook.cm, (id - 1) as usize).is_some_and(|v| v.eq_ignore_ascii_case(verb)) {
                return id;
            }
        }
        0
    }
    unsafe extern "system" fn hook_proc(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        _id: usize,
        data: usize,
    ) -> LRESULT {
        // SAFETY: `data` is the Hook boxed in `show`, alive until RemoveWindowSubclass.
        let hook = unsafe { &*(data as *const Hook) };
        match msg {
            WM_ENTERIDLE if wp.0 == MSGF_MENU => {
                if !hook.shown.replace(true) {
                    (hook.on_shown)();
                    if let Some(verb) = &hook.pick {
                        hook.picked.set(find_verb(hook, verb));
                        // SAFETY: ends this thread's menu loop.
                        let _ = unsafe { EndMenu() };
                    }
                }
            }
            WM_CLOSE_MENU => {
                // SAFETY: ends this thread's menu loop; no other effect.
                let _ = unsafe { EndMenu() };
                return LRESULT(0);
            }
            WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR => {
                // Owner-draw items, delayed submenus ("发送到") and menu letters of
                // extensions (10 §9.1). COM objects belong to this thread.
                if let Some(cm3) = &hook.cm3 {
                    let mut result = LRESULT(0);
                    // SAFETY: same-thread call with the unchanged message arguments.
                    if unsafe { cm3.HandleMenuMsg2(msg, wp, lp, Some(&mut result)) }.is_ok() {
                        return result;
                    }
                } else if let Some(cm2) = &hook.cm2 {
                    // SAFETY: as above.
                    if msg != WM_MENUCHAR && unsafe { cm2.HandleMenuMsg(msg, wp, lp) }.is_ok() {
                        return LRESULT(0);
                    }
                }
            }
            _ => {}
        }
        // SAFETY: default handling of the unchanged message.
        unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
    }

    fn verb_of(cm: &IContextMenu, offset: usize) -> Option<String> {
        let mut buffer = [0u16; 260];
        // SAFETY: GCS_VERBW writes at most `cchmax` UTF-16 units into the live buffer
        // (passed as PSTR per the ABI).
        unsafe {
            cm.GetCommandString(
                offset,
                GCS_VERBW,
                None,
                PSTR(buffer.as_mut_ptr().cast()),
                buffer.len() as u32,
            )
            .ok()?;
        }
        let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        let verb = String::from_utf16_lossy(&buffer[..len]);
        (!verb.is_empty()).then_some(verb)
    }

    fn cancelled(e: &windows::core::Error) -> bool {
        e.code() == E_ABORT || e.code() == ERROR_CANCELLED.to_hresult()
    }

    pub(super) fn menu_flags(extended: bool, can_rename: bool) -> u32 {
        let mut flags = CMF_NORMAL | CMF_EXPLORE;
        if can_rename {
            flags |= CMF_CANRENAME;
        }
        if extended {
            flags |= CMF_EXTENDEDVERBS;
        }
        flags
    }

    /// No window at all counts as not another app: the front window is changing hands.
    pub(super) fn other_app_in_front() -> bool {
        let mut process = 0;
        // SAFETY: read-only queries; a window closed meanwhile leaves `process` at 0.
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process)) };
        process != 0 && process != std::process::id()
    }

    /// Asked from behind another app (automation) there is nobody to leave.
    pub(super) fn user_left(other_app_when_asked: bool, other_app_now: bool) -> bool {
        other_app_now && !other_app_when_asked
    }

    // Closed is sent after DestroyWindow, when Windows may already have picked an
    // unrelated foreground window. Only return focus while the menu still has it.
    fn return_focus(owner: HWND, caller: Option<isize>, outcome: &Outcome) {
        let Some(caller) = caller else {
            return;
        };
        if !matches!(outcome, Outcome::Cancelled | Outcome::Failed(_)) {
            return;
        }
        let window = HWND(caller as *mut _);
        // SAFETY: the caller was the foreground window before tracking.
        unsafe {
            if IsWindowVisible(window).as_bool() && GetForegroundWindow() == owner {
                let _ = SetForegroundWindow(window);
            }
        }
    }

    pub(super) fn show(
        request: &Request,
        warm: &AtomicBool,
        owners: &Mutex<MenuOwners>,
        generation: u64,
        other_app_when_asked: bool,
        send: &(impl Fn(Event) + Clone + 'static),
    ) -> Outcome {
        let _errors = ErrorMode::quiet();
        let _ole = Ole::init();
        let was_warm = warm.load(Ordering::Acquire);
        let owner = match Owner::create() {
            Ok(o) => o,
            Err(e) => return Outcome::Failed(format!("owner window: {e}")),
        };
        let cm = match context_menu(&request.target, owner.0) {
            Ok(cm) => cm,
            Err(e) => return Outcome::Failed(format!("context menu: {e}")),
        };
        // SAFETY: plain popup menu, destroyed by the guard on every path.
        let menu = match unsafe { CreatePopupMenu() } {
            Ok(m) => Menu(m),
            Err(e) => return Outcome::Failed(format!("CreatePopupMenu: {e}")),
        };
        let flags = menu_flags(request.extended, request.can_rename);
        // SAFETY: live menu and context menu on this STA.
        if let Err(e) = unsafe { cm.QueryContextMenu(menu.0, 0, 1, 0x7FFF, flags) } {
            return Outcome::Failed(format!("QueryContextMenu: {e}"));
        }
        warm.store(true, Ordering::Release);
        let build = request.requested.elapsed();
        let (id, requested) = (request.id, request.requested);
        let shown_send = send.clone();
        let hook = Box::new(Hook {
            cm: cm.clone(),
            cm2: cm.cast().ok(),
            cm3: cm.cast().ok(),
            menu: menu.0,
            pick: request.pick.clone(),
            picked: Cell::new(0),
            shown: Cell::new(false),
            on_shown: Box::new(move || {
                shown_send(Event::Shown {
                    id,
                    elapsed: requested.elapsed(),
                    build,
                    warm: was_warm,
                })
            }),
        });
        // A handler can take half a minute; do not pull the user back to the menu.
        if user_left(other_app_when_asked, other_app_in_front()) {
            return Outcome::Cancelled;
        }
        // The user might have switched applications while a handler was loading.
        if let Some(caller) = request.return_focus {
            // SAFETY: the handle is only compared.
            if unsafe { GetForegroundWindow() }.0 as isize != caller {
                return Outcome::Cancelled;
            }
        }
        if !lock(owners).register(id, owner.0 .0 as isize, generation) {
            return Outcome::Cancelled;
        }
        let data = &*hook as *const Hook as usize;
        // SAFETY: own window; the Hook outlives the subclass (removed below).
        unsafe {
            let _ = SetWindowSubclass(owner.0, Some(hook_proc), 1, data);
        }
        // SAFETY: the owner must be foreground so the menu closes on outside clicks
        // (KB135788); TrackPopupMenuEx pumps this thread's messages until it closes.
        let command = unsafe {
            let _ = SetForegroundWindow(owner.0);
            let command = TrackPopupMenuEx(
                menu.0,
                (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
                request.point.0,
                request.point.1,
                owner.0,
                None,
            )
            .0 as u32;
            let _ = PostMessageW(owner.0, WM_NULL, WPARAM(0), LPARAM(0));
            command
        };
        let command = if command == 0 {
            hook.picked.get()
        } else {
            command
        };
        let still_open = lock(owners).unregister(id, owner.0 .0 as isize, generation, command != 0);
        let outcome = if command == 0 || !still_open {
            Outcome::Cancelled
        } else {
            let offset = (command - 1) as usize;
            let verb = verb_of(&cm, offset);
            if verb
                .as_deref()
                .is_some_and(|v| v.eq_ignore_ascii_case("rename"))
            {
                Outcome::Rename
            } else {
                let directory = match &request.target {
                    Target::Items(paths) => paths
                        .first()
                        .and_then(|p| p.parent())
                        .map(|p| p.to_path_buf()),
                    Target::Background(folder) => Some(folder.clone()),
                }
                .and_then(|d| wide(shell_path(&d).as_os_str()));
                let info = CMINVOKECOMMANDINFOEX {
                    cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                    fMask: CMIC_MASK_UNICODE | CMIC_MASK_NOASYNC | CMIC_MASK_PTINVOKE,
                    hwnd: owner.0,
                    // MAKEINTRESOURCE(offset) in both verb fields.
                    lpVerb: PCSTR(offset as *const u8),
                    lpVerbW: PCWSTR(offset as *const u16),
                    lpDirectoryW: directory
                        .as_ref()
                        .map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
                    nShow: SW_SHOWNORMAL.0,
                    ptInvoke: POINT {
                        x: request.point.0,
                        y: request.point.1,
                    },
                    ..Default::default()
                };
                // Some dynamically generated Open With entries have no canonical verb.
                if let Some(before_invoke) = request.before_invoke.filter(|_| {
                    verb.as_deref().is_none_or(|v| {
                        v.eq_ignore_ascii_case("explore")
                            || v.to_ascii_lowercase().starts_with("open")
                    })
                }) {
                    before_invoke();
                }
                // SAFETY: the EX struct starts with the base layout (cbSize says EX); its
                // strings live through the synchronous NOASYNC call on this STA.
                match unsafe { cm.InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO) } {
                    Ok(()) => Outcome::Invoked(verb),
                    Err(e) if cancelled(&e) => Outcome::Invoked(verb),
                    Err(e) => Outcome::Failed(format!("InvokeCommand: {e}")),
                }
            }
        };
        // SAFETY: removes our subclass before the Hook (and its COM objects) drops.
        unsafe {
            let _ = RemoveWindowSubclass(owner.0, Some(hook_proc), 1);
        }
        if still_open {
            return_focus(owner.0, request.return_focus, &outcome);
        }
        drop(hook);
        drop(menu);
        drop(cm);
        drop(owner);
        outcome
    }

    pub(super) fn prewarm(items: &[PathBuf]) -> (usize, Option<String>) {
        let _errors = ErrorMode::quiet();
        // SAFETY: lowers only this worker thread's priority.
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
        let _ole = Ole::init();
        let owner = match Owner::create() {
            Ok(o) => o,
            Err(e) => return (0, Some(format!("owner window: {e}"))),
        };
        let mut built = 0;
        let mut error = None;
        for item in items {
            let result = (|| -> windows::core::Result<()> {
                let cm = context_menu(&Target::Items(vec![item.clone()]), owner.0)?;
                // SAFETY: temporary menu destroyed by the guard; same STA.
                let menu = Menu(unsafe { CreatePopupMenu()? });
                // SAFETY: as in `show`.
                unsafe {
                    cm.QueryContextMenu(
                        menu.0,
                        0,
                        1,
                        0x7FFF,
                        // The superset of every later menu (Shift adds extended verbs).
                        CMF_NORMAL | CMF_EXPLORE | CMF_CANRENAME | CMF_EXTENDEDVERBS,
                    )?
                };
                Ok(())
            })();
            match result {
                Ok(()) => built += 1,
                Err(e) => error = Some(e.to_string()),
            }
        }
        drop(owner);
        (built, error)
    }

    fn execute(
        file: &[u16],
        verb: Option<&[u16]>,
        params: Option<&[u16]>,
        dir: Option<&[u16]>,
        idlist: bool,
    ) -> windows::core::Result<()> {
        let mut info = SHELLEXECUTEINFOW {
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: params.map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
            lpDirectory: dir.map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            ..execution(verb, idlist)
        };
        // SAFETY: every string is terminated and lives through the synchronous call.
        unsafe { ShellExecuteExW(&mut info) }
    }
    fn execute_item(item: &ItemId, verb: Option<&[u16]>) -> windows::core::Result<()> {
        let mut info = SHELLEXECUTEINFOW {
            lpIDList: item.as_ptr().cast_mut().cast(),
            ..execution(verb, true)
        };
        // SAFETY: the ID list and the terminated verb live through the synchronous call,
        // which does not write to the list.
        unsafe { ShellExecuteExW(&mut info) }
    }
    /// What all calls have in common. `idlist` asks the item itself to run the verb.
    fn execution(verb: Option<&[u16]>, idlist: bool) -> SHELLEXECUTEINFOW {
        SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC
                | SEE_MASK_FLAG_NO_UI
                | if idlist {
                    SEE_MASK_INVOKEIDLIST
                } else {
                    SEE_MASK_DEFAULT
                },
            lpVerb: verb.map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        }
    }
    fn text(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    pub(super) fn action(action: &Action) -> Result<(), String> {
        let _errors = ErrorMode::quiet();
        let _ole = Ole::init();
        // Dialogs (open with, format, UAC) get an owner on this thread, never the UI
        // window (a cross-thread owner would attach the two input queues).
        let owner = Owner::create().map_err(|e| e.message())?;
        let path_text =
            |p: &Path| wide(shell_path(p).as_os_str()).ok_or_else(|| "path".to_string());
        let result: windows::core::Result<()> = match action {
            Action::OpenWith(path) => {
                let file = path_text(path)?;
                let info = OPENASINFO {
                    pcszFile: PCWSTR(file.as_ptr()),
                    pcszClass: PCWSTR::null(),
                    oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_REGISTER_EXT | OAIF_EXEC,
                };
                // SAFETY: terminated file name lives through the modal dialog call.
                unsafe { SHOpenWithDialog(owner.0, &info) }
            }
            Action::RunAsAdmin(path) => {
                let file = path_text(path)?;
                let dir = path.parent().and_then(|d| wide(shell_path(d).as_os_str()));
                execute(&file, Some(&text("runas")), None, dir.as_deref(), false)
            }
            Action::Verb { path, verb } => {
                let file = path_text(path)?;
                execute(&file, Some(&text(verb)), None, None, true)
            }
            Action::Reveal(paths) => (|| {
                let first = paths.first().ok_or(E_INVALIDARG)?;
                let folder = parse(first.parent().unwrap_or(first))?;
                let items = paths
                    .iter()
                    .map(|p| parse(p))
                    .collect::<windows::core::Result<Vec<_>>>()?;
                let children: Vec<*const ITEMIDLIST> =
                    items.iter().map(|p| p.0 as *const _).collect();
                // SAFETY: absolute PIDLs alive through the call (absolute children are
                // accepted by SHOpenFolderAndSelectItems).
                unsafe { SHOpenFolderAndSelectItems(folder.0, Some(&children), 0) }
            })(),
            Action::Launch {
                file,
                params,
                dir,
                require_dir,
                as_admin,
            } => {
                if *require_dir && !dir.as_ref().is_some_and(|d| d.is_dir()) {
                    return Err("folder".into());
                }
                let dir_text = dir.as_ref().and_then(|d| wide(shell_path(d).as_os_str()));
                let runas = as_admin.then(|| text("runas"));
                execute(
                    &text(file),
                    runas.as_deref(),
                    Some(&text(params)),
                    dir_text.as_deref(),
                    false,
                )
            }
            Action::OpenItem { item, as_admin } => {
                let runas = as_admin.then(|| text("runas"));
                execute_item(item, runas.as_deref())
            }
            Action::Format(letter) => {
                let drive = (letter.to_ascii_uppercase() as u32).wrapping_sub('A' as u32);
                if drive >= 26 {
                    return Err("drive".into());
                }
                // SAFETY: modal system dialog owned by this thread's window.
                let _ = unsafe { SHFormatDrive(owner.0, drive, SHFMT_ID_DEFAULT, SHFMT_OPT_NONE) };
                Ok(())
            }
            Action::Disconnect(name) => {
                let local = text(name);
                // SAFETY: terminated local device name, synchronous call.
                let code = unsafe {
                    WNetCancelConnection2W(PCWSTR(local.as_ptr()), CONNECT_UPDATE_PROFILE, false)
                };
                code.ok()
            }
        };
        drop(owner);
        match result {
            Ok(()) => Ok(()),
            Err(e) if cancelled(&e) => Ok(()),
            Err(e) => Err(e.message()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Shell::{CMF_CANRENAME, CMF_EXPLORE, CMF_EXTENDEDVERBS, CMF_NORMAL};

    #[test]
    fn dismissing_a_loading_menu_does_not_wait_or_let_it_take_focus_later() {
        let mut owners = MenuOwners::default();
        let generation = owners.generation;
        assert!(!owners.dismiss(7, |_| panic!("no owner yet")));
        assert!(!owners.register(7, 10, generation));
    }

    #[test]
    fn dismissing_a_tracked_menu_preserves_its_choice_and_return_focus() {
        let mut owners = MenuOwners::default();
        let generation = owners.generation;
        assert!(owners.register(7, 10, generation));
        let mut posted = None;
        assert!(owners.dismiss(7, |owner| posted = Some(owner)));
        assert_eq!(posted, Some(10));
        assert!(owners.unregister(7, 10, generation, false));
        // The result may already be on its way when the shortcut arrives.
        assert!(owners.dismiss(7, |_| panic!("owner has left the menu loop")));
        assert!(!owners.dismiss(8, |_| panic!("next menu is still loading")));
    }

    #[test]
    fn a_slow_command_already_chosen_wins_even_if_closed_is_late() {
        let mut owners = MenuOwners::default();
        let generation = owners.generation;
        assert!(owners.register(7, 10, generation));
        assert!(owners.dismiss(7, |_| {}));
        assert!(owners.unregister(7, 10, generation, true));
        assert!(!owners.cancel_unless_chosen(7));
        assert_eq!(owners.generation, generation);
        assert!(owners.register(8, 20, generation));
        assert!(owners.unregister(8, 20, generation, false));
        assert!(owners.cancel_unless_chosen(8));
        assert_ne!(owners.generation, generation);
    }

    #[test]
    fn cancelling_during_menu_construction_prevents_a_late_popup() {
        let mut owners = MenuOwners::default();
        let generation = owners.generation;
        owners.cancel_all();
        assert!(!owners.register(1, 10, generation));
        assert!(owners.register(2, 20, owners.generation));
    }

    #[test]
    fn a_late_menu_does_not_follow_the_user_into_another_app() {
        assert!(native::user_left(false, true));
        assert!(!native::user_left(false, false));
        assert!(!native::user_left(true, true));
    }

    #[test]
    fn search_menus_never_offer_rename_even_with_shift() {
        assert_eq!(native::menu_flags(false, false), CMF_NORMAL | CMF_EXPLORE);
        assert_eq!(
            native::menu_flags(true, false),
            CMF_NORMAL | CMF_EXPLORE | CMF_EXTENDEDVERBS
        );
    }

    #[test]
    fn main_window_menus_still_offer_rename() {
        let usual = CMF_NORMAL | CMF_EXPLORE | CMF_CANRENAME;
        assert_eq!(native::menu_flags(false, true), usual);
        assert_eq!(native::menu_flags(true, true), usual | CMF_EXTENDEDVERBS);
    }

    #[test]
    fn two_slots_then_wait_bounded_and_release_frees_one() {
        let slots = Slots::new(MAX_STAS);
        let a = slots.acquire(Duration::ZERO).unwrap();
        let _b = slots.acquire(Duration::ZERO).unwrap();
        assert_eq!(slots.in_use(), 2);
        let start = Instant::now();
        assert!(slots.acquire(Duration::from_millis(60)).is_none());
        let waited = start.elapsed();
        assert!(waited >= Duration::from_millis(55), "{waited:?}");
        assert!(waited < Duration::from_millis(1000), "{waited:?}");
        drop(a);
        assert_eq!(slots.in_use(), 1);
        assert!(slots.acquire(Duration::ZERO).is_some());
        assert_eq!(slots.in_use(), 1, "the temporary slot was released");
    }
    #[test]
    fn a_waiter_gets_the_slot_freed_by_another_thread() {
        let slots = Slots::new(2);
        let a = slots.acquire(Duration::ZERO).unwrap();
        let b = slots.acquire(Duration::ZERO).unwrap();
        let waiter = {
            let slots = slots.clone();
            std::thread::spawn(move || slots.acquire(SLOT_WAIT).is_some())
        };
        std::thread::sleep(Duration::from_millis(30));
        drop(a);
        assert!(waiter.join().unwrap());
        drop(b);
        assert_eq!(slots.in_use(), 0);
    }
    #[test]
    fn terminal_command_lines_follow_the_spec_and_quote_safely() {
        assert_eq!(Terminal::from_setting(None), Terminal::Wt);
        assert_eq!(Terminal::from_setting(Some("weird")), Terminal::Wt);
        assert_eq!(
            Terminal::from_setting(Some("PowerShell")),
            Terminal::PowerShell
        );
        assert_eq!(Terminal::from_setting(Some("cmd")), Terminal::Cmd);
        let p = Path::new(r"D:\codex\it's here");
        assert_eq!(
            Terminal::Wt.command(p),
            ("wt.exe".into(), r#"-d "D:\codex\it's here""#.into())
        );
        assert_eq!(
            Terminal::PowerShell.command(p),
            (
                "powershell.exe".into(),
                r#"-NoExit -Command "Set-Location -LiteralPath 'D:\codex\it''s here'""#.into()
            )
        );
        assert_eq!(
            Terminal::Cmd.command(Path::new(r#"D:\a"b"#)),
            ("cmd.exe".into(), r#"/K cd /d "D:\a""b""#.into())
        );
        // A drive root keeps its backslash without escaping the closing quote.
        assert_eq!(Terminal::Wt.command(Path::new(r"D:\")).1, r#"-d "D:\\""#);
        assert_eq!(
            Terminal::Wt.command(Path::new(r#"D:\x"y"#)).1,
            r#"-d "D:\xy""#
        );
    }
    #[test]
    fn the_name_of_a_folder_never_becomes_a_command_in_a_terminal() {
        assert_eq!(
            Terminal::Wt.command(Path::new(r"D:\a;calc\;b")).1,
            r#"-d "D:\a\;calc\\;b""#
        );
        for (folder, quoted) in [
            (
                "a\u{2019};calc;\u{2019}",
                "a\u{2019}\u{2019};calc;\u{2019}\u{2019}",
            ),
            (
                "a\u{2018}b\u{201A}c\u{201B}",
                "a\u{2018}\u{2018}b\u{201A}\u{201A}c\u{201B}\u{201B}",
            ),
        ] {
            let (_, arguments) = Terminal::PowerShell.command(Path::new(folder));
            let expected = format!("-NoExit -Command \"Set-Location -LiteralPath '{quoted}'\"");
            assert_eq!(arguments, expected);
        }
    }
    #[test]
    fn every_terminal_starts_in_the_folder() {
        let folder = Path::new(r"D:\Work");
        for (terminal, program) in [
            (Terminal::Wt, "wt.exe"),
            (Terminal::PowerShell, "powershell.exe"),
            (Terminal::Cmd, "cmd.exe"),
        ] {
            let Action::Launch {
                file,
                params,
                dir,
                require_dir,
                as_admin,
            } = terminal.open_in(folder)
            else {
                panic!("nothing starts");
            };
            assert_eq!((file.as_str(), terminal.program()), (program, program));
            assert_eq!(params, terminal.command(folder).1);
            assert_eq!(dir.as_deref(), Some(folder));
            assert!(require_dir && !as_admin);
        }
    }
}
