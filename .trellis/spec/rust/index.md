# Rust Layer — OrielFolder rewrite (`rewrite/v2`, Cargo workspace at the repo root)

> Applies to **all new code** on `rewrite/v2`: the Cargo workspace `Cargo.toml`, `crates/oriel-*`,
> `rust-toolchain.toml`, `.cargo/config.toml` and the Dev scripts in `tools/`. It replaces `../frontend/` and
> `../backend/` for new code — those two layers describe the legacy WinUI 3 / C# app archived in `legacy/v1/`.
>
> Platform rules that were verified in prototypes (startup order, GPU, custom frame, Shell/OLE, device loss,
> shutdown order, enumeration, thumbnails, budgets) live in
> [`../project/rewrite-target-architecture.md`](../project/rewrite-target-architecture.md). This layer states the
> **coding conventions** that make that code safe and consistent; it does not repeat the measurements.
>
> Sources: M1 task `.trellis/tasks/archive/2026-11/11-11-m1-skeleton/prd.md`, `docs/rewrite-architecture.md` §3–4,
> `docs/development-plan.md` §4, the M1.1 code (`crates/oriel-core`, `crates/oriel-app`, `tools/*.ps1`) and the M0
> prototype `D:\project\Orielfolder\prototypes\m0-shell\src\{main.rs,gfx.rs}`.

Stack: Rust (MSVC toolchain, `stable-x86_64-pc-windows-msvc`), `windows` / `windows-core` **`=0.58.0`**, plain Win32
HWND, D3D11 + DXGI flip swap chain, Direct2D 1.1 + DirectWrite, hand-written UI. No UI framework, no async runtime,
no `log` / `tracing` crate.

---

## Guidelines Index

| Guide | Description |
|-------|-------------|
| [Crate Boundaries](./crate-boundaries.md) | The 9 crates, what goes where, dependency direction, `oriel-core` has no UI deps, workspace deps/lints |
| [Unsafe & COM](./unsafe-and-com.md) | Where `unsafe` is allowed, `// SAFETY:` comments, COM apartments, OLE init/uninit, cross-process `SendMessage`, release order, wndproc re-entrancy |
| [Threading](./threading.md) | UI thread owns state and does no I/O; worker threads, channels, generations, `PostMessageW` wake-ups |
| [Error Handling](./error-handling.md) | `io::Result` / `windows::core::Result` at boundaries, no panics in the wndproc, `panic = "abort"`, crash dumps (M1.4) |
| [Logging & Perf](./logging-and-perf.md) | `Logger` API, per-launch files and retention, `ProcessClock`, `PerfWriter` JSON lines, event names, budgets |
| [Windows, Tabs & Workspaces](./windows-and-workspaces.md) | M5 contracts: thread per window, process hub + registry, session owner, pane routing / command-target capture, tab snapshot, `WM_APP` id table, Dev-only switches, exit rule |
| [Identity & Data](./identity-and-data.md) | Dev / release identity table, `release` feature (default off), data dirs, Dev-only rule |
| [Testing & Verification](./testing-and-verification.md) | `tools/check.ps1`, clippy `-D warnings`, unit tests for pure logic, perf runs, manual regression baseline, honest reporting |

---

## Pre-Development Checklist

- [ ] Read `../project/index.md` (Git safety, handoff, Dev-only rule) and
      [`../project/rewrite-target-architecture.md`](../project/rewrite-target-architecture.md) for the scenario you
      touch (startup, frame, Shell/OLE, device loss, shutdown, enumeration, thumbnails).
- [ ] Open the active milestone task (`.trellis/tasks/<id>/prd.md`, `handoff.md`); know which step you implement and
      its exit criteria from `docs/development-plan.md` §3.
- [ ] Decide the owning crate with [Crate Boundaries](./crate-boundaries.md) **before** writing code. New Win32/COM
      calls go into `oriel-render`, `oriel-shell` or `oriel-ui::window` only.
- [ ] If the code runs on more than one thread or posts back to the window, read [Threading](./threading.md).
- [ ] If it calls COM / OLE / Shell or touches the window procedure, read [Unsafe & COM](./unsafe-and-com.md).
- [ ] If it touches windows, tabs, panes, commands, the session or a `WM_APP` / timer id, read
      [Windows, Tabs & Workspaces](./windows-and-workspaces.md).
- [ ] If it adds anything identity-scoped (names, mutexes, registry keys, data files), read
      [Identity & Data](./identity-and-data.md) and add the item to **both** `DEV` and `RELEASE`.
- [ ] If it is on the startup, shutdown or per-frame path, know the budget it must stay within
      ([Performance budgets](../project/standards/performance-budgets.md)) and which perf event measures it.
- [ ] Look for the prototype implementation first (`prototypes\m0-shell`, `prototypes\rust-fastlist`); port the
      verified behaviour, do not re-invent it.

## Quality Check

- [ ] `powershell -NoProfile -File tools\check.ps1` passes (fmt check, clippy `-D warnings`, all tests,
      `cargo check -p oriel-app --features release`). 0 warnings.
- [ ] Every `unsafe` block has a `// SAFETY:` comment; no `unsafe` outside the allowed crates/modules.
- [ ] No blocking I/O, COM activation of slow objects, or `join()` on the UI thread.
- [ ] No `unwrap` / `expect` / indexing that can panic reachable from the window procedure or a COM callback.
- [ ] `oriel-core` still depends on nothing but `windows` (non-UI features); dependency direction unchanged.
- [ ] Pure logic has unit tests; new perf-relevant paths emit perf events.
- [ ] Startup / exit budgets re-measured if the change is on those paths (paired, alternating — [testing rules](../project/standards/testing-rules.md#配对性能测试)).
- [ ] Manual regression baseline items affected by the change listed for the user (they run them; agents cannot).
- [ ] Only builds, tests and measurements that actually ran are reported, with the exact command and result.
- [ ] Only Dev was built; no release exe, installer, signing or `main` change.

---

**Language**: spec files in English (Trellis convention); report to the user in Chinese.
