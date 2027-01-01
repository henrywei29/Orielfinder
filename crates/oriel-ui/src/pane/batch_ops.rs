//! Batch-rename runtime of a pane (M4.4): F2 dispatch (one item → the M3.6 inline
//! editor, two or more → the dialog), the folder-name read for the exists check,
//! the dialog's keys / text / focus from the window layer, and the job with the
//! follow-up selection. `WM_APP+33..35` (see `pane::batch`).
use super::{
    batch::{BatchDialog, Field, Key, Outcome, WM_BATCH_SIBLINGS, WM_BATCH_SYNC},
    edit_ops::{PendingSelect, Target, Want},
    *,
};
use oriel_core::catalogue::Key as TextKey;
use oriel_ops::jobs::{BatchItem, JobSpec};
use std::path::Path;
use std::time::{Duration, Instant};

/// Dialog key of a main-window chord (focus on a tab / check box / button).
pub(crate) fn batch_key_of(chord: KeyChord) -> Option<Key> {
    Some(match chord.vk {
        9 => Key::Tab {
            back: chord.shift,
            ctrl: chord.ctrl,
        },
        37 => Key::Left,
        39 => Key::Right,
        38 => Key::Up,
        40 => Key::Down,
        32 => Key::Space,
        13 => Key::Enter,
        27 => Key::Esc,
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct RenameInputs {
    selection: u64,
    listing: u64,
    tree: u64,
    loaded_pages: usize,
    remote: bool,
}

fn batch_parent<'a>(
    strings: &crate::strings::Strings,
    remote: bool,
    mut parents: impl Iterator<Item = Option<&'a Path>>,
) -> Result<&'a Path, &'static str> {
    if remote {
        return Err(strings.t(TextKey::Ui_batch_ops_open_batch_rename_1));
    }
    let first = parents
        .next()
        .flatten()
        .ok_or_else(|| strings.batch_mixed_parents())?;
    if parents.all(|parent| parent.is_some_and(|p| p == first || model::same_folder(p, first))) {
        Ok(first)
    } else {
        Err(strings.batch_mixed_parents())
    }
}

impl Pane<'_> {
    pub(super) fn can_rename_selection(&self) -> bool {
        let model = self.interaction_model();
        let selected = &model.selection.selected;
        if selected.len() < 2 {
            return true;
        }
        let inputs = RenameInputs {
            selection: selected.revision(),
            listing: model.listing_generation,
            tree: model.tree.generation(),
            loaded_pages: model.loaded_search_pages(),
            remote: oriel_ops::remote::is_remote(&model.root),
        };
        if let Some((previous, allowed)) = model.rename_check.get() {
            if previous == inputs {
                return allowed;
            }
        }
        // Flat listings have one parent regardless of the number of selected rows.
        let nested = selected.last().is_some_and(|&id| id >= tree::BASE);
        let count = if nested || model.search_paths.is_some() {
            selected.len()
        } else {
            1
        };
        #[cfg(test)]
        model.rename_scans.set(model.rename_scans.get() + 1);
        let parents = selected.iter().take(count).filter_map(|&id| {
            if id >= tree::BASE {
                return Some(model.tree.entry(id).map(|(_, parent)| parent));
            }
            if model.search_paths.is_some() {
                return model
                    .loaded_search_path(id as usize)
                    .map(|path| path.parent());
            }
            Some(Some(model.root.as_path()))
        });
        // Unseen pages cannot prove a mixed selection. F2 checks every captured path.
        let mut known = parents.peekable();
        let allowed =
            known.peek().is_none() || batch_parent(model.strings, inputs.remote, known).is_ok();
        model.rename_check.set(Some((inputs, allowed)));
        allowed
    }

    /// F2 (`Command::Rename`): ≥ 2 selected items of the target → batch dialog in
    /// every view; otherwise the M3.6 inline editor (and its F2 selection cycle).
    pub(crate) fn rename_command(&mut self, ctx: &mut PaneContext<'_>) {
        if self.refuse_write(ctx, None) {
            return;
        }
        if self.s.rename.editor.is_none()
            && !self.s.menu.is_open()
            && self.s.navigation.loading.is_none()
            && self.w.ops.batch.is_none()
        {
            if let Some(t) = self.file_target(ctx).filter(|t| t.items.len() >= 2) {
                self.open_batch_rename(ctx, t);
                return;
            }
        }
        self.begin_rename(ctx);
    }
    pub(crate) fn open_batch_rename(&mut self, ctx: &mut PaneContext<'_>, t: Target) {
        if self.refuse_write(ctx, Some(&t.folder)) {
            return;
        }
        let parents = t.items.iter().map(|item| item.path.parent());
        let remote = oriel_ops::remote::is_remote(&t.folder);
        let folder = match batch_parent(self.s.model.strings, remote, parents) {
            Ok(folder) => folder.to_owned(),
            Err(text) => {
                self.toast(ctx, text, toast::ToastKind::Info, None);
                return;
            }
        };
        self.finish_marquee(ctx);
        self.hide_tooltip(ctx);
        self.cancel_miller_open(ctx);
        self.w.ops.batch_serial += 1;
        let serial = self.w.ops.batch_serial;
        let mut d = BatchDialog::new(serial, folder.clone(), t.items);
        d.area = self.w.ops.client;
        record(
            ctx.diag,
            "batch_rename_open",
            &[("items", &d.items.len().to_string())],
        );
        self.w.ops.batch = Some(d);
        // Exists check: every name of the folder (hidden ones too), off the UI thread.
        let tx = self.w.ops.batch_names.0.clone();
        let window = self.w.ops.window.clone();
        let spawned = std::thread::Builder::new()
            .name("batch-names".into())
            .spawn(move || {
                let names = std::fs::read_dir(&folder)
                    .map(|entries| {
                        entries
                            .filter_map(Result::ok)
                            .map(|e| {
                                oriel_ops::batch_rename::fold_key(&e.file_name().to_string_lossy())
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let _ = tx.send((serial, names));
                let raw = window.load(Ordering::Acquire);
                if raw != 0 {
                    let _ = platform::post(HWND(raw as *mut _), WM_BATCH_SIBLINGS);
                }
            });
        if let Err(e) = spawned {
            error(ctx.diag, &format!("batch names thread: {e}"));
            if let Some(d) = &mut self.w.ops.batch {
                d.set_folder_names(Default::default());
            }
        }
        self.batch_sync(ctx);
        ctx.changed(true);
    }
    /// Ask the window layer to mirror the dialog onto its EDITs.
    pub(crate) fn batch_sync(&mut self, ctx: &mut PaneContext<'_>) {
        let _ = platform::post(ctx.hwnd, WM_BATCH_SYNC);
    }
    /// `WM_APP+35`: the folder's names (stale serials are dropped).
    pub(crate) fn poll_batch_names(&mut self, ctx: &mut PaneContext<'_>) {
        while let Ok((serial, names)) = self.w.ops.batch_names.1.try_recv() {
            if let Some(d) = self.w.ops.batch.as_mut().filter(|d| d.serial == serial) {
                d.set_folder_names(names);
                ctx.changed(true);
            }
        }
    }
    pub(crate) fn batch_key(&mut self, ctx: &mut PaneContext<'_>, key: Key) {
        let Some(d) = &mut self.w.ops.batch else {
            return;
        };
        let outcome = d.key(key);
        let sync = d.focus_request || !d.set_text.is_empty();
        match outcome {
            Some(o) => self.batch_outcome(ctx, o),
            None if sync => self.batch_sync(ctx),
            None => {}
        }
        ctx.changed(true);
    }
    /// EN_CHANGE of a field (read by the window layer).
    pub(crate) fn batch_text(&mut self, ctx: &mut PaneContext<'_>, field: Field, text: String) {
        if let Some(d) = &mut self.w.ops.batch {
            if d.set_field(field, text) {
                ctx.changed(true);
            }
        }
    }
    /// A field's EDIT took the focus (click), or lost it (numeric clean-up).
    pub(crate) fn batch_focus(&mut self, ctx: &mut PaneContext<'_>, field: Field, gained: bool) {
        let Some(d) = &mut self.w.ops.batch else {
            return;
        };
        if gained {
            d.keyboard = false;
            d.field_focused(field);
        } else {
            d.normalize(field);
            if !d.set_text.is_empty() {
                self.batch_sync(ctx);
            }
        }
        ctx.changed(true);
    }
    pub(crate) fn batch_outcome(&mut self, ctx: &mut PaneContext<'_>, outcome: Outcome) {
        crate::window::uia::dialogs_changed();
        let Some(d) = self.w.ops.batch.take() else {
            return;
        };
        if outcome == Outcome::Rename && d.can_rename() {
            let items: Vec<BatchItem> = d
                .changes()
                .into_iter()
                .filter_map(|(i, new_name)| {
                    Some(BatchItem {
                        source: d.items.get(i)?.path.clone(),
                        new_name,
                    })
                })
                .collect();
            record(
                ctx.diag,
                "batch_rename_commit",
                &[("items", &items.len().to_string())],
            );
            let select = d.items.iter().map(|i| i.path.clone()).collect();
            let generation = self.interaction_model().listing_generation;
            if let Some(job) = self.start_job(ctx, JobSpec::BatchRename { items }) {
                // After success the batch stays selected (at the new names).
                self.w.edit.after_job.insert(
                    job,
                    PendingSelect {
                        pane: self.s.id,
                        folder: d.folder.clone(),
                        want: Want::Paths {
                            select,
                            wait: vec![],
                        },
                        generation,
                        deadline: Instant::now() + Duration::from_secs(10),
                    },
                );
            }
        } else {
            record(ctx.diag, "batch_rename_cancel", &[]);
        }
        // Destroys the EDITs and gives the focus back to the list.
        self.batch_sync(ctx);
        self.next_conflict(ctx);
        ctx.changed(true);
    }
}

#[cfg(not(feature = "release"))]
impl Pane<'_> {
    /// Dev hook steps: `batchtab:N`, `batchset:FIELD=VALUE` (find, replace, prefix,
    /// suffix, pattern, start, step, digits, case=0|1, regex=0|1), `batchspin:FIELD,up|down`,
    /// `batchok`, `batchcancel`.
    pub(crate) fn test_batch_step(&mut self, ctx: &mut PaneContext<'_>, verb: &str, rest: &str) {
        if verb == "batchok" || verb == "batchcancel" {
            let o = if verb == "batchok" {
                Outcome::Rename
            } else {
                Outcome::Cancel
            };
            self.batch_outcome(ctx, o);
            return;
        }
        let Some(d) = &mut self.w.ops.batch else {
            return;
        };
        let field = |name: &str| {
            Field::ALL
                .into_iter()
                .find(|f| format!("{f:?}").eq_ignore_ascii_case(name.trim()))
        };
        match verb {
            "batchtab" => d.set_tab(rest.trim().parse().unwrap_or(0)),
            "batchset" => {
                let (name, value) = rest.split_once('=').unwrap_or((rest, ""));
                match name.trim() {
                    "case" => {
                        if d.case_sensitive != (value == "1") {
                            d.toggle(false);
                        }
                    }
                    "regex" => {
                        if d.regex != (value == "1") {
                            d.toggle(true);
                        }
                    }
                    other => {
                        if let Some(f) = field(other) {
                            d.put_field(f, value.to_string());
                        }
                    }
                }
            }
            "batchspin" => {
                let (name, dir) = rest.split_once(',').unwrap_or((rest, "up"));
                if let Some(f) = field(name) {
                    d.spin(f, dir.trim() != "down");
                }
            }
            _ => {}
        }
        let d = self.w.ops.batch.as_ref();
        if let Some(d) = d {
            record(
                ctx.diag,
                "batch_rename_state",
                &[
                    ("tab", &d.tab.to_string()),
                    ("changed", &d.preview.changed.to_string()),
                    ("errors", &d.preview.errors.to_string()),
                    ("can_rename", &d.can_rename().to_string()),
                ],
            );
        }
        self.batch_sync(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pane::edit_ops::Item, views::ViewMode};
    use std::path::PathBuf;
    fn target(paths: &[&str]) -> Target {
        Target {
            pane: crate::workspace::PaneId(1),
            mode: ViewMode::Details,
            column: None,
            folder: PathBuf::from(r"D:\f"),
            items: paths
                .iter()
                .enumerate()
                .map(|(i, p)| Item {
                    id: i as u32,
                    path: PathBuf::from(p),
                    is_dir: false,
                })
                .collect(),
            first_position: Some(0),
        }
    }
    #[test]
    fn nested_rows_need_one_parent() {
        let common_parent = |t: &Target| {
            let parents = t.items.iter().map(|item| item.path.parent());
            let remote = oriel_ops::remote::is_remote(&t.folder);
            batch_parent(&crate::strings::EN, remote, parents)
                .ok()
                .map(Path::to_owned)
        };
        assert_eq!(
            common_parent(&target(&[r"D:\f\a", r"D:\f\b"])),
            Some(PathBuf::from(r"D:\f"))
        );
        assert_eq!(
            common_parent(&target(&[r"D:\f\sub\a", r"D:\F\SUB\b"])),
            Some(PathBuf::from(r"D:\f\sub")),
            "nested rows of one expanded folder"
        );
        assert_eq!(common_parent(&target(&[r"D:\f\a", r"D:\f\sub\b"])), None);
        assert_eq!(common_parent(&target(&[])), None);
    }
    #[test]
    fn main_window_keys_map_to_dialog_keys() {
        let chord = |vk, shift, ctrl| KeyChord {
            vk,
            shift,
            ctrl,
            alt: false,
        };
        assert_eq!(
            batch_key_of(chord(9, true, false)),
            Some(Key::Tab {
                back: true,
                ctrl: false
            })
        );
        assert_eq!(batch_key_of(chord(13, false, false)), Some(Key::Enter));
        assert_eq!(batch_key_of(chord(0x41, false, false)), None);
    }
}
