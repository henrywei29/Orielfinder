# Handoff — 11-12-m2-browse-core

## Current State

- Status: resumed (user: "继续") after a pause; M2.1 restarted in session `m2-1-fs-core`, M2.2 started in
  session `m2-2-shell-icons`, in parallel. No M2 code existed at resume (HEAD e26ea40, tree clean except
  this task folder).
- Base: `rewrite/v2` at `e26ea40` (M1 complete). Worktree `D:\project\Orielfolder\oriel-v2`.
- Roles: hub session plans/reviews and folds step notes into this file; step sessions drive Codex
  (`/codex:rescue`) and review; the user does manual checks and approves commits.
- Parallel rule: M2.1 touches only `crates/oriel-fs/**` + `tools/perf/fs-bench.ps1`; M2.2 only
  `crates/oriel-shell/**`. Notes go to `m2.N-notes.md`, not here.
- Nothing committed for M2 yet.

### M2.1 + M2.2 result (hub verification 2026-11-12)

- Both steps done by Codex, reviewed by their sessions; details in `m2.1-notes.md` / `m2.2-notes.md`.
- Hub full run: `tools\check.ps1` exit 0 (fmt, clippy `-D warnings` workspace-wide, all tests, release-feature
  check; 1 Shell timing test is `#[ignore]` by design and passed when run with `--ignored`).
- Scope check: only `crates/oriel-fs/**`, `crates/oriel-shell/**`, `tools/perf/fs-bench.ps1` and `Cargo.lock`
  (Cargo-generated: `windows` dependency edges for the two crates, no new third-party crates).
- M2.1 bench (enumerate + sort, median): 5k 2.6 ms (≤16), 25k 11.0 ms (≤80); 25k listing ≈3.2 MB, bench peak
  working set 12.9 MB. Review fix: `%VAR%` expansion keeps unknown / unmatched `%` literal (02 §4.7).
- M2.2: two STA icon workers, viewport-priority queue, bounded caches (per-file index LRU 128, per-file
  bitmap LRU 256, failures cached), type names, `open_default` (`SEE_MASK_FLAG_NO_UI`, no owner HWND).
  Review fixes: per-file bitmap cache was unbounded; first concurrent system-image-list init failed on two
  STAs (reproduced) → serialized bootstrap.
- Carry into M2.3/M2.4: create the icon service after the first frame; wake callback = `PostMessageW` only,
  coalesced; drop stale generations; show `generic_icon` while pending; surface `open_default` errors in the
  status bar; watcher debounce is trailing; pass `resolve_path` output to `wide_path`; F5 =
  `FolderLoader::request(.., force_refresh = true)`, watcher `Reload`/`Changes` → `invalidate` + `request`.
  Later (M4): launching on a dedicated Shell STA with an owner HWND (Open-with dialog).

## Step status

| Step | Session | Status |
|---|---|---|
| M2.1 oriel-fs core | `m2-1-fs-core` | done, reviewed, hub check green; not committed |
| M2.2 oriel-shell icons | `m2-2-shell-icons` | done, reviewed, hub check green; not committed |
| M2.3 Details view + selection + keyboard + status bar | — | pending (after M2.1 + M2.2) |
| M2.4 Navigation, address bar, loading states, watcher/F5, perf | — | pending (after M2.3) |
| Acceptance | user + hub | pending |

## Checkpoint Log

- 2026-11-12 hub: created task, wrote prd.md (scope from development-plan M2 + checklist 02/03/13 subsets,
  out-of-scope list, 4 steps, parallel rule) and briefs for M2.1 / M2.2.
