# M1 — Engineering skeleton and base framework

## Goal

Build the production code structure for the rewrite at the root of `rewrite/v2` (worktree
`D:\project\Orielfolder\oriel-v2`) and port every platform rule verified in M0
(`D:\project\Orielfolder\prototypes\m0-shell`) into it. Later milestones only add features on top.

Source of truth: `docs/development-plan.md` §3 M1 (deliverables 1–10, exit criteria), §4.4 regression
baseline; `docs/rewrite-architecture.md` §4 (crate layout, dependency direction);
`.trellis/spec/project/rewrite-target-architecture.md` (startup order, GPU, custom frame, M0 platform rules,
budgets).

## Decisions taken for M1 (planner, 2026-11-11)

| Topic | Decision | Why |
|---|---|---|
| windows-rs | `windows` / `windows-core` `=0.58.0`, pinned in `[workspace.dependencies]` | Proven in both prototypes, cached; upgrading is a separate later task |
| Toolchain | `rust-toolchain.toml`: channel `stable`, target `x86_64-pc-windows-msvc`, components rustfmt + clippy | User decision 2026-11-11 |
| Build output | `.cargo/config.toml` `target-dir = "build/oriel-target"` (relative → `<worktree>\build\oriel-target`, git-ignored via `/build/`) | Plan says `D:\codex`, but Codex's sandbox can only write inside the worktree (M1.1 showed even `D:\project\Orielfolder\build` is denied). Still on D:, never committed. Deviation recorded here |
| Subsystem / manifest | `oriel-app` is `windows_subsystem = "windows"` in every profile; app manifest (PMv2 DPI, Common Controls v6, UTF-8 code page, supportedOS Win10/11) embedded with MSVC `link.exe /MANIFEST:EMBED /MANIFESTINPUT:` via `build.rs` | M1.1 measured: launched from a shell, the console subsystem costs 100–550 ms before `main` (console allocation); a direct pipe-attached run is ~10 ms |
| Identity | Cargo feature `release` on `oriel-app` (forwarded to `oriel-core`); **default = Dev** | ADR-014; Dev-only by default |
| Window/frame code | `oriel-ui::window` (HWND, custom frame, hit-test, DPI, caption buttons) | Frame hit-testing needs UI layout |
| GPU/D2D code | `oriel-render` (soft first frame, device, adapter, device loss, shutdown order) | Win32/COM concentrated in render + shell |
| UI Automation | Out of M1 scope (not in plan deliverable 6); added with the milestone that needs it | Keep M1 to the plan |

Identity table (Dev / release):

| Item | Dev (default) | Release (`--features release`) |
|---|---|---|
| exe | `OrielFolderDev.exe` | `OrielFolder.exe` |
| Data dir | `%LOCALAPPDATA%\OrielFolderDev` | `%LOCALAPPDATA%\OrielFolder` |
| Single-instance mutex | `Local\OrielFolderDev.SingleInstance.v1` | `Local\OrielFolder.SingleInstance.v1` |
| Window class | `OrielFolderDev.Main` | `OrielFolder.Main` |
| Registered messages | `OrielFolderDev.Listary.GetCurrentFolder.v1` | `OrielFolder.Listary.GetCurrentFolder.v1` |

Release builds are never produced in M1 (user rule: only on "放进正式版本" / "输出exe"); only `cargo check
--features release` is allowed to prove the feature compiles.

## Steps (each step = one Codex dispatch, reviewed by Claude Code before the next)

### M1.1 Workspace skeleton (deliverables 1, 8, 9, 10 partial, 7 partial)
- Root `Cargo.toml` workspace with the 9 crates of rewrite-architecture §4 (`crates/oriel-*`); crates
  without M1 content are empty libs with a one-line doc comment.
- `rust-toolchain.toml`, `.cargo/config.toml`, `target/` + `/build/` added to `.gitignore`.
- Release profile from m0-shell (lto fat, codegen-units 1, panic abort) but with `debug = "line-tables-only"`
  and `strip = "none"`: on MSVC the symbols go to a separate PDB, so the exe stays small and minidumps
  stay symbolizable. Workspace lints:
  `unsafe_op_in_unsafe_fn = "warn"`, `clippy::all = "warn"`.
- `oriel-core`: `identity` (table above, compile-time), `paths` (data dir, logs dir, dumps dir, created
  lazily), `log` (one file per launch `logs\YYYYMMDD-HHMMSS-<pid>.log`, keep 7 days and at most 50 files,
  buffered writer, flushed on shutdown; no `log`/`tracing` crate unless justified), `perf` (process-creation
  time origin via `GetProcessTimes`, JSON lines to `--out`), `cli` (`<folder>`, `--out`, `--exit-after-ms`,
  `--exit-after-first-frame`, unknown flag = error), unit tests for all pure logic (retention policy, CLI
  parse, identity strings, JSON escaping).
- `oriel-app` bin produces `OrielFolderDev.exe` (default); M1.1 main only parses CLI, opens the log, writes
  `process_start`/`main_entered` perf events and exits — the window comes in M1.2.
- `tools/build-dev.ps1` (MSVC, `cargo build --release --locked`, Dev only, refuses `--features release`),
  `tools/run-dev.ps1`, `tools/check.ps1` (fmt --check, clippy `-D warnings`, test).
- Tests: `tools/check.ps1` green; 0 warnings; `OrielFolderDev.exe --out x.jsonl --exit-after-ms 0` writes
  valid JSON lines and exits 0.

### M1.2 Window shell + render layer (deliverables 4, 5, 8 complete)
- Port from m0-shell: custom frame (`WM_NCCALCSIZE` top edge, `SWP_FRAMECHANGED`, borrow-free
  `WM_NCHITTEST` returning `HTMAXBUTTON`, NC mouse forwarding, **no** `DwmExtendFrameIntoClientArea`),
  caption right-click system menu (`TrackPopupMenu(TPM_RETURNCMD)` + `PostMessageW(WM_SYSCOMMAND)`),
  double-click maximize, PMv2 DPI + `WM_DPICHANGED`, no work during drag, optional Mica.
- Render: software D2D first frame → D3D11 device after first frame → flip swap chain (FLIP_DISCARD,
  latency 1), adapter follows monitor (never iGPU on a dGPU display; WARP fallback), single device-loss
  handler + Ctrl+F9 injection (Dev only), explicit shutdown order (`Gfx::shutdown`), `OleUninitialize` last.
- Startup: `SW_SHOWNOACTIVATE` then activate; perf events `first_frame`, `gpu_ready`, `close_requested`,
  `process_exit`.
- Tests: cold start ≤ 150 ms (5 runs, median), exit ≤ 200 ms code 0, 0 warnings; manual baseline 1–4, 8, 9.

### M1.3 Minimal UI layer (deliverable 6)
- `oriel-ui`: element tree (arena + ids), layout (fixed / stack / fill), hit-test, mouse capture, focus
  (Tab/Shift+Tab, focus ring), keyboard command map (`Command` enum, chords, per-scope), native EDIT host
  over the flip swap chain (as M0: IME works, DPI font), invalidation → render.
- Demo surface in the app: caption with buttons + a path EDIT + a placeholder content area.
- Tests: unit tests for layout, hit-test, focus order, chord parsing; manual baseline 5 (IME).

### M1.4 Identity isolation, crash reporting, settings (deliverables 3, 7, 10)
- Single-instance mutex + registered window messages per identity (second launch forwards its path to the
  first via `WM_COPYDATA` and exits; no OLE inside `SendMessage`).
- Crash: panic hook → log + flush; `SetUnhandledExceptionFilter` → `MiniDumpWriteDump` to `dumps\`, keep 10.
- Settings: plain JSON file in the data dir, atomic write (temp + `ReplaceFileW`), versioned, unknown keys
  preserved; no MSIX/package identity APIs.
- Tests: unit tests for settings round-trip/migration; manual: second instance, forced crash writes dump.

### M1.5 Rust coding-spec layer (deliverable 2) — written by Claude Code
- `.trellis/spec/rust/` (index, crate boundaries, unsafe/COM rules, threading, error handling, logging,
  perf instrumentation, testing, build/verification). Mark `frontend/` and `backend/` as legacy-only.

## Acceptance (M1 exit criteria)

- [ ] Empty window cold start ≤ 150 ms (median of 5), close → process exit ≤ 200 ms, exit code 0.
- [ ] Regression baseline §4.4 items 1–4 and 9 pass (user, manual); 8 passes via Ctrl+F9.
- [ ] `tools/check.ps1`: fmt clean, clippy `-D warnings` clean, all unit tests pass; MSVC build 0 warnings.
- [ ] `cargo check -p oriel-app --features release` compiles; no release exe produced.
- [ ] Logs rotate (7 days / 50 files); forced crash writes a minidump.
- [ ] Rust spec layer exists and the project index points to it.

## Out of scope

File listing, icons, thumbnails, tabs (M2+); installer; release builds; UI Automation; windows-rs upgrade.
