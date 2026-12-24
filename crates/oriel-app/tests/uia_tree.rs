//! Real desktop tree acceptance: cargo test -p oriel-app --test uia_tree -- --ignored --nocapture
#![cfg(not(feature = "release"))]
#[path = "support/uia_dump.rs"]
mod dump;
#[path = "support/uia_smoke.rs"]
mod support;
use std::{
    fs,
    path::{Path, PathBuf},
};
use support::*;
use windows::Win32::UI::Accessibility::*;

fn output(state: &str) -> PathBuf {
    oriel_core::test_root::runs("m915-uia-dumps").join(format!("{state}.txt"))
}
fn guarded<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|p| {
        p.downcast_ref::<String>()
            .cloned()
            .or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_else(|| "non-string panic".into())
    })
}
fn attempt(label: &str, failures: &mut Vec<String>, f: impl FnOnce()) {
    if let Err(e) = guarded(f) {
        failures.push(format!("{label}: {e}"));
    }
}
fn record(
    smoke: &mut Smoke,
    state: &str,
    failures: &mut Vec<String>,
    setup: impl FnOnce(&mut Smoke) -> Item,
) -> Option<Item> {
    let path = output(state);
    if let Err(e) = dump::prepare(&path) {
        failures.push(format!("{state}: {e}"));
        return None;
    }
    let setup_result = guarded(|| setup(smoke));
    let setup_error = setup_result.as_ref().err().cloned();
    let root = setup_result.as_ref().ok().cloned().unwrap_or_else(|| {
        let expected = if state.starts_with("settings-") {
            Some("Settings")
        } else if state.starts_with("onboarding-") {
            Some("Introduction")
        } else if state == "quicklook-image" {
            Some("tree-image.bmp")
        } else if state == "quicklook-pdf" {
            Some("tree-document.pdf")
        } else {
            None
        };
        expected
            .and_then(|name| {
                smoke
                    .client
                    .windows(smoke.run.child.id())
                    .ok()?
                    .into_iter()
                    .find(|w| w.name().ok().as_deref() == Some(name))
            })
            .unwrap_or_else(|| smoke.client.root())
    });
    let result = guarded(|| -> Result<(), String> {
        let skeleton = fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join(format!("tests/fixtures/uia/{state}.skel")),
        )
        .map_err(|e| e.to_string())?;
        if state.starts_with("main-") {
            dump::capture_hwnd(
                &smoke.client,
                smoke.run.hwnd().0 as isize,
                smoke.run.child.id(),
                &path,
                &skeleton,
            )
        } else {
            dump::capture(&smoke.client, &root, &path, &skeleton)
        }
    })
    .and_then(|r| r);
    let mut errors = setup_error
        .into_iter()
        .map(|e| format!("setup: {e}; diagnostic tree may be the fallback main root"))
        .collect::<Vec<_>>();
    errors.extend(result.err());
    if errors.is_empty() {
        eprintln!("UIA tree {state} ok: {}", path.display());
    } else {
        let error = errors.join("; ");
        use std::io::Write;
        if let Err(e) = fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .and_then(|mut f| writeln!(f, "# CASE ERROR: {}", error.replace('\n', " ")))
        {
            failures.push(format!("{state}: cannot append diagnostic: {e}"));
        }
        eprintln!("UIA tree {state} mismatch: {error}; {}", path.display());
        failures.push(format!("{state}: {error}"));
    }
    setup_result.ok()
}
fn set_split(smoke: &Smoke, enabled: bool) {
    let label = oriel_core::catalogue::lookup(
        oriel_core::language::Lang::En,
        oriel_core::catalogue::Key::Ui_paint_tooltip_label_1,
        false,
    );
    let button = smoke.wait_toggle(&smoke.client.root(), label);
    if button.toggle_state().unwrap() != enabled {
        smoke.toggle(&button);
    }
    smoke.wait("split TogglePattern state", || {
        button.toggle_state().ok().filter(|s| *s == enabled)
    });
}
fn image() -> Vec<u8> {
    let mut bytes = b"BM".to_vec();
    bytes.extend(70u32.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend(54u32.to_le_bytes());
    bytes.extend(40u32.to_le_bytes());
    bytes.extend(2i32.to_le_bytes());
    bytes.extend(2i32.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(24u16.to_le_bytes());
    bytes.extend([0; 24]);
    bytes.extend([80; 16]);
    bytes
}
fn pdf() -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << >> /Contents 4 0 R >>",
        "<< /Length 0 >>\nstream\n\nendstream",
    ];
    let mut bytes = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
    }
    let xref = bytes.len();
    bytes.extend(b"xref\n0 5\n0000000000 65535 f \n");
    for offset in offsets {
        bytes.extend(format!("{offset:010} 00000 n \n").as_bytes());
    }
    bytes.extend(
        format!("trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    bytes
}
#[test]
fn skeleton_pdf_profile_does_not_pass_parent_components_to_snapshot_cache() {
    use std::path::Component;
    let mut fixture = Fixture::new();
    // Exercise the legacy spelling explicitly even though new fixtures have no ParentDir.
    fixture.root = fixture
        .root
        .join("..")
        .join(fixture.root.file_name().unwrap());
    assert!(fixture.root.components().any(|c| c == Component::ParentDir));
    let profile = profile_root(&fixture);
    assert_eq!(
        profile.canonicalize().unwrap(),
        fixture.root.canonicalize().unwrap()
    );
    let cache = oriel_core::identity::CURRENT.preview_cache_root(&profile, None, true);
    assert!(cache.is_absolute());
    // snapshot::pin_directory_chain rejects ParentDir even for absolute paths.
    assert!(!cache.components().any(|c| c == Component::ParentDir));
}
/// Match build-dev's helper rename and pdf_host.rs's vendored DLL setup.
/// Prefer this profile's Cargo artifact; a Dev helper built by build-dev in
/// the same target's release directory uses the same PDF IPC protocol.
fn prepare_pdf_runtime(profile: &Path, vendor_dll: &Path) -> Result<(), String> {
    let target = profile.parent().ok_or("missing Cargo target directory")?;
    let source = [profile.join("OrielFolderDev-PdfHost.exe"),
        target.join("release/OrielFolderDev-PdfHost.exe")]
        .into_iter().find(|p| p.is_file()).ok_or_else(||
            format!("missing Dev PdfHost in {}; build it with cargo build --locked --offline -p oriel-pdfhost in this target before running uia_tree", target.display()))?;
    fs::copy(&source, profile.join("OrielFolderDev.PdfHost.exe"))
        .map_err(|e| format!("copy Dev PdfHost from {}: {e}", source.display()))?;
    let dll = profile.join("pdfium.dll");
    if !dll.is_file() {
        fs::copy(vendor_dll, &dll)
            .map_err(|e| format!("copy PDFium from {}: {e}", vendor_dll.display()))?;
    }
    Ok(())
}
#[test]
#[ignore = "requires real interactive Windows desktop, UIA and the Dev PDF host; coordinator acceptance"]
fn uia_tree_all_top_level_windows_match_required_skeletons_and_have_names() {
    let mut fixture = Fixture::new();
    // In split view the unique profile name can consume the entire parent
    // breadcrumb budget. Keep the required leaf name and a short real parent.
    fixture.folder = fixture.root.join("p").join("folder");
    fs::create_dir_all(&fixture.folder).unwrap();
    fs::write(fixture.folder.join("tree-item"), b"tree fixture").unwrap();
    fs::write(fixture.folder.join("tree-image.bmp"), image()).unwrap();
    fs::write(fixture.folder.join("tree-document.pdf"), pdf()).unwrap();
    // Create every diagnostic file before launch/setup/validation can fail.
    for entry in
        fs::read_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/uia")).unwrap()
    {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|s| s == "skel") {
            dump::prepare(&output(path.file_stem().unwrap().to_str().unwrap())).unwrap();
        }
    }
    // Prepare before app startup/prewarm can cache an unavailable PDF host.
    // A failed prerequisite is reported by the PDF case, preserving all dumps.
    let pdf_runtime = prepare_pdf_runtime(
        Path::new(env!("CARGO_BIN_EXE_OrielFolderDev"))
            .parent()
            .unwrap(),
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vendor/pdfium-8138/x64/pdfium.dll"),
    );
    let mut smoke = Smoke::launch(&fixture);
    let mut failures = Vec::new();
    record(&mut smoke, "main-details", &mut failures, |s| {
        s.run.hook("sys:anim:0");
        s.run.hook("key:Ctrl+2");
        s.wait_element(&s.client.root(), UIA_DataGridControlTypeId, None);
        s.find_entry("tree-item");
        s.client.root()
    });
    record(&mut smoke, "main-split", &mut failures, |s| {
        set_split(s, true);
        s.wait_element(&s.client.root(), UIA_SplitButtonControlTypeId, Some("p"));
        s.client.root()
    });
    attempt("split cleanup", &mut failures, || set_split(&smoke, false));
    record(&mut smoke, "main-preview", &mut failures, |s| {
        s.select(&s.find_entry("tree-image.bmp"));
        s.run.hook("key:Ctrl+Shift+P");
        s.wait_element(
            &s.client.root(),
            UIA_ImageControlTypeId,
            Some("tree-image.bmp"),
        );
        s.client.root()
    });
    record(&mut smoke, "main-palette", &mut failures, |s| {
        s.run.hook("key:Ctrl+K");
        let root = s.client.root();
        let edit = s.wait("palette native EDIT 108 exists", || {
            let edit = s
                .client
                .find(&root, UIA_EditControlTypeId, Some("Command palette"))
                .ok()?;
            (edit.dump_node(0).ok()?.automation_id == "108").then_some(edit)
        });
        s.wait_element(&root, UIA_WindowControlTypeId, Some("Command palette"));
        let edit_name = edit.name().unwrap();
        let native = edit.dump_node(0).unwrap();
        assert_eq!(native.control_type, UIA_EditControlTypeId.0);
        assert!(native.patterns.contains(&"Value"), "native EDIT lost Value");
        assert!(native.patterns.contains(&"Text"), "native EDIT lost Text");
        if let Some(child) = s.client.raw_first_child(&edit).unwrap() {
            let child = child.dump_node(0).unwrap();
            assert!(
                child.control_type != UIA_CustomControlTypeId.0 || child.name != edit_name,
                "palette EDIT recursively exposes its Name provider as a RawView child: {}",
                child.name
            );
        }
        let main = s.run.hwnd().0 as isize;
        s.wait("palette EDIT focus while main is foreground", || {
            if !Client::is_foreground(main) {
                println!(
                    "UIA tree main-palette: focus check skipped (main window is not foreground)"
                );
                return Some(());
            }
            edit.has_keyboard_focus().ok()?.then_some(())
        });
        root
    });
    attempt("palette cleanup", &mut failures, || {
        smoke.run.hook("key:Esc")
    });
    let mut settings = None;
    for (page, title) in [
        ("general", "General"),
        ("appearance", "Appearance"),
        ("browsing", "Browsing"),
        ("sidebar", "Sidebar"),
        ("tools", "Tools"),
        ("shortcuts", "Shortcuts"),
        ("advanced", "Advanced"),
        ("about", "About"),
        ("opensource", "Open-source licenses"),
        ("gallery", "Control gallery"),
    ] {
        let window = record(
            &mut smoke,
            &format!("settings-{page}"),
            &mut failures,
            |s| {
                s.run.hook(&format!("settings:open:{page}"));
                let w = s.wait_window("Settings");
                s.wait_element(&w, UIA_PaneControlTypeId, Some(title));
                if page == "general" {
                    s.wait_element(&w, UIA_EditControlTypeId, Some("Path"));
                } else if page == "shortcuts" {
                    s.wait_element(&w, UIA_ListControlTypeId, Some("Shortcuts"));
                    s.wait_element(&w, UIA_ButtonControlTypeId, Some("Save"));
                } else if page == "opensource" {
                    s.wait_element(&w, UIA_DocumentControlTypeId, Some("Licences"));
                }
                w
            },
        );
        settings = window.or(settings);
    }
    attempt("settings cleanup", &mut failures, || {
        if let Some(w) = settings {
            smoke.close(&w);
        } else if let Ok(windows) = smoke.client.windows(smoke.run.child.id()) {
            for w in windows
                .into_iter()
                .filter(|w| w.name().ok().as_deref() == Some("Settings"))
            {
                smoke.close(&w);
            }
        }
    });
    record(&mut smoke, "onboarding-first", &mut failures, |s| {
        s.run.hook("onboarding:open");
        let w = s.wait_window("Introduction");
        s.wait_element(&w, UIA_PaneControlTypeId, Some("OrielFolder"));
        w
    });
    record(&mut smoke, "onboarding-last", &mut failures, |s| {
        s.run.hook("onboarding:click:dot.5");
        let w = s.wait_window("Introduction");
        s.wait_element(&w, UIA_PaneControlTypeId, Some("Handy Shortcuts"));
        w
    });
    attempt("onboarding cleanup", &mut failures, || {
        smoke.run.hook("onboarding:key:Esc")
    });
    let mut parked_root = None;
    for (file, state, name) in [
        ("tree-image.bmp", "quicklook-image", "tree-image.bmp"),
        ("tree-document.pdf", "quicklook-pdf", "Page 1 of 1"),
    ] {
        let window = record(&mut smoke, state, &mut failures, |s| {
            if state == "quicklook-pdf" {
                pdf_runtime
                    .as_ref()
                    .unwrap_or_else(|e| panic!("PDF runtime setup: {e}"));
            }
            s.select(&s.find_entry(file));
            s.run.hook("key:Space");
            let w = s.wait_window(file);
            s.wait_element(&w, UIA_ImageControlTypeId, Some(name));
            w
        });
        if let Some(w) = window {
            attempt("Quick Look root identity", &mut failures, || {
                if let Some(old) = &parked_root {
                    assert!(
                        smoke.client.same_element(old, &w).unwrap(),
                        "parking must reuse the HWND root"
                    );
                }
            });
            attempt("Quick Look park", &mut failures, || {
                smoke.run.hook("ql:close");
                smoke.wait("parked root remains available and offscreen", || {
                    w.dump_node(0).ok().filter(|n| n.offscreen)
                });
            });
            parked_root = Some(w);
        } else {
            attempt("Quick Look cleanup", &mut failures, || {
                smoke.run.hook("ql:close")
            });
        }
    }
    let tool = record(&mut smoke, "tool-log", &mut failures, |s| {
        let log = s.wait_element(
            &s.client.root(),
            UIA_ButtonControlTypeId,
            Some("Action Log"),
        );
        s.invoke(&log);
        let w = s.wait("operation log window", || {
            s.client
                .windows(s.run.child.id())
                .ok()?
                .into_iter()
                .find(|w| w.name().is_ok_and(|n| n.to_lowercase().contains("log")))
        });
        s.wait_element(&w, UIA_ListControlTypeId, None);
        w
    });
    if let Some(w) = tool {
        attempt("tool cleanup", &mut failures, || smoke.close(&w));
    }
    attempt("main close/exit", &mut failures, || {
        smoke.close(&smoke.client.root());
        smoke.exit_ok();
    });
    assert!(
        failures.is_empty(),
        "UIA skeleton/name/setup mismatches:\n{}",
        failures.join("\n")
    );
}

#[test]
fn skeleton_pdf_case_runtime_copies_and_renames_dev_helper_before_launch() {
    let fixture = Fixture::new();
    let debug = fixture.root.join("pdf-target/debug");
    let release = fixture.root.join("pdf-target/release");
    fs::create_dir_all(&debug).unwrap();
    fs::create_dir_all(&release).unwrap();
    let vendor = fixture.root.join("fixture-pdfium.dll");
    fs::write(&vendor, b"fixture DLL").unwrap();
    fs::write(
        release.join("OrielFolderDev-PdfHost.exe"),
        b"release Dev host",
    )
    .unwrap();
    prepare_pdf_runtime(&debug, &vendor).unwrap();
    assert_eq!(
        fs::read(debug.join("OrielFolderDev.PdfHost.exe")).unwrap(),
        b"release Dev host"
    );
    assert_eq!(fs::read(debug.join("pdfium.dll")).unwrap(), b"fixture DLL");
    fs::write(debug.join("OrielFolderDev-PdfHost.exe"), b"debug Dev host").unwrap();
    prepare_pdf_runtime(&debug, &vendor).unwrap();
    assert_eq!(
        fs::read(debug.join("OrielFolderDev.PdfHost.exe")).unwrap(),
        b"debug Dev host"
    );
    let empty = fixture.root.join("empty-target/debug");
    fs::create_dir_all(&empty).unwrap();
    assert!(prepare_pdf_runtime(&empty, &vendor)
        .unwrap_err()
        .contains("oriel-pdfhost"));
}

#[test]
fn skeleton_case_failure_does_not_stop_later_cases() {
    let mut completed = Vec::new();
    let mut failures = Vec::new();
    attempt("failed case", &mut failures, || {
        panic!("test setup failure")
    });
    attempt("later case", &mut failures, || completed.push("later"));
    assert_eq!(completed, ["later"]);
    assert_eq!(failures.len(), 1);
}
