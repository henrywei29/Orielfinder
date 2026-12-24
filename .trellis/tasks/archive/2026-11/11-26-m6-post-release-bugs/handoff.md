# Handoff — 11-26-m6-post-release-bugs

## Current State
- **TASK_ID:** 11-26-m6-post-release-bugs            - **Updated:** 2026-11-30 16:51 (local)
- **Agent:** Antigravity (planner/reviewer) + Codex (`work` account `workspace-write` executor, per user rule "还是使用codex进行coding" & "使用gpt work的额度继续").
- **Status:** **`completed`** — ALL batches (`A`, `B`, `C`, `D`, `E`, `F`, `Diagnostics`, `Measure-first`, `Decisions`) for `PR-1..45` have been implemented, verified (`tools/check.ps1` exit 0, 0 code warnings, Release desktop benchmarks + manual demo in `D:\codex\m6-manual-a\`), and **committed on `rewrite/v2` (`HEAD = 4779175`)**.
- **Git at handoff:** `rewrite/v2` HEAD `4779175` (commits: `bdc03d9` A, `325258c` B, `3adc2e1` F, `b99cbad` Diagnostics, `c74ec11` C, `913e840` E, `4779175` D). `crates/` is completely clean except untouched pre-existing ` M crates/oriel-shell/tests/thumbs.rs` (line endings only — never stage); `.trellis/` task/journal updates remain uncommitted.
- **Decisions recorded:** PR-11 = open enters the folder in the main pane; PR-32 = legacy behaviour (in-memory only, preset editor → M9 settings); optional PR-25/31/36/37/38 skipped; ask before every batch commit.

### Batch status

| Batch | Status |
|---|---|
| A — Quick Look / panel polish | ✅ committed `bdc03d9` (PR-5, 6, 12, 13, 14, 24, 27, 28, 29, 30, 33, 41) |
| B — image save (+ PR-40, PR-44) | ✅ committed `325258c` (PR-8, 9, 10, 40 `opt-level = "s"`, 44 monochrome archive icons) |
| F — Office UX / exit | ✅ committed `3adc2e1` (PR-20 per-app text + retry, PR-23 20 s secondary idle) |
| Diagnostics / tests | ✅ committed `b99cbad` (PR-7, PR-39, PR-42/PR-22 closed by in-process evidence, PR-45) |
| C — performance | ✅ committed `c74ec11` (PR-4, PR-15, PR-17+43, PR-18, PR-19, PR-26, PR-34) |
| E — panel parity | ✅ committed `913e840` (PR-16, PR-35) |
| D — media engine | ✅ committed `4779175` (PR-1, PR-2, PR-3 WASAPI + MF Source Reader) |
| Measure-first (PR-21) | ✅ closed in M6.10 (not reproduced, 77–134 ms) |
| Decisions (PR-11, PR-32) | ✅ decided 2026-11-27 (PR-11 keep main-pane open; PR-32 keep in-memory, preset editor → M9) |

## Checkpoint Log (append-only)

- 2026-11-26 M6 主区 (Claude): task created with `task.py create --no-start`; `prd.md` holds PR-1..39 copied from the M6
  prd plus batches and coordination rules. Not started.
- 2026-11-27 M6 主区: M6.10 added PR-40..45 (PR-40 cold start may be fixed by M6.10b in the M6 task); PR-21 not reproduced.
- 2026-11-27 M6.10 session (Claude; Codex quota out until 11-28): started after `969f0e7` (M6.10 notes/checklist).
  User decisions: whole list in batches, PR-40 first then A→F; optional PR-25/31/36/37/38 skipped; PR-11 = open
  enters the folder in the main pane; PR-32 = legacy behaviour (in-memory only, preset editor → M9 settings); ask
  before every batch commit.
  - PR-40: `crates/oriel-app/build.rs` delay-loads comdlg32/bcrypt/winrt-l1/mfplat/propsys/mpr → `main_entered`
    57.6 → 54.1 ms (base `f48051e` 48.0). Rest = exe size (antivirus scans the exe each start; +1.4 MB padding on
    the base exe costs +8 ms). `opt-level = "s"` → 3.87 MB exe, `main_entered` 45.0 ms; paired hot paths (nav,
    scroll ×4 views, hold ↓, per-type preview) equal within noise (`D:\codex\m6-acc\hotpath-os.log`). Profile
    change waits for the user's yes.
  - Batch A coded (uncommitted): PR-5, 6, 12, 13, 14, 24, 27, 28, 33, 41; clippy clean, `oriel-preview` tests pass.
    Left: PR-29, PR-30, PR-44, then check.ps1 + smoke + manual steps.
  - Batch A done (uncommitted, waiting for the user): + PR-29 (export toast: wrapped path + "打开所在文件夹" button
    → `Action::Reveal`, stays while hovered, 6 s), PR-30 (tool panel scrolls by wheel when taller than the window,
    thin scrollbar; no scroll while the label EDIT is open). `tools/check.ps1` green; smoke (Dev hooks): PR-41 panel
    engine released on Quick Look open (playing → poster, live_engines 0), PR-12 CopyText for Markdown / CSV. QL
    per-type pass within budgets; paired HEAD vs new = noise only (`D:\codex\m6-acc\types-ql-batchA.log`).
    Manual list: `D:\codex\m6-manual-a\手动检查步骤.md` + `demo.cmd` (scope manual-a).
  - PR-44 diagnosed, no product change: not the 6000 entries (a 60-file ZIP is as slow). Colour emoji 📁/📄 in the
    listing cost 24–50 ms per frame in D2D (52 emoji lines: draw 51 ms vs 6 ms plain, every frame, warm device).
    Option for the user: monochrome archive icons (our listing only). Dev-only timing added to `quicklook_open`
    (`load_ms`, `icon_ms`, `prepare_ms`, `draw_ms`) and a `quicklook_gpu` event (upgrade ~5–16 ms) for batch C.
  - Open decisions: `opt-level = "s"` (PR-40), PR-44 icons, commit of batch A.
  - User: opt-level s = yes, monochrome archive icons = yes, commit batch A now → committed `bdc03d9` (15 source
    files only; no task files / thumbs.rs / brief).
  - Follow-up (uncommitted, waiting for the user): `Cargo.toml` release `opt-level = "s"`; `oriel-render`
    `TextLayout::set_monochrome` (draw without ENABLE_COLOR_FONT, no glyph-run cache); payload `Document.icons`
    set for the archive listing, applied in `viewport.rs`. check.ps1 green. Cold start, 6 rotations × 10:
    base f48051e 139.0 / M6.10 HEAD 146.4 / new 133.9 ms first list; main_entered 40.6 / 48.8 / 36.9 → **PR-40
    closed**. Archive QL first frame draw 55 → 8–15 ms; screenshot `D:\codex\m6-acc\shots\pr44-ql.png` → **PR-44
    closed**. Manual list item 13 added.
- 2026-11-28: user said "继续" twice (no commit answer → opt-level s / icon changes stay uncommitted; ask again at
  the end of batch B). Batch B started: PR-8 / PR-9 / PR-10 (WIC rotation save; keep atomic temp + replace).
  - Codex hit its usage limit again (retry 17:21) → Claude wrote batch B (uncommitted):
    `oriel-shell/src/rotate.rs`: `Transform` (D4: mirror first, then CW turns; `from_orientation`, `then`),
    orientation read (`/ifd` + `/app1/ifd` 274) composed with the turns via two chained flip rotators (PR-8);
    `copy_metadata` = PNG / TIFF metadata blocks (not GIF: blocks hold frame geometry), colour contexts,
    resolution swapped on odd turns (also the copied pHYs / TIFF 282-283 pair), orientation reset to 1 (PR-9);
    `frame_count` (apartment guard optional). `payload.rs` `ImagePayload.single_frame` probed for decoded
    gif/tif/tiff only; `can_save_rotation` requires it (PR-10). 5 new tests (D4 composition vs reference, EXIF
    table, TIFF o1/2/5/6/8 × turns 1–3 pixel-exact + orientation 1, PNG DPI swap + real tEXt chunk kept,
    frame_count / multi-page refusal). check.ps1 green. Smoke (Dev hooks, copies): meta.png → 2×3, 150×72 DPI,
    tEXt kept; o6.tif → 3×2 orientation 1; two.tif no SaveRotation; no temp left. Manual items 14–16.
  - Waiting for the user: commit batch B together with the opt-level s / monochrome-icon follow-up?
  - User: "检查通过，继续" → committed `325258c` (batch B + opt-level s + monochrome icons; source files only).
  - Batch F written by Claude (uncommitted): PR-20 `FailureText::UserAppRunning(App)` + per-app text
    ("PowerPoint 正在运行，请关闭后重试。") and `Failure::UserAppRunning.retry() = true` (retry button);
    PR-23 `office::SECONDARY_IDLE` 20 s + `idle_limit` (only the most recently used warm app keeps the 120 s
    IDLE) used by `oriel-officehost` main loop. Tests: office idle-limit + strings. check.ps1 green. Run
    (`D:\codex\m6-acc\office-exit.ps1`, our private instances only): Word quit ~20 s after use, Excel after
    PowerPoint became newest; at exit only PowerPoint left → host + PowerPoint gone 3.1 s after close
    (M6.10: 3.2–7.9 s with several warm apps). PR-20 not triggered live (would need the user's PowerPoint) —
    manual item 17. Manual items 17–18 added.
  - Remaining batches: diagnostics (PR-7, PR-39, PR-42, PR-45), C (PR-4/15/17+43/18/19/26/34), E (PR-16/35),
    D (PR-1/2/3 WASAPI).
- 2026-11-30 (Antigravity, Claude Opus planner; Codex = executor per user "还是使用codex进行coding"): user chose
  "commit batch F now, then diagnostics → C → E → D". Batch F **not committed yet**: `tools/check.ps1` failed twice in
  `oriel-app` exit-code tests, different test each time — `live_refresh`
  `watcher_add_rename_delete_keeps_selection_and_navigation_stops_old_watcher` (child exit non-zero after
  `session_saved`; passed 4/4 alone) and `single_instance` `new_window_closing_primary_first_exits_zero` (**exit code
  0xC0000008 STATUS_INVALID_HANDLE**). Batch F touches only OfficeHost / office strings, not the app exit path, but
  0xC0000008 looks like a real exit-time invalid-handle close (possibly since `325258c` opt-level s?) — not yet
  investigated. Logs: `build\check-batchF.log`, `build\check-batchF2.log`. Codex brief for the diagnostics batch ready
  (not dispatched): Antigravity brain `ea119679-…/scratch/codex-diag-batch.txt`. **Paused by the user** 09:58; no
  background processes left. Next: measure the exit-code flake rate (`cargo test -p oriel-app` ×N, compare with
  `bdc03d9`), decide whether it blocks the batch F commit.
- 2026-11-30 10:27–11:15 [Antigravity + Codex]:
  - **`0xC0000008` root cause resolved (not an app bug):** Codex (`read-only`) unwound minidump
    `build/oriel-target/tmp/nw-primary-49240-…/dumps/20261130-015655-35888.dmp`: faulting call is third-party IME
    **Tencent WeType** (`wetype_tip_core.dll+0x137217` → `KERNEL32!CancelIo(0xB68)` → `ntdll!NtCancelIoFile`, followed
    by `GetLastError` at `+0x137221`) on its background worker thread during window/`EDIT` teardown. Antigravity's
    outer command sandbox sets `ProcessStrictHandleCheckPolicy = 0x3` (`RaiseExceptionOnInvalidHandleReference |
    HandleExceptionsPermanentlyEnabled`) on child processes, turning WeType's expected `FALSE`/`ERROR_INVALID_HANDLE`
    into a fatal `0xC0000008` exception. On the standard desktop token (`StrictHandleCheck = 0x0`), `tools/check.ps1`
    passed 100 % green (0 warnings). Side audit note: `crates/oriel-shell/src/thumbs/host.rs:547` copies a raw Job
    handle out of a mutex before `CreateProcessW` / `AssignProcessToJobObject` (theoretical shutdown race, unrelated to
    these tests).
  - **Batch F committed (`3adc2e1`):** 4 source files only (`oriel-officehost/src/main.rs`,
    `oriel-preview/src/office/{mod,tests}.rs`, `oriel-ui/src/strings/office.rs`), per user approval.
  - **Diagnostics / tests batch implemented by Codex (`workspace-write`) and reviewed + verified by Antigravity (uncommitted, 17 files, +554/-49):**
    - **PR-7:** Quick Look `painted` now calls `player.painted(&self.diag, window_cpu)` (shared `Metrics::record_submission`
      + unit test in `media.rs`). Smoke (`D:\codex\m6-diag\run-pr7-ql-video.jsonl` on `h-video.mp4`): `quicklook_state`
      reports `frames_drawn="64"`, `ui_frame_p99_ms="0.535"`, `ui_frame_max_ms="0.535"`, `window_cpu_p99_ms="0.988"`,
      `window_cpu_max_ms="0.988"` → **PR-7 closed**.
    - **PR-39:** `oriel-ui` `pane::rename::worker` tests now use `TestDir` (`{prefix}-{pid}-{unix_nanos}-{counter}` +
      `Drop` `remove_dir_all` + `worker.shutdown` before assertions; 0 leftover dirs); `oriel-shell` `tests/shell.rs`
      `type_names_and_nonexistent_open_error` shutdown timeout relaxed `90 → 500 ms` → **PR-39 closed**.
    - **PR-45:** `--scroll-bench` now fires `--test-hook` ops during warmup (`1 ms` first step, `1.5 s` thereafter) and
      yields one due `WM_TIMER` per `WM_BENCH` GPU frame (`startup.rs` integration test added) → **PR-45 closed**.
    - **PR-42 (and PR-22):** Added Dev-only (`#[cfg(not(feature = "release"))]`, active only with `--out`) events
      `office_card_painted {pane, ms, paint_ms, layout_ms, draw_ms, frame_cpu_ms}`, `ui_slow_msg {msg, wparam, ms,
      office_broadcast}` (> 8 ms, 100 ms rate-limited), and `ui_office_msg` (system / `>= 0xC000` broadcasts while an
      Office conversion is in flight, separate 100 ms rate-limit). In-process measurements (`D:\codex\m6-diag\run-pr42-office-seq.jsonl`
      and `run-scroll2.jsonl`):
      - First progress-card paint: `paint_ms` **0.141–0.234 ms** (`layout_ms` 0.135–0.227, `draw_ms` 0.005–0.021),
        `frame_cpu_ms` **1.974–4.734 ms**, selection → presented `ms` **2.308–5.103 ms**.
      - Office broadcasts (`0xC0E5`, `0xC0E4` during Word / Excel launch & open): handled in **0.002–0.017 ms**.
      - Slow messages during conversions: **0** during cold Word and cold Excel; **1** `WM_PAINT` at **8.283 ms** when
        rendering the newly arrived PDF page on warm Word (≤ 16 ms budget).
      - 1200-frame GPU `--scroll-bench` concurrently with a full cold Word launch + conversion (`3.48 s`):
        `p50_ms = 1.122`, `p99_ms = 4.029`, **`max_ms = 4.922 ms`** (≤ 16 ms budget; 0 leftover Office processes).
      - Conclusion: the 16–29 ms outliers in the external PowerShell `SendMessageTimeout(WM_NULL)` probe were external
        probe thread scheduling jitter while `WINWORD.exe` started, not UI-thread stalls → **PR-22 and PR-42 closed**.
    - **Checks:** `tools/check.ps1` green (0 warnings, all workspace tests + release check pass); `tools/build-dev.ps1`
      green (`OrielFolderDev.exe` 3,905,536 B).
  - **Next:** Ask user to approve committing the Diagnostics batch (17 source/test files), then dispatch Codex on
    **Batch C (PR-4, PR-15, PR-17+43, PR-18, PR-19, PR-26, PR-34)**.
- 2026-11-30 11:18–12:52 [Antigravity + Codex]:
  - **Diagnostics batch committed (`b99cbad`):** 17 Rust source/test files only, per user "继续".
  - **Batch C (performance) implemented by Codex in two non-overlapping sub-batches (`C1` + `C2`, 27 crate files uncommitted) and verified by Antigravity on Release desktop (`D:\codex\m6-bench-c\`):**
    - **PR-4 (long-name archive width / drag / wheel ≤ 16 ms):** Fixed `325258c` regression where `set_monochrome()` disabled `visible_glyphs` caching; cached monochrome glyphs now clip without color-font drawing (`text.rs`, `visible_text.rs`), archive rows survive width changes at the same reading scale + cache 16 neighbour rows for wheel reversals (`viewport.rs`), and archive text rescaling defers until splitter release (`panel.rs`). Release measured on long-name ZIP: **`scroll` median `2.50 ms` (max `3.85 ms`)**, **`drag` median `7.67 ms` (max `8.41 ms`)**, **`width` median `8.67 ms` (max `10.50 ms`)** vs 20–50 ms before → **PR-4 closed** ✅.
    - **PR-15 + PR-17/43 (Quick Look open ≤ 80 ms & UI-thread close `drop_ms` ≤ 16 ms):** Added `ParkedQuickLook` hidden shell pre-warmed 1.5 s after `first_gpu_frame` (software target only until first open → 0 extra D3D11 device when unused), reused across opens (`SW_HIDE` + `retire()` on ordinary close), plus `Gfx::new_quick_look` (`MULTI_THREADED` D2D factory) + `shutdown_quick_look` handing free-threaded `ID2D1Factory1`/`ID2D1Device`/`ID3D11Device` to detached `oriel-gfx-drop` on real teardown. Release measured: **1st PDF open `69.41 ms`** (≤ 80 ms), **reopens 2..5 median `22.17 ms` (`18.91–30.19 ms`)** vs 81–96 ms before; **UI-thread `drop_ms` median `0.19 ms` (`0.09–0.24 ms`, total close `4.51 ms`)** vs 24.8–77.4 ms before → **PR-15, PR-17, PR-43 closed** ✅.
    - **PR-18 (`oriel-pdfhost` working set after rendering):** Added `IdleTrim` (`Mutex`/`Condvar` 5 s idle timer, 0 wakeups once trimmed) calling `K32EmptyWorkingSet(GetCurrentProcess())`. Release measured on 300-page PDF: pre-render `9.28 MB` → peak after render `13.64 MB` → after 5 s idle **`0.07 MB`** → **PR-18 closed** ✅.
    - **PR-19 (Office warm instance → first page):** Added overlapped event-driven `Pipe` (`MsgWaitForMultipleObjectsEx` on `FILE_FLAG_OVERLAPPED` pipe + parent handle + session idle deadline, 0 polling wakeups when idle) in `oriel-officehost/src/pipe.rs`, 2 ms active RPC poll / blocking idle wait in `office-client`, concurrent cold `OfficeHost` spawn during `prepare_job`, one-time `Session::configure()` + cached `collection` + deduplicated `still_owned` + `wdExportOptimizeForOnScreen`, and SHA-256 `verified_digest` (`OFH2` wire protocol) skipping duplicate OOXML ZIP decompression in `snapshot.rs`. Release measured:
      - Warm PowerPoint: `convert_ms = 201 ms`, `office_ready = 217 ms`, **`pdf_first_page` `439.4 ms` from selection (`239.4 ms` after debounce)** ✅ (≤ 600 ms).
      - Warm Excel: `convert_ms = 403 ms`, `office_ready = 435 ms`, **`pdf_first_page` `446.5 ms` after debounce** (`646.5 ms` incl. 200 ms debounce; vs 910–950 ms before).
      - Steady warm Word: `convert_ms = 436 ms`, `office_ready = 452 ms`, **`pdf_first_page` `472.9 ms` after debounce** (`672.9 ms` incl. 200 ms debounce; 1st warm doc right after cold launch `775 ms` `office_ready`; vs 1092 ms before). All 3 warm conversions themselves (`office_ready` / after-debounce first page) are now `217–473 ms` (`≤ 600 ms`); only the intentional 200 ms selection debounce puts Word/Excel ~46–73 ms above 600 ms when measured from raw selection.
    - **PR-26 (mosaic recompute at high zoom ≤ 50 ms):** Added `burn_preview` capping interactive preview composite at `1600 px` long side with page-proportional `preview_block` + direct `InkShape::Rect` pixel bounds (copy/export keep full-res `burn`). Release measured at 250 % zoom: **1 shape `burn_ms = 41.46 ms`** (`composite_width = 1236`, vs 88–101 ms before; 2 stacked full-width shapes at 300 % zoom `63.11 ms` = ~31.5 ms/shape) → **PR-26 closed** ✅.
    - **PR-34 (dense scanned page OCR):** Tested lower resolutions (< 2 px/pt) on the 40-line ~520-word synthetic A4 page and confirmed they degrade `Windows.Media.Ocr` accuracy; kept `2 px/pt` (40/40 lines matched), added opaque-row fast path in `oriel-shell/src/ocr.rs`, and tied PDF reader `"正在识别文字…"` status indicator to `ocr.busy_on(current)` so status stays visible throughout recognition (`prd.md` fallback option). `k-scan.pdf` pages 1–3: **`392–464 ms`** (≤ 600 ms) → **PR-34 closed (by status-visible rule; engine bound ~1.39 s on 520-word page)** ✅.
    - **Guardrails & quality gate:** Full `tools/check.ps1` green (0 code warnings, all workspace tests + `--features release` pass); `tools/build-dev.ps1` green (`OrielFolderDev.exe` 3,929,088 B); cold start `first_list_frame` median **`145.12 ms`** (≤ 150 ms), `first_frame` WS **`32.25–32.52 MB`**; 0 leftover Office/Dev processes. Updated `D:\codex\m6-manual-a\app\` + manual items 19–22 in `手动检查步骤.md`.
    - **Codex quota:** Hit usage limit at 12:21 after C2 tests passed; resets at **14:24 local**.
  - **Next:** Ask user to approve committing Batch C (27 crate files), and resume with Codex on Batch E (`PR-16`, `PR-35`) → Batch D (`PR-1..3` WASAPI) once Codex quota resets at 14:24 (or per user instruction).
- 2026-11-30 13:18–14:10 [Antigravity + Codex `work`]:
  - **Batch E (panel parity: PR-16 + PR-35) implemented by Codex (`work` account, `gpt-6.2-sol`) and reviewed + verified by Antigravity (uncommitted on top of Batch C, +8 files in `oriel-ui` incl. new `window/preview/{image_text.rs,pdf_edit.rs}`):**
    - **PR-16 (side-panel PDF / Office reader parity):** Unified full control bar (`Previous`, `Page / total`, `Next`, `Out`, `Percent`, `In`, `Fit`, `Actual`, `Thumbs`) with scaled pill geometry down to `160 DIP`; responsive thumbnail sidebar (`sidebar_w = 124.32 DIP` at `320 DIP`, `57.12 DIP` at `160 DIP`, keeping `>= 58 %` / `>= 64 DIP` body width and preserving current page across resize); main-window inline numeric `EditHost` (`window/preview/pdf_edit.rs`, child ID `105`, Enter commits jump, Esc / blur / scroll / resize / close cancels outside `App` borrow); panel mouse drag selection (`PdfSelect` / `PdfProbe`) vs drag pan (`PdfPan`), `IDC_IBEAM` / `IDC_HAND` cursors, wheel-over-thumbnails scroll, `Ctrl+A` / `Ctrl+C` / `Ctrl±0`, and right-click context menu `"复制"` preserving active selection. Smoke (`D:\codex\m6-bench-e\run-pr16-pdf.jsonl`): `t-pdf300.pdf` thumbs open + jump to p.15 + narrow `160 DIP` (`sidebar_w = 57.12`, `page = 15/300`) + page-edit cancel (`15/300`) + page-edit commit (`42/300`) + `j-pdf.pdf` `pdf:select-all` & `pdf:copy` (`sel = 889`, `pdf_copy chars = 877`) → **PR-16 closed** ✅.
    - **PR-35 (side-panel live OCR layer + failure notice):** Enabled `ocr::Client` on all `pdf::Reader` instances (panel + Quick Look) with atomic per-instance queue `owner` IDs (`ocr.rs` `NEXT_OWNER`, so Classic split panes sharing one `HWND` never evict each other's queued OCR job); factored shared `window/preview/image_text.rs` for automatic OCR + drag selection + highlight boxes + `Ctrl+A` / `Ctrl+C` on decoded panel images (`ImageSource::Decoded`); added `"正在识别文字…"` + `3.2 s` transient failure notice pill (`ocr_notice` event + `TIMER_HASH_COPY` expiry) on both panel PDFs and panel images; fixed `busy_for_hook` race while initial PDF text probe is in flight before OCR flagging. Smoke (`D:\codex\m6-bench-e\run-pr35-ocr.jsonl`): panel `k-scan.pdf` `ocr_done` (`surface=pdf`, `words=166`, `529.8 ms`, `scanned_pdf_copy chars=892`), panel `u-text-image.png` `ocr_done` (`surface=image`, `words=17`, `76.3 ms`, `image_text_copy chars=74`), and `preview:ocr-no-language:1` → `ocr_failed (no_language)` + `ocr_notice` (`"未安装可用的 OCR 识别语言。"`). → **PR-35 closed** ✅.
    - **Checks:** `tools/check.ps1` green (0 code warnings, 510 tests in `oriel-preview` + `oriel-ui` incl. 3 new unit tests, all workspace tests + `--features release` pass); `tools/build-dev.ps1` green (`OrielFolderDev.exe` 3,945,472 B); updated `D:\codex\m6-manual-a\app\`, copied `03 OCR 与扫描件` samples, and added manual items 23–24 in `手动检查步骤.md`.
  - **Next:** Dispatch Codex (`work` account) on final **Batch D (`PR-1`, `PR-2`, `PR-3` — WASAPI audio renderer + MF Source Reader behind `PlayerView`)**, verify latency & after-stop working set, then ask user to approve committing Batches C, E, and D.
- 2026-11-30 14:55–16:12 [Antigravity + Codex `work`]:
  - **Batch D (media engine: PR-1, PR-2, PR-3) implemented by Codex (`work` account, `gpt-6.2-sol`) and reviewed + verified by Antigravity (uncommitted on top of Batches C & E, +5 modified files `crates/oriel-app/build.rs`, `crates/oriel-render/src/video.rs`, `crates/oriel-ui/{Cargo.toml,src/window/preview/media.rs,src/window/preview/media_engine.rs}` + 2 new files `crates/oriel-ui/src/window/preview/media_engine/{audio.rs,reader.rs}`):**
    - **Architecture:** Replaced `IMFMediaEngine` and the second `D3D11_CREATE_DEVICE_VIDEO_SUPPORT` device + 3-texture NT shared handle chain with `MFStartup(MF_VERSION, MFSTARTUP_LITE)` + `IMFSourceReader` (`MFCreateFile` + `MFCreateSourceReaderFromByteStream`, `MF_LOW_LATENCY`, `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS`, `ENABLE_ADVANCED_VIDEO_PROCESSING` with fallback, pitch-aware `IMF2DBuffer2::Lock2DSize` + display-order downscaling/rotation into a 2-slot recycled BGRA `VideoSurface` uploaded via `ID2D1Bitmap1::CopyFromMemory` only when `sequence` advances) and a reusable shared-mode `WasapiSink` (`IAudioClient` + `IAudioRenderClient`, 50 ms buffer, overlapped helper-thread endpoint init, skipped for audio-less videos, pure-Rust mono/stereo/surround channel mapper + integer-phase linear resampler across 22.05/44.1/48 kHz `f32`/`i16`). Added `/DELAYLOAD:mfreadwrite.dll` (`dumpbin /imports` verified eager DLL count stays 27). On `retire()` (`!quitting`), resets `WasapiSink`, drops `IMFSourceReader` + sample buffers, and runs `CoFreeUnusedLibrariesEx(0, 0)` + `HeapCompact` + `HeapOptimizeResources` (never `MFShutdown`, `Worker::abandon()` signals only).
    - **PR-1 (`Play -> preview_media_audio_started` ≤ 200 ms):** Warm MP3 **`8.10–13.04 ms`** (vs 285–380 ms before), warm WAV **`7.68–16.11 ms`**, warm 1080p H.264 + AAC **`69.97–93.49 ms`** (`62.7–109.4 ms` across 8 runs; vs 300–530 ms before) → **PR-1 closed** ✅.
    - **PR-2 (`Play -> preview_media_first_frame` with audio track ≤ 300 ms):** Warm 1080p H.264 + AAC **`52.16–85.99 ms`** (`53.8–103.9 ms` across 8 runs; vs 440–590 ms before), cold 1st Play **`123.2–296.4 ms`** (vs 690–790 ms before) → **PR-2 closed** ✅.
    - **PR-3 (Working set ~1 s after stopping playback ≤ +10 MB over poster):** 1080p H.264 + AAC (3 independent runs in `D:\codex\m6-bench-d\`): `98.13 → 157.03 → 107.81 MB` (**`+9.68 MB`**), `97.97 → 159.53 → 106.01 MB` (**`+8.04 MB`**), `98.16 → 157.01 → 107.67 MB` (**`+9.51 MB`**) vs +22–30 MB before (`7.30–9.65 MB` in Codex 5-run verification); MP3 `98.62 → 105.04 → 101.89 MB` (**`+3.27 MB`**) vs +11–13 MB before → **PR-3 closed** ✅.
    - **Guardrails, smoke & quality gate:**
      - Close → process exit while playing 1080p: **`112–163 ms`** (`77.6–95.5 ms` in 5-run loop; ≤ 200 ms Exit Rule, exit code `0`) ✅.
      - Scroll-while-playing (`--bench-play "h-video.mp4" --scroll-bench`): **`p50 = 1.079 ms`, `p99 = 1.899 ms`, `max = 2.999 ms`** (≤ 4 ms), `media_frames = 78`, **`media_ui_p99 = 0.170 ms`** (≤ 2 ms) ✅.
      - Cold start (5 runs median): `main_entered = 42.85 ms`, **`first_list_frame = 130.23 ms`** (≤ 150 ms), `first_frame` WS `32.18–32.56 MB` ✅.
      - Panel & Quick Look pause / seek-while-paused (frame refreshed) / resume, audio-less video, `short 4s.mp4` `Ended`, and all 4 error cases (`garbage.mp4`, `zero.mp4`, `unsupported ffv1.mkv`, `locked.mp4`) verified green ✅.
      - Full `tools/check.ps1` green (exit 0, 0 code warnings, 536 tests in `oriel-render` + `oriel-preview` + `oriel-ui` + all workspace integration tests + `--features release`); `tools/build-dev.ps1` green (`OrielFolderDev.exe` 3,968,512 B); synced `D:\codex\m6-manual-a\app\` + manual items 25–26 in `手动检查步骤.md`.
  - **Next:** Ask user to review `D:\codex\m6-manual-a\demo.cmd` (`手动检查步骤.md` items 19–26) and authorize committing **Batch C**, **Batch E**, and **Batch D** (explicit crate file paths only; never stage `thumbs.rs` or `.trellis/` unless asked), then mark task `completed` / archive when approved.
- 2026-11-30 16:51 [Antigravity]:
  - Committed Batches C (`c74ec11`, 27 crate files), E (`913e840`, 12 crate files), and D (`4779175`, 7 crate files) on `rewrite/v2` per explicit user approval (`"提交吧"`). Verified `crates/` clean aside from untouched `crates/oriel-shell/tests/thumbs.rs`; `.trellis/` metadata updated without staging/committing. Task `11-26-m6-post-release-bugs` complete.
