# M8 — Archives and external integrations

## Goal

On top of M7 (`e201614`, M7 closed; cold start ≈ 106–121 ms, first-frame WS ≈ 33.5 MB): everything of spec chapter 07
(archives: compress, extract, ZIP browsing, OtterZip native engine for non-ZIP extraction, ZIP name encoding) and the
not-yet-built parts of chapter 10 (virtual-location routing, FTP / FTPS / SFTP, network / UNC / SMB bookmarks / network
shortcuts, WSL, cloud drives + sync badges, Git status, Listary, default file manager), plus every item earlier
milestones moved to M8 (list below). Done when: **Listary gets the current folder; archive behaviour matches chapter 07;
checklists 07 and 10 are fully ticked** (dev plan §3 M8).

Sources of truth: `docs/development-plan.md` §3 M8 (incl. 未来方向: own extract / compress engine, quick network probe),
§4.2, §4.3 M8 manual list, §4.4; `docs/spec/07-archives.md` (whole chapter, 39-item checklist, 26 known issues),
`docs/spec/10-integrations.md` §1–§6, §13, §14 (+ §8 menu tables for the M8 items, §12.2 FolderContextLauncher; the
§7–§12 menu / Shell / ShellNew / terminal items and §15 jump list were done in M4 / M5), `90-checklist.md` §07 §10,
`91-known-issues.md` §07 §10, `01-architecture-startup.md` (command line, `delegate_to_explorer`), `14-platform-packaging.md`
(Dev / release identity, default file manager rules), `.trellis/spec/rust/` (all; esp. `crate-boundaries.md`,
`threading.md`, `windows-and-workspaces.md` message / timer ids, `identity-and-data.md`, `logging-and-perf.md` startup
rule, `testing-and-verification.md` M7 hooks + `ORIEL_INDEX_ROOTS`, `unsafe-and-com.md`, `error-handling.md`).
Legacy reference (read-only, `legacy/v1/src/OrielFolder/OrielFolder/`): `Helpers/{ArchivePathHelper,ZipEntryNames,
ZipEntryNameEncoding,ArchivePreviewResolver,UncPathHelper,ListaryFolderPath,ClipboardInteropHelper}.cs`,
`Services/{ArchiveProvider,ArchiveReaderService,FileSystemRouter,IFileSystemProvider,LocalFileSystemProvider,FtpProvider,
SftpProvider,ConnectionManagerService,NetworkBrowserService,WslDistributionService,CloudStorageProviderService,
CloudSyncService,GitStatusService,ListaryWindowBridge,DefaultFileManagerService}.cs`, `Services/Archive/*`,
`Services/FileOperations/{CompressOperation,ExtractOperation,CopyFileOperation,DeleteFileOperation}.cs`,
`ViewModels/{FolderViewModel,ExplorerViewModel,GitStatusBarViewModel,MainViewModel}.cs`, `Models/{ConnectionInfo,
CloudState,DriveItem}.cs`, `MainWindow.{xaml.cs,NavigationManager,DragDropHandler,ListaryIntegration}.cs`;
`legacy/v1/src/OrielFolder/Listary.FileAppPlugin.OrielFolder/*`, `legacy/v1/{build-listary-plugin,connect-listary}.ps1`;
`legacy/v1/third_party/otterzip/*` (DLL ABI 9, licences, verify script); legacy tests named in 07 §测试覆盖.

### Items moved here by earlier milestones

| From | Item | Step |
|---|---|---|
| M3 | `archive://` / `.lnk` into archives; Git column (Details); cloud badges; Home cloud / network cards; drive click → FTP(S) dialog | M8.2 / M8.9 / M8.8 / M8.7 / M8.5 |
| M4 | archive entries pasted / dragged out (extract to temp, forced copy); "remote operations always" show the progress panel; pause for compress / extract; menu items extract / compress; Photos with folder context (10 §12.2, "only if cheap") | M8.3 / M8.6 / M8.4 / M8.4 / M8.10 |
| M5 | sidebar cloud / network groups; blank-area menu 浏览网络 / 连接到服务器; toolbar 解压; `ms-settings:` and archive paths in the address bar; archive drop targets refused | M8.8 / M8.7 / M8.5 / M8.4 / M8.1 / M8.2 |
| M6 | archive-entry preview (≤ 16 MiB, temp, failure → basic info) incl. 08 #6; Git last-commit block; Quick Look 解压到此处 / 解压到… | M8.3 / M8.9 / M8.4 |
| M7 | Git / cloud / network commands in palette + shortcut table (`span.settings.toggle.git`, `span.settings.sidebar.cloud`, `span.settings.sidebar.network` are `Command::Unavailable` today); ZIP search results open by navigating into the ZIP; search inside a ZIP location | M8.9 / M8.8 / M8.7 / M8.2 |

Not M8 (do not build): everything the dev plan lists under M9 (settings window and pages — incl. the settings UI for
`ZipLegacyCodePage`, Git, sidebar toggles, default file manager switch —, the 7 carried M5 navigation items, themes,
languages, onboarding); dev plan M8 "未来方向" (own extract / compress engine à la rustyfiles) unless decision 9 says so.

## Budgets (exit criteria)

| Metric | Target |
|---|---|
| Cold start → list, close → exit (code 0), first-frame working set cold start (warm, median) **≤ 200 ms** (user 2026-12-04, Q1: "我能接受在200ms以内打开都没问题…第一次打开可以慢一点但不要超过1秒"; was 150 ms), **first launch after boot ≤ 1 s**; close → exit ≤ 200 ms; working set ≤ 150 MB. **No new work before the first frame**: no `connections.json` / credentials read, no Git discovery, no cloud registry scan, no OtterZip / libssh2 / TLS load, no network enumeration, no new static imports (check `dumpbin /imports`). New crates / modules → cold start re-measured in that step (startup rule) |
| Close → exit with: a ZIP extract running, a compress running, a non-ZIP (OtterZip) extract running, an FTP and an SFTP transfer running, a network enumeration / share listing hung on a dead server, a `git status` running | ≤ 200 ms each, code 0 (signal and abandon, never join, never wait for a server — the legacy 5 s dispose wait is **not** kept) |
| Enter a ZIP (first list painted) | 10 000 entries ≤ 100 ms; 100 000 entries ≤ 500 ms (central directory parsed once, off the UI thread) |
| Navigate inside an already-opened ZIP (sub-folder, up, back) | ≤ 16 ms (archive index cached — fixes 07 #14) |
| Compress / extract | UI thread max block ≤ 16 ms while running; progress ≤ 100 ms cadence; ZIP extract of a 10 000-small-file archive and compress of the same tree **not slower than Windows Explorer** on the same machine (numbers recorded; rustyfiles 3.6 s vs Explorer 32.4 s is the 未来方向 reference) |
| Archive entry open / preview | entry ≤ 16 MiB → preview painted ≤ 150 ms after selection (warm, cached temp ≤ 50 ms) |
| Remote (local test server) | list 1 000 entries ≤ 300 ms after connect; connect dialog never freezes the UI; transfers stream (memory independent of file size — fixes 10 #7) |
| Network / UNC / WSL | a dead or sleeping server never blocks a UI frame (≤ 16 ms); error shown ≤ 2.5 s with the quick probe (decision 8) |
| Cloud / Git badges | no extra file I/O per row for cloud (attributes from the enumeration); Git status off the UI thread, badges ≤ 300 ms after the list for a repo with `.git\index` ≤ 5 MB; nav warm p95 5 k / 25 k and scroll p99 per view unchanged (Git column / badges visible) |
| Listary query | reply on the UI thread ≤ 1 ms; a busy UI thread never blocks Listary (its 250 ms timeout returns empty) |
| Window drag, scroll, nav, preview, search budgets | unchanged (§4.2, M6 / M7 prd) |

## Decisions for M8 (hub proposals, 2026-12-03; ⚠ = third-party / system integration)

**All decided by the user on 2026-12-03**: decision 1 as recorded below; **decisions 2–12 = the hub's default proposals**
("第 2–12 项都按默认方案"). That means: 2 own ZIP code in new crate `oriel-archive` + `miniz_oxide`; 3 OtterZip DLL
(ABI 9) copied into `vendor/otterzip/` with hash check; 4 `suppaftp` (native-tls / SChannel) + SFTP via **`russh` +
`russh-sftp`** (user change 2026-12-03, see decision 4), in-process; 5 DPAPI `credentials.dat` in the v2 data root; 6 local test servers in a Python venv under
`D:\codex\m8-servers\` (`pyftpdlib` + `pyOpenSSL` + `asyncssh` from PyPI — download approved), 127.0.0.1 only,
throw-away accounts, deleted at step end; 7 legacy Listary plugin built from a copy under `D:\codex\m8-listary\`, the
user installs it (admin); 8 default-FM service only, Dev disabled, tests on `HKCU\Software\OrielFolderDevTest\<run>`,
UI in M9; 9 quick SMB probe **included in M8.7**; 10 fix / keep lists as written, incl. the "记住密码" checkbox (default
off); 11 settings read now, UI in M9; 12 code placement as written. A step may still ask when its brief round finds a
reason the default does not work (e.g. exe size / cold start for decision 4 → separate host process).

1. **DECIDED 2026-12-03 by the user** ("就按这么分工把，先不并行，你可以开始了"): Claude hub runs M8.1, track A
   (M8.2–M8.4) and M8.11; **Antigravity runs track C (M8.8–M8.10) and track B (M8.5–M8.7)** (B was offered as optional
   and accepted with the split — the user may still take it back); **sequential in the one worktree `oriel-v2`**, no
   second worktree. Order: M8.1 → M8.2 → M8.3 → M8.4 → (handover to Antigravity) M8.8 → M8.9 → M8.10 → M8.5 → M8.6 →
   M8.7 → (back to the Claude hub) M8.11. Each step starts only after the previous one is committed with the user's
   approval. Handover instructions for Antigravity: `antigravity-handoff.md`.
   Original proposal: 11 steps (table below). M8.1 (virtual-location framework) first and alone — it is a
   data-model / routing change everything else builds on. After it three tracks can run: **A archives** M8.2 → M8.3 →
   M8.4, **B remote / network** M8.5 → M8.6 → M8.7, **C local integrations** M8.8 cloud, M8.9 Git, M8.10 Listary /
   default FM (C does not depend on M8.1 except M8.10's path rules). The user asked to let **Antigravity run part of
   M8**; proposal: Antigravity takes track C (and B if wanted), the Claude hub keeps M8.1, track A and M8.11.
   **Parallel or sequential?** Default: sequential in the one worktree `oriel-v2` (single writer, no merges). Parallel
   only if the user approves a second worktree per extra track (e.g. `D:\project\Orielfolder\oriel-v2-m8c`, branch
   `rewrite/v2-m8c` off the M8.1 commit; the hub merges it back into `rewrite/v2` with the user's approval). Shared hot
   spots between tracks (merge risk): `oriel-ui::command::registry.rs`, sidebar, context-menu tables, Details column
   list, `settings` key lists — message / timer ids are **pre-allocated per step** (see "Ids") so they never collide.
2. **ZIP code** (browse / read / write / name encoding): proposal — own code in a **new pure crate `oriel-archive`**
   (`#![forbid(unsafe_code)]`, no Win32 / I/O ownership beyond `Read + Seek` / `Write` traits, code-page decoding
   injected by the caller): central directory + ZIP64, implicit folders, NFC names, EFS / auto / code-page decoding
   rules, CRC32, zip-slip / ADS / `:` rules, deflate + stored via the already-approved **`miniz_oxide =0.8.9`** (in
   `oriel-preview` since M6.7) — **no new third-party crate**. Alternative: the `zip` crate (more deps, encoding rules
   still ours). `oriel-preview::archive` (M6 summary reader) is moved onto `oriel-archive` in M8.2.
3. ⚠ **Non-ZIP extraction engine** (`.7z .rar .tar .gz .bz2 .xz .tgz .tbz2 .txz .tar.* .cab`): proposal — keep the
   **OtterZip native engine** named by the dev plan: copy `legacy/v1/third_party/otterzip/{x64/otterzip_ffi.dll,
   VERSION.txt, README.md, UNRAR-LICENSE.txt}` into `vendor/otterzip/` with a `SHA256SUMS` check (sha256
   `1b13da90…d214ed`, ABI 9, 5.9 MB, static CRT, includes UnRAR → RAR extract only, never create; licence file shipped
   next to the exe), `LoadLibraryExW` from the exe directory only, lazily on the first non-ZIP extract, ABI == 9 check,
   x64 only; `tools/build-dev.ps1` copies it next to the exe. Alternatives: (b) Windows' own `tar.exe` (libarchive;
   no per-entry progress, behaviour varies by Windows build); (c) Rust crates per format (`sevenz-rust`, `tar`,
   `flate2`/`bzip2`/`xz` …, no RAR without a C build). Own engine = 未来方向 (dev plan).
4. ⚠ **FTP / FTPS / SFTP libraries**: proposal — **`suppaftp`** (sync API; FTPS via `native-tls` → Windows SChannel, no
   OpenSSL) + **`ssh2`** (libssh2 vendored, WinCNG crypto backend, built with the MSVC toolchain; sync API fits our
   worker threads). Alternatives: (b) pure Rust `russh` + `russh-sftp` (needs a tokio runtime, larger); (c) own FTP
   client over `std::net` + SChannel and `ssh2` for SFTP. All remote code runs on per-connection worker threads;
   exe size growth and cold start are measured in M8.5 (if the size costs start-up, the fallback is a separate
   `OrielFolderDev.Remote.exe` host process like the PDF host — asked then, not now).
   **User change 2026-12-03 (during M8.5): SFTP uses `russh` + `russh-sftp` instead of `ssh2`**, because libssh2's
   WinCNG backend cannot load passphrase-protected keys, new-format OpenSSH keys, or ed25519 / ECDSA keys. FTP / FTPS
   stays `suppaftp`. M8.5 records exe size and cold start in `m8.5-notes.md`; if the size is unacceptable, fall back to
   `ssh2` + the `ssh-key` crate to decrypt RSA keys. The tokio runtime must start lazily on the first SFTP connect
   (nothing before the first frame).
   **Q1 resolved 2026-12-04 (user)**: the remote stacks stay **in the main exe** (option C: no extra process / DLL, no
   first-connect delay). The cold-start budget becomes ≤ 200 ms warm (M8.5 measured ~170 ms) and ≤ 1 s for the first
   launch after boot. If a later step pushes the warm cold start over 200 ms, the plan is option D: move the remote code
   into `oriel_remote.dll`, loaded silently on a background thread a few seconds after the first frame (like OtterZip).
   Size work (`opt-level="z"` for the remote crates, etc.) → after-main.
5. ⚠ **Credential storage**: proposal — like legacy: `credentials.dat` in the v2 data root, DPAPI `CryptProtectData`
   (CurrentUser, no extra entropy), `connections.json` without secrets, atomic temp + replace + `.bak`; legacy files
   never read (import is M9 / D2). Alternative: Windows Credential Manager (`CredWriteW`, visible to the user in
   控制面板 → 凭据管理器). New identity rows `connections_file_name`, `credentials_file_name`.
6. ⚠ **Test servers for FTP / FTPS / SFTP** (this machine has no WSL and no OpenSSH server, only the client): proposal —
   a Python venv under `D:\codex\m8-servers\venv` (Python 3.13 is installed) with **`pyftpdlib`** (+ `pyOpenSSL` for
   FTPS) and **`asyncssh`** (SFTP server), installed from PyPI by the step session after the user's OK, bound to
   `127.0.0.1`, random ports, throw-away account / key / self-signed cert per run, deleted at step end. Alternatives:
   (b) Windows "OpenSSH Server" optional feature (admin install, a system service — the user would do it);
   (c) Rust test-server crates as dev-dependencies (heavy compile); (d) a test server address the user provides.
   SMB: tests use `\\localhost\<admin share>` read-only probes and an unreachable TEST-NET address (`\\192.0.2.1`) for
   the dead-server path — no share is created on the machine.
7. ⚠ **Listary plugin**: the v2 endpoint already exists (M1: `OrielFolderDev.Listary.GetCurrentFolder.v1`, carrier
   child window, `oriel-core::ipc` normalisation, `single_instance.rs` test) and the v2 process name is still
   `OrielFolderDev` → the legacy Listary 6 plugin should work unchanged. Proposal: M8.10 builds the legacy plugin from
   a **copy** under `D:\codex\m8-listary\` (legacy stays read-only), the **user** installs it with the legacy
   `connect-listary.ps1` (admin, backs up first) and checks Quick Switch live; porting the plugin into the v2 repo and
   the release name are M10. Alternative: port the plugin source into the v2 repo now (`integrations/listary/`, adds a
   .NET project to the Rust repo).
8. ⚠ **Default file manager**: Dev may never take over (spec 14, user rule). Proposal — M8.10 implements the service:
   identity flag `allows_default_associations` (Dev `false`, release `true`), `.reg` text generation for set / restore
   (`DelegateExecute=""`, keep foreign values, `shell\open` removal rule, leftover-key repair, `IsDefault` matching the
   real exe name — fixes 10 #20), non-packaged → direct HKCU writes without UAC (no regedit / runas), `SHChangeNotify`;
   all writers take a registry root so tests run against `HKCU\Software\OrielFolderDevTest\<run>`; Dev entry points
   disabled; the settings switch / repair card / export buttons are M9 UI. Nothing in Dev ever writes the real keys.
9. **Network quick probe** (dev plan M8 "未来方向"): TCP connect to 445 / 139 with a 2 s limit before listing a UNC
   server, cached 5 s (no answer) / 60 s (answer); skip `\\wsl$`, `\\wsl.localhost`, `\\tsclient`, WebDAV, localhost,
   non-SMB mapped drives; a name still resolving at the limit is not "no answer". Proposal: **include in M8.7** (small,
   keeps the ≤ 2.5 s budget above). Otherwise it stays in 未来方向 and the UNC budget becomes "Windows' timeout, UI free".
10. **Known issues — fixed while porting** (default): 07 #2 (`.7z` never browsed), #3 (corrupt / encrypted ZIP shows an
    error, not an empty list), #7 (cancel / failure cleans partial output), #8 (unreadable files reported, empty folders
    kept), #9 (folder `My.Project` → `My.Project.zip`; collisions with folders), #10 (`/` entry names), #12 (open-entry
    temp per archive, cleaned, errors shown), #13 (relative structure kept when materialising), #14 (index cache), #15–#17
    (exact entry types, path parsing), #18 (code page validated), #19 (changing the code page refreshes open archive
    views), #20 (UNC breadcrumbs), #23 (extract undo deletes only what it created), #24 (own reader, order-independent),
    #25 (n/a, licence files rewritten); 10 #1 (FTP network shortcut opens the new-connection dialog), #2 / #4 / #27
    (TOFU kept on edit, explicit mismatch prompt with re-trust, SHA-256 fingerprints), #3 / #8 (edit / re-register
    releases the old connection), #5 (FTPS: explicit TLS on 21 by default, implicit TLS on 990 as its own choice), #6
    (error classification order), #7 (streaming transfers), #10 (folder Git badges aggregated from children), #11 (Git
    cache invalidated by our file ops and the watcher; status bar follows the setting live), #12 (no 128 K truncation),
    #13 (pinned / unpinned semantics like Explorer; `Syncing` / `PendingUpload` only if a cheap source exists), #20,
    #25 (`\\wsl$` children keep the `\\wsl$` prefix), #26 (full "主机不能为空" text). **Kept as legacy unless the user
    asks**: 07 #1 (only ZIP browsable), #4 (no password support), #5 (no smart extract), #6 (native path: no pause —
    the pause button is disabled for it), #11 (ZIP only, one level), #21 (Miller: selecting a ZIP expands it — but the
    preview summary still shows), #22 (nested archives open via the default app); 10 #9 (password typed in the prompt
    not saved — proposal: add a "记住密码" checkbox, default off). 10 #14–#19, #21–#24 are M4 / legacy-only / M10 items.
11. **Settings read now, UI in M9** (like M6 / M7): `ZipLegacyCodePage` (0 auto / 949 / 936 / 950 / 932 / 1252, invalid →
    0), `ShowGitIntegration` (default true), `SidebarShowCloud`, `SidebarShowNetwork` (default true), `MillerClickBehavior`
    only if M8.2 needs it (#21 kept as legacy otherwise), `SkipOfficeTemporaryFiles` (exists). The three M7
    `Command::Unavailable` ids become real toggles (M8.7 network, M8.8 cloud, M8.9 Git) with palette entries.
12. **Where the code lives** (proposal, `crate-boundaries.md` gets the rows at M8 close): pure archive format →
    `oriel-archive` (decision 2); virtual-location model + routing + URI / UNC / `archive://` parsing (pure) →
    `oriel-core::location` (extended) ; folder-source providers → `oriel-fs::{route, archive, remote, network, wsl}`
    (Win32 / network on worker threads); OtterZip loader + FFI → `oriel-fs::archive::native` (or `oriel-ops` if it
    must own progress — decided in M8.4's brief round); compress / extract jobs → `oriel-ops` (M4 pipeline: progress
    panel, cancel, undo, action log); temp materialisation, virtual-file data objects → `oriel-shell::{dragdrop,
    clipboard}` + `oriel-fs::archive::staging`; credentials / connections store → `oriel-core::{connections}` (DPAPI
    call in `oriel-shell` or `oriel-fs`, since `oriel-core` stays UI-free and minimal — decided in M8.5); cloud detection
    + Git service → `oriel-fs::{cloud, git}`; default FM service → `oriel-shell::default_fm`; dialogs (connect, password,
    browse network, remote properties) → `oriel-ui::window::dialogs` (one modal-dialog helper shared by all four).

## Ids (pre-allocated so parallel tracks never collide)

`WM_APP + 75` is the highest taken (M7.8). M8: `+76` M8.1 virtual-folder results, `+77` M8.2 archive index ready,
`+78` M8.3 materialise / open-entry done, `+79` M8.4 archive job events (if the M4 ops message is not reused), `+80`
M8.5 remote connect / list results, `+81` M8.6 remote op events (if M4's is not reused), `+82` M8.7 network enumeration
/ probe results, `+83` M8.8 cloud roots ready, `+84` M8.9 Git status ready, `+85` M8.9 Git status bar. Timers (taken
≤ 39): `40` M8.2, `41` M8.5, `42` M8.7, `43`–`44` M8.9. Dialog control ids from `200` (M8.5: 200–239, M8.7: 240–259).
A step that needs more takes the next number **inside its own range** and notes it in the owning module comment.

## Steps (each = its own child session; **all code by Codex**; brief = `m8.N-brief.md` + `m8-rules.md`)

| Step | Scope | Depends on | Track |
|---|---|---|---|
| M8.1 | **Virtual locations and routing** (foundation): location model beyond `PathBuf` (`archive://`, `ftp(s)://`, `sftp://`, `\\server` roots, `\\wsl.localhost` / `\\wsl$` roots), folder-source provider trait + loader routing with generations / cancel, capability flags (read-only, no watcher, no folder size, no Shell menu, no thumbnails), address-bar parsing (incl. `D:\a.zip\sub`, URIs, `ms-settings:` → ShellExecute — M5 item), breadcrumbs / up / back / history for virtual paths, write-command + drop-target + menu gating with the "只读" toast, UNC existence checks off the UI thread, Listary normalisation for virtual paths, a test-only fake provider via Dev hook | M7 | — |
| M8.2 | **ZIP reading and browsing**: crate `oriel-archive` (read side + encoding rules), `oriel-preview::archive` moved onto it, archive index cache, `archive://` provider, enter / browse in every view (Miller select-expands, others double-click / Enter, `.lnk` / search results / address bar into a ZIP), sorting / implicit folders / NFC / newest-descendant folder times, corrupt / encrypted / missing → error text, `ZipLegacyCodePage` + live refresh, read-only gates for all 07 §归档内的只读限制 items, searching inside a ZIP location (walks the cached index) | M8.1 | A |
| M8.3 | **Archive entries out**: materialise (copy / paste to Explorer and in-app = forced copy, drag-out delayed, keeps relative structure, `OrielFolderDevArchive_*` temp prefix, 1 h cleanup), open entry with the default app (per-archive temp, cleaned, errors shown), preview panel + Quick Look for entries ≤ 16 MiB (type allow-list, 48-file reuse dir, key with archive time + encoding; 08 #6) | M8.2 | A |
| M8.4 | **Compress and extract**: own ZIP writer (Fastest-equivalent level, 1 MiB buffers, pause / cancel, cleanup, undo = delete), ZIP extract (zip-slip, `:` / ADS skip, CRC, per-entry errors ≤ 3 shown, all-failed = failure, undo deletes only created items), OtterZip native extract (decision 3; error code → 11 messages; output limit = free space − 64 MiB; no pause), target naming rules, entries: menus (压缩为 ZIP / 解压到此处 / 解压到文件夹…), toolbar 解压 (M5), Quick Look extract actions (M6), M4 ops pipeline (progress, undo, action log), `vendor/otterzip` + licence copy in `build-dev.ps1` | M8.2 | A |
| M8.5 | **Remote connections core**: FTP / FTPS / SFTP providers (decision 4) behind the M8.1 trait, active-connection table (longest prefix, release on unregister / exit without waiting), connect / edit / delete / password dialogs (shared modal helper), `connections.json` + DPAPI `credentials.dat` (decision 5), TOFU with explicit mismatch prompt, keep-alive / reconnect, listing + error classification, saved connections in the sidebar (order SMB → FTP → FTPS → SFTP), blank-area menu 连接到服务器…, drive click → dialog (M3 item), local test servers (decision 6) | M8.1 | B |
| M8.6 | **Remote file operations**: copy / move local ↔ remote ↔ remote as streaming jobs in the M4 pipeline (progress panel always for remote, cancel, no undo, conflict rule per 10 §2.13 or better), permanent remote delete with confirmation, new folder, rename, remote properties dialog, preview / thumbnails / hash / watcher / clipboard / Git / Shell menu exclusions for remote paths | M8.5 | B |
| M8.7 | **Network, UNC, WSL**: browse-network dialog (WNetOpenEnum 5 s, NetShareEnum disk shares, SMB bookmarks into `connections.json`), `\\server` share listing (per-server gate, failure memory 30 s, F5 retry), quick probe (decision 9), Network Shortcuts + mapped drives in the sidebar network group (锁 badge for FTP shortcuts without a saved connection → new-connection dialog, fixes 10 #1), disconnect, `\\wsl.localhost` / `\\wsl$` distro listing from `HKCU\…\Lxss` (exists probe off the UI thread), Home network cards (M3), `span.settings.sidebar.network` + palette | M8.1, M8.5 (store, dialogs) | B |
| M8.8 | **Cloud drives and sync badges**: 3-layer detection (SyncRootManager, navigation-pane CLSIDs, OneDrive / Dropbox / iCloud rules; HKLM / HKCU read-only) after the first frame, sidebar cloud group + Home cloud cards, badges from enumeration attributes in Miller / Details / List / Icons (Synced / CloudOnly, Explorer pinned semantics), preview / thumbnails never hydrate cloud-only files (verify M6 path), `span.settings.sidebar.cloud` + palette | M7 (independent of M8.1) | C |
| M8.9 | **Git status**: git.exe discovery after the first frame (lazy), repo detection (15 levels, skip network / removable / CD, cache), `status --porcelain=v1 -z` on a worker (8 s timeout, `.git\index` > 5 MB guard, 30 s cache + invalidation, folder aggregation), Miller 14 px badges over cloud badges, Details Git column (sortable, M3 item), per-pane Git status bar (300 ms debounce, width tiers, flyout: counts / 5 commits / 20 files), preview-panel last commit (M6 item), `ShowGitIntegration` + `span.settings.toggle.git` + palette, column reload on toggle | M7 (independent of M8.1) | C |
| M8.10 | **Listary, default file manager, launchers**: Listary endpoint re-checked for every M8 location (archive / remote / server root / WSL root → empty; Miller active column; `labels://` → empty), plugin build + user install + live Quick Switch check (decision 7), default-FM service (decision 8, Dev disabled, test registry root only), Photos with folder context (10 §12.2, "only if cheap", else ⏭ with reason), jump list re-check (M5, read-only) | M8.1 (path rules) | C |
| M8.11 | **Acceptance**: `check.ps1` ×2, Dev build, paired perf vs `e201614` (all budget rows + §4.2), `m8-checklist.md` (07 ×39, 10 ×55 incl. the M4-done menu items re-listed, moved items above), §4.3 M8 manual list, §4.4 regression baseline, dev-plan / after-main / spec staging `D:\codex\m8close-staging\` with a hash-checked install script for the user | all | — |

**Test economy (user rule 2026-11-25)**: inside M8 nothing already tested is re-tested; each step verifies only what it
changes (one green `check.ps1`; perf only for metrics the step can affect); the hub accepts on the child's report
without re-running; every full re-run (paired perf of all metrics, regression baseline, checklist) happens once in M8.11.

Each step: `m8.N-brief.md` (hub) + `m8-rules.md` → child session (`start_session` user_asked, fresh, `use_worktree`
false, title "M8.N <简短中文名>"; or an Antigravity session given the same two files) → Codex writes all code → child
accepts on Codex's report → `tools/check.ps1` once green (0 warnings) → Dev build into `build\m8N-target` → real-app
smoke with isolated `LOCALAPPDATA` + private `ORIEL_INSTANCE_SCOPE` + `ORIEL_INDEX_ROOTS`, Dev hooks / posted messages
only, PrintWindow screenshots → perf on the normal desktop (only what the step can affect) → `m8.N-notes.md` +
`D:\codex\m8-manualN\demo.cmd` + Chinese manual steps → hub: Trellis sync (`task.json`, `add_session.py`,
`handoff.md`), Chinese report to the user → commit only after the user's explicit approval.

## 正式版后 bug (post-release bugs)

User rule 2026-11-25: any bug or budget miss that does not touch the foundation / framework (threading, exit, render,
data model, crate boundaries, APIs other steps build on) is recorded here and fixed after release — not inside M8.
Optimisations of finished features → `docs/after-main-checklist.md` (via staging); unbuilt ideas → the dev plan's
"未来方向" (via staging). Optimisations that need foundation changes are asked first.

| # | Step | Item | Measured vs budget | Planned fix |
|---|---|---|---|---|
| PR-M8-1 | M8.1 | UI-thread `is_dir()` that can hit UNC paths: `window/split.rs:320` (right-pane path from settings, may be UNC), `split.rs:84` (`USERPROFILE`, may be redirected), `split.rs:79` (`SystemDrive`), `window/instance.rs:221` (`shell:` folder after resolve) | not measured (needs a redirected profile / UNC right pane) | move to the loader's worker check like the address bar |
| PR-M8-2 | M8.1 | Network-path error text and tab title end with a separator (`\\192.0.2.1\x\`) | cosmetic | trim the trailing separator for display |
| PR-M8-3 | M8.1 | Drive crumb inside archive breadcrumbs reads `D:`, local folders show `D:\` | cosmetic | same label rule for both |
| PR-M8-4 | M8.8 | Icon XL / large views: cloud badge anchored to the icon cell's bottom-right, visibly off the bitmap when the image is smaller than the cell | cosmetic | anchor to the drawn bitmap rect |
| PR-M8-5 | M8.8 | Details default columns now include 状态 (legacy default) → horizontal scrollbar at the default window width with the preview pane open | cosmetic | narrower default width (72 → 40) or hide the column outside cloud folders |
| PR-M8-6 | M8.5 | First open of the connect dialog blocks the UI thread (first `WM_APP+80` after a remote action; later opens 24–97 ms) | 177–231 ms vs 16 ms | pre-create / warm the control set (comctl32, combo boxes, font) off the first frame, or build the dialog lazily per page |
| PR-M8-7 | M8.5 | Remote error state glyph `0xE783` instead of spec 10 §2.12 `0xE871` (`pane/state.rs:231`) | cosmetic | use `0xE871` |
| PR-M8-8 | M8.6 | FTPS cancel mid-upload leaves the partial remote file on the pyftpdlib test server (cleanup `DELE` → 550 while the server's data handler still holds the file; server then spins a core); FTP / SFTP clean up. Tests `ftps_*_cancel_cleans_*` ignored with this id | cancel cleanup not met for FTPS | `ABOR` + short `DELE` retry after the data socket is gone; verify against a second FTPS server before blaming either side |
| PR-M8-9 | M8.6 | Window close during a transfer leaves partial files under the final name (remote on upload: 105 MB seen; local on download) | allowed by brief, nothing cleans later | write to a temp name and rename on finish |
| PR-M8-10 | M8.7 (pre-existing) | Loading-state overlay repaints cost 8–19 ms each (~7/s) while a folder loads; during a dead-UNC wait frame p99 ≈ 18 ms. Same on the M8.6 build | ≈ 18 vs 16 ms | cache the static loading layer, repaint only the spinner rect |
| PR-M8-11 | M8.7 (pre-existing) | Close right after the first frame (GPU init still running) → process exit 0.36–0.43 s on base and head; release ~200–240 ms in Codex sandbox runs | > 200 ms in that edge | cancel / skip GPU + OLE init on early close |
| PR-M8-12 | M8.9 | Cold launch straight into a repo: Git badges 290–420 ms after the list — discovery (`git --version`, ~110–140 ms) runs serially after the first frame before the first status. Warm navigation 42–247 ms | > 300 ms on cold launch only | start the first status as soon as the exe path is found; run / skip `--version` in parallel |
| PR-M8-13 | M8.9 | Warm nav into a 25 k-entry folder inside a repo with Git on: median 6.7 vs 4.1 ms (Git off), p95 11.9 vs 6.6 ms — cached snapshot applied to every row on the UI thread at navigation (5 k: +0.7 ms) | "unchanged" missed by ~3 ms p95 (still < 1 frame) | resolve badge state lazily per visible row / realised Miller column |
| PR-M8-14 | M8.11 | 普通5k暖导航p95预算未达 | head18.910/17.652ms vs16；base14.425/12.678；Git窄对照有额外耗时 | 先剖析导航/Git应用热点，再最小修复；本轮不改代码。**M10.0（2026-12-15）已改 git/mod.rs 与 pane/model.rs**：桌面配对测量 p95 head 17.9 / base 21.7 ms（各 30 帧），有改善但仍 >16，保持开放 |
| PR-M8-15 | M8.11 | Listary优化构建回复尾部超过1ms | 13次median100us、max1178us | 定位同步端点冷分支/调度尾部，保留1ms预算；本轮不改代码 |
| PR-M8-16 | M10.0（2026-12-15） | 真实 FTP / FTPS / SFTP 服务器集成测试未跑：M8 的本地测试服务器脚本 `D:\codex\m8-servers` 已清理，`ORIEL_M85_SERVERS` 未设，`remote_servers` / `remote_operations` 中依赖外部服务的用例全部 SKIP。M10.0 对 PR-M8-8（FTPS 取消 ABOR + DELE 重试）和 PR-M8-9（临时名 + transfers-pending.json）的验证只覆盖进程内回环 FTP/FTPS 与 SFTP 单测 | 外部服务器实测缺失 | **用户 2026-12-15：目前用不到，正式版后再做**。重建 pyftpdlib + asyncssh 测试服务器（需下载，先问用户），设 `ORIEL_M85_SERVERS` 跑 FTPS 取消清理与传输中关窗用例 |

Carried from M7 (still open, not M8 work): PR-M7-1 (`thumbs.rs` flake), PR-M7-2 (keystroke tail), PR-M7-3 (WS after
Esc at ~1 M). Doc drift noted at M7 close: the installed dev-plan M7 row still describes PR-M7-6 / 7 / 8 as open — fix
in the M8.11 staging if the user wants.

**Candidates for `docs/after-main-checklist.md`** (filled by the steps, staged in M8.11): M8.1 toolbar cut / delete /
rename / new buttons shown disabled from `Capabilities` in gated virtual locations (today enabled; the gate refuses with
a toast); M8.1 per-provider worker instead of one detached thread per navigation; M8.8 Miller column painter ~0.3 ms higher draw p99
even in non-cloud folders (skip the per-row cloud lookup when the listing is no cloud folder); M8.8 badge drawing ~0.3 ms
p99 with a badge on every row (cache badge geometry / brushes per frame); M8.5 address bar / 重试 on a saved but not
connected remote URI should start the connection like the sidebar click (today "未连接到服务器，请先连接"); M8.6 resumable
transfers, folder size in remote properties, bounded remote text preview. **未来方向 candidates**: M8.6 drag-out of
remote items via delayed materialisation (user manual check 2026-12-04: noticed "only copy, no drag-out", decided to
keep it in 未来方向); M8.8 Explorer's
始终保留在此设备上 / 释放空间 commands; Syncing / PendingUpload states via the Cloud Files API on a worker (user 2026-12-03: 未来方向, not now; approach in
`m8.8-notes.md`). M8.8 committed `5d49dbb`. M8.5: separate remote host process (crash isolation of TLS / SSH stacks;
see `night-decisions.md` Q1); size work on the protocol stacks (`opt-level="z"` for remote crates, SChannel instead of
native-tls). M8.9 after-main: localise Git relative dates (`2 hours ago` → `2 小时前`, format from `%ct`) in the bar flyout and the preview row; wrap / tooltip the truncated preview "最后提交" row. M8.9 未来方向: Git commands (stage / commit / diff / blame / branch switch); optional fsmonitor / untracked-cache use for very large repos. M8.10 未来方向: FolderContextLauncher (Photos with folder context, 10 §12.2: ←/→ follow the folder and current sort) — ~49 COM vtable methods + dynamic shlwapi + per-view sort plumbing, est. 450–650 lines > the brief's ≤ 300 cap. M8.10 (done, uncommitted): no new PR-M8; spec follow-ups for the M8.11 staging in `m8.10-notes.md` (`WM_APP + 86` = `WM_LISTARY_PERF`, `Identity.allows_default_associations`, `oriel-shell::default_fm`, `dfm:state`, legacy #22 to fix in the release plugin source at M10).

**M8.5 (overnight, uncommitted)**: exe 5 382 144 → 8 413 184 B, paired first frame ~150 → 168–174 ms (delta before
`main`) → foundation question `night-decisions.md` Q1 (user decides; M8.5 finished as is = option C). Close with a dialog
open 165–194 ms (thin margin to 200 ms) → watch in M8.11. Spec follow-ups for the M8.11 staging: see `m8.5-notes.md`
"Spec follow-ups" (crate boundaries `oriel-core::connections`, `oriel-fs::remote::*`, `oriel-ui::window::{dialogs, remote}`;
`WM_APP + 80` = `WM_REMOTE`, timer 41, dialog controls 200–239; remote hooks / events; TOFU rules; `RemoteV2` store).

**M8.7 (uncommitted)**: user decision 2026-12-04 (live): WNet stays in-process; the 200 ms close budget means UI gone
+ state flushed + single instance released (`exit_released`), the process may finish its ~1 s WNet rundown in the
background, an immediate relaunch must start its own instance at normal speed. Spec follow-ups for the M8.11 staging:
`oriel-fs::{network, wsl}` worker-only wrappers, `oriel-ui::window::network`; ids `WM_APP + 82` = network (WPARAM 1 =
shortcuts refresh), timer 42, dialog controls 240–245 / 250–251; settings `SidebarShowNetwork`, `SidebarNetworkExpanded`;
exit sequence + `exit_released` in the threading / exit spec; hooks `network:*` (inject root = workspace `build/`).

**For M8.11**: M8.4's paired `e201614` cold start and the Windows Explorer compress / extract comparison were deferred by
the user ("先不要做对比") → measure in M8.11. M8.1 observation: isolated 35–93 ms UI-thread replies about every 30–60 s
on an idle window, also on `e201614` (max 60 ms) — one look in the M8.11 perf pass. M8.8: nav warm p95 5 k missed
16 ms on every side incl. the `e201614` baseline (17–22 ms, busy desktop; M8.1 measured ~8.9 ms) → re-measure on a quiet
desktop. M8.8 spec follow-ups for the M8.11 staging: `crate-boundaries.md` (`oriel-fs::cloud`, `oriel-ui::window::cloud`,
`oriel-ui::pane::cloud_badge`), ids (`WM_APP + 83` = `WM_CLOUD`, no timer), settings keys (`SidebarShowCloud`, new
`SidebarCloudExpanded`), threading table (`oriel-cloud`, detached, post-first-frame, re-run on `WM_DEVICECHANGE`), testing
hooks (`cloud:state`, `cloud:roots:<json>` as an unquoted token; events `cloud_detected` / `cloud_state` /
`cloud_roots_injected` / `cloud_roots_error`), 10 §5 badge semantics (PINNED + UNPINNED → none; UNPINNED alone → local;
glyph `0xE753`).

## Safety

See `m8-rules.md` (binding for every step). In short: Codex writes all code (`CODEX_HOME=%USERPROFILE%\.codex-agents`,
Work → personal, `gpt-6.1-sol` effort max, no fast tier (user 2026-12-03), write probe first, never `~/.codex`); one writer per worktree;
isolated `LOCALAPPDATA` + `ORIEL_INSTANCE_SCOPE` + `ORIEL_INDEX_ROOTS` for every automated run; test data only under
`D:\codex\m8-*` / `build\`, cleaned at step end; Dev never takes over associations / never writes the real
`shell\open` keys / never HKLM / never regedit or runas; remote tests only against local throw-away servers or
addresses the user names, no real credentials anywhere; never move the cursor, PrintWindow only; main checkout
read-only (docs via staging + hash-checked script); no commit / push without the user's explicit approval; never stage
`crates/oriel-shell/tests/thumbs.rs`; Chinese reports.

## Acceptance

- [ ] Budgets above (paired vs `e201614`, same settings, normal desktop token).
- [ ] `tools/check.ps1` green twice, 0 warnings.
- [ ] Manual §4.3 M8 (user): compress / extract; browse ZIP; Chinese file names (code pages); FTP / SFTP connect;
      UNC paths; WSL (no distro on this machine → error path only, unless the user installs one); cloud badges; Git
      status; Listary folder switch; default file manager (Dev: controls disabled, nothing taken over).
- [ ] Regression baseline §4.4 1–10; M2–M7 behaviour unchanged.
- [ ] 07 ×39 and 10 ×55 recorded done / moved / n/a in `m8-checklist.md` (+ items moved here by M3–M7).
- [x] Decisions 1–12 answered by the user (2026-12-03: 1 as recorded, 2–12 defaults); dev plan updated via the M8.11
      staging where they change it.
