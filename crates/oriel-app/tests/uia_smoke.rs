//! cargo test -p oriel-app --test uia_smoke -- --ignored --nocapture
#![cfg(not(feature = "release"))]
#[path = "support/uia_smoke.rs"]
mod support;
use std::{fs, time::Instant};
use support::*;
use windows::Win32::UI::Accessibility::*;

#[test]
#[ignore = "requires a real interactive desktop; all actions use UIA, coordinator acceptance"]
fn uia_smoke_settings_navigation_selection_palette_and_clean_exit() {
    let total = Instant::now();
    let fixture = Fixture::new();
    fs::create_dir(fixture.folder.join("smoke-folder")).unwrap();
    fs::write(
        fixture.folder.join("smoke-folder/smoke-target"),
        b"UIA smoke fixture",
    )
    .unwrap();
    let mut smoke = Smoke::launch(&fixture);
    let root = smoke.client.root();

    let start = Instant::now();
    let settings = smoke.wait_element(&root, UIA_ButtonControlTypeId, Some("Settings"));
    smoke.invoke(&settings);
    let settings_window = smoke.wait_window("Settings");
    step(1, start);

    let start = Instant::now();
    let toggle_name = oriel_core::catalogue::lookup(
        oriel_core::language::Lang::En,
        oriel_core::catalogue::Key::Settings_AutoFit,
        false,
    );
    let toggle = smoke.wait_toggle(&settings_window, toggle_name);
    let actual = toggle.dump_node(0).unwrap();
    eprintln!(
        "smoke fixture Language=en; toggle kind={} Name={:?}, setting=autoFitColumnWidth",
        actual.control_type, actual.name
    );
    let desired = !toggle.toggle_state().unwrap();
    let settings_watch = smoke.client.watch(&settings_window).unwrap();
    smoke.toggle(&toggle);
    smoke.wait_on(
        &settings_watch,
        "boolean setting persisted after Toggle",
        || {
            (toggle.toggle_state().ok() == Some(desired)
                && smoke.setting("autoFitColumnWidth") == Some(desired))
            .then_some(())
        },
    );
    smoke.close(&settings_window);
    drop(settings_watch);
    step(2, start);

    let start = Instant::now();
    smoke.invoke(&smoke.find_entry("smoke-folder"));
    let item = smoke.find_entry("smoke-target");
    step(3, start);

    let start = Instant::now();
    smoke.select(&item);
    smoke.wait("SelectionItem.Select reached UIA state", || {
        item.selected().ok().filter(|v| *v)
    });
    let selected = smoke.run.event("checkbox:state", "checkbox_state"); // observation only
    assert_eq!(
        selected["checked"], "1",
        "real application selection differs from UIA: {selected}"
    );
    step(4, start);

    let start = Instant::now();
    let launcher = smoke.wait_element(&root, UIA_ButtonControlTypeId, Some("Open command palette"));
    assert!(!launcher.accelerator().unwrap().is_empty());
    smoke.invoke(&launcher);
    let palette = smoke.wait_element(&root, UIA_WindowControlTypeId, Some("Command palette"));
    let list = smoke.wait_element(&palette, UIA_ListControlTypeId, None);
    assert!(!list.name().unwrap().is_empty());
    smoke.wait_element(&list, UIA_ListItemControlTypeId, None);
    step(5, start);

    let start = Instant::now();
    // Native EDIT remains native. UIA Value changes the query; Invoke on the
    // existing Refresh result executes/ dismisses the palette like Enter.
    let edit = smoke.wait("palette native EDIT 108 exists", || {
        let edit = smoke
            .client
            .find(&root, UIA_EditControlTypeId, Some("Command palette"))
            .ok()?;
        (edit.dump_node(0).ok()?.automation_id == "108").then_some(edit)
    });
    let native = edit.dump_node(0).unwrap();
    assert!(native.patterns.contains(&"Value"), "native EDIT lost Value");
    assert!(native.patterns.contains(&"Text"), "native EDIT lost Text");
    let main = smoke.run.hwnd().0 as isize;
    smoke.wait("palette EDIT focus while main is foreground", || {
        if !Client::is_foreground(main) {
            eprintln!("smoke step 6: focus check skipped (main window is not foreground)");
            return Some(());
        }
        edit.has_keyboard_focus().ok()?.then_some(())
    });
    edit.set_value("Refresh").unwrap();
    let refresh = smoke.wait_element(&list, UIA_ListItemControlTypeId, Some("Refresh"));
    smoke.invoke(&refresh);
    smoke.wait("palette dismissed after result Invoke", || {
        smoke
            .client
            .find(&root, UIA_WindowControlTypeId, Some("Command palette"))
            .is_err()
            .then_some(())
    });
    smoke.close(&root);
    smoke.exit_ok();
    step(6, start);
    eprintln!("smoke total {} ms", total.elapsed().as_millis());
}
