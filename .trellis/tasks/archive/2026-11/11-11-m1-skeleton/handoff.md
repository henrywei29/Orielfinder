# Handoff — 11-11-m1-skeleton

## Current State

- Status: M1.1 accepted; M1.2 done (user manual baseline 1–4, 8, 9 passed 2026-11-11); M1.3 implemented
  (Codex) + planner-reviewed + check/build/perf verified 2026-11-11, user manual checks passed 2026-11-11, committed `0243d49`;
  M1.4 implemented (Codex) + planner-reviewed + check/build/perf/process tests verified 2026-11-11 (session
  `m1-4-identity-crash-settings`), committed `be3515d` at the user's request before the manual checks (user away);
  user manual checks passed 2026-11-12 (Listary deferred); **M1 accepted 2026-11-12** (hub: automated
  acceptance at be3515d + all manual checks). Next milestone: M2 (single-window browsing core), new task.
- Roles: Claude Code plans and reviews; Codex writes all code (`/codex:rescue`); user does manual UI checks.
- Worktree: `D:\project\Orielfolder\oriel-v2` (branch `rewrite/v2`, HEAD fb78d5b at task start, clean).
  `AGENTS.md` / `CLAUDE.md` are hard links to the main checkout's copies (git-ignored).
- Build output: `<worktree>\build\oriel-target` (`.cargo/config.toml` `target-dir = "build/oriel-target"`
  since M1.2; see prd.md decision table).
- Toolchain: `stable-x86_64-pc-windows-msvc` (rustfmt + clippy installed). Machine default is still GNU, so
  the repo pins MSVC via `rust-toolchain.toml`.
- Committed: `f84d236` (M1.1 + M1.2), `0243d49` (M1.3) and `be3515d` (M1.4), all user-approved, not pushed.
  M1.5 spec layer, the D3 decision and the acceptance record committed together by the hub (2026-11-12,
  user-approved). Commits need the user's explicit approval.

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

### M1.3 minimal UI layer (Codex code, Claude Code review/verification, 2026-11-11)

- How it ran: one Codex thread (`01a1c9c6-8414-7ad0-835a-8d8ccc7dde7f`), background jobs via the companion. Job 1
  stopped to ask for single-writer confirmation (planner confirmed: all linked sessions idle). Job 2 was killed by
  the planner on the user's request (PC shutdown) during verification; its stale "running" record had to be
  marked cancelled by hand in the companion state (`codex-companion cancel` fails under Git Bash: `taskkill /PID`
  gets path-mangled, and it aborts when the PID is already gone). Job 3 (`task-mwbywpbb-7x9cqy`,
  `--resume-last`) re-inspected the tree, finished, and reported. Prompt: `build\m13-codex-prompt.md`.
- Files: new `crates/oriel-ui/src/{tree,layout,input,command,theme,demo}.rs` (pure, no `unsafe`),
  `crates/oriel-ui/src/window/edit.rs`, `crates/oriel-ui/tests/ui.rs` (10 tests); modified
  `crates/oriel-ui/{Cargo.toml (+Win32_UI_Input_Ime, Controls, Shell),src/lib.rs,src/window.rs}`,
  `crates/oriel-render/src/lib.rs`, `crates/oriel-app/{Cargo.toml,build.rs,tests/startup.rs}`,
  `tools/perf/startup.ps1` (EditReadyMs column).
- Design: arena `Tree` with generational `ElementId {index,gen}` (slot reused with gen+1; exhausted slots retired);
  kinds Container/Button/Text/EditHost/Placeholder; visible/enabled/focusable + `Layout` (Fixed/Fill, min sizes,
  axis, padding, spacing). `layout()` is pure: DIP props -> physical-pixel rects rounded once (re-run on WM_SIZE /
  WM_DPICHANGED only). Display list `oriel_render::{DrawCmd, DisplayList}` (FillRect, FillRoundedRect,
  StrokeRect, Text) in DIPs (targets use `SetDpi`), drawn by `Frame::display_list` on both software and GPU
  targets; render does not depend on ui. Text = glyph runs from the existing one-face Segoe UI collection, cached
  per (string, size): no system font enumeration on the first frame (ASCII labels only; CJK needs a real text
  layout later). Demo: 40-DIP caption spacer (caption painter untouched), toolbar row (path EDIT fill + "Back"
  + "Refresh"), focusable content placeholder. Theme colours in `theme.rs` (light only).
- Input: client hit-test/hover/press, `SetCapture` on press and `ReleaseCapture` on up (both outside the APP
  borrow), cancel on WM_CAPTURECHANGED / WM_CANCELMODE, TME_LEAVE client tracking; activation only when released
  over the pressed button. Focus: Tab/Shift+Tab in tree order with wrap/skip; ring only with keyboard cues and an
  active window; a click clears cues. `Keymap` scopes: focused element, then global. Bindings: Ctrl+L/Alt+D focus
  path (select all), Esc in path -> content, F6/Shift+F6 cycle path <-> content, Enter in path ->
  `NavigatePath(text)` (log + perf `navigate_requested`), Enter/Space on buttons -> `Back`/`Refresh` (logged).
  Unhandled keys -> DefWindowProcW. Handled keydowns queue (hwnd, sys, scan code) so the matching
  WM_CHAR/WM_SYSCHAR is swallowed (no beep / mnemonic; robust to Caps Lock and layout).
- EDIT host: created via posted `WM_APP+5` right after `first_frame` (perf `edit_ready`); m0 style, Segoe UI
  `CreateFontIndirectW` at 13 DIP x dpi, new font set before the old one is deleted; `SetWindowSubclass` routes
  Tab/Esc/Enter/F6/Ctrl+L/Alt+D, never VK_PROCESSKEY / WM_IME_* (Enter/Esc also skipped while
  `ImmGetCompositionStringW(GCS_COMPSTR) > 0`), removed on WM_NCDESTROY. Focus sync: element focus on the path ->
  `SetFocus(edit)`; EDIT WM_SETFOCUS / click -> path element focused; top WM_SETFOCUS restores the EDIT if it owns
  focus. comctl32 is delay-loaded (`/DELAYLOAD:comctl32.dll` + `delayimp`; Codex checked the PE import tables).
- Frozen caption path: `paint_caption`, `nc_hit`, `system_menu`, `toggle_maximize`, `native_hit`,
  `hit_from_native` byte-identical to f84d236 (planner compared each function); `geometry.rs` unchanged; no
  DwmExtendFrameIntoClientArea / DwmDefWindowProc. WM_DPICHANGED still uses the suggested rect (only re-layout +
  EDIT update added after it).
- Verification (Claude Code, own runs, MSVC, after Codex finished):
  - `powershell.exe -NoProfile -ExecutionPolicy Bypass -File tools\check.ps1` -> exit 0, `All workspace checks
    passed.`, 0 warnings, 31 tests (core 13, app startup 3 incl. `ui_ready -> first_frame -> edit_ready`,
    render 2, ui geometry 3, ui 10).
  - `tools\build-dev.ps1` -> exit 0; `OrielFolderDev.exe` 371712 bytes (M1.2: 319488).
  - `tools\perf\startup.ps1 -Count 5` -> exit 0 (evidence `build\perf\startup-20261111-183006-500-6684`):
    first_frame 123.9 / 73.5 / 76.8 / 76.0 / 81.3 ms, **median 76.8 ms** (budget <=150); edit_ready median
    95.6 ms; gpu_ready median 366.8 ms; close->process exit **median 28.7 ms** (budget <=200); exit 0 on all 5.
  - Baseline before Codex (f84d236, planner, before the reboot): first_frame median 95.6 ms, close->exit 38.1 ms
    (`build\perf\startup-20261111-164059-246-83076`). Codex same-session numbers: 73.5 ms before, 73.1 ms after.
    Machine state differs between the two planner runs, so read it as "no regression", not a 19 ms gain.
- Deviations: (1) with `--exit-after-first-frame` / `--exit-after-ms` the window is no longer activated
  (no SetForegroundWindow/SetFocus) so automated runs do not steal focus; interactive launches unchanged.
  (2) `[[bin]] test = false` for OrielFolderDev (the empty unit-test harness has no comctl32 import -> LNK4199
  with /DELAYLOAD); startup integration tests still run. (3) `Command::SubmitPath` is an internal step that reads
  the EDIT text and emits `NavigatePath(text)`. (4) Codex did not update this file (planner did, per instructions).
- Review notes (non-blocking): the frozen `paint_caption` still draws the M1.2 placeholder at (16, 52) DIP, which
  the toolbar fill now overdraws (wasted glyph run; leave until the caption code may change). The M1.2 Ctrl+F9
  handler stays; `handle_key` has a second Ctrl+F9 branch so injection also works while the EDIT has focus.
  Button labels use a fixed +9 DIP offset, not metric-based centring. The text cache is never evicted (fine for
  fixed labels).
- Not verified (needs the user, by hand): baseline 5 (Microsoft Pinyin in the path box: inline composition,
  candidate window at the caret, Enter commits, Esc clears composition); Tab/Shift+Tab focus ring; Ctrl+L /
  Alt+D (also with Caps Lock) / Esc / F6 / Shift+F6; button hover, press, drag-off release; EDIT font after a
  150%<->200% DPI move; regression baseline 1-4, 8, 9 unchanged.

### M1.4 single instance, Listary, crash reporting, settings (Codex code, Claude Code review/verification, 2026-11-11)

- How it ran: one Codex thread (`01a1ca34-8f42-7ba1-9b1f-aa04bda23205`), three background jobs. Job 1
  (`task-mwbzqkti-dgcy39`, prompt `build\m14-codex-prompt.md`) wrote everything and then hit the Codex usage limit
  during verification (job "failed"). The planner reviewed and ran check/build/perf/process tests on that tree, then
  resumed: job 2 (`task-mwc2e6qt-ep9pj4`, `build\m14-codex-followup.md`, review items 1-7) and job 3
  (`task-mwc2sv1v-ukirvc`, bounded dump wait + non-fatal hook install). Job 3's companion record still says
  "running" with a dead PID (stale, same as M1.3); it has finished. Before Codex the planner fetched serde 1.0.229 /
  serde_json 1.0.154 (+ itoa, memchr, zmij) online into `%USERPROFILE%\.cargo\registry` from a scratch project.
- Files: new `crates/oriel-core/src/{ipc,settings,crash_files}.rs`, `crates/oriel-core/tests/m14.rs`,
  `crates/oriel-ui/src/window/{instance,crash,placement}.rs`, `crates/oriel-app/tests/single_instance.rs`; modified
  `Cargo.toml` (+`serde_json = "=1.0.154"`), `Cargo.lock`, `crates/oriel-core/{Cargo.toml,src/{cli,lib,log,paths}.rs,
  tests/core.rs}`, `crates/oriel-ui/{Cargo.toml,src/window.rs}`, `crates/oriel-app/{Cargo.toml (windows dev-dep for
  tests),build.rs (/DELAYLOAD:dbghelp.dll),src/main.rs,tests/startup.rs}`, `tools/perf/startup.ps1` (`--new-instance`).
- Dependency: `serde_json` only, used through `Value`/`Map`, no serde derive (derive 1.0.229 pulls `syn 3`).
  Unknown keys are preserved for free. Exe 371712 -> 514560 B.
- Single instance: `Instance::acquire` = `CreateMutexW(identity::CURRENT.mutex_name)` at the top of `main`, before the
  logger (`mutex_checked` perf event); handle held for the process lifetime. `ERROR_ACCESS_DENIED` (elevated owner) is
  treated as "exists"; other errors -> warn, run without the mutex. `--new-instance` skips the mutex entirely. A
  second instance looks up windows of class `CURRENT.window_class` that carry the window property named
  `CURRENT.mutex_name` (set only by the mutex owner, so `--new-instance` windows of the same class never receive
  forwards), calls `AllowSetForegroundWindow(pid)` and sends `WM_COPYDATA` with `SendMessageTimeoutW`
  (ABORTIFHUNG|BLOCK, <=250 ms per try, retries every 20 ms for 2 s; then starts normally). Payload
  (`oriel_core::ipc`): dwData `0x4f524c31`, LE u16 version 1 + UTF-16 path + NUL, <=64 KiB, no embedded NUL. The
  receiver validates, copies into a thread-local queue (<=32), `PostMessageW(WM_APP+6)` and replies 1. Later: restore
  if minimized, `SetForegroundWindow`, set the path EDIT text, `NavigatePath` (log + `navigate_requested`),
  `forwarded_path_applied`, focus the path. A forward before `edit_ready` is kept pending. The first instance's own
  folder argument is also put into the path box at `edit_ready`. The sender logs and records `forwarded_to_existing`
  and exits 0.
- Listary: the plugin binds windows whose process name is `OrielFolderDev` and that answer the registered message with
  a direct child window, so it works unchanged with the new exe. After `edit_ready`, `RegisterWindowMessageW` for each
  `CURRENT.registered_messages` + a hidden 0x0 `STATIC` child (WS_CHILD only). In the main wndproc (msg >= 0xC000):
  `SetWindowTextW(child, ipc::normalize(path box text))`, return the child HWND (0 on failure). No COM/OLE in that
  cross-process handler. `normalize` ports `ListaryFolderPath.Normalize` (unit-tested vs. the legacy rules).
- Crash: global logger = `Logger` is now `Clone` (`Arc<Mutex<BufWriter>>`), and `log::install_global` keeps one clone.
  `log::fatal` retries `try_lock` for <=50 ms, writes ERROR and flushes. Hooks are installed right after the logger
  (`window::install_crash_hooks`; no thread, event, disk I/O or dbghelp load there; failure -> warn). `set_hook`:
  `fatal("panic thread=...: msg + location")`, then writes the dump before returning (panic=abort -> `__fastfail`).
  `SetUnhandledExceptionFilter`: `fatal("unhandled exception")` + dump, returns EXCEPTION_EXECUTE_HANDLER. After the
  first frame `start_worker` creates the `crash-dump` thread + two events. The faulting thread signals it and waits
  <=10 s (then `fatal("minidump timed out")` and terminates, so a loader-lock deadlock cannot hang the process). Before
  the worker exists, the faulting thread writes the dump itself. `MiniDumpWriteDump` (Normal | WithThreadInfo |
  WithUnloadedModules) -> `AppPaths::ensure_dumps()\YYYYMMDD-HHMMSS-<pid>.dmp`. dbghelp is delay-loaded. Retention
  (newest 10, exact name pattern) runs on the existing post-first-frame retention thread. Dev-only triggers (not
  compiled with `release`): Ctrl+Shift+F11 = panic, Ctrl+Shift+F12 = access violation (`PAGE_NOACCESS` write). Both are
  posted to the top-level window, so they also work while the EDIT has focus. CLI `--crash-test panic|av`.
- Settings (`oriel_core::settings`, `AppPaths::settings()` = `<data>\settings.json`): `{"version":1,...}` as a
  `serde_json::Map`. Missing or older version -> 1. Newer versions are kept as is. Corrupt -> renamed to
  `settings.json.corrupt-<unix-nanos>`, defaults, warn. Any read/rename failure -> defaults + warn + **no save this
  session**. Save = `settings.json.tmp` (share_mode 0) + `FlushFileBuffers` + `ReplaceFileW`, or
  `MoveFileExW(REPLACE_EXISTING|WRITE_THROUGH)` when there is no target yet. Placement `{x,y,width,height,maximized}`:
  origin = the monitor's physical work-area origin + DIP offset, size in DIPs. Restored at `CreateWindowExW` time,
  clamped to the nearest monitor's work area (min 320x200 DIP), `SW_SHOWMAXIMIZED` if maximized. Saved on WM_CLOSE
  from `GetWindowPlacement` (normal rect; maximized also when minimized-from-maximized).
- Frozen caption path: `paint_caption`, `nc_hit`, `system_menu`, `toggle_maximize`, `native_hit`, `hit_from_native`
  byte-identical to `0243d49` (planner compared each function). `geometry.rs`, `window/edit.rs`, `legacy/**`
  unchanged. No `DwmExtendFrameIntoClientArea` / `DwmDefWindowProc`.
- Verification (Claude Code, own runs, MSVC, final tree):
  - Baseline at `0243d49` before Codex: startup.ps1 x5 first_frame median 85.4 ms, close->exit 29.6 ms, exit 0
    (`build\perf\startup-20261111-184123-615-187964`).
  - `tools\check.ps1` -> exit 0, `All workspace checks passed.`, 0 warnings, **51 tests**. The single-instance test
    skips itself (prints SKIP) if the identity mutex already exists (user's Dev running).
  - `tools\build-dev.ps1` -> exit 0, exe 514560 B.
  - `tools\perf\startup.ps1 -Count 5` -> exit 0 (`build\perf\startup-20261111-201302-927-194012`): first_frame
    91.9 / 80.0 / 84.2 / 76.5 / 78.9 ms, **median 80.0 ms**; edit_ready 95.6 ms; close->exit **median 45.3 ms**
    (+~14 ms vs. baseline = the settings save incl. FlushFileBuffers, `close_requested -> settings_saved` ~13 ms);
    all exit 0. With `--new-instance`: main_entered -> mutex_checked ~0.02 ms, -> settings_loaded ~1 ms.
  - Release-profile exe process tests (overridden LOCALAPPDATA under `build\`): `--new-instance --crash-test panic`
    -> 0xC0000409, one `.dmp` (101 KB, MDMP), log `panic thread=Some("main"): panicked at ...` + `minidump written`.
    `--crash-test av` -> 0xC0000005, one `.dmp` (108 KB), log `unhandled exception` + `minidump written` (the dump
    takes ~550 ms, mostly the dbghelp load). Second instance (no user Dev running): B with `D:\codex` exits 0 in 30 ms
    (`forwarded_to_existing`), A records `forwarded_path_applied` `D:\codex` and logs `NavigatePath`.
    Placement: hand-written settings with an unknown key round-trip unchanged (key kept). Off-screen/oversize
    (-50000, 90000, 99999x50) is clamped onto the nearest monitor's work area. `{not json` -> corrupt backup + WARN +
    defaults.
- Deviations: (1) Listary reply child and message registration are created at `edit_ready`, not at window creation
  (keeps the first frame clean). (2) Corrupt backup suffix = unix nanoseconds, not YYYYMMDD-HHMMSS. (3) The dump worker
  starts after the first frame; before that the faulting thread writes the dump. (4) Codex did not update this file
  (the planner did, as instructed).
- Review notes (non-blocking): a window straddling two monitors with different DPI may be restored onto the neighbour
  monitor (still clamped to a visible work area). A restored maximized window is shown with `SW_SHOWMAXIMIZED`, which
  activates it even in automated runs (perf runs never save maximized). An elevated instance would need
  `ChangeWindowMessageFilterEx` for WM_COPYDATA / the Listary message from non-elevated senders (not done; Dev never
  runs elevated). Each forwarding launch writes its own small log file (counts toward the 50-file retention).
- Not verified (needs the user, by hand): Dev running -> `tools\run-dev.ps1 D:\` again -> the first window activates
  and the path box shows `D:\`. Ctrl+Shift+F12 (and F11) in the interactive window -> dump + log, process gone.
  Move/resize/maximize, close, reopen -> placement restored. Listary still reads the folder. Regression baseline
  1-6, 8, 9 unchanged.

## Step status

| Step | Owner | Status |
|---|---|---|
| M1.1 workspace skeleton | Codex | done, planner-reviewed, committed in f84d236 |
| M1.2 window shell + render | Codex | done: check/build/perf verified, planner-reviewed, user manual baseline 1–4, 8, 9 passed (2026-11-11) |
| M1.3 minimal UI layer | Codex | done: check/build/perf verified, planner-reviewed, user manual checks passed (2026-11-11); committed in 0243d49 |
| M1.4 identity, crash, settings | Codex | done: verified, planner-reviewed, committed in be3515d; user manual checks passed 2026-11-12 (Listary deferred) |
| M1.5 Rust spec layer | Claude Code | done (session `m1-5-rust-spec`), hub-reviewed, committed 2026-11-12 |
| Acceptance | user + Claude Code | done 2026-11-12: first_frame 75.4 ms, close→exit 44.5 ms, exit 0, 0 warnings, all tests; manual checks passed (Listary deferred) |

## Checkpoint Log

- 2026-11-12 User (via m1-4-identity-crash-settings): second interactive round, user confirmed "all normal". Log
  evidence in the real Dev data dir: PID 11132 Ctrl+Shift+F11 -> `panic thread=Some("main") ... crash.rs` +
  `minidump written`, `dumps\20261111-162447-11132.dmp` (272 KB). PID 103024 -> `unhandled exception` + `minidump
  written`, `dumps\20261111-162624-103024.dmp` (220 KB). PID 43480 was started with `D:\` *after* 11132 had already
  crashed, so it started normally and showed `D:\` from its own argument (`NavigatePath("D:\\")` at 169 ms). The
  forward into an already running window was therefore not exercised by hand; it is covered by the planner's process
  test and `tests/single_instance.rs`. Placement restore was confirmed by the user. Listary deferred. M1.4 manual
  checks: accepted.
- 2026-11-12 User (via m1-4-identity-crash-settings): ran Dev interactively (PID 185680, `2cee93e`, real Dev data
  dir, launched by the planner with tools/run-dev.ps1) and reported that the manual checks pass, except Listary, which
  was deferred to later (not verifiable now). Not opening folders is expected: M1 has no file listing (Enter only logs
  `NavigatePath`). The session log shows typed paths + Enter/Back/Refresh and a clean `shutdown`, and settings.json
  was saved (placement 680,356 1120x740, not maximized). That log has no `forwarded_path_applied`, there is no second
  forwarding log file and there is no `dumps\` dir, so the second-instance forward and Ctrl+Shift+F11/F12 were not
  exercised in this run (both are covered by the planner's process tests).
- 2026-11-11 Claude Code (hub): M1 automated acceptance at be3515d — check.ps1 exit 0 (all tests, 0
  warnings, release-feature check), build-dev exit 0 (exe 514560 B), startup.ps1 ×5: first_frame median
  75.4 ms, close→exit median 44.5 ms, all exit 0; real Dev data dir still holds all 20 legacy
  `Span_Debug_*.log`. Open: user manual checks for M1.4; commit of M1.5 spec docs (needs approval).
  User decided D3 / ADR-009 = both (system icons default, legacy icon packs as a setting) — recorded in
  rewrite-target-architecture.md (uncommitted); docs/ copies still to update via a staging script.

- 2026-11-11 Claude Code (session m1-4-identity-crash-settings): user approved the commit before doing the manual
  checks ("我在外面，先提交吧"); M1.4 committed as `be3515d` (explicit paths only; `.trellis/spec/**` left
  uncommitted). Not pushed. Manual checks (listed in the M1.4 section) still pending.
- 2026-11-11 Claude Code (session m1-4-identity-crash-settings): M1.4 done by Codex (thread 01a1ca34..., 3 jobs; job 1
  hit the Codex usage limit, resumed after the reset with planner review items). Planner review: frozen caption
  functions byte-identical, review fixes applied (crash hotkeys posted to the top-level window, settings/mutex
  failures never stop startup, AppPaths for dumps/settings, hooks installed before the first frame, bounded fatal
  lock + bounded dump wait). Own runs: check.ps1 exit 0 (51 tests, 0 warnings), build-dev exit 0 (exe 514560 B),
  startup.ps1 x5 first_frame median 80.0 ms, close->exit 45.3 ms, all exit 0 (baseline 85.4 / 29.6 ms). Release-exe
  crash tests (panic/av -> dump + log + non-zero exit) and second-instance forwarding pass. User manual checks
  pending. Nothing committed.
- 2026-11-11 Claude Code (session m1-3-ui-layer): user approved the commit; M1.3 committed as `0243d49`
  (explicit paths only; `.trellis/spec/**` left uncommitted). Not pushed.
- 2026-11-11 User (via m1-3-ui-layer): ran the Dev exe interactively (PID 141888, launched by the planner with
  tools/run-dev.ps1, real Dev data dir) and confirmed all M1.3 manual checks pass: Pinyin in the path box
  (baseline 5), Tab/Shift+Tab focus ring, Ctrl+L / Alt+D / Esc / F6, button hover/press, EDIT font across the
  150%/200% DPI move, and regression baseline 1-4, 8, 9 unchanged. M1.3 accepted pending commit approval.
- 2026-11-11 Claude Code (session m1-3-ui-layer): M1.3 resumed after the reboot (stale companion job record
  cancelled by hand, `--resume-last` on thread 01a1c9c6...). Codex finished and reported. Planner review:
  frozen caption functions byte-identical, `unsafe` only in window.rs / window/edit.rs with SAFETY comments,
  no blocking issues. Own runs: check.ps1 exit 0 (31 tests, 0 warnings), build-dev exit 0 (exe 371712 B),
  startup.ps1 x5: first_frame median 76.8 ms, edit_ready 95.6 ms, close->exit 28.7 ms, all exit 0.
  User manual checks pending. Nothing committed.
- 2026-11-11 Claude Code (session m1-3-ui-layer): M1.3 PAUSED at the user's request (PC shutdown). Baseline at
  f84d236 before Codex: startup.ps1 ×5 first_frame median 95.6 ms (95.3–131.6), close→exit median 38.1 ms, all
  exit 0 (`build\perf\startup-20261111-164059-246-83076`). Codex prompt: `build\m13-codex-prompt.md`. Codex
  thread `01a1c9c6-8414-7ad0-835a-8d8ccc7dde7f` (jobs task-mwbvfzw2-qq5gj8 → resumed task-mwbvjw0d-ftv693) was in
  its verification phase (startup integration tests passed per its log) when its worker + app-server were killed;
  the companion job record still says "running" (stale). Partial uncommitted code: crates/oriel-app/{Cargo.toml,
  build.rs,tests/startup.rs}, crates/oriel-render/src/lib.rs, crates/oriel-ui/{Cargo.toml,src/lib.rs,src/window.rs,
  src/{command,demo,input,layout,theme,tree}.rs,src/window/,tests/ui.rs}, tools/perf/startup.ps1. NOT reviewed, check/
  build/perf NOT run by the planner. Resume: continue the same Codex thread (`task --background --write --resume`)
  asking it to finish verification + report, then planner review/check/build/perf.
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
