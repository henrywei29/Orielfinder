# M7 — 90 checklist §09 + M7 extra sections: done / deferred (M7.10 acceptance, 2026-12-02)

Source: `docs/spec/90-checklist.md` §09 (72 items, = `09-search-organize.md` 本章功能清单), the M7 matching / ranking layer
(dev plan §3 M7 未来方向, prd decisions 3–4), the persistent index (prd decision 5, M7.9), the filter bar (built in M3,
re-checked here), the M5 "unassigned" navigation items (prd decision 11) and the 22 known issues of chapter 09 (prd
decision 12). The checklist file itself lives in the main checkout (git-ignored) and is not ticked; this file is the
record. Basis: step notes `m7.1`–`m7.9`, the user's manual checks of M7.1 / M7.4–M7.9, the M7.10 acceptance runs
(`m7.10-notes.md`) and code probes on HEAD `5841662`.

Legend: ✅ done · ◐ partial (what is missing → milestone or post-release item) · ⏭ deferred → milestone · n/a (rewrite) =
legacy mechanism with no equivalent. "Deviation" = done differently on purpose, recorded in the prd / step notes.
"(manual M7.N)" = confirmed by the user's manual check of that step. PR-M7-n = post-release item in `prd.md`
(PR-M7-5+ are new in M7.10).

## §09 Search and organisation (72)

**搜索语法 / search syntax (14)** — pure crate `oriel-search` (M7.2), wired in M7.4 (manual M7.4)
- ✅ Whitespace split, `"…"` / `'…'` quoted tokens, name tokens joined by one space — M7.2 (`tokenizer_and_name_groups`)
- ✅ `kind:` every §1.3 alias, case-insensitive, folders never — M7.2
- ✅ 8 extension sets exactly as §1.3 (overlaps kept) — M7.2
- ✅ `size:` presets empty … gigantic, 1024-based — M7.2
- ✅ `size:` operators `> < >= <= =`, default `>=`, bytes without unit, decimals — M7.2
- ✅ `date:` presets today … lastyear as `>=` lower bounds, Monday week start — M7.2
- ✅ `date:` `yyyy-MM-dd` + operators, `=` = same day — M7.2
- ✅ `ext:` auto dot, `;` = OR, folders never — M7.2
- ✅ Unrecognised prefix value → name text — M7.2
- ✅ Same prefix twice → last wins — M7.2
- ✅ Name matching raw substring → NFKC + upper + compact substring → per term (≥ 4 runes: 1 edit incl. adjacent swap) —
  M7.2 (NFKC via `unicode-normalization`, user-approved)
- ✅ §1.7 example table passes (all 23 legacy rows + extra Unicode rows) — M7.2; still green after M7.3 / M7.9
- ✅ `*` / `?` → anchored whole-name wildcard, no tolerance — M7.2
- ✅ **Deviation**: one linear-time wildcard engine for every pattern (greedy last-star, O(name·pattern), no regex /
  backtracking / timeout) instead of "≥ 2 inner `*` linear, otherwise backtracking" — M7.2 (cross-checked on 341 patterns)

**搜索执行 / search execution (12)** — M7.4 (manual M7.4, round 1 fixes + re-check passed)
- ✅ Ctrl+F / F3 focus the search box; disabled in Home / Action log; placeholder per mode — M7.4 (Ctrl+F / F3 via the
  dispatch hook; real keys in the M7.4 manual check). Action-log / tool-window disabled state: code probe on HEAD (`window/search.rs::search_enabled`)
- ✅ **Deviation (prd 3, dev plan 未来方向 1)**: **as-you-type** — typing starts / refines the recursive search; Enter
  focuses the first result; Ctrl+Enter re-roots at the first Miller column root; root empty / "PC" → no search — M7.4
- ✅ Empty Enter / Esc cancel and restore columns, selection, path; Esc also clears the box — M7.4 (Esc → frame 8–14 ms,
  one-offs = PR-M7-4)
- ✅ Recycle Bin: the box filters the bin itself (raw substring) — M7.4
- ✅ Walk rules: hidden per "show hidden", inaccessible skipped, junctions / symlinks listed not followed, no depth
  limit — M7.4 (walker integration tests). **Deviation**: 4-thread parallel walker (results are ranked, so BFS order is
  irrelevant); with the persistent index on, indexed roots are served from the index (M7.9) and skipped folders fall back
  to the walk
- ✅ **Deviation**: streaming every 200 results or end of a directory (dev plan), bounded channel of 8 batches with
  condvar back-pressure, progress / ranking update ≤ 100 ms, first batch and done published immediately — M7.4
- ✅ 10 000 shown (top-K **by rank**, not first-found), status "限制: 最多10000个"; corpus cap 1 000 000 entries with its
  own status note — M7.4
- ✅ Virtual column "搜索结果: {根名}", status texts searching / progress / done / no results — M7.4
- ✅ Details Location column, default 180 DIP, min 100, sortable, width remembered — M7.4 (shared with `labels://`, M7.6)
- ✅ Result menu "打开所在文件夹" opens the parent in a new tab — M7.4; **also for root-level results** (fixes 09 #12)
- ✅ Opening a folder result cancels the search first, then navigates — M7.4 (ZIP results open with the default app
  until ZIP browsing exists → M8)
- ✅ A replacing search keeps the first pre-search state — M7.4

**过滤栏 / filter bar (2)** — built in M3 (`pane/filter_bar.rs`), re-checked in M7.10
- ✅ Ctrl+Shift+F toggles; Miller → toast "not available" 2500 ms — M3 (`NOTICE_MS = 2500`); M7.1 routes the key through
  the one dispatch path; M7.10: opens via the hook, Miller shows the notice and logs no `filter_bar` event
- ✅ 300 ms debounce (`DEBOUNCE_MS = 300`), wildcard / substring filter, Esc closes and clears — M3; M7.10 (`*1*` → 2,084 / 5,000 visible 330 ms after the text, Esc on the EDIT closes)

**收藏夹 / favorites (11)** — M7.5 (manual M7.5)
- ✅ Favorites = Windows Quick Access pins; `favorites-snapshot.json` (v2 data root) painted after the first frame, then
  the STA worker reads Quick Access and replaces when different — M7.5 (snapshot → painted 36–38 ms)
- ✅ Empty / failed Quick Access → default 4 (Desktop / Downloads / Documents / Pictures) — M7.5 (`select_defaults`,
  unit-tested)
- ✅ Known-folder names localised, icon colours per §4.1 — M7.5
- ✅ Folder menu add / remove (`pintohome` / `unpinfromhome` + fallback verbs), local removal when the Shell cache lags —
  M7.5, **off the UI thread** on the shared STA worker with a message pump (fixes 09 #15); failure toast
- ✅ Favorite menu: 打开 | 从收藏夹移除 | 复制路径 · 在资源管理器中打开 | 属性 — M7.5 (sidebar and Home cards share it)
- ✅ Drag a folder onto the section to add (OLE `DROPEFFECT_LINK` + own hint), files ignored — M7.5 (hook-driven OLE
  drop; real mouse drag in the M7.10 manual list)
- ✅ Flat list drag reorder, order in `FavoritesOrderJson` — M7.5 (hook; real drag / insertion line → manual list)
- ✅ A Quick Access read that finishes after a user edit is discarded (`edit_version`) — M7.5
- ✅ Flat / tree (`ShowFavoritesTree`), tree loads children lazily on a worker. **Deviation**: the tree honours "show
  hidden" (fixes 09 #16). Toggle via palette / shortcut now; settings page → M9
- ✅ Click navigates; leaving Home / Recycle Bin restores the last view mode — M7.5
- ✅ `desktop.ini` custom icons loaded / cleared with `FolderCustomIconsEnabled` (lazy, worker) — M7.5; settings toggle UI
  → M9

**颜色标签 / folder tags (11)** — M7.6 (manual M7.6 with M7.7)
- ✅ 7 colours + None, colour values per §5.1, custom names ≤ 40 chars, no control chars (`validate_name`) — M7.6; name
  editor UI → M9
- ✅ `<data root>\folder-tags.json` (version 1, strict validation, atomic replace, load error → read-only, never
  overwritten) — M7.6 (corrupt file bytes unchanged after a failed write)
- ✅ Tagged objects never modified; legacy `desktop.ini [Orielfolder] Tag=` read-only; None writes an explicit
  `"None"` shadow — M7.6
- ✅ In-app move / rename follows (incl. sub-paths, via the M4 relocation results), copies do not — M7.6
- ✅ Sidebar 8 dots assign / clear for the current selection (files and folders), auto-enable `FolderTagsEnabled`,
  disabled without a selection — M7.6
- ✅ Folder menu "颜色标签" submenu with ✓ on the current tag — M7.6; **also on file menus** (fixes 09 #17, user decision)
- ✅ Details tag column; lazy lookup on a worker for visible rows, never during enumeration — M7.6
- ✅ Tag changes refresh every window (loaded Miller columns, expanded inline trees, `labels://` views) via the process
  hub `WM_APP + 72` — M7.6 (two-window check by the user: M7.10 manual list B6)
- ✅ Sidebar "颜色分类" collapsible (`ColorLabelsExpanded`); a colour opens Details with the `labels://Color` virtual
  list — M7.6
- ✅ Category view: read-only store index, missing paths skipped, selection kept, no paste / new, in history; **with the
  Location column** (fixes 09 #19) — M7.6 (`tags_category` 0 ms)
- ⏭ Settings page toggle + 7 name rows (save on blur / Enter) + "查看分类" dialog (opens in a new tab) → **M9** (store API
  `existing_tagged_paths` / `set_name` ready)

**Shelf (11)** — M7.7 (manual M7.7, incl. the user's round-3 requests)
- ✅ Ctrl+B toggles, Ctrl+Shift+B adds the selection, max 50 (toast when full) — M7.7
- ✅ Hidden / Collapsed (36 DIP badge) / Full (270 DIP), §6.3 animation parameters; `AnimationsEnabled` off → 0 ms snap
  (fixes part of 09 #20) — M7.7 (frames max 2.2–8.4 ms)
- ✅ **Deviation (user, M7.7 round 3)**: leaving the panel collapses it at **0 ms** (50 ms cursor poll guard, 600 ms
  expand cooldown kept) instead of 500 ms / 200 ms; header button "保持展开 / 自动收缩" (`ShelfAutoCollapse`, default
  auto) — M7.7
- ✅ Auto-shows on any pane drag; after the drag leaves: hidden when empty, collapsed with items — M7.7
- ✅ Drop onto the panel adds (our format / Unicode text / `CF_HDROP`; WinRT StorageItems n/a), duplicates ignored — M7.7
- ✅ Move here / Copy here (M4 pipeline) / Clear / Close / Delete removes the selection / hover pin + remove buttons — M7.7
- ✅ Pinned items survive move, clear and drag-out move; a pinned item's path comes from the operation result (conflict
  rename followed — fixes part of 09 #20) — M7.7
- ✅ Context menu 打开 / 转到源文件夹 / 固定 · 取消固定 / 移除; double-click opens — M7.7 (localised, fixes part of 09 #20)
- ✅ Drag-out offers `CF_HDROP` + Unicode text + our format (StorageItems n/a); a Move result removes unpinned items —
  M7.7 (unit-tested data object; real drag to Explorer in the M7.10 manual list)
- ✅ On exit `ShelfItemsJson` (with `IsPinned`) saved per `ShelfSaveEnabled` by the session owner, restored Collapsed and
  validated (fixes part of 09 #20) — M7.7
- ✅ Hidden in Action-log mode; `ShelfEnabled` off hides at once (items kept in memory) — M7.7. Settings mode does not exist
  until M9 (rule is in place); toggle UI → M9

**命令面板 / command palette (5)** — M7.8 (manual M7.8)
- ✅ Bound key toggles (default **`Ctrl+K`**, fixes 09 #1); `#40000000` overlay, 560 DIP card at top 80, item template
  per §7.1 — M7.8 (open → painted 4.1–7.8 ms)
- ◐ Catalog: commands + settings toggles + sidebar toggles + theme / density / language / icon-pack selects + 7 settings
  sections + tabs — built (M7.8); items whose feature is not built yet (theme, language, icon pack, settings sections,
  checkboxes / window position / Copilot, Git, cloud / network) show disabled → **M8 / M9** enable them
- ✅ Hangul matching (substring / 초성 / English subsequence) + `oriel-search` pinyin / acronym / tolerant layer, scoring
  100 / 90 / 60 / 50 / 40..10 with the #21 initials-order fix; empty query = 8 recents + 60, query = 80 — M7.8
- ✅ Context-disabled items at 0.4 opacity, toast on execute — M7.8
- ✅ ↑ / ↓ / Enter / Esc / click on the overlay closes (card click does not) — M7.8

**快捷键 / shortcuts (6)** — M7.1 (manual M7.1)
- ◐ §8.2 default table: all 110 ids registered with default keys; every M7-scope command is wired (one dispatch path, no
  hard-coded fallback — fixes 09 #4); 30 ids whose feature is later stay registered and log `shortcut_unavailable` →
  **M8** (`toggle.git`, `sidebar.cloud` / `network`) / **M9** (`window.settings`, `settings.theme.*`, `language.*`,
  `iconPack.*`, `open.*`, `toggle.checkboxes` / `windowPosition` / `copilot`)
- ✅ Overrides saved incrementally in `KeyBindingsJson`, user binding wins and releases the conflicting default; commands
  without default keys persist (fixes 09 #2); `Ctrl+Shift+=` / `-` real defaults (fixes 09 #3) — M7.1
- ✅ Text boxes: Ctrl+C / X / V / A and F1 never reach file commands — M7.1 (stricter v2 rule: edit keys stay in the EDIT,
  fixes 09 #22)
- ✅ Korean / Japanese IME scan-code fallback (41 / 40 / 51) — M7.1 (pure tests; a real IME layout is optional manual)
- ⏭ Settings page: category list, record a single key, reserved / structural warnings, conflict replace, reset one / all,
  save / discard → **M9** (recording / conflict / reset rules are pure logic done and tested in M7.1; several keys per
  command / unbind supported — fixes 09 #5 at model level)
- ✅ Recording blocks global shortcuts in every window (`set_recording_shortcut`, checked in the one dispatch path) —
  M7.1 (unit level; the recorder UI that sets it is M9)

## M7 matching / ranking layer (dev plan 未来方向 1–7, prd 3–4) — extra (13)

- ✅ As-you-type; appended characters refine the previous result set (`Session` refine-on-append, property-tested) — M7.3 /
  M7.4
- ✅ Multi-keyword in any order — M7.2 / M7.3
- ✅ Pinyin full + initials (`zh` / `ch` / `sh`), all polyphone readings, `ü` = `v` / `u`, only Han names precomputed —
  M7.3 (`pinyin =0.11.0`, MIT, user-approved; release third-party notice must list `pinyin` + `pinyin-data` → M10)
- ✅ English acronyms (space / `-` / `_` / `.` / case change / letter↔digit) — M7.3
- ✅ Tolerance: ≥ 4 runes, one edit (§1.7) — M7.2 / M7.3
- ✅ Ranking: last pick → class (exact > prefix > word start > substring > tolerant) → boost → shorter → shallower — M7.3
- ◐ Frecency: recent-folder rank from `RecentFoldersJson` ✅; the action log is **not** used (Codex, M7.4 — avoids reading
  the history log; decision 4 called it optional) → post-release candidate
- ✅ "Same input → last pick first" (`Picks`, `SearchPicksJson`, LRU 256, merge-on-save across windows) — M7.3 / M7.4
  (manual M7.4 incl. restart)
- ✅ Only the best 500 fully ranked, top-K 10 000 by partial selection — M7.3
- ✅ Path keywords (`src\ main`: unquoted token ending in `\` / `/`, distinct ancestors root → leaf) — M7.3 / M7.4
- ✅ Per distinct name only, 128-bit char-set bitmap + word-length pre-filter, ≥ 32 768 names → ≤ 8 scoped threads — M7.3
- ✅ First results ≤ 200 ms — M7.10: 100 k 22–23 ms, `D:\project\09` 23–26 ms, ≈ 916 k entries 108 ms (index on and off)
- ✅ Keystroke → painted ≤ 30 ms (dev-plan estimate) at the median — M7.10: medians 21.8–25.0 ms on 100 k / 09 / ≈ 916 k,
  index on and off; 54 / 62 ≤ 30, tail to 49–73 ms under desktop load stays as PR-M7-2 (staged into §4.2 as a median target)

## Persistent name index / USN / Windows Search (prd 5, M7.9) — extra (11)

- ✅ Columnar index (parent id, name id, attributes), distinct names stored once, folder delete = tombstone, lazy compact
  > 25 % — M7.9
- ✅ `name-index.bin` (`ORIX` v1, FNV-1a, temp file + `sync_all` + `MoveFileExW` write-through), truncated / bad magic /
  bad checksum → `corrupt` → silent rebuild — M7.9
- ✅ Startup catch-up with `FSCTL_READ_UNPRIVILEGED_USN_JOURNAL` (no admin, no MFT), only dirty folders re-listed; journal
  unavailable → background rescan — M7.9 (offline add / rename / delete caught up, `fallback=false`); M7.10 re-run: 10.5 ms,
  197 records, 3 dirty dirs, renamed 10 / added 30 / deleted 0 found correctly
- ✅ Recursive watcher while running, 1 s debounced batches — M7.9
- ✅ Scan threads `THREAD_PRIORITY_BELOW_NORMAL`, 4–8 — M7.9
- ◐ HDD (seek penalty) → scan only after 30 s user idle — M7.9 (unit only; this machine has no HDD) → manual / M10 other
  machines
- ✅ Default skips (AppData, caches, `node_modules`, `.git`), reparse points never followed; searching inside a skipped
  folder falls back to the walk — M7.9
- ✅ Started strictly after the first frame; zero `index_*` events before it; no new static imports (dumpbin +0 / +0) —
  M7.9; M7.10 cold-start pairs (all `index_*` after `first_frame`; imports identical to the base)
- ✅ `content:` via Windows Search (`SystemIndex`, only inside the crawl scope), else a cancellable 4 MiB UTF-8 fallback
  scan — fallback ✅ (M7.9; M7.10 1 hit in 20 ms). M7.10 found the Windows Search path never returned hits (it read the
  localized `System.ItemPathDisplay`; `Connect Timeout=3` broke `GetDataSource`) → PR-M7-7, **fixed after M7.10**: reads
  `System.ItemUrl`, fallback logs `reason=`; indexed folder 3 / 3 runs `backend=wsearch`, 2 hits in 35–100 ms; non-indexed
  folder `reason=not_in_scope`
- ✅ Signal-and-abandon on exit (scan / watcher / wsearch never joined) — M7.9 (exit while scanning 144 ms); M7.10: 135 ms
  median (max 149) while scanning `%USERPROFILE%`
- ⏭ Settings UI for `PersistentIndexEnabled` / `IndexRootsJson` / `IndexExcludedPathsJson` (+ hot restart of the service on
  change) → **M9**; `ORIEL_INDEX_ROOTS` is Dev-only (rejected in release)

## Carried — M5 "unassigned" navigation items (prd decision 11) → M9 (7)

- ⏭ Back / forward history drop-down (≤ 15 entries) → M9
- ⏭ Address-bar recent / completion popup → M9
- ⏭ Address-bar commands → M9
- ⏭ Breadcrumb `›` drop-down → M9
- ⏭ Collapsed-segment rule + segment tooltips → M9
- ⏭ Main-bar copy-path button → M9
- ⏭ List / Icon grouping → M9

## Totals

| Section | Items | ✅ | ◐ | ⏭ | n/a |
|---|---:|---:|---:|---:|---:|
| 搜索语法 | 14 | 14 | 0 | 0 | 0 |
| 搜索执行 | 12 | 12 | 0 | 0 | 0 |
| 过滤栏 | 2 | 2 | 0 | 0 | 0 |
| 收藏夹 | 11 | 11 | 0 | 0 | 0 |
| 颜色标签 | 11 | 10 | 0 | 1 | 0 |
| Shelf | 11 | 11 | 0 | 0 | 0 |
| 命令面板 | 5 | 4 | 1 | 0 | 0 |
| 快捷键 | 6 | 4 | 1 | 1 | 0 |
| **§09 total** | **72** | **68** | **2** | **2** | **0** |
| Matching / ranking layer | 13 | 12 | 1 | 0 | 0 |
| Persistent index | 11 | 9 | 1 | 1 | 0 |
| Carried M5 navigation | 7 | 0 | 0 | 7 | 0 |

◐ / ⏭ owners: M8 (Git / cloud / network commands), M9 (settings pages: tags, shortcuts, index, Shelf / favorites toggles;
palette items for theme / language / icon pack / sections; M5 navigation items), M10 (third-party notice for `pinyin`,
HDD gate on another machine), post-release (action-log frecency; PR-M7-7 Windows Search path fixed after M7.10). Nothing unassigned.

## 09 known issues (22) — fixed vs left (prd decision 12)

| # | Issue | M7 |
|---|---|---|
| 1 | Palette unreachable | ✅ fixed — `Ctrl+K` default (M7.8) |
| 2 | Bindings of commands without default keys not persisted | ✅ fixed (M7.1) |
| 3 | `Ctrl+Shift+Plus / Minus` never match | ✅ fixed — `=` / `-` real defaults (M7.1) |
| 4 | Rebind / unbind can't remove old keys (hard-coded fallback) | ✅ fixed — one dispatch path (M7.1) |
| 5 | Recording sets a single key only, no unbind | ◐ model / rules allow several keys and unbind (M7.1); recorder UI → M9 |
| 6 | `IsRemappable` unused (F11) | ✅ fixed (M7.1) |
| 7 | F1 vs ShowHelp identical | ✅ decided — F1 = help overlay (no online guide in Dev; prd 12) |
| 8 | `SettingsOpen*` don't jump to sections; shell-ext toggles no action | ⏭ M9 (settings window); `shellExt` / `shellExtras` stay no-action (legacy) |
| 9 | Conflict shows id not display name | ✅ fixed (M7.1, pure conflict logic) |
| 10 | Syntax gaps; English search tooltip | ◐ tooltip localised (M7.4); `content:` added (M7.9); negation / OR / regex / ranges / `ext:tar.gz` kept as legacy |
| 11 | No excludes / depth limit in recursive search | ◐ the persistent index skips AppData / caches / `node_modules` / `.git` by default (M7.9); the walk itself still has none (legacy kept, prd 3) |
| 12 | Root-level results lack "open containing folder" | ✅ fixed (M7.4) |
| 13 | Dead inline filter code | ✅ n/a in v2 — no such code path (M7.4) |
| 14 | Stale comments | n/a (legacy comments) |
| 15 | Favorites add / remove sync COM on the UI thread, no failure toast | ✅ fixed — STA worker + toast (M7.5) |
| 16 | Favorites tree ignores show hidden | ✅ fixed (M7.5) |
| 17 | No colour submenu on file menus | ✅ fixed (M7.6, user decision) |
| 18 | Tag store never shrinks, `"None"` records kept | left as legacy (prd 12) |
| 19 | Category view lacks the Location column | ✅ fixed (M7.6) |
| 20 | Shelf: validate never called, pinned path guessed, English strings, ignores `AnimationsEnabled`, close with items | ✅ fixed (M7.7) |
| 21 | Palette English strings, `Navigation` type, opacity, "Sidebar" group, initials order | ✅ fixed (M7.8) |
| 22 | Global shortcuts dispatched in text boxes | ✅ fixed — v2 rule: edit keys never reach file commands (M7.1) |

**Totals**: 16 fixed / decided (#1–4, 6, 7, 9, 12, 13, 15–17, 19–22), 3 partial (#5 → M9, #10, #11), 1 → M9 (#8), 1 left as
legacy (#18), 1 n/a (#14).
