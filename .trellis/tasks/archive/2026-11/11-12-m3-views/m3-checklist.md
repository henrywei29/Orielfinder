# M3 — 90 checklist §03 / §04: done / deferred (hub, 2026-11-15)

Source: `docs/spec/90-checklist.md` §03 (61 items) and §04 (69 items). The checklist file itself lives in the main
checkout (git-ignored) and is not ticked; this file is the record. Basis: step notes `m3.1`–`m3.7`, `m3.3b`, `m3.3c`,
hub reviews and code probes on `400b7e1`.

Legend: ✅ done · ◐ partial (what is missing → milestone) · ⏭ deferred → milestone. "Deviation" = done differently,
recorded in the step notes.

## §03 Miller / Details / List

### Views and switching
- ✅ ViewMode 0..10 kept and persisted
- ✅ Ctrl+1/2/3/4 (active pane = the only pane until M5)
- ✅ Ctrl+wheel 7-step sequence, no wrap
- ✅ `lastUsedFolderViewMode` written on explicit switches only
- ◐ View on entering a folder from Home: the folder view underneath (no tabs / `DefaultViewMode` setting yet) → M5 / M9
- ◐ Startup reads `ViewMode` / `IconSize`; `Left/RightViewMode` and split start → M5
- ✅ `millerClickBehavior` single / double

### Loading and state
- ✅ Lazy load, cache first, background enumeration, cancel-safe (M2)
- ◐ Hidden filtering + 50 % opacity for hidden; "cut" opacity → M4 (clipboard)
- ✅ `showFileExtensions=false` hides file extensions
- ✅ Error pages with retry; empty folder; loading indicator (M2)
- ✅ Diff refresh keeps selection / scroll; rename updates in place
- ✅ Filter bar (substring / wildcard, visible / total count) — M3.5

### Miller (M3.4)
- ⏭ Per-tab Miller panel → M5 (tabs)
- ✅ 150 ms debounce, replace / append column; file selection keeps deeper columns
- ✅ No new column on multi-select; null selection removes later columns
- ◐ `.lnk` to a folder opens the target; archives (`archive://`) → M8
- ✅ Deep paths: last 9 columns, parallel load
- ✅ Path highlight; active column accent stroke; click blank focuses the column
- ✅ Widths 220 + 6×zoom, min 150, drag 150..600, Ctrl+drag all, remembered per folder (`MillerColumnWidthsJson`)
- ✅ Outermost column drag
- ✅ Double-click handle autofit 120..600, Ctrl = all
- ◐ Ctrl+Shift+= / Ctrl+Shift+- work; the toast → M4 (no toast system yet)
- ✅ `autoFitColumnWidth`
- ✅ `millerFolderOpenAlignment` 0/1/2 with spacer
- ✅ Re-snap right when the viewport narrows; first show snaps to the last column
- ✅ New column slide-in (skipped when animations are off)
- ✅ Folder child counts (background, ≤ 2 concurrent) + chevron
- ✅ → / ← / Backspace / Home / End / Enter
- ✅ Double-click opens files; double mode opens folder columns

### Details (M2 + M3.5)
- ◐ 8 column definitions present; Location only for search results → M7 (search)
- ✅ Header menu: show / hide columns (≥ 1 kept) + group by (deviation: flat menu)
- ✅ Splitter resizes the left column only; widths global
- ✅ Header drag > 6 px reorders; order global
- ✅ Header click sort ▲/▼; CloudStatus / ColorTag not sortable
- ⏭ Git column → M8 (Git integration)
- ✅ Folder sizes computed in the background while visible
- ✅ Downloads: date descending, folders mixed, restored on leave
- ✅ Header scrolls with the list horizontally

### List (M3.1)
- ✅ Column-major layout, horizontal scroll only, `listColumnWidth` 250
- ✅ `..` first item (not selectable for rename / delete / drag)
- ✅ Size on the right

### Sort / group / tree
- ✅ Natural sort, folders first, Miller / List sort remembered (keys from M3.1)
- ✅ Details sort remembered separately (deviation: keys `detailsSortColumn` / `detailsSortAscending`)
- ◐ Grouping None / Name / Type / Date / Size persisted — Details only; List / Icon grouping → with the toolbar (M5 / M9)
- ✅ Inline tree (expand, 16 px / level, lazy, error bubble, kept across refresh / sort / group, cleared on folder change)

### Selection / keyboard / rename
- ✅ Extended selection (click / Ctrl / Shift / keyboard)
- ✅ Marquee: 5 px threshold, Ctrl XOR, 30 px edge auto-scroll, blank click clears
- ◐ Ctrl+A done; Ctrl+Shift+A (select none) and Ctrl+I (invert) → M4 (edit commands)
- ⏭ Checkbox selection mode → M9 (setting UI)
- ✅ Type-ahead: 800 ms, prefix, IME characters
- ⏭ Space → Quick Look → M6
- ⏭ Shift+F10 / Apps key menus → M4 (context menus)
- ✅ F2 rename, F2 cycles base → all → extension
- ✅ Enter / Esc / focus loss / click elsewhere; Enter after commit does not open (deviation: scroll / view switch commit)
- ⏭ Miller multi-select F2 → batch rename → M4 (renames the focused item for now)
- ✅ Odd-row zebra, off in high contrast
- ✅ Density 24 / 28 / 32
- ⏭ Drag and drop (target highlight, hint, spring folders) → M4

## §04 Icon / Home / special views

### View modes
- ✅ ViewMode 0..10
- ✅ Home / log / bin not written to the startup view
- ⏭ Settings / log mode hides sidebar and preview → M9 / M6 (no sidebar / preview yet; log page is an overlay)
- ✅ Home / log disable back / forward / up / view …; ◐ split button → M5
- ✅ Home / log block file-operation shortcuts (only those that exist in v2)
- ✅ Bin status bar: count + selection, no disk space

### Icon view (M3.3)
- ✅ Ctrl+4 → last icon size (default medium)
- ✅ View menu with the four icon sizes
- ⏭ Blank right-click "View" submenu → M4 (context menus)
- ✅ Ctrl+wheel steps through icon sizes, capped
- ✅ Small 140×28 / medium 160×52 cell sizes
- ✅ Large 110×120 / XL 240×260
- ✅ Small / medium UniformToFill, large / XL Uniform
- ⏭ Colour tags, folder tag dots, cloud badges → M7 / M8 (drawing hooks kept)
- ✅ Small row height / margins follow density
- ⏭ Group headers in Icon view → with the toolbar (see grouping above)
- ✅ Thumbnails load when visible, released when recycled (cloud / tags → M7 / M8)
- ◐ Extended multi-select done; checkbox mode → M9
- ◐ Select all done; none / invert → M4
- ✅ Marquee (5 px, 30 px edge auto-scroll)
- ✅ Arrows / Home / End grid navigation; Enter / double-click; Backspace
- ◐ Space as a type-ahead character done; Quick Look → M6
- ✅ Printable characters prefix jump
- ✅ F2 rename with cycle; Enter / Esc / focus loss; Enter after commit does not open
- ⏭ Context menus, Shift+right-click → M4
- ⏭ Drag out / drop in → M4

### Home (M3.7)
- ◐ Address-bar aliases (home / 主页 / This PC …) done; new tab = Home and the sidebar item → M5
- ✅ Address bar single segment "主页"
- ◐ Devices and drives + favorites; cloud / network sections → M8
- ✅ Drive cards 220×80 with glyph, name, capacity bar and text
- ⏭ Cloud / network cards → M8
- ◐ Favorite cards 120×80; `desktop.ini` custom icons → M7
- ✅ Hover shadow / pressed state (manual check by the user)
- ✅ Shadow clears on fast exit / leaving Home
- ◐ Drive click navigates and restores the view; FTP(S) dialog → M8
- ✅ Favorite click: navigate if it exists (deviation: missing → normal folder error page, fixes 91 §04 #18)
- ⏭ Drive / favorite context menus → M4
- ◐ Leave-Home view priority: folder view underneath (tabs / settings → M5 / M9)
- ✅ Ctrl+L on Home switches to Miller and edits the address bar

### Recycle Bin (M3.7)
- ◐ `shell:RecycleBinFolder`, localized aliases, start argument; sidebar → M5 sidebar; "running → new tab" → M5
- ◐ Bin replaces the current view, address bar "回收站"; tab name → M5
- ✅ Toolbar: restore / delete permanently (disabled without selection), empty (red), refresh
- ✅ Columns, date format, 1024-based size; resizable
- ✅ Default deleted-date descending; header sort ▲/▼
- ✅ Enter / double-click → properties; Delete with confirm (default cancel); Ctrl+Z restore; F5; Ctrl+A; Ctrl+C/X/V inert
- ✅ Esc clears only the filter; back / forward / up inert
- ✅ Filter: `ext:`, `*.ext`, `*kw*`, plain text
- ⏭ Item / blank context menus → M4
- ◐ Restore without confirm; result toasts → M4 (toast system); deviation: name collision restores as "名称 - 副本"
- ✅ Empty after confirm, silent system empty (user-only manual check)
- ◐ Open original location navigates this pane; new tab → M5
- ✅ Empty state
- ⏭ Sidebar bin icon empty / full → M5 sidebar (`pane.bin.totals` kept)

### Action Log (M3.6)
- ◐ Store at `ActionLogV2\action_log.json`, 1000 entries; rename entries only — other operations / undo / redo → M4
- ◐ Opened as an overlay page (deviation); bottom bar button / single log tab → M5
- ◐ Esc closes the page; Ctrl+W / tab rules → M5
- ✅ Latest 100, filters all / copy / move / delete / rename / error with error count
- ✅ Entry: icon, description, today / yesterday / MM/dd, success / failure, error text
- ◐ Expand: target path, ≤ 20 files; "Open folder" navigates this pane (deviation, not Windows Explorer)
- ✅ Clear without confirm
- ✅ Empty state for an empty filter

### Settings
- ⏭ All 8 items (settings window, live updates, navigation, shortcuts, about, command palette) → M9

## Totals

§03: 61 items — 46 ✅ / 8 ◐ / 7 ⏭. §04: 69 items — 35 ✅ / 16 ◐ / 18 ⏭ (8 of them the settings window, M9).
(Some lines above merge two checklist items.)
Every ◐ / ⏭ depends on a later milestone's system (tabs and sidebar M5, context menus / drag-drop / toasts /
edit commands M4, Quick Look M6, search / tags M7, cloud / Git / FTP / archives M8, settings M9). No M3-only gap
is left open, except **Ctrl+Shift+A / Ctrl+I**, which are small and are assigned to M4 with the other edit commands.
