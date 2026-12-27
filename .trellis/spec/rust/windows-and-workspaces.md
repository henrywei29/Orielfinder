# Windows, Tabs & Workspaces

> Contracts established in M5 (tabs, multi-window, workspaces; task `.trellis/tasks/archive/2026-11/11-17-m5-workspaces/`, accepted
> 2026-11-23). Decisions: that task's `prd.md` (decisions 1–21, amendment to 13); measurements and per-step details:
> `m5.1-notes.md` … `m5.10-notes.md`. Later milestones must keep these rules; change them only through a PRD decision.

## Thread per top-level window

- Every top-level window (main or tool window such as the Action Log) runs on **its own UI thread** with its own
  message loop and its own thread-local `App`. The [Threading](./threading.md) UI-thread rules apply per window
  thread.
- A window's workers post only to **that** window's HWND. No borrow of another window's `App`, ever.
- Cross-window communication = `PostMessageW` to the target HWND (or the hub) with an **owned payload** (boxed,
  reclaimed by the receiver; dropped if the target is gone). Never `SendMessageW` between window threads.
- A Shell menu, OLE drag or modal dialog in one window must never block another window.

## Process hub (`crates/oriel-ui/src/window/hub.rs`, `registry.rs`)

- A message-only window (class `identity::CURRENT.hub_class`) on its own small thread, created **before** the first
  window (no COM). It owns: the single-instance forwarding receiver (`WM_COPYDATA`; a second process always targets the
  hub, so forwarding works whichever window closed), the activation queue (requests before the first window is ready
  are kept in order; 15 s valve), the tray icon (separate hidden window because message-only windows do not receive
  `TaskbarCreated`), jump-list scheduling and "exit all".
- The **window registry** is process-wide and thread-safe: HWND, thread id, kind (`Main` / `Tool(ToolKind)`), primary
  flag, tab-strip rects (for docking), hidden / closing flags.
- The process exits (code 0) when the registry is empty. Workers are never joined (see the exit rule below).

## Session owner (amended decision 13)

- Exactly one main window is the **session owner** (`hub::is_session_owner`). Only the owner writes `TabsJson`,
  `ActiveTabIndex`, `placement`, `lastFolder`, `RightPanePath`. Non-owner windows (Ctrl+N, tear-off) write none of these
  (fixes legacy 91 §01 #1).
- The owner starts as the first window. When the owner **really closes** while other main windows remain, ownership
  moves to the most recently used remaining main window. Hiding to the tray and the tray 退出 path do **not** transfer.
- The owner saves on real close and on hide-to-tray. Settings saves merge **only the keys this window changed**, under
  a lock, with an atomic write — a window never clobbers another window's keys.
- Session and named-workspace records are **single-pane by design** (split / multi shapes are not persisted).

## Panes and routing

- Window → tabs → `Workspace` (`Single` / `Classic` / `Multi`) → panes. `PaneId`s are never reused.
- Every worker result carries its `PaneId` (+ generation); results for closed or replaced panes are dropped.
- **Command target is captured at trigger time** with the pane it came from: `{pane, view, column, items, container}`.
  No fallback to the tab's first / left pane (fixes legacy 91 §05 #16). Applies to keys, command bar, menus, F2, new
  folder, paste, ShellNew, drop, undo records.
- A file operation refreshes every pane of every tab of the window that shows an affected folder.
- Pane timers encode the pane: `platform::encode_timer(id, pane)` (`base | id << 16`); a new pane timer must also be
  added to `platform::is_pane_timer` and `App::kill_pane_timers`.
- `Workspace::all_panes()` / `Tab::all_panes()` is the **only** iteration used for tab close, tear-off and shutdown
  (covers parked classic / multi panes too).
- The window has one address EDIT and one filter EDIT; they follow the pane being edited and commit like a blur when
  another pane becomes active.

## Tab transfer format

- `workspace::tabs::TabSnapshot { panes, shape }` (shape details in `workspace/transfer.rs`) is the one format for
  tear-off, dock, Ctrl+N and "移到新窗口". New windows are **built directly** from the snapshot (no temporary tab).
- `named-workspaces.json`: legacy schema (`id`, `name`, `tabs`, `activeTabIndex`, `createdAt`, `lastUsedAt`), camelCase,
  indented, temp file + atomic replace. The legacy `workspaces.json` is never read or written.

## Commands and shortcuts (M7.1)

- Every bindable action is one entry in `crates/oriel-ui/src/command/registry.rs` (`REGISTRY`): id
  `span.<category>.<action>` (persistence key — never rename), category, default keys, `remappable`, settings-visible
  flag, `Command` variant; zh / en name in `strings/shortcuts.rs`. Window actions are wired in `window/host.rs`, pane
  actions in `pane/client.rs`; panels run a command on the window thread with `window::execute_command(id)`.
- **One dispatch path**: every global chord resolves through the per-window reverse index (`ShortcutIndex`) built
  from `window::hub::bindings()`; no hard-coded fallback for remappable commands (unbinding really removes a key).
  Element-scoped keys (buttons, EDIT Esc / Enter, list navigation, type-ahead, view Space) stay element-scoped; Dev
  diagnostic chords stay outside the registry.
- User bindings: `KeyBindingsJson` (09 §8.5 format, only differences, `[]` = unbound, overrides release claimed
  defaults, validated against the registry). Change = `window::hub::apply_and_save(&bindings)` from a worker → posts
  `WM_BINDINGS_CHANGED` to every window, each rebuilds its own index. While a shortcut is being recorded
  (`set_recording_shortcut(true)`), global dispatch is off in all windows.
- Text boxes: while an EDIT has focus, `Command::text_sensitive` commands, plain `Ctrl+A` and bare `F1` never
  dispatch; Shift+/ types `?`. Menu / tooltip key texts show the first key of the **current** binding (omitted when
  unbound), never string constants. A command whose feature is not built yet is registered and logs
  `shortcut_unavailable`.

## Message and timer ids

- M9.6: `WM_APP + 90` = `WM_SETTINGS_WINDOW` (owned hub inbox: open/section, owner, close and Dev control hooks); timer 46 = active settings scroll, 47 reserved; native settings EDIT ids 300–349. `ToolKind::Settings` has its own UI thread and closes with the last main window, without joins.

- `WM_APP + 1 … + 60` are all taken across the crates (M5 ended at `+60`: tray / startup / Dev autostart are `+56..60`).
  M6: `+61` preview results, `+62` preview media, `+63` Quick Look show, `+64` rotation saved, `+65` Quick Look deferred
  destroy, `+66` `WM_PDF_READY` (main window and Quick Look HWND), `+67` `WM_INK_READY` (Quick Look HWND; Quick Look
  `WM_COMMAND` ids 105–107). Panel timers 30–33; Quick Look HWND timers 1–2. M7: `+69` `WM_BINDINGS_CHANGED`
  (posted to every live HWND of the process after `KeyBindingsJson` is saved). `+70` `WM_SEARCH` (search owner -> window:
  `WPARAM 0` take snapshot, `1` sync EDIT, `2` apply text, `3` return focus, `13 / 27 / 40 / 113` keys from the EDIT);
  search EDIT control id 104; timer 35 = shared tooltip (`window/tooltip.rs`). Search: one owner thread per window,
  created on the first search, signalled at exit, walker threads never joined; mouse-down outside an EDIT returns
  native focus to the main window (search / address / filter). `+71` `WM_FAVORITES` (`0x8047`,
  `window/favorites.rs`: process-wide Quick Access STA worker with message pump, post-first-frame snapshot preload,
  pin/unpin/reorder broadcast to live windows, lazy `desktop.ini` custom icons; no new timer; Dev hooks `fav:*`,
  `side:hoverfav|dropfav`). `+72` `WM_TAGS_CHANGED` (`0x8048`, `window/tags.rs`: process-wide `FolderTagStore`
  singleton, post-first-frame load, lazy visible-row lookup & `desktop.ini` fallback, cross-window refresh of loaded
  Miller columns / inline trees / `labels://Color` views, M4 move/rename follow; no new timer; Dev hooks `tags:*`).
  `+73` `WM_SHELF_CHANGED` (`0x8049`) + `+74` `WM_READY` (`0x804A`), timers `36..=39` (`window/shelf.rs`: per-window
  Shelf state; only `hub::is_session_owner` loads `ShelfItemsJson` after first frame and saves it on real close /
  tray hide; `ShelfEnabled`, `ShelfSaveEnabled`, `ShelfAutoCollapse`, `AnimationsEnabled` broadcast across windows;
  immediate 0 ms leave collapse when `ShelfAutoCollapse` is true; Dev hooks `shelf:*`). `+75` `WM_PALETTE`
  (`window/palette.rs`: modal command palette `Ctrl+K`, lazy borderless EDIT id `108` created/focused via async
  `WM_PALETTE` after `painted()`, `RecentCommandIds` in `WINDOW_PREFS_SKIP`/`save_skip`, no new timer; Dev hooks
  `palette:*`).
  Before adding one, `grep -rn "WM_APP *+" crates` and take the next free number; note it in the owning module comment.
- `WM_CLOSE` `wParam`: `0` ordinary close, `1` "last tab closed", `2` forced close. Use `0` unless you mean the others.
- With `MinimizeToTray` on, `WM_CLOSE` on the last visible main window **hides** it; automation must exit through the
  tray 退出 command.

## Dev-only switches

- Flags `--dev-scope`, `--dev-localappdata`, `--dev-autostart on|off|state`; env `ORIEL_INSTANCE_SCOPE`,
  `ORIEL_DEV_SPLIT`, `ORIEL_DEV_MULTI`, `ORIEL_INDEX_ROOTS` (M7.9 semicolon-separated index roots); scoped AUMID
  `OrielFolder.Dev.scope-<s>`. They exist so tests and demos never
  forward into the user's own Dev instance. All are compiled out or rejected with the `release` feature; jump-list
  entries and the Run command of a scoped instance carry its scope so they reopen the same instance.

## Exit rule

- Nothing on the process-exit path may `join()` or wait for a thread that can block (directory watchers, icon /
  thumbnail / folder-size services): signal and abandon, the OS reclaims them. Kept on exit: the owner's session save,
  the action log, tray-icon removal, the thumbnail worker process ending. M6: preview worker, media player thread and
  Quick Look are abandoned; `PdfHost::shutdown_global()` runs after `hub::wait_empty()` and only signals the quit event
  and closes the job (never waits). The Office host (M6.7) is signalled (Quit + pipe close), never joined or killed and
  not in a Job; it quits its proven Office instances and exits on its own (also on parent death).
  `OfficeHost::shutdown_global()` may delete finished snapshot folders synchronously (a few small files) — allowed exit
  I/O, like the M6.6 snapshot release. M7.5: Quick Access STA worker (`oriel-shell::quick_access`) is signalled and
  abandoned at exit, never joined. M7.6: `window/tags.rs` background worker is signalled and abandoned at exit, never
  joined. M7.7: `window/shelf.rs` background validation worker is signalled and abandoned at exit, never joined (only
  `session owner` saves `ShelfItemsJson`). M7.9: `IndexService` (`oriel-fs::index`) and `oriel-shell::wsearch` are
  signalled via `window::index::stop()` when the last main window closes and abandoned at exit, never joined.
- Status at M5 close (open risk, not fixed): close → exit after real use is 94–175 ms with one tray-on 退出 at 220.8 ms of
  20 (budget 200), mostly pre-existing watcher / icon-service joins; a fix attempt (M5.11) showed most of the time is in
  the window's own teardown (GPU / `App` release) and was reverted. The original measurements used `D:\codex\m5-acc\longclose.ps1` and
  `perf-close.ps1`. For new shutdown measurements, keep scripts under `D:\project\Orielfolder\oriel-tests\tools` and output under `oriel-tests\runs`.

## Wrong vs Correct

```rust
// Wrong — command target taken from "the tab's first pane" when the command runs
let pane = tab.workspace.first_pane();
ops::new_folder(pane.current_folder());
```

```rust
// Correct — the pane the command was triggered in captures its own target (`pane/edit_ops.rs`
// `capture_target` / `file_target` / `toolbar_target`); the job runs against that capture
let target = pane.file_target(&ctx)?; // {pane, view, column, items, container}
ops::new_folder_in(target);           // illustrative name
```
