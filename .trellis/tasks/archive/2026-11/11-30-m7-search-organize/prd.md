# M7 — Search and organisation

## Goal

On top of M6 (`40a54c2`, M6 closed; cold start 130–134 ms): everything of spec chapter 09 — search syntax, recursive
search with streaming results, filter bar (already built in M3, verified here), favorites (= Windows Quick Access),
colour labels / folder tags, Shelf, command palette, the complete shortcut system — **plus the matching / ranking
layer the user added on 2026-11-30** (dev plan §3 M7 "未来方向 → 匹配与排序层": as-you-type, multi-keyword, pinyin full
+ initials, English acronyms, 1-edit tolerance, ranking by match position / frecency / last pick, path keywords).
The persistent name index + USN catch-up + Windows Search content search of the same "未来方向" section is an
**optional** step (M7.9), decided with measured numbers after M7.4 (decision 5).

Sources of truth: `docs/development-plan.md` §3 M7 (incl. 未来方向), §4.2 (search first results ≤ 200 ms), §4.3 M7,
§4.4; `docs/spec/09-search-organize.md` (whole chapter, 72-item checklist, 22 known issues); `02-window-shell.md` §6.7
(sidebar bottom bar help button), §11.1 (help overlay), §11.3; `03-views-miller-details-list.md` §3.4 (filter bar,
done in M3), location column; `04-views-icon-home-special.md` (Home favorites section); `06-file-operations.md`
(move / copy pipeline used by Shelf, path relocation used by tags); `90-checklist.md` §09; `91-known-issues.md` §09;
`.trellis/spec/rust/` (all, esp. `crate-boundaries.md`, `threading.md`, `windows-and-workspaces.md`,
`identity-and-data.md`, `logging-and-perf.md` startup rule, `unsafe-and-com.md`, `testing-and-verification.md`).
Carried: M5 "unassigned" navigation items (decision 11). Legacy reference (read-only):
`legacy/v1/src/OrielFolder/OrielFolder/{Helpers/SearchQueryParser.cs, Helpers/SearchNameMatcher.cs,
Helpers/WildcardRegex.cs, Helpers/SearchFilter.cs, Helpers/HangulSearchHelper.cs, Helpers/FavoritesSnapshot.cs,
Services/RecursiveSearchService.cs, Services/FavoritesService.cs, Services/FolderTagService.cs,
Services/ShelfService*.cs, Services/KeyBindingService.cs, Models/ShortcutCommands.cs, Models/KeyBinding.cs,
MainWindow.{KeyboardHandler, CommandPaletteHandler, ShelfHandler, FolderTags, ColorLabelCategories}.cs,
ViewModels/ExplorerViewModel{,.ColorLabels}.cs, Views/HelpFlyoutContent.xaml(.cs)}` and the legacy tests
(`legacy/v1/tests/test-search-*.ps1`, `OrielFolder.Tests/Helpers/SearchQueryParserTests.cs`,
`.../KeyBindingServiceTests.cs`, `.../FolderTagServiceTests.cs`, `.../ShelfServiceTests.cs`,
`.../HangulSearchHelperTests.cs`). rustyfiles (MIT, github.com/gelenmedya/rustyfiles @ `eaa4faf`) is **not** cloned
locally; a step that wants to read it clones it into `D:\codex\rustyfiles-ref\` (Codex has no network).

## Budgets (exit criteria)

| Metric | Target |
|---|---|
| Cold start → list, close → exit (code 0), first-frame working set | unchanged (≤ 150 ms — now 130–134 —, ≤ 200 ms, ≤ 150 MB): search box, favorites section, colour-label dots, tag column and Shelf badge paint in the first frame from in-memory state; **no file I/O, Shell COM, search / scan threads or new static imports before the first frame** (favorites snapshot, tags store, Shelf items loaded after it — M6 startup rule) |
| Search first results (keystroke / Enter → first batch painted) | ≤ 200 ms (§4.2) on a generated 100 k-entry tree under `D:\codex` and on `D:\project\09` (read-only) |
| Keystroke → results updated once the walk has finished (refine on cached names) | target ≤ 30 ms (dev-plan estimate; measured in M7.4, written into §4.2 via the M7.10 staging if met) |
| UI while results stream | frame ≤ 16 ms; scroll / frame p99 ≤ 4 ms (§4.2) |
| Esc / empty Enter → original view restored | next frame (≤ 16 ms); walker threads stop ≤ 100 ms |
| Close → exit with a search running, a Quick Access pin in flight, Shelf animating | ≤ 200 ms (signal and abandon, never join — M5 exit rule) |
| Shortcut dispatch | no measurable change; help overlay / command palette open → painted ≤ 16 ms; palette typing → list ≤ 16 ms |
| Favorites / tags / Shelf | Quick Access read / pin / unpin and tag store writes never on the UI thread (fixes 09 #15); Shelf animation frames ≤ 16 ms |
| Memory | transient search name cache freed when the search ends (working set back within +10 MB after Esc); reported per 100 k entries |
| Window drag, scroll, nav, preview budgets | unchanged (§4.2, M6 prd) |

## Decisions for M7 (hub, 2026-11-30 — **confirmed by the user 2026-11-30** with "开始 M7.1", relayed by the rewrite hub: defaults kept — M7.9 decided after M7.4's numbers, palette `Ctrl+K`, M5 navigation items → M9, colour submenu also on file menus)

1. **Shortcut registry first (M7.1).** Every later step binds keys; doing the registry first means each new command
   gets its `span.*` id, default keys, display name and persistence once, instead of a rewrite at the end. It is a
   foundation API (decision class "当场修" if wrong).
2. **Where the code lives.** New pure crate **`oriel-search`** (no Win32; depends on nothing but std, later the pinyin
   table): query parser, name matcher, linear glob engine, matching / ranking layer, top-K, picks, refine rules.
   Directory walking (Win32) → `oriel-fs::search`; optional index / USN → `oriel-fs::index`. Command registry, key
   strings, merge / conflict / recording rules → `oriel-ui::command` (pure parts unit-tested); Quick Access COM →
   `oriel-shell::quick_access`; tag store → `oriel-core::tags` (file + JSON like `settings.rs`); Shelf model →
   `oriel-core` / `oriel-ui` pure; OLE drop targets / data objects reuse `oriel-shell::dragdrop`. Root `Cargo.toml`
   changes only for the new crate and approved dependencies.
3. **As-you-type search** (dev plan 未来方向 1, replaces 09 §2.1 "Enter only"): typing in the search box starts one
   recursive walk of the root (current folder of the active pane; Ctrl+Enter = first Miller column root) on a search
   pool; walked entries are kept as a **transient per-search name cache** (parent id + name id, distinct names
   stored once); every keystroke re-matches the distinct names, appending characters filters only the previous
   result set; results stream in batches (every 200 results or end of a directory) with generation tags; Esc / empty
   Enter cancels and restores (09 §2.1 / §2.3 rules kept: replaced searches keep the first pre-search state, opening a
   folder result cancels first, Recycle Bin uses its own filter, root empty / "PC" → no search). Results are shown in
   relevance order (column-header click re-sorts as usual); 10 000 shown at most (top-K by rank, not first-found).
   Walk rules per 09 §2.2 (hidden per settings, inaccessible skipped, reparse points listed but not followed, no depth
   limit; legacy known issue #11 "no excludes" kept unless the user asks).
4. **Matching / ranking layer** (未来方向 2–7, 性能做法): computed per distinct name only, char-set bitmap pre-filter
   before tolerant comparison; pinyin full + initials precomputed only for names with Han characters, all readings of
   polyphones; acronyms split at space / `-` / `_` / `.` / case change; ranking = name-prefix > word-start > middle,
   then frecency (recent folders + action log) and "same input → last pick first" (`Picks`, persisted); only the best
   few hundred are fully ranked. 09 §1.7 table must still pass exactly. Pinyin data source needs the user's approval
   (decision 8).
5. **Persistent index + USN + Windows Search = M7.9 — DECIDED 2026-12-01 by the user: do it** ("持久索引要做",
   after M7.4's numbers: whole-profile walk 25 s / 912 k entries / 186 MB transient corpus; normal folders already fast).
   Original proposal: M7.4 measures the transient-cache approach on a large
   tree (e.g. `C:\Users\<user>` read-only walk or a generated 1 M-entry tree). If first results ≤ 200 ms and
   keystroke ≤ 30 ms hold for normal folder sizes, the hub proposes leaving the index as a "未来方向" item; otherwise
   M7.9 ports rustyfiles' `nameindex.rs` / `usn.rs` / `indexer.rs` (MIT notice kept, windows 0.62 → 0.58, our
   threading model, low-priority scan threads, HDD idle gate, default skips, index file in the identity data root,
   `FSCTL_READ_UNPRIVILEGED_USN_JOURNAL`, no MFT, no admin) and Windows Search for content queries. The user decides.
6. **Favorites = Windows Quick Access** (09 §4, product rule kept): snapshot `favorites-snapshot.json` in the **v2**
   data root (new file; legacy MSIX snapshot never read), Quick Access read / pin / unpin on a dedicated STA worker
   with message pump (fixes #15), `FavoritesOrderJson` in the M5 settings store, flat + tree modes (tree honours "show
   hidden" — fixes #16), Home page favorites section fed from the same list. **Test safety**: automated runs pin only
   their own folders under `D:\codex\m7-*` and unpin them afterwards; reading the user's list is fine; never unpin /
   reorder the user's own items.
7. **Colour labels** (09 §5): store `<data root>\folder-tags.json` (format / strict validation / atomic write / load
   error → read-only per §5.2; new file in the identity table, legacy store not read — import is M9); legacy
   `desktop.ini [Orielfolder] Tag=` read-only compatibility kept; tags follow in-app moves / renames (hook into the
   M4 relocation results), not copies; lazy tag lookup on a worker (never in enumeration); refresh across all windows
   via the process hub; `labels://Color` category view in Details with the **location column** (fixes #19);
   proposal: the colour submenu also on **file** context menus (fixes #17 — the user confirms).
8. **New third-party crates need the user's approval** (asked in the step's brief): pinyin data (**`pinyin` crate chosen by the user 2026-12-01**, after a licence check, or a generated static table from Unicode Unihan `kMandarin`), `unicode-normalization` for NFKC (**approved 2026-12-01**,
   M7.2), and for M7.9 possibly `rayon` /
   `parking_lot` (default: our own threads, no new crates).
9. **Command palette** (09 §7): implemented (dev plan lists it in scope); legacy hid it — proposal default key
   `Ctrl+K`; catalog per §7.2 (incl. the preview toggles M6 moved here), matching = Hangul initials + our pinyin /
   acronym / tolerant layer from `oriel-search`, scoring / recents per §7.3–7.4 with the #21 fixes (localised texts,
   initials scoring order).
10. **Settings read now, UI in M9** (like M6): `FolderTagsEnabled`, tag names, `ColorLabelsExpanded`,
    `ShowFavoritesTree`, `SidebarShowFavorites`, `FolderCustomIconsEnabled`, `ShelfEnabled`, `ShelfSaveEnabled`,
    `ShelfItemsJson`, `KeyBindingsJson`, `RecentCommandIds`, `FavoritesOrderJson`. Moved to **M9** (recorded in
    `m7-checklist.md`): the settings → shortcuts page (but the recording / conflict / reset rules are pure logic done
    and tested in M7.1), the colour-label name editor + "查看分类" dialog, settings toggles UI.
11. **M5 "unassigned" navigation items** (back / forward history menu ≤ 15, address-bar recent / completion popup,
    address-bar commands, breadcrumb › drop-down, collapsed-segment rule + tooltips, main-bar copy-path button, List /
    Icon grouping) are not chapter 09. Proposal: **M9 polish**, unless the user wants an extra M7 step for the popups /
    history menu (the M5 hub's proposal).
12. **Known issues fixed while porting** (free or marked as bugs): 09 #1 (palette reachable), #2 (commands without
    default keys persist), #3 (`Ctrl+Shift+=` / `-` real defaults), #4 (no hard-coded fallback: one dispatch path),
    #5 (pure recording rules allow several keys / unbind — UI in M9), #6 (F11 non-remappable honoured), #9 (conflict
    shows display name), #12 ("open containing folder" also for root-level results), #13 (no dead inline filter),
    #15, #16, #19, #20 (Shelf: validate items, pinned path from the operation result, localised strings, honours
    `AnimationsEnabled`), #21, #22 (text boxes keep the v2 rule: edit keys never reach file commands). #7: 02 §11.1
    says F1 opens online help, legacy code toggles the overlay; there is no online guide in Dev → F1 = overlay. #10
    (syntax gaps), #11 (no excludes), #18 (store never shrinks) stay as legacy unless the user asks.

## Steps (one writer at a time in `D:\project\Orielfolder\oriel-v2`; each step = its own child session; **all code by Codex**)

| Step | Scope | Depends on |
|---|---|---|
| M7.1 | **Shortcut system** (decision 1): command registry with every 09 §8.2 id / category / display name / default keys / remappable / settings-visible flag; key-string format §8.3; `KeyBindingsJson` persistence + merge + release rules §8.5; one dispatch path for all global keys (keymap, tab strip, workspaces, menus' shortcut texts) — no hard-coded fallback; text-box protection + scan-code fallback §8.4; conflict + recording rules §8.6 / §8.7 as pure logic; settings-toggle commands for settings that exist; help overlay (02 §11.1, Shift+/ and F1, sidebar bottom-bar help button); not-yet-built commands registered (wired by their step) | M6 |
| M7.2 | **Search syntax and matcher core** (new crate `oriel-search`, pure): tokenizer + quotes, `kind:` / `size:` / `date:` / `ext:` exact tables and fallbacks, override rule, name matcher of §1.7 (NFKC, compact, words, 1 edit ≥ 4 runes, rune-based), linear-time glob engine for `*` / `?` (no backtracking, no regex crate), `SearchQuery` → predicate over entry facts; the legacy test tables ported | M7.1 (ordering only) |
| M7.3 | **Matching and ranking layer** (decision 4; dev plan 未来方向 1–7): distinct-name store, char-set bitmap pre-filter, multi-keyword any order, pinyin full + initials (approved data source), acronyms, tolerant words, path keywords, ranking + top-K, frecency inputs, `Picks` model (persistence in M7.4), refine-on-append; micro-benchmarks for 100 k / 1 M distinct names | M7.2 |
| M7.4 | **Search box and recursive streaming search** (decision 3): command-bar search box (native EDIT, IME, placeholders per mode, disabled in Home / log), Ctrl+F / F3, as-you-type, Enter / Ctrl+Enter / Esc / empty Enter, parallel walker in `oriel-fs::search` with batches + backpressure + generations + cancel + 10 000 cap, transient name cache, virtual "搜索结果: {根}" column, location column (Details), status texts, open-containing-folder (fixes #12), result open rules, Recycle Bin filter, perf events, exit rule; measures decision 5 | M7.3 |
| M7.5 | **Favorites** (decision 6): sidebar section (flat / tree), snapshot after first frame, STA Quick Access reader + pin / unpin verbs with fallbacks + lag fix, context menus (folder: add / remove; favorite: open / remove / copy path / open in Explorer / properties), drag-to-add (OLE drop, Link effect, custom hint), drag reorder + `FavoritesOrderJson`, discard read when edited meanwhile, known-folder names / colours, desktop.ini custom icons, click navigation rules, Home favorites section | M7.1 |
| M7.6 | **Colour labels / folder tags** (decision 7): `folder-tags.json` store, sidebar 8 dots (selection, auto-enable, disabled without selection), context submenu (folder; file per decision), Details tag column with lazy worker lookup, cross-window refresh incl. loaded Miller columns / expanded trees, move / rename follow, sidebar "颜色分类" section (`ColorLabelsExpanded`), `labels://Color` view (history, read-only, no paste / new, keeps selection, location column) | M7.1 |
| M7.7 | **Shelf** (09 §6 + #20 fixes): Hidden / Collapsed 36 px badge / Full 270 px states with §6.3 animations (honouring `AnimationsEnabled`), leave → 500 ms shrink, 600 ms cooldown, auto-show on pane drags, drop-to-add (our format / text / CF_HDROP), move / copy here through the M4 pipeline (pinned items kept, path from the result), clear / close / Delete / pin / remove / open / go to source, drag-out (CF_HDROP + text + our format; Move removes unpinned), `ShelfItemsJson` persistence + restore collapsed, hidden in settings / log modes, `ShelfEnabled`; per-window ownership + which window saves (decided in the brief) | M7.1 (M7.5 for OLE drop reuse) |
| M7.8 | **Command palette** (decision 9): overlay + card + item template, catalog §7.2 (commands, settings toggles, sidebar toggles, selects, settings sections, tabs), matching (Hangul initials + `oriel-search` layer), scoring / ordering / limits §7.3, context availability (disabled items + toast), recents `RecentCommandIds`, ↑ / ↓ / Enter / Esc / click-outside | M7.1, M7.3 |
| M7.9 | **Persistent name index + USN catch-up + Windows Search content search** (decision 5 — the user decided to do it, 2026-12-01; order relative to M7.5–M7.8 decided with the user) | M7.4 |
| M7.10 | **Acceptance**: `check.ps1` ×2, Dev build, paired perf vs `40a54c2` (cold start, close → exit with search running, search first results, keystroke refine, streaming UI frames / scroll, palette / overlay open, Shelf animation, memory after Esc), `m7-checklist.md` (09 ×72 + filter bar re-check + moved items), §4.3 M7 manual list, §4.4 regression baseline, dev-plan / §4.2 staging under `D:\codex\m7-plan-staging\` with a hash-checked install script for the user | all |

**Test economy (user rule 2026-11-25)**: inside M7 nothing already tested is re-tested — each step verifies only what
it changes (one green `check.ps1`; perf only for metrics the step can affect); the hub accepts on the child's report
without re-running; every full re-run (paired perf of all metrics, regression baseline, checklist) happens once in
M7.10.

Each step: `m7.N-brief.md` (hub) → child session (`start_session` user_asked, fresh, no worktree, title
"M7.N <简短中文名>") → Codex writes all code (`/codex:rescue`) → child accepts on Codex's report → `tools/check.ps1`
once green (0 warnings) → Dev build into `build\m7N-target` → real-app smoke with isolated `LOCALAPPDATA` + private
`ORIEL_INSTANCE_SCOPE`, Dev hooks / posted messages only, PrintWindow screenshots → perf on the normal desktop (only
what the step can affect) → `m7.N-notes.md` + `D:\codex\m7-manualN\demo.cmd` + Chinese manual steps → hub: Trellis
sync (`task.json`, `add_session.py`, `handoff.md`), Chinese report to the user → commit only after the user's explicit
approval.

## 正式版后 bug (post-release bugs)

User rule 2026-11-25: any bug or budget miss that does not touch the foundation / framework (threading, exit, render,
data model, crate boundaries, APIs other steps build on) is recorded here and fixed after release — not inside M7.
Optimisations of finished features → `docs/after-main-checklist.md` (via staging); unbuilt ideas → the dev plan's
"未来方向" (via staging). Optimisations that need foundation changes are asked first.

| # | Step | Item | Measured vs budget | Planned fix |
|---|---|---|---|---|
| PR-M7-1 | M7.3 | Pre-existing flake `oriel-shell/tests/thumbs.rs::idle_shutdown_under_shared_app_budget` (45 ms `wait_stopped`, tracked since M5.6b) failed 3 of 4 full `thumbs` runs on a loaded desktop (passes 5/5 alone); blocks `check.ps1` | test only, unrelated to M7 | widen / restructure the shutdown-time assert or run it serially; re-check on a quiet desktop in M7.10 |
| PR-M7-2 | M7.4 | Keystroke → results painted at 100 k entries at the 30 ms line | median ≈ 29 ms, 14/24 ≤ 30, worst 53 ms under desktop load (engine 10–14 ms; delivery + new-page paint 7–19 ms) | cheaper repaint of a fully new results page / coalesce delivery; re-measure in the M7.10 paired run |
| PR-M7-3 | M7.4 | Working set after Esc on a ~1 M-entry search | +12–14 MB vs ≤ +10 MB (holds per 100 k) | allocator / cache retention after freeing the corpus — trim after cancel |
| PR-M7-4 | M7.4 | Esc → restored frame one-offs | 23–24 ms in 2 of ~12 runs vs ≤ 16 ms | **closed in M7.10** (not reproduced: 4.8–10.6 ms in 17 / 17); re-open if seen |
| PR-M7-5 | M7.10 | Test fixtures name temp dirs `pid + nanos`: two parallel tests in one binary collide (`oriel-pdfhost/tests/pdf_host.rs:433` AlreadyExists; `oriel-app/tests/live_refresh.rs` share a dir / events file) — 3 of 9 `check.ps1` runs failed on it | test only (alone 10 / 10, 5 / 5) | **fixed in `3d77c04`** (M7.10): per-process atomic counter + `create_dir` for fixture dirs, regression test |
| PR-M7-6 | M7.10 | Cold start +15 ms vs M6 close | 121.2 vs 106.3 ms (≤ 150 ✅): +5.7 pre-`main` (exe +1.47 MB, same imports), +3.6 window creation, +4.1 text-engine setup | **fixed in `3d77c04`** (M7.10): pinyin table as `build.rs`-generated integer index (far fewer `.rdata` relocations), search inbox / tooltip created after the first frame; gap +15 → ≈ +3 ms |
| PR-M7-7 | M7.10 | `content:` never uses Windows Search (always the substring fallback) | indexed folder, 3 / 3 runs `backend=fallback`; `ItemPathDisplay` is localised (`C:\用户\…`), `ItemUrl` is `file:C:/Users/…` | **fixed in `3d77c04`** (M7.10; user 2026-12-03 "保留一起提交", replaces the earlier "放正式版后"): reads `System.ItemUrl`, dropped the `Connect Timeout` that failed `GetDataSource`, logs the fallback reason; indexed folder goes through Windows Search on the desktop |
| PR-M7-8 | M7.10 | Scroll draw p99 +0.4–0.5 ms vs base in every view | Details 2.54 vs ≤ 2.10, List 3.29 vs 2.68, Icons 1.96 vs 1.63, Miller 2.84 vs 2.42 (all ≤ 4 ✅) | **fixed in `3d77c04`** (M7.10): sidebar cached as an `OpaquePanel` bitmap (`PanelKey` invalidation), empty tag cells no longer laid out; scroll draw p99 back to base noise |

**Candidates for `docs/after-main-checklist.md`** (staged in M7.10): M7.3 top-K cost at 1 M entries (15–43 ms; bounded heap over class buckets); refine for 1–2-character terms evaluates every name; M7.2 wildcard matcher ASCII byte path; M7.4 corpus ~205 B / entry (1 M cap ≈ 200 MB), keystroke at ~0.5 M distinct names 22–78 ms, exe +822 KiB; M7.5 `WM_FAVORITES` (`0x8047`) synchronous refresh of sidebar + Home cards measured 13.1–15.9 ms (near the 16 ms line — batch or cache Home card textures if large favorites lists cause frame drops).

## Safety

- Codex writes all code; Claude plans / briefs / accepts; Claude writes only when both Codex accounts are out of
  quota (say so). Codex via `CODEX_HOME=%USERPROFILE%\.codex-agents`, Work account first
  (`Switch-CodexAccount.ps1 use work`; on usage limit `use personal -RestartBrokers` only when no other Codex task
  runs); never the user's own `~/.codex`.
- **Codex model (user, 2026-11-30, in the M7.1 child)**: "codex接下来的任务用sol6.1 high fast 模式" — dispatch with
  `--model gpt-6.1-sol --effort high` (the agents config default model is still gpt-6.2-sol); `service_tier = "fast"`
  is set in `%USERPROFILE%\.codex-agents\config.toml` (backup `config.toml.backup-20261130-m71`). Every step brief
  from M7.2 on repeats this.
- **Codex model changed (user, 2026-12-01, in the rewrite hub)**: "接下来codex用astra6.1 high" → the user picked
  **GPT-6.2-Astra**: dispatch with `--model gpt-6.2-astra --effort high`, **no fast tier** (agents `config.toml` now
  `model = "gpt-6.2-astra"`, `service_tier = "default"`, backed up by the rewrite hub). A running Codex round is not
  interrupted; the next round switches. Restart the plugin's resident Codex broker only when no Codex task is running.
  Supersedes the gpt-6.1-sol / fast rule above.
- Temp / test files only under `D:\codex\m7-*` or `oriel-v2\build\`; `D:\project\09` and
  `D:\project\Orielfolder\测试文件夹` read-only; isolated `LOCALAPPDATA` for automated runs; never the legacy
  `action_log.json`, `ThumbCache\`, `Logs\Span_Debug_*`, nor the user's own Dev settings.
- Quick Access: only our own `D:\codex\m7-*` folders are pinned / unpinned by tests; the user's pins are read, never
  changed. Real Recycle Bin only for our own items, never emptied. Dev identity only; no file associations, no HKLM.
- Never move the user's cursor, no real input; PrintWindow of our own windows only.
- Main checkout `D:\project\Orielfolder\Orielfolder` read-only: doc changes go to `D:\codex\<name>-staging\` with a
  hash-checked install script the user runs. Never stage `crates/oriel-shell/tests/thumbs.rs` (line endings only).
- No commit / push without the user's explicit approval (approving Codex is not approving a commit); Chinese commit
  messages ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`; Trellis `session_auto_commit` false.

## Acceptance

- [x] Budgets above (paired vs `40a54c2`, same settings, normal desktop token) — M7.10: all ✅ at the median; ◐ WS after Esc at ~1 M (PR-M7-3), nav 5 k p95 over 16 ms on both builds (desktop load); Windows Search `content:` path fixed in `3d77c04` (PR-M7-7).
- [x] `tools/check.ps1` green twice, 0 warnings — M7.10 (runs 8 + 9; 5 of 9 runs hit test flakes PR-M7-1 / PR-M7-5).
- [ ] Manual §4.3 M7 (user): every search syntax; as-you-type recursive search streams, Esc cancels; favorites;
      colour labels; Shelf collect and drop; command palette; complete shortcut table.
- [ ] Regression baseline §4.4 1–10; M2–M6 behaviour unchanged — M7.10 automated 9 / 10; 1–8 in the user's manual list `D:\codex\m7-manual710\`.
- [x] 09 ×72 recorded done / moved / n/a in `m7-checklist.md` (+ M7 matching-layer items, carried items) — M7.10: 68 ✅ / 2 ◐ / 2 ⏭.
- [ ] Decision 5 (index) settled with the user (2026-12-01: do M7.9) and recorded in the dev plan via the M7.10 staging.
