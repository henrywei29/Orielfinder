use oriel_ops::{
    history::{History, Op},
    name::{validate, NameError},
    rename::{rename, RenameError, RenameOutcome, RenameRecord},
};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::var_os("ORIEL_TEST_TMP")
            .map(PathBuf::from)
            .inspect(|p| {
                assert!(
                    p.starts_with(r"D:\codex\m4-tests")
                        || p.starts_with(
                            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                                .parent()
                                .unwrap()
                                .parent()
                                .unwrap()
                                .join("build/m86-tmp")
                        ),
                    "ORIEL_TEST_TMP must stay under D:/codex/m4-tests or workspace build/m86-tmp"
                )
            })
            .unwrap_or_else(|| PathBuf::from(r"D:\codex\m4-tests"))
            .join(format!(
                "oriel-ops-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn validation_table() {
    let mut errors = vec![
        (" \t ".to_owned(), NameError::Empty),
        (".".into(), NameError::Dots),
        (" .. ".into(), NameError::Dots),
        ("name. ".into(), NameError::TrailingDot),
        ("a".repeat(256), NameError::TooLong),
        ("😀".repeat(128), NameError::TooLong),
    ];
    for c in "<>:\"/\\|?*".chars().chain('\0'..='\u{1f}') {
        errors.push((format!("a{c}b"), NameError::IllegalChar(c)));
    }
    for name in [
        "CON",
        "prn",
        "Aux",
        "NUL",
        "con.txt",
        "Nul .txt",
        "COM¹",
        "com².txt",
        "LPT³.dat",
    ] {
        errors.push((name.into(), NameError::Reserved));
    }
    for prefix in ["COM", "lpt"] {
        for n in 0..=9 {
            errors.push((format!("{prefix}{n}.ext"), NameError::Reserved));
        }
        for n in ['¹', '²', '³'] {
            errors.push((format!("{prefix}{n}.ext"), NameError::Reserved));
        }
    }
    for (name, expected) in errors {
        assert_eq!(validate(&name), Err(expected), "{name:?}");
    }
    for name in [
        ".gitignore".into(),
        "a..b".into(),
        "中文".into(),
        "😀.txt".into(),
        "a".repeat(255),
        format!("{}a", "😀".repeat(127)),
        "con_x.txt".into(),
        "COM10".into(),
    ] {
        assert_eq!(validate(&format!(" {name}\t")), Ok(name));
    }
}

fn renamed(result: Result<RenameOutcome, RenameError>) -> RenameRecord {
    match result.unwrap() {
        RenameOutcome::Renamed(record) => record,
        RenameOutcome::Unchanged => panic!("expected rename"),
    }
}

#[test]
fn file_folder_rename_and_undo() {
    let tmp = Temp::new();
    for is_dir in [false, true] {
        let source = tmp.0.join(if is_dir { "folder" } else { "file.txt" });
        if is_dir {
            fs::create_dir(&source).unwrap();
            fs::write(source.join("child"), b"kept").unwrap();
        } else {
            fs::write(&source, b"kept").unwrap();
        }
        let record = renamed(rename(&source, " renamed "));
        assert_eq!(record.is_dir, is_dir);
        assert_eq!(record.old_name(), source.file_name().unwrap());
        assert_eq!(record.new_name(), "renamed");
        assert!(!source.exists());
        let reverse = record.undo().unwrap();
        assert_eq!(reverse.new_path, source);
        assert!(!record.new_path.exists());
        assert_eq!(
            fs::read(if is_dir { source.join("child") } else { source }).unwrap(),
            b"kept"
        );
    }
}

#[test]
fn conflicts_and_missing_sources_are_typed() {
    let tmp = Temp::new();
    let source = tmp.0.join("a");
    assert_eq!(rename(&source, "b"), Err(RenameError::SourceMissing));
    assert_eq!(rename(&source, "a"), Ok(RenameOutcome::Unchanged));
    assert_eq!(
        rename(&source, "bad?"),
        Err(RenameError::Invalid(NameError::IllegalChar('?')))
    );
    fs::write(&source, b"source").unwrap();
    fs::write(tmp.0.join("b"), b"target").unwrap();
    assert_eq!(rename(&source, "b"), Err(RenameError::NameTaken));
    assert_eq!(fs::read(&source).unwrap(), b"source");
    assert_eq!(fs::read(tmp.0.join("b")).unwrap(), b"target");
    let record = renamed(rename(&source, "c"));
    fs::write(&source, b"different").unwrap();
    assert_eq!(record.undo(), Err(RenameError::UndoNameTaken));
    assert_eq!(fs::read(&record.new_path).unwrap(), b"source");
    fs::remove_file(&record.new_path).unwrap();
    assert_eq!(record.undo(), Err(RenameError::UndoItemMissing));
}

#[test]
fn case_only_rename_and_undo_change_disk_spelling() {
    let tmp = Temp::new();
    let source = tmp.0.join("a.txt");
    fs::write(&source, b"kept").unwrap();
    let record = renamed(rename(&source, "A.TXT"));
    assert_eq!(
        fs::read_dir(&tmp.0)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .file_name(),
        "A.TXT"
    );
    record.undo().unwrap();
    assert_eq!(
        fs::read_dir(&tmp.0)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .file_name(),
        "a.txt"
    );
    assert_eq!(fs::read(source).unwrap(), b"kept");
}

#[test]
fn history_is_lifo_capped_at_fifty() {
    let mut history = History::default();
    assert!(history.is_empty());
    for n in 0..55 {
        history.push(Op::Rename(RenameRecord {
            old_path: PathBuf::from(n.to_string()),
            new_path: PathBuf::from("new"),
            is_dir: false,
        }));
    }
    assert_eq!(history.len(), 50);
    for n in (5..55).rev() {
        let Some(Op::Rename(record)) = history.pop_undo() else {
            panic!("missing entry")
        };
        assert_eq!(record.old_path, PathBuf::from(n.to_string()));
    }
    assert!(history.pop_undo().is_none());
}
