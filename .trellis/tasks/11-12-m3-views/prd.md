# M3 — Remaining views

## Goal

Every browsing view of the spec on top of the M2 core (`3c95d33`): view framework and switching, List,
Icon (4 sizes) with thumbnails, Miller columns, the rest of Details, marquee selection, F2 rename, density /
zoom, and the special views Home, Recycle Bin and Action Log.

Sources of truth: `docs/development-plan.md` §3 M3, §4.2 budgets, §4.3 M3 manual list, §4.4 regression
baseline; `docs/spec/03-views-miller-details-list.md` (everything not done in M2),
`docs/spec/04-views-icon-home-special.md`, `docs/spec/13-background-performance.md` (thumbnail worker,
protocol, caches, Miller child counts, folder sizes), `docs/spec/12-visual-animation.md` (density, zebra,
column slide-in), `docs/spec/90-checklist.md` §03 / §04, `docs/spec/91-known-issues.md` (legacy bugs not to
repeat — esp. #2 rename without validation/undo, #4 three unsynced sort states, #19 multi-pane command target);
`.trellis/spec/rust/`, `.trellis/spec/project/rewrite-target-architecture.md` (thumbnail scenario: hybrid
cache → WIC → Shell, DCT-domain downscale, EXIF orientation, per-thread prewarm, 16 uploads/frame, 192 MB LRU);
`docs/rewrite-architecture.md` ADR-008 (hybrid decided; non-image handlers isolated in `oriel-thumbhost`).
Prototype: `D:\project\Orielfolder\prototypes\rust-fastlist\src\media.rs` (thumbnails).
M2 hand-offs: `.trellis/tasks/11-12-m2-browse-core/handoff.md` and `m2.3-notes.md` / `m2.4-notes.md`.

## Budgets (exit criteria)

| Metric | Target |
|---|---|
| Scroll CPU per frame p99, every view | ≤ 4 ms, no dropped frames in normal scrolling |
| All visible thumbnails shown (1080p window) | cold ≤ 150 ms / warm ≤ 60 ms |
| Working set | ≤ 150 MB without thumbnails; report with thumbnails (192 MB thumbnail LRU cap) |
| Cold start → list, close → exit, nav | unchanged from M2 (≤ 150 ms, ≤ 200 ms exit 0, 5k ≤ 16 / 25k ≤ 80 ms) |
| Real camera photos | thumbnails correct (orientation) and within budget — user-supplied folder |

## Decisions for M3 (hub, 2026-11-12)

- `ViewMode` keeps the legacy integer values 0..10 (persistence compatibility, 03 §1.1 / 04).
- Thumbnail disk cache lives in `%LOCALAPPDATA%\OrielFolderDev\ThumbCacheV2\` — the legacy app's
  `ThumbCache\` is in the same data dir and must never be read, cleaned or written by v2.
- Non-image thumbnails (video / PDF / Office / anything that needs a third-party Shell handler) run in the
  isolated `oriel-thumbhost` process (ADR-008 recommendation + 13 checklist); images use the in-process hybrid
  path. Names follow the Dev identity (`OrielFolderDev.Thumbs.exe`, pipe `OrielFolderDev.Thumbs.{PID}…`).
- F2 rename goes through `oriel-ops` with validation, conflict handling and an undo entry (fixes 91 #2); the
  full undo / redo UI and other file operations stay in M4. The action log store (`action_log.json`, 1000
  entries) is created here and receives rename entries; M4 adds the other operations.
- Command target rule (91 #19) applies from the first command: rename / future commands capture pane →
  focused column → selection at trigger time; no "last column" fallback.
- Out of M3 (later milestones): settings window (M9), context menus / Shift+right-click / drag-drop (M4),
  tabs incl. "new tab opens Home" (M5), Quick Look on Space (M6), cloud / Git badges and colour-tag dots
  (M7/M8 — keep the drawing hooks), checkbox selection mode setting UI (M9; behaviour may land here).

## Steps (each = its own session; Codex writes code, the session reviews; hub coordinates)

| Step | Scope | Area | Depends on | Runs |
|---|---|---|---|---|
| M3.1 | View framework: shared item model / selection / keyboard across views, `ViewMode` + persistence, Ctrl+1–4 / Ctrl+wheel / view menu, List view, density + zoom level, zebra; split `window.rs` along the way | `oriel-ui`, `oriel-app`, `oriel-core`, `oriel-render` | M2 | parallel with M3.2 |
| M3.2 | Thumbnails backend: in-process hybrid + `oriel-thumbhost` worker process (pipe protocol, job object, pool, timeouts) + ThumbCacheV2 + memory LRU + `thumb-bench` | `oriel-shell`, `oriel-thumbhost`, `tools/perf/thumb*` | M2 | parallel with M3.1 |
| M3.3 | Icon view 4 sizes + thumbnails wired in + marquee selection (all views) | UI | M3.1, M3.2 | alone |
| M3.4 | Miller columns (columns, widths / autofit / alignment, slide-in, child counts, keyboard, preview-free) | UI (+ `oriel-fs` counts) | M3.3 | alone |
| M3.5 | Details extras: column resize / reorder / header menu, folder sizes, grouping, inline tree, filter bar, Downloads special sort | UI (+ `oriel-fs` sizes) | M3.4 | alone |
| M3.6 | F2 rename (all views, cycle selection, IME) via `oriel-ops` + action-log store + Action Log view | `oriel-ops`, UI | M3.5 | alone |
| M3.7 | Home view + Recycle Bin view (Shell backend: enumerate / restore / delete / empty) | `oriel-shell`, UI | M3.6 | alone |
| Acceptance | budgets per view, thumbnails cold / warm, real camera photos, §4.3 M3 manual list, regression baseline | hub + user | all | — |

Parallel rule for M3.1 / M3.2: shared worktree; M3.2 touches only `crates/oriel-shell/**`,
`crates/oriel-thumbhost/**`, `tools/perf/thumb*.ps1`; M3.1 must not touch those. Neither edits the root
`Cargo.toml` (add per-crate dependencies only; `Cargo.lock` only as Cargo regenerates it), `handoff.md` or
`.trellis/spec`. Builds crate-scoped until both finish; the hub runs the full `tools/check.ps1`. Notes go to
`m3.N-notes.md`.

## Acceptance

- [ ] Budgets above, measured outside the Codex sandbox (its token cannot use the font cache).
- [ ] `tools/check.ps1` green twice in a row, 0 warnings; no intermittent tests (an intermittent failure is
      investigated as a product bug first, as in M2.4).
- [ ] Manual (§4.3 M3): switch the 4 views back and forth; Miller expand / collapse chains; marquee; F2 rename
      with Pinyin; column drag and double-click autofit; icon view 4 sizes; photo folder thumbnails (incl. real
      camera photos); Home, Recycle Bin and Action Log views.
- [ ] Regression baseline §4.4 items 1–5, 8–10 unchanged; M2 behaviour unchanged.
- [ ] In-scope 03 / 04 checklist items recorded as done / deferred in handoff.
