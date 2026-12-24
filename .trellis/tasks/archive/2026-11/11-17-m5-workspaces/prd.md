# M5 — Tabs, multi-window, workspaces

## Goal

On top of M4 (`9351da9` / `84f7fe0`): tabs (new / close / duplicate / reorder / tear-off / dock back), several
windows in one process, single instance + argument forwarding into new tabs, the rest of the 02 window shell
(sidebar, command bar, F11), classic dual pane and multi-pane workspaces (tiled incl. 2×2, floating) with per-pane
command routing (91 §05 #16 acceptance), session restore, named workspaces, tray, jump list, autostart — plus every
item M3 / M4 deferred to M5.

Sources of truth: `docs/development-plan.md` §3 M5, §4.2, §4.3 M5, §4.4; `docs/spec/01-architecture-startup.md`
(single instance, arguments, windows, exit, tray, autostart, session, jump list), `02-window-shell.md` (§1 layout,
§2.4 / §9.4 F11, §3 tabs, §5.2, §6 sidebar, §7 command bar, §9, §10), `05-workspaces.md` (whole chapter);
`90-checklist.md` §01 / §02 / §05; `91-known-issues.md` §01, §02, §05 (#16 = acceptance); `.trellis/spec/rust/`,
`.trellis/spec/project/rewrite-target-architecture.md`. Carried items: `.trellis/tasks/11-12-m3-views/m3-checklist.md`
and `.trellis/tasks/11-15-m4-file-ops/m4-checklist.md` (every line marked M5).

## Budgets (exit criteria)

| Metric | Target |
|---|---|
| Cold start → list, close → exit (code 0), first-frame working set | unchanged (≤ 150 ms, ≤ 200 ms, ≤ 150 MB) — also with a restored session of 10 tabs (only the active tab loads before the first frame) |
| Nav warm p95 5k / 25k, scroll p99 every view | unchanged (≤ 16 / ≤ 80 ms, ≤ 4 ms), also in a pane of a 2×2 workspace |
| **New window** (Ctrl+N, `--new-window`) → its first frame with the list | ≤ 150 ms (warm folder) |
| **Forwarded launch** (second process with a path) → new tab painted in the running instance | second process exits ≤ 100 ms; tab painted ≤ 200 ms after the second process started |
| **New tab** (Ctrl+T → Home painted) | ≤ 50 ms |
| **Tab switch** (cached tab painted) | ≤ 16 ms p95 |
| **Tear-off** (cursor leaves the window → new window visible under the cursor) | ≤ 150 ms, no flash / black frame, follows the cursor every frame |
| Closing one of several windows | that window gone at once; the other windows never stall (separate UI threads) |
| Working set | +1 window ≤ +60 MB; 10 tabs of ordinary folders ≤ 150 MB |
| Window drag | unchanged (no work per move); tab strip in the caption keeps Snap Layouts (§4.4 #1) |

## Decisions for M5 (this session, 2026-11-17)

1. **One UI thread per top-level window** (Explorer's model). The existing thread-local `App` stays per thread; a
   Shell menu, OLE drag or modal dialog in one window never blocks another; a window's own workers post only to it.
   Process-wide pieces become thread-safe singletons: **window registry** (HWND, thread id, kind, primary flag,
   tab-strip rects for docking), **settings store** (one `settings.json`; each window keeps its snapshot, saving
   merges only the keys this window changed under a lock and writes atomically — no window clobbers another's keys),
   **log / perf writer** (shared, per-window `window` field in events). The main thread runs the first window; when
   that window is destroyed it waits until the registry is empty; the process exits (code 0) when the last window
   closes, within the exit budget (workers never joined).
2. **Process hub**: a message-only window on its own small thread, created before the first window (no COM, ~1 ms),
   owns: the single-instance forwarding receiver (the second process targets the hub, so forwarding keeps working
   whichever window closes), the activation queue (requests before the first window is ready are queued in order,
   15 s safety valve), tray icon, jump-list updates (on a background STA), "exit all". It dispatches requests to the
   most recently active main window thread by `PostMessage` with owned payloads.
3. **Pane split** (M5.1): today's `Pane` is split into **window services** (file-op jobs + undo / redo history (per
   window, M4 decision 5), clipboard, context menus / Shell STAs, toasts, progress panel, dialogs, thumbnail and icon
   services, caches) and **pane state** (location, model, views, Miller, sort / prefs, navigation history, address,
   watch, loading, filter, rename, drag targets…). A window holds `Vec<Tab>`; a tab holds a `Workspace` (`Single` |
   `Classic { right, ratio, active }` | `Multi { panes, active, layout Tiled|Floating, arrangement, weights }`) of
   pane states with a window-unique `PaneId`. Worker results carry `PaneId` + generation; results for a closed /
   replaced pane are dropped. The M4 command-target capture gains the `PaneId`.
4. **Tabs** (02 §3): tab strip drawn in the caption (`HTCLIENT` over tabs and the + button, `HTCAPTION` over the empty
   strip, Snap Layouts unchanged), height 32, radius 8, widths `clamp((strip − 38) / n, 60, 156)`, horizontal wheel
   scroll when overflowing, active tab joins the toolbar; icons: Home / Action Log / folder / Recycle Bin (the bin
   gets its glyph — fixes 02 #19) and the split marker. New tab = **Home** (Ctrl+T, +), never inherits the split.
   Close: ×, middle button (> 1 tab), Ctrl+W, menu; last tab closes the window. Ctrl+Tab / Ctrl+Shift+Tab cycle.
   Tab context menu (native popup, M4.5 style): 关闭标签 / 关闭其他标签 / 关闭右侧标签 / —— / 移到新窗口 / 复制标签 /
   —— / 保存标签布局… with the spec conditions. Reorder by dragging past 8 DIP. Hovering a dragged file over an
   inactive tab 700 ms switches to it (M4.6 drop target). **Each tab keeps its pane states alive** (listing, scroll,
   selection, history, Miller columns, tree expansion): switching is a re-layout + paint, no reload; only the
   visible tab's panes are watched — on activation a background tab re-validates its folders (cache rules) and
   updates in place. Open in new tab: middle-click a folder / drive / Home card, Ctrl+Enter (each selected folder),
   "在新标签中打开" in folder / drive menus (M4.5 hidden item now shown), bin "open original location" with a new
   tab when asked, Recycle Bin activation from a running instance → new tab. ~~Action Log becomes a single tab~~ — **changed by
   the user 2026-11-18 (decision 21): the Action Log is a separate window**, not a tab.
5. **Multi-window** (01, 02 §3.9): Ctrl+N = new window with the active tab's active-pane location / view (legacy DTO),
   same size, offset 30 DIP, clamped to the work area (no move when the source is minimized / maximized). New windows
   and tear-off windows do **not** restore the session and **never save the session or placement** (fixes 01 #1);
   only the cold-start ("primary") window saves them, at its close.
6. **Tear-off / dock** (02 §3.8): dragging a tab out of the window (several tabs) creates a new window cloaked
   (`DWMWA_CLOAK`, transitions off) and positioned under the cursor (25 % of the caption width, 15 px), shown once
   placed; it follows the cursor until release; over another OrielFolder window's tab strip (its real tab-strip
   rect from the registry — not a 48 DIP band, fixes 02 #11) the target shows a ghost tab and the dragged window goes
   180 alpha; release there = dock at the ghost index. A single-tab window: dragging its tab moves the window and can
   dock. The tab carries a **snapshot** (header, per pane path / view / icon size, split ratio / multi-pane layout) —
   the split state survives tear-off / dock (fixes 02 #2 for those paths; history / selection are not carried).
   Mechanism (own capture + `SetWindowPos` with `SWP_ASYNCWINDOWPOS` vs. a native move loop) is chosen in M5.4 by
   measurement (smoothness, no flash, docking works).
7. **Single instance + arguments** (01 §单实例, §参数): existing mutex + WM_COPYDATA path moves to the hub. Parsing
   follows `LaunchArguments` (quote tokens without escapes, `--new-window`, `--select <p>`, last-token-first path
   search, whole-tail fallback, WindowsApps paths skipped). Running instance: folder → new tab; file / `--select` →
   new tab on the parent with the item selected (no auto-navigation into it; reachability checked off the UI thread,
   unreachable → dropped; select waits for the item up to 2 s); bin → new tab with the bin; This PC → bring to front;
   other `::{CLSID}` / unresolvable `shell:` → `explorer.exe`; resolvable `shell:` → navigate (fixes 01 #4); bin test
   unified (fixes 01 #5); `--new-window` → only a new window, the old one is not activated. Bring-to-front restores a
   tray-hidden / minimized window. Cold start: same targets in the first tab.
8. **Sidebar (02 §6) is part of M5** — needed by the M3 / M4 deferred items. Two-column shell: sidebar full height
   (incl. the caption row), splitter 150–400 saved (`CustomSidebarWidth`, default 200); fixed header **Home**;
   scrolling section **本地磁盘** (collapsible, `SidebarLocalExpanded`, drive rows 26 high, the M4.5 drive menu,
   `WM_DEVICECHANGE` 1 s debounce + 5 s poll, refresh off the UI thread); **Recycle Bin** row (empty / full glyph,
   count badge from `pane.bin.totals`, click → bin, drop = recycle **without** confirmation per spec); bottom bar
   **操作日志** + **工作区** (decision 12). `SidebarShow*` read. Not in M5: favorites + drop-to-favorite (M7),
   colour-tag dots / group (M7), cloud / network groups + network blank menu (M8), help button + Shift+? overlay
   (M7, with the shortcut system), settings button (M9). Sidebar hides in the log tab (02 §6.8).
9. **Command bar (02 §7)**: row 0 above the existing nav row — view group (4 direct buttons + view drop-down),
   新建文件夹 + 新建 drop-down (ShellNew, M4.5 data), cut / copy / paste / rename / delete with the spec enable
   rules (paste also on system `CF_HDROP`), sort drop-down (✓ field / direction / group), split button (decision
   10), bin command group in the bin; horizontal scroll when narrow, right-aligned actions when wide. Not in M5:
   search box (M7), preview toggle (M6), extract (M8), font scaling 7.3 (M9). **F11** full screen (02 §9.4) is added
   here too.
10. **Classic dual pane** (05 §经典双窗格): Ctrl+Shift+E / split button (`MultiPaneLayoutMode` 0 = Classic default,
    1 Tiled, 2 Floating — read now, UI in M9; changing it applies to the active tab and clears the stale state, fixes
    05 #3), per-tab ratio (`ClampSplitRatio`, 150 px minimum), 1 px divider drag (no double-click reset, as spec),
    per-pane 32 px header (back / forward with **that pane's** history — fixes 02 #9 — up, breadcrumb, copy path,
    sort, view), active pane = last click / focus, 1 px accent bar, F6 swaps. Right pane start per `Tab2StartupBehavior`
    (0 Home default, 1 `RightPanePath` → first drive → profile, 2 custom path) and `Tab2StartupViewMode`.
    `RightPanePath` saved.
11. **Multi-pane workspace** (05 §多窗格): tiled (Horizontal / Vertical / Grid `ceil(sqrt(n))`, 4 panes = 2×2) and
    floating; toolbar row "添加窗格" + arrangement menu; pane header (move grip, up, refresh, path box with Enter /
    Esc / error popup, view drop-down, close); tiled dividers (weights, 150 / 120 px minimums); floating move /
    resize / constrain / z-order normalisation; tiled reorder by dropping the grip on another pane; leaving the
    workspace keeps the panes. **F6 / Shift+F6 cycle panes in multi-pane too** (fixes 05 #2). Pane header strings
    localized (fixes 05 #9), dividers follow the theme (fixes 05 #10). The geometry functions are pure and carry
    the spec's locked test cases.
12. **Routing (91 §05 #16 acceptance)**: active pane = last pointer press / focus; every command (keys, command bar,
    menus, F2, new folder, paste, ShellNew, drop, undo record) uses the M4 capture of `{pane, view, column, items,
    container}` taken at trigger time; no tab-level fallback; unclear target → disabled. After any operation every
    pane of every tab of **this window** showing an affected folder refreshes (other windows: their watchers).
    Watchers cover all panes of the visible tab. Drop onto a pane's blank area = that pane's folder; classic panes
    show the 0.05 accent overlay while hovered.
13. **Session** (01 §会话, 02 §3.10): `Tab1StartupBehavior` 0 Home / **1 restore (default in the rewrite — keeps
    today's "open where I left off" behaviour; legacy default was 0)** / 2 custom path. Restore brings back **all**
    tabs of the primary window with their own view modes and the active index (fixes 01 #2 / 02 #1); only the active
    tab loads before the first frame, the others on first activation. Split / multi-pane state is not restored at
    startup (legacy design, 05 §持久化). Saved in `settings.json` (`TabsJson`-equivalent array + `ActiveTabIndex`).
    **Amended 2026-11-21 (M5.9b, after the user's manual check):** the session owner starts as the primary window and
    is handed to the most recently used main window when the owner really closes while others remain (hide-to-tray /
    退出 do not transfer); closing a non-owner window still writes nothing (01 #1 stays fixed).
14. **Named workspaces** (05 §命名工作区, 02 §6.9): stored in the rewrite's own `named-workspaces.json` (legacy schema:
    id / name / tabs / activeTabIndex / createdAt / lastUsedAt; camelCase, indented, temp + atomic replace) — the
    legacy `workspaces.json` is never touched (import = M9, D2). Menu from the sidebar button / Ctrl+Shift+W /
    tab menu: save (Ctrl+Shift+S, name dialog, case-insensitive overwrite confirm), restore (all tabs; icon size kept
    — fixes 05 #7; old tabs fully released — fixes 05 #6), rename, **delete with confirmation**, localized toasts
    (fixes 05 #8 / 02 #8).
15. **Tray** (01 §托盘): `MinimizeToTray` (default false, UI in M9): `Shell_NotifyIconW` owned by the hub, tooltip from
    the identity ("OrielFolder Dev"), app icon; closing the **last** visible window hides it instead (gone from
    taskbar and Alt+Tab); left click shows all windows; menu 显示 / —— / 退出 (exit closes every window → normal
    exit path); icon removed before exit (no ghost icon); `TaskbarCreated` re-adds it after an Explorer restart.
16. **Jump list** (01 §跳转列表): `SetCurrentProcessExplicitAppUserModelID` with a new identity field
    (`OrielFolder.Dev` / `OrielFolder`, unit-tested to differ); `ICustomDestinationList` on a background STA: up to 10
    recent folders (`IShellLink` to our exe with the path argument) + task "新窗口" (`--new-window`), no system groups;
    rebuilt off the UI thread a few seconds after the recent list changes (not at close — fixes 01 #3). Recent
    folders: de-duplicated, newest first, max 20, roots / `PC` / length ≤ 3 skipped, stored in `settings.json`; the
    address-bar edit mode list (15) uses it if M2 did not already store one.
17. **Autostart** (01 §开机自启): the rewrite is a plain installer (D1), so no MSIX startup task: **HKCU `Run` value named
    after the identity** (`OrielFolderDev`, a new identity field) with `"<exe>" --startup`; state rules mapped to the
    spec's 6 states (`StartupApproved\Run` disabled-by-user → off, not changeable; policy keys → policy states;
    missing exe → unavailable). Enable / disable API now, settings UI in M9; manual check uses a Dev-only command and
    removes the value afterwards. `--startup`: the first window goes to the tray (`MinimizeToTray`) or minimized,
    once. Never touches the release identity or anything machine-wide.
18. **Split preview → M6**: the per-pane preview column needs the preview panel (M6); M5 reserves nothing visible.
    `IsLeftPreviewEnabled` etc. are not read before M6.
19. Settings read now (UI in M9): `Tab1StartupBehavior` (1) / `Tab1StartupPath` / `Tab1StartupViewMode`,
    `Tab2StartupBehavior` (0) / `Tab2StartupPath` / `Tab2StartupViewMode`, `MultiPaneLayoutMode` (0),
    `MultiPaneTileArrangement` (2), `MinimizeToTray` (false), `CustomSidebarWidth` (200), `SidebarShow*` (true),
    `SidebarLocalExpanded` (true), `RightPanePath`, `RememberWindowPosition` (existing behaviour),
    `MillerHorizontalWheelZoneDip` (64; user 2026-11-18: wheel inside the bottom band of the Miller area scrolls the
    columns sideways, height adjustable in Settings — add the control in M9).
21. **Action Log = its own window (user, 2026-11-18: "把日志模式和未来的设置一样改成单独弹窗吧，现在这样太割裂了")**,
    replacing the log tab of M5.2 and its "hide sidebar / command bar in the log tab" rules (M5.5 / M5.6). One log window
    per process (opening it from any main window — sidebar button, existing entry points — creates it or activates the
    existing one); a normal top-level window with our custom frame (caption buttons, Snap, resize) showing only the log
    page (no tabs / sidebar / command bar), own UI thread like any window (decision 1), registry kind `Log`: never a
    forwarding / dock / Ctrl+N source, does not keep the process alive (closed when the last main window closes). Esc /
    Ctrl+W / × close it; its size / position saved separately (`ActionLogWindowPlacement`), default ~900×640 centred on the
    opener's monitor. "Open location" from a log entry opens a new tab in the most recently active main window and brings
    it to front. Live updates when any window writes a log entry. **Settings (M9) will use the same window pattern.**
20. Not in the rewrite (legacy specifics with no equivalent): GC ballast, Regex timeouts, AUMID package activation,
    rating prompt, Sentry, WinUI dispatcher workarounds, DI lifetimes — recorded as "n/a (rewrite)" in the checklist.
    Onboarding window → M9; `SettingsWindow` in the registry → M9.

## Steps (one writer at a time in `D:\project\Orielfolder\oriel-v2`; each step = its own child session; Claude writes all code — Codex is OFF)

| Step | Scope | Depends on |
|---|---|---|
| M5.1 | Pane split refactor (decision 3): window services vs pane state, `Tab` / `Workspace` / `PaneId` model with one tab + one pane (no visible change), pane-routed worker results, pure geometry module (`clamp_split_ratio`, `tile`, `constrain_floating`, divider weights, z-order normalise) with the spec's locked cases; paired perf unchanged | M4 |
| M5.2 | Tabs in one window (decision 4): strip, + / × / middle / Ctrl+T / W / Tab, menu, reorder, per-tab state, hover-switch while dragging files, open in new tab everywhere, Action Log tab, bin / original-location new tab | M5.1 |
| M5.3 | Multi-window + hub (decisions 1, 2, 5, 7): thread per window, registry, shared settings / log, Ctrl+N + placement, exit rules, forwarding to new tab / `--select` / `--new-window` / bin / CLSID, activation queue | M5.2 |
| M5.4 | Tab drag across windows (decision 6): tear-off, single-tab window move, dock + ghost + 180 alpha, "移到新窗口", snapshot transfer | M5.3 |
| M5.5 | Sidebar + two-column shell (decision 8) | M5.2 |
| M5.6 | Command bar row 0 + F11 (decision 9) | M5.5 |
| M5.7 | Classic dual pane + routing + overlays (decisions 10, 12) | M5.6 |
| M5.8 | Multi-pane tiled / floating (decision 11) + 05 #16 acceptance across 2–4 panes | M5.7 |
| M5.9a | Session restore, recent folders, named workspaces (decisions 13, 14, 16 data part) | M5.4, M5.8 |
| M5.9b | Tray, jump list, autostart (decisions 15, 16, 17) | M5.9a |
| M5.10 | Acceptance: `check.ps1` ×2, `build-dev.ps1`, paired perf vs `84f7fe0` (startup, nav, scroll, new window / tab / switch / tear-off / forwarded launch, memory), `m5-checklist.md` (01 / 02 / 05 + carried M3 / M4 items), §4.3 M5 manual list, §4.4 regression baseline, dev-plan staging | all |
| M5.11 | Exit-time fix after acceptance (user 2026-11-23) — **skipped**: Codex rounds 1–4 reverted (worker signal-and-abandon barely helped; most time is the window's own GPU / `App` teardown); user: "跳过退出耗时，直接收尾". Risk carried forward. | M5.10 |

Each step: `m5.N-brief.md` (hub) → child session implements (since 2026-11-19 all code by Codex, user: "让codex全局写code继续运行") → self-review → `tools/check.ps1`
twice (0 warnings, no intermittent tests) → Dev build into `build\m5N-target` → real-app smoke with isolated
`LOCALAPPDATA`, posted messages / Dev test hooks only (no real input, PrintWindow screenshots) → paired startup perf
→ `m5.N-notes.md` + `D:\codex\m5-manualN\demo.cmd` + Chinese manual steps → hub review + `check.ps1` ×2 → user
approval → commit by explicit path.

## Safety

- Temp dirs only under `D:\codex\m5-*` or `oriel-v2\build\`; isolated `LOCALAPPDATA` for automated runs; user folders
  `D:\project\09`, `D:\project\Orielfolder\测试文件夹` read-only; the real Recycle Bin only for our own items, never
  emptied; never touch legacy `action_log.json`, `ThumbCache\`, `Logs\Span_Debug_*`.
- Registry: only HKCU, only identity-scoped names (`Run\OrielFolderDev`), only during the manual check, removed after;
  never the release identity, never file associations. Jump list / AUMID / tray: Dev identity only.
- Several windows really run in one process now: smoke tests open / close windows through Dev hooks, never by moving
  the user's cursor; PrintWindow of our own windows only.

## Acceptance

- [x] Budgets above (paired vs `84f7fe0`, same settings, normal desktop token) — M5.10; **exception kept open**: one tray-on 退出 at 220.8 ms of 20 (M5.11 fix attempt reverted, user: "跳过退出耗时，直接收尾").
- [x] `tools/check.ps1` green twice, 0 warnings.
- [x] Manual §4.3 M5: tabs new / close / reorder / tear-off / dock back; dual pane and 2×2; 91 05-16 command-target
      acceptance in a multi-pane tab; close and reopen restores the session; minimise to tray; second launch forwards
      the path to the running instance.
- [x] Regression baseline §4.4 1–10; M2–M4 behaviour unchanged.
- [x] 01 / 02 / 05 recorded done / deferred / n/a in `m5-checklist.md`, plus every carried M3 / M4 item.
