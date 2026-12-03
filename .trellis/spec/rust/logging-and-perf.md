# Logging & Perf Instrumentation

> Both live in `oriel-core` (`log.rs`, `perf.rs`) with no third-party crates. Decided in the M1 PRD
> ("no `log`/`tracing` crate unless justified") and ADR-013 (7 days / 50 files, inherited from the legacy
> `DebugLogger`).

## Logger (`oriel_core::log`)

```rust
pub struct Logger { /* BufWriter<File>, path, ProcessClock */ }
impl Logger {
    pub fn open(paths: &AppPaths, clock: ProcessClock) -> io::Result<Self>;
    pub fn path(&self) -> &Path;
    pub fn info(&mut self, message: &str) -> io::Result<()>;
    pub fn warn(&mut self, message: &str) -> io::Result<()>;
    pub fn error(&mut self, message: &str) -> io::Result<()>;
    pub fn flush(&mut self) -> io::Result<()>;
}
pub fn log_filename(unix_seconds: u64, pid: u32) -> String;           // pure, unit-tested
pub fn files_to_delete(files: &[LogFile], now: SystemTime) -> Vec<PathBuf>; // pure, unit-tested
```

- **One file per launch**: `<data>\logs\YYYYMMDD-HHMMSS-<pid>.log`, timestamp in **UTC**, opened with
  `create_new(true)` (never appends to or overwrites another launch's file).
- Line format: `[<ms since process creation, 3 decimals> ms] <LEVEL> <message>` — the same clock as perf events, so
  log lines and perf lines can be correlated.
- Buffered (`BufWriter`); flushed explicitly at shutdown and on the error path in `run()`. With `panic = "abort"`
  nothing flushes automatically — the M1.4 panic hook must flush.
- The logger is owned by the UI thread (`&mut self` methods). Workers do not write to it directly; they send
  errors back in their results and the UI thread logs them. (If a shared logger is ever needed, add it in
  `oriel-core` deliberately; do not wrap this one in a global `Mutex` ad hoc.)
- Do not log file contents, clipboard contents, full user paths in bulk listings, or anything secret. Paths of the
  folder being opened and HRESULTs are fine.

### Retention — only touches its own files

- Rule: delete the union of files **older than 7 days** and files **outside the newest 50** (ties broken by path).
- `Logger::open` keeps **49** older files, reserving one slot for the live launch even if the wall clock went
  backwards.
- The logs directory is shared with other files: the real Dev data folder already contains a `Logs` directory, and
  the legacy logger's `Span_Debug_*.log` files (and anything a user drops there) can live next to ours.
  Retention therefore only considers entries that are **regular files** (no symlinks, no directories), are not the
  live file, and match `is_log_filename`: exactly `DDDDDDDD-DDDDDD-D+.log` (8 digits, 6 digits, ≥ 1 digit).
  `Span_Debug_20261101.log` and every other name are never deleted.
- A failed delete is logged with `warn` and does not fail start-up.

## ProcessClock (`oriel_core::perf`)

- `ProcessClock::new()` samples `GetProcessTimes` (creation time) and `GetSystemTimePreciseAsFileTime` once, then
  adds `Instant` deltas: `elapsed()` = time since **OS process creation** (includes loader/runtime start), monotonic.
- Create it on the first line of `run()`; pass it (it is `Copy`) to the logger and perf writer. Never mix
  `Instant::now()`-based origins into perf output.

## PerfWriter — JSON lines to `--out`

```rust
impl PerfWriter {
    pub fn create(path: &Path) -> io::Result<Self>;
    pub fn event_at(&mut self, event: &str, elapsed: Duration, fields: &[(&str, &str)]) -> io::Result<()>;
    pub fn flush(&mut self) -> io::Result<()>;
}
pub fn event_line(event: &str, elapsed: Duration, fields: &[(&str, &str)]) -> String; // pure, unit-tested
```

- Only created when `--out <file>` is given; otherwise perf calls are skipped (no cost in normal runs).
- One JSON object per line: `{"event":"<name>","t_ms":<ms, 3 decimals>,"<key>":"<value>",...}\n`.
  Extra fields are always JSON strings; `event` and `t_ms` are reserved keys and silently dropped if passed as
  fields. Escaping covers `"` `\` `\n` `\r` `\t` `\b` `\f` and other control chars as `\u00XX`.
- Buffered; flush at shutdown (and right after start-up events in M1.1 so a crash still leaves them).

### Event names

Lower `snake_case`, past tense or noun phrase, one name per milestone moment. Existing and planned:

| Event | Emitted | Since |
|---|---|---|
| `process_start` | `t_ms = 0` reference line | M1.1 |
| `main_entered` | First line of `run()` | M1.1 |
| `first_frame` | Software first frame presented | M1.2 |
| `gpu_ready` | D3D11 device + swap chain upgrade done | M1.2 |
| `close_requested` | `WM_CLOSE` received | M1.2 |
| `process_exit` | Just before `main` returns | M1.2 |
| `device_lost` / `device_recovery` | Device-loss handler entry / success | M1.2 |
| `gfx_*_start` / `gfx_*` (e.g. `gfx_d3d_device_drop_start`, `gfx_d3d_device_dropped`) | Shutdown steps, as in m0-shell `Gfx::shutdown(record)` | M1.2 |

Add new names to this table when you add them. Do not rename existing events — perf scripts and baselines key on
them.

### CLI flags for measurement (`oriel_core::cli::Cli`)

`<folder>` (at most one), `--out <file>`, `--exit-after-ms <u64>`, `--exit-after-first-frame`. Unknown flags and
missing/flag-like values are errors. Add new benchmark flags here (with tests in `cli.rs`), mirroring the
prototype's names (`--nav`, `--bench-scroll`, `--gpu`, …) when they are ported.

## Budgets

Adopted by the user 2026-11-11 (`docs/development-plan.md` §4.2); a milestone is not accepted if it misses one.

| Metric | Budget | Measured by | From |
|---|---|---|---|
| Cold start → file list (M1: empty window) visible | ≤ 150 ms, median of 5 | `first_frame.t_ms` | M1 |
| Window accepts keyboard | ≤ 250 ms | activation event (M1.2) | M1 |
| `WM_CLOSE` → process exit | ≤ 200 ms, exit code 0 | `process_exit − close_requested` + exit code | M1 |
| Window drag | no work per move; rate ≥ Explorer, same session | drag sampler | M1 |
| Open 5k / 25k items | ≤ 16 / ≤ 80 ms | nav events | M2 |
| Scrolling CPU p99 | ≤ 4 ms/frame, no missed frames | scroll bench | M2–M3 |
| Visible thumbnails 1080p tile 96 | cold ≤ 150 / warm ≤ 60 ms | visuals events | M3 |
| Working set without thumbnails | ≤ 150 MB | | M2 |
| Context menu | UI never blocks; warm ≤ 300 ms | | M4 |
| Search first results | ≤ 200 ms | | M7 |

## Startup rule (M6 close, 2026-11-30)

M6 added +10 ms of cold start before `main()` without anyone noticing (the steps skipped re-measuring startup under the
test-economy rule). Rules from now on:

- **No new static DLL import for a feature that is not on the first-frame path.** Add it to the `/DELAYLOAD:` list in
  `crates/oriel-app/build.rs` (today: comctl32, dbghelp, comdlg32, bcrypt, api-ms-win-core-winrt-l1-1-0, mfplat,
  mfreadwrite, propsys, mpr) or load it on first use. Check with `dumpbin /imports` when adding a `windows` feature.
- The release profile is `opt-level = "s"` (exe 5.6 → 3.9 MB; antivirus scans the exe at every start, cost grows with
  size; hot paths equal within noise). Do not switch back without a paired cold-start run.
- **Any step that adds a dependency, a crate feature or a large module re-measures cold start** (paired, alternating)
  even under the test-economy rule. Watch `main_entered` (loader time) separately from `main → first list frame`.

## M6 perf events (Dev, `--out`)

`preview_request {pane, gen}`, `preview_ready {pane, gen, type, ms}` (request → first paint), `preview_toggle`,
`preview_input_frame {pane|quicklook, ms}`, `preview_media_*` (`audio_started`, `first_frame`, `metadata_ready`,
`state`), `quicklook_open {ms, kind, load_ms, icon_ms, prepare_ms, draw_ms}`, `quicklook_switch`, `quicklook_closed
{retire_ms, abandon_ms, drop_ms, ms}`, `quicklook_gpu`, `pdf_first_page` (panel `ms` includes the 200 ms debounce),
`pdf_page_change`, `pdf_host {spawn_ms, ready_ms, pid}`, `office_progress {pane, step}`, `office_ready {pane, ms, warm,
app, copy_ms, check_ms, convert_ms}`, `office_failed {reason}`, `office_card_painted`, `ui_slow_msg` (> 8 ms),
`ui_office_msg`, `ocr_done {surface, page, ms, recognize_ms, words}`, `ocr_failed`, `ink_*`, `hold_bench`.

## M7 perf events (Dev, `--out`)

- Shortcuts / help (M7.1): `shortcut_dispatch {command, chord}`, `shortcut_unavailable {command}` (registered id whose
  feature is not built yet), `shortcut_duplicate`, `shortcut_settings_error`, `help_open`, `help_painted {ms}`.
- Search (M7.4): `search_start {root}`, `search_first_batch {ms, entries, distinct, bytes}` (keystroke → first batch
  painted), `search_keystroke {ms, names, refined, entries, distinct, bytes, update_ms, snapshot_ms, owner_queue_ms,
  delivery_ms, ui_apply_ms, paint_ms, total_ms}`, `search_walk_done {entries, distinct, ms, capped, bytes}`,
  `search_cancel {ms}` (Esc → restored frame), `search_walk_stopped {ms, pane, run}`, `search_mem {bytes, heap_bytes,
  entries, distinct, phase}`.
- Favorites (M7.5): `favorites_snapshot {ms, count}`, `favorites_snapshot_painted`, `favorites_read {ms, count,
  source}`, `favorites_pin {ms, ok}`, `favorites_unpin {ms, ok}`, `favorites_settings_error`.
- Tags (M7.6): `tags_load {ms}`, `tags_lookup`, `tags_write {ms}`, `tags_category {ms}`.
- Shelf (M7.7): `shelf_op {op}`, `shelf_anim_frame {ms}`, `shelf_restore`, `shelf_save_error`.
- Palette (M7.8): `palette_open {ms}`, `palette_query {ms}`, `palette_exec {id}`, `palette_recent_error`.
- Budgets measured in M7.10 (paired vs `40a54c2`): search first results 22 / 23–26 / 108 ms (100 k / `09` / ≈ 916 k),
  keystroke → painted medians 21.8–25.0 ms, palette / overlay open ≤ 9.5 ms, Shelf frame p99 2.65 ms.

## M7.9 perf events (Dev, `--out`)

`index_load {ms, entries, dirs, distinct, bytes, status}`, `index_usn {ms, volume, records, dirty_dirs, fallback}`,
`index_scan {ms, entries, dirs, threads, hdd_gated}`, `index_save {ms, entries, bytes}`, `index_query {ms, entries, source}`,
`content_search {ms, hits, backend}`.
