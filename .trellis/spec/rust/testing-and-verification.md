# Testing & Verification

> Test layers: `docs/development-plan.md` §4.1; regression baseline §4.4; strategy ADR-018. The ~78 legacy
> PowerShell tests extract C# source and **cannot** be reused for the Rust code.

## The one command: `tools/check.ps1`

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\check.ps1
```

Runs, stopping at the first failure (Windows PowerShell 5.1, `$LASTEXITCODE` checked after each step):

1. `cargo fmt --all --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`
4. `cargo check -p oriel-app --features release` (compiles the release identity; produces no exe)

Prints `All workspace checks passed.` on success. Must be green before a step is handed back for review.

- **0 warnings** — rustc and clippy (`clippy::all` is `warn` in the workspace, `-D warnings` makes it fail). Do not
  silence with `#[allow(...)]` unless the lint is wrong for that line; then allow it on the smallest item with a
  comment saying why.
- Build the Dev exe with `powershell -NoProfile -File tools\build-dev.ps1` (checks the MSVC host, runs
  `cargo build --release --locked -p oriel-app`, prints exe path and size). Run it with
  `tools\run-dev.ps1 <args>` (forwards args, returns the exe's exit code). Both locate the target dir via
  `cargo metadata`.
- Long builds (fat LTO) can exceed two minutes: run them in the background.

## Unit tests — all pure logic

Everything that does not need a window is a unit test (`#[cfg(test)] mod tests` in the module, or
`crates/<crate>/tests/*.rs`). Existing coverage in `oriel-core` (`crates/oriel-core/tests/core.rs`):
identity table, lazy identity-scoped paths, retention policy (7 days, newest 50, deterministic ties, live file kept
after the clock moves back), UTC `log_filename` incl. leap days, CLI parsing (all options, unknown flags, missing
values, extra folder, non-Unicode paths), JSON escaping in `event_line`, buffered log/perf flushing.

Required for new code: sort-key ordering, path parsing, layout / hit-test / focus order, chord parsing, settings
round-trip and migration, conflict naming, generation/staleness logic. Keep such logic in safe, pure functions so it
is testable without COM or an HWND.

- Tests never touch the user's real data: use `AppPaths::from_local_app_data(tmp)` or set `LOCALAPPDATA` for a child
  process; temp dirs from `CARGO_TARGET_TMPDIR` (inside the build dir) or under `D:\codex\`.
- Integration tests may launch the real exe (`env!("CARGO_BIN_EXE_OrielFolderDev")`, see
  `crates/oriel-app/tests/startup.rs`): check exit code, that `--out` produced valid JSON lines with the expected
  events, and that a log file was written and flushed.

## Performance runs

- Use the exe's own instrumentation: `OrielFolderDev.exe --out <file.jsonl> --exit-after-first-frame` (start-up) or
  `--exit-after-ms N` (exit timing), via `tools\run-dev.ps1`. Event names and budgets:
  [Logging & Perf](./logging-and-perf.md).
- Start-up: **5 runs, report the median** (and min/max) of `first_frame.t_ms`; budget ≤ 150 ms.
- Exit: `process_exit − close_requested` ≤ 200 ms and process exit code 0.
- Launch from a shell is slower if the exe were console-subsystem (100–550 ms console allocation measured in M1.1);
  `oriel-app` is GUI subsystem — keep it that way and measure the GUI exe.
- Never benchmark the user's installed release OrielFolder (single instance; would open tabs in their session).
- Output files (jsonl, screenshots, samples) go under `D:\codex\`, never drive C, never into the repo.
- Screenshots of the app only with `PrintWindow` on its own HWND (`D:\codex\fastlist-bench\capture.ps1`), never
  screen-region capture.

## Manual regression baseline (§4.4 — rerun at the end of every milestone)

Agents cannot verify these reliably (round-1 M0 probes reported Snap Layouts and Shift+F10 working while both were
broken; Codex's sandbox cannot read the cursor; moving the user's cursor is not allowed unasked). List the affected
items for the user and record their result.

| # | Do | Expect |
|---|---|---|
| 1 | Hover maximize 1–2 s | Win11 Snap Layouts flyout; close button hover red |
| 2 | Right-click empty title bar | System menu (restore / minimize / close) |
| 3 | Drag the window 20 s (drag sampler) | Moves/s ≥ Explorer, 0 freezes |
| 4 | Drag between 150 % and 200 % monitors | Sharp, correct size, no flicker |
| 5 | Microsoft Pinyin in F2 rename / Ctrl+L | Candidate window next to the box; Esc clears composition |
| 6 | Right-click file, Shift+F10, Menu key | Native menu exactly once, submenu icons, commands work |
| 7 | Drag-drop and copy-paste with Explorer both ways | Drag image; plain drop = copy; source files kept |
| 8 | Device loss (Dev-only Ctrl+F9 injection) | Recovers, never black |
| 9 | Click close | Window gone at once, exit ≤ 200 ms, code 0 |
| 10 | Cold start × 5 | First frame ≤ 150 ms |

M1 exit needs items 1–4 and 9 (user, manual), 8 via Ctrl+F9, 10 via perf runs.

## Reporting

- Report **only what actually ran**: exact command, exit code / summary line, measured numbers. "Should pass",
  "not run because…", and "manual items pending the user" are stated as such.
- A failing test or a missed budget is reported with its output, not rounded away.
- Agent-run checks never replace the user's manual baseline; mark those items "pending user".

## M6 Dev hooks and switches (Dev identity only, rejected in release)

`--test-hook "ops=…"` groups: `preview:*` (toggle, header, drag, width, wheel, zoom, pan, scroll, hscroll, key,
select-all, hash-copy, play / pause / seek-to / player-state, wait, state), `ql:*` (open, close, toggle, next, prev, key,
act, delete, rotate, play / pause / seek-to, ocr-select-all, ocr-copy, ocr-no-language, wait, state), `pdf:*` (page,
zoom, select), `pdfhost:*` (state, kill), `office:delay:<ms>`, `officehost:state`, `theme:<light|dark>`. Switches:
`ORIEL_DEV_PREVIEW=0|1`, `--hold-bench <folder>`, `--bench-play <file>`, `--scroll-bench` (runs hook ops during warm-up
since `b99cbad`). Smoke helper scripts live under `D:\codex\m6-smoke6*\` (not in the repo).

Within a milestone nothing already tested is re-tested; each step verifies what it changes, and the last step re-runs
everything once — **except cold start, which is re-measured whenever a dependency or large module is added**
(see `logging-and-perf.md` → Startup rule).
