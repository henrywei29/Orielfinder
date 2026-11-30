# Error Handling

> Release profile uses **`panic = "abort"`** (workspace `Cargo.toml`). A panic anywhere — UI thread, worker,
> COM callback — terminates the process immediately with no unwinding and no `Drop`. Design for that.

## Result types at boundaries

| Boundary | Type |
|---|---|
| `oriel-core` APIs (paths, log, perf, settings) | `std::io::Result<T>` — e.g. `AppPaths::new() -> io::Result<Self>`, `Logger::open`, `PerfWriter::create`, `ProcessClock::new` |
| Win32 / COM wrappers in `oriel-render`, `oriel-shell`, `oriel-ui::window` | `windows::core::Result<T>` (carries the `HRESULT`) |
| Converting a Win32 error into a core API | `.map_err(io::Error::other)` (as in `perf.rs`) |
| Pure parsers (CLI, chords, settings migration) | `Result<T, String>` or a small error enum with a readable message — `Cli::parse(...) -> Result<Self, String>` |
| `oriel-app` top level | `run() -> io::Result<()>`, mapped to `ExitCode` in `main` |

- Add a crate-specific error enum only when callers must branch on the cause; otherwise stay with the types above.
- No `anyhow` / `thiserror` without a PRD reason (start-up cost, size).
- `?` propagates; do not swallow. When an error is intentionally ignored, write `let _ = …;` **with** a comment, or
  log it. Real example: `Logger::open` logs a failed retention delete with `logger.warn(...)` and continues.

## Real top-level pattern (`crates/oriel-app/src/main.rs`)

```rust
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => { eprintln!("OrielFolder: {error}"); ExitCode::FAILURE }
    }
}
```

Inside `run`, work after the logger is open runs in a closure; on error it is written with `log.error(...)`, then the
log is **always flushed** before returning. Keep that shape: every exit path flushes the log.

Note: `oriel-app` is a GUI-subsystem exe (M1 PRD), so `eprintln!` is invisible when launched normally; the log file
is the real error channel. Errors before the logger exists (CLI parse, `LOCALAPPDATA` missing) only reach stderr
and the exit code — tests read both.

## No panics in the window procedure or COM callbacks

- `wndproc`, `IDropTarget` methods, `IContextMenu3` handlers and every `extern "system"` callback must not panic:
  no `unwrap()`, `expect()`, unchecked slice indexing, `RefCell::borrow_mut()` (use `try_borrow_mut`), integer
  overflow on untrusted `lParam` values.
- On error inside a handler: log, fall back to `DefWindowProcW` (or return the documented failure `HRESULT` from a
  COM method), mark dirty if the view may be stale. Never leave the window blank.
- `unwrap()` / `expect()` are acceptable only where failure is a programming error that cannot depend on input or
  environment (e.g. `arg.to_str().unwrap()` right after matching `Some("--out" | …)` in `cli.rs`), and in tests.
- Thread spawn failure at startup may `expect` (the app cannot run without its loader); document it.

## Required degradation (from the target architecture)

| Failure | Behaviour |
|---|---|
| D3D11 device creation / `Gfx::upgrade` fails | Keep the software target, keep running, show status |
| `EndDraw` / `Present` / `ResizeBuffers` fails | One handler: log HRESULT + `GetDeviceRemovedReason`, rebuild device + swap chain (WARP fallback), mark dirty; on failure log and stop retrying — no redraw loop |
| First folder read fails | First frame still shows, header shows the error, list empty |
| Icon / thumbnail lookup fails | Keep the generic icon / state "none"; never retry in a loop |
| Log retention delete fails | Warn in the log, continue |

## Crash reporting (planned in M1.4 — not implemented yet)

- Panic hook (`std::panic::set_hook`): write message + location to the log and **flush** before the abort. Because
  of `panic = "abort"`, the hook is the only place panic information can be captured; `Drop`-based flushing does
  not run.
- `SetUnhandledExceptionFilter` → `MiniDumpWriteDump` into `AppPaths::dumps()` (`ensure_dumps()`), keep the newest
  10. The release profile keeps `debug = "line-tables-only"`, `strip = "none"` so the PDB symbolizes these dumps.
- Next launch tells the user a crash happened (ADR-013). Uploading crash data is undecided — do not add any
  network reporting without user approval.
- Until M1.4 lands, do not claim crashes are captured.

## Wrong vs Correct

```rust
// Wrong — panics (= process abort) on re-entrancy or a bad message
unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    APP.with(|c| c.borrow_mut().as_mut().unwrap().handle(h, m, w, l))
}
```

```rust
// Correct — borrow-free fallback, errors logged, never panics
unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match with_app(|app| app.handle(h, m, w, l)) {
        Some(Some(result)) => result,
        // State busy (re-entered) or message not handled → default processing.
        // SAFETY: forwarding the unchanged arguments of this message on the window's own thread.
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}
```

## Untrusted child processes (M6 PDF / Office hosts)

A host process that parses untrusted files (PDFium) or drives a foreign COM server (Office) is treated as hostile:
validate every reply (sizes, slots, page numbers, lengths) and kill the host on malformed data; a watchdog per exchange;
poison a document that hangs / crashes the host so other documents keep working; respawn on demand; the host never opens
user files (bytes via read-only sections) and runs at the lowest integrity it can; at exit only signal it (never wait).
