use super::*;
use crate::pane::icons::{FILE_KEY, PREFETCH_ROWS};
use oriel_shell::{IconBitmap, IconPriority, IconSize, IconSource};
use std::time::Duration;

fn with_picker(dpi: u32, check: impl FnOnce(&mut Picker)) {
    // SAFETY: the hidden picker and all its children are owned by this STA.
    unsafe { OleInitialize(None) }.unwrap();
    let hwnd = native::create(0, "Icon test").unwrap();
    let mut model = model(PickerMode::Save);
    model.req.file_types.clear();
    model.folder = PathBuf::from(r"D:\项目资料");
    let mut picker = Picker::new(hwnd, model, PickerText::current(), &Settings::default()).unwrap();
    picker.resize().unwrap();
    picker.dpi = dpi;
    picker.g.set_dpi(dpi);
    picker.client_px = (900 * dpi as i32 / 96, 520 * dpi as i32 / 96);
    picker.relayout().unwrap();
    check(&mut picker);
    picker.slot.store(0, Ordering::Release);
    picker.g.detach_window_target();
    native::destroy(hwnd);
    drop(picker);
    // SAFETY: balances OleInitialize after releasing the picker.
    unsafe { OleUninitialize() };
}

fn file(name: &str) -> Entry {
    Entry::unkeyed(
        &name.encode_utf16().collect::<Vec<_>>(),
        0x20,
        1024,
        134430000000000000,
    )
}

fn listing(names: &[&str]) -> Model {
    let mut m = model(PickerMode::Save);
    m.req.file_types.clear();
    m.replace(names.iter().map(|name| file(name)).collect());
    m
}

fn bitmap(value: u8) -> IconBitmap {
    IconBitmap {
        width: 16,
        height: 16,
        stride: 64,
        pixels: [value, 0, 255, 255].repeat(256).into(),
    }
}

#[test]
fn requests_types_folder_and_individual_programs_once() {
    let mut m = listing(&[]);
    let mut folder = file("folder");
    folder.attributes = 16;
    m.replace(vec![
        folder,
        file("slides.pptx"),
        file("a.orielunknown"),
        file("b.PPTX"),
        file("tool.exe"),
        file("go.lnk"),
        file("star.ico"),
    ]);
    let size = IconSize::new(16);
    let batch = m.plan_icons(0..7, size).unwrap();
    assert_eq!(batch.len(), 9);
    assert!(matches!(batch[0].source, IconSource::Folder));
    for ext in ["pptx", "orielunknown", "exe", "lnk", "ico"] {
        assert!(batch
            .iter()
            .any(|r| matches!(&r.source, IconSource::Extension(s) if s == ext)));
    }
    for (id, name) in [(4, "tool.exe"), (5, "go.lnk"), (6, "star.ico")] {
        let request = batch.iter().find(|r| r.key == FILE_KEY | id).unwrap();
        assert!(
            matches!(&request.source, IconSource::Path { path, .. } if *path == m.folder.join(name))
        );
    }
    assert!(m.plan_icons(0..7, size).is_none());
    let generation = m.icons.store.generation;
    let key = batch[0].key;
    assert!(m.icons.accept(generation, key, Ok(bitmap(1))));
    assert!(!m.icons.accept(generation, key, Ok(bitmap(1))));
    assert!(m.plan_icons(0..7, size).is_none());
    for r in &batch[1..] {
        assert!(!m.icons.accept(generation, r.key, Err(Error::from(E_FAIL))));
    }
    assert!(m.plan_icons(0..7, size).is_none());
}

#[test]
fn only_visible_and_prefetch_rows_are_requested() {
    let mut m = listing(&[]);
    m.replace((0..40_000).map(|i| file(&format!("a.x{i}"))).collect());
    let visible = 23000..23012;
    let batch = m.plan_icons(visible.clone(), IconSize::new(16)).unwrap();
    assert_eq!(batch.len(), visible.len() + 2 * PREFETCH_ROWS);
    for request in batch {
        let IconSource::Extension(ext) = request.source else {
            panic!("unexpected request");
        };
        let i = ext[1..].parse::<usize>().unwrap();
        assert!((visible.start - PREFETCH_ROWS..visible.end + PREFETCH_ROWS).contains(&i));
        assert_eq!(
            request.priority == IconPriority::Visible,
            visible.contains(&i)
        );
    }
}

#[test]
fn sorting_and_filtering_keep_file_identity() {
    let mut m = listing(&["a.txt", "b.exe", "c.exe", "d.txt"]);
    let size = IconSize::new(16);
    let batch = m.plan_icons(0..4, size).unwrap();
    let generation = m.icons.store.generation;
    for r in batch {
        if r.key != FILE_KEY | 2 {
            assert!(m
                .icons
                .accept(generation, r.key, Ok(bitmap(r.key as u8 + 1))));
        }
    }
    m.sort_by(oriel_fs::SortColumn::Name);
    let own = |m: &Model, row| m.icon_choices(row).unwrap().own.map(|icon| icon.pixels[0]);
    assert_eq!(m.row_named("b.exe"), Some(2));
    assert_eq!(own(&m, 2), Some(2));
    m.req.file_types.push(FileTypeFilter {
        label: "Programs".into(),
        spec: "*.exe".into(),
    });
    m.change_filter(1, "");
    assert_eq!(m.row_named("b.exe"), Some(1));
    assert_eq!(own(&m, 1), Some(2));
    assert_eq!(own(&m, 0), None);
    assert!(m.icons.accept(generation, FILE_KEY | 2, Ok(bitmap(9))));
    assert_eq!(own(&m, 0), Some(9));
}

#[test]
fn reload_and_navigation_discard_old_files_but_keep_types() {
    let mut m = listing(&["a.exe", "b.exe", "c.exe"]);
    let size = IconSize::new(16);
    for r in m.plan_icons(0..3, size).unwrap() {
        if r.key != FILE_KEY | 2 {
            assert!(m
                .icons
                .accept(m.icons.store.generation, r.key, Ok(bitmap(1))));
        }
    }
    for folder in [m.folder.clone(), PathBuf::from(r"D:\other")] {
        m.folder = folder;
        let old = m.icons.store.generation;
        m.replace(vec![file("a.exe"), file("b.exe"), file("c.exe")]);
        let batch = m.plan_icons(0..3, size).unwrap();
        assert_eq!(batch.len(), 3);
        assert!(batch.iter().all(|r| r.key & FILE_KEY != 0));
        assert!(!m.icons.accept(old, FILE_KEY | 2, Ok(bitmap(7))));
        assert!(m.icon_choices(2).unwrap().own.is_none());
        assert!(m.icon_choices(1).unwrap().own.is_none());
        assert!(m.icon_choices(1).unwrap().shell.is_some());
        assert!(m
            .icons
            .accept(m.icons.store.generation, FILE_KEY | 1, Ok(bitmap(8))));
    }
}

#[test]
fn windows_txt_icon_wakes_hidden_picker() {
    with_picker(96, |picker| {
        picker.model.replace(vec![file("notes.txt")]);
        picker.start_file_icons(oriel_shell::IconService::start);
        picker.paint().unwrap();
        let start = Instant::now();
        while !picker.dirty {
            let mut msg = MSG::default();
            // SAFETY: remove only pointer-free notifications for our hidden HWND.
            if unsafe { PeekMessageW(&mut msg, picker.hwnd, WAKE, WAKE, PM_REMOVE) }.as_bool() {
                picker.receive();
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "no Windows icon for .txt"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let icon = picker.model.icon_choices(0).unwrap().shell.unwrap();
        assert!(icon
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[3] != 0));
        picker.paint().unwrap();
        picker.receive();
        assert!(!picker.dirty);
    });
}

#[test]
fn changed_size_and_dpi_request_new_pixels() {
    with_picker(96, |picker| {
        picker.model.replace(vec![file("notes.txt")]);
        picker.start_file_icons(oriel_shell::IconService::start);
        picker.paint().unwrap();
        let old = picker.model.icons.store.generation;
        assert_eq!(picker.model.icons.store.size(), IconSize::new(16));
        picker.prefs.metrics = Metrics::new(2., 5.);
        picker.paint().unwrap();
        assert_eq!(picker.model.icons.store.size(), IconSize::new(20));
        picker.dpi = 144;
        picker.g.set_dpi(144);
        picker.paint().unwrap();
        assert_eq!(picker.model.icons.store.size(), IconSize::new(30));
        assert!(!picker.model.icons.accept(old, 0, Ok(bitmap(5))));
        assert!(picker.model.icon_choices(0).unwrap().shell.is_none());
    });
}

#[test]
fn pixels_follow_system_pack_and_program_priority() {
    with_picker(96, |picker| {
        let dir = oriel_core::test_root::TestDir::new("picker-tests", "list-icons");
        picker.capture = Some(dir.path().join("icons.bgra"));
        picker
            .model
            .replace(vec![file("deck.pptx"), file("app.exe")]);
        let glyph = icon_pixels(picker, 0);
        assert!(glyph.iter().any(|pixel| pixel != &glyph[0]));
        let m = &mut picker.model;
        for request in m.plan_icons(0..2, IconSize::new(16)).unwrap() {
            let value = if request.key & FILE_KEY == 0 { 10 } else { 20 };
            assert!(m
                .icons
                .accept(m.icons.store.generation, request.key, Ok(bitmap(value))));
        }
        let system = icon_pixels(picker, 0);
        assert!(system.iter().all(|pixel| *pixel == [10, 0, 255]));
        let program = icon_pixels(picker, 1);
        assert!(program.iter().all(|pixel| *pixel == [20, 0, 255]));
        picker.settings.set_string("IconPack", "remix");
        let start = Instant::now();
        while !appearance_assets::has_icon_pack() {
            appearance_assets::prepare_tool(&picker.settings, &mut picker.engine, 0).unwrap();
            assert!(start.elapsed() < Duration::from_secs(8));
            std::thread::sleep(Duration::from_millis(5));
        }
        let packed = icon_pixels(picker, 0);
        let rect = [0., 0., 16., 16.];
        let expected = picker
            .g
            .draw_in_memory([16, 16], |frame| {
                let palette = crate::theme::palette();
                frame.fill(rect, palette.content);
                let ext = picker.model.entry(0).unwrap().extension();
                assert!(appearance_assets::file_icon(
                    frame,
                    ext,
                    false,
                    false,
                    rect,
                    palette.text_primary.rgb,
                    1.
                ));
            })
            .unwrap();
        assert!(expected
            .as_chunks::<4>()
            .0
            .iter()
            .zip(&packed)
            .all(|(a, b)| a[..3] == *b));
        assert_ne!(packed, system);
        assert_ne!(packed, glyph);
        assert_eq!(icon_pixels(picker, 1), program);
        picker
            .model
            .replace(vec![file("deck.pptx"), file("app.exe")]);
        assert_ne!(icon_pixels(picker, 1), program);
        assert_eq!(icon_pixels(picker, 0), packed);
    });
}

/// Read the 16 DIP icon inside the original 20 DIP cell at 100% DPI.
fn icon_pixels(picker: &mut Picker, row: usize) -> Vec<[u8; 3]> {
    picker.paint().unwrap();
    let pixels = std::fs::read(picker.capture.as_ref().unwrap()).unwrap();
    let left = picker.geo.list[0] as usize + 11;
    let top = (picker.geo.list[1] + (row as f32 + 0.5) * picker.geo.row) as usize - 8;
    let mut icon = Vec::new();
    for y in top..top + 16 {
        for x in left..left + 16 {
            let i = 4 * (y * picker.client_px.0 as usize + x);
            icon.push([pixels[i], pixels[i + 1], pixels[i + 2]]);
        }
    }
    icon
}

#[test]
fn deferred_uploads_schedule_one_more_frame_and_stop() {
    with_picker(96, |picker| {
        let count = oriel_render::UPLOADS_PER_FRAME_MAX + 1;
        picker.client_px.1 = (count as f32 * picker.geo.row) as i32 + 300;
        picker.relayout().unwrap();
        let m = &mut picker.model;
        m.replace((0..count).map(|i| file(&format!("item.e{i}"))).collect());
        let batch = m.plan_icons(0..count as usize, IconSize::new(16)).unwrap();
        for request in batch {
            assert!(m.icons.accept(
                m.icons.store.generation,
                request.key,
                Ok(bitmap(request.key as u8))
            ));
        }
        let dir = oriel_core::test_root::TestDir::new("picker-tests", "deferred");
        picker.capture = Some(dir.path().join("upload.bgra"));
        let last = (count - 1) as usize;
        let first_frame = icon_pixels(picker, last);
        assert!(picker.g.upload_deferred());
        assert!(picker.dirty);
        let second_frame = icon_pixels(picker, last);
        assert_ne!(first_frame, second_frame);
        assert!(second_frame
            .iter()
            .all(|pixel| *pixel == [last as u8, 0, 255]));
        assert!(!picker.g.upload_deferred());
        assert!(!picker.dirty);
    });
}

#[test]
fn failed_start_leaves_picker_usable() {
    with_picker(96, |picker| {
        picker.start_file_icons(|_, _| Err(io::Error::other("cannot start")));
        picker.model.replace(vec![file("slides.pptx")]);
        picker.paint().unwrap();
        assert!(picker.response.is_none());
        assert_eq!(
            picker.model.select(0, false, false).as_deref(),
            Some("slides.pptx")
        );
        assert!(!picker.dirty);
    });
}

#[test]
#[ignore = "Offscreen picker review with synthetic names"]
fn list_icon_pictures() {
    let dir = PathBuf::from(std::env::var_os("ORIEL_DOWNLOAD_SHOTS").unwrap());
    let mut settings = Settings::default();
    settings.set_string("Language", "zh-Hans");
    language::initialize(&settings);
    crate::theme::apply(crate::theme::Palette::light(None), 1);
    for dpi in [96, 144] {
        with_picker(dpi, |picker| {
            picker.prefs.show_extensions = true;
            let mut folder = file("参考资料");
            folder.attributes = 16;
            let files = [
                "演示文稿.pptx",
                "会议纪要.docx",
                "预算表.xlsx",
                "产品说明.pdf",
                "素材.zip",
                "示例工具.exe",
                "样本.orielunknown",
            ];
            picker
                .model
                .replace(std::iter::once(folder).chain(files.map(file)).collect());
            let (w, h) = picker.client_px;
            picker.start_file_icons(oriel_shell::IconService::start);
            picker.capture = Some(dir.join(format!("after-{dpi}-{w}x{h}.bgra")));
            picker.paint().unwrap();
            let start = Instant::now();
            while !picker.model.icons.pending.is_empty() {
                picker.receive();
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(5));
            }
            picker.paint().unwrap();
            assert!(picker.model.icon_choices(1).unwrap().shell.is_some());
        });
    }
}
