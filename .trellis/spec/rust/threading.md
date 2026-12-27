# Threading

> Process/thread model: `docs/rewrite-architecture.md` §3 (verified rows are from the prototypes). This file states
> the coding rules. Apartment setup per thread: [Unsafe & COM](./unsafe-and-com.md#com-apartments--one-decision-per-thread).

## The UI thread

- Since M5 there is **one UI thread per top-level window** (plus the process hub thread); everything below applies
  to each window thread — see [Windows, Tabs & Workspaces](./windows-and-workspaces.md).
- The UI thread runs the message loop, owns **all** app state (element tree, layout, selection, caches of text
  layouts and bitmaps, `Gfx`) and is the only thread that touches the HWND and the D2D device context.
- It does **no blocking I/O**: no file reads/writes beyond the buffered log (see below), no directory enumeration,
  no `GetFileAttributes` on network paths, no Shell item creation for unknown paths, no thumbnail/icon extraction,
  no `join()`, no waiting on a channel with `recv()`.
- Allowed on the UI thread: drawing, layout, hit-testing, `try_recv()` on result channels, posting messages,
  appending to the in-memory `BufWriter` of the log/perf writers (flushed at shutdown or on error).
- Draw only when dirty / animating; otherwise block in `GetMessageW`.
- Window drag: no work per move — `WM_WINDOWPOSCHANGED` only checks whether the monitor changed.

## Worker threads

| Thread | Started | Notes |
|---|---|---|
| Folder loader | First line of `main` (before the window) | Request = `(generation, path)`; drains its queue and serves only the newest |
| gpu-init (one-shot) | **After** the first frame | Creates the D3D11 device on the monitor's adapter, WARP fallback |
| Icons (1 STA) | After the first frame | |
| Thumbnails (4 STA, `THREAD_PRIORITY_BELOW_NORMAL`) | After the first frame | Queue replaced via `set(key_gen, px, items)` |
| File ops, watcher, folder size | M4 / M2 | Bounded concurrency (see the M4 / M2 notes) |
| Process hub (`oriel-hub`, message-only window) | Before the first window | Registry, forwarding, tray, jump list; see [Windows, Tabs & Workspaces](./windows-and-workspaces.md) |
| Jump-list builder (STA) | After the first frame, on recent-folder changes (coalesced) | Never at close |
| Preview worker (one per window, M6.2) | Lazily on the first preview request | Generation + `PaneId` tagged requests, cancel flag; payload loading, snapshots |
| Media player (one MTA per window, M6.4; engine replaced in the M6 post-release fixes `4779175`) | On the first Play | Own shared-mode WASAPI audio renderer fed by an MF Source Reader (`MFSTARTUP_LITE`, no Media Engine, no second D3D device); posts `WM_APP + 62`; abandoned at exit |
| Parked Quick Look shell (per main window, post-release `c74ec11`) | 1.5 s after the first GPU frame (idle) | Hidden Quick Look window kept warm (software target until first open) and reused across opens; never on the startup path |
| PDF host idle trim (in `oriel-pdfhost`, post-release `c74ec11`) | After a render | `K32EmptyWorkingSet` after 5 s idle; no wake-ups once trimmed |
| `oriel-pdf-io` (one per process, M6.6) | First PDF request | Owns the PDF host pipe; results via callback → `PostMessage`; never PDFium in the app process |
| `oriel-pdf-prewarm` (short-lived, M6.6) | After the first frame | Prespawns the PDF host, sweeps stale `preview-cache-v2` folders |
| `office-client`, `office-snapshot` (M6.7) | First Office request | Client pipe to the Office host; private snapshot + OOXML check; never on `oriel-pdf-io` |
| `oriel-ink-burn` (per Quick Look window, M6.8) | First mosaic / burn | Newest job per page wins; abandoned at exit |
| `oriel-ocr` (one per process, M6.9) | First OCR job (Quick Look) | MTA for its life; one queued job per owner HWND (newest wins); cancel → `IAsyncOperation::Cancel`; results via callback → `PostMessage(WM_PDF_READY)`; abandoned at exit, also mid-recognition |
| `oriel-ink-export` (per copy / export, M6.8) | On copy / export, one at a time | Writes the clipboard (no owner) / the `marked-files` output; abandoned at exit |
| `search-owner` (one per window, M7.4) | Lazily on the first search | Owns `Corpus` + `Session`; coalescing wake channel for requests and walker batches; ingests in ~2 ms slices; publishes snapshots via `WM_APP + 70`; signalled at exit |
| `search-walk-{i}` (4 per search, M7.4) | Search start | `FindFirstFileExW`, batches ≤ 200 over a bounded channel (8), parents before children, cancel flag + generation; never joined (`is_finished()` only for the `search_walk_stopped` event) |
| `search-match-{i}` / `search-snapshot-{i}` (scoped, M7.3 / M7.4) | Inside one `Session::update` | `std::thread::scope`, ≤ 12 with the calling thread, each takes the next 4096 names until none are left, only above 32 768 candidate distinct names (`Threading::Auto`) |
| `oriel-quick-access` (one STA with pump per process, M7.5) | After the first frame (snapshot first, then the Quick Access read) | Read / pin / unpin verbs; results posted to every window (`WM_APP + 71`); signalled at exit, never joined |
| `oriel-tags` (one per process, M7.6) | After the first frame | `folder-tags.json` load / atomic writes, lazy per-row lookup incl. `desktop.ini`; results via `WM_APP + 72` |
| `oriel-shelf`, `oriel-shelf-save` (M7.7) | After the first frame / on save | Item validation, `ShelfItemsJson` writes off the UI thread |
| `oriel-palette-recent` (M7.8) | On palette execution | `RecentCommandIds` writes off the UI thread |
| `name-index` (one per process, M7.9) | **After** the first frame | Loads `name-index.bin`, USN catch-up (`FSCTL_READ_UNPRIVILEGED_USN_JOURNAL`), watcher batches every 1 s, saves; shutdown < 1 ms, never joined |
| `index-scan-{i}` (4–8, `THREAD_PRIORITY_BELOW_NORMAL`, M7.9) | Index (re)build | HDD (seek penalty) → only after 30 s user idle; default skips (AppData, caches, `node_modules`, `.git`), never follows reparse points |
| `windows-content-search` (M7.9) | First `content:` query | Lazy COM `SystemIndex` OLE DB query (`System.ItemUrl`), cancellable; outside the crawl scope → own 4 MiB UTF-8 fallback scan |

- Name every thread (`std::thread::Builder::new().name("gpu-init".into())`) so dumps and logs are readable.
- Nothing heavy starts before the first frame (GPU driver load holds the loader lock and delays `d2d1.dll`).
- Workers receive **read-only, owned** input (paths as `PathBuf` / `Vec<u16>`, sizes, generation numbers) and send
  owned results back. No shared mutable state with the UI thread except atomics listed below.
- A worker must not panic on bad input; it reports the error in its result (see [Error Handling](./error-handling.md)).
  With `panic = "abort"` a worker panic kills the whole process.

## Channels and wake-ups

The verified pattern (prototypes `list.rs`, `gfx.rs`, `media.rs`):

1. `std::sync::mpsc` channel per worker kind; results carry the request's **generation** (`u64`).
2. After `send`, the worker wakes the UI thread with `PostMessageW(hwnd, WM_APP_<KIND>, …)`.
   The HWND is published to workers through an `AtomicIsize` slot (`HWND_SLOT`, stored with `Release`, loaded with
   `Acquire`; 0 = no window yet → skip the post, the UI drains on creation).
3. Coalesce wake-ups with an `AtomicBool` "posted" flag: set it before posting, clear it on the UI thread before
   draining, so a burst of results produces one message.
4. On `WM_APP_<KIND>` the UI thread drains with `try_recv()` in a loop and **discards results whose generation is
   stale** (folder changed, tile size changed, …).
5. Never `SendMessageW` from a worker to the UI thread (deadlock risk while the UI thread waits on anything).

- `WM_APP + n` constants are defined once per crate next to the code that posts them (`WM_APP_GPU` in render,
  `WM_APP_LOADED` in the loader, …); keep a table in the owning module comment so numbers never collide.
- Registered (cross-process) message names are identity-scoped and come from `oriel_core::identity::CURRENT`
  — see [Identity & Data](./identity-and-data.md).

## Shutdown of workers

- Disconnect by dropping the request `Sender`; a worker exits when `recv()` returns `Err`.
- **Never `join()` a worker on exit** — it may be blocked in `FindFirstFileExW` on a dead network share or in a
  third-party thumbnail handler. Process exit reclaims it. The exit budget is ≤ 200 ms.
- Threads that own COM objects drop them and `CoUninitialize` when their loop ends normally; on process exit they
  are simply abandoned.

## Wrong vs Correct

```rust
// Wrong — enumeration on the UI thread, blocking the message loop
WM_APP_NAV_ADDR => {
    let entries = std::fs::read_dir(&path)?.collect::<Vec<_>>(); // network share: seconds of frozen UI
    app.set_entries(entries);
}
```

```rust
// Correct — post a request, keep pumping; apply only the newest generation
WM_APP_NAV_ADDR => {
    app.generation += 1;
    let _ = app.loader_tx.send((app.generation, path));
}
WM_APP_LOADED => {
    while let Ok(listing) = app.loader_rx.try_recv() {
        if listing.generation == app.generation {
            app.apply(listing);
        }
    }
}
```
