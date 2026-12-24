//! Passwords belong to the live page. Neither the editor nor the retained
//! extraction jobs are part of a navigation entry or a transferable tab.
use super::{ops::ExtractBatch, Pane, PaneContext};
use crate::window::{
    password::{WM_READY, WM_SYNC},
    platform,
};
use oriel_fs::{
    archive::{self, staging::Error},
    remote::Secret,
    ErrorKind,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
};

#[derive(Default)]
pub(crate) struct State {
    work: Option<Work>,
    pub pending: Option<ExtractBatch>,
    pub restore: Option<Secret>,
    pub attempted: bool,
    pub epoch: u64,
    pub history: Option<super::navigation::Commit>,
}

struct Work {
    path: PathBuf,
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Reply>,
}
impl Drop for Work {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
struct Reply {
    result: Result<Option<String>, Error>,
    secret: Option<Secret>,
    silent: bool,
}
fn nested(path: &Path) -> bool {
    oriel_core::location::archive_location(path).is_some_and(|l| {
        l.inner()
            .split('/')
            .any(|n| oriel_core::location::is_browsable_archive_name(n, false))
    })
}
pub(crate) fn same_archive(a: &Path, b: &Path) -> bool {
    let root = |p: &Path| {
        oriel_core::location::archive_location(p)
            .map_or_else(|| p.to_owned(), |l| PathBuf::from(l.uri_prefix()))
    };
    super::model::same_folder(&root(a), &root(b))
}
fn check(
    path: &Path,
    mut candidates: Vec<Secret>,
    silent: bool,
    cancel: impl Fn() -> bool,
) -> Reply {
    let mut secret = None;
    let result = (|| {
        while let Some(value) = candidates.pop() {
            if cancel() {
                return Err(Error::Cancelled);
            }
            let result = archive::unlock(path, &value, &cancel);
            if silent && matches!(result, Err(Error::WrongPassword)) {
                continue;
            }
            secret = Some(value);
            match result {
                Ok(()) => break,
                Err(Error::ArchiveEncrypted) => {
                    return archive::needs_password(path, &cancel);
                }
                Err(e) => return Err(e),
            }
        }
        archive::needs_password(path, &cancel)
    })();
    Reply {
        result,
        secret,
        silent,
    }
}
fn error_kind(error: Error) -> ErrorKind {
    match error {
        Error::Folder(k) => k,
        Error::NotFound => ErrorKind::FolderNotFound,
        Error::System(c) => oriel_fs::FsError::from_win32(c as u32, false).kind,
        Error::ArchiveCorrupt => ErrorKind::ArchiveCorrupt,
        _ => ErrorKind::LoadFailed,
    }
}
pub(super) fn auto_focus(
    active: bool,
    restoring: bool,
    refresh: bool,
    child: Option<bool>,
) -> bool {
    active && !restoring && !refresh && child.unwrap_or(true)
}

pub(crate) struct Boxes {
    pub field: [f32; 4],
    pub button: [f32; 4],
    pub clip: [f32; 4],
    pub sliding: bool,
}
pub(crate) fn intersection(a: [f32; 4], b: [f32; 4]) -> Option<[f32; 4]> {
    let r = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    (r[2] > r[0] && r[3] > r[1]).then_some(r)
}
impl Boxes {
    pub fn visible(&self) -> Option<[f32; 4]> {
        if self.sliding {
            None
        } else {
            intersection(self.field, self.clip)
        }
    }
}
impl super::PaneState {
    pub(crate) fn password_boxes(&self, scale: f32) -> Option<Boxes> {
        if self.location != super::special::Location::Folder
            || !self.model.panel.encrypted()
            || self.navigation.loading.is_some()
            || self.search.active()
            || self.log_page.open
        {
            return None;
        }
        if self.views.mode == oriel_core::view_mode::ViewMode::MillerColumns {
            let view = &self.views.miller;
            let i = view.current_index();
            let [field, button] = view.password_boxes(i)?;
            Some(Boxes {
                field,
                button,
                clip: view.column_body(i)?,
                sliding: view.scrolling_x() || view.entrance_active(),
            })
        } else {
            let panel = &self.model.panel;
            Some(Boxes {
                field: panel.field()?.map(|v| v * scale),
                button: panel.retry_rect().map(|v| v * scale),
                clip: self.views.active().body(),
                sliding: false,
            })
        }
    }
}
impl Pane<'_> {
    pub(crate) fn blur_password(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.model.panel.encrypted() {
            self.s.password.restore = None;
            self.s.password.epoch = self.s.password.epoch.wrapping_add(1);
            let page = &mut self.s.model.panel.password;
            if page.busy {
                self.s.password.work = None;
                page.busy = false;
            }
            page.focus = false;
            page.button = false;
            page.request_focus = false;
            let _ = platform::post(ctx.hwnd, WM_SYNC);
        }
    }
    pub(crate) fn leave_password(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.model.panel.error == Some(ErrorKind::ArchiveEncrypted)
            || self.s.password.pending.is_some()
            || self.s.password.attempted
            || self.s.password.history.is_some()
        {
            let epoch = self.s.password.epoch.wrapping_add(1);
            self.s.password = State {
                epoch,
                ..Default::default()
            };
            self.s.model.panel.password = Default::default();
            let _ = platform::post(ctx.hwnd, WM_SYNC);
        }
    }
    pub(crate) fn cancel_password(&mut self, ctx: &mut PaneContext<'_>) {
        self.s.password.work = None;
        self.s.password.restore = None;
        let page = &mut self.s.model.panel.password;
        page.busy = false;
        page.request_focus = ctx.active;
        ctx.changed(true);
    }
    pub(crate) fn begin_password(&mut self, ctx: &mut PaneContext<'_>, secret: Option<Secret>) {
        if !self.s.model.panel.encrypted() || self.s.navigation.loading.is_some() {
            return;
        }
        let silent = secret.is_none();
        let candidates = match secret {
            Some(value) => vec![value],
            None => self
                .s
                .password
                .pending
                .as_ref()
                .filter(|b| !b.retry)
                .map(|b| b.passwords.iter().map(Secret::duplicate).collect())
                .unwrap_or_default(),
        };
        let path = self.s.navigation.current.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        self.s.password.work = Some(Work {
            path: path.clone(),
            cancel: cancel.clone(),
            rx,
        });
        let wake = crate::workspace::Wake::new(self.s.load.wake.window.clone(), self.s.id);
        let page = &mut self.s.model.panel.password;
        page.busy = !candidates.is_empty();
        page.button = false;
        if !silent {
            page.wrong = false;
        }
        if std::thread::Builder::new()
            .name("archive-password".into())
            .spawn(move || {
                let reply = check(&path, candidates, silent, || cancel.load(Ordering::Acquire));
                if tx.send(reply).is_ok() {
                    wake.post(WM_READY);
                }
            })
            .is_err()
        {
            self.leave_password(ctx);
            self.s.model.set_folder_error(ErrorKind::LoadFailed);
        }
        ctx.changed(true);
    }
    pub(crate) fn password_ready(&mut self, ctx: &mut PaneContext<'_>) -> Option<PathBuf> {
        // Each attempt owns a fresh channel. A late wake can only drain the
        // current receiver, never a result from a cancelled page.
        let work = self.s.password.work.as_ref()?;
        let Reply {
            result,
            secret,
            silent,
        } = work.rx.try_recv().ok()?;
        let path = work.path.clone();
        self.s.password.work = None;
        if self.s.navigation.current != path
            || self.s.navigation.loading.is_some()
            || !self.s.model.panel.encrypted()
        {
            return None;
        }
        let page = &mut self.s.model.panel.password;
        page.busy = false;
        ctx.changed(true);
        match result {
            Err(Error::WrongPassword | Error::ArchiveEncrypted) => {
                page.wrong = true;
                page.request_focus = ctx.active;
                if !silent && ctx.active {
                    self.s.password.restore = secret;
                }
            }
            Err(Error::Cancelled) => {}
            Err(e) => {
                self.leave_password(ctx);
                self.s.model.set_folder_error(error_kind(e));
            }
            Ok(Some(name)) => {
                let submitted = secret.is_some();
                if submitted {
                    page.wrong = page.layer.as_ref() == Some(&name) || !nested(&path);
                    page.request_focus = ctx.active;
                    if page.wrong && !silent && ctx.active {
                        self.s.password.restore = secret;
                    }
                }
                let advanced = submitted && !page.wrong;
                page.layer = nested(&path).then_some(name);
                if advanced {
                    return Some(path);
                }
            }
            Ok(None) => {
                if let Some(mut batch) = self.s.password.pending.take() {
                    if let Some(value) = secret.filter(|_| !silent) {
                        batch.passwords.push(value);
                    }
                    batch.retry = true;
                    let dest = batch.jobs.front()?.destination()?;
                    self.request_folder(ctx, dest, None);
                    self.next_extract(ctx, batch);
                } else {
                    self.s.password.attempted = true;
                    self.request_refresh(ctx, false);
                    let _ = platform::post(ctx.hwnd, WM_SYNC);
                }
                return Some(path);
            }
        }
        if ctx.active && self.s.model.panel.password.wrong {
            crate::window::uia::notify(
                self.s
                    .model
                    .strings
                    .t(oriel_core::catalogue::Key::ArchivePasswordWrong),
            );
        }
        None
    }
    pub(crate) fn show_extract(&mut self, ctx: &mut PaneContext<'_>, mut batch: ExtractBatch) {
        let Some(source) = batch.source() else { return };
        let path = oriel_core::location::archive_location(source)
            .and_then(|l| l.parent().map(PathBuf::from))
            .or_else(|| oriel_core::location::local_zip_root(source, false))
            .unwrap_or_else(|| source.to_owned());
        self.leave_password(ctx);
        self.leave_special(ctx);
        if self.s.search.active() {
            self.cancel_search(ctx, false);
        }
        self.cancel_miller_open(ctx);
        self.s.miller.open = None;
        self.s.load.loader.cancel();
        self.s.load.generation = 0;
        self.s.load.fallback = None;
        self.s.load.initial_error = None;
        self.s.navigation.fail();
        self.s.navigation.begin(path.clone(), None);
        self.accept_error(
            ctx,
            path,
            oriel_fs::FsError {
                kind: ErrorKind::ArchiveEncrypted,
                raw_code: 0,
            },
        );
        batch.owner = Some(self.s.id);
        let page = &mut self.s.model.panel.password;
        page.extract = true;
        page.wrong = batch.retry;
        page.request_focus = ctx.active;
        let reuse = !batch.retry && !batch.passwords.is_empty();
        self.s.password.pending = Some(batch);
        if reuse {
            self.begin_password(ctx, None);
        }
        ctx.changed(true);
    }
    pub(crate) fn refresh_unlocked_archive(
        &mut self,
        ctx: &mut PaneContext<'_>,
        path: &Path,
        origin: usize,
    ) {
        if self.s.id.wparam() != origin
            && self.s.model.panel.encrypted()
            && self.s.navigation.loading.is_none()
            && self.s.password.pending.is_none()
            && same_archive(&self.s.navigation.current, path)
        {
            self.request_refresh(ctx, false);
        }
    }
    pub(crate) fn password_evicted(&mut self, ctx: &mut PaneContext<'_>) {
        if self.s.navigation.loading.is_some()
            || self.s.model.panel.encrypted()
            || oriel_core::location::archive_location(&self.s.navigation.current).is_none()
        {
            return;
        }
        self.s.password.attempted = true;
        self.request_refresh(ctx, false);
    }
    pub(super) fn encrypted_page(&mut self, ctx: &mut PaneContext<'_>, focus: bool) {
        let page = &mut self.s.model.panel.password;
        page.wrong = std::mem::take(&mut self.s.password.attempted);
        page.request_focus = focus || (page.wrong && ctx.active);
        if page.wrong && ctx.active {
            crate::window::uia::notify(self.s.model.strings.t(page.hint()));
        }
        if nested(&self.s.navigation.current) {
            self.begin_password(ctx, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../oriel-fs/tests/fixtures/encrypted")
            .join(name)
    }
    // Public test vectors shared with oriel-fs::archive::staging_tests.
    fn sample() -> Secret {
        Secret::new("oriel-123".into())
    }

    #[test]
    fn archive_password_fixture_rejects_then_accepts_and_reuses() {
        let path = fixture("aes128.zip");
        let miss = check(&path, vec![Secret::default()], false, || false);
        assert_eq!(miss.result, Err(Error::WrongPassword));
        assert!(miss.secret.is_some());
        assert_eq!(
            check(&path, vec![sample()], false, || true).result,
            Err(Error::Cancelled)
        );
        let ok = check(&path, vec![sample()], false, || false);
        assert_eq!(ok.result, Ok(None));
        assert!(archive::is_unlocked(&path));
        let reuse = check(
            &fixture("aes192.zip"),
            vec![ok.secret.unwrap(), Secret::default()],
            true,
            || false,
        );
        assert_eq!(reuse.result, Ok(None));
        assert!(reuse.silent);
    }
    #[test]
    fn archive_password_disk_nested_two_layers() {
        let outer = fixture("nested-locked.zip");
        let path = PathBuf::from(format!("archive://{}/aes256.zip", outer.display()));
        assert_eq!(
            check(&path, vec![], true, || false).result,
            Ok(Some("nested-locked.zip".into()))
        );
        assert_eq!(
            check(&path, vec![Secret::new("outer-456".into())], false, || {
                false
            })
            .result,
            Ok(Some("aes256.zip".into()))
        );
        assert_eq!(
            check(&path, vec![Secret::new("oriel-123".into())], false, || {
                false
            })
            .result,
            Ok(None)
        );
    }

    fn wait_for(
        p: &mut Pane<'_>,
        ctx: &mut PaneContext<'_>,
        mut done: impl FnMut(&mut Pane<'_>, &mut PaneContext<'_>) -> bool,
    ) {
        let start = std::time::Instant::now();
        while !done(p, ctx) {
            assert!(start.elapsed() < std::time::Duration::from_secs(10));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    #[test]
    fn archive_password_disk_page_retry_cancel_history_and_stale_result() {
        crate::window::marquee_tests::with_pane(|pane, ctx| {
            let dir = oriel_core::test_root::TestDir::new("tmp", "password-navigation");
            let src = dir.path().join("a.zip");
            std::fs::copy(fixture("aes256.zip"), &src).unwrap();
            let path = oriel_core::location::local_zip_root(&src, false).unwrap();
            let mut p = pane.as_pane();
            let start = p.s.navigation.current.clone();
            p.s.navigation.commit(start).unwrap();
            let before = p.s.navigation.entries().len();
            let mut other =
                crate::pane::current_folder_tests::pane(crate::views::ViewMode::Details, false);
            let mut background = other.as_pane();
            ctx.active = false;
            background.request_folder(ctx, path.clone(), None);
            wait_for(&mut background, ctx, |other, c| {
                other.poll_folder(c);
                other.s.model.panel.encrypted()
            });
            assert!(!background.s.model.panel.password.request_focus);
            ctx.active = true;
            p.request_folder(ctx, path.clone(), None);
            wait_for(&mut p, ctx, |p, c| {
                p.poll_folder(c);
                p.s.model.panel.encrypted()
            });
            assert_eq!(p.s.navigation.entries().len(), before + 1);
            assert!(p.s.model.panel.password.request_focus);
            p.begin_password(ctx, Some(Secret::default()));
            p.cancel_password(ctx);
            assert!(!p.s.model.panel.password.busy);
            p.begin_password(ctx, Some(Secret::default()));
            wait_for(&mut p, ctx, |p, c| {
                p.password_ready(c);
                p.s.model.panel.password.wrong
            });
            assert!(p.s.password.restore.is_some());
            assert_eq!(p.s.navigation.current, path);
            // Enter outside the field goes to it. A reload would drop the page.
            p.s.model.panel.password.request_focus = false;
            ctx.ui
                .input
                .focus(&ctx.ui.tree, Some(ctx.ui.content), false);
            assert!(p.browse_key(
                ctx,
                crate::command::KeyChord {
                    vk: 13,
                    ctrl: false,
                    alt: false,
                    shift: false,
                }
            ));
            assert!(p.s.model.panel.password.request_focus);
            assert!(p.s.navigation.loading.is_none());
            p.begin_password(ctx, Some(sample()));
            wait_for(&mut p, ctx, |p, c| p.password_ready(c).is_some());
            wait_for(&mut p, ctx, |p, c| {
                p.poll_folder(c);
                p.s.model.listing.is_some()
            });
            assert_eq!(p.s.navigation.entries().len(), before + 1);
            assert_eq!(p.s.navigation.current, path);
            assert!(p.s.navigation.can_back());
            ctx.active = false;
            background.refresh_unlocked_archive(ctx, &path, p.s.id.wparam());
            wait_for(&mut background, ctx, |other, c| {
                other.poll_folder(c);
                other.s.model.listing.is_some()
            });
            assert!(!background.s.model.panel.password.request_focus);
            background.shutdown(ctx);
            ctx.active = true;
            p.s.model.set_folder_error(ErrorKind::ArchiveEncrypted);
            p.s.password.attempted = true;
            p.encrypted_page(ctx, false);
            assert!(p.s.model.panel.password.wrong);
            p.begin_password(ctx, Some(sample()));
            p.request_folder(ctx, dir.path().into(), None);
            assert!(p.s.password.work.is_none());
            assert!(p.password_ready(ctx).is_none());
        });
    }

    #[test]
    fn archive_password_disk_miller_keyboard_enters_once_and_returns() {
        crate::window::marquee_tests::with_pane(|_, ctx| {
            let press = |p: &mut Pane<'_>, ctx: &mut PaneContext<'_>, vk| {
                assert!(p.miller_key(
                    ctx,
                    crate::command::KeyChord {
                        vk,
                        ctrl: false,
                        alt: false,
                        shift: false,
                    }
                ));
            };
            let loaded = |p: &mut Pane<'_>, c: &mut PaneContext<'_>| {
                p.poll_folder(c);
                p.s.navigation.loading.is_none()
            };
            for (stage, vk) in [("pending", 13), ("loading", 0x27), ("open", 13)] {
                for kind in ["plain", "locked", "unlocked", "broken"] {
                    let dir = oriel_core::test_root::TestDir::new("tmp", "miller-key");
                    let src = dir.path().join("selected.zip");
                    let path = oriel_core::location::local_zip_root(&src, false).unwrap();
                    if kind == "broken" {
                        std::fs::write(&src, b"broken").unwrap();
                    } else {
                        let name = if kind == "plain" {
                            "nested.zip"
                        } else {
                            "aes256.zip"
                        };
                        std::fs::copy(fixture(name), &src).unwrap();
                        if kind == "unlocked" {
                            assert_eq!(
                                check(&path, vec![sample()], false, || false).result,
                                Ok(None)
                            );
                        }
                    }
                    let mut owned = crate::pane::current_folder_tests::pane(
                        crate::views::ViewMode::MillerColumns,
                        false,
                    );
                    let mut p = owned.as_pane();
                    p.layout(ctx);
                    p.request_folder(ctx, dir.path().into(), None);
                    wait_for(&mut p, ctx, loaded);
                    let parent = p.s.views.miller.active_index();
                    let before = p.s.navigation.entries().len();
                    press(&mut p, ctx, 0x24); // Home selects the ZIP and arms the delay.
                    let selected = p.s.model.selection.selected.clone();
                    assert_eq!(selected.len(), 1);
                    if stage != "pending" {
                        p.open_miller_column(ctx, dir.path().into(), path.clone(), false, false);
                        if stage == "open" {
                            wait_for(&mut p, ctx, loaded);
                        } else {
                            assert_eq!(p.s.navigation.loading.as_ref(), Some(&path));
                        }
                    }
                    assert_eq!(p.s.views.miller.active_index(), parent);
                    assert!(!p.s.model.panel.password.request_focus);
                    let generation = p.s.load.generation;
                    press(&mut p, ctx, vk);
                    if stage != "pending" {
                        assert_eq!(p.s.load.generation, generation);
                    }
                    wait_for(&mut p, ctx, loaded);
                    assert_eq!(p.s.navigation.current, path);
                    assert_eq!(p.s.navigation.entries().len(), before + 1);
                    assert_eq!(
                        p.s.views.miller.active_index(),
                        parent + 1,
                        "{stage} {kind}"
                    );
                    assert_eq!(p.s.model.panel.password.request_focus, kind == "locked");
                    if kind == "broken" {
                        assert!(p.s.model.load_error);
                    } else if kind != "locked" {
                        let first = p.s.model.indices[0];
                        assert_eq!(p.s.model.selection.selected, [first].into());
                        if kind == "unlocked" {
                            press(&mut p, ctx, 0x28);
                            assert_eq!(p.s.model.selection.focus, Some(p.s.model.indices[1]));
                            press(&mut p, ctx, 0x26);
                            assert_eq!(p.s.model.selection.focus, Some(first));
                        }
                    }
                    press(&mut p, ctx, 0x25);
                    assert_eq!(p.s.views.miller.active_index(), parent);
                    assert_eq!(p.interaction_model().selection.selected, selected);
                    assert_eq!(p.s.navigation.entries().len(), before + 1);
                    p.shutdown(ctx);
                }
            }
        });
    }

    #[test]
    fn archive_password_disk_miller_column_unlocks_in_place() {
        crate::window::marquee_tests::with_pane(|_, ctx| {
            let dir = oriel_core::test_root::TestDir::new("tmp", "password-miller");
            for typed in [true, false] {
                // Unlocking is process wide: one file for each case.
                let src = dir.path().join(format!("column-{typed}.zip"));
                std::fs::copy(fixture("aes256.zip"), &src).unwrap();
                let path = oriel_core::location::local_zip_root(&src, false).unwrap();
                let mut owned = crate::pane::current_folder_tests::pane(
                    crate::views::ViewMode::MillerColumns,
                    false,
                );
                let mut p = owned.as_pane();
                p.layout(ctx);
                p.request_folder(ctx, dir.path().into(), None);
                wait_for(&mut p, ctx, |p, c| {
                    p.poll_folder(c);
                    p.s.model.listing.is_some()
                });
                p.miller_open_archive(ctx, dir.path().into(), path.clone());
                wait_for(&mut p, ctx, |p, c| {
                    p.poll_folder(c);
                    p.s.model.panel.encrypted()
                });
                let settle = |p: &mut Pane<'_>, ctx: &mut PaneContext<'_>| {
                    wait_for(p, ctx, |p, c| {
                        p.scroll_tick(c);
                        !p.s.views.miller.scrolling_x()
                    });
                    // A tick moves the strip, a layout pass moves the columns.
                    p.layout(ctx);
                };
                settle(&mut p, ctx);
                let view = &p.s.views.miller;
                let index = view.current_index();
                assert_eq!(view.active_index(), index);
                let left = view.column_body(index).unwrap()[0];
                if typed {
                    p.begin_password(ctx, Some(sample()));
                    wait_for(&mut p, ctx, |p, c| p.password_ready(c).is_some());
                } else {
                    let model = &mut p.s.model;
                    p.s.views.miller.activate_column(index - 1, model);
                    // Another pane got the password.
                    assert_eq!(
                        check(&path, vec![sample()], false, || false).result,
                        Ok(None)
                    );
                    p.refresh_unlocked_archive(ctx, &path, usize::MAX);
                }
                wait_for(&mut p, ctx, |p, c| {
                    p.poll_folder(c);
                    p.s.model.listing.is_some()
                });
                settle(&mut p, ctx);
                let view = &p.s.views.miller;
                assert_eq!(view.current_index(), index);
                assert_eq!(view.active_index(), if typed { index } else { index - 1 });
                assert_eq!(view.column_body(index).unwrap()[0], left);
                p.shutdown(ctx);
            }
        });
    }

    #[test]
    fn archive_password_disk_extract_queue_retry_and_close() {
        crate::window::marquee_tests::with_pane(|pane, ctx| {
            let dir = oriel_core::test_root::TestDir::new("tmp", "password-batch");
            let dest = dir.path().join("out");
            std::fs::create_dir(&dest).unwrap();
            let paths: Vec<_> = ["one.zip", "two.zip"]
                .into_iter()
                .map(|name| {
                    let path = dir.path().join(name);
                    std::fs::copy(fixture("stored.zip"), &path).unwrap();
                    path
                })
                .collect();
            let mut p = pane.as_pane();
            p.extract_paths(ctx, paths.clone(), false, Some(dest.clone()));
            wait_for(&mut p, ctx, |p, c| {
                p.poll_ops(c);
                !p.w.ops.locked.is_empty()
            });
            let batch = p.w.ops.locked.pop_front().unwrap();
            assert!(batch.owner.is_none());
            assert_eq!(batch.jobs.len(), 2);
            assert_eq!(p.w.ops.history.len(), 0);
            assert!(p.w.ops.toast.text().is_none());
            assert!(p.w.action_log.is_none());
            assert!(std::fs::read_dir(&dest).unwrap().next().is_none());
            p.show_extract(ctx, batch);
            p.begin_password(ctx, Some(Secret::default()));
            wait_for(&mut p, ctx, |p, c| {
                p.password_ready(c);
                p.s.model.panel.password.wrong
            });
            assert_eq!(p.s.password.pending.as_ref().unwrap().jobs.len(), 2);
            p.begin_password(ctx, Some(sample()));
            wait_for(&mut p, ctx, |p, c| p.password_ready(c).is_some());
            wait_for(&mut p, ctx, |p, c| {
                p.poll_ops(c);
                !p.w.ops.locked.is_empty()
            });
            let next = p.w.ops.locked.pop_front().unwrap();
            assert_eq!(next.owner, Some(p.s.id));
            assert_eq!(next.source(), Some(paths[1].as_path()));
            assert_eq!(next.passwords.len(), 1);
            p.show_extract(ctx, next);
            wait_for(&mut p, ctx, |p, c| p.password_ready(c).is_some());
            wait_for(&mut p, ctx, |p, c| {
                p.poll_ops(c);
                p.w.ops.history.len() == 2
            });
            assert!(p.w.ops.locked.is_empty());
            assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 2);
            let mut batch = ExtractBatch::default();
            for source in paths {
                batch.jobs.push_back(oriel_ops::jobs::JobSpec::Extract {
                    source,
                    parent: Some(dest.clone()),
                    code_page: 0,
                });
            }
            p.show_extract(ctx, batch);
            p.leave_password(ctx);
            assert!(p.s.password.pending.is_none());
            assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 2);
            let plain = dir.path().join("plain.zip");
            // The outer ZIP of this fixture is unencrypted.
            std::fs::copy(fixture("nested.zip"), &plain).unwrap();
            p.extract_paths(
                ctx,
                vec![plain, dir.path().join("one.zip")],
                false,
                Some(dest.clone()),
            );
            wait_for(&mut p, ctx, |p, c| {
                p.poll_ops(c);
                p.w.ops.history.len() == 4 || !p.w.ops.locked.is_empty()
            });
            assert!(p.w.ops.locked.is_empty());
            assert_eq!(std::fs::read_dir(dest).unwrap().count(), 4);
        });
    }
    #[test]
    fn password_column_clip_and_slide() {
        let mut b = Boxes {
            field: [-32., 22., 160., 52.],
            button: [0.; 4],
            clip: [4., 10., 108., 44.],
            sliding: false,
        };
        assert_eq!(b.visible(), Some([4., 22., 108., 44.]));
        b.sliding = true;
        assert_eq!(b.visible(), None);
        b.sliding = false;
        b.clip[0] = 165.;
        assert_eq!(b.visible(), None);
    }
    #[test]
    fn password_focus_requires_explicit_navigation() {
        assert!(auto_focus(true, false, false, None));
        assert!(auto_focus(true, false, false, Some(true)));
        assert!(!auto_focus(true, false, false, Some(false)));
        assert!(!auto_focus(true, false, true, None));
        assert!(!auto_focus(true, true, false, None));
        assert!(!auto_focus(false, false, false, None));
    }
    #[test]
    fn password_nested_identity_and_cancel() {
        let path = Path::new(r"archive://D:\outer.zip/dir/inner.7z");
        assert!(nested(path));
        assert!(same_archive(path, Path::new(r"D:\outer.zip")));
        assert!(!nested(Path::new(r"archive://D:\outer.zip/dir")));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        drop(Work {
            path: path.into(),
            rx,
            cancel: cancel.clone(),
        });
        assert!(cancel.load(Ordering::Acquire));
        assert!(tx
            .send(Reply {
                result: Ok(None),
                secret: None,
                silent: false
            })
            .is_err());
    }
}
