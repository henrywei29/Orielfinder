//! Routing with fake panes (no window): the M4 command target keeps its pane,
//! refreshes reach every pane showing the folder, closed panes drop results.
use super::*;
use crate::pane::edit_ops::{capture, PendingSelect, Want};
use crate::pane::model::FolderModel;
use crate::views::ViewMode;
use crate::workspace::{MultiPane, Workspace};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

mod fairness;

struct Fake {
    id: PaneId,
    folder: PathBuf,
    refreshed: usize,
    selected: Vec<PathBuf>,
}
impl HasId for Fake {
    fn pane_id(&self) -> PaneId {
        self.id
    }
}
fn fake(id: u32, folder: &str) -> Fake {
    Fake {
        id: PaneId(id),
        folder: PathBuf::from(folder),
        refreshed: 0,
        selected: vec![],
    }
}
/// What a real pane does with a task, reduced to bookkeeping.
fn apply(p: &mut Fake, task: PaneTask) {
    match task {
        PaneTask::Select(s) => {
            assert_eq!(s.pane, p.id, "a select reached a pane it does not name");
            if let Want::Path { path, .. } = s.want {
                p.selected.push(path);
            }
        }
        PaneTask::Rename(pane) => assert_eq!(pane, p.id),
        PaneTask::Refresh(folders) => {
            if folders.iter().any(|f| f == &p.folder) {
                p.refreshed += 1;
            }
        }
        PaneTask::Changed(_) => {}
    }
}
fn workspaces(panes: Vec<Fake>) -> Workspaces<Fake> {
    let mut it = panes.into_iter();
    let first = it.next().unwrap();
    let first_id = first.id;
    let mut ws = Workspaces::single(first);
    let mut multi = vec![MultiPane {
        id: first_id,
        bounds: crate::workspace::geometry::floating_initial(1),
        z: 0,
    }];
    for (n, p) in it.enumerate() {
        multi.push(MultiPane {
            id: ws.insert(p),
            bounds: crate::workspace::geometry::floating_initial(n + 2),
            z: n as i32 + 1,
        });
    }
    ws.tabs[0].workspace = Workspace::Multi {
        panes: multi,
        active: first_id,
        layout: Default::default(),
        arrangement: Default::default(),
        col_weights: vec![],
        row_weights: vec![],
    };
    ws
}
fn select(pane: PaneId, folder: &Path, name: &str) -> PaneTask {
    PaneTask::Select(PendingSelect {
        pane,
        folder: folder.to_path_buf(),
        want: Want::Path {
            path: folder.join(name),
            rename: true,
        },
        generation: 0,
        deadline: Instant::now() + Duration::from_secs(5),
    })
}
fn listed(root: &str) -> FolderModel {
    let mut m = FolderModel::new(&crate::strings::EN);
    m.root = root.into();
    m.set_listing(std::sync::Arc::new(oriel_fs::FolderListing {
        entries: vec![],
        directory_mtime: 0,
        timings: Default::default(),
    }));
    m
}

#[test]
fn target_from_pane_a_stays_in_pane_a_after_b_becomes_active() {
    let (a, b) = (PaneId(11), PaneId(12));
    let mut ws = workspaces(vec![fake(11, r"C:\a"), fake(12, r"C:\b")]);
    assert_eq!(ws.active_id(), a);
    // The command target is captured in A at trigger time…
    let target = capture(a, ViewMode::Details, None, &listed(r"C:\a")).unwrap();
    assert_eq!(target.pane, a);
    // …then the user clicks into B before the job finishes.
    assert!(ws.activate(b));
    assert_eq!(ws.active_id(), b);
    let dropped = deliver(
        &mut ws,
        vec![select(target.pane, &target.folder, "新建文件夹")],
        apply,
    );
    assert_eq!(dropped, 0);
    assert_eq!(
        ws.get(a).unwrap().selected,
        vec![PathBuf::from(r"C:\a\新建文件夹")]
    );
    assert!(
        ws.get(b).unwrap().selected.is_empty(),
        "never the active pane"
    );
}

#[test]
fn miller_column_target_survives_activation_of_the_third_pane() {
    let a = PaneId(11);
    let mut ws = workspaces(vec![
        fake(11, r"C:\a\child"),
        fake(12, r"C:\b"),
        fake(13, r"C:\c"),
    ]);
    let upper = listed(r"C:\a");
    let paths = [PathBuf::from(r"C:\a"), PathBuf::from(r"C:\a\child")];
    let target = capture(a, ViewMode::MillerColumns, Some((0, &paths)), &upper).unwrap();
    assert_eq!(
        (target.pane, target.folder.as_path()),
        (a, Path::new(r"C:\a"))
    );
    assert!(ws.activate(PaneId(13)));
    let task = select(target.pane, &target.folder, "new");
    assert_eq!(deliver(&mut ws, vec![task], apply), 0);
    assert_eq!(ws.get(a).unwrap().selected, [PathBuf::from(r"C:\a\new")]);
    assert!(ws.get(PaneId(12)).unwrap().selected.is_empty());
    assert!(ws.get(PaneId(13)).unwrap().selected.is_empty());
}

#[test]
fn refresh_hits_every_pane_showing_the_folder() {
    let mut ws = workspaces(vec![
        fake(21, r"C:\x"),
        fake(22, r"C:\y"),
        fake(23, r"C:\x"),
    ]);
    deliver(
        &mut ws,
        vec![PaneTask::Refresh(vec![PathBuf::from(r"C:\x")])],
        apply,
    );
    let counts: Vec<usize> = [21, 22, 23]
        .iter()
        .map(|&i| ws.get(PaneId(i)).unwrap().refreshed)
        .collect();
    assert_eq!(counts, vec![1, 0, 1]);
}

#[test]
fn result_for_a_closed_pane_is_dropped() {
    let (a, b) = (PaneId(31), PaneId(32));
    let mut ws = workspaces(vec![fake(31, r"C:\a"), fake(32, r"C:\b")]);
    assert!(ws.activate(b));
    assert!(ws.remove(a).is_some());
    let dropped = deliver(&mut ws, vec![select(a, Path::new(r"C:\a"), "x")], apply);
    assert_eq!(dropped, 1);
    assert!(ws.get(b).unwrap().selected.is_empty());
    // A worker wake naming the closed pane resolves to nothing; the window ignores it.
    assert_eq!(wake_target(&ws, a.wparam()), None);
    assert_eq!(wake_target(&ws, b.wparam()), Some(b));
    assert_eq!(wake_target(&ws, PaneId::WINDOW.wparam()), None);
    assert_eq!(wake_target(&ws, usize::MAX), None);
}

#[test]
fn workspace_model_single_classic_multi() {
    let mut ws = Workspaces::single(fake(41, r"C:\a"));
    assert_eq!(ws.tabs.len(), 1);
    assert_eq!(ws.visible(), vec![PaneId(41)]);
    assert!(!ws.activate(PaneId(99)), "foreign ids are ignored");
    let right = ws.insert(fake(42, r"C:\b"));
    ws.tabs[0].workspace = Workspace::Classic {
        left: PaneId(41),
        right,
        ratio: 0.5,
        active: crate::workspace::Side::Left,
    };
    assert_eq!(ws.active_id(), PaneId(41));
    assert!(ws.activate(right));
    assert_eq!(ws.active_id(), right);
    assert_eq!(ws.visible(), vec![PaneId(41), right]);
    let tab = ws.push_tab(Workspace::Single(PaneId(41)));
    assert_ne!(tab, ws.tabs[0].id);
    assert_eq!(ws.ids(), vec![PaneId(41), right]);
    // Ids are never reused within a process run.
    let (x, y) = (PaneId::next(), PaneId::next());
    assert!(y.0 > x.0 && x != PaneId::WINDOW);
}

#[test]
fn generation_tags_round_trip_and_inbox_sorts_by_pane() {
    for (pane, generation) in [
        (PaneId(1), 0),
        (PaneId(7), 12345),
        (PaneId(u32::MAX >> 8), (1 << 40) - 1),
    ] {
        assert_eq!(untag(tag(pane, generation)), (pane, generation));
    }
    let mut inbox = Inbox::default();
    inbox.push(PaneId(2), "b1");
    inbox.push(PaneId::WINDOW, "w");
    inbox.push(PaneId(3), "c");
    inbox.push(PaneId(2), "b2");
    assert_eq!(inbox.waiting(), vec![PaneId(2), PaneId(3)]);
    assert_eq!(inbox.take_for(PaneId(2)), vec!["b1", "w", "b2"]);
    assert_eq!(inbox.waiting(), vec![PaneId(3)]);
    inbox.discard(PaneId(3));
    assert!(inbox.waiting().is_empty());
    assert!(inbox.take_for(PaneId(3)).is_empty());
}
