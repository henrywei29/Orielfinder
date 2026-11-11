---
name: OrielFolder rewrite target architecture
description: Technology stack chosen for the rewrite/v2 rebuild and the prototype-verified implementation rules (startup order, GPU, enumeration/sort, rendering, icons, thumbnails)
---

# Rewrite Target Architecture (decided 2026-11-10)

> Applies to all new code on `rewrite/v2`. `architecture.md`, `frontend/` and `backend/` describe the
> **legacy** WinUI 3 / C# app in `legacy/v1/`; do not apply their WinUI-specific rules to new code.
> Behaviour requirements still come from `docs/spec/01–15`. Measured data, tables and the WinUI-workaround
> mapping live in `docs/spec/16-target-architecture.md` — this file only states the rules.

## Decision

| Concern | Choice |
|---|---|
| Language | Rust, `windows` crate (windows-rs) for Win32 / COM; no UI framework |
| Window | Plain Win32 HWND, own message handling |
| Rendering | D3D11 device + DXGI flip-model swap chain (`FLIP_DISCARD`, max frame latency 1, `Present(1, 0)`) + Direct2D 1.1 device context + DirectWrite |
| UI layer | Hand-written, immediate redraw; only visible items are touched; text layouts cached per row |
| Filesystem / Shell | Direct Win32 + Shell COM (`FindFirstFileExW`, `SHGetFileInfoW`, `IShellItemImageFactory`, WIC). No WinRT `StorageFile` |
| Toolchain (decided 2026-11-11) | **MSVC**: `x86_64-pc-windows-msvc` pinned in `rust-toolchain.toml`; Visual Studio Build Tools 2026 with the C++ desktop workload (incl. Windows SDK). GNU was used for prototypes only |
| Distribution (decided 2026-11-11) | **Plain installer + unpackaged exe, no MSIX**: settings/data as plain files under `%LOCALAPPDATA%\OrielFolderDev` (Dev) / `OrielFolder` (release); autostart via `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`; registry written directly under HKCU |
| Icons (D3 / ADR-009, decided 2026-11-11) | **Both**: system icons (Shell image list, as verified in the prototype) are the default; the legacy font icon packs (Remix / Phosphor / Tabler) stay available as a setting. M2 ships system icons; icon packs come with the settings milestone |
| Development directory (decided 2026-11-11) | `D:\project\Orielfolder\oriel-v2` = git worktree of `rewrite/v2`; its `docs\` is a directory junction to `D:\project\Orielfolder\Orielfolder\docs` (git-ignored, one shared copy). The main checkout stays on whatever branch other agents use — do not switch it |

**Why**: user requirement "everything fastest, ignore development cost". Measured: cold start to file list
67–80 ms vs WinUI 2.2–2.9 s; 240 fps scrolling with p99 CPU 1.4 ms/frame. Alternatives rejected: WinUI 3 (XAML
cost, .NET start/GC, extended-title-bar drag cap), Qt, egui/Iced/Slint, Electron/Tauri. **GPUI** is the fallback
option if the hand-written UI layer proves too costly.

## Reference implementation (prototype)

- Location: `D:\project\Orielfolder\prototypes\rust-fastlist` (outside this repo). `src/main.rs` (window,
  drawing, benchmarks), `src/media.rs` (icon + thumbnail threads), `README.md` (usage, all numbers).
- Toolchain on this machine: rustup default `stable-x86_64-pc-windows-gnu` (no Visual Studio installed);
  `windows = "=0.58.0"`; release profile `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`.
- Build output must stay off drive C: `.cargo/config.toml` → `target-dir = "D:/codex/fastlist-target"`.
- Benchmarks: `fastlist.exe <path> --out <file.jsonl> --exit-after-first-frame [--wait-media]
  [--nav "a;b" --nav-repeat N] [--bench-scroll SECONDS --speed DIP_PER_SEC] [--view grid --tile 96]
  [--thumb-mode hybrid|wic|shell] [--gpu default|min|high|warp] [--classic-start]`. Output is one JSON object
  per line (`kind`: `startup`, `startup_visuals`, `nav`, `scroll`). All times are ms since OS process creation.

---

## Scenario: Startup order

### 1. Scope / Trigger
Cold start is the top user-visible metric; three platform costs (GPU driver load ~230 ms, window activation
~50 ms, DLL loader-lock contention) were measured and must be kept off the first-frame path.

### 2. Signatures (prototype)
- `spawn_loader(show_hidden) -> (Sender<(u64, String)>, Receiver<Listing>)` — started on the first line of `main`.
- `Gfx::new_soft(hwnd, dpi)` — `ID2D1Factory1::CreateDCRenderTarget` with `D2D1_RENDER_TARGET_TYPE_SOFTWARE`, cast to `ID2D1DeviceContext`.
- `spawn_gpu_init(mode) -> Receiver<(Result<ID3D11Device>, f64)>`; `Gfx::upgrade(d3d)` builds D2D device context + swap chain.
- `media::start(hwnd, WM_APP_MEDIA, threads, mode)`.

### 3. Contracts (required order)
1. `main`: start folder enumeration thread and send the first request.
2. Create window (not shown), create **software** D2D target and DirectWrite formats.
3. `ShowWindow(hwnd, SW_SHOWNOACTIVATE)`; draw the first frame with the software target into the window DC.
4. **After** the first frame: start GPU device creation thread and icon/thumbnail threads.
5. `SetForegroundWindow(hwnd)` + `SetFocus(hwnd)`.
6. On `WM_APP_GPU`: `Gfx::upgrade`; drop every `ID2D1Bitmap` (they belong to the old device) and re-upload lazily from CPU pixels; text layouts are device-independent and are kept.

### 4. Validation & Error Matrix
| Condition | Required behaviour |
|---|---|
| D3D11 device creation fails | Keep the software target, keep running, show status; never blank or crash |
| `Gfx::upgrade` fails | Same as above |
| `DXGI_ERROR_DEVICE_REMOVED/RESET` (not yet implemented) | Recreate device; fall back to WARP if that fails |
| First folder read fails | First frame still shows; header shows the error text; list empty |

### 5. Good / Base / Bad
- Good: first rows 67–80 ms, keyboard at 122–171 ms, GPU swap at ~300–340 ms (measured).
- Base: GPU unavailable → software rendering only (correct, slower redraw, no vsync).
- Bad: GPU device created before/concurrently with the first frame → first rows 306–354 ms (measured).

### 6. Tests Required
- `--exit-after-first-frame` × ≥5 runs; assert `first_rows_ms` p50 ≤ 150 and `activated_ms` ≤ 250 (proposed targets, pending user confirmation).
- `--gpu warp` and a simulated device failure path must still produce a `startup` line.

### 7. Wrong vs Correct
#### Wrong
```rust
let gpu_rx = spawn_gpu_init(mode);          // driver load holds the loader lock...
let g = Gfx::new_soft(hwnd, dpi)?;          // ...so d2d1.dll load here blocks ~220 ms
ShowWindow(hwnd, SW_SHOW);                  // activation (IME/TSF) adds ~50 ms before the first paint
```
#### Correct
```rust
let g = Gfx::new_soft(hwnd, dpi)?;
ShowWindow(hwnd, SW_SHOWNOACTIVATE);
app.render()?;                              // first frame on screen
app.gpu_rx = Some(spawn_gpu_init(mode));    // heavy DLLs only after the first frame
SetForegroundWindow(hwnd); SetFocus(hwnd);
```

---

## Scenario: GPU adapter selection

- **Rule**: render on the adapter that drives the window's monitor. On this machine (display on the RTX 4060)
  the iGPU (`DXGI_GPU_PREFERENCE_MINIMUM_POWER`) created its device in 58–88 ms but the first GPU frame took
  362–1098 ms (cross-adapter present). WARP creates in 20–28 ms and is the fallback.
- **Design to implement** (not in prototype yet): pick adapter via `MonitorFromWindow` +
  `IDXGIFactory::EnumAdapters` / `EnumOutputs`; rebuild device + swap chain when the window moves to a monitor on
  another adapter or on `WM_DISPLAYCHANGE`; settings offer power-saving / high-performance / software (WARP);
  software first frame in every mode. Full design: prototype `README.md` § 显卡选择设计.

---

## Scenario: Custom frame (own title bar) and Win11 Snap Layouts

### 1. Scope / Trigger
The main window draws its own title bar (tabs in the caption) but must keep native behaviour: resize borders,
Aero snap, and the Win11 Snap Layouts flyout when hovering the maximize button. Verified 2026-11-10 in
`D:\project\Orielfolder\prototypes\m0-shell` (fix by Codex, reviewed by Claude, flyout confirmed by the user by hand).

### 2. Signatures (prototype `src/main.rs`)
- `CreateWindowExW(.., WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, ..)` then
  `SetWindowPos(hwnd, 0, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED)`.
- `wndproc`: `WM_NCCALCSIZE`, `WM_NCHITTEST`, `WM_NCMOUSEMOVE`, `WM_NCMOUSELEAVE`, `WM_NCLBUTTONDOWN`, `WM_NCLBUTTONUP`.

### 3. Contracts
- `WM_NCCALCSIZE` (wParam ≠ 0): save the proposed top, call `DefWindowProcW` (it computes left/right/bottom
  borders), restore the top (when maximized, inset the top by the side-border thickness). Client area therefore
  starts at the window's top edge.
- `SWP_FRAMECHANGED` right after creation is **required**: the custom `WM_NCCALCSIZE` only acts when wParam ≠ 0,
  so without it the window keeps the native caption.
- `WM_NCHITTEST`: keep `DefWindowProcW`'s left/right/bottom resize answers; then pure geometry from
  `GetClientRect` + `GetDpiForWindow` (no app-state borrow, the message is re-entrant): top resize band when not
  maximized, `HTMINBUTTON` / **`HTMAXBUTTON`** / `HTCLOSE` over the drawn buttons, `HTCLIENT` over tabs,
  `HTCAPTION` over the rest of the title bar.
- `WM_NCMOUSEMOVE` / `WM_NCMOUSELEAVE`: update hover state, mark dirty, then **forward to `DefWindowProcW`**
  (its hover tracking drives the flyout). No own `TrackMouseEvent` for non-client.
- `WM_NCLBUTTONDOWN` / `WM_NCLBUTTONUP` on caption buttons: handle pressed state / min / max-restore / close and
  return 0 (so DefWindowProc never paints classic buttons).
- Title-bar right-click (system menu): because the client area starts at y = 0, `DefWindowProcW(WM_CONTEXTMENU)`
  treats the point as client area and shows nothing. On `WM_NCRBUTTONUP` / mouse `WM_CONTEXTMENU` over `HTCAPTION`,
  show `GetSystemMenu(hwnd, FALSE)` yourself (`EnableMenuItem` for the current zoom state) with
  `TrackPopupMenu(TPM_RETURNCMD | TPM_RIGHTBUTTON)` and `PostMessageW(WM_SYSCOMMAND, cmd)`. `Alt+Space` keeps working
  through DefWindowProc.
- **Never call `DwmExtendFrameIntoClientArea` on this window** (not even `cyTopHeight = 1`). Win11 still draws the
  border, rounded corners and shadow without it (user-verified). Consequence: no Mica showing through — fine, the
  legacy UI was opaque anyway (`docs/spec/12` § Mica 背景).

### 4. Validation & Error Matrix
| Condition | Result |
|---|---|
| `DwmExtendFrameIntoClientArea` called on the custom frame | Snap Layouts flyout never appears (V2–V11, V17) |
| … plus `DwmDefWindowProc` first in the wndproc | Still no flyout (V17) — not a fix |
| No `SWP_FRAMECHANGED` after creation | Native caption stays visible; a test window "passes" but proves nothing |
| `WM_NCHITTEST` borrows app state | Re-entrant hit tests may fall back to `HTCLIENT` and break hover |

### 5. Good / Base / Bad
- Good: custom frame as above, no frame extension → flyout appears; close hover red, min/max hover light; border
  and shadow normal (prototype after fix, exe 2026-11-10 21:34).
- Base: system caption (`snaptest` V0) — flyout works but no tabs in the caption.
- Bad: custom frame + `DwmExtendFrameIntoClientArea(top=1)` (prototype before fix).

### 6. Tests Required
- Manual: hover the maximize button 1–2 s → flyout; hover close → red. Automated detection did **not** work: the
  flyout is not a new top-level window (EnumWindows diff saw nothing even for Notepad), Codex's sandbox cannot
  call `GetCursorPos`, and moving the user's real cursor is intrusive.
- Regression ladder: prototype `src/bin/snaptest.rs` + `snap-tools\run-variants.ps1 [-IncludeExtraRungs]
  [-Variants …]` / `close-variants.ps1` (one process per variant, each adds one feature). A variant only counts if its
  close button does NOT turn red on hover (red = native caption still active).
- Drag rate (measured 2026-11-11 with `D:\codex\Orielfolder-dev\window-drag-stutter-20261106\drag-sampler.ps1` +
  `rate.py`): prototype 417 moves/s, interval p50 2.1 / p99 5.6 ms, 0 freezes, lag p50 1 px; Explorer 244 moves/s in
  the same session. The app must do no work per move (`WM_WINDOWPOSCHANGED` only checks for a monitor change).

### 7. Wrong vs Correct
#### Wrong
```rust
let margins = MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 };
let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);   // "for a nicer border" — kills Snap Layouts
SetWindowPos(hwnd, .., SWP_FRAMECHANGED | ..);
```
#### Correct
```rust
// No DWM frame extension on the custom-frame window (suppresses the Win11 Snap Layouts flyout).
SetWindowPos(hwnd, .., SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
```

Evidence: task `11-10-m0-risk-validation` (`handoff.md` checkpoint 2026-11-10 21:45,
`research/m0-snap-layouts-fix.md`) and prototype `snap-tools\notes.md` / `results.jsonl`.

---

## Scenario: M0 platform rules (text input, Shell, OLE, device loss, shutdown)

All verified by the user by hand on 2026-11-11 in `prototypes\m0-shell` (task `11-10-m0-risk-validation`), unless
marked otherwise. The round-1 automated probes alone were **not** reliable (they reported Snap Layouts and Shift+F10
as working while both were broken) — every UI-facing rule here needs a human check.

### Text input (IME)
- Native `EDIT` child windows (`WS_CHILD | WS_BORDER | ES_AUTOHSCROLL`) over the flip swap chain, parent has
  `WS_CLIPCHILDREN`; font from `CreateFontIndirectW` at window DPI, recreated on `WM_DPICHANGED`. Microsoft Pinyin
  composes inline, candidate window sits next to the box, Enter commits, Esc clears the composition (F2 rename box
  and Ctrl+L address bar). No own TSF needed for M1.

### Shell context menu
- `SHParseDisplayName` → `SHBindToParent` → `GetUIObjectOf(IContextMenu)`, prefer `IContextMenu3`; `TrackPopupMenuEx`
  on the UI thread (STA via `OleInitialize`) and forward `WM_INITMENUPOPUP` / `WM_DRAWITEM` / `WM_MEASUREITEM` /
  `WM_MENUCHAR` to `HandleMenuMsg2` so submenus get their icons. `DestroyMenu` on every path, including a failed
  `QueryContextMenu`.
- Keyboard: handle **`WM_CONTEXTMENU` with `lParam == -1`** (selected item, menu next to it). F10 arrives as
  `WM_SYSKEYDOWN`, so a `WM_KEYDOWN` check for Shift+F10 is dead code; forward `VK_APPS` `WM_KEYDOWN` to
  `DefWindowProcW`, which then sends `WM_CONTEXTMENU`. Mouse right-click on items is handled on `WM_RBUTTONUP`
  (return 0) so one action never opens two menus. Shift+F10 currently shows the extended menu (Shift is held) —
  undecided whether to match Explorer.
- Latency: cold open 1224–1673 ms (third-party extensions load), warm 215–735 ms → pre-warm on a background STA and
  never block input while the menu is being built.
- Never call `OleSetClipboard` / `QueryContextMenu` while handling an incoming cross-process `SendMessage`
  (`RPC_E_CANTCALLOUT_ININPUTSYNCCALL`); `PostMessageW` the work to the message loop instead.

### OLE drag-drop and clipboard
- Drop target (`RegisterDragDrop`, Rust `#[implement(IDropTarget)]`, `CF_HDROP`): report **`DROPEFFECT_COPY` only**
  unless the app really performs the move. Returning `DROPEFFECT_MOVE` without moving lets a Shell source delete the
  originals (unoptimized move) → data loss.
- Drag source: `GetUIObjectOf(IDataObject)` + `SHDoDragDrop` (drag image comes for free; Explorer performs the copy).
- Clipboard: Ctrl+C → `OleSetClipboard(shell IDataObject)`, `OleFlushClipboard` on `WM_DESTROY`; Ctrl+V →
  `OleGetClipboard` → `CF_HDROP`. Both directions with Explorer verified.

### Device loss and swap-chain recreation
- One swap chain per HWND: before `CreateSwapChainForHwnd` on the same window, release **every** reference to the
  old D2D device context, brushes, target bitmap and swap chain (also clones held by the render function), else
  `DXGI_ERROR_INVALID_CALL`.
- Any `EndDraw` / `Present` / `ResizeBuffers` failure goes through one handler: log HRESULT +
  `GetDeviceRemovedReason`, rebuild device + swap chain (WARP fallback), mark dirty and `InvalidateRect`; on failure
  log and stop retrying (no redraw loop).
- Testing: `Win+Ctrl+Shift+B` did **not** remove the app's device on this machine. Use a debug-only injection hook
  (prototype: Ctrl+F9 makes the next Present report `DXGI_ERROR_DEVICE_REMOVED`) — verified: `device_lost` →
  `device_recovery`, window keeps drawing. A real kernel TDR (`dxcap -forcetdr`) and a physical cross-GPU monitor move
  are **not verified** (need Graphics Tools / a two-GPU machine).

### Shutdown order
- After the message loop ends, take the app state out of the thread-local and drop it **explicitly on the UI thread**:
  `ClearState` + `Flush` on the D3D context → unbind D2D target → brushes / DC → swap chain → D2D device → D3D device
  → factories; disconnect worker channels (drop the loader's request sender, never join a possibly blocked thread);
  `RevokeDragDrop` + `OleFlushClipboard` in `WM_DESTROY`; `OleUninitialize` last (only if `OleInitialize` succeeded).
- Leaving graphics objects to thread-local / process teardown made exit take 3.5–4.5 s with exit code `0xC000000D`;
  with the explicit order WM_CLOSE → process exit is 40–108 ms, exit code 0 (D3D device release ≈ 11–19 ms is the
  largest step). Measure with `--exit-after-ms N` + `--out` (shutdown JSONL per step).

---

## Scenario: Folder enumeration and sort

### Contracts
- Enumerate on a background thread with
  `FindFirstFileExW(pattern, FindExInfoBasic, &mut WIN32_FIND_DATAW, FindExSearchNameMatch, None, FIND_FIRST_EX_LARGE_FETCH)`;
  skip `.`/`..`; hidden items skipped unless "show hidden".
- Every request carries a generation number; the loader drains its queue and serves only the newest request;
  the UI discards results whose generation is stale.
- Sort: folders first, then natural order identical to `StrCmpLogicalW`, implemented with **one sort key per name**:
  `LCMapStringEx(NULL /*user default locale*/, LCMAP_SORTKEY | NORM_IGNORECASE | SORT_DIGITSASNUMBERS, ...)`,
  byte-compare keys; generate keys on multiple threads when n ≥ 4000.

### Validation
- `FASTLIST_VERIFY_SORT=1` makes the prototype count adjacent pairs that `StrCmpLogicalW` would order
  differently (`sort_mismatch_total`); must be 0. Verified 0 over 21 opens of 7 folders.

### Wrong vs Correct
- Wrong: `entries.sort_by(|a, b| StrCmpLogicalW(a, b))` — 24,611 items: 101–107 ms.
- Correct: precomputed `LCMapStringEx` keys — 11.9–14.5 ms, same order.

### Still required from legacy behaviour (not in prototype)
Folder content cache, file-system watcher, cloud/Git badges, cancellation semantics — see
`docs/spec/13-background-performance.md` § 文件夹加载流水线.

---

## Scenario: Rendering and virtualisation

- Compute the visible index range from scroll offset every frame; build/draw only those items.
- Cache `IDWriteTextLayout` per row; keep only ±200 rows around the viewport; rebuild when the column width changes.
- Draw only when dirty / animating / benchmarking; otherwise block in `GetMessageW`.
- `WM_SIZE`: `ResizeBuffers` and redraw inside the handler (live resize stays smooth).
- **Window-proc re-entrancy**: app state lives in a `thread_local! RefCell`; every message handler uses
  `try_borrow_mut` and falls back to `DefWindowProcW`, because `SetCapture`/`ReleaseCapture`/`SetWindowPos`/
  `ShowWindow` re-enter the window proc synchronously. Never call those while holding the borrow if the handler
  needs the state again.
- Legacy "unchanged → no write" rules (row layout zero-write, stripe write-once) are satisfied by design; keep the
  intent: no work for invisible items, no rebuilding unchanged layouts.
- Measured: 240 fps, frame interval p99 4.56 ms, CPU/frame p99 1.44 ms, 0 missed frames (System32, 6000 DIP/s).

---

## Scenario: System icons

- One STA thread. `SHGetFileInfoW(SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES)` with a dummy name per
  extension (no disk access, once per type). Per-file lookup (no `USEFILEATTRIBUTES`) for
  `exe lnk ico url cur ani msi scr appref-ms` and for folders with READONLY or SYSTEM attribute (possible
  `desktop.ini` icon); show the generic type icon while the per-file lookup is pending.
- Render each (index, pixel size) once: `SHGetImageList` (≤16 → SMALL, ≤32 → LARGE, ≤48 → EXTRALARGE, else JUMBO)
  → `IImageList::GetIcon(ILD_TRANSPARENT)` → WIC `CreateBitmapFromHICON` → `GUID_WICPixelFormat32bppPBGRA`.
- Error matrix: per-file lookup fails → keep generic icon (`row_icon = -3`), never retry in a loop.

---

## Scenario: Thumbnails

### 2. Signatures
- `media::ThumbMode { Shell, Wic, Hybrid }` — default **Hybrid**.
- `ThumbQueue::set(key_gen: u64, px: u32, items: Vec<(row, Arc<Vec<u16>>)>)` — replaces pending work.
- `MediaRes::Thumb { key_gen, row, img: Option<Img>, ms, src }` — `src`: 0 shell generated, 1 Windows cache hit, 2 WIC.

### 3. Contracts
- 4 STA threads, `THREAD_PRIORITY_BELOW_NORMAL`, started after the first frame.
- Hybrid order for image extensions (`jpg jpeg jpe jfif png bmp dib gif tif tiff ico webp heic heif avif jxr wdp`):
  1. `IShellItemImageFactory::GetImage(size, SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY)` — Windows cache only;
  2. WIC decode: `CreateDecoderFromFilename` → frame 0 → if `IWICBitmapSourceTransform` is available pick the
     largest DCT scale k ∈ {8,4,2} that still covers the target, `GetClosestSize`, `CopyPixels` at reduced size
     (formats 24bppBGR / 32bppBGR(A) / 8bppGray only) → Fant scaler to fit `px × px` (never upscale) →
     EXIF orientation from `/app1/ifd/{ushort=274}` or `/ifd/{ushort=274}` via `IWICBitmapFlipRotator`
     (2 FlipH, 3 R180, 4 FlipV, 5 R270|FlipH, 6 R90, 7 R90|FlipH, 8 R270) → PBGRA;
  3. `GetImage(size, SIIGBF_THUMBNAILONLY)` (shell generates).
  Other types go straight to step 3.
- Each thread does one `SIIGBF_INCACHEONLY` lookup at start-up (prewarm, saves ~60–70 ms on the first folder).
- Queue priority: visible range → one screen below → half a screen above. The UI calls `set` only when that range
  or `thumb_gen` changes; items scrolled away are dropped before any I/O; in-flight items finish.
  `thumb_gen` increments on folder change and tile-size change; stale results are discarded.
- Upload: at most **16** `ID2D1DeviceContext::CreateBitmap` per frame (`UPLOADS_PER_FRAME`); a frame that hit the
  budget schedules another frame.
- Memory: CPU pixel copy kept per thumbnail (needed after device change); evict least-recently-drawn
  thumbnails outside the viewport when total > 192 MB (`THUMB_BUDGET`) down to 70 %.

### 4. Validation & Error Matrix
| Condition | Behaviour |
|---|---|
| Not in Windows cache | WIC decode |
| WIC decode fails / unsupported codec | Shell generates |
| Shell fails / no thumbnail handler | State "none": show type icon, never re-request |
| Thumbnail alpha all 0 | Treat as opaque (set alpha 255) |
| Result for old `thumb_gen` | Discard |

### 5. Good / Base / Bad (visible ~48 thumbnails, tile 96)
- Good: hybrid, 1080p, Windows cache empty 94 ms; cache warm ~50 ms; 12 MP cold 191 ms / warm 52 ms.
- Base: shell only, warm cache 42 ms (but cold 467 ms / 12 MP 696 ms).
- Bad: WIC only on large photos already in the Windows cache: 137–144 ms (decodes every time).

### 6. Tests Required
- Orientation: 8 JPEGs with EXIF orientation 1..8 (`D:\codex\fastlist-bench\make-orient.ps1`); WIC grid
  screenshot must match the shell-mode screenshot for all eight.
- Cold/warm: fresh photo sets from `D:\codex\fastlist-bench\make-photos.ps1` (a set is only "cold" for the shell
  cache once); `--view grid --wait-media --nav <set>` → `visuals_ms`; `--bench-scroll 8 --speed 6000` →
  `placeholder_pct` must be 0 for hybrid on 1080p.

### 7. Wrong vs Correct
- Wrong: always `GetImage(SIIGBF_THUMBNAILONLY)` — cold 1080p ~22 ms/thumb, 51 % placeholders when flinging.
- Wrong: always WIC — large cached photos decode again (~8.4 ms/thumb vs 2.2 ms from the Windows cache).
- Correct: hybrid as above.

### Open items
- Third-party thumbnail handlers (video/PDF/Office) still load in-process → move to an isolated process
  (legacy did this for all thumbnails, see `docs/spec/13` § 缩略图隔离 worker 进程).
- Drop the CPU pixel copy after upload to save memory.

---

## Performance budgets (adopted by the user 2026-11-11 — acceptance thresholds for every milestone)

| Metric | Budget |
|---|---|
| Cold start → file list visible | ≤ 150 ms |
| Window accepts keyboard | ≤ 250 ms |
| WM_CLOSE → process exit | ≤ 200 ms, exit code 0 |
| Open folder with 5k items → on screen | ≤ 16 ms; 25k items ≤ 80 ms |
| Scrolling | CPU p99 ≤ 4 ms/frame; no missed frames in normal scrolling |
| Visible thumbnails (1080p, tile 96) | cold ≤ 150 ms, warm ≤ 60 ms |
| Window drag | app does no work per move; rate not below Explorer in the same session |
| Memory without thumbnails | ≤ 150 MB working set |
| Shell context menu | UI never blocks while it opens; warm open ≤ 300 ms |
| Search, first results | ≤ 200 ms |

Milestone order, per-milestone test lists and the regression baseline: `docs/development-plan.md`.

---

## Common Mistakes

### Common Mistake: Screenshotting the prototype with `CopyFromScreen`
**Symptom**: the capture contained another (private) application window, because the prototype window was
not in front. **Fix / Prevention**: capture only the target window with
`PrintWindow(hwnd, hdc, PW_CLIENTONLY | PW_RENDERFULLCONTENT)` — `D:\codex\fastlist-bench\capture.ps1`.
Never capture screen regions.

### Common Mistake: Benchmarking the user's installed WinUI app
The release OrielFolder is usually running and is single-instance; launching it with a path adds tabs to the
user's session. Read its `[Perf]` lines from
`%LOCALAPPDATA%\Packages\OrielFolder.Desktop_zd9dpwnktq3x8\LocalState\Logs\Span_Debug_*.log` instead.

### Common Mistake: Extending the DWM frame on the custom title bar
**Symptom**: Win11 Snap Layouts flyout never appears on the drawn maximize button although `WM_NCHITTEST` returns
`HTMAXBUTTON`. **Cause**: `DwmExtendFrameIntoClientArea` (even 1 px) on the custom-frame window. **Fix**: remove it
(see Scenario: Custom frame). **Prevention**: do not add workarounds (layered child buttons over the max button,
MSAA/UIA hit-test tricks, `DwmDefWindowProc`) — they were tried in m0-shell and did not help.

### Gotcha: "cold" in the prototype numbers
Generated test files sit in the OS file cache; "cold" means only "not in the Windows thumbnail cache".
HDD / network-share latency is not measured yet.

---

## Not yet verified / undecided

M0 is complete (2026-11-11, see Scenario: Custom frame and Scenario: M0 platform rules) except: physical cross-GPU
monitor move (needs monitors on two GPUs; the spacedesk display here is rendered by the same RTX 4060) and a real
kernel TDR (`dxcap -forcetdr`, needs Graphics Tools). UI Automation beyond the window name (Narrator reads only the
window title; list items are M8 work); high contrast; Miller columns, tabs, multi-pane; preview (WebView2 or not); OtterZip via FFI;
FTP/SFTP/WSL libraries; installer tool (Inno Setup or other, M10); crash reporting with `panic = "abort"`;
new test system (the ~78 legacy PowerShell tests extract C# source and cannot be reused);
DirectWrite first-use cost (~18–23 ms on the first frame; background warm-up did not help).
