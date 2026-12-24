# M4 — File operations and Shell integration

## Goal

Real file operations on top of M3 (`6a3d4d9`): copy / move / delete (Recycle Bin + permanent) / new folder /
new file (ShellNew) / duplicate / shortcuts / rename / batch rename, undo / redo with UI, conflict dialog,
progress + pause + cancel, OLE clipboard (incl. cut opacity, Explorer interop, virtual files), real drag-drop,
context menus (app menus + the native Shell menu, pre-warmed), ShellNew, open in terminal, toasts, and the
carried-over M3 items (Ctrl+Shift+A / Ctrl+I, Miller toasts, bin result toasts, Shift+F10 / Apps key, blank-area
View submenu, Home drive / favorite menus, Miller multi-select F2).

Sources of truth: `docs/development-plan.md` §3 M4, §4.2 budgets, §4.3 M4 manual list, §4.4 regression baseline;
`docs/spec/06-file-operations.md` (whole chapter); `docs/spec/10-integrations.md` §7–§12 (context menus, native
Shell menu, Shell STA, ShellNew, open in terminal; §12.2 FolderContextLauncher only if cheap, else ⏭);
`docs/spec/02-window-shell.md` §11.2 + `12-visual-animation.md` A5 / A6 (toast); `docs/spec/90-checklist.md`
§06 (63) + §10 "右键菜单与 Shell" (11); `docs/spec/91-known-issues.md` §06 #1–#21, §10 #14–#19, §04 #19,
**§05 #16 (command target)**; `.trellis/spec/rust/`, `.trellis/spec/project/rewrite-target-architecture.md`
(§Shell context menu, §OLE drag-drop and clipboard, §Shutdown order). M3 conventions and carried items:
`.trellis/tasks/11-12-m3-views/{prd,handoff,m3-checklist,m3.6-notes,m3.7-notes}.md`.

## Budgets (exit criteria)

| Metric | Target |
|---|---|
| Cold start → list, close → exit (code 0), working set at first frame | unchanged from M3 (≤ 150 ms, ≤ 200 ms, ≤ 150 MB); nothing new runs before the first frame |
| Nav warm p95 5k / 25k, scroll p99 every view | unchanged (≤ 16 / ≤ 80 ms, ≤ 4 ms) |
| App context menu (right-button up → menu visible) | ≤ 50 ms, UI thread never blocked by Shell extensions |
| Native Shell menu ("显示更多选项" / Shift+right-click) | warm ≤ 300 ms (pre-warmed); window keeps painting while it is built (it runs on a Shell STA) |
| Copy / move throughput | not slower than Explorer's own engine (Shell `IFileOperation`) for one 2 GB file and 10 000 small files between `D:\codex` folders (report both) |
| UI during operations | no frame > 50 ms on the UI thread while a 2 GB copy / 10 000-file delete runs (progress updates throttled to 100 ms) |

## Decisions for M4 (this session, 2026-11-15)

1. **Copy / move engine is our own, in `oriel-ops`**, on Win32: copy = `CopyFileExW` per file
   (`COPY_FILE_FAIL_IF_EXISTS` → no overwrite at commit time; keeps timestamps and attributes like Explorer — fixes
   91 §06 #5; progress callback throttled to 100 ms; pause blocks inside the callback; cancel =
   `PROGRESS_CANCEL`, the partial file is removed); same-volume move = `MoveFileExW` without `REPLACE_EXISTING`;
   **same volume = same volume identity** (`GetVolumePathNameW` + serial), not the root string; cross-volume move =
   copy the whole item, then delete the source; cancel / failure → partial target removed, source untouched (fixes
   #7); undo of a cross-volume move works (copy back + delete, fixes #6). `\\?\` long paths. `~$*` skipped in folder
   copies when `SkipOfficeTemporaryFilesDuringCopy` (default true). The legacy "1 MB FileStream buffer" checklist
   item is satisfied by `CopyFileExW` chunk callbacks (recorded as an equivalent). No cross-volume test on C:
   (rule: no temp files on C) — the engine takes an injectable "force cross-volume" flag for tests.
2. **Delete = Shell `IFileOperation` in `oriel-shell`** on its own lazy STA (pattern of M3.7 `background.rs`):
   recycle (`FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE`) and permanent, `FOF_SILENT | FOF_NOCONFIRMATION |
   FOF_NOERRORUI`, progress sink (percent + current name, 100 ms), cancel → `E_ABORT`, per-item result verified by
   existence. Recycle captures the **exact Recycle Bin item** (`PostDeleteItem` `psiNewlyCreated` → absolute PIDL
   bytes = M3.7 `BinItemId`), so undo restores that exact item through the M3.7 restore path (fixes #21).
   `oriel-ops` does not depend on `oriel-shell`: it defines small backend traits (delete / restore / create
   shortcut) that `oriel-ui` wires to `oriel-shell` (fakes in unit tests). Tests never touch the real Recycle Bin;
   the real backend is exercised only by a guarded Dev example on its own items under `D:\codex`.
3. **Conflicts**: the job first plans on its worker thread (walk sources once: totals for progress + every
   conflict). Then the UI asks **per conflict** in order: 替换 / 保留两者 (default) / 跳过, "对所有冲突应用此操作"
   honoured (fixes #2, #8 — same semantics for copy and move), 取消 aborts the whole job before anything is written.
   **Folder onto folder "替换" = merge** (Explorer behaviour; legacy deleted the whole target folder) — nested file
   conflicts follow the remaining answers. **Replaced files go to the Recycle Bin first** (one batched Shell
   delete), so undo can bring them back; if the volume has no Recycle Bin the dialog says it is permanent.
   Keep both = `name (1).ext`, `name (2).ext`… (spec naming; folders have no extension, fixes part of #20).
   Copy into its own folder → keep-both copy without a dialog (spec); **cut + paste into the same folder = no-op**
   (fixes #3). Folder into itself / a descendant → refused, toast "无法将文件夹复制到其自身中".
4. **Undo / redo**: per-window history, depth `UndoHistorySize` (default 50, values 10 / 20 / 50 / 100), push clears
   redo, failed undo stays on the stack, failed redo stays on redo. Undoable: copy, move, recycle-delete, new
   folder, new file / ShellNew, duplicate, paste-as-shortcut, drop-link, rename, batch rename (all completed items,
   also after a partial failure — fixes #9 / #12). **Undo of a "create" record sends the created items to the
   Recycle Bin** (never permanent; items changed since — size or mtime — are skipped and reported). Permanent delete
   is not undoable. Undo / redo run on a worker with an indeterminate progress row "正在撤销：…" / "正在重做：…",
   toast "已撤销：…" / "已重做：…", action-log entries `Undo` / `Redo`. Ctrl+Z / Ctrl+Y + blank-menu "撤销". In the
   Recycle Bin page Ctrl+Z keeps its M3.7 meaning (restore selected).
5. **Operation manager + progress panel** (per window — fixes #19 trivially): jobs run concurrently on their own
   named threads; spec visibility rule (≤ 10 items, no folder, ≤ 50 MB → toast only; delete → panel only with a
   folder); panel bottom-right, 300 DIP, stacked rows (description, %, bar, current file, i / n, speed, remaining),
   pause / resume (copy / move only), cancel, 全部取消, cancelling = red bar + "正在取消…", auto-remove 300 ms
   (≤ 10 items at 100 %) / 1000 ms, user cancel = neutral toast "操作已取消". Speed = sliding window that excludes
   paused time (fixes #18). Partial failure: success toast **plus** the failure summary (first 3 + "… (+N)", fixes
   #4). Closing the window cancels running jobs (`CopyFileExW` removes the partial file) and never waits beyond the
   exit budget; workers are not joined.
6. **Toasts** (02 §11.2, 12 A5 / A6): bottom-centre of the content area, 16 DIP above the bottom, padding 16 / 10,
   radius 8, layer-1 background + subtle border + shadow, icon 14 (✓ E73E accent; error E783 `#EB5757`) + 13 px
   text max 500 wide wrapped, in 200 ms ease-out (opacity, y 20 → 0), out 300 ms ease-in, default 3000 ms, error
   5000 ms, copy path 2000 ms, a new toast replaces the old one (no queue), not hit-testable. Used by file ops,
   clipboard, Miller Ctrl+Shift+= / - (`Toast_ColumnsEqualized` / `Toast_ColumnsAutoFit`), bin restore / delete
   results (replacing M3.7's status-bar result messages).
7. **Clipboard = OLE, no WinRT**: copy / cut put the Shell data object of the selection on the clipboard
   (`SHCreateDataObject` / parent `GetUIObjectOf(IDataObject)`) + `Preferred DropEffect` (copy 5 = COPY|LINK, cut 2),
   no text format (legacy #71), `OleFlushClipboard` right after setting (content survives exit / crash). Internal
   state (paths, cut flag, our `GetClipboardSequenceNumber`); `AddClipboardFormatListener` → another writer clears
   the internal state and the cut opacity; Esc clears the cut state. Paste reads on a short-lived STA worker (5 s
   cap, UI never blocks): `CF_HDROP` + `Preferred DropEffect`; virtual files (`FileGroupDescriptorW` +
   `FileContents`) are written by a normal job (progress, cancel, path-traversal guard, auto-numbered names). After a
   cut-paste: internal state cleared, `CFSTR_PASTESUCCEEDED` / `PERFORMEDDROPEFFECT` set, clipboard emptied if it
   still holds that data. Never call `OleSetClipboard` while handling a cross-process `SendMessage` (post it).
   The "StorageItems 5 s timeout → CF_HDROP" checklist item becomes "CF_HDROP read directly, 5 s cap" (equivalent).
8. **Drag-drop**: source = `SHDoDragDrop` with the Shell data object of the selection (system drag image), started
   past the drag threshold from a selected item in all four views (no marquee then), effects COPY | MOVE | LINK.
   Target = our `IDropTarget` (`oriel-shell`, events delivered to the UI thread) + `IDropTargetHelper` + **drop
   description** ("移动到 %1" / "复制到 %1" / "在 %1 创建链接") instead of the legacy self-drawn overlay (system drag
   image already stacks icons and shows the count). Effect: Alt → link, Shift → move, Ctrl → copy (legacy priority),
   none → same volume = move else copy, **also for external sources** when they allow MOVE (Explorer behaviour,
   fixes #13); text-only data is refused (fixes #14). Targets: folder row / tile / Miller item (highlight), blank →
   the shown folder / that Miller column's folder; never onto a source or its descendant, no same-folder move;
   Miller spring folders 700 ms; Home / bin / log page refuse. Drop: read `CF_HDROP` synchronously, run the job in
   the background, return **`DROPEFFECT_NONE` after we move** (+ performed / logical-performed effect per the Shell
   optimized-move protocol) so a Shell source never deletes originals (rewrite-target-architecture rule). Tab hover
   (M5) and sidebar favorites / bin drops (no sidebar yet) are ⏭.
9. **Context menus = native Win32 popup menus** (HMENU on the UI thread, `&` mnemonics, submenus, 16 px glyph
   bitmaps per DPI, light theme like the app) for file / folder / blank / drive / favorite (Home) / Recycle Bin
   item + blank (M3.7's in-window bin menu migrates). Items and conditions per 10 §8 tables; items of later
   milestones are **hidden** (extract / compress M8, folder tag M7, favorites add / remove M7, open in new tab M5,
   open containing folder M7). Last item "显示更多选项" opens the **native Shell menu** for the selection (multi-select
   supported for one parent — fixes 10 #17) or the **folder background** (`CreateViewObject` — fixes #16) at the same
   anchor (keyboard → the item, fixes #15). **Shift+right-click** = native Shell menu directly with
   `CMF_EXTENDEDVERBS`. Shift+F10 / Apps key = app menu at the focused item's bottom-left (no selection → blank menu)
   — the dev-plan open question "Shift+F10 扩展菜单还是普通菜单" is answered this way (Explorer: Shift+F10 opens the
   normal menu). The Shell menu runs on a **Shell STA** with a hidden owner window and its own pump (max 2 STAs,
   slot wait 500 ms, `CMIC_MASK_NOASYNC`, `SetThreadErrorMode`), so the main window keeps painting; a stuck
   extension never blocks the UI. **Pre-warm**: ~2 s after the first list frame, at low priority, the Shell STA
   builds and discards a menu for a folder and a file of the current folder (loads common handlers). The Details
   header menu and the nav-bar View drop-down stay in-window overlays. `ShowContextMenu = false` → no menus at all.
10. **Batch rename**: an in-window modal dialog (D2D overlay + native EDITs, like the rename editor) with the three
    spec tabs, live preview, conflicts checked within the batch **and against unselected items of the folder** and
    name validation (M3.6 `name::validate`) — fixes #9; two-phase execution through temp names (chains A→B→C,
    case-only renames work); a partial failure keeps the completed renames undoable. Regex mode uses the
    **`regex-lite`** crate (only new third-party crate of M4: small, no Unicode tables, replacement `$1` / `${name}`;
    syntax differences from .NET listed in the notes). Multi-select F2 opens it in **every** view.
11. **Modal dialogs**: conflict + batch rename are in-window D2D overlays (dimmed backdrop, focus trapped, Tab order,
    Enter / Esc, high contrast). Simple confirmations stay native task dialogs (M3.7 pattern, default = 取消).
12. **Command target (91 §05 #16)**: every file command (keys, toolbar, menus, drop, paste) captures at trigger time
    `{pane, view, Miller column index + folder, focused / selected item paths + identities, container folder}`; the
    capture travels with the job, its undo record and its log entry; no "last column" fallback; unclear target →
    command does nothing / menu item disabled. Paste into a single selected folder (Miller, Issue #49); new folder
    rule per 06 §新建文件夹 (explicitly active column first; selected folder that is open / auto-navigated).
13. **Names**: new folder `新建文件夹` / `(1)`… checking files and folders; ShellNew `{显示名} (2){ext}`…; duplicate
    `name - 副本.ext`, `name - 副本 (2).ext`… (localized `DuplicateSuffix`); shortcut `name - 快捷方式.lnk`
    (localized, fixes #17); `.lnk` via `IShellLinkW` + `IPersistFile` with working directory. New items are selected
    and enter the M3.6 rename editor.
14. **Action log**: every operation writes an entry with the legacy `OperationType` (`Copy`, `Move`, `Delete`,
    `Rename`, `NewFolder`, `NewFile`, `BatchRename`, `Duplicate`, `Shortcut`, `Undo`, `Redo`), sources, destination,
    success, error, description, count — through the M3.6 store.
15. **Settings read now (UI in M9)**: `ConfirmDelete` (true), `UndoHistorySize` (50), `SkipOfficeTemporaryFilesDuringCopy`
    (true), `DefaultTerminal` (`wt`), `ShowContextMenu` (true). Ctrl+` / Ctrl+' = open terminal (09 table).
16. Delete with no selection does nothing (fixes #11). Smart selection after delete (index of the first deleted item,
    clamped); Miller drops the columns after the active one.

## Steps (one writer at a time in `D:\project\Orielfolder\oriel-v2`; Claude writes all code — Codex is OFF until the user turns it back on (user, 2026-11-15))

| Step | Scope | Area | Depends on |
|---|---|---|---|
| M4.1 | Ops core, no UI: job model + planner (totals, conflicts) + executor (copy / move / cross-volume / delete via backend / new folder / new file / duplicate / shortcut via backend), progress (throttle, sliding speed, pause, cancel), visibility rule, partial-failure summary, naming rules, undo / redo records + configurable `History`, action-log entry builders; `oriel-shell`: Shell delete with exact bin ids, restore by id (reuse M3.7), `.lnk` creation, ShellNew registry scan; integration tests in `D:\codex` temp dirs | `oriel-ops`, `oriel-shell` | M3 |
| M4.2 | Feedback UI: toast overlay, progress panel, modal-dialog framework + conflict dialog, job runner wired to the window (wake message, refresh of affected folders), Ctrl+Z / Ctrl+Y + undo / redo rows + log entries, Miller Ctrl+Shift+= / - toasts, bin result toasts | `oriel-ui` | M4.1 |
| M4.3 | Edit commands + clipboard: command target, Ctrl+C / X / V (OLE), cut opacity + Esc, clipboard listener, virtual-file paste, Ctrl+Shift+C / V, Delete / Shift+Delete + confirmations + smart selection, Ctrl+Shift+N + rename editor, Ctrl+D, Ctrl+Shift+A / Ctrl+I, Alt+Enter, settings reads | `oriel-ui`, `oriel-shell` | M4.2 |
| M4.4 | Batch rename dialog (multi-select F2, every view) + executor wiring | `oriel-ui`, `oriel-ops` | M4.3 |
| M4.5 | Context menus: native app menus (file / folder / blank / drive / favorite / bin), Shell menu STA pool + pre-warm + Shift+right-click + keyboard anchors + multi-select + background menu, ShellNew submenu + create, open in terminal, `ShowContextMenu`, perf events | `oriel-ui`, `oriel-shell` | M4.3 |
| M4.6 | Drag-drop: source, target, effects, drop description, highlight, no self-drop, spring folders, execution through jobs | `oriel-ui`, `oriel-shell` | M4.3 |
| Acceptance | `check.ps1` ×2, `build-dev.ps1`, paired perf vs `6a3d4d9`, throughput vs Explorer, `m4-checklist.md` (06 + §10 menu items), §4.3 M4 manual list, §4.4 regression baseline, dev-plan staging | this session + user | all |

Each step: `m4.N-brief.md` → implementation by Claude (no Codex) → self-review → `tools/check.ps1` twice
(0 warnings, no intermittent tests) → `tools/build-dev.ps1` → real-app smoke with isolated `LOCALAPPDATA` and
posted messages / Dev test hooks only (no real input, PrintWindow screenshots) → `m4.N-notes.md` → user commit
approval. Perf and the full check run on the normal desktop token.

## Safety (from M4 on files really change)

- Every test, smoke and bench uses fresh temp dirs under `D:\codex\m4-*` (never `std::env::temp_dir()` = drive C,
  never user folders; `D:\project\09` and `D:\project\Orielfolder\测试文件夹` are read-only).
- The system Recycle Bin holds user data: only our own uniquely named test items, never empty, never restore or
  delete anything else. Unit tests use fake backends.
- Never read / write / clean the legacy `action_log.json`, `ThumbCache\`, `Logs\Span_Debug_*` in the Dev data dir;
  automated runs use an isolated `LOCALAPPDATA` under `D:\codex`.

## Acceptance

- [ ] Budgets above, measured on the normal desktop token, paired against `6a3d4d9` (240 Hz display, same settings).
- [ ] `tools/check.ps1` green twice in a row, 0 warnings, no intermittent tests.
- [ ] Manual (§4.3 M4): command target from the focused pane / column; copy / move / delete / undo in temp dirs;
      every conflict option; large-file progress + cancel; drag-drop with Explorer both ways (copy, Shift move, Alt
      link); context-menu commands; ShellNew.
- [ ] Regression baseline §4.4 items 1–10 (6 and 7 now real); M2 / M3 behaviour unchanged.
- [ ] 06 (63) + 10 menu items recorded done / deferred in `m4-checklist.md`.
