//! The program that has asked for a dialog. It is at the other end of the pipe.
//!
//! It can be closed while its dialog is still open. Then nobody waits for the answer.

use super::*;
use oriel_shell::thumbs::pipe::{OwnedHandle, PeerWait, Pipe, StopSignal};
use std::{
    io::{Read, Write},
    thread::JoinHandle,
};
use windows::Win32::Storage::FileSystem::*;

pub(super) struct Caller {
    pipe: Arc<Pipe>,
}

impl Caller {
    pub fn connect(pipe_name: &str) -> io::Result<Self> {
        // One call that waits must not hold up the others, which takes an overlapped pipe.
        let flags = FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS;
        // SAFETY: a local pipe, and its server cannot act as this user.
        let handle = unsafe {
            CreateFileW(
                &HSTRING::from(pipe_name),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                flags,
                None,
            )
        }
        .map_err(io::Error::other)?;
        // SAFETY: the new handle gets its only owner here.
        let handle = unsafe { OwnedHandle::new(handle) }.ok_or_else(io::Error::last_os_error)?;
        Ok(Self {
            pipe: Arc::new(Pipe::new(handle)),
        })
    }

    pub fn process_id(&self) -> Option<u32> {
        use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
        let mut pid = 0;
        // SAFETY: the session pipe is live and the output is writable.
        unsafe { GetNamedPipeServerProcessId(self.pipe.raw(), &mut pid) }.ok()?;
        (pid != 0).then_some(pid)
    }

    /// Calls `gone` from another thread if the program is closed before the result of this
    /// is dropped. Nothing else may read from the program meanwhile.
    pub fn watch(&self, gone: impl FnOnce() + Send + 'static) -> io::Result<CallerWatch> {
        let stop = Arc::new(StopSignal::new()?);
        let (pipe, stopped) = (self.pipe.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("oriel-filedlg-caller".into())
            .spawn(move || {
                if let Ok(PeerWait::Gone) = pipe.wait_until_peer_is_gone(&stopped) {
                    gone();
                }
            })?;
        Ok(CallerWatch {
            stop,
            thread: Some(thread),
        })
    }
}

impl Read for &Caller {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.pipe.read(buffer)
    }
}

impl Write for &Caller {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.pipe.write_all(data, None)?;
        Ok(data.len())
    }

    /// Waits until the program has read everything.
    fn flush(&mut self) -> io::Result<()> {
        self.pipe.flush()
    }
}

/// Nothing is reported any more once this is dropped.
pub(super) struct CallerWatch {
    stop: Arc<StopSignal>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for CallerWatch {
    fn drop(&mut self) {
        self.stop.set();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oriel_core::file_dialog::{MAX_FRAME, PICKER_READY};
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };
    use windows::Win32::System::Pipes::{CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS};

    const DEADLINE: Duration = Duration::from_secs(20);
    const PIPE_BUFFER: u32 = 512;

    /// A test that hangs fails instead of holding up the others.
    fn within_deadline(test: impl FnOnce() + Send + 'static) {
        let (done, finished) = mpsc::channel();
        std::thread::spawn(move || {
            test();
            let _ = done.send(());
        });
        finished.recv_timeout(DEADLINE).unwrap();
    }

    /// The end of the pipe that belongs to the other program.
    fn program() -> (Pipe, Caller) {
        static NUMBER: AtomicUsize = AtomicUsize::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let name = format!(
            r"\\.\pipe\oriel-test-caller-{}-{number}",
            std::process::id()
        );
        // SAFETY: the new handle gets its only owner here.
        let server = unsafe {
            OwnedHandle::new(CreateNamedPipeW(
                &HSTRING::from(&name),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_REJECT_REMOTE_CLIENTS,
                1,
                PIPE_BUFFER,
                PIPE_BUFFER,
                0,
                None,
            ))
        };
        let caller = Caller::connect(&name).unwrap();
        (Pipe::new(server.unwrap()), caller)
    }

    struct Program(Pipe);

    impl Read for Program {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0.read(buffer)
        }
    }

    fn request() -> PickerRequest {
        PickerRequest {
            mode: PickerMode::OpenSingle,
            options: 0,
            title: None,
            ok_label: None,
            file_name_label: None,
            initial_folder: None,
            initial_file_name: String::new(),
            default_ext: None,
            file_types: Vec::new(),
            file_type_index: 1,
            owner_hwnd: 0,
        }
    }

    fn ask(program: &Pipe) {
        let mut frame = Vec::new();
        ipc::write_frame(&mut frame, &request().to_json_string()).unwrap();
        program.write_all(&frame, Some(DEADLINE)).unwrap();
    }

    /// An answer that does not fit into the pipe at once.
    fn long_answer() -> PickerResponse {
        let paths = (0..200).map(|number| PathBuf::from(format!(r"D:\Work\file {number}.txt")));
        PickerResponse::Accepted {
            paths: paths.collect(),
            file_type_index: 1,
        }
    }

    #[test]
    fn a_dialog_hears_once_that_its_program_was_closed() {
        within_deadline(|| {
            let (program, caller) = program();
            ask(&program);
            let answered = ipc::answer(&caller, |_, reply| {
                let (sender, gone) = mpsc::channel();
                let watch = caller.watch(move || sender.send(()).unwrap()).unwrap();
                drop(program);
                gone.recv_timeout(DEADLINE).unwrap();
                drop(watch);
                assert!(gone.recv().is_err());
                reply(PickerResponse::Cancelled)
            });
            // Nobody wants the answer any more. That is not a failure.
            answered.unwrap();
        });
    }

    #[test]
    fn the_program_gets_the_whole_answer_and_nothing_is_reported() {
        within_deadline(|| {
            let (program, caller) = program();
            ask(&program);
            let reader = std::thread::spawn(move || {
                let mut program = Program(program);
                let mut ready = [0];
                program.read_exact(&mut ready).unwrap();
                assert_eq!(ready, [PICKER_READY]);
                ipc::read_frame(&mut program, MAX_FRAME).unwrap()
            });
            let (sender, gone) = mpsc::channel();
            ipc::answer(&caller, |_, reply| {
                let watch = caller.watch(move || sender.send(()).unwrap()).unwrap();
                drop(watch);
                reply(long_answer())
            })
            .unwrap();
            let answer = reader.join().unwrap();
            assert!(answer.len() > PIPE_BUFFER as usize);
            assert_eq!(
                PickerResponse::from_json_str(&answer).unwrap(),
                long_answer()
            );
            assert!(gone.recv().is_err());
        });
    }

    #[test]
    fn no_thread_and_no_handle_is_left_behind() {
        within_deadline(|| {
            for is_closed_early in [false, true].repeat(20) {
                let (program, caller) = program();
                let watch = caller.watch(|| {}).unwrap();
                let stop = Arc::downgrade(&watch.stop);
                if is_closed_early {
                    drop(program);
                }
                drop(watch);
                assert!(stop.upgrade().is_none());
                assert_eq!(Arc::strong_count(&caller.pipe), 1);
            }
        });
    }

    #[test]
    fn other_failures_of_the_pipe_are_still_failures() {
        within_deadline(|| {
            let (program, caller) = program();
            program.write_all(&[0; 4], Some(DEADLINE)).unwrap();
            assert!(ipc::answer(&caller, |_, _| unreachable!()).is_err());
        });
    }
}
