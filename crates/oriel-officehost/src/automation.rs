use crate::{
    dispatch::{missing, path, Object},
    process::{snapshot, Process},
    snapshot::Input,
};
use oriel_preview::office::{activation, wire::Message, App, Decision, Failure};
use std::{
    cell::Cell,
    ffi::c_void,
    io,
    os::windows::ffi::OsStrExt,
    path::Path,
    time::{Duration, Instant},
};
use windows::{
    core::{
        implement, ComObject, Error, Interface, Result, GUID, HRESULT, HSTRING, PCWSTR, PWSTR,
        VARIANT,
    },
    Win32::{
        Foundation::{
            CloseHandle, BOOL, DISP_E_MEMBERNOTFOUND, DISP_E_UNKNOWNNAME, ERROR_BUSY, E_FAIL, HWND,
            LPARAM, RPC_E_CALL_REJECTED, RPC_E_SERVERCALL_RETRYLATER, S_OK,
        },
        Media::{
            Audio::{IMessageFilter, IMessageFilter_Impl},
            HTASK,
        },
        System::{
            Com::{
                CLSIDFromString, CoCreateInstance, CoInitializeEx, CoUninitialize,
                CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, INTERFACEINFO,
                PENDINGMSG_WAITDEFPROCESS, SERVERCALL, SERVERCALL_ISHANDLED, SERVERCALL_REJECTED,
                SERVERCALL_RETRYLATER,
            },
            Registry::{RegGetValueW, HKEY_CLASSES_ROOT, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ},
            Threading::*,
        },
        UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, SW_HIDE},
    },
};

const OFFICE_BUSY: HRESULT = HRESULT::from_win32(ERROR_BUSY.0);

#[implement(IMessageFilter)]
#[derive(Default)]
struct OfficeMessageFilter {
    suppress_com_retries: Cell<bool>,
}

impl OfficeMessageFilter {
    fn retry_rejected_call(&self, elapsed_ms: u32, reject_type: u32) -> u32 {
        const DELAY_MS: u32 = 250;
        const RETRY_MS: u32 = 15_000;
        if matches!(
            SERVERCALL(reject_type as i32),
            SERVERCALL_REJECTED | SERVERCALL_RETRYLATER
        ) && elapsed_ms <= RETRY_MS - DELAY_MS
            && !self.suppress_com_retries.get()
        {
            DELAY_MS
        } else {
            u32::MAX // COM's cancellation sentinel (-1).
        }
    }

    fn without_com_retries<T>(&self, call: impl FnOnce() -> T) -> T {
        let previous = self.suppress_com_retries.replace(true);
        let result = call();
        self.suppress_com_retries.set(previous);
        result
    }

    fn retry_powerpoint_proof(&self, mut prove: impl FnMut() -> Result<()>) -> Result<()> {
        const INTERVAL: Duration = Duration::from_millis(200);
        // Rejections must restart the whole proof, including the owner check.
        self.without_com_retries(|| {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut result = prove();
            while result.as_ref().is_err_and(|e| {
                matches!(
                    e.code(),
                    OFFICE_BUSY | RPC_E_CALL_REJECTED | RPC_E_SERVERCALL_RETRYLATER
                )
            }) && Instant::now() + INTERVAL < deadline
            {
                std::thread::sleep(INTERVAL);
                if Instant::now() >= deadline {
                    break;
                }
                result = prove();
            }
            result
        })
    }
}

impl IMessageFilter_Impl for OfficeMessageFilter_Impl {
    fn HandleInComingCall(&self, _: u32, _: HTASK, _: u32, _: *const INTERFACEINFO) -> u32 {
        SERVERCALL_ISHANDLED.0 as u32
    }

    fn RetryRejectedCall(&self, _: HTASK, elapsed_ms: u32, reject_type: u32) -> u32 {
        self.retry_rejected_call(elapsed_ms, reject_type)
    }

    fn MessagePending(&self, _: HTASK, _: u32, _: u32) -> u32 {
        PENDINGMSG_WAITDEFPROCESS.0 as u32
    }
}

// Keep the raw HRESULT because the generated wrapper accepts S_FALSE,
// which CoRegisterMessageFilter uses to report an unsuccessful change.
#[link(name = "ole32")]
extern "system" {
    fn CoRegisterMessageFilter(filter: *mut c_void, previous: *mut *mut c_void) -> HRESULT;
}

fn register_message_filter(filter: Option<&IMessageFilter>) -> Result<Option<IMessageFilter>> {
    let filter = filter.map_or(std::ptr::null_mut(), Interface::as_raw);
    let mut previous = std::ptr::null_mut();
    // SAFETY: The caller initialized this STA. The optional filter is borrowed
    // for the call, and previous is a writable slot for the returned interface.
    let status = unsafe { CoRegisterMessageFilter(filter, &mut previous) };
    status.ok()?;
    if status != S_OK {
        return Err(Error::from_hresult(E_FAIL));
    }
    Ok((!previous.is_null()).then(|| {
        // SAFETY: OLE returned an owned reference to the displaced IMessageFilter.
        unsafe { IMessageFilter::from_raw(previous) }
    }))
}

fn read_registration(key: &str) -> Result<String> {
    let key = HSTRING::from(key);
    let mut buf = [0_u16; 32768];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: The registry is read only, into a buffer of the indicated size.
    unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            &key,
            PCWSTR::null(),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
        .ok()?;
    }
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16(&buf[..end]).map_err(|_| error("invalid Office registration"))
}

fn server_exe(command: &str) -> Result<&Path> {
    let command = command.trim_start();
    let exe = if let Some(quoted) = command.strip_prefix('"') {
        quoted.split_once('"').map(|(exe, _)| exe)
    } else {
        command
            .to_ascii_lowercase()
            .match_indices(".exe")
            .find_map(|(i, _)| {
                let end = i + 4;
                (end == command.len() || command.as_bytes()[end].is_ascii_whitespace())
                    .then(|| &command[..end])
            })
    }
    .ok_or_else(|| error("invalid Office server command"))?;
    let exe = Path::new(exe);
    if !exe.is_absolute()
        || !exe
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("POWERPNT.EXE"))
    {
        return Err(error("unexpected Office server executable"));
    }
    Ok(exe)
}

pub struct Apartment {
    filter: ComObject<OfficeMessageFilter>,
    previous: Option<IMessageFilter>,
}

impl Apartment {
    pub fn new() -> Result<Self> {
        // SAFETY: This host initializes COM on its main thread and keeps all interfaces here.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        let filter = ComObject::new(OfficeMessageFilter::default());
        match register_message_filter(Some(&filter.to_interface())) {
            Ok(previous) => Ok(Self { filter, previous }),
            Err(error) => {
                // SAFETY: Initialization succeeded above, on this thread.
                unsafe { CoUninitialize() };
                Err(error)
            }
        }
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        drop(register_message_filter(self.previous.as_ref()));
        drop(self.previous.take());
        // SAFETY: All Office interfaces were released on this STA before the apartment is dropped.
        unsafe { CoUninitialize() };
    }
}

pub fn error(message: &str) -> Error {
    Error::new(E_FAIL, message)
}

fn info(app: App) -> (&'static str, &'static str, &'static str) {
    match app {
        App::Word => ("WINWORD.EXE", "Word.Application", "Documents"),
        App::Excel => ("EXCEL.EXE", "Excel.Application", "Workbooks"),
        App::PowerPoint => ("POWERPNT.EXE", "PowerPoint.Application", "Presentations"),
    }
}

fn pids(app: App) -> Result<Vec<u32>> {
    Ok(snapshot()?
        .into_iter()
        .filter_map(|(pid, image)| image.eq_ignore_ascii_case(info(app).0).then_some(pid))
        .collect())
}

struct Owner {
    app: App,
    pid: u32,
    start_time: u64,
    image: &'static str,
    process: Process,
}

impl Owner {
    fn new(app: App, pid: u32, process: Process) -> Result<Self> {
        let start_time = process.start_time()?;
        let owner = Self {
            app,
            pid,
            start_time,
            image: info(app).0,
            process,
        };
        owner.verify()?;
        Ok(owner)
    }

    fn verify(&self) -> Result<()> {
        // SAFETY: The retained process handle remains live and refers to the same kernel object.
        let pid = unsafe { GetProcessId(self.process.handle()) };
        if pid != self.pid
            || self.process.exited(0) != Some(false)
            || self.process.start_time()? != self.start_time
            || !self.process.name()?.eq_ignore_ascii_case(self.image)
        {
            return Err(error("unproven Office owner"));
        }
        Ok(())
    }

    fn sole_powerpoint(&self) -> Result<()> {
        check_powerpoint_pids(&pids(self.app)?, self.pid)?;
        self.verify()
    }

    fn verify_powerpoint(&self, object: &Object) -> Result<()> {
        let pid = match object.integer("HWND") {
            Ok(hwnd) => window_pid(HWND(hwnd as isize as *mut _)),
            Err(error) if matches!(error.code(), DISP_E_MEMBERNOTFOUND | DISP_E_UNKNOWNNAME) => {
                // Some Office versions withhold HWND from IDispatch. The launched
                // process still has to own a native window and be the sole server.
                if has_native_window(self.pid)? {
                    self.pid
                } else {
                    0
                }
            }
            Err(error) => return Err(error),
        };
        if pid == 0 {
            return Err(Error::from_hresult(OFFICE_BUSY));
        }
        if pid != self.pid {
            return Err(error("PowerPoint window ownership changed"));
        }
        self.sole_powerpoint()
    }
}

fn check_powerpoint_pids(pids: &[u32], owned_pid: u32) -> Result<()> {
    match pids {
        [pid] if *pid == owned_pid => Ok(()),
        // DCOM may briefly launch a second server during activation. Only
        // the startup proof retries OFFICE_BUSY. Reuse and Quit still refuse.
        [_, _, ..] if pids.contains(&owned_pid) => Err(Error::from_hresult(OFFICE_BUSY)),
        _ => Err(error("PowerPoint ownership changed")),
    }
}

fn start_powerpoint(clsid: GUID) -> Result<Owner> {
    let registration = read_registration(&format!("CLSID\\{{{clsid:?}}}\\LocalServer32"))?;
    let exe = server_exe(&registration)?;
    let path = exe.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let mut command = [
        vec![u16::from(b'"')],
        path[..path.len() - 1].to_vec(),
        "\" /automation\0".encode_utf16().collect(),
    ]
    .concat();
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESHOWWINDOW,
        wShowWindow: SW_HIDE.0 as u16,
        ..Default::default()
    };
    let mut created = PROCESS_INFORMATION::default();
    // SAFETY: Both UTF-16 buffers stay live and the startup and output structures are valid.
    let process = unsafe {
        CreateProcessW(
            PCWSTR(path.as_ptr()),
            PWSTR(command.as_mut_ptr()),
            None,
            None,
            false,
            CREATE_NO_WINDOW,
            None,
            PCWSTR::null(),
            &startup,
            &mut created,
        )?;
        let _ = CloseHandle(created.hThread);
        Process::from_handle(created.hProcess)
    };
    Owner::new(App::PowerPoint, created.dwProcessId, process)
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: The HWND is supplied by Office and the output points to a writable local.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

fn dispatch_pid(object: &Object, name: &str) -> Result<u32> {
    Ok(window_pid(HWND(object.integer(name)? as isize as *mut _)))
}

fn has_native_window(pid: u32) -> Result<bool> {
    let mut proof = (pid, false);
    unsafe extern "system" fn window(hwnd: HWND, arg: LPARAM) -> BOOL {
        // SAFETY: EnumWindows calls synchronously with the single caller-owned proof slot.
        let proof = unsafe { &mut *(arg.0 as *mut (u32, bool)) };
        proof.1 |= window_pid(hwnd) == proof.0;
        true.into()
    }
    // SAFETY: The callback cannot outlive the stack slot passed through LPARAM.
    unsafe { EnumWindows(Some(window), LPARAM(&mut proof as *mut _ as isize))? };
    Ok(proof.1)
}

fn verify_new(app: App, pid: u32, prior: &[u32]) -> Result<Owner> {
    if pid == 0 || prior.contains(&pid) {
        return Err(error("shared Office instance"));
    }
    Owner::new(
        app,
        pid,
        Process::open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE)?,
    )
}

pub struct Session<'a> {
    owner: Owner,
    object: Object,
    collection: Object,
    apartment: &'a Apartment,
}

impl<'a> Session<'a> {
    pub fn create(app: App, apartment: &'a Apartment) -> std::result::Result<Self, Failure> {
        let prior = pids(app).map_err(|_| Failure::Convert)?;
        if activation(app, !prior.is_empty()) == Decision::Refuse {
            return Err(Failure::UserAppRunning);
        }
        Self::activate(app, apartment, &prior).map_err(|_| Failure::Convert)
    }

    fn activate(app: App, apartment: &'a Apartment, prior: &[u32]) -> Result<Self> {
        let (_, progid, collection_name) = info(app);
        let registration = HSTRING::from(read_registration(&format!("{progid}\\CLSID"))?);
        // SAFETY: Parse a read-only registration value without invoking CLSIDFromProgID.
        let clsid = unsafe { CLSIDFromString(&registration) }?;
        let powerpoint = if app == App::PowerPoint {
            if activation(app, !pids(app)?.is_empty()) == Decision::Refuse {
                return Err(error("PowerPoint already running"));
            }
            let owner = start_powerpoint(clsid)?;
            // SAFETY: Only the handle of our /automation process is used for the wait.
            if unsafe { WaitForInputIdle(owner.process.handle(), 10_000) } != 0 {
                return Err(error("PowerPoint did not initialize"));
            }
            owner.sole_powerpoint()?;
            Some(owner)
        } else {
            None
        };
        // SAFETY: The local-server COM object remains on the initialized STA.
        let object = Object(unsafe { CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER) }?);
        let (owner, collection) = match app {
            App::PowerPoint => {
                let owner = powerpoint.ok_or_else(|| error("missing PowerPoint proof"))?;
                apartment.filter.retry_powerpoint_proof(|| {
                    owner.sole_powerpoint()?;
                    owner.verify_powerpoint(&object)
                })?;
                (owner, object.object(collection_name)?)
            }
            App::Excel => (
                verify_new(app, dispatch_pid(&object, "Hwnd")?, prior)?,
                object.object(collection_name)?,
            ),
            App::Word => {
                // Get the HWND of exactly the blank we added. Avoid application-wide settings
                // changes until ownership is proven.
                let collection = object.object(collection_name)?;
                let blank = collection.method("Add", vec![])?;
                let proof = (|| {
                    let window = blank.object("Windows")?.item("Item", vec![1.into()])?;
                    verify_new(app, dispatch_pid(&window, "Hwnd")?, prior)
                })();
                let close = blank.call("Close", vec![0.into()]);
                let owner = proof?;
                close?;
                (owner, collection)
            }
        };
        let session = Self {
            owner,
            object,
            collection,
            apartment,
        };
        if !session.safe_to_reuse() {
            return Err(error("Office instance is not private and idle"));
        }
        if let Err(error) = session.configure() {
            if session.safe_to_reuse() {
                session.quit();
            }
            return Err(error);
        }
        Ok(session)
    }

    pub fn app(&self) -> App {
        self.owner.app
    }

    pub fn pid(&self) -> u32 {
        self.owner.pid
    }

    pub fn still_owned(&self) -> bool {
        let proof = || {
            if self.app() == App::PowerPoint {
                self.owner.verify_powerpoint(&self.object)
            } else {
                self.owner.verify()
            }
        };
        self.apartment.filter.without_com_retries(proof).is_ok()
    }

    pub fn safe_to_reuse(&self) -> bool {
        self.apartment.filter.without_com_retries(|| {
            let check = || {
                if self.collection.integer("Count")? != 0 {
                    return Ok(false);
                }
                let private = if self.app() == App::PowerPoint {
                    self.object.integer("Visible")? == 0
                } else {
                    !self.object.boolean("Visible")? && !self.object.boolean("UserControl")?
                };
                // Recheck PID and, for PowerPoint, exclusivity after the COM property reads.
                Ok::<_, Error>(private && self.still_owned())
            };
            check().unwrap_or(false)
        })
    }

    pub fn quit(&self) {
        let args = if self.app() == App::Word {
            vec![0.into()]
        } else {
            vec![]
        };
        let _ = self
            .apartment
            .filter
            .without_com_retries(|| self.object.call("Quit", args));
    }

    fn configure(&self) -> Result<()> {
        match self.app() {
            App::Word => {
                self.object.set("Visible", false)?;
                self.object.set("DisplayAlerts", 0)?;
                let options = self.object.object("Options")?;
                for name in [
                    "UpdateLinksAtOpen",
                    "UpdateFieldsAtPrint",
                    "UpdateLinksAtPrint",
                    "CheckSpellingAsYouType",
                    "CheckGrammarAsYouType",
                ] {
                    options.set(name, false)?;
                }
            }
            App::Excel => {
                for name in [
                    "Visible",
                    "DisplayAlerts",
                    "EnableEvents",
                    "AskToUpdateLinks",
                    "ScreenUpdating",
                ] {
                    self.object.set(name, false)?;
                }
            }
            App::PowerPoint => self.object.set("DisplayAlerts", 1)?,
        }
        Ok(())
    }

    pub fn convert(
        &self,
        input: &Input,
        mut progress: impl FnMut(Message) -> io::Result<()>,
    ) -> std::result::Result<(), Failure> {
        self.object
            .set("AutomationSecurity", 3)
            .map_err(|_| Failure::Convert)?;
        let source = path(&input.source).map_err(|_| Failure::Convert)?;
        let pending = path(&input.pending).map_err(|_| Failure::Convert)?;
        progress(Message::OpeningDocument).map_err(|_| Failure::HostLost)?;
        // Positional late-bound arguments match the Office type library signatures.
        let args = match self.app() {
            App::Word => vec![
                source,
                false.into(),
                true.into(),
                false.into(),
                "".into(),
                missing(),
                missing(),
                "".into(),
                missing(),
                missing(),
                missing(),
                false.into(),
                false.into(),
                missing(),
                true.into(),
            ],
            App::Excel => vec![
                source,
                0.into(),
                true.into(),
                missing(),
                "".into(),
                "".into(),
                true.into(),
                missing(),
                missing(),
                missing(),
                false.into(),
                missing(),
                false.into(),
            ],
            App::PowerPoint => vec![source, (-1).into(), (-1).into(), 0.into()],
        };
        let document = self
            .collection
            .method("Open", args)
            .map_err(|_| Failure::Convert)?;
        let exported = progress(Message::Exporting)
            .map_err(|_| Failure::HostLost)
            .and_then(|()| {
                match self.app() {
                    App::Word => document.call(
                        "ExportAsFixedFormat",
                        vec![
                            pending,
                            17.into(),
                            false.into(),
                            1.into(), // wdExportOptimizeForOnScreen
                            missing(),
                            missing(),
                            missing(),
                            missing(),
                            false.into(),
                            false.into(),
                        ],
                    ),
                    App::Excel => document.call(
                        "ExportAsFixedFormat",
                        vec![
                            0.into(),
                            pending,
                            0.into(),
                            false.into(),
                            false.into(),
                            missing(),
                            missing(),
                            false.into(),
                        ],
                    ),
                    App::PowerPoint => document.call("SaveAs", vec![pending, 32.into()]),
                }
                .map_err(|_| Failure::Convert)
            });
        let closed = match self.app() {
            App::Word => document.call("Close", vec![0.into()]),
            App::Excel => document.call("Close", vec![false.into()]),
            App::PowerPoint => {
                // Mark only our read-only, untitled presentation saved to suppress close prompts.
                let _ = document.set("Saved", -1);
                document.call("Close", Vec::<VARIANT>::new())
            }
        };
        exported.and(closed.map_err(|_| Failure::Convert))?;
        input.publish().map_err(|_| Failure::Convert)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powerpoint_pid_proof_retries_only_while_our_server_is_present() {
        let owned = 42;
        assert!(check_powerpoint_pids(&[owned], owned).is_ok());
        for pids in [[owned, 99], [99, owned]] {
            assert_eq!(
                check_powerpoint_pids(&pids, owned).unwrap_err().code(),
                OFFICE_BUSY
            );
        }
        for pids in [&[][..], &[99][..], &[99, 100][..]] {
            assert_eq!(
                check_powerpoint_pids(pids, owned).unwrap_err().code(),
                E_FAIL
            );
        }
    }
}
