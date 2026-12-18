# M5 — 90 checklist §01 + §02 + §05 and carried M3 / M4 items: done / deferred (M5.10 acceptance, 2026-11-23)

Source: `docs/spec/90-checklist.md` §01 (38 items), §02 (63 items), §05 (43 items); carried lines of
`.trellis/tasks/11-12-m3-views/m3-checklist.md` and `.trellis/tasks/11-15-m4-file-ops/m4-checklist.md` that pointed at M5.
The checklist file itself lives in the main checkout (git-ignored) and is not ticked; this file is the record. Basis:
step notes `m5.1`–`m5.9b`, the user's manual checks of M5.2–M5.9b, the M5.10 acceptance runs (`m5.10-notes.md`) and code
probes on HEAD `4982346`.

Legend: ✅ done · ◐ partial (what is missing → milestone) · ⏭ deferred → milestone · n/a (rewrite) = legacy mechanism
with no equivalent (prd decision 20). "Deviation" = done differently on purpose, recorded in the prd / step notes.
"(manual M5.N)" = confirmed by the user's manual check of that step. **"unassigned"** = not in any milestone's plan yet —
the hub decides (proposal given).

## §01 Architecture, process, startup (38)

- n/a (rewrite) Regex default timeout / NonBacktracking limit — no .NET Regex (prd 20)
- n/a (rewrite) Packaged EXE → AUMID activation of the registered Dev package — plain installer (D1, prd 20)
- ✅ Single instance: the second process forwards its arguments to the running instance and exits (no ballast, n/a) —
  M1.4 / M5.3 (hub receiver; second process exits in 54 ms, `m5.10-notes.md`) (manual M5.3)
- n/a (rewrite) GC ballast 512 / 256 / 0 MB
- ⏭ System accent colour (not in high contrast) + hover / dim variants → M9 (appearance; fixed theme colours today)
- ⏭ Language, icon pack, 7 structural glyphs / icon font before the first window → M9 (localisation / appearance; zh / en
  strings exist)
- ✅ Activation arguments from the raw `GetCommandLineW` command line (LaunchData n/a) — M5.3
- ✅ Parsing: quote tokens without escapes, argv0 skipped, `--new-window`, `--select`, last-token-first path search,
  whole-tail fallback — M5.3 (unit tests `LaunchArguments`)
- ✅ WindowsApps paths are not targets — M5.3
- ✅ Cold start with `::{CLSID}` → `explorer.exe`, no window — M5.3
- ✅ Cold start: folder → first tab; file / `--select` → parent with the item selected (folders not entered); bin → bin
  view — M3.7 / M5.3
- ✅ Forwarded launch: restore from tray / minimised → front → new tab by type (folder, select, bin) — M5.3 / M5.9b
  (smoke `fwd`; manual M5.3 / M5.9b)
- ✅ Forwarded `--new-window` only opens a window, the old one is not activated — M5.3 / M5.9b
- ✅ Forwarded `--select` reachability checked off the UI thread, unreachable → dropped — M5.3
- ✅ Requests before the first window is ready are queued in order and replayed; 15 s safety valve — M5.3
- ✅ Select suppresses auto-navigation and waits for the item (up to 2 s; equivalent of 50 ms × 40) — M5.3
- ✅ `RememberWindowPosition`: window cloaked until placed, shown after the first frame — M1.4 / M1.2
- ✅ Placement restore: min 400 × 300, inside the work area, centred when the overlap is < 100 × 100, physical px — M1.4
- ✅ Deviation: a maximised window stores its normal rect + a `maximized` flag (restored maximised); minimised never
  saved — M1.4 / M5.9b
- ✅ Ctrl+N: active tab's active pane, same size, offset 30 DIP, clamped to the work area — M5.3 (manual M5.3)
- ✅ New and tear-off windows never restore the session, one tab — M5.3 / M5.4 / M5.9a (fixes 01 #1)
- ◐ Window registry: main windows + the Action Log tool window (decision 21), tray set up after the primary's first frame —
  M5.3 / M5.6b / M5.9b; **SettingsWindow → M9**
- ✅ Equivalent: last window closed → tray icon removed → process exits (code 0, workers never joined); crash log /
  minidump instead of a clean-exit marker + Sentry (n/a) — M1.4 / M5.3 / M5.9b
- ✅ Closing the last tab closes the window — M5.2 (manual M5.2)
- ✅ `MinimizeToTray` + last visible window → hidden (not closed); several windows → only that window closes — M5.9b
  (manual M5.9b)
- ✅ Tray: left click shows all windows; menu 显示 / — / 退出; 退出 closes every window through the normal close path —
  M5.9b (manual M5.9b)
- ⏭ Live create / destroy of the icon when `MinimizeToTray` changes, product icon change → M9 (settings UI; no live sync
  yet; icon = `IDI_APPLICATION` until a product icon exists)
- ◐ Deviation: autostart via HKCU `Run\OrielFolderDev` (no MSIX startup task, prd 17); the 6-state model + enable /
  disable API are done (M5.9b); **settings switch / explanations → M9**
- ✅ `--startup`: first window to the tray (`MinimizeToTray`) or minimised, once — M5.9b
- ✅ Jump list: ≤ 10 recent folders + task 新窗口, no system groups (built 5 s after start / on change, never at close —
  fixes 01 #3) — M5.9b
- ✅ Recent folders: de-duplicated, newest first, ≤ 20, `PC` / length ≤ 3 skipped — M5.9a
- ✅ Session restore at cold start by `Tab1StartupBehavior` (default 1 = restore, prd 13), all tabs, only the active one
  loads (10 tabs: first list frame 126 ms); Tab2 rules apply when the split opens — M5.9a / M5.7 (manual M5.9a / M5.9b)
- ⏭ Onboarding window on first run → M9 (prd 20)
- n/a (rewrite) Store rating prompt
- n/a (rewrite) .NET unhandled-exception policy — Rust panics / crashes write a crash log + minidump (M1.4)
- ✅ Thumbnail worker in a `KILL_ON_JOB_CLOSE` job — M3.2 (`oriel-shell/src/thumbs/host.rs`)
- ✅ Drive list: `WM_DEVICECHANGE` 1 s debounce + 5 s poll — M5.5
- n/a (rewrite) DI lifetimes (prd 20)

## §02 Window structure and layout (63)

**Layout (4)**
- ✅ Sidebar full height, caption / toolbar / content / status only in the right column; no brand text — M5.5 (manual M5.5)
- ✅ Caption 38, status bar 28; toolbar two rows (command bar 36 + nav row) — M1 / M5.6
- ✅ Sidebar three parts: fixed header / scrolling navigation / fixed bottom bar — M5.5
- ◐ Deviation: the Action Log is its own window (decision 21), so no "hide sidebar / toolbar" mode is needed for it —
  M5.6b; **Settings (same window pattern) → M9**

**Caption (8)**
- ✅ No extended title-bar mode; drag smooth (no ~120 / s cap) — M0 / M1 (regression baseline §4.4 #3, `m5.10-notes.md`)
- ✅ Empty caption incl. right of the tabs drags / double-click maximises — M5.2 (manual M5.2)
- ✅ Tabs and + are interactive and never start a window drag — M5.2 (manual M5.2)
- ✅ Self-drawn min / max / close 46 DIP, hover / press / inactive colours, close hover #C42B1C — M1
- ✅ Snap Layouts on the maximise button — M1; re-checked with the tab strip M5.2 / M5.5 / M5.6 (manual)
- ✅ Maximised glyph U+E923, content not clipped when maximised — M1
- ✅ NC regions rewritten only on geometry changes; moving does no work; correct after DPI change — M1 / M5.2 (drag
  test: 0 events in 600 moves, CPU per move = M4 base, `m5.10-notes.md`)
- ✅ F11 full screen hides the caption buttons and their area; F11 again restores — M5.6 (manual M5.6)

**Tabs (14)**
- ✅ Tab widths 60–156, horizontal scroll on overflow — M5.2 (manual M5.2)
- ✅ Ctrl+T / + → Home tab, no split inherited — M5.2 (new tab ≤ 9 ms)
- ✅ Ctrl+W / × / middle / menu close; last tab closes the window — M5.2 (manual M5.2)
- ✅ Ctrl+Tab / Ctrl+Shift+Tab cycle — M5.2
- ✅ File drag hovering an inactive tab 700 ms switches — M5.2 (manual M5.2)
- ◐ Middle / Ctrl+Enter opens folders and drives in a new tab — M5.2; **favorites → M7**
- ✅ Tab menu 关闭 / 关闭其他 / 关闭右侧 / 移到新窗口 / 复制标签 / 保存标签布局… with the conditions — M5.2 / M5.4 / M5.9a
- ✅ Reorder after 8 DIP — M5.2 (manual M5.2)
- ✅ Tear-off into a new window (same size, follows the cursor, no flash) — M5.4 (54 ms median; manual M5.4)
- ✅ Dock onto another window's strip with a ghost tab; dragged window translucent — M5.4 (manual M5.4)
- ✅ Single-tab window: dragging the tab moves the window and can dock — M5.4 (manual M5.4)
- ✅ Per-tab split state (left / right paths, right view, active pane, ratio) survives tab switches — M5.7 (manual M5.7)
- ✅ Ctrl+N: same size, offset 30 DIP, clamped to the work area — M5.3 (manual M5.3)
- ✅ Session save / restore by `Tab1StartupBehavior`, transferable owner (amendment 13) — M5.9a / M5.9b (6 owner
  scenarios, `m5.10-notes.md`; manual M5.9b)

**Address bar (6)**
- ◐ Breadcrumb segment click navigates — M2.4; **› drop-down of sub-folders (current marked) → unassigned** (deferred out of
  M2.4; proposal M7 with the organisation features)
- ◐ Segments collapse to fit (`breadcrumb::fit`, M2.4); the exact "10 width units + …, no oscillation" rule and tooltips
  on collapsed segments → **unassigned** (proposal M9 polish)
- ✅ Click on blank / right 40 px / Ctrl+L / Alt+D / F4 → edit mode, all selected — M2.4 (Home rules M3.7)
- ⏭ Edit mode with empty text lists the 15 recent folders; completion of ≤ 10 sub-folders / drives → **unassigned**
  (recent list exists since M5.9a, no suggestion popup; proposal M7)
- ◐ Esc / blur leaves edit mode; Enter resolves paths, aliases, `shell:` (M3.7 / M5.3), UNC — M2.4; **`ms-settings:`,
  archives → M8; commands → unassigned (proposal M7)**
- ◐ Copy path: Ctrl+Shift+C and the classic pane header button with a toast — M4.3 / M5.7; **a copy-path button on the main
  address bar → unassigned (proposal M9 polish)**

**Navigation (2)**
- ✅ Back / Forward / Up / Refresh buttons, Alt+← / → / ↑, mouse side buttons — M2.4
- ⏭ Right-click Back / Forward → history menu (≤ 15) → **unassigned** (deferred out of M2.4; proposal M7)

**Sidebar (11)**
- ◐ Home — M5.5; **8 colour-tag dots → M7**
- ⏭ Favorites flat list (reorder) / tree mode → M7
- ⏭ Drop to add a favorite; favorite / sub-folder menus → M7
- ⏭ Colour-tag group → M7
- ◐ Local disks group collapsible + remembered (`SidebarLocalExpanded`) — M5.5; **cloud / network groups → M8**
- ✅ Drive menu by type (remote / cloud / removable / network / local) — M4.5 / M5.5
- ⏭ Blank-area menu 浏览网络 / 连接服务器 → M8
- ✅ Recycle Bin row with count badge, drop = recycle (no confirmation, spec) — M5.5 (manual M5.5)
- ◐ Bottom bar 操作日志 + 工作区 — M5.5 / M5.9a; **help → M7 (with the shortcut system), settings → M9**
- ✅ `SidebarShow*` settings respected (UI → M9) — M5.5
- ✅ USB 1 s debounce, 5 s poll for virtual drives — M5.5

**Toolbar (8)**
- ✅ View buttons highlight the current mode; view drop-down — M5.6 (manual M5.6)
- ◐ 新建文件夹, 新建 drop-down, cut / copy / paste / rename / delete enable rules (paste also on system `CF_HDROP`) — M5.6;
  **解压 → M8**
- ✅ Sort drop-down with marks (native radio marks, deviation), persisted — M5.6
- ◐ Split button accent when active — M5.7; **preview button → M6**
- ✅ Recycle Bin command group — M5.6
- ⏭ Search box Enter / Ctrl+Enter / Esc → M7
- ✅ Narrow window: horizontal scroll; wide: actions right-aligned — M5.6 (manual M5.6b)
- ⏭ Font scaling (tabs / toolbar / status bar; sidebar width 200 + 6L) → M9

**Status bar (1)**
- ✅ Item count, selection count + size, disk free / total, view name; empty segments hidden — M2.3 / M3.7 / M5.7 (disk
  space follows the active pane)

**Window (3)**
- ✅ Normal placement saved at close (min / max rules above) — M1.4; since M5.9b by the session owner
- ✅ Start cloaked, shown after the first frame; off-screen → centred in the work area; min 400 × 300 — M1.4
- ✅ Close-to-tray only for the last window — M5.9b

**Splitters (4)**
- ✅ Sidebar 150–400, saved (`CustomSidebarWidth`) — M5.5 (manual M5.5)
- ✅ Dual pane ≥ 150 per side, ratio per tab — M5.1 / M5.7 (manual M5.7)
- ⏭ Preview panel min 320, width saved at close → M6
- ✅ Outermost Miller column drag resizes the window (min 480 DIP, inside the work area) — M3.4

**Overlays (2)**
- ⏭ Shift+? shortcut overlay → M7 (shortcut system)
- ✅ Toast 200 ms fade-in up / 300 ms fade-out down — M4.2 (`pane/toast.rs`)

## §05 Workspaces (43)

**Layout modes and entry (4)**
- ◐ `MultiPaneLayoutMode` 0 / 1 / 2 read and applied on toggle / tab activation (clears stale state, fixes 05 #3) —
  M5.7 / M5.8; **live change from the settings page → M9**
- ✅ `MultiPaneTileArrangement` 0 / 1 / 2; the toolbar arrangement writes back and clears the weights — M5.8
- ◐ Ctrl+Shift+E / split button toggle split or workspace, disabled in bin / log — M5.7 / M5.8; **command palette → M7**
- ✅ Split button accent while classic or multi is on — M5.7 / M5.8

**Classic dual pane (11)**
- ✅ Three columns `*` / 1 px / `*`, no gap when single — M5.7
- ✅ Ratio per tab, default 0.5, ≥ 150 px per side, ≤ 300 px → 0.5, invalid → 0.5 (locked tests) — M5.1 / M5.7
- ✅ 1 px divider drag, SizeWE cursor, stops on capture loss, a tab switch during the drag does not affect the new tab —
  M5.7 (manual M5.7)
- ✅ No double-click reset — M5.7
- ✅ Right pane by `Tab2StartupBehavior` (Home / custom / `RightPanePath` → first drive (deviation: `%SystemDrive%`) →
  profile) — M5.7
- ◐ Opening the split: active = right + focus — M5.7; **closing both previews → M6**
- ◐ Closing the split: active = left + focus, right explorer kept — M5.7; **preview rules → M6**
- ◐ Per-pane header: back / forward (that pane's history, fixes 02 #9) / up / breadcrumb / copy path (toast) / sort / view —
  M5.7; **preview button → M6**
- ✅ Active pane header 1 px accent bar — M5.7
- ✅ F6 swaps the active pane and focuses it (Miller: last column, no auto-select) — M5.7
- ✅ A click on a pane's blank area activates it; right click / header clicks do not force focus — M5.7

**Multi-pane workspace (15)**
- ✅ First entry reuses the classic left / right explorers (or new, profile for empty paths); the second pane becomes
  active — M5.8
- ✅ 添加窗格: new Miller pane at the active pane's path; floating offset 24 px (cycle of 6), 420 × 300 — M5.8 (deviation:
  limit 4 panes)
- ✅ Pane close button; the last pane cannot close — M5.8
- ✅ Grid columns `ceil(sqrt(n))`, 4 panes = 2 × 2; Horizontal one row, Vertical one column — M5.1 / M5.8
- ✅ Tiled dividers 1 px, accent-dim (theme, fixes 05 #10), on top, SizeWE / SizeNS cursors — M5.8
- ✅ Divider drag adjusts only the two neighbours, sum kept, min 150 / 120 px, second drag starts where the first ended —
  M5.1 / M5.8
- ✅ Floating: move grip, 8 × 8 resize grip (plus all edges, deviation), always inside the host, min 150 × 120 — M5.8
- ✅ Tiled: drop the grip on another pane → inserted before it — M5.8
- ✅ Pane header: grip, up, refresh, path box (Enter / Esc / error popup), view drop-down (4), close — M5.8 (path box fixed
  in round 3; manual M5.8)
- ✅ Active pane 1 px accent frame, inactive subtle border — M5.8
- ✅ Click / focus anywhere activates; global commands, keys and view switches act on the active pane — M5.8 (05 #16)
- ✅ Per-pane path, history, selection, view, Home → folder preferred mode — M5.8
- ✅ Floating: activation raises; z-order normalised and bounded — M5.1 / M5.8
- ✅ Tab switches reuse the pane views — M5.2 / M5.8
- ✅ Leaving the workspace keeps the pane set; re-entry restores it (deviation: the active pane stays as the single pane)
  — M5.8

**Routing (6)**
- ✅ Paste target column: explicit active column > focused column > rightmost with selection > last; empty explorer → none
  — M4.3 / M5.7 / M5.8
- ✅ New-folder target rules (16 scenarios); select + rename only in the originating pane — M4.3 / M5.7 / M5.8 (91 §05 #16
  acceptance, 2 / 3 / 4 tiled + floating)
- ✅ After a file operation every pane of every tab of this window showing an affected folder refreshes (other windows:
  their watchers) — M5.7 / M5.8
- ◐ Pane drop: target = that pane's folder captured before the async step; same-folder move refused — M4.6 / M5.7 / M5.8;
  **archive targets refused → M8 (archives)**
- ✅ Classic pane drop overlay 0.05 accent — M5.7
- ✅ Multi: watchers cover every column of every pane of the visible tab; matching columns reload; errors do not clear —
  M5.8

**Split preview (4)** — all ⏭ → M6 (prd 18)
- ⏭ Per-pane preview column 2 px + `max(320, saved)`, width written back → M6
- ⏭ Ctrl+Shift+P / toolbar act on the active pane; header preview button acts on its pane → M6
- ⏭ Miller: preview column only for a selected file → M6
- ⏭ Non-Miller with no selection previews the folder; `PreviewShowFolderInfo` → M6

**Persistence (3)**
- ✅ Start always single; split / multi / ratio not persisted; `RightPanePath` for the next right pane — M5.7 / M5.9a
- ✅ Deviation: named workspaces in the rewrite's own `named-workspaces.json` (legacy schema, camelCase, indented, temp +
  atomic replace); legacy `workspaces.json` never touched (import M9) — M5.9a
- ✅ Workspace menu by `lastUsedAt` desc, restore / rename / delete (with confirmation, fixes 05 #8), 保存标签布局…;
  same-name save asks to overwrite — M5.9a (manual M5.9a)

## Carried from M3 (`m3-checklist.md`, lines that pointed at M5)

- ✅ Ctrl+1/2/3/4 act on the active pane (classic / multi) — M5.7 / M5.8
- ◐ View on entering a folder from Home: per-pane Home → folder preferred mode — M5.8; **`DefaultViewMode` setting → M9**
- ◐ Split start view: right pane by `Tab2StartupViewMode` — M5.7; **`Left/RightViewMode` keys are not read → M9 (settings)**
- ✅ Per-tab Miller panel (each tab keeps its Miller columns) — M5.2
- ⏭ Grouping in List / Icon — kept Details-only in M5.6 (deviation) → **unassigned** (proposal M9 with the view settings)
- ✅ Split button — M5.7
- ✅ New tab = Home; sidebar Home item — M5.2 / M5.5
- ◐ Leave-Home view priority — as above; `DefaultViewMode` → M9
- ✅ Recycle Bin: sidebar row (M5.5); running instance → new tab (M5.3)
- ✅ Bin tab name + bin glyph (fixes 02 #19) — M5.2
- ✅ "Open original location" in a new tab when asked — M5.2
- ✅ Sidebar bin icon empty / full — M5.5
- ✅ Action Log: sidebar bottom button (M5.5); deviation: own window instead of a single log tab (decision 21, M5.6b)
- ✅ Action Log closes with Esc / Ctrl+W / × (window rules) — M5.6b

## Carried from M4 (`m4-checklist.md`, lines that pointed at M5)

- ✅ Drop onto the sidebar Recycle Bin = recycle without confirmation — M5.5
- ✅ Toolbar 新建 drop-down (ShellNew) — M5.6
- ✅ Toolbar paste button enabled on system `CF_HDROP` — M5.6
- ✅ Drop targets in every pane (not only one) — M5.7 / M5.8
- ✅ Cross-pane drops (same-folder move refused by real path) — M5.7 / M5.8
- ✅ Tab hover 700 ms switches tab — M5.2
- ⏭ Drop on sidebar favorites adds a favorite → M7 (favorites)
- ✅ 在新标签中打开 shown in folder / drive menus — M5.2

## Totals

| Section | Items | ✅ | ◐ | ⏭ | n/a |
|---|---|---|---|---|---|
| §01 | 38 | 26 | 2 | 4 | 6 |
| §02 | 63 | 42 | 11 | 10 | 0 |
| §05 | 43 | 33 | 6 | 4 | 0 |
| Carried M3 | 14 | 10 | 3 | 1 | 0 |
| Carried M4 | 8 | 7 | 0 | 1 | 0 |

Every ◐ / ⏭ waits for a later milestone's system (preview M6; favorites / tags / search / command palette / shortcut
overlay M7; archives / cloud / network M8; settings UI, appearance, localisation, onboarding M9), **except six address-bar /
navigation / grouping items that no milestone owns yet** ("unassigned": breadcrumb › drop-down, collapsed-segment rule and
tooltips, recent / completion popup, address-bar commands, main-bar copy-path button, Back / Forward history menu, List /
Icon grouping). They were deferred out of M2.4 / M5.6 without a target; the hub should assign them (proposal: M7 for the
popups / history menu / commands, M9 for the polish items).
