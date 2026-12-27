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
| `oriel-preview` | lib | Preview logic (M6): type table / sniffing / gates, encoding, highlighting, hex, font `name`, ZIP listing, zoom / scroll / panel rules, media maths, Quick Look geometry, Markdown / CSV, PDF wire protocol + reader layout + selection + cache rules (`oriel-preview::pdf`) — pure, no Win32 | M6 |
| `oriel-search` | lib | Search logic (M7.2+): query tokenizer / parser ([syntax](#search-query-syntax-oriel-search)), §1.7 tolerant name matcher (NFKC compact form, words, one edit), never-exponential wildcard matcher, M7.3 matching / ranking layer (`Corpus`, `Session`, pinyin via `pinyin =0.11.0` MIT — table generated as integer indexes by `build.rs` since `3d77c04` —, acronyms, path keywords, top-K, `Picks`) — pure, `#![forbid(unsafe_code)]`, no Win32 / I/O / threads ("now" and local modified times are injected by the caller), no dependency on other `oriel-*` crates; third-party `unicode-normalization =0.1.26` (+ `tinyvec`, user-approved 2026-12-01) | M7.2 |
| `oriel-core` | lib | Identity, paths, logging, perf clock + JSON lines, CLI parsing; later models, settings, localisation, error types | M1.1 done |
| `oriel-thumbhost` | bin | Isolated thumbnail process for third-party handlers (JobObject-bound to the main process) | `fn main() {}` placeholder |
| `oriel-pdfhost` | bin `OrielFolderDev.PdfHost.exe` | Isolated PDFium host process (M6.6): Low integrity, Job-bound (`KILL_ON_JOB_CLOSE`), never opens user files (PDF bytes via read-only shared sections), pixels via shared sections, named pipe (current user), protocol from `oriel-preview::pdf::wire`; loads `pdfium.dll` from next to its exe | M6.6 |

Placeholder crates contain only a one-line `//!` doc comment (e.g. `//! OrielFolder render layer; implementation
follows in a later milestone.`). Do not add speculative modules to them; add code when the milestone needs it.

## Search query syntax (`oriel-search`)

One parser (`syntax.rs`) serves the search window and the in-window search. A word it does not understand is part of
the name, never an error.

| Written | Meaning |
|---|---|
| `kind:image`, `kind：image` | Filter. The colon after a known prefix can be full-width; `报告：2026` stays plain text |
| `folder:src`, `file:`, `doc:`, `pic:`, `video:`, `audio:` | Only that sort of entry. The rest of the word is a name or path, and may be empty |
| `work\report`, `src/main` | All parts but the last are folders above the entry, in this order, with others between them or not |
| `src\ app\ main` | Separate paths: any order |
| `D:\work\report` | A path that starts with a drive counts from the drive down, also when the search starts further below. Not in archives and network folders |
| `plans:tower` | The user's saved filter `plans`, as if its condition stood there. Also `plans：` |
| `"D:\My Projects\" report` | A quoted text is a path only if it has a `\` |
| `*.pdf invoice` | `ext:pdf invoice`. A pattern on its own matches the whole name |
| `ext:pdf ext:docx` | Either |
| `-draft`, `-"first draft"`, `-ext:tmp`, `-*.bak` | Leave out. Compared as written: no pinyin, no typo tolerance. Other `-` words are plain text |
| `date:2026`, `date:2026-07`, `date:2026-07-15` | That year, month or day |
| `date:week`, `month`, `year` | The last 7, 30, 365 days, from midnight |
| `date:2026-01..2026-06`, `size:10mb..1gb` | A range, both ends included |

- A filter that is written twice counts as the last one says; only extensions, exclusions and folders add up. The same
  drive path twice counts once: two saved filters can both begin with it.
- A saved filter is read once: the names of other filters in its condition are plain text, and a quote that is not
  closed ends with it. `oriel_search::is_filter_name` is the only rule for its name. Its results are always files.
- Whoever parses a query needs the user's filters: `SearchQuery::parse_with_filters`, or `SearchHooks::filters`.
- `is_content_query` tells whether `content:` was written. The search window answers that with nothing.
- `Filters` is compared as a whole to decide whether typing on can continue from the previous results. A new filter
  belongs in that struct, or the search keeps results it should have dropped.
- Known difference: `date:>2026-07-15` includes that day, `date:>2026-07` does not include July.

## Command lines of the user (`oriel-core::command_line`)

The user writes command lines such as `code.exe --goto {query}` in the settings. What goes into a place can be
anything: a pasted text, or the name of a folder that somebody else has chosen.

- The order is fixed: split into the program and its arguments, then replace the variables, then put in the texts.
  A variable with a space splits nothing, and a `%PATH%` that the user has typed stays as it is.
- A text never leaves its argument and never becomes a command. The rules are those of `CommandLineToArgvW`.
  `command_line/readers.rs` has the programs that read their arguments in another way (`cmd`, batch files, Windows
  Terminal, PowerShell, `wsl` / `bash`, shortcuts). A new one belongs there, with a test for each dangerous letter.
- A line that two programs would read differently is refused when it has a place, such as one with `""` inside of
  quotes. `release-2.0.5\tools\argv-fuzz\run.sh` compares millions of random lines with Windows.
- The file that was really found decides, not the name: "tool" can be a batch file. It is looked for once more right
  before the start, and starts by its full path. Never through `cmd /c`.
- `oriel-shell::find_program` reads the disk and the registry, so it needs a thread of its own.
- `oriel-core::custom_action` is the same for a file that was found. Its name comes from somebody else, so an action
  that would read it as a command is grey in the menu. `Terminal::command` in `oriel-shell` follows the same rule.
- `oriel-core::custom_command` holds the keywords and the usual commands. No log, performance record or search history
  gets a command line or what the user has typed for it.
- No test may start a program: two of the usual commands turn the computer off. Tests look at the program, the
  arguments and the folder.
- `oriel-shell::registry::read_text` reads a text from the registry. Do not write another one.
- Only the tests of `oriel-core` enable `Win32_UI_Shell`, to compare with `CommandLineToArgvW`.

## Dependency direction

```
oriel-app ──► oriel-ui ─┐
          ├─► oriel-render
          ├─► oriel-fs      ├──► oriel-core
          ├─► oriel-shell   │
          ├─► oriel-ops     │
          └─► oriel-preview ┘
oriel-thumbhost ──► oriel-core (and oriel-shell's thumbnail code when it exists)
oriel-pdfhost ──► oriel-core, oriel-preview (protocol only), pdfium-render
oriel-shell ──► oriel-preview (one-way: PDF protocol / cache rules; shell owns the Win32 client)
oriel-fs ──► oriel-search, oriel-ui ──► oriel-search (M7.4; oriel-search itself has no oriel-* deps): walker
  `oriel-fs::search` builds `PreparedName` + facts on its threads; the per-window search owner `oriel-ui::window::search`
  holds `Corpus` + `Session`
```

Third-party approved for the PDF path (D4, M6.1): `pdfium-render =0.9.5` (`default-features = false`, `pdfium_8125`;
pulls `libloading`) — only in `oriel-pdfhost`; `vendor/pdfium-8138/x64/pdfium.dll` (BSD-3 + bundled licences,
`SHA256SUMS`) is copied next to the exe by `tools/build-dev.ps1` (packaging in M10).

Where PDF code goes: wire protocol / reader layout / selection / cache rules → `oriel-preview::pdf`; host client,
process spawn, sections, snapshots → `oriel-shell::pdf`; reader drawing / input → `oriel-ui::window::preview::pdf`;
PDFium calls → `oriel-pdfhost` only (never PDFium in the app process).

**`oriel-officehost`** (M6.7, bin `OrielFolderDev.OfficeHost.exe`): Office → PDF via COM automation — medium IL, one
STA with message pump, late-bound `IDispatch`, `IMessageFilter`, only proven-ours private instances (warm, 120 s idle
Quit), never terminates Office, not in a Job (exits itself on parent death). `oriel-officehost ──► oriel-core,
oriel-preview, windows` (dev-dep `oriel-shell` for desktop tests). OOXML checks and progress / reuse rules →
`oriel-preview::office` (pure; `miniz_oxide =0.8.9` + `adler2` = the first compression dependency, for reading OOXML
parts); Office client → `oriel-shell::office`; Office work never on `oriel-pdf-io`.

Annotation (M6.8): model / validation / masks → `oriel-preview::annotate` (pure, `serde_json`); marks, burn and glyph
outlines → `oriel-render::ink` (enables `Win32_Graphics_Imaging` + `Win32_System_Com` for the WIC burn target);
output naming / writing → `oriel-shell::marked`, PDF export client → `oriel-shell::pdf::export`; colour dialog in
`oriel-ui` (`Win32_UI_Controls_Dialogs`). Annotation burning never happens in the PDF host. PDF host protocol **v2**
(M6.8): `TextReply` boxes in displayed points (top-left); export opcodes 8–16 + reply `0x8009`; `EXPORT_TIMEOUT`
60 s; image export ≤ 32 768 px a side / 64 MP; saved export ≤ 1 GiB; annotate sections read-only, image / replace /
render / read sections read-write.

OCR (M6.9): rules → `oriel-preview::ocr` (+ `annotate::masks::mask_chars`); WinRT worker → `oriel-shell::ocr`;
client and image text layer → `oriel-ui` (`preview/ocr.rs`, `quicklook/image_text.rs`). Quick Look only.

- Arrows point from dependant to dependency. Only `oriel-app` sees everything.
- `oriel-ui` may depend on `oriel-render` (it draws through it). Feature crates (`fs`, `shell`, `ops`, `preview`)
  must **not** depend on `oriel-ui` or `oriel-app`; they return data, the app turns it into UI.
- One rule decides what is a link and what is a cloud drive: `oriel-core::cloud`. A cloud folder has a reparse point
  too, so never test `0x400` alone. Code that opens files must also skip `cloud_only`, or Windows downloads them.
- After this program has changed files itself, call `oriel-ui::window::index::folders_changed`. The next search then
  waits (at most 2 s) until the index has read them. Without it the search shows what was there before.
- There can be several name indexes. Reach them only through `oriel-ui::window::index`, never start an
  `IndexService` elsewhere. Logs name an index by its `IndexId`: its name or drive can tell what the user has.
- Only the background thread of `window::index::external` recognizes external drives. Do not ask for a drive's bus or
  serial number elsewhere: a sleeping disk can block the caller for seconds. To know whether the index covers the
  default places or a list the user made, call `oriel_core::settings::uses_default_index_scope`.
- The indexes of network folders belong to `window::index::network` (files `name-indexes\net-<16 hex digits>.bin`).
  To know whether a path is on another computer, call `oriel_core::settings::is_network_folder`: it asks only this
  computer. A search can find files on a server that is gone, so call `pane::icons::may_read_files_in` before anything
  reads a found file for its icon or thumbnail.
- A page that lists files from many folders (a tag, the whole computer) has no current folder. Ask
  `PaneState::has_no_folder()` before a command uses the current folder; `navigation.current` is a stand-in there.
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
| Command registry, key strings, binding merge / conflict / recorder rules, palette catalog + scoring (pure) (M7.1 / M7.8) | `oriel-ui::command` (`registry.rs`, `palette.rs`) |
| Help overlay, search box + search owner, favorites / tags / Shelf / palette windows parts, shared tooltip (M7) | `oriel-ui::window::{help, search, favorites, tags, shelf, palette, index, tooltip}` |
| Query syntax, name matching, wildcard, corpus / session / ranking / picks, pinyin (pure) (M7.2 / M7.3) | `oriel-search` |
| Recursive search walker, persistent name index + USN + HDD probe (M7.4 / M7.9) | `oriel-fs::{search, index}` (features `Win32_System_Ioctl`) |
| Quick Access read / pin / unpin (STA), Windows Search `SystemIndex` queries (M7.5 / M7.9) | `oriel-shell::{quick_access, wsearch}` (feature `Win32_System_Search`) |
| Favorites snapshot / order, tag store, Shelf model (data files, pure rules) (M7.5–M7.7) | `oriel-core::{favorites, tags, shelf}` |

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
