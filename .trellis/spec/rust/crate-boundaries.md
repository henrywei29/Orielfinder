# Crate Boundaries

> One Cargo workspace at the repository root (`Cargo.toml`, `resolver = "2"`, edition 2021). `legacy/` is not part
> of it. Layout decided in `docs/rewrite-architecture.md` §4; window/render placement decided in the M1 PRD.

## The 9 crates

| Crate | Kind | Owns | M1 state |
|---|---|---|---|
| `oriel-app` | bin `OrielFolderDev` (Dev) | `main`, startup order, message loop, single instance, window management, command dispatch, identity selection via the `release` feature | M1.1: CLI + log + perf events, exits; window in M1.2 |
| `oriel-ui` | lib | `window` module (HWND, custom frame, `WM_NCCALCSIZE` / `WM_NCHITTEST`, caption buttons, DPI); element tree, layout, hit-test, input & focus, keyboard command map, native `EDIT` host, theme, later UI Automation | M1.2 / M1.3 |
| `oriel-render` | lib | D3D11 device, DXGI flip swap chain, D2D device context, DirectWrite factories, software first frame → GPU upgrade, adapter selection, device loss, bitmap cache, `Gfx::shutdown` order | M1.2 |
| `oriel-fs` | lib | Enumeration (`FindFirstFileExW`), sort keys (`LCMapStringEx`), folder cache, watcher, path routing (local / archive / FTP / SFTP / WSL) | empty until M2 |
| `oriel-shell` | lib | System icons, thumbnails, context menu, ShellNew, OLE drag-drop, clipboard, Shell items | empty until M2/M4 |
| `oriel-ops` | lib | File operations, undo, conflict handling, progress, cancellation | empty until M4 |
| `oriel-preview` | lib | Preview pane / Quick Look renderers | empty until M6 |
| `oriel-core` | lib | Identity, paths, logging, perf clock + JSON lines, CLI parsing; later models, settings, localisation, error types | M1.1 done |
| `oriel-thumbhost` | bin | Isolated thumbnail process for third-party handlers (JobObject-bound to the main process) | `fn main() {}` placeholder |

Placeholder crates contain only a one-line `//!` doc comment (e.g. `//! OrielFolder render layer; implementation
follows in a later milestone.`). Do not add speculative modules to them; add code when the milestone needs it.

## Dependency direction

```
oriel-app ──► oriel-ui ─┐
          ├─► oriel-render
          ├─► oriel-fs      ├──► oriel-core
          ├─► oriel-shell   │
          ├─► oriel-ops     │
          └─► oriel-preview ┘
oriel-thumbhost ──► oriel-core (and oriel-shell's thumbnail code when it exists)
```

- Arrows point from dependant to dependency. Only `oriel-app` sees everything.
- `oriel-ui` may depend on `oriel-render` (it draws through it). Feature crates (`fs`, `shell`, `ops`, `preview`)
  must **not** depend on `oriel-ui` or `oriel-app`; they return data, the app turns it into UI.
- Sibling feature crates do not depend on each other unless the dependency is one-way and justified in the task
  PRD (e.g. `ops` using `fs` path types). Never create a cycle.
- **`oriel-core` has no UI dependencies**: no `Win32_UI_*`, `Win32_Graphics_*`, D2D/D3D/DirectWrite, OLE or Shell
  features, and no dependency on any other `oriel-*` crate. Today it enables only
  `Win32_Foundation`, `Win32_System_Threading`, `Win32_System_SystemInformation` (for `GetProcessTimes` /
  `GetSystemTimePreciseAsFileTime` in `perf.rs`). This keeps it unit-testable without a window.
- `oriel-core` modules do no I/O at construction: `AppPaths::new()` only computes paths; directories are created
  by `ensure_logs()` / `ensure_dumps()` when first needed.

## Where does new code go?

| You are writing… | Crate / module |
|---|---|
| Anything with an `HWND`, window class, wndproc, NC hit-testing, DPI messages | `oriel-ui::window` |
| D3D/DXGI/D2D/DirectWrite objects, present, resize, device loss | `oriel-render` |
| Layout math, hit-testing of elements, focus order, chord parsing (pure) | `oriel-ui` (non-`window` modules, no `unsafe`) |
| `FindFirstFileExW`, sort keys, watcher | `oriel-fs` |
| `IShellItem*`, `IContextMenu*`, `IDropTarget`, `OleSetClipboard`, WIC thumbnails | `oriel-shell` |
| Data-dir files, settings JSON, log, perf, identity strings, CLI | `oriel-core` |
| Wiring threads together, startup sequence, shutdown sequence | `oriel-app` |

If a pure helper is needed by two crates, it goes into `oriel-core` (if UI-free) — not duplicated.

## Workspace conventions (real `Cargo.toml`)

- Shared versions live in `[workspace.dependencies]`: `windows = "=0.58.0"`, `windows-core = "=0.58.0"`,
  `oriel-core = { path = "crates/oriel-core" }`. Crates use `windows.workspace = true` / `[dependencies.windows]
  workspace = true` plus their own `features = [...]` list — enable only the `Win32_*` features the crate calls.
- Never bump windows-rs in a feature change; upgrading is a separate task (M1 PRD, out of scope).
- Every crate has `[lints] workspace = true`. Workspace lints: `unsafe_op_in_unsafe_fn = "warn"`,
  `clippy::all = "warn"` (escalated to errors by `tools/check.ps1`).
- Every crate uses `version.workspace = true`, `edition.workspace = true`.
- Release profile (applies to Dev builds too, they are `--release`): `opt-level = 3`, `lto = "fat"`,
  `codegen-units = 1`, `panic = "abort"`, `debug = "line-tables-only"`, `strip = "none"` (symbols go to a separate
  PDB on MSVC → small exe, symbolizable minidumps).
- New third-party crates need a reason in the task PRD (start-up cost, binary size, `unsafe` surface). The default
  answer is "write it against `windows` / `std`".
- Build output: `.cargo/config.toml` `[build] target-dir` (currently `D:/project/Orielfolder/build/oriel-target`;
  the M1 PRD records the decision to keep it off drive C and out of git). Scripts must find it via
  `cargo metadata … target_directory`, never hard-code it.

## Wrong vs Correct

```toml
# Wrong — oriel-core pulling UI/graphics features "because it's convenient"
[dependencies.windows]
workspace = true
features = ["Win32_Foundation", "Win32_UI_WindowsAndMessaging", "Win32_Graphics_Direct2D"]
```

```toml
# Correct — oriel-core stays UI-free; window code lives in oriel-ui::window, D2D in oriel-render
[dependencies.windows]
workspace = true
features = ["Win32_Foundation", "Win32_System_Threading", "Win32_System_SystemInformation"]
```
