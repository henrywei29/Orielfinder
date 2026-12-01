# Handoff — 11-30-m7-search-organize

## Current State
- **TASK_ID:** 11-30-m7-search-organize            - **Updated:** 2026-11-30 (local)
- **Agent:** Claude Code "M7 主区" (hub: plans, briefs, accepts, Trellis sync, commits after the user's approval);
  one child session per step ("M7.N …", fresh, same worktree, one writer at a time). **All code by Codex**
  (`/codex:rescue`, `CODEX_HOME=C:\Users\whq\.codex-agents`, Work account first, then personal); Claude writes only
  when both Codex accounts are out of quota. GUI smoke and perf on the normal desktop.
- **Task & phase:** planning done — `prd.md` (budgets, 12 decisions, steps M7.1–M7.10, M7.9 optional) and
  `m7.1-brief.md` written; user said "开始 M7.1" (2026-11-30, relayed by the rewrite hub; not a commit approval); open questions settled with
  the defaults (below). M7.1 committed `debc6d7` (code only); M7.3 committed; M7.4 started. Nothing committed.
- **Trellis sync rule (user, 2026-11-18):** after every step update this file's Current State + Checkpoint Log,
  `task.json` (status / commit / notes), and record a journal entry with `python ./.trellis/scripts/add_session.py`
  (no auto-commit), so another agent can take over.
- **Git at start:** `rewrite/v2`, HEAD `40a54c2` (M6 close); leftover not ours: ` M crates/oriel-shell/tests/thumbs.rs`
  (line endings only) — never stage it. New untracked: this task folder.
- **Open questions — settled 2026-11-30 with the defaults:** (a) the step split; (b) persistent index / USN / Windows Search —
  decide after M7.4's numbers (prd decision 5, default) or now; (c) command palette default key `Ctrl+K` (legacy had
  none); (d) M5 "unassigned" navigation items (history menu, address-bar popups / commands, breadcrumb drop-down …) →
  M9 (default) or an extra M7 step; (e) colour submenu also on file context menus (fixes 09 #17). Later, per step:
  pinyin data source (new dependency, M7.3), Shelf window ownership (M7.7).
- **Facts found while planning:** filter bar already built in M3 (`pane/filter_bar.rs`; verified in M7.10 only); no
  search box, favorites, colour labels, Shelf, palette or help overlay exist yet; global keys are spread over
  `demo.rs` (Keymap list), `window/tab_strip.rs`, `window/host.rs`, hard-coded menu texts → M7.1 consolidates;
  `WM_APP + 1 … + 68` and timers ≤ 34 taken; rustyfiles is not cloned locally (Codex has no network → a child clones
  it into `D:\codex\rustyfiles-ref\` if needed); 02 §11.1 (F1 = online help) contradicts the legacy code (F1 = overlay)
  → F1 = overlay (no online guide in Dev).

### Step status

| Step | Status |
|---|---|
| M7.1 shortcut system | **done** in child "M7.1 快捷键体系" (`local_23c83ff1-…`; Codex — agents sandbox write access fixed by the user mid-step; later rounds `gpt-6.1-sol` high fast); `m7.1-notes.md`; registry 110 ids (`command/registry.rs`), `KeyBindingsJson`, one dispatch path, help overlay (Shift+/, F1, sidebar button); check.ps1 green 941 / 0 / 7, 0 warnings; cold start 148.0 vs base 145.9 ms (Δ noise; at the line as at M6 close), WS 29.0 MB, close → exit 89–99 ms, overlay open 7.9 ms; `WM_APP + 69`; unwired ids listed in the notes; user manual check passed ("都对了"); spec `windows-and-workspaces.md` updated by the hub; **committed `debc6d7`** by the child (user "提交" there; code only) |
| M7.2 search syntax + matcher core | **done** in child "M7.2 搜索语法与匹配核心" (`local_bd8e2663-…`; Codex `gpt-6.1-sol` high, Work); `m7.2-notes.md`; new pure crate `oriel-search` (parser, kind / size / date / ext, §1.7 matcher, one O(n·m) wildcard engine replacing the legacy two-engine split), `unicode-normalization =0.1.26`; check.ps1 green 956 / 0 / 7, 0 warnings; micro (release, 1 thread): parse 2.3 µs, 1 M names 1.5–2.1 M names/s (≈ 0.5 s full scan → M7.3 must use distinct names + bitmap + refine); 09 搜索语法 14 / 14 (item 14 replaced); no manual check (wired in M7.4); spec `crate-boundaries.md` updated by the hub; **committed by the hub** (user "提交，用 pinyin 库") |
| M7.3 matching + ranking layer | **done** in child "M7.3 匹配与排序层" (`local_b061e8e1-…`; Codex 3 rounds, `gpt-6.1-sol` high, Work); `m7.3-notes.md`; `Corpus` (24 B rows, ~148 B / entry), `Session` (refine-on-append + watermarks for streaming), pinyin (`pinyin =0.11.0`, MIT, +490 KiB), acronyms, path keywords (`src\ main`), ranking (pick first → class → boost → length → depth → name) + top-K 10 000 / 500; keystroke 100 k **5–19 ms** (≤ 30 ✅), 1 M 54–135 ms; tests 969 pass / 1 fail = pre-existing `thumbs.rs` idle-shutdown flake (→ PR-M7-1), 0 warnings, release check ✓; **committed by the hub** (user "提交并开始 M7.4") |
| M7.4 search box + recursive streaming search | brief `m7.4-brief.md`; child started |
| M7.5 favorites | planned |
| M7.6 colour labels / folder tags | planned |
| M7.7 Shelf | planned |
| M7.8 command palette | planned |
| M7.9 persistent index (optional) | decided after M7.4 |
| M7.10 acceptance | planned |

### 正式版后 bug (user rule 2026-11-25; full table in `prd.md`)

- PR-M7-1 (M7.3) pre-existing `thumbs.rs` idle-shutdown timing flake blocks `check.ps1` under load — test-only fix later.

## Checkpoint Log (append-only)

- 2026-11-30 M7 主区 (Claude): task created (`task.py create` + `start`), read dev plan §3 M7 (incl. 未来方向: index /
  USN / matching-ranking layer), §4.2–4.4, spec 09 (72 checklist items, 22 known issues), 02 §6.7 / §11, M6 handoff +
  prd (all PR-1..45 resolved, nothing carried into M7 except the M5 unassigned navigation items), `.trellis/spec/rust/`,
  current code (command / keymap / sidebar / filter bar). Wrote `prd.md` (10 steps, M7.9 optional) and
  `m7.1-brief.md`. Reported the split to the user; waiting.
- 2026-11-30 M7 主区: user "开始 M7.1" (relayed by the rewrite hub; defaults for the 4 open questions: M7.9 after M7.4's numbers, palette `Ctrl+K`, M5 navigation items → M9, colour submenu on file menus too). prd decisions marked confirmed. Starting child "M7.1 快捷键体系".
- 2026-11-30 M7 主区: starting the M7.1 child was refused (turn came from another session's message) → proposed as card task_716d404e; the user starts it from the card or tells this session.
- 2026-11-30 M7 主区: user "启动 M7.1" here → child "M7.1 快捷键体系" (`local_23c83ff1-dde3-4180-a986-316b13ffcc6a`) started (fresh, same worktree, Codex writes, Work account first). Hub does not write the worktree while it runs.
- 2026-11-30 M7 主区: M7.1 child blocked — Codex (agents CODEX_HOME, Work) sandbox has no write access to oriel-v2 (os error 5 on probe / apply_patch / cargo temp dir; .sandbox log 'processed 3 write roots, errors=[]'; agents sandbox set up today 13:23). Not a quota issue; no files changed. Asked the user: A) Claude writes M7.1 (exception), or B) user fixes the agents sandbox write roots (or allows ~/.codex for this step). Baseline 40a54c2 building in D:\codex\m7-smoke71.
- 2026-11-30 M7 主区: user chose B in the M7.1 child ("我先修沙箱"): user fixes the .codex-agents sandbox write access, then the child re-dispatches Codex; no code until then.
- 2026-11-30 M7 主区: user (in the M7.1 child): Codex from now on = gpt-6.1-sol, effort high, fast tier (child set service_tier fast in .codex-agents\config.toml, backup config.toml.backup-20261130-m71; dispatch with --model gpt-6.1-sol --effort high). Added to prd Safety; every brief from M7.2 on carries it.
- 2026-11-30 M7 主区: M7.1 accepted on the child's notes (no re-run): check 941 green, perf in budget, manual check passed ("都对了", relayed by the child — not a commit approval). Spec `windows-and-workspaces.md`: new "Commands and shortcuts" section + `WM_APP + 69`. Journal entry added. Waiting for commit approval.
- 2026-11-30 M7 主区: M7.1 committed `debc6d7` by its child on the user's "提交" (crates/oriel-ui + oriel-core, 50 files). Hub Trellis files (task folder, journal, spec) still uncommitted. Wrote `m7.2-brief.md`.
- 2026-12-01 M7 主区: user "都同意，开始 M7.2" → approved `unicode-normalization` (brief + prd updated) and the hub commit of the Trellis / spec files; committing them, then starting child "M7.2 搜索语法与匹配核心".
- 2026-12-01 M7 主区: Trellis / spec files committed `f6e7eb9`. Starting the M7.2 child was refused by the app's session cap → proposed as card task_6522bbfa; the user starts it from the card.
- 2026-12-01 M7 主区: user archived the M6 sessions and M1.2 via the hub. M7.2 accepted on the child's notes (no re-run). Spec `crate-boundaries.md`: `oriel-search` row + dependency line. Journal entry added. Wrote `m7.3-brief.md`. Waiting for commit approval + pinyin data choice.
- 2026-12-01 M7 主区: user "提交，用 pinyin 库" → M7.2 code + Trellis committed by the hub; M7.3 pinyin = (A) `pinyin` crate; starting child "M7.3 匹配与排序层".
- 2026-12-01 M7 主区: M7.2 committed `21d500d` (code + Trellis). Child "M7.3 匹配与排序层" (`local_b061e8e1-6bec-4708-9eff-65cb8d06bc9a`) started (fresh, same worktree, Codex gpt-6.1-sol high, Work).
- 2026-12-01 M7 主区: M7.3 accepted on the child's notes (no re-run). check not fully green only because of the pre-existing `thumbs.rs::idle_shutdown_under_shared_app_budget` flake (unrelated crate; 969 others pass) → PR-M7-1. after-main candidates noted in prd. Journal entry added. Wrote `m7.4-brief.md`.
- 2026-12-01 M7 主区: user cleanup request → deleted (permanent) old `build\*-target` caches and temp dirs, `D:\codex` M0–M6 smoke / manual / acc folders + logs, `D:\codex\SpanFinder-development`, `Orielfolder-development`, `thumbtest`, `Orielfolder-dev` except the drag sampler, `D:\project\Orielfolderuild\m44-target`: 717 items, D: free 246.5 → 645.4 GB. Kept `build\{oriel-target,m73-target,m1-localappdata,fs-bench,perf,cargo-home,tmp}`, `D:\codex\{m7-*,m4-tests,m0-manual-test,*-staging,backups}`, old release packages `D:\codex\OrielFolder*`.
- 2026-12-01 M7 主区: user "提交并开始 M7.4" → M7.3 committed by the hub; starting child "M7.4 搜索框与递归流式搜索".
