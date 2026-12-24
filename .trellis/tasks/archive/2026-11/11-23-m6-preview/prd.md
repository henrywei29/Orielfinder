# M6 — Preview pane and Quick Look

## Goal

On top of M5 (`f48051e`): the per-pane preview panel (incl. the M5-deferred "split preview" items), preview type
detection, every preview type of chapter 08 (image, text + syntax highlighting, Markdown / CSV, PDF, Office, media,
hex, font, archive list, folder info), the Space Quick Look window, PDF annotation / redaction / export, OCR text
layer — implemented according to the **D4** decision (PDF / Office approach), which the first step settles by a small
spike. Plus every item M3 / M5 deferred to M6.

Sources of truth: `docs/development-plan.md` §2 D4, §3 M6, §4.2, §4.3 M6, §4.4; `docs/rewrite-architecture.md`
ADR-012; `docs/spec/08-preview.md` (whole chapter, 40-item checklist, 22 known issues), `05-workspaces.md` (split
preview), `02-window-shell.md` (preview toggle in the command bar / pane headers); `90-checklist.md` §08;
`91-known-issues.md` §08 (+ §05 #5, #11, #14); `.trellis/spec/rust/` (esp. `windows-and-workspaces.md`,
`threading.md`, `unsafe-and-com.md`, `identity-and-data.md`), `.trellis/spec/project/rewrite-target-architecture.md`.
Carried items: `.trellis/tasks/11-17-m5-workspaces/m5-checklist.md` (split preview ×4, preview buttons, panel width,
split open / close preview rules), `.trellis/tasks/11-12-m3-views/m3-checklist.md` (Space → Quick Look, Space as
type-ahead when Quick Look is off, settings / log mode hides the preview). Legacy reference (read-only):
`legacy/v1/src/OrielFolder/OrielFolder/{Services/PreviewService.cs, ViewModels/PreviewPanelViewModel.cs,
ViewModels/QuickLookViewModel.cs, Views/QuickLookWindow.xaml.cs, Views/DocumentPreviewView*.cs,
Services/OfficeDocumentPreviewService.cs, Services/PreviewAnnotationExportService.cs, Services/OcrService.cs,
Assets/PdfViewer/}`, `legacy/v1/src/OrielFolder/OrielFolder.DocumentPreview.Worker/Program.cs`.

## Budgets (exit criteria)

| Metric | Target |
|---|---|
| Cold start → list, close → exit (code 0), first-frame working set | unchanged (≤ 150 ms, ≤ 200 ms, ≤ 150 MB) **with the preview panel on** (`DefaultPreviewEnabled` = true is the default): the panel paints its empty / placeholder state in the first frame; no preview load, no WebView2, no Media Foundation before the first frame |
| Panel toggle (Ctrl+Shift+P / button) | next frame shows / hides the panel (≤ 16 ms); never a stall of the list |
| Selection → preview painted (after the 200 ms debounce, warm file) | text / hex / font / folder / archive list ≤ 50 ms; image fitting the panel ≤ 100 ms (≤ 250 ms for a 24 MP JPEG) |
| Holding ↓ through a 5k folder with the panel on | scroll / frame p99 ≤ 4 ms unchanged; intermediate items never load (debounce + cancel) |
| Quick Look (Space → window visible with content, warm image / text) | ≤ 150 ms; ← / → switch ≤ 100 ms (no debounce) |
| PDF first page visible (PDFium host pre-spawned) | panel ≤ 50 ms, Quick Look 1600 px ≤ 80 ms, page change ≤ 30 ms (M6.1: 12.8 / 32 / 5 ms); UI stall ≤ 16 ms; host spawned only after the first frame |
| Office → first page | first conversion ≤ 6 s with 5-step progress; later documents with the warm instance ≤ 0.6 s; Office never started before an Office file is selected |
| Working set | panel with native types ≤ +30 MB over the same folder without panel; out-of-process engines (WebView2, Office, prevhost) reported separately |
| Close → exit with panel + Quick Look + document viewer open | ≤ 200 ms (workers / engines signalled and abandoned, never joined — M5 exit-rule) |
| Window drag, scroll, nav budgets | unchanged (§4.2) |

## D4 — decided (user, 2026-11-24, in the M6.1 child: "就跟着你说的来吧"; evidence `m6.1-notes.md`)

- **PDF — PDFium for everything** (panel, Quick Look, text selection, annotations, export / flatten, redaction):
  `pdfium.dll` chromium/8138 (bblanchon/pdfium-binaries, BSD-3 + bundled third-party licences, 7.8 MB, sha256
  verified in M6.1, kept at `D:\codex\m6-d4-pdfium\`), Rust binding `pdfium-render` 0.9.5 (`default-features = false`,
  feature `pdfium_8125`, DLL loaded from an explicit absolute path). Hosted in a **separate long-lived host process**
  (new bin crate, like `oriel-thumbhost`): pre-spawned **after the first frame**, owns PDFium on one thread, PDF bytes
  in a read-only shared section (the host never opens user files), BGRA pixels into a shared section, named pipe with
  length-prefixed messages, `KILL_ON_JOB_CLOSE` Job object, Low integrity, crash → detect via the process handle +
  respawn, quit by event (never joined). Measured: page 1 at panel width 12.8 ms first / 5.1 ms warm, 1600 px 32 / 13
  ms, host 13.6 MB idle, UI stall < 8 ms, close → exit unchanged. In-process on a dedicated thread only as fallback.
- **Reader UI drawn natively in D2D** (zoom, page nav, thumbnails, selection from PDFium char boxes, annotation tools);
  the legacy pdf.js viewer is not ported. **No WebView2, no lopdf, no system preview handlers, no hayro.**
- **Office**: COM worker process → PDF (legacy rules: private copy, private proven-ours instance, macros off, never
  attach to / quit / kill a user's Office; `IMessageFilter` + PowerPoint ownership busy-retry from M6.1), keeping one
  **warm** proven-ours Office instance after the first conversion (next documents 0.2–0.35 s; first 2–5 s with the
  5-step progress), idle-timeout Quit under the ownership checks; then PDFium. Whether to keep the strict "refuse if
  that Office app is already running" guard is decided in M6.7.
- **OCR**: `Windows.Media.Ocr` (user-profile language; zh-Hans-CN + en-GB here, ~0.4 s / page) only for pages where
  PDFium finds no text, and for images.
- To record in dev plan §2 D4 + ADR-012 via the M6.10 staging (main checkout is read-only).
- Shipping `pdfium.dll` + licences: where it lives in the repo / build output (vendored binary vs. fetched by a
  script with a pinned hash) is decided in the M6.6 brief with the user.

## Decisions for M6 (hub, 2026-11-23 — proposals, confirmed or changed by the user at the go)

1. **D4 first (M6.1, spike only, no product code).** — done; see "D4 — decided" above. A throwaway prototype under `oriel-v2\build\m6-d4-spike\`
   (git-ignored) measures, inside a plain Win32 + D2D window like ours: (A) WebView2 hosted in a child HWND with the
   legacy pdf.js viewer (copied from `legacy/v1/.../Assets/PdfViewer`, Apache-2.0); (B) `Windows.Data.Pdf` rendering
   pages into D2D bitmaps; (C) system preview handlers (`IPreviewHandler`: Office previewers, the Edge PDF handler)
   hosted in a child HWND; (D) Office → PDF through COM in a separate worker process (legacy approach, Office is
   installed on this machine). Output: a comparison table (first paint cold / warm, UI-thread blocking, memory incl.
   child processes, close / exit cost, focus / keyboard, dark theme, text selection, crash isolation, new
   dependencies, licence, size) and a recommendation per need (panel PDF, Quick Look PDF, Office, annotation +
   export, OCR layer). **The user decides D4**; M6.6–M6.9 are re-briefed from that decision.
2. **Native first.** Everything that is not a document (image, text, highlighting, Markdown, CSV, hex, font, archive
   list, folder info, metadata, media controls) is drawn with our D2D / DirectWrite renderer — no WebView2 for them.
   Markdown is rendered natively (fixes 08 #13: no remote loads, no link navigation, no `javascript:`).
3. **Where the code lives.** Pure logic in `oriel-preview` (type table + sniffing, encoding detection, highlighting
   tokenizer — linear time, no backtracking regex, so the 800 ms probe of legacy is unnecessary —, hex formatting,
   font `name` table, ZIP central-directory listing, Markdown → blocks, CSV parse, size / date formatting, middle
   ellipsis, sibling-list / navigation rules, Quick Look geometry, annotation validation). Win32 / COM / WinRT
   (WIC, DirectWrite font loading, Media Foundation, BCrypt SHA-256, OCR, PDF, WebView2, preview handlers) in
   `oriel-render` / `oriel-shell` / `oriel-ui::window` per `crate-boundaries.md`. New third-party crates only with
   the user's approval (D4 will name candidates such as `webview2-com`).
4. **Threading.** One preview worker per window (generation-tagged requests, cancel on newer selection, results
   carry `PaneId` + generation and are dropped when stale — the M5.1 rule). No file I/O on the UI thread, including
   sniffing (legacy sniffed synchronously, 08 §3.3). Network / UNC / optical / cloud-placeholder / symlink paths are
   never sniffed; cloud placeholders only show cached thumbnails / media (never trigger a download).
5. **Panel model (M5 decision 18 carried).** Per pane in single and classic dual pane: preview column on the pane's
   right, 2 px splitter, width `max(320, saved)`; Ctrl+Shift+P and the command-bar button act on the active pane, the
   pane-header button acts on its pane; start state = `DefaultPreviewEnabled` (default true); entering the split
   closes both, leaving it restores the left to the default and closes the right; Miller collapses the column while
   no file is selected (state unchanged); Details / List / Icon preview the current folder when nothing is selected
   (subject to `PreviewShowFolderInfo`, default false); inert in the Recycle Bin, Home and settings / log modes.
   **Multi-pane: no preview** (legacy 05 #11; unchanged unless the user asks). Width is saved as the last non-zero
   width (fixes 91 §05 #14 / 08 width loss), not "the column at close".
6. **Settings read now, UI in M9**: `DefaultPreviewEnabled`, `EnableQuickLook`, `PreviewShowFolderInfo`,
   `PreviewZoomModifier`, `ShowHexPreview`, `ShowFileHash`, `PreviewLabelPresetsJson`, `PreviewToolbarOrderJson`,
   panel widths — all in the M5 settings store (`settings.json`, merge-on-save). Command-palette toggles → M7.
7. **Quick Look** is a top-level window per main window, created on that window's UI thread (shares its services,
   no cross-thread selection sync), custom 32 px caption with close only (M5 frame code; Snap Layouts irrelevant),
   80 % of the main window, min 500 × 400, centred, shown in Alt+Tab, not topmost, Mica where the main window uses it.
   Space toggles (Space is type-ahead when `EnableQuickLook` is off), Esc in either window closes it, ← / → (and ↑ / ↓
   for non-scrolling content) walk the view's visible order and sync the main selection both ways, Delete /
   Shift+Delete go through the M4 operation pipeline (undo-able, confirm per settings). Actions per 08 §9.5
   (extract → M8; "open terminal" uses the M4 / M5 terminal command if present, else hidden). Rotation save is lossless
   where possible (JPEG: EXIF orientation; PNG / BMP / TIFF / GIF re-encoded losslessly); formats without a matching
   encoder hide "save" (fixes 08 #10), failures show a toast; the refresh targets the rotated file (fixes 08 #11).
   `.lnk` handled like the panel (fixes 08 #7).
8. **Caches and outputs (Dev identity).** Preview snapshots under `<root>\preview-cache-v2\{GUID}` where `<root>` =
   `D:\codex\OrielFolderDev` when `D:\codex` exists, else `%LOCALAPPDATA%\<data_dir_name>` — a **new folder name** so
   the legacy Dev `preview-cache` (which exists in `D:\codex\OrielFolderDev`) is never read, written or cleaned.
   Each request deletes only its own GUID folder (legacy safety rules: direct child, valid GUID, no reparse points,
   only known file names); a startup sweep after the first frame removes only stale valid-GUID folders of
   `preview-cache-v2` (fixes 08 #20). Annotation exports go to `marked-files` beside it, never overwritten.
   Release paths go into the identity table (both `DEV` and `RELEASE`).
9. **Moved out of M6** (recorded in the checklist): preview of entries inside archives and the archive formats other
   than ZIP → M8 (archive engine); Git "last commit" block → M8 (Git integration, `ShowGitIntegration`); settings UI
   and localization of preview strings → M9 (strings go through `strings.rs` now, zh / en); command palette → M7.
10. **Known issues to fix while porting** (only where it is free or the spec marks it as a bug): 08 #4 (Space / Esc in
    the panel's viewer do nothing → hand them to the list), #5 (enabled state written but not read → do not write
    dead keys), #6 / #7 (Quick Look uses resolved paths), #9 (folder count follows "show hidden"), #10 / #11
    (rotation), #13 (Markdown sandbox → native), #14 (theme change re-colours highlighting / Markdown), #19 (font
    preview loads the file privately via DirectWrite, `.ttc` faces), #20 (cache sweep), #21 (cloud gate on the
    resolved target), #22 (Quick Look archive "more" line). #2 / #3 (annotations not persisted, no preset editor) and
    #12 (animated GIF) stay as in legacy unless the user asks.

## Steps (one writer at a time in `D:\project\Orielfolder\oriel-v2`; each step = its own child session; **all code by Codex**)

| Step | Scope | Depends on |
|---|---|---|
| M6.1 | **D4 spike** (decision 1): prototype in `build\m6-d4-spike\`, measurements on the normal desktop, comparison + recommendation; no product code. User decides D4 | M5 |
| M6.2 | **Panel framework** (decisions 4, 5, 6): per-pane preview column + splitter + width save, toggles (Ctrl+Shift+P, command-bar button, pane-header button), split open / close rules, Miller collapse, Recycle Bin / Home / log inert, preview worker with debounce 200 ms + cancel + generations, type detection table + sniffing + gates (`.lnk`, cloud, network, hex setting), panel layout (icon + name, type area, metadata table — type / size / created / modified / resolution / duration / artist / album, empty rows hidden, values selectable / copyable), empty state, Generic fallback, folder info (`PreviewShowFolderInfo`, honours "show hidden") | M6.1 (no D4 dependency; ordering only) |
| M6.3 | **Native renderers**: image (WIC on the worker, EXIF orientation, fit, 0.25–8 zoom, − / 100 % / +, modifier + wheel per `PreviewZoomModifier`, middle-drag pan), text (UTF-8 / system ANSI detection, ≤ 30000 chars + truncation note, read while another process writes), syntax highlighting (08 §4.2 map, light / dark, first 10000 chars), hex (`ShowHexPreview`, 512 bytes), font (private load, samples), archive list (ZIP central directory; other formats per legacy message), SHA-256 (`ShowFileHash`, > 100 MB text, copy ✓ 1.5 s) | M6.2 |
| M6.4 | **Media**: Media Foundation playback in the panel (centre play button, bottom bar pause / progress / time, stop on any selection change / panel close), metadata (duration, bitrate, resolution, artist, album) via the property system; Quick Look variant with transport controls | M6.3 |
| M6.5 | **Quick Look window** (decision 7): window, open / close, geometry, title ellipsis, info-card vs content mode, sibling list + navigation + selection sync, nav buttons, `n / total`, delete, actions, folder async size, native Markdown + CSV (200 rows), rotation + save, theme sync; document types show the panel's placeholder until M6.6 | M6.3 (M6.4 for media) |
| M6.6 | **PDF viewer (PDFium host process + native reader)**: new host bin crate (pipe protocol, shared sections, Job object, Low-IL, pre-spawn after first frame, crash respawn, signal-and-abandon at exit), `pdfium.dll` shipping, private snapshot + preview-cache-v2 + cleanup + sweep (decision 8), native D2D reader: page nav, thumbnails, zoom 0.1–400 % / fit width / 1:1, modifier + wheel, pan, text selection + copy from char boxes, panel + Quick Look, ← / → / Space / Esc, theme | M6.5, D4 |
| M6.7 | **Office preview** (COM worker → PDF → PDFium): doc / docx / xls / xlsx / ppt / pptx, OOXML external-link check, private copy only, 100 MB limit, 5-step progress texts, 45 s timeout, one conversion at a time, warm proven-ours instance + idle Quit, in-process reuse (≤ 4 idle), failure texts | M6.6 |
| M6.8 | **Annotation, redaction, export** (PDFium edit / save / flatten; native D2D tools): 10 tools, 5 presets + custom colour, width 1–24, per-tool opacity, undo, label presets dropdown, toolbar group reorder (`PreviewToolbarOrderJson`), export PDF to `marked-files` (`{name}_标记.pdf`, `(2)`…, never overwrite, masked pages rasterized to image pages), copy image with annotations + rotation; masked text not selectable; images annotated in the same native viewer | M6.6 |
| M6.9 | **OCR**: `Windows.Media.Ocr` (user-profile language, Chinese first), auto for PDF pages without PDFium text and for images, current page only, transparent selectable layer, masked words skipped, "no OCR language" message | M6.6 (M6.8 for masking) |
| M6.10 | **Acceptance**: `check.ps1` ×2, Dev build, paired perf vs `f48051e` (startup with panel on, toggle, selection → preview per type, held-↓ scroll, Quick Look open / switch, PDF / Office first paint, memory, close → exit with everything open), `m6-checklist.md` (08 ×40 + carried M3 / M5 items + moved items), §4.3 M6 manual list, §4.4 regression baseline, dev-plan staging under `D:\codex\m6-plan-staging\` with a hash-checked install script for the user | all |

**Test economy (user rule 2026-11-25)**: inside M6 nothing already tested is re-tested — each step verifies only
what it changes (one green `check.ps1`; perf only for metrics the step can affect); the hub accepts on the child's
report without re-running; every full re-run (paired perf of all metrics, regression baseline, checklist) happens once
in M6.10.

Each step: `m6.N-brief.md` (hub) → child session (`start_session` user_asked, fresh, no worktree, title
"M6.N <简短中文名>") → Codex writes all code (`/codex:rescue`) → child reviews on Codex's report → `tools/check.ps1`
twice (0 warnings) → Dev build into `build\m6N-target` → real-app smoke with isolated `LOCALAPPDATA` + private
`ORIEL_INSTANCE_SCOPE`, Dev hooks / posted messages only, PrintWindow screenshots → perf on the normal desktop →
`m6.N-notes.md` + `D:\codex\m6-manualN\demo.cmd` + Chinese manual steps → hub: `check.ps1` ×2, Trellis sync
(`task.json`, `add_session.py`, `handoff.md`), Chinese report to the user → commit only after the user's explicit
approval.

## 正式版后 bug (post-release bugs)

**Moved 2026-11-26** (user: "把现有给正式版的bug放去trellis，我想让其他agent来做") to its own task
`.trellis/tasks/11-26-m6-post-release-bugs/` for another agent; M6.10 stays acceptance-only. New items found in
M6.10 go there too. The table below is kept as the M6 record.

**Status at M6 close (2026-11-30): all PR-1..45 resolved** in task `11-26-m6-post-release-bugs` (batches A `bdc03d9`,
B `325258c`, F `3adc2e1`, diagnostics `b99cbad`, C `c74ec11`, E `913e840`, D `4779175`; PR-21 not reproduced; PR-11 / PR-32
decided by the user; PR-25 / 31 / 36 / 37 / 38 optional, skipped). See that task's `handoff.md` for numbers.

User rule 2026-11-25: any bug or budget miss that does not touch the foundation / framework (threading, exit, render,
data model, crate boundaries, APIs other steps build on) is recorded here and fixed after release — not inside M6.
Foundation / framework issues are still fixed in the step that finds them.

| # | Step | Item | Measured vs budget | Planned fix |
|---|---|---|---|---|
| PR-1 | M6.4 | Play → audio starts slowly | 300–530 ms warm (cold 500–720) vs ≤ 200 ms | own WASAPI renderer fed by an MF Source Reader behind `PlayerView` (replaces the Media Engine audio path) |
| PR-2 | M6.4 | Play → first video frame slow when the file has an audio track | 440–590 ms vs ≤ 300 ms (176 ms without audio) | same engine change as PR-1 |
| PR-3 | M6.4 | Working set stays up after stopping playback | +22–30 MB (MP3 +11–13) vs ≤ +10 MB | same engine change as PR-1 (MF / decoder / audio DLL pages; no `MFShutdown` by exit rule) |
| PR-4 | M6.4b | Archive card with long names: width drag / wheel frame slow | 20–33 ms (width < 320 up to 50) vs ≤ 16 ms (static redraw / keys 2–3 ms) | compare wheel vs key path; keep laid-out rows + glyph cache across width changes, relayout only on scale steps; defer relayout during splitter drag |
| PR-5 | M6.4b | Header file name very small at 160 DIP | ~6.5 DIP at s = 0.5 | file-name font floor `max(s, 0.85)`, icon still × s |
| PR-6 | M6.5 | Quick Look info-card mode still paints the empty bottom bar (only `n / total`) | visual | move `n / total` into the card, skip the bar |
| PR-7 | M6.5 | `quicklook_state` video frame / UI-frame stats stay 0 | diagnostics only | call the player frame bookkeeping from Quick Look paint |
| PR-8 | M6.5 | Rotation save of TIFF with EXIF orientation ≠ 1 rotates raw pixels | rare files | re-encode from the oriented source or reset the tag |
| PR-9 | M6.5 | Lossless re-encode drops PNG text / ICC / DPI chunks and TIFF tags | metadata only | copy metadata with `IWICMetadataQueryWriter` |
| PR-10 | M6.5 | Animated GIF / multi-page TIFF: save rotation shows then fails (toast) | refused safely | probe frame count on the worker, hide the button |
| PR-11 | M6.5 | Quick Look "open" on a folder navigates the main pane (legacy opened Explorer) | decision | confirm with the user |
| PR-12 | M6.5 | "Copy text" missing for Markdown / CSV | missing | keep raw text in those payloads |
| PR-13 | M6.5 | Quick Look tooltips appear instantly | visual | reuse the main window tooltip timer |
| PR-14 | M6.6 | Quick Look thumbnails sidebar does not follow a page jump | visual | scroll the thumbs to the current page on page change |
| PR-15 | M6.6 | Space → Quick Look on a PDF 78 ms median (window ~67 ms + page) | PDF part 15–30 ms; only over 80 ms if the window counts | pre-create the Quick Look window / Gfx hidden after idle |
| PR-16 | M6.6 | Panel has no PDF thumbnails / text selection (Quick Look has) | scope | reuse the Quick Look selection path in the panel |
| PR-17 | M6.6 | Quick Look close drops its D3D device on the UI thread (~22 ms) | > 16 ms stall at close | drop the Gfx in the deferred-destroy message / background |
| PR-18 | M6.6 | PDF host working set stays ~35 MB after rendering (private 3 MB) | info | EmptyWorkingSet after idle or recycle the host |
| PR-19 | M6.7 | Office warm instance → first page 0.63–0.99 s | vs ≤ 0.6 s (request → PDF 0.40–0.77 s) | configure Office once per instance, cache ownership proof, event-driven pipes, skip duplicate OOXML check, pre-start on Office selection |
| PR-20 | M6.7 | User PowerPoint running → generic failure text | UX | specific text 'PowerPoint 正在运行，请关闭后重试' + retry |
| PR-21 | M6.7 | Close → exit with a conversion running: 1 of 6 at 282 ms | median 153 vs 200 | compare in the M6.10 paired exit run |
| PR-22 | M6.7 | UI stall probe max 19 ms (3 / 1400 > 16) during conversions | external probe | confirm with an in-process frame-time metric |
| PR-23 | M6.7 | Several warm Office apps gone 3.2–7.9 s after app exit | not orphaned | quit idle instances earlier on window close / shorter idle for 2nd–3rd app |
| PR-24 | M6.7 | Office progress card lacks the icon / name header | cosmetic | reuse the reader header |
| PR-25 | M6.7 | Conversion folder in flight at exit stays until the next-start sweep | by design | — |
| PR-26 | M6.8 | Mosaic recompute grows with zoom (50 ms at 2239 px, 88–101 ms at 2751 px) | budget met at 1600 px | burn only the visible part or cap the composite near 1600 px |
| PR-27 | M6.8 | Black placeholder for one recompute after each mosaic stroke / zoom step | visual | keep the previous composite until the new one arrives |
| PR-28 | M6.8 | A redaction being dragged hides text only after release | minor | include the draft in `push_masks` |
| PR-29 | M6.8 | Long "已导出：…" paths ellipsized; no open-folder action | UX | two-line toast + reveal button |
| PR-30 | M6.8 | Tool panel clipped in a minimum-size Quick Look | visual | scroll / two columns below 420 DIP |
| PR-31 | M6.8 | Text marks: DirectWrite preview vs GDI outlines in export (sub-pixel) | cosmetic | one outline source |
| PR-32 | M6.8 | Annotations only in memory per Quick Look window; no preset editor (08 #2 / #3) | as legacy | decide with the user |
| PR-33 | M6.8 | No Ctrl+Z for annotation undo | — | Ctrl+Z while the panel is open |
| PR-34 | M6.9 | Dense scanned page (~520 words) OCR ~1.0 s | vs ≤ 600 ms (166-word page 0.36 s) | lower px / pt for large text or keep the status visible |
| PR-35 | M6.9 | Panel reader has no OCR / selection (Quick Look only) | scope | with PR-16 |
| PR-36 | M6.9 | OcrTextPanel (识别文字 + 复制全部) not implemented | 08 §8.3 optional | — |
| PR-37 | M6.9 | Huge images downscaled to 4096 px for OCR | tiny text may be missed | tile or use MaxImageDimension |
| PR-38 | M6.9 | Selection into a not-yet-recognised non-current page waits until it becomes current | per 08 §8.2 | prefetch neighbour page |
| PR-39 | M6.9 | Test flakes: rename-worker temp dirs never cleaned (PID reuse → NameTaken); shell 90 ms shutdown assert under load | pre-existing (M5) | uniquify / clean fixture dirs; relax timing assert |
| PR-40 | M6.10 | Cold start +10 ms vs M5 end, all before `main()` (new static imports comdlg32 / bcrypt / WinRT api set + 1.4 MB larger exe) | 149.3 vs 139.0 ms (≤ 150; 2 of 6 passes over) | delay-load comdlg32 + bcrypt (measured −4 ms, linker only); ETW loader trace for the rest — **hub proposes a fix step M6.10b** |
| PR-41 | M6.10 | Panel video keeps playing when Quick Look opens and plays the same file | two engines / audio streams | pause / stop the panel player when Quick Look opens or plays |
| PR-42 | M6.10 | UI stalls during Office conversions (replaces PR-22) | probe max 16–29 ms vs idle 4 ms | in-process timing of the first progress-card paint; check Office broadcast messages |
| PR-43 | M6.10 | Quick Look close D3D device drop on the UI thread (extends PR-17) | median 24.8, max 77.4 ms | as PR-17 |
| PR-44 | M6.10 | Quick Look Space on a 6000-entry ZIP | 123–140 ms vs ≤ 150 | build only the visible rows first |
| PR-45 | M6.10 | Tooling: `--scroll-bench` ignores `--test-hook` | — | allow hook ops during the scroll bench (Dev) |

## Safety

- Codex writes all code; Claude plans / briefs / accepts; Claude writes only when Codex's quota is exhausted (say so).
- Temp / test files only under `D:\codex\m6-*` or `oriel-v2\build\`; `D:\project\09` and
  `D:\project\Orielfolder\测试文件夹` read-only; isolated `LOCALAPPDATA` for automated runs; never the legacy
  `action_log.json`, `ThumbCache\`, `Logs\Span_Debug_*`, nor the legacy `D:\codex\OrielFolderDev\preview-cache`.
- Office automation: only private instances on private copies (legacy rules: never kill / quit a user's Office, never
  open the original file, macros disabled); WebView2 / preview handlers: no network, no navigation outside our
  virtual hosts, no downloads, no permissions.
- Real Recycle Bin only for our own items, never emptied. Dev identity only; no file associations, no HKLM.
- Never move the user's cursor, no real input; PrintWindow of our own windows only.
- Main checkout `D:\project\Orielfolder\Orielfolder` read-only: doc changes go to `D:\codex\<name>-staging\` with a
  hash-checked install script the user runs. Never stage `crates/oriel-shell/tests/thumbs.rs` (line endings only).

## Acceptance

- [x] D4 decided by the user and recorded (dev plan §2, ADR-012) — M6.1; docs installed by the user 2026-11-27.
- [x] Budgets above (paired vs `f48051e`, same settings, normal desktop token) — M6.10; misses fixed by the post-release task (cold start 130–134 ms).
- [x] `tools/check.ps1` green twice, 0 warnings — M6.10 (905 tests); green after every post-release batch.
- [x] Manual §4.3 M6 (user, M6.10 + post-release manual lists): every preview type; Space opens / closes Quick Look; PDF annotation and export; Office files
      (Office installed); panel toggle never stalls the main window.
- [x] Regression baseline §4.4 1–10; M2–M5 behaviour unchanged — M6.10.
- [x] 08 ×40 recorded done / moved / n/a in `m6-checklist.md`, plus every carried M3 / M5 item — M6.10.
