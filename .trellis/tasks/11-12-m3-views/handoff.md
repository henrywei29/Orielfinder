# Handoff — 11-12-m3-views

## Current State

- Status: **PAUSED 2026-11-12 16:56 at the user's request ("暂停所有命令，稍后继续")**. Both Codex jobs hit the
  usage limit (resets 19:04) mid-round and stopped; no Codex process is running. Working tree is mid-change
  and does NOT compile:
  - M3.1 (session `m3-1-view-framework`): window.rs split half done (2070 → 807 lines, files moved into
    `crates/oriel-ui/src/pane/` and `views/`), unbuilt, no checks.
  - M3.2 (session `m3-2-thumbnails`): `crates/oriel-shell/src/thumbs/{mod,logic,disk,wic}.rs` (~700 lines),
    `tests/thumbs.rs`, edits to `lib.rs` / `native.rs` / `Cargo.toml` — unfinished, unreviewed; round-2 brief
    and test photos prepared. oriel-shell currently breaks every crate-scoped build.
  - To resume: both sessions continue their Codex threads after the quota reset (or the user decides
    otherwise); nothing to revert — keep all partial work. Nothing committed for M3.
- Base: `rewrite/v2` at `3c95d33` (M2 accepted). Worktree `D:\project\Orielfolder\oriel-v2`.
- Roles: hub plans / reviews and folds step notes into this file; step sessions drive Codex and review; the
  user does manual checks and approves commits. Codex's sandbox can't use the font cache — budgets are
  measured by the step sessions outside it.
- Parallel rule: M3.2 only `crates/oriel-shell/**`, `crates/oriel-thumbhost/**`, `tools/perf/thumb*.ps1`;
  M3.1 everything UI-side but not those. Notes go to `m3.N-notes.md`, not here.
- Known: `crates/oriel-shell` shows timestamp-only modifications from M2 (empty diff) — M3.2 will touch it
  for real; stage only real diffs.

### M3.1 + M3.2 result (hub verification 2026-11-12, after resume)

- Both steps finished after Codex hit its quota; the remaining code was written by Claude in each session
  (user choice there; memory rule "Codex quota fallback"). Details: `m3.1-notes.md`, `m3.2-notes.md`.
- Hub: `tools\check.ps1` twice, both exit 0, 225 tests, 0 warnings. Root `Cargo.toml` unchanged; `Cargo.lock`
  only adds path deps + existing `serde_json` for oriel-shell. No `DwmExtendFrameIntoClientArea`.
- M3.1 perf: start → list ≈ 88–91 ms, close → exit 42–50 ms, scroll p99 Details ≈ 1.3 / List ≤ 2.7 ms,
  nav warm p95 8.2 / 8.6 ms, 25 MB at first frame. Miller / Icon are placeholders until M3.3 / M3.4.
- M3.2 bench (service only): 1080p cold 87.5 / warm disk 7.0 ms ✅; 12 MP cold 170–183 ms at 4 threads ❌,
  114–130 ms at 8 threads ✅. **Hub decision for M3.3: thumbnail threads = min(8, max(4, CPUs / 2)).**
- Carry into M3.3: build + copy `oriel-thumbhost` as `OrielFolderDev.Thumbs.exe` in `tools/build-dev.ps1`
  (identity field for the worker exe); wire `ThumbnailService`; end-to-end "all visible thumbnails shown"
  measurement in the real window; real camera photos at acceptance. Deferred: `.clip` preview (needs SQLite).
- User manual checks for M3.1 passed 2026-11-12 ("检查通过，提交"); M3.1 + M3.2 committed together by the hub.
  Next: M3.3 (Icon view + thumbnails wired + marquee).

## Step status

| Step | Session | Status |
|---|---|---|
| M3.1 view framework + List + switching + density/zoom | `m3-1-view-framework` | done; user checks passed; committed `b2a94d5` |
| M3.2 thumbnails backend + thumbhost | `m3-2-thumbnails` | done; hub check green; committed `b2a94d5` |
| M3.3 Icon view + thumbnails wired + marquee | `m3-3-icon-view` | dispatched (brief `m3.3-brief.md`) |
| M3.4 Miller columns | — | pending |
| M3.5 Details extras (columns, grouping, tree, filter, sizes) | — | pending |
| M3.6 F2 rename via oriel-ops + action log view | — | pending |
| M3.7 Home + Recycle Bin views | — | pending |
| Acceptance | user + hub | pending |

## Checkpoint Log

- 2026-11-12 hub: created task, wrote prd.md (decisions: ViewMode 0..10, ThumbCacheV2, non-image thumbnails
  in `oriel-thumbhost`, rename via `oriel-ops` with undo entry, command-target rule from 91 #19, out-of-scope
  list) and briefs for M3.1 / M3.2.
