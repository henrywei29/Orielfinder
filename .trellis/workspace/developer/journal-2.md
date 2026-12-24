# Journal - developer (Part 2)

> Continuation from `journal-1.md` (archived at ~2000 lines)
> Started: 2026-12-03

---



## Session 61: M8.2 commit and M8.3 archive entries out
<!-- trellis-session: v=2 fp=afff8f4adb1cdbb1 -->

**Date**: 2026-12-03
**Task**: M8.2 commit and M8.3 archive entries out
**Branch**: `rewrite/v2`

### Summary

Committed M8.2 (82b13ae); implemented M8.3 (identity prefixes, streaming extract/CRC, staging materialiser/open/preview cache, lazy drag-out & ticket clipboard, Properties/CopyPath, Preview/QuickLook archive support) and staged D:\codex\m8-manual3 (M8.3 uncommitted)

### Main Changes

- Committed M8.2 cleanly as 82b13ae on rewrite/v2 (40 files, excluding .trellis/ and thumbs.rs)
- Added streaming ZIP extract_entry + CRC32 + cancel in oriel-archive and identity temp dirs in oriel-core
- Implemented oriel-fs::archive::staging (relative-structure materialiser, per-archive open dir, 16MiB/48-file preview cache, 1h cleanup), lazy IDataObject drag-out, ticket clipboard, Properties/CopyPath, Preview/Quick Look (title without archive://, 08 #6), WM_APP+78

### Git Commits

| Hash | Message |
|------|---------|
| `82b13ae` | feat(m8.2): ZIP 读取与浏览——纯解析 crate、延迟缓存与编码即时刷新 |

### Testing

- [OK] tools\check.ps1 (desktop): suites=73 passed=1085 failed=0 ignored=11 warnings=0; PE imports 36/36 unchanged
- [OK] Preview cold median 14.379/34.977/34.858 ms (<=150), warm 12.387/39.135/28.459 ms (<=50); cancel-close 58.657 ms (<=200, exit 0)
- [OK] Desktop GUI smoke + PrintWindow shots + manual package D:\codex\m8-manual3: all exit 0, bad=0

### Status

[OK] **Completed**

### Next Steps

- User manual check in D:\codex\m8-manual3 (incl. drag to Explorer/Desktop) and explicit commit authorization before M8.4


## Session 62: M8.3 commit and M8.4 compress and extract
<!-- trellis-session: v=2 fp=87cdf2425a5c1695 -->

**Date**: 2026-12-03
**Task**: M8.3 commit and M8.4 compress and extract
**Branch**: `rewrite/v2`

### Summary

Committed M8.3 (1d8dc15); implemented M8.4 (vendor/otterzip SHA256SUMS, build-dev DLL/license copy, oriel-archive::write ZIP64, oriel-fs::archive::native lazy ABI 9, oriel-ops Compress/Extract + M4 undo/cancel/pause, oriel-shell pick_folder, menus/toolbar Extract/QuickLook/palette), verified desktop checks, staged D:\codex\m8-manual4 (M8.4 uncommitted)

### Main Changes

- Committed M8.3 cleanly as 1d8dc15 on rewrite/v2 (34 files, excluding .trellis/ and thumbs.rs)
- Added vendor/otterzip + build-dev copy, oriel-archive::write streaming ZIP writer, and oriel-fs::archive::native lazy LoadLibraryExW + ABI 9
- Added oriel-ops Compress/Extract jobs, IFileOpenDialog picker, menus, toolbar Extract, Quick Look actions, and native !pausable progress UI

### Git Commits

| Hash | Message |
|------|---------|
| `1d8dc15` | feat(m8.3): 从归档取出——流式解压落地、延迟拖出、默认程序打开与预览/Quick Look |

### Testing

- [OK] tools\check.ps1 (desktop): suites=73 passed=1097 failed=0 ignored=12 warnings=0; PE imports 36/36 NONE; startup first_frame 111.081 ms with otterzip unloaded
- [OK] 10k tree compress 1858.3 ms (UI max 12.383 ms) / extract 9426.2 ms (UI max 14.942 ms); 2GB 7215.6/7901.7 ms; close-cancel 79.6/65.8/98.7 ms (exit 0); Explorer/e201614 comparison deferred
- [OK] Desktop GUI smoke + PrintWindow shots + manual package D:\codex\m8-manual4: all exit 0, bad=0

### Status

[OK] **Completed**

### Next Steps

- User manual check in D:\codex\m8-manual4 and explicit commit authorization before Track C/B


## Session 63: M8.4 commit (Track A complete)
<!-- trellis-session: v=2 fp=619b8971454fcb38 -->

**Date**: 2026-12-03
**Task**: M8.4 commit (Track A complete)
**Branch**: `rewrite/v2`

### Summary

User approved M8.4; committed M8.4 (8781af8, 47 files) completing Track A on rewrite/v2

### Main Changes

- Committed M8.4 cleanly as 8781af8 (47 files, excluding .trellis/ and thumbs.rs)

### Git Commits

| Hash | Message |
|------|---------|
| `8781af8` | feat(m8.4): 压缩与解压——流式 ZIP64 写入、OtterZip 延迟加载与 M4 任务集成 |

### Status

[OK] **Completed**

### Next Steps

- Start M8.8 (cloud badges, Track C) when user instructs


## Session 64: M8 主区：验收 M8.1–M8.4 并同步
<!-- trellis-session: v=2 fp=dc5a0f655bbe7154 -->

**Date**: 2026-12-03
**Task**: M8 主区：验收 M8.1–M8.4 并同步
**Branch**: `rewrite/v2`

### Summary

Accepted M8.1-M8.4 on the notes; M8.1 API review: PathBuf identity strings accepted + new classification rule; ftps default port fixed in M8.5 brief; PR-M8-1..3 and after-main candidates recorded.

### Git Commits

| Hash | Message |
|------|---------|
| `b776efe` | feat(m8.1): 虚拟位置与路由——位置模型、提供者路由、只读拦截与 UNC 检查移出 UI 线程 |
| `82b13ae` | feat(m8.2): ZIP 读取与浏览——纯解析 crate、延迟缓存与编码即时刷新 |
| `1d8dc15` | feat(m8.3): 从归档取出——流式解压落地、延迟拖出、默认程序打开与预览/Quick Look |
| `8781af8` | feat(m8.4): 压缩与解压——流式 ZIP64 写入、OtterZip 延迟加载与 M4 任务集成 |

### Status

[OK] **Completed**

### Next Steps

- M8.8 cloud badges (track C); confirm who runs it.


## Session 65: M8.8 云盘与同步徽标（主区验收）
<!-- trellis-session: v=2 fp=65b3a881035362b1 -->

**Date**: 2026-12-03
**Task**: M8.8 云盘与同步徽标（主区验收）
**Branch**: `rewrite/v2`

### Summary

M8.8 child done (Codex work→personal); hub accepted on notes; Trellis synced; uncommitted, waiting for manual check + commit approval

### Main Changes

- oriel-fs::cloud detection + state, oriel-ui cloud worker (WM_APP+83), badges in all views, sidebar group + palette toggle, Home cloud cards, never-hydrate fixes
- prd: PR-M8-4/5, after-main + 未来方向 candidates, M8.11 spec follow-ups; rules: dispatch without --effort

### Git Commits

(No commits - planning session)

### Testing

- [OK] check.ps1 exit 0, 1114 passed / 0 failed / 12 ignored, 0 warnings (child)
- [OK] paired perf vs e201614: cold start 127 vs 135-142 ms, no nav/scroll regression (child)

### Status

[OK] **Completed**

### Next Steps

- user manual check D:\codex\m8-manual8\ then commit approval
- M8.5 by the user after the M8.8 commit


## Session 66: M8.8 提交与 Trellis 同步
<!-- trellis-session: v=2 fp=594d40460bfde263 -->

**Date**: 2026-12-03
**Task**: M8.8 提交与 Trellis 同步
**Branch**: `rewrite/v2`

### Summary

User approved after manual check; M8.8 child committed 5d49dbb; hub synced task.json / handoff / prd

### Main Changes

- M8.8 cloud drives + sync badges committed (55 files)
- Syncing / PendingUpload badges moved to 未来方向 (user decision)

### Git Commits

| Hash | Message |
|------|---------|
| `5d49dbb` | feat(m8.8): 云盘与同步徽标——三层云根检测、侧边栏云组与主页卡片、四视图同步徽标 |

### Testing

- [OK] manual check passed (user)

### Status

[OK] **Completed**

### Next Steps

- M8.5 remote core FTP / FTPS / SFTP (user runs it)


## Session 67: M8.5 remote core FTP/FTPS/SFTP (overnight, uncommitted)
<!-- trellis-session: v=2 fp=a3011bbf8e8cf21e -->

**Date**: 2026-12-04
**Task**: M8.5 remote core FTP/FTPS/SFTP (overnight, uncommitted)
**Branch**: `rewrite/v2`

### Summary

M8.5 done by its step session overnight; watchdog synced Trellis. Codex Work 3 rounds; suppaftp FTP/FTPS + russh SFTP, RemoteV2 store + DPAPI, TOFU, dialogs, hooks. Nothing committed; patch D:\codex\m8-night\m8.5.patch.

### Main Changes

- New oriel-core::connections, oriel-fs::remote::*, oriel-ui::window::{dialogs,remote}; WM_APP+80, timer 41
- Exe 5,382,144 -> 8,413,184 B; first frame 168-174 vs 150 ms -> night-decisions Q1 (rec. separate Remote host)

### Git Commits

(No commits - planning session)

### Testing

- [OK] tools/check.ps1 exit 0: 74 suites, 1150 passed / 0 failed / 12 ignored, 0 warnings
- [OK] remote_servers 9/9 live vs local 127.0.0.1 servers; smoke all exit 0; PE static imports 27 unchanged

### Status

[OK] **Completed**

### Next Steps

- M8.6 remote file ops (overnight session)
- User: decide Q1, manual check D:\codex\m8-manual5, commit M8.5


## Session 68: M8.6 remote file operations (overnight, uncommitted, run by watchdog)
<!-- trellis-session: v=2 fp=8f7ff83392fb5272 -->

**Date**: 2026-12-04
**Task**: M8.6 remote file operations (overnight, uncommitted, run by watchdog)
**Branch**: `rewrite/v2`

### Summary

start_session refused; watchdog ran M8.6 per brief with Codex Work. Streaming remote jobs in oriel-ops (own transport session per job, 64 KiB), delete/new/rename/properties, exclusions, FTPS data-channel close fix. Nothing committed; patch D:\codex\m8-night\m8.6.patch.

### Main Changes

- New oriel-ops::remote, Session trait stat/mkdir/rename/remove/streams, remote:* hooks; no new WM_APP id
- FTPS data streams: flush -> TLS close_notify -> TCP shutdown -> final reply

### Git Commits

(No commits - planning session)

### Testing

- [OK] tools/check.ps1 exit 0: 75 suites, 1177 passed / 0 failed / 15 ignored, 0 warnings
- [OK] remote_servers 12/12 live; smoke all exit 0; close during transfer 162/135 ms; 1 GiB flat WS 17-21 MiB

### Status

[OK] **Completed**

### Next Steps

- M8.7 network/UNC/WSL (watchdog)
- User: manual check D:\codex\m8-manual6, commit M8.5 then M8.6


## Session 69: [Codex] M8.7 round 1 network / UNC / WSL

**Date**: 2026-12-04
**Task**: M8.7 round 1 network / UNC / WSL
**Branch**: `rewrite/v2`

### Summary

Implemented the round brief on top of uncommitted M8.5/M8.6, preserving prior work. Server-root/WSL providers, quick probe/cache/server flight, network shortcuts and scoped disconnect, browse-network modal, sidebar/Home common rows, remembered network group/toggle, hooks and events. No Git state-changing command or new crate dependency. Artifact location is build/m87-tmp per the current round brief.

### Verification

- fmt and workspace/all-target Clippy with -D warnings: exit 0, zero warnings.
- Relevant crate tests: 30 suites, 630 passed, 0 failed, 3 existing ignored, after explicitly excluding two tests that were actually attempted and denied with Win32 5 (private HKCU create; localhost/127.0.0.1 NetShareEnum). These are desktop-blocked, not passed.
- tools/build-dev.ps1: final exit 0, Dev EXE 8,731,648 bytes. 27 static imports unchanged vs actual M8.6 Dev; netapi32.dll added only to delay imports.
- Used offline/locked Cargo and build/m87-target. Parallel test compilation hit OS 1455; single-job compilation resolved it without system changes.
- Normal-desktop smoke, frame/exit budgets and paired startup/nav remain unverified. Full check.ps1 belongs to the hub and was not run.

### Status and next steps

Implementation complete; desktop acceptance partial. No new foundation question. Manual demo, smoke/perf scripts, Chinese steps, exact hooks, file list and cumulative source snapshot are under build/m87-tmp. Build/test binaries are retained for desktop checks. No background app/server is intentionally left running. Stop this round at M8.7. Python/Trellis launch was denied, so this session entry and existing task records were updated directly.

## Session 70: [Codex] M8.7 R2/R2b exit release and immediate relaunch

**Date**: 2026-12-04
**Task**: M8.7 round 2, user decision build/m87-codex-brief-r2b.md
**Branch**: `rewrite/v2`

### Summary

Kept WNet enumeration in-process per the user decision. Native diagnostic controls isolate the extra roughly one-second close tail to process rundown. The real-process regression reproduced immediate relaunch being acknowledged by the dying Hub. Last-main close now rejects forwarding, a waiting sender reacquires the same released instance token, and final local persistence/log handles and the Hub HWND close before `exit_released`. Shared Logger/PerfWriter clones cannot append afterward. Broadened the network fixture root to workspace build/, preserving lexical/Lxss checks and the Hub's release import fix. Eighteen code/test files; no dependency or instance-mechanism replacement, no product termination workaround, no release executable/package or Git mutation.

### Verification

- Final fmt, workspace/all-target Clippy -D warnings and release-feature check: exit 0, zero Rust warnings.
- Core/FS/UI/app tests: 741 passed, 0 failed, 3 existing ignored, 3 explicit sandbox exclusions. Autostart private HKCU was attempted and failed with 0x80070005; the two R1 WSL/share exclusions remain desktop-only. Logs and suite totals under build/m87-tmp.
- tools/build-dev.ps1 exit 0: Dev EXE 8,734,720 B (+3,072 B vs R1). Static 27 / delay 14 import sets identical to R1.
- Optimized, isolated ready-window diagnostic: five runs each without dialog, busy, finished, cancelled and hung share; release medians 27.212 / 34.546 / 51.159 / 32.430 / 31.070 ms, maximum 53.693 ms. All 25 old/new pairs exit 0; immediately relaunched new processes open their own frames, no IPC/state/sharing errors, no perf writes after release, all settings JSON valid. In all 15 WNet dialog cases the old native process handle was still unsignaled after release.

### Status and next steps

Implementation/checks complete; acceptance partial. Software-first-frame immediate-close edge remains 199.484-242.871 ms in the existing graphics/OLE interval; this was retained and not claimed under budget. Normal-desktop R2b acceptance and full check belong to the Hub. Notes: build/m87-tmp/m8.7-r2-notes.md; results: r2-test-results.json; file list: r2-files-changed.json; helper: manual/r2-close.ps1. Six diagnostic probe EXE/PDB files removed; build/m87-target retained for Hub reruns. Existing Trellis records updated directly because Python launch is denied. Stop at M8.7.


## Session 71: M8.7 network / UNC / WSL desktop acceptance (watchdog, uncommitted)
<!-- trellis-session: v=2 fp=6981c8f0d6dc5f2c -->

**Date**: 2026-12-04
**Task**: M8.7 network / UNC / WSL desktop acceptance (watchdog, uncommitted)
**Branch**: `rewrite/v2`

### Summary

Desktop acceptance of Codex M8.7 R1+R2/R2b: blocked tests pass on desktop; release-feature import fix (2 lines); dialog-close 1 s found -> user decision: release UI/state/instance <=200 ms (exit_released), WNet rundown in background, immediate relaunch normal; check.ps1 1205 passed 0 warnings; first frame 155 vs 132.6 ms (<=200); PR-M8-10/11; patch + manual7 + notes.

### Main Changes

- crates/oriel-ui/src/window/network.rs (watchdog 2-line release import fix)
- .trellis/tasks/12-03-m8-archives-integrations/{m8.7-notes.md,handoff.md,prd.md,task.json}

### Git Commits

(No commits - planning session)

### Testing

- [OK] tools/check.ps1 exit 0: 77 suites, 1205 passed / 0 failed / 15 ignored, 0 warnings
- [OK] smoke87 + close87 + paired perf 5x (D:\codex\m8-smoke87)

### Status

[OK] **Completed**

### Next Steps

- User manual check D:\codex\m8-manual7 and commit M8.5-M8.7; M8.9 on user go

## Session 72: [Codex] M8.7 R3 SMB server bookmark registration

**Date**: 2026-12-04
**Task**: M8.7 round 3, build/m87-codex-brief-r3.md
**Branch**: `rewrite/v2`

### Summary

Fixed ConnectionInfo validation rejecting bare UNC server roots after the real browse-network Submit action. Existing SMB protocol/445/name construction was correct. Added server/share/invalid-root metadata regression (observed red before fix), real-process Folder/original-hook and Home/busy-submit tests through the actual RemoteV2 worker/store, and a Dev-only atomic submit hook to make busy-state coverage deterministic. R1/R2b accepted behavior preserved; no schema/dependency/exit changes, no staging/commit or protected thumbs edit. Three code/test files.

### Verification

- fmt, workspace/all-target Clippy -D warnings and release-feature check exit 0, zero warnings.
- Core/UI/app tests: 620 passed, 0 failed, 2 existing ignored. One private-HKCU fixture actually attempted and denied 0x80070005, explicitly excluded from the successful run.
- tools/build-dev.ps1 exit 0, Dev EXE 8,736,256 B. Only Dev was built; release identity received a check only.
- Final optimized Dev original-hook checks: Folder register, close/reopen same profile and register uppercase UNC, and Home register all exit 0, emit network_bookmark ok and leave one SMB/445 record named localhost. Reopen preserves bookmark ID; Home navigates to Miller. No remote_error.

### Handoff

Implementation and requested checks complete; physical manual UI confirmation remains with the Hub. Evidence and notes under build/m87-tmp (m8.7-r3-notes.md, r3-test-suites.json, r3-files-changed.json, r3-optimized-20261204-111036-49244/summary.json). Fresh build/m87-target retained for Hub checks. Existing Trellis records updated directly; Python launch is unavailable in this sandbox. Stop at M8.7; M8.9 waits for user go.


## Session 73: M8.7 manual-check fix: SMB server-root bookmark (R3)
<!-- trellis-session: v=2 fp=810a9dc2b76c036e -->

**Date**: 2026-12-04
**Task**: M8.7 manual-check fix: SMB server-root bookmark (R3)
**Branch**: `rewrite/v2`

### Summary

User manual check of M8.6/M8.7. M8.7 step 5/6 bug (register \\localhost -> 连接信息无效) fixed by Codex R3 (SMB validation accepted only share paths). Step 8 expected (no WSL). check.ps1 1208 passed 0 warnings; exe 8,736,256 B. M8.6 drag-out stays 未来方向 (user).

### Git Commits

(No commits - planning session)

### Testing

- [OK] tools/check.ps1 exit 0: 78 suites, 1208 passed / 0 failed / 15 ignored, 0 warnings

### Status

[OK] **Completed**

### Next Steps

- User re-checks M8.7 steps 5/6 with D:\codex\m8-manual7, then commits M8.5-M8.7; M8.9 on user go

## Session 74: [Codex] M8.9 Git status round 1

**Date**: 2026-12-04
**Task**: 12-03-m8-archives-integrations / M8.9 R1
**Branch/base**: rewrite/v2 / a9aea12

### Summary

Implemented all eight deliverables: lazy read-only Git CLI service, crash-safe creation-time Job containment, timeout/shutdown kill, bounded caches and watcher invalidation, folder aggregation, four-view badges and sortable Details Git column, per-pane bar/flyout, preview last commit, default-on real setting/palette command with cross-window broadcast, Dev hooks/events. Visible repository watchers retire without joining and invalidate on re-entry. Git rows read cached data only. No new dependency, production Git write commands, GUI smoke, staging or commit. Existing protected thumbs and earlier work preserved.

### Verification and handoff

- Final fmt/workspace-all-target Clippy -D warnings/release-feature check exit 0, zero warnings.
- Touched FS/UI tests pass with two explicit existing sandbox exclusions (private HKCU and localhost shares denied Win32 5); final counts in build/m89-tmp/test-results.json. Existing cloud HKCU and remote-server internal skips are explicitly documented.
- 13 Git tests and 5 UI Git tests pass, including real repos, parser/aggregation/cache/width/detection limits, no watcher loop, retire/re-entry, large index, timeout/shutdown kill, creation-time job membership and parent-without-destructors Job cleanup.
- Final optimized Dev build exit 0, zero warnings; EXE 8,886,272 B. Touched FS/UI tests: 26 suites, 631 passed, 0 failed, 3 existing ignored and 2 explicit sandbox exclusions; existing cloud/remote internal skips documented. Final PE has 27 static DLLs, zero added static DLL/Git API imports against available older Dev reference; CreatePipe dynamically resolved. No GUI launched; desktop visuals/paired perf/real-window exit_released and full tools/check.ps1 remain with Hub.
- Report and exact 40-code-file inventory: build/m89-tmp/m8.9-codex-notes.md and files-changed.txt. Build target retained for Hub acceptance. Python launch actually denied; task/journal synchronized manually, no auto-commit.


## Session 75: [Codex] M8.9 Git status Round 2 fixes

**Date**: 2026-12-04
**Task**: 12-03-m8-archives-integrations / M8.9 R2
**Branch/base**: rewrite/v2 / a9aea12

### Summary

Fixed only the Round 2 desktop-smoke items: validate/skip broken Git markers, normalize absolute/relative linked gitdir and commondir paths, retain failed status/bar/log results for the existing 30-second cache lifetime, log the actual Git settings toast, add UI-thread git_badges_applied timing per pane/column, and label the flyout by folder name. Five source/test files changed; no dependency or native child-lifetime change.

### Verification and handoff

- Red real-repo regressions: 5 failed, exit 101; Miller-style empty-marker ancestor caused 58 Git spawns. Green: 2 spawns in 15 cycles over at least 3 seconds; valid child badges/status/bar survive non-repo ancestors.
- Real git worktree add absolute forward-slash and relative gitdir/commondir paths pass; failed-command cooldown, expiry and explicit invalidation pass. Git service 18/18 and UI Git 8/8 pass.
- Final fmt/workspace-all-target Clippy -D warnings/release-feature check/Dev build exit 0, zero warnings. Touched FS/UI: 26 suites, 639 passed, 0 failed, 3 existing ignored, two explicit existing sandbox exclusions; existing cloud HKCU and remote-server internal skips documented.
- Final optimized Dev EXE 8,895,488 B. Import set matches Round 1 exactly: 27 static DLLs, zero added/removed static functions. Build target retained; all task build/test commands finished.
- Round 2 appended to build/m89-tmp/m8.9-codex-notes.md; original 16,369 report bytes preserved. Inventory, tests, logs and import comparison use r2-* names.
- No GUI, D:/codex writes, staging/commit/reset/stash/checkout or protected thumbs edit. R1 desktop results are supplied by the R2 brief; R2 desktop/latency recheck remains with Hub. No automatic M8.10. Existing Python launch denial means journal/task metadata updated manually.


## Session 76: M8.9 Git status (uncommitted)
<!-- trellis-session: v=2 fp=0d9161a6a64f5c37 -->

**Date**: 2026-12-04
**Task**: M8.9 Git status (uncommitted)
**Branch**: `rewrite/v2`

### Summary

Git status step done on a9aea12: Codex R1 + R2, desktop acceptance; uncommitted, waiting for the user's manual check.

### Main Changes

- oriel-fs::git: lazy discovery after first frame, Git-like repo detection (15 levels, worktrees), porcelain -z stream parser (64 MiB cap), kill-on-close Job for git.exe, 30 s caches incl. failures, watcher invalidation
- UI: badges in Miller/List/Icons over cloud badges, Details Git column (sortable), per-pane Git bar + flyout, preview 最后提交, ShowGitIntegration toggle across windows
- R2 fixes: endless Miller Git loop on an invalid .git (D:\codex\.git empty), linked worktree forward-slash gitdir, toggle toast event, git_badges_applied event

### Git Commits

(No commits - planning session)

### Testing

- [OK] check.ps1 exit 0, 78 suites, 1234 passed / 0 failed / 15 ignored, 0 warnings (first run: PR-M7-1 flake only)
- [OK] Smoke all exit 0; close with 4.8 s git status running -> exit_released 151-165 ms, child killed; warm badges <= 247 ms; first frame 128.3 vs 127.0 ms; PR-M8-12/13

### Status

[OK] **Completed**

### Next Steps

- User manual check D:\codex\m8-manual9, then commit on the user's word; M8.10 not started


## Session 77: M8.9 Git status committed
<!-- trellis-session: v=2 fp=3cefbcc7b18503f9 -->

**Date**: 2026-12-04
**Task**: M8.9 Git status committed
**Branch**: `rewrite/v2`

### Summary

User manual check passed; committed M8.9 (40 code files by explicit path, no thumbs.rs / .trellis).

### Git Commits

| Hash | Message |
|------|---------|
| `a78c14f` | feat(m8.9): Git 状态——仓库检测、porcelain 解析、四视图徽标、Git 列、状态栏与预览最后提交 |

### Status

[OK] **Completed**

### Next Steps

- M8.10 on the user's go


## Session 78: M8.10 Listary / default FM closeout (watchdog after Antigravity quota, uncommitted)
<!-- trellis-session: v=2 fp=dbf33c387f1ba9c9 -->

**Date**: 2026-12-04
**Task**: M8.10 Listary / default FM closeout (watchdog after Antigravity quota, uncommitted)
**Branch**: `rewrite/v2`

### Summary

Antigravity ran M8.10 (Codex Work R1-R3, check.ps1 1254 passed 0 warnings, Dev build, smoke 1-3) and stopped on its quota at smoke 4. Claude watchdog fixed the smoke-4 script bug (whole settings.json searched; TabsJson/lastFolder hold labels://), reran: all pass, Listary max 703 us, cold start 143.2 vs 162.6 ms, real HKCU Classes unchanged. Manual package, cleanup, patch, m8.10-notes, Trellis sync. No product code by Claude.

### Main Changes

- D:\codex\m8-smoke810\run-smoke-and-perf.ps1 smoke 4 checks RecentFoldersJson only (test script)
- D:\codex\m8-manual10 manual package (demo, check-default-fm, cleanup, 手动检查步骤.md)
- m8.10-notes.md, handoff.md, prd.md, task.json

### Git Commits

(No commits - planning session)

### Testing

- [OK] run-smoke-and-perf.ps1 exit 0 (4 smokes, Listary latency, 5-pair cold start, HKCU unchanged)

### Status

[OK] **Completed**

### Next Steps

- User manual check incl. admin Listary plugin install, then commit on the user's word, then M8.11 by the Claude hub


## Session 79: M8.10 commit
<!-- trellis-session: v=2 fp=c4edf895fd9a883a -->

**Date**: 2026-12-04
**Task**: M8.10 commit
**Branch**: `rewrite/v2`

### Summary

User manual check passed (incl. admin install/uninstall of the Listary plugin copy); committed 22 code files by explicit path, staged content identical to the checked snapshot; .trellis and thumbs.rs left uncommitted.

### Git Commits

| Hash | Message |
|------|---------|
| `1fc6bab` | feat(m8.10): Listary 端点复查、默认文件管理器服务与跳转列表虚拟位置过滤 |

### Status

[OK] **Completed**

### Next Steps

- M8.11 final acceptance by the Claude M8 hub


## Session 80: M9.1 设置基础层
<!-- trellis-session: v=2 fp=bd4410efeab000e4 -->

**Date**: 2026-12-05
**Task**: M9.1 设置基础层
**Branch**: `rewrite/v2`

### Summary

M9.1 产品实现与定向验证完成，但验收未完成。完整检查三轮均失败；最终被崩溃测试20秒超时和0字节转储阻塞，按gpt-handoff第5节停下。没有构建优化版、人工包、暂存或提交。

### Main Changes

- 81项schema、统一内存发布与后台保存、跨窗口广播/live apply、损坏恢复和索引热重启；独立审查六项修复。

### Git Commits

(No commits - planning session)

### Testing

- [PARTIAL] 核心新增9项、UI新增4项、真实Dev双窗口新增1项回归通过；三轮fmt/clippy通过且0警告；完整check未全绿，最后startup suite 9 passed / 1 failed。

### Status

[BLOCKED] **M9.1 验收阻塞，本步未完成**

### Next Steps

- 等待用户授权独立修复崩溃/转储底层问题，再回M9.1补齐完整检查、Dev构建、预算/导入表和人工包；不开始M9.2；明确提交才提交。


## Session 81: M9.1 设置基础层验收与转储修复
<!-- trellis-session: v=2 fp=f7361b9c5d441ced -->

**Date**: 2026-12-05
**Task**: M9.1 设置基础层验收与转储修复
**Branch**: `rewrite/v2`

### Summary

M9.1 自动验收通过，等待用户人工检查；不提交，不开始 M9.2。

### Main Changes

M9.1 设置基础层完成，自动验收通过，等用户人工检查；不提交、不开始M9.2。

- 用户“先解决”授权后修复崩溃转储阻塞；loader-lock回归red→green，实际helper超时不发布未完成dmp，crash定向10通过。
- 81项schema、统一后台写入、每窗口广播/实时应用、损坏文件保全恢复、索引热重启、Dev hooks；设置核心9、UI4、真实exe1通过。
- 最终完整check exit0：1273 passed/0 failed/15 ignored，0警告；Dev build日志完整/产物齐全，运行会话回收未取回退出码且未重跑；优化冒烟apply_max 1.984ms≤16ms，静态DLL 27，exe 8,968,192B。
- 人工包D:\codex\m9-manual1\demo.cmd，完整notes/日志/证据D:\codex\m9-work91。早期inline与强制终止partial保留边界见notes。
- 前五轮失败及测试环境配置错误均记录；M8既有测试隔离/短超时PR-M9-1/2，不修改其源码。M8未提交日志和thumbs改动不暂存。
- 下一步只等用户人工验收和明确提交授权。


### Git Commits

(No commits - planning session)

### Testing

- [OK] 完整 check exit0：1273 passed / 0 failed / 15 ignored，0 Rust/clippy 警告；优化广播冒烟 exit0，apply_max 1.984ms，静态DLL 27。

### Status

[OK] **Completed**

### Next Steps

- 用户运行 D:\codex\m9-manual1\demo.cmd 人工检查；明确说提交才提交；不开始 M9.2。


## Session 82: M9.1 用户验收通过并提交
<!-- trellis-session: v=2 fp=8447be1d8673c890 -->

**Date**: 2026-12-05
**Task**: M9.1 用户验收通过并提交
**Branch**: `rewrite/v2`

### Summary

用户确认测试通过；M9.1 已本地提交，不推送，不开始 M9.2。

### Main Changes

- 31个明确路径文件已提交；thumbs.rs、M8文件及含M8的workspace日志/index未纳入。提交号已回填 task.json 和 handoff.md，回填记录留在工作区。

### Git Commits

| Hash | Message |
|------|---------|
| `5a9b679769b3754a47c9dadee4530320074c5122` | feat(m9.1): 统一设置存储、跨窗口生效与损坏恢复 |

### Testing

- [OK] 复用已通过的完整检查1273/0/15、0警告及优化冒烟1.984ms/静态DLL27；用户本轮确认测试通过，未重复测试。

### Status

[OK] **Completed**

### Next Steps

- 停在M9.1，等待用户点名后续步骤；不推送。


## Session 83: M9.2 本地化框架与语言即时切换
<!-- trellis-session: v=2 fp=910149fbdec3e101 -->

**Date**: 2026-12-06
**Task**: M9.2 本地化框架与语言即时切换
**Branch**: `rewrite/v2`

### Summary

746键十语目录与实时切换；全检1289通过0失败0警告，Dev及性能实测通过，人工包待检查；清理被审批拒绝、保留路径待用户授权。

### Main Changes

M9.2仅本步：746键十语静态目录、Lang/schema、Arc+generation即时广播、语言命令/多语检索、preview重建、native资源偏好与Dev pseudo。226安全legacy语义对，8语缺译报告留待M9.16。独立审查Important已修复；页面PR-M9-3在PRD记录。

最终check.ps1 exit0：84 suites，1289 passed/0 failed/15 ignored/0 warnings；无参数Dev build exit0；真实Dev smoke exit0；双窗口paint max9.497ms<=150，三目标apply5.675ms，韩语启动/保存/重启通过。e32e6a1配对热缓存新进程启动5对：169.629ms vs199.833ms，差-30.204ms<=200；exe9422848B(+511KiB)，静态DLL27/延迟14。日志与所有样本保留，未重复已通过阶段。

D:\codex\m9-manual2\demo.cmd及中文步骤待用户检查；六个二进制与实测产物一致。94份构建证据和基线快照保存在D:\codex\m9-work92。自动审批根据新AGENTS拒绝删除，m92-target/base-src/base-target/baseline.tar均保留，等待用户明确清理授权；未绕过拒绝。task仍in_progress，HEAD5a9b679，无暂存/提交/推送，保留thumbs/M8/mixed journals；不开始M9.3。

### Git Commits

(No commits - planning session)

### Status

[OK] **Completed**


## Session 84: M9.2 用户人工验收通过
<!-- trellis-session: v=2 fp=175dc2be91fe6318 -->

**Date**: 2026-12-06
**Task**: M9.2 用户人工验收通过
**Branch**: `rewrite/v2`

### Summary

用户确认其余项目OK，损坏ZIP提示也会变成英文；澄清样例预期，无代码改动或重复检查，尚无提交或清理授权。

### Main Changes

2026-12-06用户人工验收：其余项目OK；damaged.zip显示损坏/无法读取提示，已核对样例故意无效。用户进一步明确提示切到English后“会变成英文”，因此第5项及本步人工验收通过。仅澄清中文步骤并同步notes/task/handoff与D盘镜像；无产品代码修改、无重复全检，无提交/清理授权，保留生成目录，不开始M9.3。

### Git Commits

(No commits - planning session)

### Status

[OK] **Completed**


## Session 85: M9.2 授权清理与本地提交
<!-- trellis-session: v=2 fp=2314488514878414 -->

**Date**: 2026-12-06
**Task**: M9.2 授权清理与本地提交
**Branch**: `rewrite/v2`

### Summary

M9.2人工验收通过，授权四路径清理完成；准确110文件本地提交，保护文件排除，提交号已回填；无推送或M9.3。

### Main Changes

M9.2 用户已确认全部人工验收通过（含故意无效damaged.zip错误提示随English更新），并明确授权“删除 提交”。

已核对四个绝对路径、无顶层/内部联接、目标进程0、两套保留二进制逐字节一致，原生PowerShell删除m92-target/base-src/base-target/baseline.tar；四路径均不存在，D:\codex\m9-work92日志与基线Dev快照、manual1/2保留。首轮中文文件名编码问题在删除前退出，第二轮exit0，完整日志保存。

本地提交71a9d1a5736d71600d9eab4d9f48dba0146668f9（父5a9b679），准确110路径=106产品文件+本步notes/task/handoff/prd；thumbs、M8和混合workspace日志排除。提交说明中文，Codex署名。复用已通过的全检1289/0/15/0警告、优化Dev与性能、用户验收，不重复测试或改产品。Git空白核对中4183空译文TAB及1个英文逗号空格是有语义数据已逐行确认，其他代码测试文档检查exit0。

实际提交号回填task/handoff并镜像D盘；回填和本session留在工作区，不追加提交、不推送、不开始M9.3。

### Git Commits

| Hash | Message |
|------|---------|
| `71a9d1a5736d71600d9eab4d9f48dba0146668f9` | feat(m9.2): 统一本地化目录与多窗口即时语言切换 |

### Status

[OK] **Completed**


## Session 86: [Antigravity] M9.3 主题令牌：浅色/深色/跟随系统/高对比
<!-- trellis-session: v=2 fp=f65edec38bc813ed -->

**Date**: 2026-12-06
**Task**: [Antigravity] M9.3 主题令牌：浅色/深色/跟随系统/高对比
**Branch**: `rewrite/v2`

### Summary

Session summary was not supplied.

### Git Commits

(No commits - planning session)

### Status

[OK] **Completed**


## Session 87: [Antigravity] M9.3 用户验收通过、本地提交与临时构建目录清理
<!-- trellis-session: v=2 fp=15c14f0b0fad0827 -->

**Date**: 2026-12-06
**Task**: [Antigravity] M9.3 用户验收通过、本地提交与临时构建目录清理
**Branch**: `rewrite/v2`

### Summary

Session summary was not supplied.

### Git Commits

| Hash | Message |
|------|---------|
| `2497215` | feat(m9.3): 统一 Spec 12 主题令牌与浅深高对比实时切换 |

### Status

[OK] **Completed**


## Session 88: [Antigravity] M9.4 自定义主题与强调色
<!-- trellis-session: v=2 fp=709cd5cb0a1a4993 -->

**Date**: 2026-12-06
**Task**: [Antigravity] M9.4 自定义主题与强调色
**Branch**: `rewrite/v2`

### Summary

Session summary was not supplied.

### Git Commits

(No commits - planning session)

### Status

[OK] **Completed**
