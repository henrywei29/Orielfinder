# M4 — 90 checklist §06 + §10 "右键菜单与 Shell": done / deferred (M4.7 acceptance, 2026-11-16)

Source: `docs/spec/90-checklist.md` §06 (63 items) and §10 "右键菜单与 Shell" (11 items). The checklist file itself lives
in the main checkout (git-ignored) and is not ticked; this file is the record. Basis: step notes `m4.1`–`m4.6`, the
user's manual checks of M4.2–M4.6, the M4.7 acceptance runs (`m4.7-notes.md`) and code probes on `3ae6691` + the
uncommitted M4.6 working tree.

Legend: ✅ done · ◐ partial (what is missing → milestone) · ⏭ deferred → milestone. "Deviation" = done differently on
purpose, recorded in the prd / step notes. "(manual M4.N)" = confirmed by the user's manual check of that step.

## §06 File operations, undo, conflicts, progress, clipboard, drag-drop

### Copy / move (13)
- ✅ Ctrl+C copies the selection of the command target; nothing without a selection — M4.3 (manual M4.3)
- ✅ Ctrl+X: cut items at 50 % (hidden items 25 %) in Details / List / Icon / Miller; Esc clears the cut — M4.3 (manual M4.3)
- ✅ Ctrl+V into the focused column / folder; one selected folder → pastes into it (Issue #49) — M4.3 (manual M4.3)
- ✅ Internal copy pastes repeatedly; internal cut pastes once, then the clipboard is emptied — M4.3
- ✅ Explorer copy / cut paste, cut decided by `Preferred DropEffect` — M4.3 (manual M4.3, M4.6 step 18). Deviation (M4.6):
  after a cut-paste nothing is written back to the source (`PASTESUCCEEDED` made a Shell data object recycle its own
  files, incl. skipped conflict items — measured), only the clipboard is emptied
- ✅ Deviation / equivalent: no WinRT StorageItems; `CF_HDROP` read directly on a worker with a 5 s cap (prd decision 7)
- ✅ Folder into itself / a descendant refused, toast "无法将文件夹复制到其自身中" — M4.1 / M4.3 (also drag-drop, M4.6)
- ✅ Same volume (volume identity) = `MoveFileExW` rename; cross volume = copy + delete source, cancel / failure removes
  the partial target and keeps the source, undo works — M4.1 (forced cross-volume tests; **no second non-system volume
  on this machine → real cross-volume move only by a manual check with a USB stick**, M4.7 manual list)
- ✅ Equivalent: `CopyFileExW` chunk callbacks instead of a 1 MB FileStream buffer; progress throttled to 100 ms — M4.1
  (throughput vs Explorer's engine: `m4.7-notes.md`)
- ✅ `~$*` Office temp files skipped in folder copies (`SkipOfficeTemporaryFilesDuringCopy`, default true) — M4.1
- ✅ Partial failure: success toast + first 3 errors + "… (+N)" — M4.1 / M4.2
- ✅ Paste into the source's own folder → `name (1).ext` (keep-both without a dialog) — M4.1 / M4.3 (manual M4.3)
- ⏭ Archive entries pasted / dragged out are extracted to temp first and forced to copy → M8 (archives)

### Delete (6)
- ✅ Delete → Recycle Bin; `ConfirmDelete` (default true) asks, default button 取消 — M4.3 (manual M4.3)
- ✅ Shift+Delete permanent, always asks ("此操作无法撤销。") — M4.3 (manual M4.3)
- ✅ Shell `IFileOperation` on its own STA, live percent + current name, cancel (`E_ABORT`) — M4.1 / M4.2
- ✅ A recycled folder is one bin item; undo restores exactly that item (bin id via `ParseDisplayName`, fixes 91 §06 #21) — M4.1
- ✅ Smart selection at the first deleted index (clamped) — M4.3 (manual M4.3); **Miller drops the columns of a deleted
  folder** — found broken by the user's manual check M4.7 #12 (columns stayed), **fixed in M4.7** (`prune_vanished_miller_columns`
  after a job's refresh and on watcher changes; smoke: job delete and external delete; user re-check passed 2026-11-17)
- ⏭ Drop onto the sidebar Recycle Bin = recycle without confirmation → M5 (sidebar)

### Conflicts (4)
- ✅ Conflict dialog: source / target path, size, modified `yyyy-MM-dd HH:mm:ss` — M4.2 (manual M4.2)
- ✅ 替换 / 保留两者 (default) / 跳过; 确定 / 取消 (folder onto folder: 合并) — M4.2 (manual M4.2)
- ✅ Deviation: asked **per conflict**, "对所有冲突应用此操作" applies the answer to the rest (fixes 91 §06 #2 / #8; same for
  copy and move; nested questions only under a merging parent) — M4.1 / M4.2 (manual M4.2)
- ✅ Keep both = `name (1).ext`, `name (2).ext`…; folders have no extension — M4.1

### Progress and concurrency (8)
- ✅ ≤ 10 items, no folder, ≤ 50 MB copy / move → toast only — M4.1 / M4.2
- ◐ Delete shows the panel only with a folder — M4.2; "remote operations always" → M8 (FTP / SFTP)
- ✅ Panel 300 DIP, bottom-right, rows stacked — M4.2 (manual M4.2)
- ✅ Row: description, %, bar, current file, i / n, speed (excludes paused time, fixes #18), remaining — M4.2
- ◐ Pause / resume for copy / move / duplicate, disabled for delete — M4.2 (manual M4.2); compress / extract → M8
- ✅ Cancel per row and "全部取消"; cancelling = red bar + "正在取消…" — M4.2 (manual M4.2)
- ✅ Auto-remove after 300 ms (≤ 10 items at 100 %) / 1000 ms — M4.1 / M4.2
- ✅ User cancel = neutral toast "操作已取消", never red — M4.2

### Undo / redo (6)
- ✅ Ctrl+Z / Ctrl+Y, depth `UndoHistorySize` (default 50; 10 / 20 / 50 / 100), per window — M4.1 / M4.2 (settings UI → M9)
- ✅ Push clears redo; a failed undo stays on the undo stack (exactly the remaining changes); failed redo stays — M4.1 / M4.2
- ✅ Indeterminate row "正在撤销：…" / "正在重做：…" — M4.2
- ✅ Copy undo = copies to the Recycle Bin (never permanent; changed items skipped); move undo = move back (also cross
  volume); recycle undo = restore that exact bin item — M4.1 (manual M4.2 / M4.3)
- ✅ New folder (Ctrl+Shift+N) and batch rename undoable (also partial batches) — M4.3 / M4.4 (manual M4.4)
- ✅ Toast "已完成：… — 按 Ctrl+Z 撤销" after a successful undoable operation — M4.2

### New / rename / duplicate (8)
- ✅ Ctrl+Shift+N `新建文件夹` / `新建文件夹 (1)`… in the target column, then the rename editor — M4.3 (manual M4.3)
- ✅ Target column: explicitly active column first; selected folder that is open → that folder (prd 12) — M4.3
- ◐ 新建 ▸ 新建文件夹 + ShellNew types (async, "正在加载…", rescan on every opening) in the blank context menu, created
  item selected + rename editor — M4.5 (manual M4.5); the toolbar "新建" drop-down → M5 (command bar of 02 §toolbar)
- ✅ F2 inline rename, first selection without extension, F2 cycles all → extension → name — M3.6
- ✅ Enter commits, Esc cancels, focus loss / blank click commits — M3.6
- ✅ Multi-select F2 → batch rename in every view: find / replace (case, regex via `regex-lite`), prefix / suffix,
  numbering `{name}_{n}` with start / step / digits — M4.4 (manual M4.4; regex syntax differences listed in M4.4 notes)
- ✅ Live preview; duplicates within the batch **and** against unselected items warn and disable 重命名 — M4.4
- ✅ Ctrl+D `name - 副本.ext`, `name - 副本 (2).ext` (localized `DuplicateSuffix`) — M4.3 (manual M4.3)

### Clipboard extras (7)
- ✅ Ctrl+Shift+C quoted paths, CRLF, toast 2 s; EDITs keep their own keys — M4.3 (manual M4.3)
- ✅ File copy writes no text format — M4.3
- ✅ `OleFlushClipboard` right after setting: content survives exit / crash — M4.3
- ✅ Another writer (`WM_CLIPBOARDUPDATE`, sequence differs) clears the internal state and the cut opacity — M4.3
- ◐ "粘贴" enabled with `CF_HDROP` on the system clipboard: folder / blank context menus — M4.5; toolbar paste button → M5
- ✅ Ctrl+Shift+V `name - 快捷方式.lnk` (localized, fixes #17), undoable — M4.3 (manual M4.3)
- ✅ Virtual files (`FileGroupDescriptorW` + `FileContents`) as a job: traversal guard, auto-numbered names, cancel —
  M4.3 (unit-tested parser; real RDP / Outlook source optional manual item). Drag-drop of virtual-only data is refused
  for now (M4.6 deviation 5, follow-up)

### Drag-drop (11)
- ✅ Deviation: drag out = `SHDoDragDrop` with the Shell data object (system drag image), no WinRT StorageItems — M4.6
  (manual M4.6)
- ✅ Drag in from Explorer (`CF_HDROP` / Shell ID lists) — M4.6 (manual M4.6)
- ✅ Default same volume = move, else copy (also external sources, fixes #13); Shift move, Ctrl copy, Alt link — M4.6
  (manual M4.6; cross-volume default unit-tested only)
- ✅ Effect / description recomputed on every `DragOver` from the delivered key state — M4.6 (manual M4.6)
- ✅ Deviation: system drag image (stacked icons + count) + drop description "移动到 / 复制到 / 在 %1 创建链接" instead of
  the self-drawn overlay — M4.6 (manual M4.6)
- ✅ Targets: folder item / tile / Miller item, column blank, shown folder; Details / List / Icon / Miller — M4.6
  (one pane until M5)
- ◐ Same-folder move refused — M4.6; cross-pane drops → M5 (panes)
- ✅ Miller spring folders 700 ms — M4.6 (manual M4.6)
- ⏭ Tab hover 700 ms switches tab → M5 (tabs)
- ⏭ Drop on the sidebar favorites adds a favorite → M5 / M7 (sidebar, favorites)
- ✅ Multi-selected folders moved into one of them → `Error_DropIntoSelected` toast — M4.6 (manual M4.6)

## §10 "右键菜单与 Shell" (11)
- ✅ `ShowContextMenu = false` → no menu from right-click, Apps key or Shift+F10 (also the bin menu) — M4.5 (smoke + manual)
- ✅ Apps key / Shift+F10 → app menu at the focused item's bottom-left; no selection → blank menu — M4.5 (manual M4.5;
  answers the dev-plan question "Shift+F10 扩展菜单还是普通菜单": normal menu, like Explorer)
- ✅ Access keys: native Win32 menus with `&` mnemonics (submenus scope the keys natively) — M4.5 (manual M4.5)
- ◐ File / folder / blank / drive / favorite / bin menus per 10 §8 tables — M4.5; later-milestone items **hidden**:
  extract / compress → M8, folder tag → M7, favorites add / remove → M7, open in new tab → M5, open containing folder → M7
- ✅ "显示更多选项" → native Shell menu at the same anchor (keyboard → the item), owner-draw / submenus via
  `IContextMenu2/3` forwarding, list refreshed after invoke; multi-select (one parent) and folder background menu
  (fixes 91 §10 #15–#17); Shift+right-click = extended verbs directly — M4.5 (manual M4.5)
- ✅ Shell menu on a dedicated STA, max 2 STAs, slot wait 500 ms, window keeps painting — M4.5. Pre-warm runs after the
  first Shell menu closed (user decision 2026-11-16 "改为首次打开后预热"; the first Shell menu of a session is cold)
- ✅ "以管理员身份运行" only for `.exe/.msi/.bat/.cmd` (single item) — M4.5
- ✅ 新建 ▸ 新建文件夹 + async ShellNew (loading placeholder, rescan on each opening, fixes #19), "文本文档" fallback — M4.5
- ✅ ShellNew create: `{显示名} (2){ext}`…; NullFile / FileName / Data / Command; created item selected + rename editor
  (Command entries select nothing) — M4.1 / M4.5 (manual M4.5)
- ✅ "在终端中打开" per `DefaultTerminal` (`wt` / `powershell` / `cmd`), also Ctrl+` / Ctrl+' — M4.5 (manual M4.5)
- ⏭ Photos app opened with the folder context and current sort (10 §12.2 FolderContextLauncher) → M8 (external
  integrations; prd: "only if cheap, else ⏭")

## M3 items carried into M4

- ✅ Cut opacity (§03 "hidden + cut" item) — M4.3
- ✅ Miller Ctrl+Shift+= / - toasts "列宽已均分" / "列宽已自适应" — M4.2
- ✅ Recycle Bin restore / delete results as toasts — M4.2; bin item / blank menus as native menus — M4.5
- ✅ Action log: every operation type (`Copy`, `Move`, `Delete`, `Rename`, `NewFolder`, `NewFile`, `BatchRename`,
  `Duplicate`, `Shortcut`, `Undo`, `Redo`) — M4.1 / M4.2
- ✅ Ctrl+Shift+A / Ctrl+I — M4.3; Shift+F10 / Apps key, blank-area View submenu (incl. List, fixes 91 §04 #19), Home drive
  / favorite menus — M4.5; Miller multi-select F2 — M4.4

## Totals

§06: 63 items — **52 ✅ / 6 ◐ / 5 ⏭**. §10 menu items: 11 — **9 ✅ / 1 ◐ / 1 ⏭**.
Every ◐ / ⏭ depends on a later milestone's system (sidebar / tabs / panes / command bar M5, favorites / tags M7, archives /
remote / external launchers M8, settings UI M9). The one M4-only gap the user's manual check found (M4.7 #12, Miller kept a deleted folder's
columns) was fixed in M4.7.
