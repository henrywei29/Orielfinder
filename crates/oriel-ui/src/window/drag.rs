//! OLE drag-drop wiring (M4.6): the drop target is registered with the deferred EDIT
//! creation (after the first frame) and revoked in `WM_DESTROY`; its callbacks reach
//! the pane through `with_app` (never across an OLE call); the drag source runs
//! `SHDoDragDrop` with no App borrow held (its modal loop dispatches our messages and,
//! for drops on our own window, calls our drop target).
use super::sidebar::DropTarget;
use super::*;
use crate::pane::drag::{DragStart, TIMER_DRAG_SCROLL, TIMER_SPRING, WM_DROP_RUN};
use oriel_core::catalogue::Key;
use oriel_shell::clipboard::{DROPEFFECT_LINK, DROPEFFECT_MOVE};
use oriel_shell::dragdrop::{self as dnd, DropHandler, Feedback, Keys, Registration};
use std::path::PathBuf;

thread_local! {
    static REGISTRATION: RefCell<Option<Registration>> = const { RefCell::new(None) };
}

struct Handler {
    hwnd: HWND,
    shelf_source: Cell<bool>,
    text_only: Cell<bool>,
    link: RefCell<Option<String>>,
    folders: RefCell<Arc<std::sync::OnceLock<Vec<PathBuf>>>>,
}
impl Handler {
    fn link_feedback(&self, point: [i32; 2], allowed: u32, dropped: bool) -> Option<Feedback> {
        self.link.borrow().as_ref()?;
        let p = self.client(point);
        let copy = oriel_shell::clipboard::DROPEFFECT_COPY;
        let feedback = with_app(|a| {
            if allowed & copy == 0 || a.strip_blocked() || a.help.is_some() || a.over_shelf(p) {
                return Feedback::refused();
            }
            let target = drop_target(a, p);
            state::routed(target, || {
                a.with_pane(|pane, ctx| {
                    let Some(to) = crate::pane::drag::resolve_target(&pane.drop_spot(ctx, p))
                    else {
                        return Feedback::refused();
                    };
                    if dropped {
                        if let Some(text) = self.link.take() {
                            downloads::open_link(ctx.hwnd, text, to.folder);
                        }
                    }
                    Feedback {
                        effect: copy,
                        description: dnd::Description {
                            image: dnd::Image::Copy,
                            message: language::strings().t(Key::Downloader_Link).into(),
                            insert: String::new(),
                        },
                    }
                })
            })
        })
        .unwrap_or_else(Feedback::refused);
        Some(feedback)
    }
    fn shelf_feedback(&self, a: &mut App, p: [f32; 2], allowed: u32) -> Option<Feedback> {
        let panel = a.over_shelf(p);
        let (x, y) = (p[0] as i32, p[1] as i32);
        let pane = if a.ui.has_headers() {
            a.pane_at(x, y).is_some()
        } else {
            a.ui.rects
                .get(a.ui.content)
                .is_some_and(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
        };
        let pane = !panel && pane;
        let blocked = a.strip_blocked() || a.help.is_some();
        a.shelf_drag_hover(
            !blocked && panel && !self.shelf_source.get(),
            !blocked && pane && !self.shelf_source.get(),
        );
        if panel {
            clear_drop_pane(a);
            a.cancel_tab_hover();
            a.sidebar_drop_hot(false);
            a.with_pane(|pane, ctx| pane.drag_outside_pane(ctx));
            let copy = oriel_shell::clipboard::DROPEFFECT_COPY;
            if blocked || self.shelf_source.get() || allowed & copy == 0 {
                return Some(Feedback::refused());
            }
            return Some(Feedback {
                effect: copy,
                description: dnd::Description {
                    image: dnd::Image::Copy,
                    message: a
                        .win
                        .active()
                        .model
                        .strings
                        .shelf(crate::strings::shelf::Label::Drop)
                        .into(),
                    insert: String::new(),
                },
            });
        }
        self.text_only.get().then(Feedback::refused)
    }
    fn sidebar_feedback(
        &self,
        a: &mut App,
        target: DropTarget,
        keys: Keys,
        allowed: u32,
    ) -> Feedback {
        a.shelf_drag_hover(false, false);
        a.cancel_tab_hover();
        a.tabs.ole_strip = false;
        if self.text_only.get() || a.strip_blocked() || a.help.is_some() {
            a.sidebar_drop_hot(false);
            return Feedback::refused();
        }
        if let DropTarget::Drive(root) = target {
            a.sidebar_drop_hot(false);
            return a.with_pane(|pane, _| pane.sidebar_drive_feedback(&root, keys, allowed));
        }
        if matches!(target, DropTarget::Favorites) {
            a.sidebar_drop_hot(false);
            if allowed & DROPEFFECT_LINK != 0
                && self.folders.borrow().get().is_some_and(|v| !v.is_empty())
            {
                return Feedback {
                    effect: DROPEFFECT_LINK,
                    description: dnd::Description {
                        image: dnd::Image::Link,
                        message: browse::strings().t(Key::DragAddToFavorites).into(),
                        insert: String::new(),
                    },
                };
            }
            return Feedback::refused();
        }
        sidebar_feedback(a, matches!(target, DropTarget::Bin), allowed)
    }
    fn client(&self, screen: [i32; 2]) -> [f32; 2] {
        let mut p = POINT {
            x: screen[0],
            y: screen[1],
        };
        // SAFETY: coordinate conversion for our live window; stack point.
        unsafe {
            let _ = ScreenToClient(self.hwnd, &mut p);
        }
        [p.x as f32, p.y as f32]
    }
}
impl DropHandler for Handler {
    fn source_link(&self, text: String) -> bool {
        self.link.replace(Some(text));
        true
    }
    fn source_formats(&self, shelf: bool, text_only: bool) -> bool {
        self.shelf_source.set(shelf);
        self.text_only.set(text_only);
        true
    }
    fn enter(&self, paths: &[PathBuf], point: [i32; 2], keys: Keys, allowed: u32) -> Feedback {
        if paths.is_empty() {
            return self
                .link_feedback(point, allowed, false)
                .unwrap_or_else(Feedback::refused);
        }
        self.link.take();
        let folders = Arc::new(std::sync::OnceLock::new());
        self.folders.replace(folders.clone());
        let sources = paths.to_vec();
        let _ = std::thread::Builder::new()
            .name("oriel-drop-folders".into())
            .spawn(move || {
                let _ = folders.set(sources.into_iter().filter(|p| p.is_dir()).collect());
            });
        let p = self.client(point);
        with_app(|a| {
            a.sidebar_files_dragged(p);
            if let Some(target) = a.sidebar_drop_hit(p) {
                a.with_pane(|pane, ctx| {
                    pane.begin_drop_session(ctx, paths, allowed);
                    pane.drag_outside_pane(ctx);
                });
                return self.sidebar_feedback(
                    a,
                    target,
                    keys,
                    if paths.is_empty() { 0 } else { allowed },
                );
            }
            if let Some(feedback) = self.shelf_feedback(a, p, allowed) {
                if !self.text_only.get() {
                    a.with_pane(|pane, ctx| pane.begin_drop_session(ctx, paths, allowed));
                }
                return feedback;
            }
            a.sidebar_drop_hot(false);
            let target = drop_target(a, p);
            let feedback = state::routed(target, || {
                a.with_pane(|pane, ctx| pane.drag_enter(ctx, paths, p, keys, allowed))
            });
            if strip_hover(a, p) {
                strip_refused()
            } else {
                feedback
            }
        })
        .unwrap_or_else(Feedback::refused)
    }
    fn over(&self, point: [i32; 2], keys: Keys, allowed: u32) -> Feedback {
        if let Some(feedback) = self.link_feedback(point, allowed, false) {
            return feedback;
        }
        let p = self.client(point);
        with_app(|a| {
            a.sidebar_files_dragged(p);
            if let Some(target) = a.sidebar_drop_hit(p) {
                clear_drop_pane(a);
                a.with_pane(|pane, ctx| pane.drag_outside_pane(ctx));
                return self.sidebar_feedback(a, target, keys, allowed);
            }
            if let Some(feedback) = self.shelf_feedback(a, p, allowed) {
                return feedback;
            }
            a.sidebar_drop_hot(false);
            let target = drop_target(a, p);
            if strip_hover(a, p) {
                // Clear content highlight / spring timers, retain the OLE session.
                state::routed(target, || {
                    a.with_pane(|pane, ctx| {
                        let _ = pane.drag_over(ctx, p, keys, allowed);
                    })
                });
                strip_refused()
            } else {
                state::routed(target, || {
                    a.with_pane(|pane, ctx| pane.drag_over(ctx, p, keys, allowed))
                })
            }
        })
        .unwrap_or_else(Feedback::refused)
    }
    fn leave(&self) {
        self.link.take();
        let released = platform::buttons_released();
        with_app(|a| {
            a.recheck_sidebar_cursor();
            a.shelf_drag_hover(false, false);
            a.sidebar_drop_hot(false);
            a.cancel_tab_hover();
            a.tabs.ole_strip = false;
            let target = a.split.drop_pane;
            clear_drop_pane(a);
            state::routed(target, || {
                a.with_pane(|pane, ctx| pane.drag_leave(ctx, released))
            });
        });
    }
    fn drop_files(&self, paths: &[PathBuf], point: [i32; 2], keys: Keys, allowed: u32) -> u32 {
        if paths.is_empty() {
            let result = self.link_feedback(point, allowed, true);
            self.link.take();
            with_app(clear_drop_pane);
            return result.map_or(0, |feedback| feedback.effect);
        }
        self.link.take();
        let p = self.client(point);
        with_app(|a| {
            a.sidebar_files_dropped(p);
            let side = a.sidebar_drop_hit(p);
            let shelf = side.is_none() && a.over_shelf(p);
            a.shelf_drag_hover(false, false);
            a.cancel_tab_hover();
            a.tabs.ole_strip = false;
            a.sidebar_drop_hot(false);
            if shelf || self.text_only.get() {
                clear_drop_pane(a);
                a.with_pane(|pane, ctx| pane.drag_leave(ctx, false));
                let copy = oriel_shell::clipboard::DROPEFFECT_COPY;
                if shelf
                    && !self.shelf_source.get()
                    && allowed & copy != 0
                    && !a.strip_blocked()
                    && a.help.is_none()
                {
                    a.add_shelf_paths(paths.to_vec(), "drop");
                    return copy;
                }
                return 0;
            }
            if let Some(target) = side {
                clear_drop_pane(a);
                if a.strip_blocked() || a.help.is_some() {
                    a.with_pane(|pane, ctx| pane.drag_leave(ctx, false));
                    return dnd::DROPEFFECT_NONE;
                }
                if let DropTarget::Drive(root) = target {
                    return a.with_pane(|pane, ctx| {
                        pane.sidebar_drive_drop(ctx, paths, root, keys, allowed)
                    });
                }
                if matches!(target, DropTarget::Favorites) && allowed & DROPEFFECT_LINK != 0 {
                    let folders = self.folders.borrow();
                    let dirs = folders.get().map(Vec::as_slice).unwrap_or_default();
                    for path in dirs {
                        favorites::edit(path.clone(), true);
                    }
                    a.with_pane(|pane, ctx| pane.drag_leave(ctx, false));
                    return if dirs.is_empty() { 0 } else { DROPEFFECT_LINK };
                }
                if matches!(target, DropTarget::Bin) && allowed & DROPEFFECT_MOVE != 0 {
                    return a.with_pane(|pane, ctx| pane.sidebar_recycle(ctx, paths));
                }
                a.with_pane(|pane, ctx| pane.drag_leave(ctx, false));
                return dnd::DROPEFFECT_NONE;
            }
            // The destination is the pane under the drop point, captured now.
            let target = drop_target(a, p);
            clear_drop_pane(a);
            state::routed(target, || {
                a.with_pane(|pane, ctx| pane.drop_files(ctx, paths, p, keys, allowed))
            })
        })
        .unwrap_or(dnd::DROPEFFECT_NONE)
    }
}

/// The pane an OLE drag at client point `p` is over (M5.7): the drop goes to
/// it; the pane it left clears its highlight / spring; the classic overlay
/// follows it.
fn drop_target(a: &mut App, p: [f32; 2]) -> Option<crate::workspace::PaneId> {
    let point = POINT {
        x: p[0] as i32,
        y: p[1] as i32,
    };
    let target = if a.ui.has_headers() {
        a.pane_at(point.x, point.y)
    } else {
        None
    };
    if a.split.drop_pane != target {
        if let Some(old) = a.split.drop_pane {
            a.on_pane(old, |pane, ctx| pane.drag_outside_pane(ctx));
        }
        a.split.drop_pane = target;
        changed(a, true);
    }
    target
}
fn clear_drop_pane(a: &mut App) {
    if a.split.drop_pane.take().is_some() {
        changed(a, true);
    }
}

fn sidebar_feedback(a: &mut App, bin: bool, allowed: u32) -> Feedback {
    let hot = bin && allowed & DROPEFFECT_MOVE != 0 && !a.strip_blocked();
    a.sidebar_drop_hot(hot);
    if hot {
        Feedback {
            effect: DROPEFFECT_MOVE,
            description: dnd::Description {
                image: dnd::Image::Move,
                message: browse::strings().move_to_recycle_bin().into(),
                insert: String::new(),
            },
        }
    } else {
        strip_refused()
    }
}

fn strip_hover(a: &mut App, p: [f32; 2]) -> bool {
    let scale = a.g.dpi().max(96.0) / 96.0;
    let (x, y) = (p[0] / scale, p[1] / scale);
    let over = crate::workspace::tabs::contains(a.tabs.layout.viewport, x, y);
    a.tabs.ole_strip = over;
    if over {
        let tab = a
            .tabs
            .layout
            .hit(x, y)
            .and_then(crate::workspace::tabs::StripHit::index);
        a.drag_tab_hover(tab);
    } else {
        a.cancel_tab_hover();
    }
    over
}

fn strip_refused() -> Feedback {
    Feedback {
        effect: dnd::DROPEFFECT_NONE,
        description: crate::pane::drag::description(
            browse::strings(),
            dnd::DROPEFFECT_NONE,
            None,
            "",
        ),
    }
}

/// `RegisterDragDrop` on the main window (after the first frame).
pub(super) fn register(hwnd: HWND) {
    let started = std::time::Instant::now();
    match dnd::register(
        hwnd.0 as isize,
        Box::new(Handler {
            hwnd,
            shelf_source: Cell::new(false),
            text_only: Cell::new(false),
            link: RefCell::default(),
            folders: Default::default(),
        }),
    ) {
        Ok(r) => {
            REGISTRATION.with(|c| *c.borrow_mut() = Some(r));
            with_app(|a| {
                record(
                    &a.diag,
                    "drop_target_registered",
                    &[(
                        "ms",
                        &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.0),
                    )],
                )
            });
        }
        Err(e) => {
            with_app(|a| error(&a.diag, &format!("RegisterDragDrop: {e}")));
        }
    }
}
/// `WM_DESTROY`: `RevokeDragDrop`, then the target object is released.
pub(super) fn revoke() {
    let registration = REGISTRATION.with(|c| c.borrow_mut().take());
    if let Some(mut r) = registration {
        r.revoke();
    }
    #[cfg(not(feature = "release"))]
    TEST_SIM.with(|c| c.borrow_mut().take());
}

/// After a pointer move: starts the drag the pane armed, outside the App borrow.
pub(super) fn start_if_requested(hwnd: HWND) {
    let Some((start, cancel)) = with_app(|a| {
        let start = a.win.services.drag.start.take()?;
        a.win.services.drag.source = true;
        let cancel = matches!(&start, DragStart::Selection(paths) if oriel_fs::archive::staging::contains_archive(paths))
            .then(|| Arc::new(std::sync::atomic::AtomicBool::new(false)));
        a.win.services.drag.archive_cancel = cancel.clone();
        Some((start, cancel))
    })
    .flatten() else {
        return;
    };
    // SAFETY: release our own capture before the OLE loop takes the mouse; the App
    // borrow is not held (WM_CAPTURECHANGED re-enters).
    unsafe {
        if GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
    }
    with_app(|a| {
        record(
            &a.diag,
            "drag_source_start",
            &[(
                "items",
                &match &start {
                    DragStart::Selection(paths) => paths.len(),
                    DragStart::Download(_) => 1,
                }
                .to_string(),
            )],
        )
    });
    let started = std::time::Instant::now();
    let from_download = matches!(&start, DragStart::Download(_));
    let result = match start {
        DragStart::Download(path) => dnd::do_download_drag(hwnd.0 as isize, &path),
        DragStart::Selection(paths) => {
            if let Some(cancel) = cancel {
                dnd::do_archive_drag(hwnd.0 as isize, paths.clone(), move || {
                    oriel_fs::archive::staging::materialize_entries(&paths, || {
                        cancel.load(Ordering::Acquire)
                    })
                    .map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
                })
            } else {
                dnd::do_drag(hwnd.0 as isize, &paths)
            }
        }
    };
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    with_app(|a| {
        if let Err(e) = &result {
            if from_download {
                error(
                    &a.diag,
                    &format!("download drag failed: 0x{:08x}", e.code().0 as u32),
                );
            } else {
                error(&a.diag, &format!("SHDoDragDrop: {e}"));
            }
        }
        a.win.services.drag.archive_cancel = None;
        let effect = result.as_ref().copied().unwrap_or(0);
        a.with_pane(|p, ctx| p.drag_source_done(ctx, effect, ms));
    });
}

/// Messages and timers of the drag-drop runtime; None when not ours.
pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM) -> Option<LRESULT> {
    match msg {
        WM_DROP_RUN => {
            if with_app(|a| a.with_pane(|p, ctx| p.run_drop(ctx))).is_none() {
                // Busy (nested loop inside a borrow): try again, never lose the drop.
                let _ = platform::post(hwnd, WM_DROP_RUN);
            }
            Some(LRESULT(0))
        }
        WM_TIMER if wp.0 == TIMER_SPRING => {
            with_app(|a| a.with_pane(|p, ctx| p.spring_tick(ctx)));
            Some(LRESULT(0))
        }
        WM_TIMER if wp.0 == TIMER_DRAG_SCROLL => {
            with_app(|a| a.with_pane(|p, ctx| p.drag_scroll_tick(ctx)));
            Some(LRESULT(0))
        }
        #[cfg(not(feature = "release"))]
        crate::pane::drag::WM_DND_TEST => {
            test_drop(hwnd);
            Some(LRESULT(0))
        }
        _ => None,
    }
}

#[cfg(not(feature = "release"))]
thread_local! {
    static TEST_SIM: RefCell<Option<dnd::Simulation>> = const { RefCell::new(None) };
}
/// Dev smoke: drives the registered `IDropTarget` with a Shell data object of the
/// step's own test files (no input, no cursor movement).
#[cfg(not(feature = "release"))]
fn test_drop(hwnd: HWND) {
    let Some(t) = with_app(|a| a.win.services.drag.test.take()).flatten() else {
        return;
    };
    let Some(target) = REGISTRATION.with(|c| c.borrow().as_ref().and_then(|r| r.target())) else {
        with_app(|a| error(&a.diag, "test dnd: no drop target"));
        return;
    };
    let mut p = POINT {
        x: t.point[0].round() as i32,
        y: t.point[1].round() as i32,
    };
    // SAFETY: coordinate conversion for our live window; stack point.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut p);
    }
    let screen = [p.x, p.y];
    let all = if oriel_fs::archive::staging::contains_archive(&t.paths) {
        oriel_shell::clipboard::DROPEFFECT_COPY
    } else {
        dnd::SOURCE_EFFECTS
    };
    let existing = TEST_SIM.with(|c| c.borrow_mut().take());
    let result: windows::core::Result<(String, Option<dnd::Simulation>)> = (|| {
        let fresh = |paths: &[PathBuf]| -> windows::core::Result<dnd::Simulation> {
            let sim = if oriel_fs::archive::staging::contains_archive(paths) {
                dnd::Simulation::archive(paths)
            } else {
                dnd::Simulation::new(paths)?
            };
            sim.enter(&target, screen, t.keys, all)?;
            Ok(sim)
        };
        Ok(match t.stage.as_str() {
            "hover" => {
                if let Some(old) = existing {
                    let _ = old.leave(&target);
                }
                let sim = fresh(&t.paths)?;
                let e = sim.over(&target, screen, t.keys, all)?;
                (format!("over={e}"), Some(sim))
            }
            "over" => match existing {
                Some(sim) => {
                    let e = sim.over(&target, screen, t.keys, all)?;
                    (format!("over={e}"), Some(sim))
                }
                None => ("no session".into(), None),
            },
            "leave" => {
                if let Some(sim) = existing {
                    sim.leave(&target)?;
                }
                ("left".into(), None)
            }
            _ => {
                let sim = match existing {
                    Some(sim) => sim,
                    None => fresh(&t.paths)?,
                };
                let over = sim.over(&target, screen, t.keys, all)?;
                let returned = if over == dnd::DROPEFFECT_NONE {
                    // OLE calls DragLeave instead of Drop after a refused DragOver.
                    sim.leave(&target)?;
                    None
                } else {
                    Some(sim.drop(&target, screen, t.keys, all)?)
                };
                let (performed, logical) = sim.reported();
                (
                    format!("over={over} returned={returned:?} performed={performed:?} logical={logical:?}"),
                    None,
                )
            }
        })
    })();
    match result {
        Ok((text, keep)) => {
            TEST_SIM.with(|c| *c.borrow_mut() = keep);
            with_app(|a| {
                record(
                    &a.diag,
                    "test_dnd",
                    &[("stage", &t.stage), ("result", &text)],
                )
            });
        }
        Err(e) => {
            with_app(|a| error(&a.diag, &format!("test dnd: {e}")));
        }
    }
}
