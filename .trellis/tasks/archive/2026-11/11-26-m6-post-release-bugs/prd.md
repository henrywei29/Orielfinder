# M6 正式版后 bug 修复 (post-release bugs PR-1..39)

## Goal

Fix the non-foundation bugs and budget misses that the M6 steps (M6.4–M6.9) recorded instead of fixing (user rule
2026-11-25: anything that does not touch threading, exit, render path, data model, crate boundaries or APIs other steps
build on is deferred to this list). The user handed this list to **another agent** on 2026-11-26. M6 itself stays on its
own task (`11-23-m6-preview`); its last step M6.10 is acceptance only (no bug work).

Base: `rewrite/v2` at `2132b86` or later. Evidence for every item (measurements, root-cause notes, suggested fixes):
`.trellis/tasks/11-23-m6-preview/m6.N-notes.md` (N = 4, 4b, 5, 6, 7, 8, 9) — section "正式版后 bug 候选" — and the M6
`prd.md`. Specs: `.trellis/spec/rust/` (crate boundaries, threading, unsafe & COM, windows & workspaces / ids / exit
rule, identity & data, logging & perf, testing). Feature spec: `docs/spec/08-preview.md` (+ `05`, `02`).

## Coordination (read before writing anything)

- **Single writer in `D:\project\Orielfolder\oriel-v2`**: do not write there while the M6 hub's M6.10 acceptance
  session runs. Start after M6.10 is committed, or ask the user for a separate worktree / branch (never create branches
  or worktrees without the user's OK). Never commit without the user's explicit approval; never push.
- M6.10 re-measures everything once; items marked **measure-first** may close there without code (check the M6.10 notes /
  `m6-checklist.md` before starting them).
- Project rules that still apply: Dev identity only; code written by Codex when available (Claude only on Codex quota
  exhaustion); test economy (each batch verifies only what it changes, one green `tools/check.ps1`, perf only for the
  items fixed); temp files only under `D:\codex\` or `oriel-v2\build\`; `D:\project\09` and `测试文件夹` read-only;
  never the legacy `preview-cache`, `action_log.json`, `ThumbCache\`, `Logs\Span_Debug_*`; never stage
  `crates/oriel-shell/tests/thumbs.rs`; no real input / cursor moves (Dev hooks, PrintWindow); never touch the user's
  own Office processes; summaries to the user in short Chinese; update this task's `handoff.md` + `task.json` after each
  batch and record a session with `add_session.py` (no auto-commit).

## Batches (suggested order)

| Batch | Items | Notes |
|---|---|---|
| A — Quick Look / panel polish | PR-5, PR-6, PR-12, PR-13, PR-14, PR-24, PR-27, PR-28, PR-29, PR-30, PR-33 | small, UI only; one session |
| B — image save | PR-8, PR-9, PR-10 | WIC rotation save (`oriel-shell` thumbs/WIC, Quick Look); file replacement is a high-risk boundary — keep the atomic temp + replace rule |
| C — performance | PR-4, PR-15, PR-17, PR-18, PR-19, PR-26, PR-34 | each has a measured number and a target; re-measure only the item |
| D — media engine | PR-1, PR-2, PR-3 | own WASAPI renderer fed by an MF Source Reader behind `PlayerView` (biggest item; keep the player thread / exit rules) |
| E — panel parity | PR-16, PR-35 | PDF thumbnails / text selection / OCR in the side panel (reuse the Quick Look reader paths) |
| F — Office UX / exit | PR-20, PR-23 | Office ownership rules unchanged (never touch the user's Office) |
| Diagnostics / tests | PR-7, PR-22, PR-39 | PR-39 = flaky tests (rename-worker temp dirs, shell 90 ms shutdown assert) |
| Measure-first | PR-21 | **not reproduced in M6.10** (12 closes during a cold Word conversion, 77–134 ms) → close it |
| Added by M6.10 | PR-40..45 | PR-40 may be fixed by M6.10b in the M6 task (check its handoff first); PR-22 superseded by PR-42; PR-43 extends PR-17 |
| **Needs the user's decision** | PR-11 (Quick Look "open" on a folder: navigate the pane vs open Explorer), PR-32 (persist annotations? preset editor?) | ask before coding |
| By design / optional | PR-25, PR-31, PR-36, PR-37, PR-38 | do only if the user wants them |

## Bug list (copied from the M6 prd on 2026-11-26)

| # | Step | Item | Measured vs budget | Planned fix |
|---|---|---|---|---|
| PR-1 | M6.4 | Play → audio starts slowly | 300–530 ms warm (cold 500–720) vs ≤ 200 ms | own WASAPI renderer fed by an MF Source Reader behind `PlayerView` (replaces the Media Engine audio path) |
| PR-2 | M6.4 | Play → first video frame slow when the file has an audio track | 440–590 ms vs ≤ 300 ms (176 ms without audio) | same engine change as PR-1 |
| PR-3 | M6.4 | Working set stays up after stopping playback | +22–30 MB (MP3 +11–13) vs ≤ +10 MB | same engine change as PR-1 (MF / decoder / audio DLL pages; no `MFShutdown` by exit rule) |
| PR-4 | M6.4b | Archive card with long names: width drag / wheel frame slow | 20–33 ms (width < 320 up to 50) vs ≤ 16 ms (static redraw / keys 2–3 ms) | compare wheel vs key path; keep laid-out rows + glyph cache across width changes, relayout only on scale steps; defer relayout during splitter drag |
| PR-5 | M6.4b | Header file name very small at 160 DIP | ~6.5 DIP at s = 0.5 | file-name font floor `max(s, 0.85)`, icon still × s |
| PR-6 | M6.5 | Quick Look info-card mode still paints the empty bottom bar (only `n / total`) | visual | move `n / total` into the card, skip the bar |
| PR-7 | M6.5 | `quicklook_state` video frame / UI-frame stats stay 0 | diagnostics only | call the player frame bookkeeping from Quick Look paint |
| PR-8 | M6.5 | Rotation save of TIFF with EXIF orientation ≠ 1 rotates raw pixels | rare files | re-encode from the oriented source or reset the tag |
| PR-9 | M6.5 | Lossless re-encode drops PNG text / ICC / DPI chunks and TIFF tags | metadata only | copy metadata with `IWICMetadataQueryWriter` |
| PR-10 | M6.5 | Animated GIF / multi-page TIFF: save rotation shows then fails (toast) | refused safely | probe frame count on the worker, hide the button |
| PR-11 | M6.5 | Quick Look "open" on a folder navigates the main pane (legacy opened Explorer) | decision | confirm with the user |
| PR-12 | M6.5 | "Copy text" missing for Markdown / CSV | missing | keep raw text in those payloads |
| PR-13 | M6.5 | Quick Look tooltips appear instantly | visual | reuse the main window tooltip timer |
| PR-14 | M6.6 | Quick Look thumbnails sidebar does not follow a page jump | visual | scroll the thumbs to the current page on page change |
| PR-15 | M6.6 | Space → Quick Look on a PDF 78 ms median (window ~67 ms + page) | PDF part 15–30 ms; only over 80 ms if the window counts | pre-create the Quick Look window / Gfx hidden after idle |
| PR-16 | M6.6 | Panel has no PDF thumbnails / text selection (Quick Look has) | scope | reuse the Quick Look selection path in the panel |
| PR-17 | M6.6 | Quick Look close drops its D3D device on the UI thread (~22 ms) | > 16 ms stall at close | drop the Gfx in the deferred-destroy message / background |
| PR-18 | M6.6 | PDF host working set stays ~35 MB after rendering (private 3 MB) | info | EmptyWorkingSet after idle or recycle the host |
| PR-19 | M6.7 | Office warm instance → first page 0.63–0.99 s | vs ≤ 0.6 s (request → PDF 0.40–0.77 s) | configure Office once per instance, cache ownership proof, event-driven pipes, skip duplicate OOXML check, pre-start on Office selection |
| PR-20 | M6.7 | User PowerPoint running → generic failure text | UX | specific text 'PowerPoint 正在运行，请关闭后重试' + retry |
| PR-21 | M6.7 | Close → exit with a conversion running: 1 of 6 at 282 ms | median 153 vs 200 | compare in the M6.10 paired exit run |
| PR-22 | M6.7 | UI stall probe max 19 ms (3 / 1400 > 16) during conversions | external probe | confirm with an in-process frame-time metric |
| PR-23 | M6.7 | Several warm Office apps gone 3.2–7.9 s after app exit | not orphaned | quit idle instances earlier on window close / shorter idle for 2nd–3rd app |
| PR-24 | M6.7 | Office progress card lacks the icon / name header | cosmetic | reuse the reader header |
| PR-25 | M6.7 | Conversion folder in flight at exit stays until the next-start sweep | by design | — |
| PR-26 | M6.8 | Mosaic recompute grows with zoom (50 ms at 2239 px, 88–101 ms at 2751 px) | budget met at 1600 px | burn only the visible part or cap the composite near 1600 px |
| PR-27 | M6.8 | Black placeholder for one recompute after each mosaic stroke / zoom step | visual | keep the previous composite until the new one arrives |
| PR-28 | M6.8 | A redaction being dragged hides text only after release | minor | include the draft in `push_masks` |
| PR-29 | M6.8 | Long "已导出：…" paths ellipsized; no open-folder action | UX | two-line toast + reveal button |
| PR-30 | M6.8 | Tool panel clipped in a minimum-size Quick Look | visual | scroll / two columns below 420 DIP |
| PR-31 | M6.8 | Text marks: DirectWrite preview vs GDI outlines in export (sub-pixel) | cosmetic | one outline source |
| PR-32 | M6.8 | Annotations only in memory per Quick Look window; no preset editor (08 #2 / #3) | as legacy | decide with the user |
| PR-33 | M6.8 | No Ctrl+Z for annotation undo | — | Ctrl+Z while the panel is open |
| PR-34 | M6.9 | Dense scanned page (~520 words) OCR ~1.0 s | vs ≤ 600 ms (166-word page 0.36 s) | lower px / pt for large text or keep the status visible |
| PR-35 | M6.9 | Panel reader has no OCR / selection (Quick Look only) | scope | with PR-16 |
| PR-36 | M6.9 | OcrTextPanel (识别文字 + 复制全部) not implemented | 08 §8.3 optional | — |
| PR-37 | M6.9 | Huge images downscaled to 4096 px for OCR | tiny text may be missed | tile or use MaxImageDimension |
| PR-38 | M6.9 | Selection into a not-yet-recognised non-current page waits until it becomes current | per 08 §8.2 | prefetch neighbour page |
| PR-39 | M6.9 | Test flakes: rename-worker temp dirs never cleaned (PID reuse → NameTaken); shell 90 ms shutdown assert under load | pre-existing (M5) | uniquify / clean fixture dirs; relax timing assert |
| PR-40 | M6.10 | Cold start +10 ms vs M5 end, all before `main()` (new static imports comdlg32 / bcrypt / WinRT api set + 1.4 MB larger exe) | 149.3 vs 139.0 ms (≤ 150; 2 of 6 passes over) | delay-load comdlg32 + bcrypt (measured −4 ms, linker only); ETW loader trace for the rest — **hub proposes a fix step M6.10b** |
| PR-41 | M6.10 | Panel video keeps playing when Quick Look opens and plays the same file | two engines / audio streams | pause / stop the panel player when Quick Look opens or plays |
| PR-42 | M6.10 | UI stalls during Office conversions (replaces PR-22) | probe max 16–29 ms vs idle 4 ms | in-process timing of the first progress-card paint; check Office broadcast messages |
| PR-43 | M6.10 | Quick Look close D3D device drop on the UI thread (extends PR-17) | median 24.8, max 77.4 ms | as PR-17 |
| PR-44 | M6.10 | Quick Look Space on a 6000-entry ZIP | 123–140 ms vs ≤ 150 | build only the visible rows first |
| PR-45 | M6.10 | Tooling: `--scroll-bench` ignores `--test-hook` | — | allow hook ops during the scroll bench (Dev) |

## Acceptance

- [x] Each fixed item: measured vs its budget (or visual check) recorded in `handoff.md`, one green `tools/check.ps1`,
      0 warnings, manual-check steps for the user.
- [x] Decisions PR-11 / PR-32 asked and recorded.
- [x] Items closed without code (measure-first / by design) recorded with the reason.
- [x] Nothing in M6's foundation (host protocols, process lifetime, exit rule, cache safety) regressed.
