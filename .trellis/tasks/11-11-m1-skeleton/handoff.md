# Handoff — 11-11-m1-skeleton

## Current State

- Status: M1.1 accepted; M1.2 done (automated checks + perf verified, user manual baseline 1–4, 8, 9
  passed 2026-11-11); M1 remains in progress (M1.3/M1.4 next, started from the hub session).
- Roles: Claude Code plans and reviews; Codex writes all code (`/codex:rescue`); user does manual UI checks.
- Worktree: `D:\project\Orielfolder\oriel-v2` (branch `rewrite/v2`, HEAD fb78d5b at task start, clean).
  `AGENTS.md` / `CLAUDE.md` are hard links to the main checkout's copies (git-ignored).
- Build output: `<worktree>\build\oriel-target` (`.cargo/config.toml` `target-dir = "build/oriel-target"`
  since M1.2; see prd.md decision table).
- Toolchain: `stable-x86_64-pc-windows-msvc` (rustfmt + clippy installed). Machine default is still GNU, so
  the repo pins MSVC via `rust-toolchain.toml`.
- Nothing committed for this task. Commits need the user's explicit approval.

### M1.1 implementation and verification (Codex, 2026-11-11)

- Created root Cargo.toml/Cargo.lock, rust-toolchain.toml, .cargo/config.toml; appended only
  /target/ and /build/ to .gitignore. Nine crate manifests inherit edition 2021 and workspace lints.
  Unimplemented layer libraries and the thumbhost binary remain empty. Only app -> core is wired
  until other layers contain code; core has no window/UI API dependency.
- Core implements the Dev/release identity table, lazy identity-scoped paths, buffered UTC-named
  logs, seven-day/50-file retention, process-creation timing and JSON escaping, and native-path CLI.
  Logger exposes info/warn/error/flush; no new third-party dependency beyond pinned windows-rs.
- Cargo's bin name remains OrielFolderDev for both feature configurations. The release identity's
  exe_name is OrielFolder.exe; later authorized release tooling must rename the built artifact.
  Only cargo check validates the release feature; no release-identity executable was built or run.
- App parses options, writes process_start at t_ms=0 and main_entered captured before CLI/log work,
  flushes diagnostics, waits for --exit-after-ms, and exits successfully. With
  --exit-after-first-frame it exits immediately because M1.1 has no window. No M1.2+ work included.
- Source files: crates/oriel-core/src/{lib,identity,paths,log,perf,cli}.rs and tests/core.rs;
  crates/oriel-app/src/main.rs and tests/startup.rs; seven placeholder crate manifests/sources;
  tools/{build-dev,run-dev,check}.ps1. Task metadata was started with task.py; PRD is untouched.
- rustc -vV inside the repo: Rust 1.99.1, host x86_64-pc-windows-msvc. Full-name channel works.
- cargo generate-lockfile initially failed connecting to index.crates.io. Repeated with --offline
  after copying only the existing registry index/cache read-only into build/cargo-home: succeeded.
- cargo test -p oriel-core --locked --offline: observed nine unimplemented-behavior failures before
  implementation; app startup tests also observed three failures against the empty executable.
  A clock-rollback rotation regression was observed failing and then passing after its fix.
- powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File ./tools/check.ps1: exit 0;
  fmt clean, clippy --workspace --all-targets -- -D warnings clean, cargo test --workspace passes
  15 tests (12 core + 3 app), cargo check -p oriel-app --features release passes. No Rust warnings.
- powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File ./tools/build-dev.ps1: exit 0;
  cargo build --release --locked -p oriel-app succeeds; Dev exe 223744 bytes, PDB 1265664 bytes.
  Artifact: D:\project\Orielfolder\oriel-v2\build\oriel-target\release\OrielFolderDev.exe.
- Same build script with --features release: refused before invoking Cargo, exit 1 (expected).
- Configured D:\project\Orielfolder\build directory creation is denied by the sandbox. The requested
  --out D:/project/Orielfolder/build/m1-smoke.jsonl consequently exits 1 (path not found).
  Repository config still contains the requested external target-dir. Verification-only env:
  CARGO_TARGET_DIR=<worktree>\build\oriel-target; CARGO_HOME=<worktree>\build\cargo-home;
  TEMP/TMP=<worktree>\build\tmp; CARGO_NET_OFFLINE=true. No files written to C or D:\codex.
- Successful smoke: Dev exe --out <worktree>/build/m1-smoke.jsonl --exit-after-ms 0 -> exit 0;
  both lines parsed with ConvertFrom-Json:
  {"event":"process_start","t_ms":0.000}
  {"event":"main_entered","t_ms":11.102}
- Real LOCALAPPDATA is on C and was not written, per this dispatch's prohibition. A process-local
  override LOCALAPPDATA=<worktree>\build\m1-localappdata verified log creation/flush at
  D:\project\Orielfolder\oriel-v2\build\m1-localappdata\OrielFolderDev\logs\20261111-070836-72884.log.
  This proves the override path, not a smoke run against the real user data directory.
- powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File ./tools/run-dev.ps1
  --out ./build/m1-run-smoke.jsonl --exit-after-ms 0 -> exit 0, valid startup JSON lines.
- Windows PowerShell version 5.1.26100.9711; direct .ps1 execution is restricted. RemoteSigned
  applies only to the child verification process; no persistent execution-policy change made.
- Git at start: only this pre-existing task directory untracked, index clean. Final changes are
  M1.1 sources/config/scripts, .gitignore append, task handoff/status, and the session journal/index.
  No add/commit/stash/reset, no legacy/main-checkout writes, and no task writers left running.
- Next step: Claude Code reviews M1.1, then dispatches M1.2. Full M1 acceptance remains pending.

### M1.2 window shell + render (Codex code, Claude Code review/verification, 2026-11-11)

- How it ran: Codex wrote all code. Its first two dispatches died early (foreground companion killed by the
  Bash timeout); the third (background job, thread 01a1c994) wrote everything, then its turn was
  interrupted after ~29 min during verification, before it updated this file. Claude Code reviewed the
  code, ran check/build/perf itself and wrote this section.
- Files: `.cargo/config.toml` (target-dir); `crates/oriel-app/{Cargo.toml,build.rs,app.manifest,src/main.rs,
  tests/startup.rs}`; `crates/oriel-core/src/{cli.rs (--mica),log.rs (retention split out of open)}`,
  `tests/core.rs`; `crates/oriel-render/{Cargo.toml,src/lib.rs}`; `crates/oriel-ui/{Cargo.toml,src/lib.rs,
  src/geometry.rs,src/window.rs,tests/geometry.rs}`; `tools/perf/startup.ps1`.
- A (fixes): windows subsystem in all profiles; CLI errors → log + `cli_error` perf event + exit code 2;
  startup errors → `OutputDebugStringW` (Dev only) + exit 1. Manifest (PMv2 + `true/pm`, ComCtl v6,
  UTF-8 code page, Win10/11 supportedOS, asInvoker) embedded via `build.rs` `/MANIFEST:EMBED
  /MANIFESTINPUT:` (string `PerMonitorV2` found in the exe). Effective awareness logged
  (`DPI_AWARENESS(2); per_monitor_v2=true`). Log retention runs on a `log-retention` thread started
  after the software first frame, never joined.
- B (render, `oriel-render`): `Gfx::new_soft` = D2D DC render target (software) + DWrite factory + one
  text format; placeholder drawn as a glyph run from a one-face collection built from
  `%WINDIR%\Fonts\segoeui.ttf` (avoids system-collection enumeration on the first frame; falls back
  to the system collection). `spawn_gpu_init` (thread `gpu-init`) starts only after the first frame:
  adapter = the one whose DXGI output owns the window's monitor, otherwise WARP (never the default
  hardware adapter). Flip chain FLIP_DISCARD, 2 buffers, `SetMaximumFrameLatency(1)`, no waitable
  object (m0 had none). `recover()` = release all → hardware on monitor adapter → WARP → software,
  one attempt; `recovery_pending` latch stops redraw loops. `Resources::release` order: ClearState/
  Flush → SetTarget(None) → brush → DC → soft target → swap chain → D2D device → D3D device; then
  `Gfx::release` drops text/DWrite/D2D factories. Ctrl+F9 makes the next Present return
  `DXGI_ERROR_DEVICE_REMOVED` (`#[cfg(not(feature = "release"))]`).
- B (window, `oriel-ui::window` + `geometry`): class from `identity::CURRENT.window_class`;
  WM_NCCALCSIZE keeps top (inset by border when maximized); SWP_FRAMECHANGED after create;
  borrow-free WM_NCHITTEST (DefWindowProc for left/right/bottom, then pure `hit_test`);
  NC mouse move/leave forwarded to DefWindowProc; caption buttons drawn by us (close hover
  #C42B1C, white glyph); system menu on WM_NCRBUTTONUP / mouse WM_CONTEXTMENU over HTCAPTION with
  EnableMenuItem + TrackPopupMenu(TPM_RETURNCMD|TPM_RIGHTBUTTON) + PostMessageW(WM_SYSCOMMAND);
  WM_NCLBUTTONDBLCLK toggles maximize; WM_DPICHANGED uses the suggested rect; during size/move only a
  monitor-handle compare, adapter re-evaluation deferred to WM_EXITSIZEMOVE / posted WM_APP+4,
  WM_DISPLAYCHANGE forces a rebuild; `--mica` sets DWMWA_SYSTEMBACKDROP_TYPE=2. No
  DwmExtendFrameIntoClientArea / DwmDefWindowProc anywhere (grep 0).
- B (app): `main.rs` has no `unsafe`; `oriel_ui::window::run` owns OleInitialize → window → message
  loop → explicit state take + `Gfx::shutdown` on the UI thread → UnregisterClass → OleUninitialize
  (only if init succeeded) → `shutdown_done`. Startup: ShowWindow(SW_SHOWNOACTIVATE) (first paint
  happens synchronously inside it, so `window_shown` is logged after `first_frame`) → GPU worker +
  retention worker → SetForegroundWindow/SetFocus.
- Dependency decision: app → ui, render, core; **ui → render**. The window shell owns the `Gfx`
  (paint, resize, device-loss and monitor/adapter handling all sit in the wndproc), so app stays free
  of Win32/COM and `unsafe`. render does not depend on ui. Revisit in M1.3 if the element tree wants a
  render-agnostic paint list.
- Perf events: process_start, main_entered, window_created, d2d_factory_ready, software_target_ready,
  dwrite_factory_ready, software_ready, first_frame, window_shown, gpu_ready{adapter},
  first_gpu_frame, close_requested, shutdown_done (+ device_lost / device_recovery /
  inject_device_removed / gpu_unavailable / cli_error).
- Verification (Claude Code, own runs, MSVC):
  - `powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File .\tools\check.ps1` → exit 0: fmt
    clean, clippy `--workspace --all-targets -D warnings` clean, 21 tests pass (core 13, app startup 3,
    render 2 [software→WARP→resize→injected loss→recover on one HWND; Segoe UI glyphs], ui geometry 3),
    `cargo check -p oriel-app --features release` OK. Note: the render test and the app startup tests
    open real windows briefly (no activation).
  - `tools\build-dev.ps1` → exit 0; `OrielFolderDev.exe` 319488 bytes, PDB 1839104 bytes.
  - `tools\perf\startup.ps1 -Count 5` → exit 0 (evidence `build\perf\startup-20261111-163022-283-181264`):
    first_frame 123.8 / 117.1 / 90.2 / 116.3 / 79.5 ms, **median 116.3 ms** (budget ≤150);
    gpu_ready median 391.6 ms (RTX 4060 Laptop GPU); shutdown_done median 475.2 ms;
    close→process exit 80.5 / 70.6 / 95.9 / 60.9 / 71.0 ms, **median 71.0 ms** (budget ≤200);
    exit code 0 on all 5.
- Deviations from the brief: (1) `--exit-after-first-frame` posts WM_CLOSE after `first_gpu_frame` (or a
  GPU failure), as in m0, so one run measures first_frame, gpu_ready and shutdown. (2) Placeholder text
  via glyph run + one-face font collection (first-frame cost), not a text layout. (3) PRD event
  `process_exit` is measured by the script (OS process exit time) instead of in-process.
  (4) `startup.ps1` sets `LOCALAPPDATA=<worktree>\build\m1-localappdata` for its runs, so perf logs do
  not go to the real Dev data dir. (5) Codex did not finish its own verification/handoff (see above).
- Not verified (needs the user, by hand): regression baseline 1–4, 8, 9 — Snap Layouts flyout on the max
  button + red close hover, caption right-click system menu, drag smoothness, 150%↔200% DPI move,
  Ctrl+F9 device loss → recovery, close exits within 200 ms with code 0 in an interactive session.
  Physical cross-GPU move and real TDR remain unverifiable on this machine (as in M0).
- Review notes (non-blocking): messages re-entering the wndproc while `APP` is borrowed (e.g. during
  swap-chain creation) are dropped by `try_borrow_mut`, same as m0; WM_NCLBUTTONUP on the max button
  toggles even without a matching press (m0 behaviour, needed when the Snap flyout ate the down).

## Step status

| Step | Owner | Status |
|---|---|---|
| M1.1 workspace skeleton | Codex | implemented + verified; awaiting planner review |
| M1.2 window shell + render | Codex | done: check/build/perf verified, planner-reviewed, user manual baseline 1–4, 8, 9 passed (2026-11-11) |
| M1.3 minimal UI layer | Codex | pending |
| M1.4 identity, crash, settings | Codex | pending |
| M1.5 Rust spec layer | Claude Code | pending |
| Acceptance | user + Claude Code | pending |

## Checkpoint Log

- 2026-11-11 Claude Code (session m1-2-window-render): M1.2 done by Codex (third dispatch, background
  job; turn interrupted at ~29 min during verification). Reviewed render/window/app/geometry/perf
  script — no blocking issues. Own runs: check.ps1 exit 0 (21 tests, 0 warnings), build-dev exit 0
  (exe 319488 B), startup.ps1 ×5: first_frame median 116.3 ms, close→exit median 71.0 ms, all exit 0,
  adapter RTX 4060. Manual baseline 1–4, 8, 9 pending (user). Nothing committed.
- 2026-11-11 User (via m1-2-window-render): ran the Dev exe interactively (PID 98584, real Dev data dir,
  log shows PMv2 + clean `shutdown`) and confirmed all manual checks pass: Snap Layouts flyout + red
  close hover, caption right-click system menu, drag/double-click, 150%↔200% DPI move, Ctrl+F9
  device loss recovery, prompt close. M1.2 accepted pending commit approval.
- 2026-11-11 Claude Code (hub): reviewed M1.1 — accepted. Own run: check.ps1 green (15 tests); Dev exe
  5 runs exit 0; real `%LOCALAPPDATA%\OrielFolderDev\Logs` already holds legacy `Span_Debug_*.log`, new
  logs land beside them and retention ignores them (pattern filter). Found: console subsystem costs
  110–550 ms before `main` when launched via Start-Process (≈10 ms pipe-attached) → M1.2 switches to the
  windows subsystem + embedded manifest. Target dir moved into the worktree (`build/oriel-target`).
  User asked (2026-11-11) to run each sub-step in its own session with this one as the hub: M1.2 →
  session `m1-2-window-render` (brief `m1.2-brief.md`), M1.5 → session `m1-5-rust-spec` (only
  `.trellis/spec/rust/**` + three index files). M1.3 and M1.4 start after M1.2, one at a time.
- 2026-11-11 Claude Code: created task, wrote prd.md (decisions: windows-rs =0.58.0, target dir under
  `D:\project\Orielfolder\build`, `release` feature default-off, frame in `oriel-ui::window`, UIA out of M1).
- 2026-11-11 Codex: created the nine-crate workspace, MSVC host pin, core modules, app startup,
  Dev scripts and Cargo.lock. Core logic tests observed failing before implementation; initial
  11 core tests and 3 process tests passed; check.ps1 passed on Windows PowerShell 5.1.
  Additional rotation test reproduced a 51-launch-log overflow after wall-clock rollback; fixed by
  reserving the active log's slot before retaining the newest 49 historical logs.
  Sandbox denies the configured external build directory; validation uses CARGO_TARGET_DIR under
  this worktree's ignored build directory. crates.io is unreachable; lock generated offline from
  registry cache copied read-only from C to this worktree's build/cargo-home. No writes to C or D:\codex.
- 2026-11-11 Codex: final check.ps1 passed 15 tests without Rust warnings; Dev optimized build
  succeeded (223744-byte exe plus separate PDB). Dev build rejects release feature; direct smoke
  and run-dev smoke exit 0 with valid JSONL using D-drive overrides. External build/smoke path
  and real C-drive LOCALAPPDATA verification remain unavailable under this dispatch's constraints.
