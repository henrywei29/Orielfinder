use oriel_ui::views::miller::{column_paths, column_width, open_offset};
use std::path::Path;

#[test]
fn deep_path_keeps_the_root_and_last_eight_levels() {
    let path = Path::new(r"C:\a\b\c\d\e\f\g\h\i\j");
    let columns = column_paths(path);
    assert_eq!(columns.len(), 9);
    assert_eq!(columns[0], Path::new(r"C:\"));
    assert_eq!(columns[1], Path::new(r"C:\a\b\c"));
    assert_eq!(columns[8], path);
}

#[test]
fn opening_alignment_and_width_limits_match_the_column_rules() {
    assert_eq!(open_offset(&[200.0, 220.0, 150.0], 0, 25.0), 25.0);
    assert_eq!(open_offset(&[200.0, 220.0, 150.0], 1, 25.0), 420.0);
    assert_eq!(open_offset(&[200.0, 220.0, 150.0], 2, 25.0), 200.0);
    assert_eq!(column_width(100.0, false), 150.0);
    assert_eq!(column_width(100.0, true), 120.0);
    assert_eq!(column_width(900.0, true), 600.0);
}
