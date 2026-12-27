# Unsafe & COM

> Rules for every `unsafe` block, every COM / OLE / Shell call and the window procedure. The concrete platform
> behaviour these protect (Snap Layouts, context menu, drag-drop, device loss, shutdown timing) is in
> [`../project/rewrite-target-architecture.md`](../project/rewrite-target-architecture.md) § M0 platform rules.

## Where `unsafe` is allowed

| Location | Allowed? |
|---|---|
| `oriel-render` | Yes — D3D/DXGI/D2D/DirectWrite |
| `oriel-shell` | Yes — Shell COM, OLE, WIC, `SHGetFileInfoW` |
| `oriel-ui::window` | Yes — HWND, wndproc, `DefWindowProcW`, NC messages, native `EDIT` children |
| `oriel-fs` | Only the thin FFI wrappers around `FindFirstFileExW` / `LCMapStringEx` (M2), each behind a safe fn |
| `oriel-app` | Only the message loop, `OleInitialize` / `OleUninitialize`, and the final explicit shutdown sequence |
| `oriel-core` | Only small, already-existing FFI calls with no UI (today: `GetProcessTimes` in `perf.rs`) |
| Everything else (`oriel-ui` non-window modules, `oriel-ops` logic, `oriel-preview` logic) | **No** — call the safe wrappers |

Expose safe Rust APIs from the allowed modules; callers should not need `unsafe` to use them. A function is
`unsafe fn` only when the caller really has to uphold an invariant (e.g. `Gfx::shutdown` must run on the UI thread
before `OleUninitialize`); document that invariant in a `# Safety` doc section.

## `// SAFETY:` comments

- **Every** `unsafe { … }` block gets a `// SAFETY:` comment directly above it saying why the call is sound:
  handle validity/ownership, pointer lifetimes, thread/apartment, re-entrancy.
- `unsafe_op_in_unsafe_fn = "warn"` is on: inside an `unsafe fn` you still write explicit `unsafe {}` blocks, each
  with its own comment. Do not wrap a whole 200-line function body in one block (the prototype did; production code
  does not).
- Real example (`crates/oriel-core/src/perf.rs`):

```rust
// SAFETY: GetCurrentProcess is a borrowed pseudo-handle; all output pointers
// refer to initialized, live FILETIME values. Neither API retains them.
let now = unsafe {
    GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user)
        .map_err(io::Error::other)?;
    GetSystemTimePreciseAsFileTime()
};
```

- `unsafe impl Send` for COM wrappers (prototype `SendBox<T>` in `gfx.rs`) needs a `// SAFETY:` comment naming the
  exact object and why moving it is sound (e.g. a free-threaded `ID3D11Device` created on the gpu-init thread and
  only used on the UI thread afterwards). Never write a generic `SendBox<T>` for arbitrary `T`; wrap one concrete
  type per use.

## COM apartments — one decision per thread

| Thread | Apartment | Init / uninit |
|---|---|---|
| UI thread | STA via **`OleInitialize(None)`** (needed for drag-drop, clipboard, context menu) | In `main` before the window is created; `OleUninitialize()` is the **last** call, only if `OleInitialize` succeeded |
| Icon thread, thumbnail threads (4), Shell STA | STA: `CoInitializeEx(None, COINIT_APARTMENTTHREADED)` (+ message pump for the Shell STA) | At thread start; `CoUninitialize` at thread end after all COM objects of that thread are dropped |
| gpu-init thread | none required (D3D11 device creation is not apartment-bound) | — |
| Folder loader / plain worker threads | No COM. If one ever needs COM it must init its own apartment | — |

- COM interface pointers are apartment-bound: never send an STA object (`IShellItem`, `IContextMenu`, `IDataObject`,
  WIC objects) to another thread. Send plain data (paths as `Vec<u16>`, pixels, HRESULTs) instead.
- Keep the init result (`let ole = OleInitialize(None);`) and gate the uninit on `ole.is_ok()` — as in m0-shell
  `main.rs`. `RPC_E_CHANGED_MODE` means someone already initialised the thread differently: log it and do not
  uninitialise.

## Never do OLE / Shell work inside a cross-process `SendMessage`

When the window procedure is handling a message **sent** from another thread or process (the registered
`GetCurrentFolder` query from a compact file dialog, `WM_COPYDATA` from a second instance, …), outgoing COM calls fail with
`RPC_E_CANTCALLOUT_ININPUTSYNCCALL`.

- Answer such messages with data you already have (current path from app state) and return.
- Anything that calls `OleSetClipboard`, `OleGetClipboard`, `QueryContextMenu`, `SHDoDragDrop`, Shell item
  creation, etc. is deferred: `PostMessageW(hwnd, WM_APP_…, …)` and do it when the posted message arrives.
- Use `InSendMessageEx(None)` in debug builds to assert this where it matters.

## Window procedure re-entrancy

- App state lives in a `thread_local! { static APP: RefCell<Option<App>> }` on the UI thread. Handlers access it via
  a helper that uses **`try_borrow_mut`** and falls back to `DefWindowProcW` when the state is already borrowed
  (m0-shell `with_app`).
- `SetCapture`, `ReleaseCapture`, `SetWindowPos`, `ShowWindow`, `DestroyWindow`, `TrackPopupMenu*`, `DoDragDrop`
  and many COM releases re-enter the wndproc synchronously. Do not call them while holding the borrow if the
  re-entered handler needs state; compute what you need, drop the borrow, then call.
- `WM_NCHITTEST` must be pure geometry (`GetClientRect` + `GetDpiForWindow`), never borrow app state.

## Release order (shutdown)

Implemented as an explicit, consuming `Gfx::shutdown(self)` (port of m0-shell `gfx.rs`) plus the app sequence:

1. Message loop exits → `DestroyWindow` if the window still exists.
2. **Take the app out of the thread-local first** (`APP.with(|c| c.borrow_mut().take())`), then drop it — COM
   releases can pump messages and must not run inside the `RefCell` borrow.
3. `Gfx::shutdown`: `ClearState` + `Flush` on the D3D immediate context → `SetTarget(None)` + drop brushes → drop
   D2D device context / software target → drop swap chain → drop D2D device → drop D3D device → drop DirectWrite
   formats/factory and the D2D factory.
4. Disconnect worker channels by dropping senders; **never `join()`** a thread that may be blocked in I/O.
5. In `WM_DESTROY`: `RevokeDragDrop`, `OleFlushClipboard`.
6. Drop the drop-target object, then `OleUninitialize()` last.

Leaving graphics objects to TLS/process teardown measured 3.5–4.5 s exit with `0xC000000D`; the explicit order
gives 40–108 ms and exit code 0.

Swap chain recreation follows the same rule: release **every** reference (DC target, brushes, target bitmap, swap
chain, clones held by the render function) before `CreateSwapChainForHwnd` on the same HWND.

## Other COM rules

- `DestroyMenu` on every path (including failed `QueryContextMenu`); `CloseHandle` / RAII wrapper for every owned
  `HANDLE`. Prefer a small `Drop` guard type over manual cleanup at each `return`.
- Drop targets report `DROPEFFECT_COPY` unless the app really performs the move (data-loss rule).
- Never call `DwmExtendFrameIntoClientArea` on the custom-frame window.

## Wrong vs Correct

```rust
// Wrong — COM release and re-entrant calls while the RefCell is borrowed
APP.with(|c| {
    let mut app = c.borrow_mut();          // panics (abort!) if the wndproc re-enters
    if let Some(app) = app.take() { drop(app); }
});
```

```rust
// Correct — take the state out first, then release outside the borrow
let app = APP.with(|c| c.borrow_mut().take());
if let Some(app) = app {
    // SAFETY: called on the UI thread after the message loop ended and before OleUninitialize.
    unsafe { app.shutdown() };
}
```

## Office automation pattern (M6.7, `oriel-officehost`)

STA thread with a message pump; `CoRegisterMessageFilter` (retry rejected / busy calls, bounded); late-bound
`IDispatch` (no PIAs); `AutomationSecurity = 3` before opening; only private copies; instance ownership proven (Word /
Excel SingleUse → new PID; PowerPoint MultiUse → launched with `/automation` by us + busy-retry proof); Quit only an
instance that is proven ours, empty, invisible and not user-controlled; **never terminate any Office process**; a
running user PowerPoint is never attached to (the request fails).

## OCR (M6.9)

`oriel-ocr` is an MTA thread (`CoInitializeEx(COINIT_MULTITHREADED)`, never uninitialised) that owns all
`Windows.Media.Ocr` calls. WinRT runs only in the app process, never in the Low-IL hosts.
