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
| M5.1 pane split refactor + workspace model | done in child "M5.1 窗格拆分重构" (`local_adab01bd-…`), uncommitted; hub review ok; hub check.ps1 ×2 green 596 / 1, 0 warnings; perf paired = noise; `m5.1-notes.md`. Waiting for commit approval |
| (next) M5.2 | `m5.2-brief.md` written; starts after the M5.1 commit |
| M5.3 multi-window + hub + forwarding | pending |
| M5.4 tear-off / dock | pending |
| M5.5 sidebar | pending |
| M5.6 command bar + F11 | pending |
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
