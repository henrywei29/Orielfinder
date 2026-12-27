//! Opens OrielFolder's own open dialog the way it does for other programs.
use crate::support::Fixture;
use oriel_core::{
    file_dialog::{PickerMode, PickerRequest, PickerResponse, PICKER_READY},
    identity::CURRENT,
};
use std::{
    fs::File,
    io::{Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle},
    path::Path,
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, WPARAM},
        Storage::FileSystem::PIPE_ACCESS_DUPLEX,
        System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS},
        UI::WindowsAndMessaging::{
            FindWindowExW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
        },
    },
};

pub struct Picker {
    process: Child,
    pipe: File,
    pub hwnd: HWND,
}

impl Picker {
    pub fn open(fixture: &Fixture, folder: &Path) -> Self {
        let name = format!(r"\\.\pipe\oriel-test-picker-{}", std::process::id());
        let mut pipe = listen(&name);
        let process = Command::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
            .env("LOCALAPPDATA", &fixture.root)
            .env("USERPROFILE", &fixture.root)
            .args(["--file-dialog-picker", &name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // SAFETY: a live pipe without overlapped calls. An error only means
        // that the dialog was faster and is connected already.
        let _ = unsafe { ConnectNamedPipe(HANDLE(pipe.as_raw_handle()), None) };
        let mut ready = [0];
        pipe.read_exact(&mut ready).unwrap();
        assert_eq!(ready, [PICKER_READY]);
        send_frame(&mut pipe, &open_file_in(folder).to_json_string());
        let hwnd = wait_for_window(process.id());
        Self {
            process,
            pipe,
            hwnd,
        }
    }

    pub fn cancel(mut self) {
        // SAFETY: an integer-only message to this test's own dialog.
        unsafe { PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
        let answer = PickerResponse::from_json_str(&read_frame(&mut self.pipe)).unwrap();
        assert_eq!(answer, PickerResponse::Cancelled);
        assert!(self.process.wait().unwrap().success());
    }
}

impl Drop for Picker {
    fn drop(&mut self) {
        // Still running only if the test failed. This is its own child process.
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn listen(name: &str) -> File {
    const ONE_CLIENT: u32 = 1;
    const BUFFER: u32 = 4096;
    // SAFETY: the new handle gets its only owner here.
    unsafe {
        let pipe = CreateNamedPipeW(
            &HSTRING::from(name),
            PIPE_ACCESS_DUPLEX,
            PIPE_REJECT_REMOTE_CLIENTS,
            ONE_CLIENT,
            BUFFER,
            BUFFER,
            0,
            None,
        );
        assert!(!pipe.is_invalid());
        File::from_raw_handle(pipe.0)
    }
}

fn open_file_in(folder: &Path) -> PickerRequest {
    PickerRequest {
        mode: PickerMode::OpenSingle,
        options: 0,
        title: None,
        ok_label: None,
        file_name_label: None,
        initial_folder: Some(folder.into()),
        initial_file_name: String::new(),
        default_ext: None,
        file_types: Vec::new(),
        file_type_index: 1,
        owner_hwnd: 0,
    }
}

fn send_frame(pipe: &mut File, text: &str) {
    pipe.write_all(&(text.len() as u32).to_le_bytes()).unwrap();
    pipe.write_all(text.as_bytes()).unwrap();
}

fn read_frame(pipe: &mut File) -> String {
    let mut length = [0; 4];
    pipe.read_exact(&mut length).unwrap();
    let mut text = vec![0; u32::from_le_bytes(length) as usize];
    pipe.read_exact(&mut text).unwrap();
    String::from_utf8(text).unwrap()
}

fn wait_for_window(process: u32) -> HWND {
    let class = HSTRING::from(format!("{}.FilePicker", CURRENT.window_class));
    let until = Instant::now() + Duration::from_secs(10);
    let mut hwnd = HWND::default();
    loop {
        // SAFETY: read-only queries of top-level windows.
        unsafe {
            hwnd = FindWindowExW(None, hwnd, &class, None).unwrap_or_default();
            let mut owner = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            if owner == process && IsWindowVisible(hwnd).as_bool() {
                return hwnd;
            }
        }
        assert!(Instant::now() < until, "the dialog did not open");
        if hwnd.is_invalid() {
            sleep(Duration::from_millis(20));
        }
    }
}
