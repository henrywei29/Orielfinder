# Identity & Data

> Dev and release must be able to run side by side without sharing anything. The identity is chosen at **compile
> time**; Dev is the default. Decisions: ADR-014 (`docs/rewrite-architecture.md`), M1 PRD identity table, user rule
> [Dev-only by default](../project/dev-release-boundary.md).

## Identity table (`crates/oriel-core/src/identity.rs`)

| Item | `DEV` (default) | `RELEASE` (`--features release`) |
|---|---|---|
| `exe_name` | `OrielFolderDev.exe` | `OrielFolder.exe` |
| `data_dir_name` (under `%LOCALAPPDATA%`) | `OrielFolderDev` | `OrielFolder` |
| `mutex_name` (single instance, M1.4) | `Local\OrielFolderDev.SingleInstance.v1` | `Local\OrielFolder.SingleInstance.v1` |
| `window_class` | `OrielFolderDev.Main` | `OrielFolder.Main` |
| `current_folder_message` | `OrielFolderDev.GetCurrentFolder.v1` | `OrielFolder.GetCurrentFolder.v1` |
| `hub_class` (M5.3) | `OrielFolderDev.Hub.v1` | `OrielFolder.Hub.v1` |
| `display_name` (tray tooltip, M5.9b) | `OrielFolder Dev` | `OrielFolder` |
| `app_user_model_id` (jump list, M5.9b) | `OrielFolder.Dev` | `OrielFolder` |
| `run_value_name` (HKCU `Run`, autostart, M5.9b) | `OrielFolderDev` | `OrielFolder` |
| `thumbs_exe_name` | `OrielFolderDev.Thumbs.exe` | `OrielFolder.Thumbs.exe` |
| `pdfhost_exe_name` (M6.6) | `OrielFolderDev.PdfHost.exe` | `OrielFolder.PdfHost.exe` |
| `preview_cache_dir_name` (M6.6) | `preview-cache-v2` | `preview-cache-v2` |
| `officehost_exe_name` (M6.7) | `OrielFolderDev.OfficeHost.exe` | `OrielFolder.OfficeHost.exe` |
| `marked_dir_name` (M6.8) | `marked-files` | `marked-files` |
| `folder_tags_file_name` (M7.6) | `folder-tags.json` | `folder-tags.json` |
| `favorites_snapshot_file_name` (M7.5) | `favorites-snapshot.json` | `favorites-snapshot.json` |
| `name_index_file_name` (M7.9) | `name-index.bin` | `name-index.bin` |

```rust
#[cfg(not(feature = "release"))]
pub const CURRENT: &Identity = &DEV;
#[cfg(feature = "release")]
pub const CURRENT: &Identity = &RELEASE;
```

- Code reads identity strings **only** through `oriel_core::identity::CURRENT`. Never write `"OrielFolder…"` /
  `"OrielFolderDev…"` literals elsewhere (window class, mutex, registry key, AppUserModelID, message names, file
  names under the data dir).
- Adding an identity-scoped item (AppUserModelID, HKCU registry key, autostart `Run` value name, …) = add a field
  to `Identity`, fill it in **both** `DEV` and `RELEASE`, add a unit test asserting the Dev value and that Dev and
  release differ.
- `current_folder_message` is the contract between main windows and the compact open/save dialog's folder list
  (`file_dialog_picker/folders.rs`: registered message → hidden text child → `WM_GETTEXT`); change both sides together.
  The former `*.Listary.GetCurrentFolder.v1` name and Listary support were removed (IMP-010, 2.0.3).

## The `release` feature

- `oriel-core` declares `release = []`; `oriel-app` declares `release = ["oriel-core/release"]`. Both have
  `default = []` → **Dev unless explicitly requested**.
- Do not add `release` to any `default` list, workspace-level feature set, `.cargo/config.toml` or script.
- The bin target is named `OrielFolderDev`; producing `OrielFolder.exe` is part of release packaging (M10), not now.
- `cargo check -p oriel-app --features release` is the **only** allowed use in M1 — it proves the feature compiles
  (it is in `tools/check.ps1`). `cargo build --features release`, release exes, installers, signing: only when the
  user's current message says "放进正式版本" or "输出exe".
- `tools/build-dev.ps1` accepts **no arguments** and refuses anything else ("release features are forbidden"); keep
  it that way.

## Data directories (`crates/oriel-core/src/paths.rs`)

```rust
pub struct AppPaths { pub data: PathBuf }
impl AppPaths {
    pub fn new() -> io::Result<Self>;                         // %LOCALAPPDATA%\<data_dir_name>; error if unset/empty
    pub fn from_local_app_data(base: impl Into<PathBuf>) -> Self; // tests: explicit root, no env mutation
    pub fn logs(&self) -> PathBuf;   // <data>\logs
    pub fn dumps(&self) -> PathBuf;  // <data>\dumps (M1.4)
    pub fn ensure_logs(&self) -> io::Result<PathBuf>;
    pub fn ensure_dumps(&self) -> io::Result<PathBuf>;
}
```

- Construction creates nothing; directories are created lazily by `ensure_*`.
- Dev data: `%LOCALAPPDATA%\OrielFolderDev`; release: `%LOCALAPPDATA%\OrielFolder`. Plain files (no MSIX, no
  package identity APIs, no `ApplicationData`): settings JSON (M1.4, atomic temp + `ReplaceFileW`, versioned,
  unknown keys preserved), `favorites-snapshot.json` (M7.5, loaded after first frame; legacy MSIX snapshot never read),
  `folder-tags.json` (M7.6, loaded after first frame, strict v1 validation, read-only safe mode on error, atomic replace;
  legacy store never read), `name-index.bin` (M7.9, loaded after first frame, `ORIX` v1 binary + FNV-1a checksum + atomic
  replace, safe background rebuild on corrupt/incompatible file), `logs\`, `dumps\`, later caches.
- `%LOCALAPPDATA%\OrielFolderDev` already exists on the user's machine with legacy content (e.g. `ThumbCache`,
  legacy log files). New code must never delete or rewrite files it did not create there — see log retention in
  [Logging & Perf](./logging-and-perf.md#retention--only-touches-its-own-files).
- Tests and scripts that launch the exe set `LOCALAPPDATA` to a temp directory (as
  `crates/oriel-app/tests/startup.rs` does with `CARGO_TARGET_TMPDIR`) so they never write into the user's real Dev
  data. Manual test folders go under `D:\project\Orielfolder\测试文件夹` (read-only fixtures), never drive C.
- **Settings keys added in M7** (all in the M5 settings store `settings.json`, merge-on-save, written off the UI thread;
  read now, settings pages in M9): `KeyBindingsJson` (09 §8.5 overrides; M7.1), `SearchPicksJson` (≤ 256 oldest-first
  `[normalised query, corpus-relative path]`; M7.4), `FavoritesOrderJson`, `ShowFavoritesTree`, `SidebarShowFavorites`,
  `FolderCustomIconsEnabled` (M7.5), `FolderTagsEnabled`, `ColorLabelsExpanded` (M7.6; tag **names** live in
  `folder-tags.json` `Names`), `ShelfEnabled`, `ShelfSaveEnabled`, `ShelfAutoCollapse`, `ShelfItemsJson`,
  `AnimationsEnabled` (read case-insensitively; M7.7), `RecentCommandIds` (`|`-separated, ≤ 8; M7.8),
  `PersistentIndexEnabled` (default true), `IndexRootsJson`, `IndexExcludedPathsJson` (M7.9; the running
  `IndexService` does not hot-reload them yet — M9 wires a rebuild on save). Env `ORIEL_INDEX_ROOTS` overrides the index
  roots for Dev / test runs (see [Testing & Verification](./testing-and-verification.md)).
- Registry: only under HKCU, only identity-scoped keys, and never the release identity's keys from a Dev build. Dev
  must not take over system file associations (spec 14).

## Wrong vs Correct

```rust
// Wrong — hard-coded name; a release build would share Dev's mutex and data
let mutex = CreateMutexW(None, true, w!("Local\\OrielFolderDev.SingleInstance.v1"))?;
let dir = PathBuf::from(std::env::var("LOCALAPPDATA")?).join("OrielFolderDev");
```

```rust
// Correct — everything derived from the compile-time identity
let name = HSTRING::from(oriel_core::identity::CURRENT.mutex_name);
let paths = oriel_core::paths::AppPaths::new()?;
```

## Preview cache and PDF host (M6.6)

- Preview cache root: Dev, `D:\project\Orielfolder\dev-data\scratch` exists and the run is not isolated → `D:\project\Orielfolder\dev-data\scratch\<data_dir_name>\preview-cache-v2`;
  otherwise `%LOCALAPPDATA%\<data_dir_name>\preview-cache-v2`; release always under `%LOCALAPPDATA%`. One `{GUID}`
  folder per document; deletion only of our own direct-child valid-GUID folders without reparse points and with only
  allow-listed leaf names; stale-folder sweep after the first frame. The legacy `preview-cache` folder is **never** read,
  written or cleaned.
- Leaf allowlist in a `{GUID}` folder (M6.7): `source.pdf|doc|docx|xls|xlsx|ppt|pptx`, `preview.pending.pdf`,
  `preview.pdf`. Office pipe `\\.\pipe\oriel-officehost-<pid>-<guid>` (current user only).
- `pdfium.dll`, `<pdfhost_exe_name>` and `<officehost_exe_name>` must sit next to the main exe (Dev: `tools/build-dev.ps1`; release packaging M10).

## Annotation exports (M6.8)

`marked_files_root`: release → `Documents\<data_dir_name>\marked-files`; Dev isolated run → under the isolated
`LOCALAPPDATA`; Dev with `D:\project\Orielfolder\dev-data\scratch` → `D:\project\Orielfolder\dev-data\scratch\OrielFolderDev\marked-files`; else `Documents\OrielFolderDev\marked-files`.
Never cleaned. Files are created with `CREATE_NEW` only (`{stem}_标记.pdf`, `(2)`, `(3)`…), never overwritten.
