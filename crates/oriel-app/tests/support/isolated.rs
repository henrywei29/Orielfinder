use std::{os::windows::io::AsRawHandle, path::PathBuf, process::Child};
use windows::{
    core::PWSTR,
    Win32::{
        Foundation::HANDLE,
        System::Threading::{QueryFullProcessImageNameW, PROCESS_NAME_FORMAT},
    },
};

pub fn root(default: PathBuf) -> PathBuf {
    std::env::var_os("ORIEL_TEST_ROOT")
        .map(PathBuf::from)
        .unwrap_or(default)
}

pub fn kill_dev(child: &mut Child) -> std::io::Result<()> {
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    // SAFETY: borrowed child handle and writable buffer of len UTF-16 code units.
    unsafe {
        QueryFullProcessImageNameW(
            HANDLE(child.as_raw_handle()),
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )?;
    }
    let actual = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
    if actual.canonicalize()?
        != PathBuf::from(env!("CARGO_BIN_EXE_OrielFolderDev")).canonicalize()?
    {
        return Err(std::io::Error::other("unexpected child image"));
    }
    child.kill()
}
