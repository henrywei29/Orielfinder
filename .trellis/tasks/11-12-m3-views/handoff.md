# Handoff — 11-12-m3-views

## Current State

- Status (hub, 2026-11-14): **this Claude session is the M3 hub again** (user: "这里当主区"). On 2026-11-13 the
  user ran a Codex conversation as hub ("把此对话作为主对话"); its work is folded in below. Do not run two
  hubs at once. Codex desktop app processes exist on the machine but nothing was written after 11-13 21:29.
- Committed on `rewrite/v2` (not pushed): `b2a94d5` M3.1 + M3.2; `e2b0112` M3.3 (user checks passed);
  `d297f44` M3.4 Miller (user: "3.4验收成功了"; no m3.4-notes — written via the Codex hub); `40cb4cd` M3.3
  follow-up: byte-based per-frame upload budget (user decision 11-13).
- High-contrast marquee committed `e009964` (visual check in Windows high contrast not done).
- Uncommitted in the worktree (2026-11-14 evening): M3.3b (`crates/oriel-shell/**`, `tools/perf/thumb-bench.ps1`)
  and M3.5 (`oriel-ui`, `oriel-fs`, `oriel-core`, `tools/perf/scroll.ps1`, child task `11-13-m3-5-details`).
  Both finished; the M3.5 session is committing its own files by explicit path after the user's "暂定完成，
  接着下面的步骤". M3.3b waits for the user's commit approval.
- Open M3.3 items: thumbnails cold path over budget at full-window load — 100 % DPI 1920×1080 medium shows
  176 thumbnails: cold ≈ 260–272 ms; 12 MP × 60 cold 165–212 ms (Codex hub found: 12 MP PNG decode is the
  slowest; synchronous ThumbCacheV2 writes occupy decode threads — experiment not landed). Reference load
  (~48 visible) meets the budget. Real camera photos not run yet.
- M3.6 / M3.7: read-only plans exist in the Codex session logs (rename via `oriel-ops` with no-overwrite
  rename + reversible record; action log at `AppPaths.data\ActionLogV2\action_log.json`; Home / Recycle Bin
  routing, recycle bin on its own Shell STA via IShellItem2 + undelete). Open questions for the hub: where
  Home / Recycle Bin entries + badge live in the single-pane UI; "open original location" before tabs (M5).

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
| M3.3 Icon view + thumbnails wired + marquee | `m3-3-icon-view` (+ Codex hub 11-13) | committed `e2b0112` + `40cb4cd`, user checks passed; open: full-window cold perf, high-contrast marquee (uncommitted), real photos |
| M3.4 Miller columns | Codex hub 11-13 | committed `d297f44`, user accepted; no notes file |
| M3.3b thumbnail cold path at full-window load | `m3-3b-thumb-cold` | done, uncommitted; Codex quota → written by Claude; hub check green 2026-11-14 (see below); `m3.3b-notes.md` |
| M3.5 Details extras (columns, grouping, tree, filter, sizes) | `m3-5-details` | done; rounds 1–3 by Claude (Codex quota), round 4 by Codex; `check.ps1` ×2 green, 326 tests; user: "暂定完成，接着下面的步骤" (manual checks not yet done); `m3.5-notes.md` |
| M3.6 F2 rename via oriel-ops + action log view | `m3-6-rename` | done, uncommitted (base `49732a6`); rounds 1–2 Codex, round 2 finish + round 3 by Claude (Codex quota); hub: `check.ps1` ×2 green, 392 passed / 1 ignored, rename uses `MoveFileExW` flags 0 (no overwrite), log in `ActionLogV2\`; Pinyin / real focus checks for the user; `m3.6-notes.md` |
| M3.7 Home + Recycle Bin views | — | read-only plan only |
| Acceptance | user + hub | pending |

### M3.3b result (hub verification 2026-11-14)

- Hub, separate target dir `build\hub-m33b\target`: `cargo fmt --check` / `clippy --all-targets -D warnings`
  (`-p oriel-shell -p oriel-thumbhost`) exit 0; `cargo test` same crates twice, both green (42 + 5 (1 ignored)
  + 12 + 6 + 6). Diff reviewed: writer queue bounded (256 entries / 32 MiB), coalescing, `push` never blocks.
  Low-risk note: if the writer thread fails to spawn, later entries still queue (capped) and never drain.
- Session numbers (100 % DPI, 1920×1080, medium, 8 threads, e2e median): 176 visible cold 172 → 105 ms ✅;
  48 reference 70.6 → 56.5; 12 MP × 60 147 → 120; camera-like 12 MP with EXIF thumbnail 119 → 37; warm and
  scroll p99 unchanged. Not re-benchmarked by the hub.
- Open: real camera photos; 12 MP PNG tail (inflate-bound 25–36 ms each) — cost-ordering would break the
  top-left-first rule, not done. Commit by explicit path: the 9 files in `m3.3b-notes.md` § Files.
- `build\open-dev.cmd` launches `e009964` + M3.3b (without M3.5) with the normal Dev data.
- M3.5 committed `5b32d7d` by its session (55 files, M3.5 only; checked by the hub). Combined tree
  (`5b32d7d` + uncommitted M3.3b): `tools/check.ps1` twice, both exit 0, 326 passed / 1 ignored, 0 warnings.

## Checkpoint Log

- 2026-11-12 hub: created task, wrote prd.md (decisions: ViewMode 0..10, ThumbCacheV2, non-image thumbnails
  in `oriel-thumbhost`, rename via `oriel-ops` with undo entry, command-target rule from 91 #19, out-of-scope
  list) and briefs for M3.1 / M3.2.
