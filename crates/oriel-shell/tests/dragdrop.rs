//! The real `IDropTarget` object driven by programmatic OLE calls (no input, no
//! registration): a Shell data object of this test's own files under
//! `CARGO_TARGET_TMPDIR`, and a text-only data object. Checks the optimized-move
//! protocol on the data object and that text is refused without asking the UI.
use oriel_shell::{
    clipboard::{data_object, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE},
    dragdrop::{
        drop_paths, drop_report, drop_target, volume_serial, Description, DropHandler, Feedback,
        Image, Keys, DROPEFFECT_NONE,
    },
};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::POINTL,
        System::{
            Com::{
                IDataObject, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
            },
            DataExchange::RegisterClipboardFormatW,
            Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
            Ole::{OleInitialize, OleUninitialize, ReleaseStgMedium, CF_UNICODETEXT, DROPEFFECT},
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::Shell::{
            SHCreateDataObject, CFSTR_LOGICALPERFORMEDDROPEFFECT, CFSTR_PERFORMEDDROPEFFECT,
            CFSTR_PREFERREDDROPEFFECT,
        },
        UI::WindowsAndMessaging::{
            DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
        },
    },
};

fn temp_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("dragdrop-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[derive(Default)]
struct Log {
    calls: Vec<String>,
    paths: Vec<PathBuf>,
}
struct Recorder {
    log: Rc<RefCell<Log>>,
    effect: u32,
}
impl DropHandler for Recorder {
    fn enter(&self, paths: &[PathBuf], _: [i32; 2], keys: Keys, allowed: u32) -> Feedback {
        let mut l = self.log.borrow_mut();
        l.calls
            .push(format!("enter {} {keys:?} {allowed}", paths.len()));
        l.paths = paths.to_vec();
        Feedback {
            effect: self.effect,
            description: Description {
                image: Image::for_effect(self.effect),
                message: "移动到 %1".into(),
                insert: "target".into(),
            },
        }
    }
    fn over(&self, _: [i32; 2], keys: Keys, _: u32) -> Feedback {
        self.log.borrow_mut().calls.push(format!("over {keys:?}"));
        Feedback {
            effect: self.effect,
            description: Description::cleared(),
        }
    }
    fn leave(&self) {
        self.log.borrow_mut().calls.push("leave".into());
    }
    fn drop_files(&self, paths: &[PathBuf], _: [i32; 2], _: Keys, _: u32) -> u32 {
        self.log
            .borrow_mut()
            .calls
            .push(format!("drop {}", paths.len()));
        self.effect
    }
}

fn dword(data: &IDataObject, name: PCWSTR) -> Option<u32> {
    // SAFETY: test thread with OLE; the medium is read while locked and released.
    unsafe {
        let etc = FORMATETC {
            cfFormat: RegisterClipboardFormatW(name) as u16,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let mut m = data.GetData(&etc).ok()?;
        let h = m.u.hGlobal;
        let p = GlobalLock(h);
        let v = (GlobalSize(h) >= 4 && !p.is_null()).then(|| p.cast::<u32>().read_unaligned());
        let _ = GlobalUnlock(h);
        ReleaseStgMedium(&mut m);
        v
    }
}

fn run(
    data: &IDataObject,
    handler_effect: u32,
    keys: u32,
    allowed: u32,
) -> (u32, Rc<RefCell<Log>>) {
    let log = Rc::new(RefCell::new(Log::default()));
    let target = drop_target(
        0,
        Box::new(Recorder {
            log: log.clone(),
            effect: handler_effect,
        }),
    );
    let pt = POINTL { x: 10, y: 10 };
    let mut effect = DROPEFFECT(allowed);
    // SAFETY: live target and data object on this STA test thread.
    unsafe {
        target
            .DragEnter(data, MODIFIERKEYS_FLAGS(keys), pt, &mut effect)
            .unwrap();
        effect = DROPEFFECT(allowed);
        target
            .DragOver(MODIFIERKEYS_FLAGS(keys), pt, &mut effect)
            .unwrap();
        effect = DROPEFFECT(allowed);
        target
            .Drop(data, MODIFIERKEYS_FLAGS(keys), pt, &mut effect)
            .unwrap();
    }
    (effect.0, log)
}

#[test]
fn drop_target_protocol_with_shell_data_and_text() {
    // SAFETY: balanced below on this test thread.
    unsafe { OleInitialize(None).unwrap() };
    let dir = temp_dir("protocol");
    let a = dir.join("a.txt");
    let b = dir.join("sub folder");
    std::fs::write(&a, b"a").unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let all = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
    {
        // A move we perform: optimized move — returned NONE, performed NONE, logical MOVE.
        let data = data_object(&[a.clone(), b.clone()]).unwrap();
        assert_eq!(drop_paths(&data), vec![a.clone(), b.clone()]);
        let (returned, log) = run(&data, DROPEFFECT_MOVE, 4, all);
        assert_eq!(returned, DROPEFFECT_NONE);
        assert_eq!(
            dword(&data, CFSTR_PERFORMEDDROPEFFECT),
            Some(DROPEFFECT_NONE)
        );
        assert_eq!(
            dword(&data, CFSTR_LOGICALPERFORMEDDROPEFFECT),
            Some(DROPEFFECT_MOVE)
        );
        let log = log.borrow();
        assert_eq!(log.paths, vec![a.clone(), b.clone()]);
        assert!(log.calls[0].starts_with("enter 2"), "{:?}", log.calls);
        assert!(log.calls[1].starts_with("over"), "{:?}", log.calls);
        assert_eq!(log.calls[2], "drop 2");
    }
    {
        // A copy is reported as a copy.
        let data = data_object(std::slice::from_ref(&a)).unwrap();
        let (returned, _) = run(&data, DROPEFFECT_COPY, 8, all);
        assert_eq!(returned, DROPEFFECT_COPY);
        assert_eq!(
            dword(&data, CFSTR_PERFORMEDDROPEFFECT),
            Some(DROPEFFECT_COPY)
        );
    }
    {
        // A handler effect outside the allowed set is never reported.
        let data = data_object(std::slice::from_ref(&a)).unwrap();
        let (returned, _) = run(&data, DROPEFFECT_MOVE, 0, DROPEFFECT_COPY);
        assert_eq!(returned, DROPEFFECT_NONE);
        assert_eq!(dword(&data, CFSTR_PERFORMEDDROPEFFECT), None);
    }
    {
        // Text only (a browser selection): refused, the UI is never asked (#14).
        // SAFETY: an empty Shell data object filled with one CF_UNICODETEXT HGLOBAL
        // handed over with fRelease = TRUE.
        let data: IDataObject = unsafe {
            let data: IDataObject = SHCreateDataObject(None, None, None).unwrap();
            let text: Vec<u16> = "D:\\codex\\a.txt".encode_utf16().chain(Some(0)).collect();
            let h = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2).unwrap();
            let p = GlobalLock(h);
            std::ptr::copy_nonoverlapping(text.as_ptr(), p.cast::<u16>(), text.len());
            let _ = GlobalUnlock(h);
            let etc = FORMATETC {
                cfFormat: CF_UNICODETEXT.0,
                ptd: std::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            };
            let medium = STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 { hGlobal: h },
                pUnkForRelease: std::mem::ManuallyDrop::new(None),
            };
            data.SetData(&etc, &medium, true).unwrap();
            data
        };
        assert!(drop_paths(&data).is_empty());
        let (returned, log) = run(&data, DROPEFFECT_COPY, 0, all);
        assert_eq!(returned, DROPEFFECT_NONE);
        assert!(log.borrow().calls.is_empty(), "{:?}", log.borrow().calls);
    }
    std::fs::remove_dir_all(&dir).unwrap();
    // SAFETY: paired with OleInitialize above; every interface was dropped.
    unsafe { OleUninitialize() };
}

#[test]
fn volume_identity_of_folders_on_one_volume() {
    let dir = temp_dir("volume");
    let sub = dir.join("x");
    std::fs::create_dir_all(&sub).unwrap();
    let v = volume_serial(&dir);
    assert!(v.is_some());
    assert_eq!(v, volume_serial(&sub));
    assert_eq!(volume_serial(Path::new(r"Q:\never\exists-8c1f")), None);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Sets the formats on a cut (Preferred DropEffect MOVE) Shell data object of `file`,
/// pumps messages up to ~1 s and returns whether the file still exists.
fn survives(file: &Path, formats: &[(PCWSTR, u32)]) -> bool {
    let data = data_object(&[file.to_path_buf()]).unwrap();
    set_dword_test(&data, CFSTR_PREFERREDDROPEFFECT, DROPEFFECT_MOVE);
    for (name, value) in formats {
        set_dword_test(&data, *name, *value);
    }
    drop(data);
    for _ in 0..50 {
        // SAFETY: plain message pump of this test thread.
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if !file.exists() {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    file.exists()
}
fn set_dword_test(data: &IDataObject, name: PCWSTR, value: u32) {
    // SAFETY: fresh HGLOBAL handed to the data object with fRelease = TRUE.
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, 4).unwrap();
        let p = GlobalLock(h);
        p.cast::<u32>().write_unaligned(value);
        let _ = GlobalUnlock(h);
        let etc = FORMATETC {
            cfFormat: RegisterClipboardFormatW(name) as u16,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: h },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        };
        data.SetData(&etc, &medium, true).unwrap();
    }
}

#[test]
fn our_reports_never_make_a_cut_source_delete() {
    // Measured once by hand (M4.6 manual step 18, notes): a cut Shell data object sends
    // its files to the Recycle Bin as soon as PASTESUCCEEDED = MOVE arrives, whatever
    // PERFORMEDDROPEFFECT says — so `clipboard::finish_cut_paste` writes nothing back.
    // This test only checks what we DO send (never the deleting form, so it never
    // touches the Recycle Bin): nothing after a cut-paste, the optimized-move / copy
    // report after a drop. Own files under CARGO_TARGET_TMPDIR only.
    // SAFETY: balanced below on this test thread.
    unsafe { OleInitialize(None).unwrap() };
    let dir = temp_dir("cutpaste");
    let file = |name: &str| {
        let f = dir.join(name);
        std::fs::write(&f, b"c").unwrap();
        f
    };
    let (c, m) = (DROPEFFECT_COPY, DROPEFFECT_MOVE);
    // What we do send: nothing after a cut-paste; the drop report after a drop.
    assert!(survives(&file("nothing.txt"), &[]));
    let report = drop_report(m, true);
    assert!(survives(
        &file("drop-move.txt"),
        &[
            (CFSTR_PERFORMEDDROPEFFECT, report.performed.unwrap()),
            (CFSTR_LOGICALPERFORMEDDROPEFFECT, report.logical.unwrap())
        ]
    ));
    let report = drop_report(c, true);
    assert!(survives(
        &file("drop-copy.txt"),
        &[
            (CFSTR_PERFORMEDDROPEFFECT, report.performed.unwrap()),
            (CFSTR_LOGICALPERFORMEDDROPEFFECT, report.logical.unwrap())
        ]
    ));
    let _ = std::fs::remove_dir_all(&dir);
    // SAFETY: paired with OleInitialize above; every interface was dropped.
    unsafe { OleUninitialize() };
}
