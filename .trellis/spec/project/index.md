# Project Layer — OrielFolder (repository-wide rules)

> **Rewrite in progress (2026-11-10, branch `rewrite/v2`).** The previous implementation was moved,
> unchanged, into `legacy/v1/` (see `legacy/v1/ARCHIVE.md`). The new app is rebuilt at the repo root
> from `docs/spec/` (start at `docs/spec/00-index.md`). In this layer and in `frontend/` / `backend/`,
> every code or script path (`src/...`, `tests/...`, `build-dev.ps1`, `start-dev.ps1`, `dist/`, ...)
> describes the **legacy** code and now lives under `legacy/v1/`. Treat `legacy/v1/` as read-only
> reference. Never run `legacy/v1/start-dev.ps1` (re-registering Dev from a new path wipes Dev data).
> Workflow and safety rules (git safety, handoff, Dev-only boundary) still apply to the rewrite.
>
> **Rewrite stack (decided 2026-11-10):** Rust + windows-rs + Win32 HWND + D3D11/DXGI flip + Direct2D +
> DirectWrite, hand-written UI layer. Read [Rewrite Target Architecture](./rewrite-target-architecture.md)
> before writing new code; `frontend/` and `backend/` describe the legacy WinUI 3 / C# code only.
> Module layout, process/thread model, decision log (decided / proposed / undecided), open user
> decisions and the milestone roadmap: `docs/rewrite-architecture.md` (Chinese, git-ignored like `docs/spec/`).
> **Development order, per-milestone deliverables, test plan and progress (follow this):**
> `docs/development-plan.md` (Chinese, 2026-11-11; M0 done, M1 next). Open each milestone as a Trellis task and accept
> it with the plan's exit criteria, manual test list and regression baseline.
> **Where to develop (decided 2026-11-11):** `D:\project\Orielfolder\oriel-v2` — a git worktree of `rewrite/v2`
> (its `docs\` is a junction to the main checkout's `docs\`). Toolchain MSVC, plain installer (no MSIX), budgets
> adopted — see Rewrite Target Architecture § Decision. Do not switch the main checkout's branch.

> Applies to the whole repository: architecture, folder layout, rename/migration
> state, build & verification, Git workspace safety, and multi-agent handoff.
> Read this layer **before any work**, then the `frontend/` (WinUI UI) or
> `backend/` (C# services, workers, file operations) layer for the code you touch.

Product name: **OrielFolder** (user-facing spelling in some docs: *Orielfolder*).
This repository is a GPL-3.0 fork of the upstream **SPAN Finder** (`Span`) WinUI 3
file manager. `Span` is a **legacy name**, never the current application name.

---

## Guidelines Index

| Guide | Description |
|-------|-------------|
| [Rewrite Target Architecture](./rewrite-target-architecture.md) | **Rewrite (`rewrite/v2`)**: chosen stack and prototype-verified rules — startup order, GPU, enumeration/sort, rendering, icons, thumbnails, budgets |
| [Rust Layer](../rust/index.md) | **Rewrite (`rewrite/v2`)**: coding spec for all new Rust code — crate boundaries, unsafe/COM, threading, errors, logging/perf, identity/data, testing (replaces `frontend/` + `backend/` for new code) |
| [Architecture](./architecture.md) | Projects, processes, identities, data flow of the **legacy** WinUI app (`legacy/v1/`) |
| [Directory Structure](./directory-structure.md) | Current repository and source layout |
| [Rename & Migration Status](./rename-migration-status.md) | Span → OrielFolder rename: done / in progress / intentionally kept |
| [Build, Test & Verification](./build-test-verification.md) | Real build commands, test suites, what counts as verified |
| [Git Workspace Safety](./git-workspace-safety.md) | Non-negotiable rules for the shared, heavily-modified working tree |
| [Multi-Agent Handoff](./multi-agent-handoff.md) | Codex / Claude Code / Antigravity start + end-of-session protocol |
| [Dev-only by default](./dev-release-boundary.md) | **User rule:** all changes stay Dev unless the user says "放进正式版本" or "输出exe" |
| [Standards](./standards/index.md) | **v2 single source for standards (2026-12-18)**: performance budgets, testing rules (check.ps1, scope, flaky tests, test folder `D:\project\Orielfolder\oriel-tests`, paired perf, manual baseline), agent workflow |
| [Testing Summary](./testing-summary.md) | M0–M10 and 2.0.0 / 2.0.1: test layers, tools, results per milestone, flaky list, deferred tests, where evidence lives |
| [v2 Release Process](./release-process.md) | v2 (Rust) release steps: version → check → release build → Inno → user signs → update.json → GitHub Releases → verify → rollback; `RELEASE_SIGNER_FINGERPRINTS` |

---

## Pre-Development Checklist (every agent, every session)

- [ ] Read `AGENTS.md` (via `CLAUDE.md` for Claude Code) and this index.
- [ ] Read the [shared bug register](../../bugs.md) change log and summary. After each fix, record its cause, solution, verification and GitHub Release draft in the same entry.
- [ ] Follow [Multi-Agent Handoff → Start](./multi-agent-handoff.md#start-of-session-protocol):
      read the active task's `handoff.md`, the latest journal session, and Git state.
- [ ] Confirm the previous writer has stopped (single-writer rule).
- [ ] Read [Dev-only by default](./dev-release-boundary.md): no release identity, packaging, EXE/installer
      output, signing or `main` changes unless the user's current message explicitly asks for it.
- [ ] Read [Git Workspace Safety](./git-workspace-safety.md). No reset/clean/restore/stash/commit
      without explicit user approval.
- [ ] Check [Rename & Migration Status](./rename-migration-status.md) before touching any
      `Span*` identifier — many are intentionally kept for compatibility.
- [ ] Discover the real files from the working tree, not from `HEAD` (HEAD still has `src/Span/`).
- [ ] Read [Standards](./standards/index.md) before testing, measuring or briefing a code agent.

## Quality Check (before ending a session)

- [ ] `git status --porcelain=v1 -uall` compared to the start-of-session snapshot; only
      files belonging to this task changed.
- [ ] Only actually executed builds/tests are reported, with exact commands and results.
- [ ] Active task `handoff.md` updated; journal session recorded (no auto-commit).
- [ ] Anything needing user approval is listed explicitly.

---

**Language**: Spec files are written in English (Trellis convention). Agents respond to
the user in the user's language (usually Chinese).
