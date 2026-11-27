# Handoff — 11-23-m6-preview

## Current State
- **TASK_ID:** 11-23-m6-preview            - **Updated:** 2026-11-23 (local)
- **Agent:** Claude Code "M6 主区" (hub: plans, briefs, accepts, Trellis sync, commits after the user's approval);
  one child session per step ("M6.N …", fresh, same worktree, one writer at a time). **All code by Codex**
  (`/codex:rescue`); Claude writes only when Codex's quota is exhausted. GUI smoke and perf on the normal desktop.
- **Task & phase:** M6 preview pane + Quick Look; status `in_progress`. Planning done: `prd.md` (budgets, decisions
  1–10, steps M6.1–M6.10), `m6.1-brief.md` (D4 spike). M6.1 done: **D4 decided by the user** (PDFium host process + native reader, Office COM warm instance, Windows.Media.Ocr; see prd "D4 — decided"). `m6.2-brief.md` written. Waiting for the user's approval to commit the M6 Trellis files, then M6.2. M6.2 committed `d6eaf05`; M6.3 committed `59a037a`; M6.4 committed `bf34945`. User asked (2026-11-25) for a panel change → M6.4b.
- **Trellis sync rule (user, 2026-11-18):** after every step update this file's Current State + Checkpoint Log,
  `task.json` (status / commit / notes), and record a journal entry with `python ./.trellis/scripts/add_session.py`
  (no auto-commit), so another agent can take over.
- **Git at start:** `rewrite/v2`, HEAD `f48051e` (M5 close); leftover not ours: ` M crates/oriel-shell/tests/thumbs.rs`
  (line endings only) — never stage it. New untracked: this task folder.
- **Carried from M5:** exit-time risk (tray-on 退出 220.8 ms outlier; window teardown dominates) → every M6 engine
  (preview worker, WebView2, Media Foundation, Office worker) must be signalled and abandoned at exit, and M6.10
  measures close → exit with everything open; +8 ms OS teardown since M5.9b (cause unknown); six unassigned checklist
  items (breadcrumb drop-down, collapsed segments, address-bar recent / completion, address-bar commands, copy-path on
  the main bar, back / forward history menu, List / Icon grouping) → not M6 (proposal M7 / M9); Codex sandbox write
  failure seen once in M5.10 → briefs ask for a write check first.

### Step status

| Step | Status |
|---|---|
| M6.1 D4 spike | **done** in child "M6.1 D4 验证（PDF/Office 方案）" (`local_17df7b00-…`; Codex 7 rounds, Claude measured on the desktop); `m6.1-notes.md`; no product code; D4 decided by the user in the child ("就跟着你说的来吧"). Spike in `build\m6-d4-spike\` (ignored), data `D:\codex\m6-d4-*`, PDFium `D:\codex\m6-d4-pdfium\`. Uncommitted (Trellis files only) |
| M6.2 panel framework | **done** in child "M6.2 预览面板框架" (`local_e212be09-…`; Codex 3 rounds); `m6.2-notes.md`; hub check.ps1 x2 green 773 / 0 / 1, 0 warnings (`D:/codex/m6-hub/check62-*.log`); perf vs `f48051e`: cold start +2–4 ms (138.7–148.2 ms), WS +0.15 MB, toggle 2.5–3.8 ms, ready 4.6–15.6 ms, held-↓ p99 ≤ 2.01 ms with 0 intermediate requests, close→exit in flight 124–136 ms median (**one 303 ms outlier** = risk, like M5); scope ok (root `Cargo.toml` untouched; `oriel-shell/fileops.rs` for the `.lnk` target, `oriel-core/cli.rs` for `--hold-bench`); ids WM_APP+61, timers 30/31/32. Manual folder `D:/codex/m6-manual62`. manual check passed (user: "检查通过，提交"); **committed `d6eaf05`** |
| M6.3 native renderers | **done** in child "M6.3 原生预览渲染" (`local_8b697bcc-…`): Codex round 1, **Codex quota ran out → Claude wrote round 2 + fixes** (quota rule); user manual check in the child → encrypted-ZIP text added (Codex). `m6.3-notes.md`; hub check.ps1 x2 green 790 / 0 / 1, 0 warnings (`D:/codex/m6-hub/check63-*.log`); perf vs `d6eaf05` in budget (ready 6–44 ms, 24 MP 24–31 ms, held-↓ p99 ≤ 3.05 ms, big image +2.3–2.8 MB, close→exit ≤ 119 ms); scope: `oriel-shell` (WIC / PreviewShell), `oriel-render` (private fonts), `oriel-ui` features BCrypt + Registry (read-only HKLM ACP), no new crates, root `Cargo.toml` / lock untouched; timer 33 taken. Open: pane closed while showing an image keeps its pixels until the 1024-entry cache sweep (M6.10). user: "提交并开始 M6.4"; **committed `59a037a`** |
| M6.4 media | **done + committed `bf34945` by the child** on the user's instruction there (Codex 4 rounds; child check.ps1 x2 799 green, 0 warnings; `m6.4-notes.md`). In budget: cold start / WS / exit unchanged, close→exit while playing 188 ms, held-↓ 0 engines, scroll while playing p99 ≤ 2.06 ms, poster +3.6–4.9 MB, playing +53 MB. **Misses → 正式版后 bug PR-1..3**: audio start 300–530 ms (budget 200), first frame with audio track 440–590 ms (300; 176 ms without audio), residual after stop +22–30 MB (10) — needs an own WASAPI path to fix (design change, not attempted). Ids: `WM_APP + 62` |
| M6.4b panel width / scaling / scrolling (user request 2026-11-25) | brief `m6.4b-brief.md` (min 160 DIP, list min 200, scale `clamp(w/320, 0.5, 1)`, text floor 0.85, two-axis scroll + keys); **done** in child "M6.4b 预览面板缩窄与双向滚动" (`local_56ae326a-…`; Codex 3 rounds); `m6.4b-notes.md`; child check.ps1 x2 green 807 / 0 / 1, 0 warnings; ≥ 320 DIP pixel-identical to `bf34945`; cold start / WS / exit / held-↓ unchanged; input → frame 2–4 ms; user confirmed "左右翻页" = scrolling the content. Post-release PR-4 (long-name ZIP drag / wheel 20–33 ms), PR-5 (header name small at 160). user: "提交并开始 M6.5"; **committed `f2468a8`** |
| M6.5 Quick Look window | **done** in child "M6.5 Quick Look 窗口" (`local_9e9b6030-…`): Codex rounds 1–2, **Codex quota out → Claude finished** (rule); `m6.5-notes.md`; check green 0 warnings; QL open image 86.7 / text 67.5 ms, switch 14.5 / 10.2 ms, input → frame 2.6 ms, close → exit with QL + video 134 ms (p90 186); rotation save lossless for JPEG (EXIF), PNG / BMP / GIF re-encode; 4 own temp files left in the Recycle Bin (`ql65del-*`). Post-release PR-6..13. user manual check passed ("全都验证通过了") and the child committed **`b7ca1f7`** |
| M6.6 PDF viewer (per D4) | brief `m6.6-brief.md`; user: `pdfium.dll` "放进仓库" (`vendor/pdfium-8138/`); **done + committed `638da7b` by the child** (user approved there; Codex 3 rounds); `m6.6-notes.md`; check 846 green 0 warnings; host Low-IL RID 4096, ready 51 ms; panel first page 15.5 ms, QL switch to PDF 22–34 ms, page change ≤ 23 ms, host idle 9.2 MB, crash → page back ~75 ms, close → exit 117 ms; legacy `preview-cache` untouched; DLL at `vendor/pdfium-8138/x64/` (`bin/` is git-ignored). Spec updated by the hub. PR-14..18 |
| M6.7 Office preview (per D4) | brief `m6.7-brief.md` (new bin crate `oriel-officehost`, medium IL, warm proven instance, 120 s idle quit, quits Office itself on app exit / parent death; user Word / Excel don't block, user PowerPoint does); **done** in child "M6.7 Office 预览" (`local_a4b24fc0-…`; Codex rounds 1–4, Codex quota now out until 2026-11-28); `m6.7-notes.md`; check 861 green 0 warnings; real-Office tests + smoke pass (foreign Word / PowerPoint stand-ins untouched, no orphans); cold first page Word 2.9–4.4 / Excel 2.3–3.0 / PPT 2.8–3.4 s, warm 0.63–0.99 s (✗ 0.6 → PR-19), reuse 220 ms, close → exit median 153 ms (one 282 → PR-21). New crate dependency `miniz_oxide` (OOXML). Spec updated by the hub. committed **`a983dc2`** by the child (user approved there) |
| M6.8 annotation / redaction / export (per D4) | brief `m6.8-brief.md`; **code by Claude** (Codex quota out until 2026-11-28; user: "提交，Claude 接着写"); **done + committed `8fca816` by the child** (Claude wrote; check 890 green 0 warnings; stroke → frame median 5.7 ms with 500 marks, mosaic 28 ms at 1791 px, 10-page export 22–39 ms / with raster page 70–99 ms, copy 24 MP image 0.7 s); `m6.8-notes.md`; protocol v2. PR-26..33 |
| M6.9 OCR | brief `m6.9-brief.md`; code by Claude (Codex quota out until 2026-11-28); **done** in child "M6.9 OCR 文字层" (`local_111f9ac3-…`; Claude wrote); `m6.9-notes.md`; check 905 green 0 warnings; scanned page → selectable text median 364 ms (max 399; dense 520-word page ~1.0 s → PR-34), UI stall max 7.9 ms, exit with OCR in flight 141–160 ms; masked words never copied. committed **`424bad7`** by the child (user approved) |
| M6.10 acceptance | — |

### 正式版后 bug (user rule 2026-11-25; full table in `prd.md`)

Non-foundation bugs / misses are recorded here and fixed after release, not in the current step.
- PR-1 M6.4 audio start 300–530 ms (budget 200) — fix: own WASAPI + Source Reader engine behind `PlayerView`.
- PR-2 M6.4 first video frame with an audio track 440–590 ms (budget 300) — same fix.
- PR-3 M6.4 residual working set after stop +22–30 MB (budget 10) — same fix.
- PR-4 M6.4b long-name archive card: width drag / wheel frame 20–33 ms (budget 16) — keep row layout / glyph cache across width changes.
- PR-5 M6.4b header file name ~6.5 DIP at 160 DIP — font floor 0.85.
- PR-34..39 M6.9 (dense page OCR ~1 s, no panel OCR, no OcrTextPanel, 4096 px cap, non-current page waits, two pre-existing test flakes) — see `prd.md`.
- PR-26..33 M6.8 (mosaic at high zoom, placeholder flash, drag redaction, export toast, panel clipped at min size, text-mark metrics, annotations in memory only, no Ctrl+Z) — see `prd.md`.
- PR-19..25 M6.7 (warm Office 0.63–0.99 s vs 0.6, PowerPoint-in-use text, exit outlier 282 ms, stall probe 19 ms, warm Office exit 3–8 s, progress header, folder left until sweep) — see `prd.md`.
- PR-14..18 M6.6 (thumbs don't follow page jump, Space→PDF 78 ms incl. window, no panel thumbs / selection, QL close 22 ms device drop, host WS after use) — see `prd.md`.
- PR-6..13 M6.5 Quick Look polish (empty bottom bar in info mode, frame stats, TIFF EXIF rotate, metadata chunks lost on re-encode, animated GIF save button, folder "open" behaviour, copy text for Markdown / CSV, tooltip delay) — see `prd.md`.

## Checkpoint Log (append-only)

- 2026-11-23 M6 主区 (Claude): task created (`task.py create` + `start`), read dev plan §2 D4 / §3 M6 / §4.2–4.4,
  ADR-012, spec 08 (40 checklist items, 22 known issues), 91 §05 / §08, M5 handoff + carried M3 / M5 checklist items,
  `.trellis/spec/rust/`. Machine: WebView2 158.0.4370.33, Office (Word / Excel / PowerPoint) installed, PDF / docx
  preview handlers registered; legacy Dev preview cache exists at `D:\codex\OrielFolderDev\preview-cache` → M6 uses a
  new `preview-cache-v2`. Wrote `prd.md` (10 steps) and `m6.1-brief.md`. Reported the split to the user; waiting.
- 2026-11-23 M6 主区: user "开始 M6.1" -> child "M6.1 D4 验证（PDF/Office 方案）" (`local_17df7b00-219e-4259-be2d-e83e2f3b413f`) started (fresh, same worktree, Codex writes the spike).
- 2026-11-24 M6 主区: M6.1 accepted on the child's notes (git: only the task folder untracked; no leftover Office process — the lingering WINWORD -Embedding from the handler run has exited). D4 recorded in prd (PDFium host process, native reader, Office warm COM worker, Windows.Media.Ocr; no WebView2 / lopdf / preview handlers); budgets for PDF / Office added; M6.6–M6.9 rewritten; `m6.2-brief.md` written; journal entry added. Codex facts: cannot write `D:\codex\`, no network (hub/child runs `cargo fetch`), GUI runs hit DXGI occlusion. Waiting for commit approval, then M6.2.
- 2026-11-24 M6 主区: user "提交并开始 M6.2" -> committed M6 planning + M6.1 as `cc106e4` (Trellis files + journal only); child "M6.2 预览面板框架" (`local_e212be09-1876-468c-9a5b-9fb3b490f986`) started (fresh, same worktree, Codex writes).
- 2026-11-24 M6 主区: M6.2 accepted on the child's report + notes; hub check.ps1 x2 green (773 / 0 / 1, 0 warnings). Journal entry added. Waiting for the user's manual check (`D:/codex/m6-manual62/手动检查步骤.md`) and commit approval.
- 2026-11-24 M6 主区: user "检查通过，提交" -> M6.2 committed (code + notes + Trellis files; `thumbs.rs` not staged).
- 2026-11-24 M6 主区: M6.2 = `d6eaf05`. Wrote `m6.3-brief.md`; child "M6.3 原生预览渲染" (`local_8b697bcc-0fa1-4591-9cbe-3aeed78104eb`) started (fresh, same worktree, Codex writes).
- 2026-11-24 M6 主区: M6.3 accepted on the child's notes (Codex quota exhausted mid-step, Claude fallback per rule); hub check.ps1 x2 green 790 / 0 / 1, 0 warnings; journal entry added. Waiting for commit approval.
- 2026-11-24 M6 主区: user "提交并开始 M6.4" -> M6.3 committed (code + notes + brief + Trellis; `thumbs.rs` not staged).
- 2026-11-24 M6 主区: M6.3 = `59a037a`. Wrote `m6.4-brief.md` (poster first, Media Foundation only on Play, reusable player for Quick Look); child "M6.4 音视频预览" (`local_45b783bf-0269-469a-91e5-5de1587f1fd4`) started.
- 2026-11-25 M6 主区: M6.4 committed by its child (`bf34945`, user's instruction there); hub recorded misses as risks. User: "更改一下预览框，让他可以继续向右缩放，现在占用空间太多了，预览的内容等比缩小，如果是压缩包这些可以显示的不那么全，然后预览页面可以左右翻页和上下翻页控制" -> M6.4b (min width below 320, proportional scaling, horizontal + vertical scrolling / paging).
- 2026-11-25 M6 主区: wrote `m6.4b-brief.md`; child "M6.4b 预览面板缩窄与双向滚动" (`local_56ae326a-3b50-430f-ba08-eab898efee85`) started. Open question for the user (in the manual steps): does "左右翻页" mean scrolling the preview sideways or previous / next file?
- 2026-11-25 M6 主区: user rule (relayed from the fork session "btw: 这个是需要改动很多吗", memory `post-release-bugs.md`): non-foundation bugs / misses → "正式版后 bug" list, fixed after release. Added the list to `prd.md` + this file with M6.4 PR-1..3 (fix: own WASAPI + Source Reader engine behind `PlayerView`).
- 2026-11-25 M6 主区: M6.4b accepted on the child's report (no hub re-run: **new user rule — no repeated tests inside a milestone; all re-verification in M6.10**; memory `no-repeat-tests-within-milestone.md`; prd step workflow updated). PR-4 / PR-5 added. Waiting for commit approval; `m6.5-brief.md` next.
- 2026-11-25 M6 主区: user "提交并开始 M6.5" -> M6.4b committed (code + notes + briefs m6.4 / m6.4b / m6.5 + prd / Trellis).
- 2026-11-25 M6 主区: M6.4b = `f2468a8`. Child "M6.5 Quick Look 窗口" (`local_9e9b6030-5f16-4c29-b1c2-bf66ba4ca8bf`) started.
- 2026-11-25 M6 主区: M6.5 accepted on the child's report (no re-run, test economy). PR-6..13 added. Next M6.6 needs the user's choice on shipping `pdfium.dll` (vendored in the repo vs. fetch script with pinned hash).
- 2026-11-25 M6 主区: M6.5 committed by its child (`b7ca1f7`, user's instruction there); the user said "开始 M6.6" in that child (relayed). Wrote `m6.6-brief.md` (new bin crate `oriel-pdfhost`, Low-IL + Job, shared sections, preview-cache-v2, panel + Quick Look native reader). Asked the user how to ship `pdfium.dll`.
- 2026-11-25 M6 主区: user "放进仓库" (pdfium.dll vendored). Child "M6.6 PDF 阅读器（PDFium 宿主进程）" (`local_5f4ec138-5487-4291-a2a4-4042d75b56a3`) started. After M6.6 the hub must update `.trellis/spec/rust/crate-boundaries.md` + `identity-and-data.md` (new crate / exe / cache paths).
- 2026-11-25 M6 主区: M6.6 committed by its child (`638da7b`). Hub applied the notes' spec updates (`crate-boundaries.md`, `identity-and-data.md`, `windows-and-workspaces.md`, `threading.md`); PR-14..18 added. User "继续" → M6.7.
- 2026-11-25 M6 主区: wrote `m6.7-brief.md`; child "M6.7 Office 预览" (`local_a4b24fc0-8305-4575-8e2c-536ad09b5f77`) started.
- 2026-11-25 M6 主区: M6.7 accepted on the child's report (no re-run). Spec updated (`crate-boundaries`, `identity-and-data`, `threading`, `windows-and-workspaces`, `unsafe-and-com`). PR-19..25. Codex quota exhausted until 2026-11-28 → M6.8 / M6.9 by Claude (fallback rule) unless the user prefers to wait.
- 2026-11-26 M6 主区: M6.7 = `a983dc2` (child commit). User "提交，Claude 接着写" → hub committed the Trellis / spec sync (M6.6 + M6.7 notes, briefs, spec updates, PR-14..25); M6.8 written by Claude (Codex quota fallback) in child "M6.8 批注与导出".
- 2026-11-26 M6 主区: Trellis / spec sync committed as `84f8e22`. Starting the M6.8 child was refused by the app's session cap → proposed as a card (task_5a3340aa); the user starts it from the card (or says so here).
- 2026-11-26 M6 主区: user "1-5归档吧" → archived the M1–M5 sessions (M4 / M5 hubs with their children, M1–M3 children; "M1.2 窗口外壳与渲染层" could not be checked by auto mode and stays). Child "M6.8 批注与导出" (`local_8462004e-c8b0-4cf9-b31c-a341d9b208c8`) started from the card.
- 2026-11-26 M6 主区: M6.8 committed by its child (`8fca816`). Hub applied the spec updates (protocol v2, `marked-files`, ink threads, `WM_APP + 67`); PR-26..33; wrote `m6.9-brief.md` (Claude writes, quota fallback).
- 2026-11-26 M6 主区: Trellis / spec sync for M6.8 committed `b7851b4`; child "M6.9 OCR 文字层" (`local_111f9ac3-3f31-4e0e-b12f-e78d5f2d8c28`) started.
- 2026-11-26 M6 主区: M6.9 accepted on the child's report (no re-run). Spec updated (`threading`, `unsafe-and-com`, `crate-boundaries`); PR-34..39. Next: M6.10 acceptance (paired perf of everything vs `f48051e`, 08 checklist, regression baseline, dev-plan staging) after the user's approval.
- 2026-11-26 M6 主区: M6.9 = `424bad7` (child commit). User "先只提交" → hub committed the M6.9 Trellis / spec sync; M6.10 not started yet (waiting for the user's go).
- 2026-11-26 M6 主区: user asked whether M6.10 fixes bugs (no — acceptance only) and to hand the post-release list to another agent → new Trellis task `11-26-m6-post-release-bugs` (planning, not started; PR-1..39 + batches; starts after M6.10 or in a separate worktree the user provides).
