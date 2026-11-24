# Handoff — 11-23-m6-preview

## Current State
- **TASK_ID:** 11-23-m6-preview            - **Updated:** 2026-11-23 (local)
- **Agent:** Claude Code "M6 主区" (hub: plans, briefs, accepts, Trellis sync, commits after the user's approval);
  one child session per step ("M6.N …", fresh, same worktree, one writer at a time). **All code by Codex**
  (`/codex:rescue`); Claude writes only when Codex's quota is exhausted. GUI smoke and perf on the normal desktop.
- **Task & phase:** M6 preview pane + Quick Look; status `in_progress`. Planning done: `prd.md` (budgets, decisions
  1–10, steps M6.1–M6.10), `m6.1-brief.md` (D4 spike). M6.1 done: **D4 decided by the user** (PDFium host process + native reader, Office COM warm instance, Windows.Media.Ocr; see prd "D4 — decided"). `m6.2-brief.md` written. Waiting for the user's approval to commit the M6 Trellis files, then M6.2. M6.2 committed `d6eaf05`; M6.3 committed; M6.4 next.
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
| M6.3 native renderers | **done** in child "M6.3 原生预览渲染" (`local_8b697bcc-…`): Codex round 1, **Codex quota ran out → Claude wrote round 2 + fixes** (quota rule); user manual check in the child → encrypted-ZIP text added (Codex). `m6.3-notes.md`; hub check.ps1 x2 green 790 / 0 / 1, 0 warnings (`D:/codex/m6-hub/check63-*.log`); perf vs `d6eaf05` in budget (ready 6–44 ms, 24 MP 24–31 ms, held-↓ p99 ≤ 3.05 ms, big image +2.3–2.8 MB, close→exit ≤ 119 ms); scope: `oriel-shell` (WIC / PreviewShell), `oriel-render` (private fonts), `oriel-ui` features BCrypt + Registry (read-only HKLM ACP), no new crates, root `Cargo.toml` / lock untouched; timer 33 taken. Open: pane closed while showing an image keeps its pixels until the 1024-entry cache sweep (M6.10). user: "提交并开始 M6.4"; **committed** |
| M6.4 media | — |
| M6.5 Quick Look window | — |
| M6.6 PDF viewer (per D4) | — |
| M6.7 Office preview (per D4) | — |
| M6.8 annotation / redaction / export (per D4) | — |
| M6.9 OCR | — |
| M6.10 acceptance | — |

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
