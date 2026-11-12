# Handoff — 11-12-m2-browse-core

## Current State

- Status: **M2 accepted 2026-11-12** — all four steps done, user manual checks passed (M2.3 list and the M2
  acceptance list in `m2.4-notes.md`: "都通过了"). Commits `7fbb77e` (M2.1+M2.2), `aad229e` (M2.3), `67e6e03`
  (M2.4), plus this handoff commit; none pushed. Next milestone: M3 (views), new task.
- History: paused 2026-11-12 at the user's request and resumed the same day; M2.1/M2.2 ran in parallel.

### M2 checklist coverage (in-scope items from prd.md; the checklist file itself is the user's doc)

- Done in M2 — **03**: lazy load cache-first / background / cancel-safe; hidden filter + 50 % opacity;
  `ShowFileExtensions`; error kinds with text + Retry; empty / loading (delayed ring); diff-sync refresh keeping
  selection + scroll, in-place rename; Details 4 columns with ▲▼ header sort, header scrolls horizontally;
  natural sort + folders first; Details sort persisted; Extended selection, Ctrl+A; type-ahead 800 ms incl.
  IME; zebra rows; comfortable row height. **13**: cache 500 / evict 50 / invalid on mtime or hidden change
  (+ racy-mtime rule); freshness off the UI thread; background enumerate + sort; error mapping; cancel
  safety; diff-sync reload; F5 + watcher invalidation; watcher (local only, names, 64 KB, 300 ms debounce,
  overflow 1000 ms reload, rebuild / give-up 3 in 60 s, 500 ms suppression after refresh); system icons on
  STA workers with LRU and cached failures. **02**: breadcrumb segments + collapse; edit via click /
  Ctrl+L / Alt+D / F4 with select-all; Esc / focus loss; Back / Forward / Up / Refresh buttons + Alt+arrows +
  X1/X2; status bar (items, selection + size, disk free/total, view name); window title.
- Deferred (tracked): breadcrumb › dropdowns, recent folders (15), autocomplete, copy-path button, `shell:` /
  `ms-settings:` / archive / command parsing, history right-click menu (02); Miller / List / icon views, view
  switching, grouping, tree, marquee, column resize / reorder / header menu, folder sizes, F2 rename, filter
  bar (03 → M3); Downloads special sort (03/13 → M3); thumbnails worker + cache (13 → M3); context menu
  (M4); multi-pane command target rule (91 #19 / 05-16 → M4/M5).
- Base: `rewrite/v2` at `e26ea40` (M1 complete). Worktree `D:\project\Orielfolder\oriel-v2`.
- Roles: hub session plans/reviews and folds step notes into this file; step sessions drive Codex
  (`/codex:rescue`) and review; the user does manual checks and approves commits.
- Parallel rule: M2.1 touches only `crates/oriel-fs/**` + `tools/perf/fs-bench.ps1`; M2.2 only
  `crates/oriel-shell/**`. Notes go to `m2.N-notes.md`, not here.
- Committed: `7fbb77e` (M2.1 + M2.2 + task docs) and `aad229e` (M2.3), user-approved, not pushed. Next: M2.4.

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

### M2.3 result (hub verification 2026-11-12)

- Done in session `m2-3-details-view`; details in `m2.3-notes.md` (Summary at the top). Authorship: rounds 1,
  1b and most of 2 by Codex; the rest of round 2 and all of round 3 by Claude after Codex hit its usage limit
  — **user-approved exception for M2.3 only** ("这次由 Claude 直接写"); later steps go back to Codex.
- Hub run: `tools\check.ps1` exit 0, 0 warnings. Caption/NC diff: 0 lines (`geometry.rs` untouched, no NC
  handler lines in the `window.rs` diff). `oriel-shell` shows M only from timestamps (empty diff) — do not
  stage it. `oriel-fs` gained `compare_entries` / `compare_entries_by_type_keys` (allocation-free compare,
  refactor of `sort_entries`); `Cargo.lock` only adds path-dependency edges (app/ui → fs, shell).
- Budgets (session-measured, desktop token, 150 % DPI): cold start → list 83.1 ms (profile) / 75.0 ms
  (System32); scroll p99 1.12–1.30 ms; working set 72.6 MB (System32) / 87.9 MB (WinSxS, 28,481 items);
  close → exit ≈ 38 ms, exit 0. Baseline before M2.3: first_frame 69.7 ms, close → exit 35.3 ms.
- Committed as `aad229e` (user-approved, not pushed). User manual checks on that commit's Dev build all
  passed (user: "剩下的都ok了", type-ahead "都成功了"): System32 / WinSxS browsing, sort both ways, mouse +
  keyboard selection, type-ahead incl. IME Chinese, Enter / Backspace / Alt+↑ / open .txt / no-association
  error, Ctrl+H and Ctrl+Shift+H with restore after restart, icons, status bar, DPI move, regression
  baseline 1–5 and 8–10.

### M2.4 hub verification (2026-11-12, first pass) — sent back

- Session reported M2.4 done (Codex wrote all of it; the Claude-writes exception went unused), check green.
- Hub `tools\check.ps1` run **failed**: `oriel-fs` `loader_reuses_cache_off_thread_but_rechecks_mtime_and_hidden_setting`
  (passes 6/6 alone). Root cause = real product race: directory LastWriteTime advances only per clock tick, so
  a change in the same tick as the cache capture leaves dir mtime unchanged → stale cached listing. Sent back
  as round 2c: racy-mtime rule (fresh only if capture time ≥ margin after dir mtime) + deterministic test.
- Also authorized in 2c: crash-dump flake fix (`MiniDumpWriteDump` 0x80070018 during startup churn → 0-byte
  dump in 1 of 4 runs): bounded retry, delete empty file on final failure; test not weakened.

### M2.4 result (hub verification 2026-11-12, after round 2c)

- All code by Codex (rounds 1, 2, 2b, 2c), reviewed in session `m2-4-navigation`; the user chose in that
  session to wait for the Codex quota reset, so no Claude-written code. Details: `m2.4-notes.md` Summary.
- Round 2c fixed both intermittent failures as product bugs: folder-cache dir-mtime race ("racy git" rule,
  `RACY_MARGIN` 2 s, deterministic tests) and lost crash dump (`MiniDumpWriteDump` 0x80070018 → up to 3
  attempts 50 ms apart, empty file deleted on final failure; only injected failures tested).
- Hub runs: `tools\check.ps1` twice, both exit 0, 168 tests, 0 warnings (session ran it 3× green too).
  Caption/NC: no diff in `geometry.rs`, no NC lines in the `window.rs` diff (session: byte-identical extraction).
- Budgets (session-measured, desktop token): nav warm p95 5k 7.56 ms (≤16), 25k 4.40 ms (≤80); cold nav 5k
  6.1 / 25k 12.3 / WinSxS 42.1 ms; cold start → list 85.5 / 92.9 ms; scroll p99 ≤ 1.48 ms; working set 66.6 /
  80.6 MB; close → exit ≈ 40 ms, exit 0.
- Deferred (not M2): breadcrumb › dropdowns, recent folders, autocomplete, copy-path button, `shell:` /
  `ms-settings:` / archive / command parsing, history right-click menu, tooltips on collapsed segments.
- User manual checks (M2 acceptance, 8 items) passed 2026-11-12; committed `67e6e03` by the step session.

## Step status

| Step | Session | Status |
|---|---|---|
| M2.1 oriel-fs core | `m2-1-fs-core` | done, reviewed, hub check green; committed `7fbb77e` |
| M2.2 oriel-shell icons | `m2-2-shell-icons` | done, reviewed, hub check green; committed `7fbb77e` |
| M2.3 Details view + selection + keyboard + status bar | `m2-3-details-view` | done; user manual checks passed; committed `aad229e` |
| M2.4 Navigation, address bar, loading states, watcher/F5, perf | `m2-4-navigation` | done (Codex; Claude-writes exception unused), hub check green ×2; user checks passed; committed `67e6e03` |
| Acceptance | user + hub | done 2026-11-12: budgets met (nav 7.6 / 4.4 ms, start 85–93 ms, scroll p99 ≤ 1.5 ms, 67–81 MB, exit ≈ 40 ms), check green, manual checks passed |

## Checkpoint Log

- 2026-11-12 hub: created task, wrote prd.md (scope from development-plan M2 + checklist 02/03/13 subsets,
  out-of-scope list, 4 steps, parallel rule) and briefs for M2.1 / M2.2.
