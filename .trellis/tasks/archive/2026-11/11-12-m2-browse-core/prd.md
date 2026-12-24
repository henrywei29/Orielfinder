# M2 — Single-window browsing core (details view)

## Goal

A single window you can browse files with every day: details view + address bar + navigation, fed by the
real folder-loading pipeline, with system icons and a status bar. Built on M1 (`e26ea40`).

Sources of truth: `docs/development-plan.md` §3 M2, §4.2 budgets, §4.3 M2 manual list, §4.4 regression
baseline; `docs/spec/03-views-miller-details-list.md` (§3, §5, §7, §10, §11 — Details only),
`docs/spec/13-background-performance.md` (folder loading pipeline, watcher, system icons),
`docs/spec/02-window-shell.md` (§4 address bar, §5 navigation, §8 status bar), `docs/spec/90-checklist.md`;
`.trellis/spec/rust/` (coding rules) and `.trellis/spec/project/rewrite-target-architecture.md` (verified
platform rules: enumeration, sort keys, icons). Prototype to port from (outside the repo, read-only):
`D:\project\Orielfolder\prototypes\rust-fastlist\src\{main.rs,media.rs}` (enumeration, LCMapStringEx sort keys,
virtualized list drawing, SHGetFileInfo icons, timing harness).

## Budgets (exit criteria, measured with the perf harness)

| Metric | Target |
|---|---|
| Cold start to file list visible | ≤ 150 ms (median of 5) |
| Open a 5 000-item folder | ≤ 16 ms |
| Open a 25 000-item folder | ≤ 80 ms |
| Scroll CPU per frame (p99) | ≤ 4 ms, no dropped frames in normal scrolling |
| Working set, no thumbnails | ≤ 150 MB |
| Close → exit | ≤ 200 ms, exit code 0 (unchanged from M1) |

## In scope (checklist items, by chapter)

**03 Details** — 4 columns Name (with icon) / Date modified / Type / Size with the spec's default and minimum
widths; header click sorts / reverses with ▲▼; natural sort identical to `StrCmpLogicalW` (LCMapStringEx sort
keys), folders first; `ShowHiddenFiles` filter (Hidden hidden, System alone not hidden), hidden items at 50 %
opacity; `ShowFileExtensions`; empty-folder / loading (20 px ring) / 6 error kinds with Retry; reload keeps
selection and scroll (path-keyed diff sync, in-place rename, > half changed → replace); zebra rows; row height
by density (comfortable = 28 at zoom 0); Extended selection (click / Ctrl / Shift / keyboard), Ctrl+A;
type-ahead (800 ms buffer, prefix, IME characters); Enter opens (folder → navigate, file → default program
on a worker thread), double-click; Shift+F10 / Apps key reserved for M4 (must not break).
**13 Loading pipeline** — cache-first (`FolderContentCache` 500 entries, evict 50 LRU, invalid on dir mtime
or hidden-setting change), freshness check off the UI thread, background enumeration + sort, cancel safe,
already-loaded returns at once; F5 + watcher invalidate cache; watcher on the visible local folder only
(FileName | DirectoryName, 64 KB, 300 ms debounce, overflow → full reload after 1000 ms, rebuild on failure,
give up after 3 failures in 60 s, ignore notifications for 500 ms after an explicit refresh).
**13 System icons** — per-extension Shell icons + per-file for exe / lnk / ico / custom folders, extraction
on STA worker threads off the UI thread, failures cached, LRU for per-file icons, generic icon while pending.
**02 Address bar** — breadcrumb segments (click navigates); click empty area / Ctrl+L / Alt+D / F4 → edit
mode with select-all (the M1.3 EDIT host); Esc / focus loss leaves edit mode; Enter resolves local paths,
UNC, `%ENV%` variables, relative-to-current, trailing separators; unresolvable → error state, no crash.
**02 Navigation** — Back / Forward / Up / Refresh buttons, Alt+← / → / ↑, Backspace = up, mouse X1/X2,
F5. **02 Status bar** — item count, selection count + total size, disk free / total; empty segments hidden.
**Startup** — open the CLI folder, else the last folder from settings, else the user profile; enumeration
starts at the first line of `main` in parallel with window creation (prototype trick).

## Out of scope (tracked for later milestones)

Miller / List / icon views, view switching, grouping, inline tree, marquee selection, column drag-resize /
reorder / header menu, folder-size column, F2 rename (M3); file operations, context menu, drag-drop (M4);
tabs, panes, session restore (M5); breadcrumb › dropdown, recent folders, autocomplete, `shell:` /
`ms-settings:` / archive / command parsing, history menu on right-click (later: record in handoff when
deferred); thumbnails (M3); cloud / Git badges (M8); icon packs (settings milestone, D3).

## Steps (each = its own session; Codex writes code, the session reviews; hub coordinates)

| Step | Area (files) | Depends on | Runs |
|---|---|---|---|
| M2.1 `oriel-fs` core | `crates/oriel-fs/**`, `tools/perf/fs-bench.ps1` | M1 | parallel with M2.2 |
| M2.2 `oriel-shell` system icons | `crates/oriel-shell/**` | M1 | parallel with M2.1 |
| M2.3 Details view + selection + keyboard + status bar | `oriel-ui`, `oriel-render`, `oriel-app` | M2.1, M2.2 | alone |
| M2.4 Navigation, address bar, loading states, watcher/F5 wiring, perf harness | `oriel-ui`, `oriel-app`, `tools/perf/**` | M2.3 | alone |

Parallel rule for M2.1 / M2.2: both share the `oriel-v2` worktree. Each touches only its own crate (plus the
listed script); neither edits the root `Cargo.toml`, `Cargo.lock`, other crates, `handoff.md` or `.trellis/spec`.
Builds and tests are crate-scoped (`cargo test -p <crate>`, `cargo clippy -p <crate> --all-targets -- -D
warnings`); the hub runs the full `tools/check.ps1` after both finish. Each step writes its notes to
`.trellis/tasks/11-12-m2-browse-core/m2.N-notes.md`; the hub folds them into `handoff.md`.

## Acceptance

- [ ] Budgets above met (perf harness, numbers recorded in handoff).
- [ ] `tools/check.ps1` green, 0 warnings, unit tests for all pure logic (sort, filters, diff sync, cache,
      address parsing, type-ahead, debounce/overflow policy).
- [ ] Manual (§4.3 M2): folders of every size incl. System32 and WinSxS, an HDD and a network share; back /
      forward; address bar typing and pasting incl. Chinese; type-ahead; hidden-files toggle; files created /
      deleted in Explorer show up live; F5.
- [ ] Regression baseline §4.4 items 1–5, 8–10 unchanged (6–7 arrive in M4).
- [ ] In-scope 90-checklist items ticked in handoff (the checklist file itself is the user's doc).
