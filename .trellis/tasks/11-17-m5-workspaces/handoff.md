# Handoff — 11-17-m5-workspaces

## Current State
- **TASK_ID:** 11-17-m5-workspaces            - **Updated:** 2026-11-17 (local)
- **Agent:** Claude Code, "M5 主区" (side session of the hub "重写主区" `local_6aa58124-…`). **Codex is OFF** (user,
  2026-11-15) — Claude writes all code, all child sessions included, until the user re-enables it.
- **Task & phase:** M5 tabs / multi-window / workspaces; planning done, M5.1 starting.
- **Git at start:** `rewrite/v2`, HEAD `84f7fe0` (M4 acceptance wrap-up on top of `9351da9`); leftovers not ours:
  ` M crates/oriel-shell/tests/thumbs.rs` (line endings only) — never stage it.
- **Layout:** M5 主区 plans and reviews; one child session per step ("M5.N …", fresh context, same worktree, one
  writer at a time); children write `m5.N-notes.md`, never commit; the hub runs `check.ps1` ×2, reviews, commits
  after the user's approval (relayed by the hub, quoting the user).

### Step status

| Step | Status |
|---|---|
| M5.1 pane split refactor + workspace model | done in child "M5.1 窗格拆分重构" (`local_adab01bd-…`), uncommitted; hub review ok; hub check.ps1 ×2 green 596 / 1, 0 warnings; perf paired = noise; `m5.1-notes.md`. **committed `a22061e`** (user: "提交并继续") |
| M5.2 tabs | done in child "M5.2 标签页" (Codex wrote, child reviewed + 2 fixes); hub check.ps1 ×2 green 608 / 1, 0 warnings; perf = M5.1; `m5.2-notes.md`; manual check passed (user: "检查通过，提交"); **committed** |
| M5.3 multi-window + hub + forwarding | done in child "M5.3 多窗口" (Claude wrote, no Codex); hub check.ps1 x2 green 634 / 1, 0 warnings; window_new 41 ms, +1 window +22..25 MB, 2nd process 39 ms; `m5.3-notes.md`; manual check passed (user: "检查通过，提交"); **committed** |
| M5.4 tear-off / dock | done in child "M5.4 拖出与停靠" (Claude wrote); user manual check passed in the child ("都验证了"); hub check.ps1 x2 green 649 / 1, 0 warnings; tab_tearoff median 39 ms, follow lag ~2-3 ms; `m5.4-notes.md`; **committed** (user: "提交并继续") |
| M5.5 sidebar | done in child "M5.5 侧边栏" (Codex wrote, child reviewed + 2 small changes); hub check.ps1 x2 green 659 / 1, 0 warnings; perf = M5.4 (scroll p99 +0.13 ms); `m5.5-notes.md`; manual check passed (user: "检查通过，提交"); **committed** |
| M5.6 command bar + F11 | child "M5.6 命令栏" starting |
| M5.7 classic dual pane + routing | pending |
| M5.8 multi-pane tiled / floating + 05 #16 | pending |
| M5.9 session, named workspaces, tray, jump list, autostart | pending |
| M5.10 acceptance | pending |

### Uncommitted changes & ownership
- This task: `.trellis/tasks/11-17-m5-workspaces/**` (created by `task.py create`).

### Needs user approval
- Commits (per step, by explicit path).
- PRD decisions taken on the user's behalf (reported in Chinese): thread per window; sidebar + command bar in M5;
  split preview → M6; `Tab1StartupBehavior` default = restore session; all tabs restored; named workspaces in a new
  file; autostart via HKCU Run (Dev name).

## Checkpoint Log
- 2026-11-17 M5 主区: read AGENTS / workflow / Trellis spec / dev plan §3–4 / spec 01, 02, 05, 90 §01/02/05, 91 §01/02/05,
  M3 / M4 checklists (M5 carry-overs), current `window.rs` / `pane/mod.rs` structure. Created the task, `prd.md`
  (20 decisions, 10 steps, budgets), `m5.1-brief.md`.
- 2026-11-17 M5 主区: started child "M5.1 窗格拆分重构" (fresh, shared worktree, no commits).
- 2026-11-17 M5 主区: M5.1 reviewed (structure, routing table, outbox / inbox / wake routing, 13 new tests). Hub check.ps1 ×2 (`build\m51-target`): 596 passed / 1 ignored, 0 warnings (`D:\codex\m5-hub\check51-*.log`; needs `-ExecutionPolicy Bypass`). Wrote `m5.2-brief.md`. Asking the user to approve the M5.1 commit.
- 2026-11-17 M5 主区: user "提交并继续" -> M5.1 committed `a22061e` (59 files by explicit path; thumbs.rs not staged). Started child "M5.2 标签页".
- 2026-11-17 M5 主区: hub relayed the user's "codex可以开始使用了" -> Codex allowed again (optional for M5.2 child, told; later briefs may route coding to /codex:rescue with sandbox rules). Hub thought M5.1 was still unapproved; told it the user approved directly here ("提交并继续").
- 2026-11-17 M5 主区: M5.2 reviewed (hit test keeps buttons/borders first, tab strip client rects only). Hub check.ps1 ×2 (`build/m52-target`): 608 / 1, 0 warnings. Wrote `m5.3-brief.md` (incl. Dev-only instance scope so tests never forward into the user's Dev). Asking user: manual check + commit.
- 2026-11-17 M5 主区: user "检查通过，提交" -> M5.2 committed by explicit path; starting child "M5.3 多窗口".
- 2026-11-17 M5 主区: M5.3 reviewed; hub check.ps1 x2 (`build/m53-target`): 634 / 1, 0 warnings. Wrote `m5.4-brief.md`. Asking user: manual check + commit.
- 2026-11-17 M5 主区: user "检查通过，提交" -> M5.3 committed by explicit path; starting child "M5.4 拖出与停靠".
- 2026-11-17 M5 主区: M5.3 code was already committed as `b0afe2e` by another session (16:34, likely the hub) before my commit; my `99f9f3d` therefore holds only handoff.md + m5.4-brief.md under an M5.3-style message (no code lost or duplicated). Asked the hub to leave M5 commits to M5 主区. Child "M5.4 拖出与停靠" started (`local_27516c9d-…`).
- 2026-11-17 M5 主区: clarified — `b0afe2e` was committed by the M5.3 child itself after the user typed "提交 M5.3" in that child session (the hub did not commit).
- 2026-11-18 M5 主区: M5.4 reviewed (source keeps capture, follower moves itself via coalesced WM_FOLLOW; torn tab detached until drag ends). Hub check.ps1 x2 (`build/m54-target`): 649 / 1, 0 warnings. Wrote `m5.5-brief.md` (children may commit their own step files only when the user tells them directly). Asking for M5.4 commit approval.
- 2026-11-18 M5 主区: user "提交并继续" -> M5.4 committed by explicit path; starting child "M5.5 侧边栏".
- 2026-11-18 M5 主区: M5.5 reviewed; hub check.ps1 x2 (`build/m55-target`): 659 / 1, 0 warnings (child's run 1 had one `live_refresh` F5 timeout on a fresh exe; both hub runs clean — watch it). Wrote `m5.6-brief.md` (F11 per spec: caption buttons hidden, sidebar/tabs stay). Asking user: manual check + commit.
- 2026-11-18 M5 主区: user "检查通过，提交" -> M5.5 committed by explicit path; starting child "M5.6 命令栏".
