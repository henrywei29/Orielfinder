# Testing & Verification

> Test layers: `docs/development-plan.md` §4.1; regression baseline §4.4; strategy ADR-018. The ~78 legacy
> PowerShell tests extract C# source and **cannot** be reused for the Rust code.

## The one command: `tools/check.ps1`

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\check.ps1
```

Its six steps, the test-scope rule, flaky-failure handling, where test files go and isolation are in
[standards/testing-rules.md](../project/standards/testing-rules.md) (authoritative since 2026-12-18). Must be green
before a step is handed back for review.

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
  process; temp dirs from `CARGO_TARGET_TMPDIR` (inside the build dir) or under `D:\project\Orielfolder\oriel-tests\runs\`.
- Integration tests may launch the real exe (`env!("CARGO_BIN_EXE_OrielFolderDev")`, see
  `crates/oriel-app/tests/startup.rs`): check exit code, that `--out` produced valid JSON lines with the expected
  events, and that a log file was written and flushed.

## Performance runs

- Use the exe's own instrumentation: `OrielFolderDev.exe --out <file.jsonl> --exit-after-first-frame` (start-up) or
  `--exit-after-ms N` (exit timing), via `tools\run-dev.ps1`. Event names and budgets:
  [Logging & Perf](./logging-and-perf.md).
- Start-up: paired with the baseline, alternating (6 × 10 for cold start) — see [testing rules](../project/standards/testing-rules.md#配对性能测试); budget in [performance budgets](../project/standards/performance-budgets.md).
- Exit: `process_exit − close_requested` ≤ 200 ms and process exit code 0.
- Launch from a shell is slower if the exe were console-subsystem (100–550 ms console allocation measured in M1.1);
  `oriel-app` is GUI subsystem — keep it that way and measure the GUI exe.
- Never benchmark the user's installed release OrielFolder (single instance; would open tabs in their session).
- Output files (jsonl, screenshots, samples) go under `D:\project\Orielfolder\oriel-tests\runs\`, never drive C, never into the repo.
- Screenshots of the app only with `PrintWindow` on its own HWND (`D:\project\Orielfolder\oriel-tests\tools\capture\capture.ps1`), never
  screen-region capture.

## Manual regression baseline and reporting

Moved 2026-12-18 to [standards/testing-rules.md](../project/standards/testing-rules.md#手动回归基线) (10 items, rerun
at the end of every milestone; item 10 now uses the ≤ 200 ms / first-after-boot ≤ 1 s cold-start budget) and its
"汇报" section (report only what actually ran).

## M6 Dev hooks and switches (Dev identity only, rejected in release)

`--test-hook "ops=…"` groups: `preview:*` (toggle, header, drag, width, wheel, zoom, pan, scroll, hscroll, key,
select-all, hash-copy, play / pause / seek-to / player-state, wait, state), `ql:*` (open, close, toggle, next, prev, key,
act, delete, rotate, play / pause / seek-to, ocr-select-all, ocr-copy, ocr-no-language, wait, state), `pdf:*` (page,
zoom, select), `pdfhost:*` (state, kill), `office:delay:<ms>`, `officehost:state`, `theme:<light|dark>`. Switches:
`ORIEL_DEV_PREVIEW=0|1`, `--hold-bench <folder>`, `--bench-play <file>`, `--scroll-bench` (runs hook ops during warm-up
since `b99cbad`). The M6 smoke scripts originally lived under `D:\codex\m6-smoke6*\` (not in the repo).

## M7 Dev hooks and switches (Dev identity only, rejected in release)

- **Every automated app process sets `ORIEL_INDEX_ROOTS`** to a small temp folder (or the run's own bench tree) in
  addition to the isolated `LOCALAPPDATA` and private `ORIEL_INSTANCE_SCOPE`. Without it a Dev run starts the M7.9
  background index over the real fixed drives / user folders: parallel test processes then fight over disk I/O
  (M7.9 saw `single_instance` time out at 20 s) and the user's real folders get indexed into the test profile.
- `--test-hook "ops=…"` groups added in M7 (full verb lists in `m7.1-notes.md` … `m7.9-notes.md`):
  `key:<chord>` (global dispatch path incl. text-box protection; does not run an EDIT's own element keys),
  `focus:address|filter|content`, `edit:state`, `help:state`, `bindings:state`; `search:type:<text>`,
  `search:key:<Enter|Esc|Down|CtrlEnter>`, `search:click:<box|content|empty|sidebar|tab|preview|breadcrumb>`,
  `search:hover|leave|state`; `fav:{state,menu:<i>,home_state,home_menu:<i>,add:<path>,remove:<path>,reorder:<a>:<b>,
  tree:<0|1>,show:<0|1>,custom_icons:<0|1>,click:<i>,expand:<i>,child_click:<r>:<c>}`, `side:{help,hoverfav:<path>,
  dropfav:<path>}`; `tags:*` (state, header dots, context submenu `menu_check`, category view, section toggle);
  `shelf:{state,toggle,add,clear,pin,remove,move_here,copy_here,drop,drag_hover,enabled,anim,auto_collapse,
  pointer_enter,pointer_leave,pointer_outside_click,menu,click}`; `palette:{open,close,type:<text>,
  key:<Up|Down|Enter|Escape>,click:<idx>,click_card,click_outside,state}`; `index:{state,rebuild,save}`;
  `tab:button:<new|close:N|none>`, `tab:press:<new|close:N>`. Context-menu picks: set `menupick:<item>` **before**
  `menu:item=<name>` (the menu's modal loop blocks the ops timer).
- Quick Access in tests: pin / unpin only folders the test created under `D:\project\Orielfolder\oriel-tests\runs\cargo\m7-*`, with guarded
  cleanup, through the app's own hooks (`fav:add` / `fav:remove`) — PowerShell `Shell.Application` `InvokeVerb` on Quick
  Access hung for ~40 min twice in M7.10. Windows Search: read-only queries only.
- Test fixture temp dirs: name them `pid + nanos + a per-process atomic counter` and create them with `create_dir`
  (not `create_dir_all`) so two parallel tests in one binary never share a directory (PR-M7-5, fixed in `3d77c04`).
  Known remaining flake: `oriel-shell/tests/thumbs.rs::idle_shutdown_under_shared_app_budget` (45 ms shutdown assert
  under desktop load, PR-M7-1) — rerun once on a quiet desktop and record it; do not widen it inside a feature step.
- Generators / benches: `cargo run -p oriel-fs --example gen_search_tree -- <out> <n> [--sample]` (refuses output
  outside `D:\project\Orielfolder\oriel-tests\fixtures\` and `D:\project\Orielfolder\oriel-tests\runs\`); `cargo run --release -p oriel-search --example bench`; owner bench
  `cargo test --release -p oriel-ui --lib bench --offline -- --ignored --nocapture --test-threads=1`.

Test scope (only what a step changes; full re-run once in the milestone's last step; cold start re-measured whenever a
dependency or large module is added): [standards/testing-rules.md](../project/standards/testing-rules.md).
