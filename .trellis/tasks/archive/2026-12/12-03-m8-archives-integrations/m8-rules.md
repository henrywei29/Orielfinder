# M8 hard rules — part of every `m8.N-brief.md` (binding, read before anything else)

These rules come from the user (via the rewrite hub, 2026-12-03) and apply to **every M8 step, whichever agent runs it**
(Claude child session or Antigravity). If a brief and these rules disagree, these rules win; if the user's latest
message disagrees with both, the user wins — say so in the notes.

## Code author

- **Codex writes all code.** Claude sessions: `/codex:rescue` (Agent `codex:codex-rescue`). Antigravity sessions: the
  Codex CLI with the same account / model rules below. The step session only plans the round, briefs Codex, accepts on
  Codex's report, runs the checks, smoke and perf, and writes the notes. Only when **both** Codex accounts are out of
  quota may the session write code itself — and it says so in the notes and the report.
- **Codex account and model**: `CODEX_HOME=%USERPROFILE%\.codex-agents`. Work account first — before dispatching run
  `powershell -NoProfile -ExecutionPolicy Bypass -File %USERPROFILE%\.codex-agents\Switch-CodexAccount.ps1 use work`.
  On "usage limit" / "out of credits": `... Switch-CodexAccount.ps1 use personal -RestartBrokers` (only when no other
  Codex task is running anywhere), then dispatch again. **Model (user, 2026-12-03, latest: "接下来的codex不要用fast，6.1sol
  max就好")**: dispatch with `--model gpt-6.1-sol --effort max`, **no fast / priority tier**
  (`%USERPROFILE%\.codex-agents\config.toml` now has `model = "gpt-6.1-sol"`, `model_reasoning_effort = "max"`,
  `service_tier = "default"`; backup `config.toml.backup-20261203-nofast`). **Effort flag (found in M8.8):** the
  codex-companion accepts only `--effort none…xhigh` and rejects `max` → dispatch **without `--effort`**; the config's
  `model_reasoning_effort = "max"` then applies. If a resident Codex broker still runs the old settings, restart it with
  `Switch-CodexAccount.ps1 use <current account> -RestartBrokers` — only when no Codex task is running anywhere.
  Never touch the user's own `~/.codex`.
- **Write probe first**: before the first real round, a tiny Codex round that creates and deletes one file in the
  worktree. If the sandbox refuses (os error 5 / access denied): **stop and ask the user** — never change the sandbox,
  ACLs or `CODEX_HOME` config yourself.
- **Dispatching**: give Codex only this round's goal, the relevant paths, constraints, acceptance conditions and open
  questions. No history, no full diffs, no success logs. Accept on Codex's report; re-check only when evidence is
  missing, results contradict each other, code or environment changed, or a high-risk boundary is involved
  (threads / exit / data writes / registry / credentials / network). When the acceptance conditions hold, stop — no
  extra scans, full re-runs, repeated reviews, baselines or gates.

## Tests and measurements

- Each step verifies **only what it changes**: one green `tools/check.ps1` (0 warnings) is enough; perf only for the
  metrics the step can affect. Nothing already tested in M8 is re-tested; every full re-run happens once in M8.11.
  Exception: cold start is re-measured whenever a dependency or a large module is added (startup rule,
  `.trellis/spec/rust/logging-and-perf.md`).
- UI smoke and perf numbers are taken by the step session on the **normal desktop** (not inside the Codex sandbox).
- **Every automatically launched app process** sets an isolated `LOCALAPPDATA`, a private `ORIEL_INSTANCE_SCOPE` and
  `ORIEL_INDEX_ROOTS` pointing at a small temp folder (or the run's own test tree). Without `ORIEL_INDEX_ROOTS` the Dev
  build indexes the whole disk in the background and slows every parallel test.
- Known flake: `oriel-shell/tests/thumbs.rs::idle_shutdown_under_shared_app_budget` (PR-M7-1). Rerun once on a quiet
  desktop and record it; do not "fix" it inside a feature step.
- Use separate target dirs per step (`CARGO_TARGET_DIR=build\m8N-target`) and **delete them at the end of the step**
  (keep only what the hub needs for the manual check, say which). Delete your own large test data too (the user freed
  ~400 GB of old build caches on 2026-12-01).

## Problem classes

- Bugs or budget misses that do **not** touch the foundation → record as `PR-M8-n` candidates in your notes (the hub
  adds them to the prd's "正式版后 bug" table); do not fix them in the step.
- Foundation / framework problems (threads, exit, render path, data model, crate boundaries, APIs other steps build on,
  data loss, credential leaks, registry side effects) → fix in the step, or stop and report if large.
- Optimisations of finished features → "after-main" candidates in your notes (the hub stages them into
  `docs/after-main-checklist.md`). Ideas for features not built yet → "未来方向" candidates for the dev plan. An
  optimisation that needs a foundation change: ask the user first.

## Commits

- **No commit, no push without the user's explicit approval.** Approving Codex work is not approving a commit. The
  step session never commits on its own; it reports and waits (the hub or the step commits after the user says so).
- Chinese commit message ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Stage only this
  step's files by explicit path. **Never stage `crates/oriel-shell/tests/thumbs.rs`** (line-ending-only change).

## Dev only, system boundaries

- Dev build only (`tools/build-dev.ps1`, no arguments) unless the user says "放进正式版本" or "输出exe". Never touch the
  installed release OrielFolder, credentials of the user, signing material.
- The Dev build must **never take over system file associations or really become the default file manager** (spec 14):
  no writes to `HKCU\Software\Classes\{Folder,Directory,Drive}\shell\open`, no `regedit`, no `runas`, no HKLM writes,
  no restarting Explorer. Registry tests use a private test key under `HKCU\Software\OrielFolderDevTest\<run-id>` and
  delete it afterwards. Reading HKLM / HKCU (e.g. SyncRootManager, Lxss) is fine.
- Never run `legacy/v1/start-dev.ps1`. `legacy/` is read-only (no builds inside it — copy sources out to `D:\codex\m8-*`
  if something must be built).

## Files and data

- Test files only under `D:\codex\m8-*` or the worktree's `build\`. `D:\project\09` and
  `D:\project\Orielfolder\测试文件夹` are read-only. Never empty the system Recycle Bin; only handle items you put there.
- Never read, write or clean the legacy `action_log.json`, `ThumbCache\`, `Logs\Span_Debug_*` in
  `%LOCALAPPDATA%\OrielFolderDev`, nor the user's own Dev settings.
- The main checkout `D:\project\Orielfolder\Orielfolder` is **read-only** (the worktree's `docs\` is a junction to it).
  Doc changes go to `D:\codex\<name>-staging\` with an install script that checks hashes and backs up first; the user
  runs it.

## External services and credentials

- FTP / FTPS / SFTP / network-share tests use only **local test servers started by the step itself on 127.0.0.1**
  (approved option in prd decision 6) or a test address the user gives explicitly. Never connect to any server the
  user did not name.
- Never put the user's accounts, passwords or real servers into code, logs, notes or tests. Test accounts are
  generated per run, live only under `D:\codex\m8-*`, and are deleted with the servers at the end of the step.
- Logs never contain passwords, key passphrases or full credential blobs (spec 10 §2.8; check your log lines).

## UI

- Never move the user's mouse or send real input. Drive the app with its Dev hooks / posted messages.
- Screenshots only with `PrintWindow` of the Dev window (`D:\codex\fastlist-bench\capture.ps1` pattern).

## Single writer

- One writer per worktree at a time. While a step session writes, the hub does not touch the worktree; the next step
  in the same worktree starts only after the previous one is committed. Parallel tracks (prd §Steps) run only in
  **separate worktrees** created by the hub with the user's approval.

## Virtual-location rule (from the hub's review of M8.1, binding for M8.2+)

- Pane / history / session storage stays `PathBuf` carrying the canonical identity string (M8.1 design). Therefore
  **every new local-I/O call site must classify its path with `oriel_core::location::VirtualLocation::from_path` (or
  take a typed location), and every write path must call `oriel_fs::route::write_gate`.** `\\server` roots are real UNC
  strings: never hand them to Win32 file APIs on the UI thread.

## Reporting

- All reports to the user in **short Chinese**. The notes file (`m8.N-notes.md`) may be English; the manual check
  list for the user is Chinese.
- End of step: `m8.N-notes.md` (results with commands / exit codes / numbers, deviations, PR-M8 candidates,
  after-main / 未来方向 candidates, spec follow-ups for the hub, files changed) + `D:\codex\m8-manualN\demo.cmd` (Dev
  build with its own scope / data / index roots and a sample tree) + Chinese manual steps (what to do, what to see).

## Overnight run (user, 2026-12-03 evening — overrides the sections above where they disagree)

User's words: "让接下来的选项自行选择最优选项，如果真是底层需要确定就先暂停等明天我睡醒再确定，做其他项。当前做完了就接着8.6和8.7往后做.
额度用完了等恢复自动开始，codex work用完自动切personal，personal用完自动切work，做完先不提交我明天起来再验收提交，出一个子项来专门检测这些让他不要停".

- **Order**: M8.5 (running) → M8.6 → M8.7 → M8.9 → M8.10, one step at a time (single writer still holds). **Stop before
  M8.11** — the acceptance runs after the user has checked and committed.
- **Decisions**: pick the best option yourself and record it in the notes under "自选决定" (options, choice, reason, cost
  to reverse). Only a real **foundation** question (threads, exit, render path, data model, crate boundaries, APIs other
  steps build on, credential storage, a heavy dependency that costs start-up) waits for the user: write it to
  `night-decisions.md` in this task folder (question, options, your recommendation, what is blocked), skip that item,
  and go on with the rest of the step or with the next step that does not depend on it.
- **No commits tonight.** Steps stack uncommitted in the worktree (this replaces "next step only after the previous one
  is committed"). At the end of every step save a snapshot so the user can check and commit step by step tomorrow:
  `D:\codex\m8-night\m8.N.patch` = `git diff --binary HEAD -- . ":(exclude)crates/oriel-shell/tests/thumbs.rs" ":(exclude).trellis"`
  (cumulative since `5d49dbb`), `D:\codex\m8-night\m8.N-untracked.txt` = `git ls-files --others --exclude-standard`
  without `.trellis/`, and the notes list exactly the files this step changed. Never `git add`, commit, stash or reset.
- **Codex quota**: Work out of credits → `Switch-CodexAccount.ps1 use personal -RestartBrokers`; personal out →
  `use work -RestartBrokers` (only while no other Codex task runs — steps are sequential, so normally fine). **Both out
  → wait, do not write the code yourself**: read the reset time from the message ("try again at …"), wait with a
  background command (`run_in_background`, e.g. `Start-Sleep` until reset + 5 min), then switch to the account that reset
  and resume the same Codex thread. Small edits needed only to finish verification (≤ ~10 lines) are allowed and noted.
  Dispatch without `--effort` (config `max` applies), no fast tier.
- **Manual checks** are prepared as usual (`D:\codex\m8-manualN\`) and done by the user tomorrow.
- **Watchdog**: the session "M8 夜间守护" keeps the run going (nudges stalled step sessions, starts the next step, syncs
  Trellis, writes `D:\codex\m8-night\早上看这里.md`). Step sessions report to it; if it asks "continue", continue.
