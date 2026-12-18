# M6 — 90 checklist §08 and carried M3 / M5 items: done / deferred (M6.10 acceptance, 2026-11-27)

Source: `docs/spec/90-checklist.md` §08 (40 items, = `08-preview.md` 本章功能清单); carried lines of
`.trellis/tasks/11-12-m3-views/m3-checklist.md` and `.trellis/tasks/11-17-m5-workspaces/m5-checklist.md` that pointed at
M6. The checklist file itself lives in the main checkout (git-ignored) and is not ticked; this file is the record. Basis:
step notes `m6.1`–`m6.9`, the user's manual checks of M6.2–M6.9, the M6.10 acceptance runs (`m6.10-notes.md`) and code
probes on HEAD `2dd495e`.

Legend: ✅ done · ◐ partial (what is missing → milestone or post-release item) · ⏭ deferred → milestone · n/a (rewrite) =
legacy mechanism with no equivalent. "Deviation" = done differently on purpose, recorded in the prd / step notes.
"(manual M6.N)" = confirmed by the user's manual check of that step. PR-n = item of the post-release task
`11-26-m6-post-release-bugs` (PR-40+ are new in M6.10).

## §08 Preview panel, Quick Look, document preview (40)

**Panel (13)**
- ✅ Ctrl+Shift+P toggles the active pane's panel; in the split each pane-header button toggles its pane; inert in the
  Recycle Bin (also Home / settings; multi-pane = no preview, legacy 05 #11) — M6.2 (manual M6.2); toggle → frame 2–5 ms (M6.10)
- ✅ Start state `DefaultPreviewEnabled` (default on); entering the split closes both, leaving restores the left to the
  default and closes the right — M6.2 (manual M6.2); state kept in memory only (fixes 08 #5)
- ✅ Width + 2 px splitter, saved to `LeftPreviewWidth` / `RightPreviewWidth` — M6.2 / M6.4b. **Deviation**: minimum
  160 DIP with proportional content scaling (user request 2026-11-25, M6.4b; ≥ 320 DIP pixel-identical to before), width
  saved as the last non-zero width (fixes 91 §05 #14) (manual M6.2 / M6.4b)
- ✅ Miller: panel collapses while a folder / nothing is selected, opens for a file (enabled state unchanged) — M6.2
- ✅ 200 ms debounce, in-flight load cancelled, only the last selection shown — M6.2 (held ↓ 5000 mixed: 0 worker
  requests during the hold, 1 after release, M6.10)
- ✅ `PreviewShowFolderInfo` off → no folder preview; on → item count — M6.2. **Deviation**: the count follows "show
  hidden" (fixes 08 #9)
- ✅ `.lnk` to a file previews the target (panel M6.2, Quick Look M6.5 — fixes 08 #7)
- ⏭ Archive entries extracted to a temp file and previewed, failure → basic info → **M8** (archive engine, prd 9)
- ✅ Cloud placeholders: image = cached Shell thumbnail only (`SIIGBF_INCACHEONLY`), media = cached poster / metadata,
  everything else basic info; never a download; gate on the resolved target (fixes 08 #21) — M6.2 / M6.3 / M6.4 (code +
  unit tests; not observed on a real OneDrive placeholder — manual list item)
- ✅ Type table §3.2 + sniffing (4096 bytes, NUL / BOM / controls ≤ 5 %); network / optical / cloud / symlink / UNC never
  sniffed; no file I/O on the UI thread (legacy sniffed synchronously) — M6.2
- ✅ Metadata rows type / size / created / modified (`yyyy-MM-dd HH:mm`) / resolution / duration / artist / album (+
  bitrate), empty rows hidden, values selectable / copyable — M6.2 / M6.3 / M6.4 (manual M6.2)
- ⏭ Git last commit (relative time / title / author) when Git is on → **M8** (Git integration, `ShowGitIntegration`)
- ✅ `ShowFileHash` SHA-256 (> 100 MB → `> 100 MB`), copy button ✓ 1.5 s — M6.3 (BCrypt on the worker; setting UI → M9)

**Viewers (6)**
- ✅ Image viewer: fit, zoom 0.1 %–800 %, modifier + wheel per `PreviewZoomModifier`, middle-drag pan, 抓手 pan (M6.8
  tool), 1:1, rotation (Quick Look) — M6.3 / M6.5 / M6.8 (manual M6.3 / M6.5). n/a (rewrite): the "native Image
  fallback 0.25–8×" — there is one native viewer, WIC failure falls back to the Shell thumbnail, then the neutral card
- ✅ EXIF orientation (panel, Quick Look, OCR boxes, annotations, export) — M6.3 / M6.5 / M6.8 / M6.9
- ✅ Text: UTF-8 / system ANSI (registry ACP, the process runs UTF-8) detection, ≤ 30000 chars + truncation note, reads a
  file another process is writing — M6.3 (manual M6.3)
- ✅ Syntax highlighting (§4.2 map, 14 families), first 10000 chars, > 5000 chars mono first then highlighted — M6.3.
  n/a (rewrite): the 800 ms regex probe — the tokenizer is linear, no regex (prd 3); theme change re-colours without
  reload (fixes 08 #14)
- ✅ Quick Look Markdown (two palettes) and CSV / TSV (≤ 200 rows) — M6.5 (manual M6.5). **Deviation**: native D2D
  Markdown instead of HTML / WebView2 — no remote loads, links are text only (fixes 08 #13)
- ◐ PDF reader: page nav / page input / thumbnails sidebar / fit width / 1:1 / zoom 0.1 %–400 % / text selection + copy
  — **Quick Look ✅** M6.6 (manual M6.6). **Deviation (D4)**: PDFium in a Low-IL host process + native D2D reader
  instead of pdf.js 6.4.299 / WebView2. Missing: the **panel** reader has no thumbnails / text selection (legacy panel
  had the full reader) → post-release **PR-16**

**Office (4)**
- ✅ doc / docx / xls / xlsx / ppt / pptx → local Office → PDF → same reader; 5-step progress texts; 45 s timeout; one
  conversion at a time — M6.7 (manual M6.7); warm proven-ours instance kept (D4), warm first page over budget → PR-19
- ✅ OOXML with external resource links refused with the legacy text; hyperlinks stripped, then converted — M6.7
- ✅ Office and PDF only on private copies (`preview-cache-v2\{GUID}`), original never locked / modified; > 100 MB →
  limit text — M6.6 / M6.7 (manual M6.6: original not locked)
- ✅ Same unmodified file again reuses the in-process result, ≤ 4 idle results (LRU) — M6.7 (reuse 220 ms)

**Annotation / export (6)**
- ✅ 10 tools (选字, 抓手, pen, rectangle, highlighter, text, mosaic rect, mosaic brush, black rect, black brush), 5
  presets + custom colour, width 1–24, per-tool opacity 10–100 %, undo — M6.8 (manual M6.8). Undo by button only
  (legacy had no shortcut; Ctrl+Z → PR-33)
- ✅ Masked native text and OCR text not selectable / copyable — M6.8 / M6.9 (manual M6.8 / M6.9); while a redaction is
  being dragged the text is hidden only after release → PR-28
- ✅ Label presets drop-down (`PreviewLabelPresetsJson`) fills the text, switches colour + text tool — M6.8 (no preset
  editor = 08 #3, as legacy → PR-32)
- ✅ ⚙ group reorder by drag, saved to `PreviewToolbarOrderJson` (legacy ids accepted) — M6.8
- ✅ Export PDF to `marked-files`, `{name}_标记.pdf`, `(2)`…, never overwrites, masked pages rasterized (no text) —
  M6.8 (manual M6.8); name from the original Office file for Office previews
- ✅ Image "copy image" with annotations + rotation (PNG + `CF_DIB`) — M6.8 (24 MP 0.7 s)

**OCR (1)**
- ◐ Scanned PDF pages / images recognised automatically (Chinese first), transparent selectable text layer, "no OCR
  language" message — **Quick Look ✅** M6.9 (manual M6.9); the **panel** reader has no OCR layer → post-release
  **PR-35** (with PR-16); `OcrTextPanel` (08 #1, unused in legacy) not built → PR-36

**Quick Look (9)**
- ✅ Space toggles Quick Look; `EnableQuickLook` off → Space is type-ahead — M6.5 (manual M6.5). The command id
  `span.quickLook.toggle` in the command palette → M7
- ◐ Quick Look 80 % of the main window (min 500 × 400), centred, custom 32 px caption with close only, middle-ellipsis
  title — M6.5 (manual M6.5). Missing: **Mica** — Quick Look never sets a backdrop; the main window uses Mica only with
  the Dev `--mica` flag today → **M9** (appearance)
- ✅ ← / → (and ↑ / ↓ for non-scrolling content), nav buttons, main selection synced both ways, `n / total` — M6.5
- ✅ Space / Esc in Quick Look close it; Esc in the main window closes it — M6.5 (panel Space / Esc go to the list, fixes 08 #4)
- ✅ Delete / Shift+Delete through the M4 pipeline (confirm per settings, undo), then next item or close — M6.5
- ✅ Folder / unsupported → info card; folder size computed asynchronously (capped scan, fixes 08 #8) — M6.5
- ◐ Actions: rotate + save rotation (lossless JPEG EXIF / PNG / BMP / TIFF / GIF; hidden where no encoder, fixes 08 #10 /
  #11), copy text, copy path, open, open with, properties, open in new tab, open terminal; external actions close the
  window — M6.5. Missing: **extract here / to…** → **M8**; copy text for Markdown / CSV → PR-12
- ◐ Quick Look theme follows the main window (light / dark, live) — M6.5. Missing: custom themes and font sync → **M9**
  (appearance; the app has no custom theme / font setting yet)
- ✅ Viewers follow the app theme (highlighting, Markdown, PDF surround, cards; live re-colour without reload) — M6.3 /
  M6.5 / M6.6. Dark-theme run of the whole preview set is in the M6.10 manual list (only hook-driven before)

**Cache (1)**
- ✅ Preview cache per request, each request deletes only its own GUID folder — M6.6 / M6.7. **Deviation (prd 8)**: new
  folder name `preview-cache-v2` (legacy `preview-cache` never read / written / cleaned); root `D:\codex\OrielFolderDev`
  for a normal Dev run when `D:\codex` exists, else `%LOCALAPPDATA%\<data dir>`, isolated runs always under their own
  `LOCALAPPDATA`; startup sweep of stale GUID folders (fixes 08 #20); deletion refuses reparse points / foreign names

## Carried from M5 (9) — `m5-checklist.md`

- ✅ Split preview: per-pane preview column, 2 px splitter, `max(min, saved)`, width written back — M6.2 / M6.4b (min 160, deviation above)
- ✅ Split preview: Ctrl+Shift+P / command bar act on the active pane, pane-header button acts on its pane — M6.2 (manual M6.2)
- ✅ Split preview: Miller → column only for a selected file — M6.2
- ✅ Split preview: non-Miller with no selection previews the folder per `PreviewShowFolderInfo` — M6.2
- ✅ Command bar preview button (accent when on, tooltip 预览面板 (Ctrl+Shift+P)) — M6.2
- ✅ Pane-header preview button in the classic split — M6.2
- ✅ Preview panel splitter minimum + width saved (last non-zero width, also when the panel was closed at exit) — M6.2 / M6.4b
- ✅ Opening the split closes both previews — M6.2
- ✅ Closing the split: left preview back to the default, right closed — M6.2

## Carried from M3 (3) — `m3-checklist.md`

- ✅ Space → Quick Look — M6.5 (manual M6.5)
- ✅ Space as a type-ahead character when `EnableQuickLook` is off — M3 + M6.5
- ◐ Settings / log mode hides the preview — the panel is inert on Home / Recycle Bin / settings and the log is its own
  window (M5.6), so nothing to hide there today; the settings page itself → **M9**

## Totals

| Section | Items | ✅ | ◐ | ⏭ | n/a |
|---|---|---|---|---|---|
| §08 | 40 | 33 | 5 | 2 | 0 |
| Carried M5 | 9 | 9 | 0 | 0 | 0 |
| Carried M3 | 3 | 2 | 1 | 0 | 0 |

(Two sub-mechanisms inside ✅ items are n/a (rewrite): the native-Image fallback and the regex probe.)

◐ / ⏭ owners: **M8** — archive-entry preview, Git block, Quick Look extract actions; **M9** — Quick Look Mica / custom
theme / font sync, settings page; **post-release** — panel PDF thumbnails / selection (PR-16), panel OCR (PR-35),
Markdown / CSV copy text (PR-12). Nothing is unassigned.

## 08 known issues (22) — fixed vs left

| # | Issue | M6 |
|---|---|---|
| 1 | `OcrTextPanel` not wired | left (optional in 08 §8.3) → PR-36 |
| 2 | Annotations only in memory | left, as legacy (per Quick Look window, survives file switches) → PR-32 |
| 3 | No label-preset editor | left, as legacy → PR-32 (editor UI with settings, M9) |
| 4 | Space / Esc swallowed by the panel viewer | **fixed** M6.2 (handed to the list) |
| 5 | Preview enabled state written but never read | **fixed** M6.2 (not written) |
| 6 | Quick Look media / archive use the original path of archive entries | n/a until archive-entry preview (**M8**); Quick Look already works on the resolved path |
| 7 | Quick Look ignores `.lnk` | **fixed** M6.5 |
| 8 | Quick Look folder count / unbounded size scan | **fixed** M6.5 (own count, capped scan) |
| 9 | Folder count ignores "show hidden" | **fixed** M6.2 |
| 10 | Rotation save re-encodes unknown formats as JPEG, lossy JPEG, no failure message | **fixed** M6.5 (lossless; hidden without encoder; toast) — leftovers PR-8 / 9 / 10 |
| 11 | Refresh after rotation targets the wrong item | **fixed** M6.5 |
| 12 | Animated GIF / WebP static | left, as legacy (prd 10) |
| 13 | Markdown WebView2 without sandbox | **fixed** (native renderer, no WebView2) M6.5 |
| 14 | Theme change does not re-colour highlighting / Markdown | **fixed** M6.3 / M6.5 |
| 15 | Unused code | n/a (rewrite) |
| 16 | Comments vs code (70 % / topmost) | n/a (rewrite; 80 %, not topmost as built) |
| 17 | Two default annotation colours | **fixed** M6.8 (one constant `annotate::DEFAULT_COLOR = PRESETS[0]`) |
| 18 | Localisation missing | partial: every new string zh / en through `strings.rs`; the other 8 languages → **M9** |
| 19 | Font preview needs an installed font; `.ttc` / WOFF name table | **fixed** M6.3 (private DirectWrite load, TTC first face) |
| 20 | Cache leftovers never swept | **fixed** M6.6 (startup sweep of stale GUID folders) |
| 21 | Cloud gate on the original path | **fixed** M6.2 (resolved target) |
| 22 | Quick Look archive "more" line missing | **fixed** M6.5 |

Fixed 14 · partial 1 (#18) · left as legacy / optional 4 (#1, #2, #3, #12) · n/a 3 (#6 until M8, #15, #16).
