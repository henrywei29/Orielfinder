# M8 — instructions for Antigravity (tracks C and B)

User decision 2026-12-03: the Claude M8 hub runs M8.1 and track A (M8.2–M8.4) and the final acceptance M8.11;
**Antigravity runs track C (M8.8 cloud, M8.9 Git, M8.10 Listary / default file manager / launchers) and then track B
(M8.5 remote core, M8.6 remote file ops, M8.7 network / UNC / WSL)**. Everything runs **sequentially in the one
worktree** `D:\project\Orielfolder\oriel-v2` (branch `rewrite/v2`) — no second worktree, no parallel writers.

## When to start

Only after `handoff.md` → Step status shows **M8.4 committed** and the Claude hub's Checkpoint Log says "handover to
Antigravity". Before writing anything: `git status` must show no foreign uncommitted code changes (only the known
` M crates/oriel-shell/tests/thumbs.rs`, never stage it), and no Claude child session may still be writing (check the
last Checkpoint Log line). If in doubt, stop and ask the user.

## Order

**Updated 2026-12-03 (user: "先8.8吧，等codex重置了我在做8.5")**: M8.8 is run by a Claude child session started by the
hub. Then M8.5 (after the Codex quota resets) → M8.6 → M8.7 → M8.9 → M8.10. One step at a time; the next one starts
only after the previous one is committed with the user's explicit approval. Do not write in the worktree while the
M8.8 child is running (see `handoff.md` → Agent line).

## Per step

1. Read **`m8-rules.md`** (binding: Codex writes all code — `CODEX_HOME=%USERPROFILE%\.codex-agents`, Work account first,
   `gpt-6.1-sol` effort max, no fast tier (user 2026-12-03) —, write probe first —, test isolation incl. `ORIEL_INDEX_ROOTS`, no system
   integration side effects, no commit without approval, short Chinese reports) and **`m8.N-brief.md`**, then `prd.md`
   (budgets, decisions with the user's answers, pre-allocated ids for your step) and the notes of earlier M8 steps the
   brief points to (`m8.1-notes.md` defines the virtual-location API that M8.5 / M8.7 / M8.10 must use).
2. Decisions marked ⚠ in `prd.md` that your step needs (M8.5: 4, 5, 6; M8.7: 9; M8.10: 7, 8): if `prd.md` does not show
   the user's answer yet, **ask the user before writing code**.
3. Run the step as the brief says (Codex rounds → `tools/check.ps1` green once → Dev build → smoke / perf on the normal
   desktop → `m8.N-notes.md` + `D:\codex\m8-manualN\` with Chinese manual steps).
4. Trellis sync after the step (user rule): `task.json` notes (+ `commit` after committing), `handoff.md` (Step status
   row + one appended Checkpoint Log line), `python ./.trellis/scripts/add_session.py ... --no-commit`. Add PR-M8-n
   rows to `prd.md`'s 正式版后 bug table for non-foundation problems.
5. Report to the user in short Chinese with the manual-check folder; commit only after the user says so (Chinese
   message, `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` per the rules file, explicit paths).

## After M8.7

Write "handover back to the Claude hub for M8.11" in `handoff.md`'s Checkpoint Log and tell the user; the Claude hub
runs the acceptance.
