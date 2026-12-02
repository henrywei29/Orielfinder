use super::*;
use crate::strings::{EN, ZH};
use oriel_core::{
    session::{Session, TabKind, TabRecord},
    view_mode::ViewMode,
};
use std::{fs, path::PathBuf, time::SystemTime};

fn fixture() -> PathBuf {
    static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let serial = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../build/m59a/tests")
        .join(format!(
            "ui-{}-{serial}-{}",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
    fs::create_dir_all(dir.parent().unwrap()).unwrap();
    fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn menu_uses_localized_rows_literal_ampersands_and_store_order() {
    let dir = fixture();
    let store = NamedWorkspaceStore::new(&dir);
    for strings in [&EN, &ZH] {
        let menu = MenuModel::new(strings, store.list());
        assert_eq!(menu.empty, Some(strings.workspace_empty()));
        assert!(menu.rows.is_empty());
        assert!(matches!(menu.action(1), Some(MenuAction::Save)));
        assert!(menu.action(0).is_none());
    }
    fs::write(
        dir.join("named-workspaces.json"),
        br#"[
          {"id":"two","name":"Travel","tabs":[{"kind":"home"},{"kind":"home"}],
           "createdAt":"2026-11-20T03:50:00.000Z","lastUsedAt":"2026-11-20T03:50:00.000Z"},
          {"id":"one","name":"R&D","tabs":[{"kind":"home"}],
           "createdAt":"2026-11-20T03:00:00.000Z","lastUsedAt":"2026-11-20T04:25:00.000Z"}
        ]"#,
    )
    .unwrap();
    let store = NamedWorkspaceStore::new(&dir);
    let english = MenuModel::new(&EN, store.list());
    assert_eq!(
        english.rows,
        [
            ("R&&D (1 tab)".into(), "one".into()),
            ("Travel (2 tabs)".into(), "two".into()),
        ]
    );
    assert_eq!(english.save, "Save tab layout…\tCtrl+Shift+S");
    assert_eq!(english.verbs, ["Restore", "Rename…", "Delete…"]);
    assert!(matches!(
        english.action(2),
        Some(MenuAction::Restore("one"))
    ));
    assert!(matches!(english.action(3), Some(MenuAction::Rename("one"))));
    assert!(matches!(english.action(7), Some(MenuAction::Delete("two"))));
    assert!(english.action(8).is_none());
    let chinese = MenuModel::new(&ZH, store.list());
    assert_eq!(chinese.rows[0].0, "R&&D (1 个标签)");
    assert_eq!(chinese.title, "工作区");
    assert_eq!(chinese.save, "保存标签布局…\tCtrl+Shift+S");
    assert_eq!(chinese.verbs, ["恢复", "重命名…", "删除…"]);
}

#[test]
fn cancelling_delete_keeps_the_saved_layout_on_disk() {
    let dir = fixture();
    let store = NamedWorkspaceStore::new(&dir);
    let tab = TabRecord {
        id: "home".into(),
        header: "Home".into(),
        path: None,
        kind: TabKind::Home,
        view: ViewMode::Home,
        icon_size: 48,
    };
    let entry = store
        .save(
            "Keep",
            Session {
                tabs: vec![tab],
                active: 0,
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(delete_confirmed(&store, &entry.id, false).unwrap(), None);
    assert_eq!(
        NamedWorkspaceStore::new(&dir).find("Keep"),
        Some(entry.clone())
    );
    assert_eq!(
        delete_confirmed(&store, &entry.id, true).unwrap(),
        Some(true)
    );
    assert!(NamedWorkspaceStore::new(&dir).list().is_empty());
}

#[test]
fn workspace_prompts_and_toasts_are_localized() {
    assert_eq!(EN.sidebar_workspaces(), "Workspaces");
    assert_eq!(EN.workspace_empty(), "No saved workspaces");
    assert_eq!(ZH.workspace_empty(), "没有已保存的工作区");
    assert_eq!(
        EN.workspace_name_dialog(false),
        ["Save tab layout", "Save", "Cancel"]
    );
    assert_eq!(
        ZH.workspace_name_dialog(false),
        ["保存标签布局", "保存", "取消"]
    );
    assert_eq!(
        EN.workspace_name_dialog(true),
        ["Rename workspace", "Rename", "Cancel"]
    );
    assert_eq!(
        ZH.workspace_name_dialog(true),
        ["重命名工作区", "重命名", "取消"]
    );
    assert_eq!(
        EN.workspace_confirm(false, "X"),
        (
            "Overwrite workspace?",
            "A workspace named \"X\" already exists. Overwrite it?".into(),
            "Overwrite",
            "Cancel"
        )
    );
    assert_eq!(
        ZH.workspace_confirm(false, "X"),
        (
            "覆盖工作区？",
            "已存在名为“X”的工作区，是否覆盖？".into(),
            "覆盖",
            "取消"
        )
    );
    assert_eq!(
        EN.workspace_confirm(true, "X"),
        (
            "Delete workspace?",
            "\"X\" will be deleted. This can't be undone.".into(),
            "Delete",
            "Cancel"
        )
    );
    assert_eq!(
        ZH.workspace_confirm(true, "X"),
        (
            "删除工作区？",
            "将删除“X”。此操作无法撤销。".into(),
            "删除",
            "取消"
        )
    );
    use WorkspaceNotice::*;
    for (notice, zh, en) in [
        (NameRequired, "请输入工作区名称", "Enter a workspace name"),
        (
            Exists,
            "已存在同名工作区",
            "A workspace with that name already exists",
        ),
        (Missing, "工作区不存在", "Workspace no longer exists"),
        (Saved, "已保存“X”", "Saved \"X\""),
        (Restored, "已恢复“X”", "Restored \"X\""),
        (Deleted, "已删除“X”", "Deleted \"X\""),
        (
            RestoreFailed,
            "恢复工作区失败",
            "Couldn't restore workspace",
        ),
        (WriteFailed, "无法写入工作区", "Couldn't write workspaces"),
    ] {
        assert_eq!(ZH.workspace_notice(notice, "X"), zh);
        assert_eq!(EN.workspace_notice(notice, "X"), en);
    }
}
