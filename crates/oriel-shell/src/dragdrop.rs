//! OLE drag-drop (M4.6, prd decision 8).
//!
//! **Source**: [`do_drag`] = `SHDoDragDrop` with the Shell data object of the
//! selection (system drag image with stacked icons + count), effects COPY | MOVE | LINK.
//!
//! **Target**: [`register`] puts an `IDropTarget` on the window. Every callback runs on
//! the registering (UI) thread; it reads the file list (`CF_HDROP`, else the Shell ID
//! list's file-system paths, or newline-separated absolute text paths for a Shelf-aware target), asks the UI's
//! [`DropHandler`] for the effect and a **drop description** (`CFSTR_DROPDESCRIPTION`,
//! "移动到 %1"…), and forwards everything to `IDropTargetHelper`, so the system drag
//! image is drawn over our window. Nothing borrowed crosses into the handler; it gets
//! plain paths, a screen point, the modifier keys and the source's allowed effects.
//!
//! **Data-loss rule** (rewrite-target-architecture §OLE drag-drop): we never report
//! `DROPEFFECT_MOVE`. A move we perform ourselves follows the Shell's documented
//! *optimized move* protocol ("Handling Shell Data Transfer Scenarios", learn.microsoft.com
//! /windows/win32/shell/datascenarios, §Handling Optimized Move Operations): the target
//! returns an effect other than `DROPEFFECT_MOVE` from `IDropTarget::Drop` (here
//! `DROPEFFECT_NONE`) and sets `CFSTR_PERFORMEDDROPEFFECT` = `DROPEFFECT_NONE` on the data
//! object — "the reliable way to indicate that an optimized move has taken place" — so
//! the source never deletes the originals. `CFSTR_LOGICALPERFORMEDDROPEFFECT` =
//! `DROPEFFECT_MOVE` tells the source what logically happened. See [`drop_report`].
mod browser;

pub use browser::{start_browser_drag, BROWSER_DRAG_TIMEOUT};

use crate::clipboard::{
    data_object, etc, format, hdrop_paths, hglobal_with, set_dword, DROPEFFECT_COPY,
    DROPEFFECT_LINK, DROPEFFECT_MOVE,
};
use std::{
    cell::RefCell,
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use windows::{
    core::{implement, PCWSTR},
    Win32::{
        Foundation::{HWND, POINT, POINTL},
        Storage::FileSystem::{GetVolumeInformationW, GetVolumePathNameW},
        System::{
            Com::{
                CoCreateInstance, CoTaskMemFree, IDataObject, CLSCTX_INPROC_SERVER, STGMEDIUM,
                STGMEDIUM_0, TYMED_HGLOBAL,
            },
            Ole::{
                IDropSource, IDropTarget, IDropTarget_Impl, RegisterDragDrop, RevokeDragDrop,
                DROPEFFECT,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::Shell::{
            CLSID_DragDropHelper, IDropTargetHelper, IShellItemArray,
            SHCreateShellItemArrayFromDataObject, SHDoDragDrop, CFSTR_DROPDESCRIPTION,
            CFSTR_LOGICALPERFORMEDDROPEFFECT, CFSTR_PERFORMEDDROPEFFECT, CFSTR_PREFERREDDROPEFFECT,
            DROPDESCRIPTION, DROPIMAGETYPE, DROPIMAGE_COPY, DROPIMAGE_INVALID, DROPIMAGE_LINK,
            DROPIMAGE_MOVE, DROPIMAGE_NONE, DROPIMAGE_WARNING, SIGDN_FILESYSPATH,
        },
    },
};

pub const DROPEFFECT_NONE: u32 = 0;
/// Every effect our drag source allows.
pub const SOURCE_EFFECTS: u32 = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
const DOWNLOAD_EFFECTS: u32 = DROPEFFECT_COPY;

static SOURCE_ACTIVE: AtomicBool = AtomicBool::new(false);

struct ActiveDrag<'a>(&'a AtomicBool);

impl<'a> ActiveDrag<'a> {
    fn claim(active: &'a AtomicBool) -> Option<Self> {
        active
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()?;
        Some(Self(active))
    }
}

impl Drop for ActiveDrag<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Modifier keys of a drag (`grfKeyState` of the OLE callbacks).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}
impl Keys {
    /// `MK_CONTROL` 8, `MK_SHIFT` 4, `MK_ALT` 32.
    pub fn from_state(state: u32) -> Self {
        Self {
            ctrl: state & 8 != 0,
            shift: state & 4 != 0,
            alt: state & 32 != 0,
        }
    }
}

/// The effect of a drop (06 §默认效果与修饰键, prd decision 8; fixes 91 §06 #13):
/// Alt → LINK, Shift → MOVE, Ctrl → COPY (priority Alt > Shift > Ctrl); no modifier →
/// MOVE when the target is on the first source's volume, else COPY — for internal and
/// external sources alike. Always within the source's `allowed` effects: a forced
/// effect the source does not allow gives NONE; the default falls back to another
/// allowed effect (COPY, MOVE, LINK).
pub fn resolve_effect(keys: Keys, same_volume: bool, allowed: u32) -> u32 {
    let forced = if keys.alt {
        Some(DROPEFFECT_LINK)
    } else if keys.shift {
        Some(DROPEFFECT_MOVE)
    } else if keys.ctrl {
        Some(DROPEFFECT_COPY)
    } else {
        None
    };
    if let Some(effect) = forced {
        return if allowed & effect != 0 {
            effect
        } else {
            DROPEFFECT_NONE
        };
    }
    let primary = if same_volume {
        DROPEFFECT_MOVE
    } else {
        DROPEFFECT_COPY
    };
    [primary, DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_LINK]
        .into_iter()
        .find(|e| allowed & e != 0)
        .unwrap_or(DROPEFFECT_NONE)
}

/// What `IDropTarget::Drop` reports to the source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DropReport {
    /// `*pdwEffect` returned from `Drop` (`DoDragDrop`'s result at the source).
    pub returned: u32,
    /// `CFSTR_PERFORMEDDROPEFFECT` (None = not set).
    pub performed: Option<u32>,
    /// `CFSTR_LOGICALPERFORMEDDROPEFFECT` (None = not set).
    pub logical: Option<u32>,
}
/// The report for a drop whose operation the app performs itself (`performing`)
/// with `effect`. A MOVE is always reported as an **optimized move** (returned NONE,
/// performed NONE, logical MOVE): the source must never delete anything, because we
/// move (and a conflict answered "skip" / a cancel leaves originals in place). A
/// `MOVE` is never returned and never set as performed effect.
pub fn drop_report(effect: u32, performing: bool) -> DropReport {
    let none = DropReport {
        returned: DROPEFFECT_NONE,
        performed: None,
        logical: None,
    };
    if !performing {
        return none;
    }
    match effect {
        DROPEFFECT_MOVE => DropReport {
            returned: DROPEFFECT_NONE,
            performed: Some(DROPEFFECT_NONE),
            logical: Some(DROPEFFECT_MOVE),
        },
        DROPEFFECT_COPY | DROPEFFECT_LINK => DropReport {
            returned: effect,
            performed: Some(effect),
            logical: Some(effect),
        },
        _ => none,
    }
}

/// Stock image of a drop description (`DROPIMAGETYPE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Image {
    /// `DROPIMAGE_INVALID`: no description (the cursor decides; used to clear).
    Invalid,
    /// `DROPIMAGE_NONE`: the "no drop" image with our text.
    None,
    Copy,
    Move,
    Link,
    Warning,
}
impl Image {
    fn native(self) -> DROPIMAGETYPE {
        match self {
            Image::Invalid => DROPIMAGE_INVALID,
            Image::None => DROPIMAGE_NONE,
            Image::Copy => DROPIMAGE_COPY,
            Image::Move => DROPIMAGE_MOVE,
            Image::Link => DROPIMAGE_LINK,
            Image::Warning => DROPIMAGE_WARNING,
        }
    }
    /// The image for an effect (NONE → the "no drop" image).
    pub fn for_effect(effect: u32) -> Self {
        match effect {
            DROPEFFECT_MOVE => Image::Move,
            DROPEFFECT_COPY => Image::Copy,
            DROPEFFECT_LINK => Image::Link,
            _ => Image::None,
        }
    }
}
/// A drop description: `message` may contain `%1`, replaced by `insert` (highlighted).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Description {
    pub image: Image,
    pub message: String,
    pub insert: String,
}
impl Description {
    pub fn cleared() -> Self {
        Self {
            image: Image::Invalid,
            message: String::new(),
            insert: String::new(),
        }
    }
    /// The `DROPDESCRIPTION` bytes (strings truncated to `MAX_PATH - 1` units).
    pub fn to_bytes(&self) -> Vec<u8> {
        let text = |src: &str| {
            let mut out = [0u16; 260];
            for (slot, unit) in out.iter_mut().zip(src.encode_utf16().take(259)) {
                *slot = unit;
            }
            out
        };
        // Packed struct: built by value (no references to its fields).
        let d = DROPDESCRIPTION {
            r#type: self.image.native(),
            szMessage: text(&self.message),
            szInsert: text(&self.insert),
        };
        // SAFETY: DROPDESCRIPTION is plain old data (an i32 + two u16 arrays).
        unsafe {
            std::slice::from_raw_parts(
                (&d as *const DROPDESCRIPTION).cast::<u8>(),
                std::mem::size_of::<DROPDESCRIPTION>(),
            )
        }
        .to_vec()
    }
}
/// The handler's answer for `DragEnter` / `DragOver`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feedback {
    pub effect: u32,
    pub description: Description,
}
impl Feedback {
    pub fn refused() -> Self {
        Self {
            effect: DROPEFFECT_NONE,
            description: Description::cleared(),
        }
    }
}

/// The UI side of the drop target. Called on the UI thread from the OLE callbacks;
/// implementations must not pump messages or call back into OLE drag-drop. Points are
/// screen pixels.
pub trait DropHandler {
    fn source_link(&self, _text: String) -> bool {
        false
    }
    fn source_formats(&self, _shelf: bool, text_only: bool) -> bool {
        !text_only
    }
    fn enter(&self, paths: &[PathBuf], point: [i32; 2], keys: Keys, allowed: u32) -> Feedback;
    fn over(&self, point: [i32; 2], keys: Keys, allowed: u32) -> Feedback;
    fn leave(&self);
    /// Starts (posts) the operation and returns its effect, or NONE when refused.
    fn drop_files(&self, paths: &[PathBuf], point: [i32; 2], keys: Keys, allowed: u32) -> u32;
}

/// The files a data object carries: `CF_HDROP`, else the Shell ID list's items when
/// every one has a file-system path. Text-only (or virtual-only) data → empty.
pub fn drop_paths(data: &IDataObject) -> Vec<PathBuf> {
    let paths = hdrop_paths(data);
    if !paths.is_empty() {
        return paths;
    }
    // SAFETY: the item array is created from the live data object on this thread;
    // every display name is copied and freed with CoTaskMemFree.
    unsafe {
        let Ok(items) = SHCreateShellItemArrayFromDataObject::<_, IShellItemArray>(data) else {
            return vec![];
        };
        let count = items.GetCount().unwrap_or(0);
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count {
            let Ok(item) = items.GetItemAt(i) else {
                return vec![];
            };
            let Ok(name) = item.GetDisplayName(SIGDN_FILESYSPATH) else {
                return vec![];
            };
            let wide = name.as_wide().to_vec();
            CoTaskMemFree(Some(name.0 as *const _));
            if wide.is_empty() {
                return vec![];
            }
            out.push(PathBuf::from(OsString::from_wide(&wide)));
        }
        out
    }
}

/// Volume serial of the volume holding `path` (`GetVolumePathNameW` + serial, the
/// file engine's "same volume" identity, prd decision 1). None when unknown.
pub fn volume_serial(path: &Path) -> Option<u32> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut root = vec![0u16; 1024];
    let mut serial = 0u32;
    // SAFETY: NUL-terminated input, writable output buffers that outlive the calls.
    unsafe {
        GetVolumePathNameW(PCWSTR(wide.as_ptr()), &mut root).ok()?;
        GetVolumeInformationW(
            PCWSTR(root.as_ptr()),
            None,
            Some(&mut serial),
            None,
            None,
            None,
        )
        .ok()?;
    }
    Some(serial)
}

/// Starts a drag of `paths` from `hwnd` (UI thread, OLE initialised). Runs the OLE
/// modal loop (it dispatches our window's messages) and returns the effect the target
/// reported. The caller holds no state borrow across this call.
pub fn do_drag(hwnd: isize, paths: &[PathBuf]) -> windows::core::Result<u32> {
    let Some(_active) = ActiveDrag::claim(&SOURCE_ACTIVE) else {
        return Ok(DROPEFFECT_NONE);
    };
    drag_data(hwnd, &data_object(paths)?, SOURCE_EFFECTS, None)
}

/// Runs a copy-only drag from the app's own download panel, on its OLE UI thread.
pub fn do_download_drag(hwnd: isize, path: &Path) -> windows::core::Result<u32> {
    let Some(_active) = ActiveDrag::claim(&SOURCE_ACTIVE) else {
        return Ok(DROPEFFECT_NONE);
    };
    if !path.is_file() {
        return Ok(DROPEFFECT_NONE);
    }
    drag_download_data(hwnd, &download_data(path)?, None)
}

fn download_data(path: &Path) -> windows::core::Result<IDataObject> {
    let data = data_object(&[path.to_path_buf()])?;
    set_dword(&data, CFSTR_PREFERREDDROPEFFECT, DOWNLOAD_EFFECTS)?;
    Ok(data)
}

fn drag_download_data(
    hwnd: isize,
    data: &IDataObject,
    source: Option<&IDropSource>,
) -> windows::core::Result<u32> {
    drag_data(hwnd, data, DOWNLOAD_EFFECTS, source)
}

pub fn do_archive_drag(
    hwnd: isize,
    paths: Vec<PathBuf>,
    stage: impl FnOnce() -> windows::core::Result<Vec<PathBuf>> + Send + 'static,
) -> windows::core::Result<u32> {
    let Some(_active) = ActiveDrag::claim(&SOURCE_ACTIVE) else {
        return Ok(DROPEFFECT_NONE);
    };
    drag_data(
        hwnd,
        &crate::clipboard::archive::object(paths, stage),
        DROPEFFECT_COPY,
        None,
    )
}

const SHELF_SOURCE: PCWSTR = windows::core::w!("OrielFolder.ShelfSource");
fn shelf_data_object(paths: &[PathBuf]) -> windows::core::Result<IDataObject> {
    let data = data_object(paths)?;
    set_dword(&data, SHELF_SOURCE, 1)?;
    let text = paths
        .iter()
        .map(|p| p.to_string_lossy())
        .collect::<Vec<_>>()
        .join("\r\n");
    let bytes = text
        .encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    crate::clipboard::set_bytes(&data, windows::Win32::System::Ole::CF_UNICODETEXT.0, &bytes)?;
    Ok(data)
}

/// Runs the modal Shell loop with the caller's App borrow released.
pub fn drag_shelf(hwnd: isize, paths: &[PathBuf]) -> windows::core::Result<u32> {
    let Some(_active) = ActiveDrag::claim(&SOURCE_ACTIVE) else {
        return Ok(DROPEFFECT_NONE);
    };
    let data = shelf_data_object(paths)?;
    let effect = drag_data(hwnd, &data, DROPEFFECT_COPY | DROPEFFECT_MOVE, None)?;
    Ok(shelf_effect(&data, effect))
}

fn shelf_effect(data: &IDataObject, effect: u32) -> u32 {
    if effect == DROPEFFECT_MOVE
        || [CFSTR_LOGICALPERFORMEDDROPEFFECT, CFSTR_PERFORMEDDROPEFFECT]
            .iter()
            .any(|name| dword_of(data, *name) == Some(DROPEFFECT_MOVE))
    {
        DROPEFFECT_MOVE
    } else {
        effect
    }
}
fn drag_data(
    hwnd: isize,
    data: &IDataObject,
    effects: u32,
    source: Option<&IDropSource>,
) -> windows::core::Result<u32> {
    // SAFETY: on an OLE STA; hwnd is null or our live window on this thread.
    // Both COM interfaces stay alive through the call.
    let effect = unsafe { SHDoDragDrop(HWND(hwnd as *mut _), data, source, DROPEFFECT(effects)) }?;
    Ok(effect.0)
}

#[derive(Default)]
struct State {
    data: Option<IDataObject>,
    helper: Option<IDropTargetHelper>,
    helper_failed: bool,
    /// DragEnter found files (else every callback refuses without asking the UI).
    files: bool,
    /// The description currently set on `data` (None = never set).
    described: Option<Description>,
}

#[implement(IDropTarget)]
struct Target {
    hwnd: HWND,
    handler: Box<dyn DropHandler>,
    state: RefCell<State>,
}
impl Target {
    fn helper(&self) -> Option<IDropTargetHelper> {
        let mut s = self.state.try_borrow_mut().ok()?;
        if s.helper.is_none() && !s.helper_failed {
            // SAFETY: in-proc Shell helper created on the target's STA (UI thread).
            match unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) } {
                Ok(h) => s.helper = Some(h),
                Err(_) => s.helper_failed = true,
            }
        }
        s.helper.clone()
    }
    /// Sets the drop description when it changed (never on refused-format data).
    fn describe(&self, data: Option<&IDataObject>, description: &Description) {
        let Some(data) = data else { return };
        let changed = self
            .state
            .try_borrow()
            .map(|s| s.described.as_ref() != Some(description))
            .unwrap_or(false);
        if !changed {
            return;
        }
        if set_description(data, description).is_ok() {
            if let Ok(mut s) = self.state.try_borrow_mut() {
                s.described = Some(description.clone());
            }
        }
    }
    fn clear_description(&self) {
        let (data, described) = match self.state.try_borrow() {
            Ok(s) => (s.data.clone(), s.described.is_some()),
            Err(_) => return,
        };
        if let (Some(data), true) = (data, described) {
            let _ = set_description(&data, &Description::cleared());
        }
    }
    fn reset(&self) {
        if let Ok(mut s) = self.state.try_borrow_mut() {
            s.data = None;
            s.files = false;
            s.described = None;
        }
    }
}
fn set_description(data: &IDataObject, d: &Description) -> windows::core::Result<()> {
    let h = hglobal_with(&d.to_bytes())?;
    let medium = STGMEDIUM {
        tymed: TYMED_HGLOBAL.0 as u32,
        u: STGMEDIUM_0 { hGlobal: h },
        pUnkForRelease: std::mem::ManuallyDrop::new(None),
    };
    // SAFETY: fRelease = TRUE hands the HGLOBAL to the data object.
    unsafe {
        data.SetData(
            &etc(format(CFSTR_DROPDESCRIPTION), TYMED_HGLOBAL, -1),
            &medium,
            true,
        )
    }
}
fn source_paths(
    data: Option<&IDataObject>,
    accept_link: impl FnOnce(String) -> bool,
) -> (Vec<PathBuf>, bool, bool) {
    let Some(data) = data else {
        return (vec![], false, false);
    };
    if let Some(paths) = crate::clipboard::archive::internal(data) {
        return (paths, false, false);
    }
    let paths = drop_paths(data);
    if !paths.is_empty() {
        return (paths, false, false);
    }
    let Some(text) = crate::clipboard::unicode_text(data) else {
        return (vec![], false, false);
    };
    if crate::clipboard::link_text(&text) {
        return (vec![], true, accept_link(text));
    }
    let paths = text
        .lines()
        .map(|s| PathBuf::from(s.trim().trim_matches('"')))
        .filter(|p| p.is_absolute())
        .collect();
    (paths, true, false)
}
fn allowed_of(effect: *mut DROPEFFECT) -> u32 {
    // SAFETY: OLE passes a valid in/out DWORD pointer (null-checked).
    unsafe { effect.as_ref() }.map_or(0, |e| e.0)
}
fn write_effect(effect: *mut DROPEFFECT, value: u32) {
    // SAFETY: OLE's valid in/out DWORD pointer (null-checked).
    if let Some(e) = unsafe { effect.as_mut() } {
        *e = DROPEFFECT(value);
    }
}

#[allow(non_snake_case)] // COM method names.
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        pdataobj: Option<&IDataObject>,
        grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let allowed = allowed_of(pdweffect);
        let data = pdataobj.cloned();
        let (mut paths, text_only, link) =
            source_paths(data.as_ref(), |text| self.handler.source_link(text));
        if !self.handler.source_formats(
            data.as_ref()
                .is_some_and(|d| dword_of(d, SHELF_SOURCE) == Some(1)),
            text_only,
        ) {
            paths.clear();
        }
        if let Ok(mut s) = self.state.try_borrow_mut() {
            s.data = data.clone();
            s.files = link || !paths.is_empty();
            s.described = None;
        }
        let point = [pt.x, pt.y];
        let feedback = if paths.is_empty() && !link {
            Feedback::refused()
        } else {
            self.handler
                .enter(&paths, point, Keys::from_state(grfkeystate.0), allowed)
        };
        let effect = feedback.effect & allowed;
        if !paths.is_empty() {
            self.describe(data.as_ref(), &feedback.description);
        }
        write_effect(pdweffect, effect);
        if let (Some(helper), Some(data)) = (self.helper(), data.as_ref()) {
            // SAFETY: helper and data object are live; the point is a stack value.
            let _ = unsafe {
                helper.DragEnter(
                    self.hwnd,
                    data,
                    &POINT { x: pt.x, y: pt.y },
                    DROPEFFECT(effect),
                )
            };
        }
        Ok(())
    }
    fn DragOver(
        &self,
        grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let allowed = allowed_of(pdweffect);
        let (data, files) = self
            .state
            .try_borrow()
            .map(|s| (s.data.clone(), s.files))
            .unwrap_or((None, false));
        let feedback = if files {
            self.handler
                .over([pt.x, pt.y], Keys::from_state(grfkeystate.0), allowed)
        } else {
            Feedback::refused()
        };
        let effect = feedback.effect & allowed;
        if files {
            self.describe(data.as_ref(), &feedback.description);
        }
        write_effect(pdweffect, effect);
        if let Some(helper) = self.helper() {
            // SAFETY: live helper; stack point.
            let _ = unsafe { helper.DragOver(&POINT { x: pt.x, y: pt.y }, DROPEFFECT(effect)) };
        }
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        self.handler.leave();
        self.clear_description();
        if let Some(helper) = self.helper() {
            // SAFETY: live helper.
            let _ = unsafe { helper.DragLeave() };
        }
        self.reset();
        Ok(())
    }
    fn Drop(
        &self,
        pdataobj: Option<&IDataObject>,
        grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let allowed = allowed_of(pdweffect);
        let data = pdataobj
            .cloned()
            .or_else(|| self.state.try_borrow().ok().and_then(|s| s.data.clone()));
        // Read the paths synchronously; the handler only posts the work.
        let (mut paths, text_only, link) =
            source_paths(data.as_ref(), |text| self.handler.source_link(text));
        if !self.handler.source_formats(
            data.as_ref()
                .is_some_and(|d| dword_of(d, SHELF_SOURCE) == Some(1)),
            text_only,
        ) {
            paths.clear();
        }
        let effect = if paths.is_empty() && !link {
            DROPEFFECT_NONE
        } else {
            self.handler.drop_files(
                &paths,
                [pt.x, pt.y],
                Keys::from_state(grfkeystate.0),
                allowed,
            ) & allowed
        };
        let report = drop_report(effect, effect != DROPEFFECT_NONE);
        self.clear_description();
        if let Some(data) = &data {
            if let Some(v) = report.performed {
                let _ = set_dword(data, CFSTR_PERFORMEDDROPEFFECT, v);
            }
            if let Some(v) = report.logical {
                let _ = set_dword(data, CFSTR_LOGICALPERFORMEDDROPEFFECT, v);
            }
        }
        write_effect(pdweffect, report.returned);
        if let (Some(helper), Some(data)) = (self.helper(), data.as_ref()) {
            // SAFETY: live helper and data object; stack point. The helper gets the
            // visual effect (the drag image's drop animation), the source `returned`.
            let _ = unsafe { helper.Drop(data, &POINT { x: pt.x, y: pt.y }, DROPEFFECT(effect)) };
        }
        self.reset();
        Ok(())
    }
}
/// Creates the drop target object without registering it (tests drive it directly).
pub fn drop_target(hwnd: isize, handler: Box<dyn DropHandler>) -> IDropTarget {
    Target {
        hwnd: HWND(hwnd as *mut _),
        handler,
        state: RefCell::new(State::default()),
    }
    .into()
}

/// Programmatic OLE calls on a drop target with the Shell data object of `paths`
/// (tests and the Dev smoke; no input, no cursor). UI thread with OLE initialised.
pub struct Simulation {
    data: IDataObject,
}
impl Simulation {
    pub fn archive(paths: &[PathBuf]) -> Self {
        Self {
            data: crate::clipboard::archive::object(paths.to_vec(), || {
                Err(windows::Win32::Foundation::E_UNEXPECTED.into())
            }),
        }
    }
    pub fn new(paths: &[PathBuf]) -> windows::core::Result<Self> {
        Ok(Self {
            data: data_object(paths)?,
        })
    }
    pub fn enter(
        &self,
        target: &IDropTarget,
        screen: [i32; 2],
        keys: u32,
        allowed: u32,
    ) -> windows::core::Result<u32> {
        let mut effect = DROPEFFECT(allowed);
        // SAFETY: live target and data object on the calling STA thread.
        unsafe {
            target.DragEnter(
                &self.data,
                MODIFIERKEYS_FLAGS(keys),
                POINTL {
                    x: screen[0],
                    y: screen[1],
                },
                &mut effect,
            )?
        };
        Ok(effect.0)
    }
    pub fn over(
        &self,
        target: &IDropTarget,
        screen: [i32; 2],
        keys: u32,
        allowed: u32,
    ) -> windows::core::Result<u32> {
        let mut effect = DROPEFFECT(allowed);
        // SAFETY: live target on the calling STA thread.
        unsafe {
            target.DragOver(
                MODIFIERKEYS_FLAGS(keys),
                POINTL {
                    x: screen[0],
                    y: screen[1],
                },
                &mut effect,
            )?
        };
        Ok(effect.0)
    }
    pub fn leave(&self, target: &IDropTarget) -> windows::core::Result<()> {
        // SAFETY: live target on the calling STA thread.
        unsafe { target.DragLeave() }
    }
    pub fn drop(
        &self,
        target: &IDropTarget,
        screen: [i32; 2],
        keys: u32,
        allowed: u32,
    ) -> windows::core::Result<u32> {
        let mut effect = DROPEFFECT(allowed);
        // SAFETY: live target and data object on the calling STA thread.
        unsafe {
            target.Drop(
                &self.data,
                MODIFIERKEYS_FLAGS(keys),
                POINTL {
                    x: screen[0],
                    y: screen[1],
                },
                &mut effect,
            )?
        };
        Ok(effect.0)
    }
    /// `CFSTR_PERFORMEDDROPEFFECT` / `CFSTR_LOGICALPERFORMEDDROPEFFECT` set by the target.
    pub fn reported(&self) -> (Option<u32>, Option<u32>) {
        (
            dword_of(&self.data, CFSTR_PERFORMEDDROPEFFECT),
            dword_of(&self.data, CFSTR_LOGICALPERFORMEDDROPEFFECT),
        )
    }
}
fn dword_of(data: &IDataObject, name: PCWSTR) -> Option<u32> {
    // SAFETY: HGLOBAL medium read while locked and released once.
    unsafe {
        let mut m = data.GetData(&etc(format(name), TYMED_HGLOBAL, -1)).ok()?;
        let h = m.u.hGlobal;
        let p = windows::Win32::System::Memory::GlobalLock(h);
        let v = (windows::Win32::System::Memory::GlobalSize(h) >= 4 && !p.is_null())
            .then(|| p.cast::<u32>().read_unaligned());
        let _ = windows::Win32::System::Memory::GlobalUnlock(h);
        windows::Win32::System::Ole::ReleaseStgMedium(&mut m);
        v
    }
}

/// The registered drop target of a window; [`Registration::revoke`] in `WM_DESTROY`.
pub struct Registration {
    hwnd: isize,
    target: Option<IDropTarget>,
}
impl Registration {
    /// The live target (Dev smoke drives it with programmatic calls).
    pub fn target(&self) -> Option<IDropTarget> {
        self.target.clone()
    }
    /// `RevokeDragDrop`; the object is released afterwards (before `OleUninitialize`).
    pub fn revoke(&mut self) {
        if self.target.take().is_some() {
            // SAFETY: the window registered by `register`, on its UI thread.
            let _ = unsafe { RevokeDragDrop(HWND(self.hwnd as *mut _)) };
        }
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        self.revoke();
    }
}
/// `RegisterDragDrop` on `hwnd` (UI thread after `OleInitialize`).
pub fn register(hwnd: isize, handler: Box<dyn DropHandler>) -> windows::core::Result<Registration> {
    let target = drop_target(hwnd, handler);
    // SAFETY: our live window on its UI thread (OLE initialised by the caller).
    unsafe { RegisterDragDrop(HWND(hwnd as *mut _), &target)? };
    Ok(Registration {
        hwnd,
        target: Some(target),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const C: u32 = DROPEFFECT_COPY;
    const M: u32 = DROPEFFECT_MOVE;
    const L: u32 = DROPEFFECT_LINK;
    const N: u32 = DROPEFFECT_NONE;
    fn k(ctrl: bool, shift: bool, alt: bool) -> Keys {
        Keys { ctrl, shift, alt }
    }

    #[test]
    fn shelf_data_has_real_paths_text_marker_and_optimized_move_receipts() {
        use crate::clipboard::set_bytes;
        use windows::Win32::System::Ole::{OleInitialize, OleUninitialize, CF_UNICODETEXT};
        // SAFETY: initialize this test thread's STA; release all objects before uninitializing.
        unsafe { OleInitialize(None).unwrap() };
        {
            // Private files with different parents. No desktop window or clipboard is used.
            let root_guard = oriel_core::test_root::TestDir::new("tmp", "oriel-shelf-ole");
            let root = root_guard.path().to_owned();
            std::fs::create_dir_all(root.join("other")).unwrap();
            let paths = [root.join("one.txt"), root.join("other").join("two.txt")];
            for path in &paths {
                std::fs::write(path, b"fixture").unwrap();
            }
            let data = shelf_data_object(&paths).unwrap();
            assert_eq!(hdrop_paths(&data), paths);
            assert_eq!(dword_of(&data, SHELF_SOURCE), Some(1));
            // SAFETY: request the STA-owned object's text medium; medium_bytes releases it.
            let medium =
                unsafe { data.GetData(&etc(CF_UNICODETEXT.0, TYMED_HGLOBAL, -1)) }.unwrap();
            let text = crate::clipboard::medium_bytes(medium);
            let text_only: IDataObject =
                unsafe { windows::Win32::UI::Shell::SHCreateDataObject(None, None, None) }.unwrap();
            crate::clipboard::set_bytes(&text_only, CF_UNICODETEXT.0, &text).unwrap();
            assert_eq!(
                source_paths(Some(&text_only), |_| false),
                (paths.to_vec(), true, false)
            );
            let url = format!("{}://portal.test/sample", "https");
            let bytes: Vec<_> = url
                .encode_utf16()
                .chain(Some(0))
                .flat_map(u16::to_le_bytes)
                .collect();
            set_bytes(&text_only, CF_UNICODETEXT.0, &bytes).unwrap();
            assert_eq!(
                source_paths(Some(&text_only), |s| s == url),
                (vec![], true, true)
            );
            set_bytes(&data, CF_UNICODETEXT.0, &bytes).unwrap();
            assert_eq!(
                source_paths(Some(&data), |_| true),
                (paths.to_vec(), false, false)
            );
            assert_eq!(shelf_effect(&data, N), N);
            assert_eq!(shelf_effect(&data, C), C);
            assert_eq!(shelf_effect(&data, M), M);
            set_dword(&data, CFSTR_PERFORMEDDROPEFFECT, N).unwrap();
            set_dword(&data, CFSTR_LOGICALPERFORMEDDROPEFFECT, M).unwrap();
            assert_eq!(shelf_effect(&data, N), M);
            set_dword(&data, CFSTR_LOGICALPERFORMEDDROPEFFECT, N).unwrap();
            set_dword(&data, CFSTR_PERFORMEDDROPEFFECT, M).unwrap();
            assert_eq!(shelf_effect(&data, N), M);
            drop(data);
        }
        // SAFETY: balances this thread's successful OleInitialize.
        unsafe { OleUninitialize() };
    }

    #[test]
    fn download_data_contains_the_original_path_and_prefers_copy() {
        let dir = oriel_core::test_root::TestDir::new("tmp", "download-drag-ole");
        let file = dir.path().join("download.txt");
        std::fs::write(&file, b"download").unwrap();
        let _ole = crate::clipboard::Ole::new().unwrap();
        let data = download_data(&file).unwrap();
        assert_eq!(hdrop_paths(&data), [file]);
        assert_eq!(
            dword_of(&data, CFSTR_PREFERREDDROPEFFECT),
            Some(DROPEFFECT_COPY)
        );
    }

    #[test]
    fn effect_table_keys_volume_allowed() {
        let all = C | M | L;
        // (keys, same volume, allowed) → effect; internal and external sources use the
        // same rule (the source's allowed effects are the only input that differs).
        let cases = [
            (k(false, false, false), true, all, M),
            (k(false, false, false), false, all, C),
            (k(true, false, false), true, all, C),
            (k(true, false, false), false, all, C),
            (k(false, true, false), true, all, M),
            (k(false, true, false), false, all, M),
            (k(false, false, true), true, all, L),
            (k(false, false, true), false, all, L),
            // Priority Alt > Shift > Ctrl.
            (k(true, true, false), true, all, M),
            (k(true, true, true), false, all, L),
            (k(false, true, true), true, all, L),
            // External source that only allows COPY (e.g. a browser download): same
            // volume default falls back to COPY; Shift (MOVE) is refused.
            (k(false, false, false), true, C, C),
            (k(false, true, false), true, C, N),
            (k(false, false, true), true, C, N),
            // External source allowing COPY | MOVE (Explorer): same volume → MOVE (#13).
            (k(false, false, false), true, C | M, M),
            (k(false, false, false), false, C | M, C),
            // Only MOVE allowed: the default moves even across volumes.
            (k(false, false, false), false, M, M),
            (k(true, false, false), false, M, N),
            // Only LINK.
            (k(false, false, false), true, L, L),
            (k(false, false, false), true, N, N),
        ];
        for (keys, same, allowed, want) in cases {
            assert_eq!(
                resolve_effect(keys, same, allowed),
                want,
                "{keys:?} same={same} allowed={allowed}"
            );
        }
    }

    #[test]
    fn keys_from_grf_state() {
        assert_eq!(Keys::from_state(8 | 1), k(true, false, false));
        assert_eq!(Keys::from_state(4 | 2), k(false, true, false));
        assert_eq!(Keys::from_state(32), k(false, false, true));
        assert_eq!(Keys::from_state(1), Keys::default());
    }

    #[test]
    fn a_move_is_never_reported_to_the_source() {
        for effect in [N, C, M, L, C | M, M | L, C | M | L, 0x8000_0000 | M] {
            for performing in [false, true] {
                let r = drop_report(effect, performing);
                assert_eq!(r.returned & M, 0, "effect {effect} performing {performing}");
                assert_ne!(r.performed, Some(M));
                if !performing {
                    assert_eq!(r, drop_report(N, true));
                }
            }
        }
        // Our own move = optimized move per the Shell protocol.
        assert_eq!(
            drop_report(M, true),
            DropReport {
                returned: N,
                performed: Some(N),
                logical: Some(M)
            }
        );
        assert_eq!(drop_report(C, true).returned, C);
        assert_eq!(drop_report(L, true).performed, Some(L));
        // A move we did not start is reported as nothing at all.
        assert_eq!(drop_report(M, false).performed, None);
    }

    #[test]
    fn description_bytes_layout_and_truncation() {
        let d = Description {
            image: Image::Move,
            message: "移动到 %1".into(),
            insert: "x".repeat(400),
        };
        let b = d.to_bytes();
        assert_eq!(b.len(), 4 + 520 * 2);
        assert_eq!(i32::from_le_bytes(b[0..4].try_into().unwrap()), 2);
        let message: Vec<u16> = b[4..524]
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .collect();
        assert_eq!(String::from_utf16(&message).unwrap(), "移动到 %1");
        let insert: Vec<u16> = b[524..]
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .collect();
        assert_eq!(insert.len(), 259);
        assert_eq!(
            i32::from_le_bytes(Description::cleared().to_bytes()[0..4].try_into().unwrap()),
            -1
        );
        assert_eq!(Image::for_effect(N), Image::None);
        assert_eq!(Image::for_effect(L), Image::Link);
    }
}
