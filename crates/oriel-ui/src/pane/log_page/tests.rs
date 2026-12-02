use super::*;
use crate::strings::{EN, ZH};

fn ts(year: u16, month: u16, day: u16, hour: u16, minute: u16, second: u16) -> Timestamp {
    Timestamp {
        year,
        month,
        day,
        hour,
        minute,
        second,
        millisecond: 0,
        offset_minutes: 480,
    }
}
fn entry(operation: &str, success: bool, sources: &[&str]) -> LogEntry {
    LogEntry {
        timestamp: ts(2026, 11, 14, 10, 20, 30),
        operation: operation.into(),
        sources: sources.iter().map(|s| s.to_string()).collect(),
        destination: None,
        success,
        error: (!success).then(|| "A file or folder with the name 'b' already exists".into()),
        description: format!("{operation} x"),
        item_count: sources.len() as u32,
    }
}
fn page(entries: Vec<LogEntry>) -> LogPage {
    let mut p = LogPage::default();
    p.show(ts(2026, 11, 14, 0, 0, 0).day_number());
    p.rect = [0.0, 80.0, 1000.0, 700.0];
    p.set_entries(entries, ts(2026, 11, 14, 0, 0, 0).day_number());
    p
}

#[test]
fn filters_match_operation_type_exactly_and_errors_by_failure() {
    let rename = entry("Rename", true, &[r"C:\a\x.txt"]);
    let batch = entry("BatchRename", true, &[r"C:\a\x.txt"]);
    let failed = entry("Delete", false, &[r"C:\a\y.txt"]);
    assert!(Filter::Rename.matches(&rename));
    assert!(!Filter::Rename.matches(&batch));
    assert!(Filter::All.matches(&batch));
    assert!(Filter::Errors.matches(&failed) && !Filter::Errors.matches(&rename));
    assert!(Filter::Delete.matches(&failed));
    let mut p = page(vec![rename, batch, failed]);
    assert_eq!(p.rows.len(), 3);
    assert!(p.set_filter(Filter::Rename));
    assert_eq!(p.rows.iter().map(|r| r.entry).collect::<Vec<_>>(), [0]);
    assert!(p.set_filter(Filter::Errors));
    assert_eq!(p.rows.iter().map(|r| r.entry).collect::<Vec<_>>(), [2]);
    assert!(!p.set_filter(Filter::Errors));
    assert!(p.set_filter(Filter::Copy));
    assert!(p.rows.is_empty());
}

#[test]
fn error_label_counts_and_resets_at_zero() {
    assert_eq!(error_label(&EN, 0), "Errors");
    assert_eq!(error_label(&EN, 3), "Errors (3)");
    assert_eq!(error_label(&ZH, 2), "错误 (2)");
    let mut p = page(vec![entry("Rename", false, &["C:\\x"])]);
    assert_eq!(p.error_count(), 1);
    p.clear_entries(0);
    assert_eq!(p.error_count(), 0);
}

#[test]
fn time_text_today_yesterday_older_and_year_change() {
    let today = ts(2026, 1, 1, 0, 0, 0).day_number();
    assert_eq!(time_text(&ts(2026, 1, 1, 9, 5, 7), today, &EN), "09:05:07");
    assert_eq!(
        time_text(&ts(2025, 12, 31, 23, 59, 59), today, &EN),
        "Yesterday 23:59"
    );
    assert_eq!(
        time_text(&ts(2025, 12, 31, 0, 0, 0), today, &ZH),
        "昨天 00:00"
    );
    assert_eq!(
        time_text(&ts(2025, 12, 30, 8, 1, 0), today, &EN),
        "12/30 08:01"
    );
    // Midnight boundary: 00:00:00 today is today.
    assert_eq!(time_text(&ts(2026, 1, 1, 0, 0, 0), today, &EN), "00:00:00");
}

#[test]
fn glyphs_follow_the_legacy_map() {
    assert_eq!(operation_glyph("Rename"), 0xE8AC);
    assert_eq!(operation_glyph("Copy"), 0xE8C8);
    assert_eq!(operation_glyph("Extract"), 0xE8B7);
    assert_eq!(operation_glyph("NewFolder"), 0xE8B7);
    assert_eq!(operation_glyph("Undo"), 0xE7A7);
    assert_eq!(operation_glyph("Whatever"), 0xE946);
}

#[test]
fn source_lines_full_path_names_and_more() {
    assert_eq!(source_lines(&[r"C:\a\b.txt".into()], &EN), [r"C:\a\b.txt"]);
    let many: Vec<String> = (0..23).map(|i| format!(r"C:\dir\f{i}.txt")).collect();
    let lines = source_lines(&many, &EN);
    assert_eq!(lines.len(), 21);
    assert_eq!(lines[0], "f0.txt");
    assert_eq!(lines[20], "... and 3 more");
    assert_eq!(source_lines(&many[..2], &ZH), ["f0.txt", "f1.txt"]);
    assert_eq!(source_lines(&many, &ZH)[20], "... 及其他3个");
}

#[test]
fn open_folder_target_rule() {
    let mut copy = entry("Copy", true, &[r"C:\src\a.txt"]);
    copy.destination = Some(r"D:\dest".into());
    assert_eq!(open_target(&copy), Some(PathBuf::from(r"D:\dest")));
    let rename = entry("Rename", true, &[r"C:\a\x.txt"]);
    assert_eq!(open_target(&rename), Some(PathBuf::from(r"C:\a")));
    let mut remote_dest = entry("Move", true, &["sftp://host/a.txt"]);
    remote_dest.destination = Some("ftp://host/dir".into());
    assert_eq!(open_target(&remote_dest), None);
    assert_eq!(open_target(&entry("Undo", true, &[])), None);
    assert_eq!(
        open_target(&entry("Delete", true, &["file://C:/x/y.txt"])),
        Some(PathBuf::from("file://C:/x"))
    );
}

#[test]
fn layout_and_hit_testing() {
    let mut p = page(vec![
        entry("Rename", true, &[r"C:\a\x.txt"]),
        entry("Delete", false, &[r"C:\a\y.txt"]),
        entry("Undo", true, &[]),
    ]);
    // Title bar: back at the left, Clear at the right.
    assert_eq!(p.hit(20.0, 100.0), Some(Hit::Back));
    let clear = p.clear_rect();
    assert_eq!(
        p.hit((clear[0] + clear[2]) * 0.5, (clear[1] + clear[3]) * 0.5),
        Some(Hit::Clear)
    );
    assert_eq!(p.hit(500.0, 100.0), None);
    // Filter list: 32 high items with 4 gaps; Errors below the separator.
    let all = p.filter_rect(Filter::All);
    assert_eq!(all, [8.0, 128.0, 192.0, 160.0]);
    assert_eq!(p.filter_rect(Filter::Copy)[1], 164.0);
    let errors = p.filter_rect(Filter::Errors);
    assert_eq!(errors[1], p.filter_rect(Filter::Rename)[3] + 25.0);
    assert_eq!(
        p.hit(50.0, errors[1] + 5.0),
        Some(Hit::Filter(Filter::Errors))
    );
    assert_eq!(p.hit(50.0, errors[1] - 10.0), None);
    // Entries: first row at list top + 8; failed row is taller (error line).
    let r0 = p.row_rect(0).unwrap();
    assert_eq!(r0[..2], [216.0, 128.0]);
    assert_eq!(p.rows[0].height, HEADER_H);
    assert!(p.rows[1].height > HEADER_H);
    assert_eq!(p.hit(400.0, r0[1] + 5.0), Some(Hit::Entry(0)));
    let expand_x = r0[2] - 16.0 - 10.0;
    assert_eq!(p.hit(expand_x, r0[1] + 20.0), Some(Hit::Expand(0)));
    // No paths: no expand button.
    let r2 = p.row_rect(2).unwrap();
    assert_eq!(p.hit(expand_x, r2[1] + 20.0), Some(Hit::Entry(2)));
    assert!(!p.toggle(2));
    // Expanding adds the detail block and an "Open folder" link.
    assert!(p.toggle(0));
    assert_eq!(
        p.rows[0].height,
        HEADER_H + details_height(&p.entries()[0], &EN)
    );
    let r0 = p.row_rect(0).unwrap();
    assert_eq!(p.hit(r0[0] + 60.0, r0[3] - 15.0), Some(Hit::OpenFolder(0)));
    assert_eq!(p.open_target_of(0), Some(PathBuf::from(r"C:\a")));
    assert!(p.toggle(0));
    assert_eq!(p.rows[0].height, HEADER_H);
}

#[test]
fn scroll_clamps_and_keys_move_focus() {
    let entries: Vec<LogEntry> = (0..100)
        .map(|i| entry("Rename", true, &[&format!(r"C:\a\{i}.txt")]))
        .collect();
    let mut p = page(entries);
    let max = p.max_scroll();
    // 100 rows × 40 + 16 padding in a 580 high list.
    assert_eq!(max, 100.0 * HEADER_H + 16.0 - 580.0);
    assert!(p.wheel(-120, 3));
    assert_eq!(p.scroll, 60.0);
    assert!(p.wheel(-30000, 3));
    assert_eq!(p.scroll, max);
    assert!(!p.wheel(-120, 3));
    assert_eq!(p.key(0x24), KeyResult::Handled);
    assert_eq!((p.scroll, p.focus), (0.0, Some(Focus::Entry(0))));
    assert_eq!(p.key(0x28), KeyResult::Handled);
    assert_eq!(p.focus, Some(Focus::Entry(1)));
    assert_eq!(p.key(0x23), KeyResult::Handled);
    assert_eq!((p.scroll, p.focus), (max, Some(Focus::Entry(99))));
    assert_eq!(p.key(0x26), KeyResult::Handled);
    assert_eq!(p.focus, Some(Focus::Entry(98)));
    // Space toggles the focused entry and keeps it visible.
    assert_eq!(p.key(0x20), KeyResult::Handled);
    assert!(p.is_expanded(98));
    let r = p.row_rect(98).unwrap();
    assert!(r[3] <= p.list_rect()[3]);
    // Left: filter list; Down there changes the filter.
    assert_eq!(p.key(0x25), KeyResult::Handled);
    assert_eq!(p.focus, Some(Focus::Filters));
    assert_eq!(p.key(0x28), KeyResult::Filtered);
    assert_eq!(p.filter, Filter::Copy);
    assert_eq!(p.scroll, 0.0);
    assert_eq!(p.key(0x26), KeyResult::Filtered);
    assert_eq!(p.key(0x26), KeyResult::Handled);
    assert_eq!(p.filter, Filter::All);
    // Esc / Backspace close; letters pass to the keymap (no type-ahead here).
    assert_eq!(p.key(0x1B), KeyResult::Close);
    assert_eq!(p.key(0x08), KeyResult::Close);
    assert_eq!(p.key(0x41), KeyResult::Pass);
}

#[test]
fn open_close_and_new_data_reset_page_state() {
    let mut p = page(vec![entry("Rename", true, &[r"C:\a\x.txt"])]);
    p.set_filter(Filter::Errors);
    p.focus = Some(Focus::Filters);
    p.close();
    assert!(!p.open && p.rows.is_empty() && p.filter == Filter::All);
    assert_eq!(p.rect, [0.0, 80.0, 1000.0, 700.0]);
    p.show(1);
    assert!(p.open && !p.loaded);
    p.set_entries(vec![entry("Rename", true, &[r"C:\a\x.txt"])], 1);
    assert!(p.loaded && p.rows.len() == 1);
    p.set_failed();
    assert!(p.failed && p.rows.is_empty());
}

#[test]
fn store_round_trip_newest_first_and_clear() {
    use oriel_ops::action_log::{read_newest, ActionLog, LogEvent};
    use std::sync::mpsc;
    static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "oriel-log-page-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
        NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("ActionLogV2").join("action_log.json");
    let (tx, rx) = mpsc::channel();
    let log = ActionLog::new(path.clone(), move || {
        let _ = tx.send(());
    });
    for name in ["a", "b", "c"] {
        let mut e = entry("Rename", true, &[&format!(r"C:\x\{name}")]);
        e.description = name.into();
        log.append(e);
    }
    log.request(ENTRY_LIMIT);
    rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    let entries = log
        .take_results()
        .into_iter()
        .find_map(|e| match e {
            LogEvent::Entries(e) => Some(e),
            LogEvent::Failed(_) => None,
        })
        .unwrap();
    let mut p = page(Vec::new());
    p.set_entries(entries, 0);
    let order: Vec<_> = p.entries().iter().map(|e| e.description.as_str()).collect();
    assert_eq!(order, ["c", "b", "a"]);
    log.clear();
    assert!(log.shutdown(std::time::Duration::from_secs(5)));
    assert!(read_newest(&path, 10).unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
