use super::*;
use std::os::windows::ffi::OsStringExt;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_NORMAL, WIN32_FIND_DATAW};

#[implement(IFileSystemBindData)]
struct BindData(Cell<WIN32_FIND_DATAW>, Live);
impl IFileSystemBindData_Impl for BindData_Impl {
    fn SetFindData(&self, p: *const WIN32_FIND_DATAW) -> Result<()> {
        if p.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: shell supplies a readable find-data structure for the call.
        self.0.set(unsafe { *p });
        Ok(())
    }
    fn GetFindData(&self, p: *mut WIN32_FIND_DATAW) -> Result<()> {
        if p.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: non-null COM output receives one initialized find-data value.
        unsafe { p.write(self.0.get()) };
        Ok(())
    }
}
pub(super) fn item(path: &Path, save: bool) -> Result<IShellItem> {
    let name = HSTRING::from(path.as_os_str());
    if !path.is_absolute() || name.as_wide().contains(&0) {
        return Err(E_INVALIDARG.into());
    }
    let missing = save && !path.exists();
    // SAFETY: the context retains bind data until parsing finishes on this STA.
    unsafe {
        let ctx = if missing {
            let data: IFileSystemBindData = BindData(
                Cell::new(WIN32_FIND_DATAW {
                    dwFileAttributes: FILE_ATTRIBUTE_NORMAL.0,
                    ..Default::default()
                }),
                Live::new(),
            )
            .into();
            let ctx = CreateBindCtx(0)?;
            ctx.RegisterObjectParam(STR_FILE_SYS_BIND_DATA, &data)?;
            Some(ctx)
        } else {
            None
        };
        SHCreateItemFromParsingName(&name, ctx.as_ref())
    }
}
pub(super) unsafe fn take_string(text: PWSTR) -> OsString {
    if text.is_null() {
        return OsString::new();
    }
    // SAFETY: caller transfers a shell-allocated, terminated string. Copy before freeing.
    unsafe {
        let s = OsString::from_wide(text.as_wide());
        CoTaskMemFree(Some(text.0.cast()));
        s
    }
}
pub(super) fn path(item: &IShellItem) -> Result<PathBuf> {
    // SAFETY: STA shell output is a task-allocated terminated path.
    unsafe { Ok(take_string(item.GetDisplayName(SIGDN_FILESYSPATH)?).into()) }
}
struct Lists(Vec<*const Common::ITEMIDLIST>);
impl Drop for Lists {
    fn drop(&mut self) {
        for &pidl in &self.0 {
            // SAFETY: every non-null list returned by ILCreateFromPathW is owned once.
            unsafe { ILFree(Some(pidl)) }
        }
    }
}
pub(super) fn array(paths: &[PathBuf]) -> Result<IShellItemArray> {
    let mut lists = Lists(Vec::new());
    for path in paths {
        // SAFETY: terminated path is valid through creation; guard owns the result.
        let pidl = unsafe { ILCreateFromPathW(&HSTRING::from(path.as_os_str())) };
        if pidl.is_null() {
            return Err(E_FAIL.into());
        }
        lists.0.push(pidl);
    }
    // SAFETY: the shell copies the PIDLs before Lists drops.
    unsafe { SHCreateShellItemArrayFromIDLists(&lists.0) }
}
