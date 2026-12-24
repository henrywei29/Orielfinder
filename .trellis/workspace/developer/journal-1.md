# Journal - developer (Part 1)

> AI development session journal
> Started: 2026-11-05

---



## Session 1: [Claude Code] Bootstrap OrielFolder Trellis spec and cross-agent handoff
<!-- trellis-session: v=2 fp=f7ec0da10cd09f86 -->

**Date**: 2026-11-06
**Task**: [Claude Code] Bootstrap OrielFolder Trellis spec and cross-agent handoff
**Branch**: `main`

### Summary

Adapted .trellis spec to the current OrielFolder working tree (WinUI 3, Span->OrielFolder rename in progress); added project layer and handoff protocol; recovered old AGENTS.md; AGENTS.md merge awaiting approval

### Main Changes

- Added .trellis/spec/project/* (architecture, structure, rename status, build/test, git safety, multi-agent handoff)
- Filled backend/ and frontend/ specs mapped to C# services and WinUI UI; added frontend/layout-window-performance.md
- config.yaml: session_auto_commit false
- Task 00-bootstrap-guidelines: handoff.md, recovered AGENTS.md, AGENTS.merge-proposal.md

### Git Commits

(No commits - planning session)

### Testing

- [OK] Docs only: no build/tests run; spec frontmatter parsed OK; get_context sees layers backend, frontend, project
- [OK] Git status compared before/after: only untracked Trellis files changed

### Status

[OK] **Completed**

### Next Steps

- User chooses AGENTS.md merge option A/B/C
- Then finish/archive bootstrap task with approval


## Session 2: [Claude Code] Apply AGENTS.md merge option A
<!-- trellis-session: v=2 fp=f7744513d0356a80 -->

**Date**: 2026-11-06
**Task**: [Claude Code] Apply AGENTS.md merge option A
**Branch**: `main`

### Summary

User approved option A; OrielFolder shared-agent protocol appended below the unchanged Trellis block in AGENTS.md

### Main Changes

- AGENTS.md: appended protocol outside TRELLIS markers (backup in D:/codex/Orielfolder-dev/agents-md-backup-20261106)
- Bootstrap task prd/handoff/proposal marked applied

### Git Commits

(No commits - planning session)

### Testing

- [OK] cmp: Trellis block byte-identical to backup; Git staged and tracked diff hashes unchanged

### Status

[OK] **Completed**

### Next Steps

- User approval to finish and archive 00-bootstrap-guidelines


## Session 3: [Claude Code] Continue Span->OrielFolder rename (takeover from Antigravity)
<!-- trellis-session: v=2 fp=3d8984a18a1c1d09 -->

**Date**: 2026-11-06
**Task**: [Claude Code] Continue Span->OrielFolder rename (takeover from Antigravity)
**Branch**: `main`

### Summary

Task 11-06-span-orielfolder-rename: renamed remaining app-specific Span identifiers (theme keys, IPC tokens, define, strings, docs, comments, tests) in 107 files on top of the uncommitted rename; index untouched; persisted identifiers left for approval

### Main Changes

- 39 XAML theme keys Span*Brush/Color -> OrielFolder* across XAML/C#/ps1 tests
- SPAN_PREVIEW -> ORIELFOLDER_PREVIEW, SPAN_TESTS -> ORIELFOLDER_TESTS, spancontrols -> viewcontrols, private method/thread/temp names
- User-visible strings (9 languages), onboarding page, docs, comments, stale test expectations
- spec/project/rename-migration-status.md and build-test-verification.md updated; handoff.md written

### Git Commits

(No commits - planning session)

### Testing

- [OK] [OK] OrielFolder.Tests: 1159 passed, 0 failed, 3 skipped
- [OK] [OK] Compile of a copy of the working tree: 0 errors (build-dev.ps1 not run: Dev app open)
- [OK] [OK] Static ps1 tests identical to baseline; 52 need PowerShell 7 (not installed); 5 pre-existing failures

### Status

[OK] **Completed**

### Next Steps

- User approval for span.* command IDs, *.span.local WebView2 hosts, Span_Debug log names, SPAN_* test env vars
- Runtime check via build-dev.ps1 + start-dev.ps1 once the Dev app may be closed


## Session 4: [Claude Code] Commit Span->OrielFolder rename on branch rename/orielfolder; finish task
<!-- trellis-session: v=2 fp=317af12a01447fa4 -->

**Date**: 2026-11-06
**Task**: [Claude Code] Commit Span->OrielFolder rename on branch rename/orielfolder; finish task
**Branch**: `rename/orielfolder`

### Summary

User approved commit (scope: staged renames + tracked modifications + rename-related new files + .trellis) on new branch rename/orielfolder; task 11-06-span-orielfolder-rename finished and archived

### Main Changes

- Kept span.* command IDs, *.span.local hosts, Span_* log names, SPAN_* env vars by user decision
- Committed on rename/orielfolder (main untouched, not pushed)

### Git Commits

(No commits - planning session)

### Testing

- [OK] [OK] Same verification as previous session (unit 1159/0/3, compile of copy 0 errors)

### Status

[OK] **Completed**

### Next Steps

- Runtime check with build-dev.ps1 + start-dev.ps1 when the Dev app may be closed
- Decide push/merge of rename/orielfolder; release manifest identity is Dev on this branch


## Session 5: [Claude Code] Runtime check of renamed OrielFolder Dev build
<!-- trellis-session: v=2 fp=a56aac0cea37e911 -->

**Date**: 2026-11-06
**Task**: [Claude Code] Runtime check of renamed OrielFolder Dev build
**Branch**: `rename/orielfolder`

### Summary

User-approved build-dev.ps1 + start-dev.ps1 on branch rename/orielfolder: build 0 errors, Dev app launched, home view renders with renamed theme keys, startup log clean

### Git Commits

(No commits - planning session)

### Testing

- [OK] [OK] build-dev.ps1: 0 errors, 178 warnings
- [OK] [OK] start-dev.ps1: Dev PID 15732 responding, title OrielFolder Dev, log clean

### Status

[OK] **Completed**

### Next Steps

- Exercise Settings/theme switch/Quick Look/dialogs manually
- Decide push/merge of rename/orielfolder; handle release manifest identity


## Session 6: [Claude Code] Dev uninstall option + folder-open repair
<!-- trellis-session: v=2 fp=142c94f811864da4 -->

**Date**: 2026-11-06
**Task**: [Claude Code] Dev uninstall option + folder-open repair
**Branch**: `rename/orielfolder`

### Summary

Repaired stale spanfinder.exe folder-open overrides (backup in D:\codex); planned (D1-D3) and implemented Settings > Advanced 'Uninstall OrielFolder Dev': config backup, elevated helper cleanup (stale folder-open, caches, Listary plugin), then package removal

### Main Changes

- Services/DevUninstall/*, Assets/DevUninstall/Uninstall-OrielFolderDev.ps1, SettingsModeView card + dialog flow, 16 strings x 10 languages
- Spec: MSIX virtualisation + elevated helper pattern (architecture.md); PS 5.1-safe tests (build-test-verification.md)

### Git Commits

(No commits - planning session)

### Testing

- [OK] [OK] unit 1176 passed / 0 failed / 3 skipped
- [OK] [OK] test-dev-uninstall-script.ps1 31 PASS; test-stale-folder-open.ps1 7 PASS; compile of copy 0 errors

### Status

[OK] **Completed**

### Next Steps

- Runtime verification with user approval (really uninstalls Dev), then commit on rename/orielfolder


## Session 7: Dev uninstall: runtime verification
<!-- trellis-session: v=2 fp=1fdd825da2c825bd -->

**Date**: 2026-11-06
**Task**: Dev uninstall: runtime verification
**Branch**: `rename/orielfolder`

### Summary

Ran the Dev uninstall flow for real: cleanup Ok, real stale folder-open overrides removed with .reg backups, package removed, Dev re-registered. Found Claude-shell MSIX virtualisation pitfall.

### Main Changes

- handoff.md, prd.md acceptance ticks + correction, spec architecture.md (agent shells are virtualised)

### Git Commits

(No commits - planning session)

### Testing

- [OK] build-dev.ps1 exit 0 (0 errors); start-dev OK x2; helper result Ok; outside-container WMI check: HKCU open keys absent, Folder open -> Explorer.exe; AppX log Remove succeeded 14:52:28

### Status

[OK] **Completed**

### Next Steps

- User imports backup OrielFolder-config-20261106-145141.json; commit + Phase 3 on request


## Session 8: Window drag stutter: measurements
<!-- trellis-session: v=2 fp=b63730a3424da28d -->

**Date**: 2026-11-06
**Task**: Window drag stutter: measurements
**Branch**: `rename/orielfolder`

### Summary

Measured window drag smoothness: Dev ~120 moves/s, Explorer ~313/s, release ~65-70/s on a 240 Hz panel; Mica not the cause (temporary Dev diagnostic, reverted).

### Git Commits

(No commits - planning session)

### Testing

- [OK] 3 drag recordings (read-only sampler); Mica-off diagnostic build + revert; build-dev exit 0 x2

### Status

[OK] **Completed**

### Next Steps

- Optional: ETW trace or minimal WinUI 3 sample to confirm framework cap


## Session 9: Window drag stutter: root cause + host alternatives
<!-- trellis-session: v=2 fp=b6da359131a585ee -->

**Date**: 2026-11-06
**Task**: Window drag stutter: root cause + host alternatives
**Branch**: `rename/orielfolder`

### Summary

Minimal WinUI 3 tests: extended title bar caps window moves at ~110-150/s (Mica and app code not the cause; manual move does not help). Own Win32 window hosting WinUI content via DesktopWindowXamlSource with Win32 HTCAPTION strip reaches ~466/s.

### Git Commits

(No commits - planning session)

### Testing

- [OK] 5 recording rounds with test app in D:\codex (A-J, I2); no repo changes

### Status

[OK] **Completed**

### Next Steps

- Test XAML tabs inside the title area of a Win32 host before any OrielFolder change


## Session 10: Window drag stutter: tabs-in-title Win32 host works
<!-- trellis-session: v=2 fp=9e0c2c58cd913266 -->

**Date**: 2026-11-06
**Task**: Window drag stutter: tabs-in-title Win32 host works
**Branch**: `rename/orielfolder`

### Summary

Win32 host + DesktopWindowXamlSource covering the title area, drag gaps via InputNonClientPointerSource caption regions: 443 moves/s (= plain window). Win32 HTTRANSPARENT approach does not drag.

### Git Commits

(No commits - planning session)

### Testing

- [OK] Recording round 6 + hit-test probe; no repo changes

### Status

[OK] **Completed**

### Next Steps

- User confirms T2 tab clicks; then Trellis planning for OrielFolder MainWindow host migration (Dev only)


## Session 11: Own title-bar frame + Home card fixes
<!-- trellis-session: v=2 fp=345f826b6ead6c73 -->

**Date**: 2026-11-06
**Task**: Own title-bar frame + Home card fixes
**Branch**: `rename/orielfolder`

### Summary

Removed WinUI extended title-bar mode (drag cap ~120/s) in MainWindow and Quick Look: own frame (CustomWindowFrame), own caption buttons, snap layouts. User runtime check passed. Fixed pre-existing Home card frame (stripe refresh hit every list) and redesigned Home hover as soft shadow.

### Main Changes

- CustomWindowFrame/WindowFrameGeometry/CaptionButtons; MainWindow + QuickLook regions
- InlineTreeViewHelper: RefreshStripeTree only re-stripes opted-in lists
- HoverShadow + HomeModeView hover redesign

### Git Commits

(No commits - planning session)

### Testing

- [OK] build-dev 0 errors; unit 1183 pass; titlebar + row-stripe static tests PASS via .NET harness (need PS7)

### Status

[OK] **Completed**

### Next Steps

- User decides commit and Trellis finish/archive


## Session 12: Release OrielFolder 1.0.2 (user-requested)
<!-- trellis-session: v=2 fp=b6d85e84f3ecd651 -->

**Date**: 2026-11-06
**Task**: Release OrielFolder 1.0.2 (user-requested)
**Branch**: `release/1.0.2`

### Summary

User asked: '直接帮我上传这个版本去GitHub库吧，软件版本用1.0.1' then chose 'push main + Release with new EXE' and version '改成 1.0.2' (v1.0 package was already 1.0.1.0). On branch release/1.0.2: Dev identity switched back to v1.0 release values, version 1.0.2.0, package-oriel.ps1 BOM restored; packaged outside the Claude container with the existing cert F7940CE8; dist/ + README updated; main fast-forwarded, tag v1.0.2 pushed, GitHub Release with single-file EXE + source zip. rename/orielfolder stays Dev.

### Git Commits

| Hash | Message |
|------|---------|
| `ceeca96` | release: OrielFolder 1.0.2（正式身份 + 预构建安装包） |

### Testing

- [OK] unit 1183 pass (release identity); MSIX manifest/contents checked; signatures Valid; release asset digests match

### Status

[OK] **Completed**

### Next Steps

- User installs v1.0.2 over v1.0 to confirm upgrade keeps settings; Dev work continues on rename/orielfolder


## Session 13: Font settings fix + bundled Inter/Geist/Noto Sans SC (Dev, uncommitted)
<!-- trellis-session: v=2 fp=6a2497b5eb3f99ec -->

**Date**: 2026-11-06
**Task**: Font settings fix + bundled Inter/Geist/Noto Sans SC (Dev, uncommitted)
**Branch**: `rename/orielfolder`

### Summary

Verified the uncommitted font work left on rename/orielfolder (files written 2026-11-06 21:33, no Trellis task/journal recorded). New Helpers/AppFontCatalog.cs centralizes font options, bundled-font specs and CJK fallback order by UI language (zh-Hans: YaHei before Malgun Gothic; Inter/Geist add bundled Noto Sans SC). Fixes root cause: after picking Cascadia Code/Consolas, ShouldReplace-style check treated every element as a protected mono font, so later font switches applied to 0 elements. Settings combo now generated from the catalog; language change re-applies the font; open-source list + OpenSourceLicenses.md list the 3 new OFL fonts. A separate out-of-tree release build 1.0.2.1 with the same patch exists in D:\codex\OrielFolder-1.0.2.1 (not committed to any branch).

### Main Changes

- Helpers/AppFontCatalog.cs (new) + AppFontCatalogTests.cs (new, 10 tests)
- MainWindow.SettingsHandler.cs / SettingsWindow.cs: use catalog, diagnostic [Font] log with applied/protected counts
- SettingsModeView.xaml(.cs): combo from catalog, 3 bundled-font license rows; csproj copies 3 fonts

### Git Commits

(No commits - planning session)

### Testing

- [OK] [OK] OrielFolder.Tests: 1193 passed, 3 skipped, 0 failed (current tree)
- [OK] [OK] isolated build copy in D:\codex\Orielfolder-dev\font-verify-20261106: 0 errors, fonts in output, identity LocalDevelopment.OrielFolderDev
- [OK] [NOT RUN] runtime check of font switching in Dev app by this session

### Status

[OK] **Completed**

### Next Steps

- User checks font switching in Dev (incl. Cascadia Code -> other font), then authorizes commit of the font files on rename/orielfolder


## Session 14: Folder open / new-tab perf + zip open in all views (Dev)
<!-- trellis-session: v=2 fp=bded4c4fab4c65be -->

**Date**: 2026-11-07
**Task**: Folder open / new-tab perf + zip open in all views (Dev)
**Branch**: `rename/orielfolder`

### Summary

Task 11-07-folder-open-perf: cold start faster (System32 window 4.52->2.35 s, committed 7ac7541). New-tab stalls traced to WinUI AddMemoryPressure-induced Gen2 GCs walking all XAML objects (hidden tabs included); GcBallast (512 MB untouched array) + x:Bind font sizes in the Details row template cut 6-tab total stall 12.4-13.4 s -> 5.0-5.2 s (GC 6.7-7.2 -> 2.1-2.3 s, working set 525 -> ~610 MB). ApplyDensity no longer rebuilds rows when the height is unchanged (cold start rows 208 -> 159, first-3s stall 849 -> 454 ms). Task 11-07-archive-open-extract (side session): Details/List/Icon open .zip in-app like Miller, Up works inside archives, toolbar Extract Here button left of Cut. Part 2 + zip committed 27e72ca after the user saw the Dev screenshots; both tasks archived.

### Main Changes

- Helpers/GcBallast.cs + Program.cs; DetailsModeView.xaml x:Bind font sizes; Details/List/Icon ApplyDensity style guard; PerfTrace.WatchFrames (DEBUG)
- ViewItemHelper.TryOpenArchiveInApp, ArchivePathHelper.GetParentPath/IsExtractableArchiveFile/GetUniqueExtractDestination, ExplorerViewModel.NavigateUp archive fix, ToolbarExtractButton
- Spec layout-window-performance.md: GC/ballast, x:Bind, ItemContainerStyle rebuild, no data-driven x:Load

### Git Commits

| Hash | Message |
|------|---------|
| `7ac7541` | perf(startup): 冷启动窗口更早显示，打开 System32 从 ~4.5s 降到 ~2.35s |
| `27e72ca` | perf(tabs): 新标签卡顿减半；zip 在所有视图内打开 + 工具栏解压按钮 |

### Testing

- [OK] [OK] build-dev.ps1 0 errors; unit tests 1235 passed / 0 failed (GcBallastTests, DetailsRowTemplateTests, ArchiveExtractAndNavigationTests)
- [OK] [OK] measured in Debug Dev, scripts/results in D:\codex\perf-open
- [OK] zip flow re-checked in Dev; 7 screenshots sent to the user, who approved the commit

### Status

[OK] **Completed**

### Next Steps

- User checks Dev (tabs, font scale, Git column, zip open/Up/extract) and authorizes commit by explicit path
- Optional trade-off: Details CacheLength 1 / release hidden-tab panels (per-Gen2 138->45 ms)


## Session 15: Release OrielFolder 1.0.3 (user-requested)
<!-- trellis-session: v=2 fp=01c2a9abe204353f -->

**Date**: 2026-11-08
**Task**: Release OrielFolder 1.0.3 (user-requested)
**Branch**: `release/1.0.3`

### Summary

User: '把现在这个版本pull上去吧版本号顺延', confirmed '正式发布 1.0.3'. release/1.0.3 from origin/main (release identity) + merge rename/orielfolder (5784628), version 1.0.3 (package 1.0.3.0), unit 1259 pass in release identity, built/signed outside the container via WMI with existing cert F7940CE8, dist/ + README updated (b227b72), main fast-forwarded, tag v1.0.3, GitHub Release with single-file EXE + source zip. rename/orielfolder stays Dev.

### Main Changes

- Version 1.0.3 in csproj/manifest/iss/package-oriel.ps1/README; dist/ OrielFolder-1.0.3-x64-Setup (.exe + 3 .bin)

### Git Commits

| Hash | Message |
|------|---------|
| `b227b72` | release: OrielFolder 1.0.3（版本顺延 + 预构建安装包） |

### Testing

- [OK] [OK] unit 1259 pass (release identity); MSIX identity OrielFolder.Desktop 1.0.3.0; signatures Valid F7940CE8; GitHub asset digests match

### Status

[OK] **Completed**

### Next Steps

- User installs 1.0.3 over 1.0.2 to confirm settings are kept


## Session 16: Launch at startup toggle + replaced 1.0.3 release
<!-- trellis-session: v=2 fp=b015fa68731bed36 -->

**Date**: 2026-11-08
**Task**: Launch at startup toggle + replaced 1.0.3 release
**Branch**: `rename/orielfolder`

### Summary

User: '增加一个开机启动开关，做完直接放进trellis然后替换GitHub中1.0.3的程序'. Settings > General 'Launch at startup' via MSIX windows.startupTask (off by default); state from Windows (DisabledByUser/policy shown as locked with a note); startup-task launch sends the first main window to tray/minimized. Dev package 1.0.1.1 to re-register in place (data backed up first). Release rebuilt as package 1.0.3.1, main 196943c pushed, GitHub v1.0.3 assets + notes replaced. Tag v1.0.3 still at b227b72 (force move blocked by safety check).

### Main Changes

- StartupLaunchRules/StartupLaunchService, SettingsModeView.StartupLaunch, MainWindow.StartupLaunch, App activation kind, manifest uap5 startupTask, 6 localized keys

### Git Commits

| Hash | Message |
|------|---------|
| `9a16b9c` | feat(settings): 新增“开机启动”开关 |
| `196943c` | release: OrielFolder 1.0.3 更新安装包（加入开机启动，包版本 1.0.3.1） |

### Testing

- [OK] [OK] unit 1265 pass (Dev and release identity); Dev UI on/off -> Windows State 2/0; release package 1.0.3.1 signed Valid; GitHub digests match
- [OK] [NOT RUN] real sign-in launch (minimized/tray)

### Status

[OK] **Completed**

### Next Steps

- User decides whether to force-move tag v1.0.3 to 196943c


## Session 17: Rewrite framework decision + Rust prototype benchmarks
<!-- trellis-session: v=2 fp=96160d62abb22f67 -->

**Date**: 2026-11-10
**Task**: Rewrite framework decision + Rust prototype benchmarks
**Branch**: `rewrite/v2`

### Summary

Chose Rust + Win32 + D3D11/Direct2D/DirectWrite for the rewrite after a prototype outside the repo: cold start 67-80 ms vs WinUI 2.2-2.9 s, 240 fps scrolling, hybrid WIC thumbnails (cold 94 ms vs 467 ms). Recorded in docs/spec/16 and .trellis/spec/project/rewrite-target-architecture.md.

### Details

#### Context

User (rewrite/v2): '先帮我想一下用什么框架能让他文件加载速度最快，界面拖动最快，一切都最快…暂时先不考虑开发困难程度', then '先做原型实测', '补系统图标和缩略图', '缩略图改 WIC 直接解码', '把框架决定和原型结论写进 docs/spec', '写入trellis'.

#### Decision

Rewrite stack: Rust + windows-rs + Win32 HWND + D3D11/DXGI flip + Direct2D + DirectWrite, hand-written UI layer (GPUI kept as fallback). Rules: `.trellis/spec/project/rewrite-target-architecture.md`; data: `docs/spec/16-target-architecture.md`.

#### Prototype

`D:\project\Orielfolder\prototypes\rust-fastlist` (outside the repo; build output `D:\codex\fastlist-target`, bench data `D:\codex\fastlist-bench`, test images `D:\codex\thumbtest`). Toolchain installed this session: rustup via winget, default `stable-x86_64-pc-windows-gnu` (no Visual Studio on this machine).

Key measurements (RTX 4060 laptop, 240 Hz, 150 %):
- Cold start to file list 67–80 ms (WinUI 1.0.3.1 logs: 2.2–2.9 s); keyboard at 122–171 ms.
- Startup findings: D3D11 device ~230 ms (create after a software-D2D first frame; concurrent creation blocks the UI thread via the loader lock); activation ~50 ms (SW_SHOWNOACTIVATE first); iGPU on a dGPU-driven display delays the first GPU frame to 362–1098 ms.
- Sort via LCMapStringEx keys: 24,611 items 101–107 ms → 12–14 ms, 0 mismatches vs StrCmpLogicalW.
- Scrolling 240 fps, CPU/frame p99 1.4 ms.
- Thumbnails (visible ~48, tile 96): hybrid (Windows cache → WIC DCT-scaled decode + EXIF → shell) cold 94 ms / warm ~50 ms vs shell-only cold 467 ms; 12 MP cold 191 ms vs 696 ms; EXIF orientations 1–8 match the shell.

#### Incident

One verification screenshot taken with CopyFromScreen captured another (private) window because the prototype was not in front; it was deleted unshared. Screenshots now use PrintWindow on the target window only (`D:\codex\fastlist-bench\capture.ps1`).

#### Write path note

This Claude session runs in an isolated worktree; its write hook blocks the main checkout, so docs/spec and .trellis changes were staged under D:\codex and copied in by the user with hash-checked scripts (`D:\codex\fastlist-bench\install-spec-16.ps1`, `D:\codex\trellis-staging\install-trellis.ps1`).

### Main Changes

- docs/spec/16-target-architecture.md (new) + cross-references in docs/spec/00, 13, 15 (git-ignored docs)
- .trellis/spec/project/rewrite-target-architecture.md (new); project/index.md and project/architecture.md point to it and mark architecture.md as legacy
- Prototype D:\project\Orielfolder\prototypes\rust-fastlist (outside repo): soft first frame, deferred GPU, system icons, hybrid WIC thumbnails, JSON benchmarks

### Git Commits

(No commits - planning session)

### Testing

- [OK] [OK] prototype benchmarks: startup x8 per mode, nav x3 over 7 folders, scroll 6-8 s runs, thumbnail cold/warm per mode (data in D:\codex\fastlist-bench\*.jsonl)
- [OK] [OK] sort order vs StrCmpLogicalW: 0 mismatches; EXIF orientation 1-8 WIC vs shell screenshots identical
- [OK] [NOT RUN] own title bar / drag rate, HDD or network shares, other machines

### Status

[OK] **Completed**

### Next Steps

- User confirms the proposed performance budgets (docs/spec/16)
- Prototype own title bar + snap layouts and Miller columns, or start the real rewrite skeleton


## Session 18: [Codex] M1.1 workspace skeleton
<!-- trellis-session: v=2 fp=6b982c052c78f53f -->

**Date**: 2026-11-11
**Task**: [Codex] M1.1 workspace skeleton
**Branch**: `rewrite/v2`

### Summary

Implemented M1.1 only: nine-crate MSVC workspace, core diagnostics/CLI, Dev startup and PowerShell 5.1 scripts. No commits.

### Main Changes

- Created Cargo workspace/config/lock, core modules, app, 15 tests and three Dev scripts; appended ignores.

### Git Commits

(No commits - planning session)

### Testing

- [OK] check.ps1 passes fmt/clippy/tests/release-feature check with zero Rust warnings. Dev optimized exe: 223744 bytes. Direct and script smoke exit 0 with valid JSONL.
- [OK] Sandbox denies external target directory; verification uses worktree build overrides. Real C-drive LOCALAPPDATA untouched; D-drive override verified.

### Status

[OK] **Completed**

### Next Steps

- Claude Code review of M1.1 before M1.2 dispatch.


## Session 19: M1.4 单实例、Listary、崩溃报告、设置
<!-- trellis-session: v=2 fp=a09514d4f8baedb9 -->

**Date**: 2026-11-11
**Task**: M1.4 单实例、Listary、崩溃报告、设置
**Branch**: `rewrite/v2`

### Summary

Codex 实现 M1.4（3 个后台任务，首个因用量上限中断后续做）；规划者审查并让其修复 7 项（崩溃热键投递目标、设置/互斥量失败不阻止启动、AppPaths、首帧前安装崩溃钩子、日志锁有限重试、dump 等待上限 10 秒）。自测：check.ps1 51 测试 0 警告；首帧中位数 80.0 ms，关闭→退出 45.3 ms；release 配置崩溃与第二实例测试通过。用户提前批准提交 be3515d，手动检查待做；M1 验收待 hub。

### Git Commits

| Hash | Message |
|------|---------|
| `be3515d` | feat(m1): 单实例、Listary 消息、崩溃报告、设置（M1.4） |

### Status

[OK] **Completed**


## Session 20: [Claude] M5 主区：M5.1–M5.5 状态补记
<!-- trellis-session: v=2 fp=95da3e436c303378 -->

**Date**: 2026-11-18
**Task**: [Claude] M5 主区：M5.1–M5.5 状态补记
**Branch**: `rewrite/v2`

### Summary

补记 M5.1–M5.5 的提交与检查结果；task.json 从 planning 改为 in_progress。

### Main Changes

- M5.1 窗格拆分 a22061e；M5.2 标签页 d0a25c4；M5.3 多窗口 b0afe2e（99f9f3d 为其提交说明误标的记录提交）；M5.4 拖出与停靠 18e8bc6；M5.5 侧边栏 3a6c4b8（代码已提交，手动检查待用户确认）

### Git Commits

| Hash | Message |
|------|---------|
| `a22061e` | refactor(m5): 窗格拆分——窗口级服务与窗格状态分离，加入标签/工作区/窗格编号模型、按窗格路由后台结果与命令后续动作、工作区纯几何计算模块（M5.1，界面行为不变）；M5 任务规划（prd、交接、M5.1/M5.2 简报） |
| `d0a25c4` | feat(m5): 标签页——标题栏标签条（宽度自适应、横向滚动、新建/关闭按钮，空白处仍可拖动窗口与贴靠布局）、新建主页标签/关闭/切换/复制/拖动排序/右键菜单、每个标签保留自身浏览状态、在新标签中打开（中键、Ctrl+Enter、右键菜单）、操作日志改为单独标签、拖文件悬停 0.7 秒切换标签（M5.2） |
| `99f9f3d` | feat(m5): 多窗口——每个窗口一个界面线程（新窗口先遮蔽、首帧后显示）、进程中转窗口（单实例转发、启动前请求排队与 15 秒安全阀、最后一个窗口关闭即退出）、Ctrl+N 新窗口（同尺寸错开 30 DIP、限制在工作区内）、按旧版规则解析启动参数（--select / --new-window / 回收站 / shell: / CLSID 交给资源管理器）并转发到新标签、设置按窗口合并保存、仅首个窗口保存位置；Dev 专用实例范围用于测试隔离（M5.3） |
| `b0afe2e` | feat(m5): 多窗口——每个窗口独立 UI 线程、进程中枢（窗口注册表、单实例转发接收、激活队列、最后一个窗口关闭后退出）、Ctrl+N 新窗口（沿用当前标签、偏移 30 DIP 并限制在工作区内、首帧前遮蔽）、启动参数按 01 规则解析（引号无转义、--new-window、--select、末尾优先、整段兜底、回收站/此电脑/CLSID/shell: 处理）、第二次启动转发为新标签（文件/--select 选中、回收站、仅带到前台）、设置跨窗口按键合并保存且只有主窗口保存位置、Dev 专用实例范围隔离测试（M5.3） |
| `18e8bc6` | feat(m5): 标签拖出与停靠——拖出标签成为新窗口（先遮蔽、放到光标下再显示，新窗口自行跟随光标）、单标签窗口拖动标签即移动窗口、拖到其他窗口标签栏显示占位标签并半透明、松手停靠（也可拖回原窗口）、Esc 取消还原、"移到新窗口"菜单项；标签迁移携带各窗格位置/视图与分割、多窗格布局（M5.4）；M5.5 侧边栏简报 |
| `3a6c4b8` | feat(m5): 侧边栏与两栏窗口布局——侧边栏占满左侧全高（标题栏可拖动区从其右侧开始）、主页、可折叠本地磁盘（插拔 1 秒防抖刷新 + 5 秒轮询、驱动器右键菜单、中键新标签）、回收站行（数量徽标、拖入即删到回收站可撤销）、底栏操作日志/工作区按钮、150–400 分隔条并保存宽度、操作日志标签隐藏侧边栏（M5.5）；M5.6 命令栏简报 |

### Testing

- [OK] check.ps1 两次全绿：M5.2 608 通过；M5.3 634 通过；M5.4 649 通过；M5.5 659 通过、1 忽略、0 警告

### Status

[OK] **Completed**

### Next Steps

- 用户确认 M5.5 手动检查与提交说明；M5.6 命令栏 等用户说开始；handoff.md 由 M5 主区同步


## Session 21: [Antigravity + Codex] M5.6 命令栏与 F11 全屏代码实现及 check.ps1 验证
<!-- trellis-session: v=2 fp=3828eb7d86b9238d -->

**Date**: 2026-11-18
**Task**: [Antigravity + Codex] M5.6 命令栏与 F11 全屏代码实现及 check.ps1 验证
**Branch**: `rewrite/v2`

### Summary

Codex 完成 M5.6（统一工具栏第 0 行命令栏 + F11 全屏，crates/oriel-ui 共 33 个文件），Antigravity 审查通过并运行两轮 tools/check.ps1 全绿（672 通过 / 1 忽略，0 警告，新增 13 项测试）。当前无后台进程；待执行 build-dev.ps1、GUI smoke、配对性能与手动验收。

### Git Commits

(No commits - planning session)

### Status

[OK] **Completed**


## Session 22: [Claude Code] M5.6 命令栏 + F11 + 日志独立窗口 + Miller 横向滚轮（M5 主区收尾）
<!-- trellis-session: v=2 fp=11ed7aae40397893 -->

**Date**: 2026-11-18
**Task**: [Claude Code] M5.6 命令栏 + F11 + 日志独立窗口 + Miller 横向滚轮（M5 主区收尾）
**Branch**: `rewrite/v2`

### Summary

接手 Antigravity 的 M5.6：子会话审查补冒烟；用户手动检查后补改 M5.6b 操作日志改为单独工具窗口（PRD 第 21 条）、M5.6c Miller 普通滚轮左右翻页、M5.6d 底部横向滚动带（MillerHorizontalWheelZoneDip 默认 64）。主区 check.ps1 两次 686 通过 / 1 忽略。

### Git Commits

| Hash | Message |
|------|---------|
| `aa7ef66` | feat(m5): 命令栏与 F11 全屏——地址栏上方新增 36 DIP 命令栏（视图按钮组 + 视图下拉、新建文件夹 + 新建下拉、剪切/复制/粘贴/重命名/删除按选中与剪贴板（含系统 CF_HDROP）启用、排序下拉带勾选与分组子菜单、回收站命令组，窄窗口横向滚动、宽窗口靠右，焦点留在列表）；F11 全屏（隐藏标题栏按钮、Esc 不退出、退出后恢复原样与贴靠、全屏时不保存位置）；操作日志改为单独的工具窗口（每进程一个、实时刷新、打开位置在主窗口新标签、单独保存位置，取代 M5.2 的日志标签）；Miller 视图滚轮左右翻页（列内容不满一屏或空白处、底部横向滚动带 MillerHorizontalWheelZoneDip 默认 64 DIP）；m14 测试临时目录并发冲突修复（M5.6） |

### Testing

- [OK] check.ps1 x2 green 686/1, 0 warnings (D:/codex/m5-hub/check56d-*.log)
- [OK] known flaky: oriel-shell/tests/thumbs.rs::idle_shutdown_under_shared_app_budget (45 ms, pre-existing)

### Status

[OK] **Completed**

### Next Steps

- M5.7 经典双窗格：简报已写，等用户说开始


## Session 23: M5.7 经典双窗格完成（未提交）
<!-- trellis-session: v=2 fp=17f92511d4adffd0 -->

**Date**: 2026-11-19
**Task**: M5.7 经典双窗格完成（未提交）
**Branch**: `rewrite/v2`

### Summary

M5.7 子会话完成经典双窗格与按窗格路由；check 700/1 x2；05 #16 经典部分自动验收通过；性能在预算内；待用户手动检查后提交。

### Main Changes

- 经典双窗格：Ctrl+Shift+E/拆分按钮、分隔线、每窗格头部、F6、按 PaneId 路由、每窗格计时器
- oriel-shell 图标/缩略图按窗格分队列（Codex 写）
- 拖出/Ctrl+N/移到新窗口带分割形状

### Git Commits

(No commits - planning session)

### Testing

- [OK] 子会话 check.ps1 x2 700 passed/1 ignored, 0 warnings；hub 按报告验收，范围检查通过
- [OK] 冒烟：05 #16 经典验收通过；回收站留 3 个自建空文件夹

### Status

[OK] **Completed**

### Next Steps

- 用户按 D:\codex\m5-manual57 手动检查，通过后提交
- M5.8 多窗格（简报 m5.8-brief.md 已写）


## Session 24: M5.8 多窗格完成（d2a180a），M5.9 拆分
<!-- trellis-session: v=2 fp=0932b60dac295d28 -->

**Date**: 2026-11-20
**Task**: M5.8 多窗格完成（d2a180a），M5.9 拆分
**Branch**: `rewrite/v2`

### Summary

M5.8 子会话完成平铺/浮动多窗格与 05 #16 全套验收，用户手动检查后由子会话提交 d2a180a；hub 同步 Trellis，把 M5.9 拆为 9a/9b，并开始 M5.9a。

### Main Changes

- 多窗格：平铺 H/V/Grid、浮动、分隔条、拖动重排、添加/关闭（上限 4）、路径框
- 修复 M4.3 起地址栏 Ctrl+C/V 失效

### Git Commits

| Hash | Message |
|------|---------|
| `d2a180a` | feat(m5.8): 多窗格工作区（平铺/浮动）与 91 §05 #16 全套验收 |

### Testing

- [OK] check.ps1 x2 727/1；05 #16 2/3/4 平铺+浮动通过；性能与 M5.7 持平

### Status

[OK] **Completed**

### Next Steps

- M5.9a 会话恢复/最近文件夹/命名工作区（子会话）
- M5.9b 托盘/跳转列表/自启


## Session 25: M5.9a 会话与工作区完成（9d7d2eb），开始 M5.9b
<!-- trellis-session: v=2 fp=be08a87e13824bb0 -->

**Date**: 2026-11-20
**Task**: M5.9a 会话与工作区完成（9d7d2eb），开始 M5.9b
**Branch**: `rewrite/v2`

### Summary

M5.9a 子会话完成会话恢复（惰性标签）、最近文件夹、命名工作区，用户手动检查后由子会话提交 9d7d2eb；hub 同步 Trellis，写 M5.9b 简报并开始 M5.9b。

### Main Changes

- 会话：仅主窗口保存，恢复全部标签，只先加载活动标签
- 最近文件夹 RecentFoldersJson；命名工作区 named-workspaces.json

### Git Commits

| Hash | Message |
|------|---------|
| `9d7d2eb` | feat(m5.9a): 会话恢复（惰性标签）、最近文件夹与命名工作区 |

### Testing

- [OK] check.ps1 x2 742/1；性能与 M5.8 持平（恢复 1/5/20 标签相同）

### Status

[OK] **Completed**

### Next Steps

- M5.9b 托盘/跳转列表/自启（子会话）
- M5.10 验收


## Session 26: M5.9b 托盘与自启完成（未提交）
<!-- trellis-session: v=2 fp=269c9be574b4cefb -->

**Date**: 2026-11-20
**Task**: M5.9b 托盘与自启完成（未提交）
**Branch**: `rewrite/v2`

### Summary

M5.9b 子会话完成托盘、跳转列表、开机自启（Codex 写，子会话逐行审注册表/身份改动）；check 757/1 x2；性能在预算内，关闭到退出多约 7 ms 待查；待用户手动检查后提交。

### Main Changes

- 托盘：hub 拥有，关闭最后窗口隐藏并保存会话，显示/退出菜单，TaskbarCreated 重加
- 跳转列表：AUMID OrielFolder.Dev，最近 10 个文件夹 + 新窗口，后台重建，不在关闭时构建
- 开机自启：仅 HKCU Run OrielFolderDev，6 种状态，--startup 进托盘或最小化

### Git Commits

(No commits - planning session)

### Testing

- [OK] check.ps1 x2 757/1；冒烟全部通过；hub 确认无残留 Run 值/测试键

### Status

[OK] **Completed**

### Next Steps

- 用户按 D:\codex\m5-manual59b 手动检查（最后运行 autostart-off.cmd）后提交
- M5.10 验收


## Session 27: M5.9b 托盘与自启提交（含会话保存权交接）
<!-- trellis-session: v=2 fp=64904935d24e9064 -->

**Date**: 2026-11-21
**Task**: M5.9b 托盘与自启提交（含会话保存权交接）
**Branch**: `rewrite/v2`

### Summary

用户手动检查发现先关主窗口后标签丢失；子会话让 Codex 加入会话保存权交接（761/1 x2）。用户复测通过，hub 提交 M5.9b 与全部待提交的 Trellis 文件。PRD 第 13 条补充交接规则。

### Main Changes

- 会话保存权：主窗口真正关闭且仍有其它主窗口时交给最近使用的窗口

### Git Commits

(No commits - planning session)

### Testing

- [OK] check.ps1 x2 761/1；新冒烟 owner alpha->gamma

### Status

[OK] **Completed**

### Next Steps

- M5.10 验收简报与子会话


## Session 28: M5 验收通过（194d53a）
<!-- trellis-session: v=2 fp=ad84457935700936 -->

**Date**: 2026-11-23
**Task**: M5 验收通过（194d53a）
**Branch**: `rewrite/v2`

### Summary

M5.10 子会话完成 M5 验收：check 761/1 x2，与 84f7fe0 配对的性能全部在预算内（退出耗时有一次 220.8 ms 超出，主要为旧有问题），清单 01/02/05 与 M3/M4 延后项逐项记录；用户手动验收通过并安装了开发规划更新（M5 ✅，M6 可以开工）。

### Main Changes

- m5-checklist.md 与 m5.10-notes.md（子会话提交 194d53a）

### Git Commits

| Hash | Message |
|------|---------|
| `194d53a` | docs(m5.10): M5 验收——check.ps1 连续两次全绿（761 / 1，0 警告）；与 84f7fe0 配对的性能全部达标（冷启动 129–136 ms、恢复 10 个标签 126 ms、Ctrl+N 49–58 ms、--new-window 94 ms、转发启动 53 / 49 ms、新标签 ≤9 ms、标签切换 p95 ≤15 ms、拖出 54 ms、每窗口 +25–29 MB、10 个标签 108 MB、关闭一个窗口其他窗口 ≤6 ms、2×2 窗格内导航与滚动在预算内）；退出时间分析（M5.9b 起系统清理阶段 +8 ms 原因未确认；用过的窗口关闭 94–166 ms，托盘退出 20 次中 1 次 221 ms 记为风险）；会话保存权 6 种场景通过；清单 01 / 02 / 05 及 M3 / M4 延后项逐项记录（m5-checklist.md）；用户手动验收通过，开发规划已由用户安装更新 |

### Testing

- [OK] check.ps1 x2 761/1；会话保存权 6 种场景通过

### Status

[OK] **Completed**

### Next Steps

- 决定是否先做退出耗时修复步（M5.11）
- 把 M5 契约写入 .trellis/spec；分配 6 个未归属清单项；检查 Codex 沙箱写入问题


## Session 29: M5 收尾：跳过 M5.11，规范写入，任务关闭
<!-- trellis-session: v=2 fp=7cfab21d84a4bb68 -->

**Date**: 2026-11-23
**Task**: M5 收尾：跳过 M5.11，规范写入，任务关闭
**Branch**: `rewrite/v2`

### Summary

用户决定跳过退出耗时修复（M5.11 的 Codex 改动已还原，代码与 194d53a 一致）并直接收尾。hub 把 M5 契约写入 .trellis/spec/rust/windows-and-workspaces.md，更新 index/threading/identity，关闭 M5 任务并提交 Trellis 收尾。

### Main Changes

- 新增规范 windows-and-workspaces.md：每窗口一线程、进程 hub、会话保存权、窗格路由、标签快照、WM_APP 编号、Dev 开关、退出规则
- M5 任务 status=completed；PRD 验收勾选，保留退出耗时例外

### Git Commits

(No commits - planning session)

### Testing

- [OK] 无代码改动；crates 与 194d53a 一致

### Status

[OK] **Completed**

### Next Steps

- M6（开发规划已标为可以开工）
- 遗留：退出耗时风险、+8 ms、6 个未分配清单项


## Session 30: M6.1 D4 验证完成（PDF/Office 方案）
<!-- trellis-session: v=2 fp=ae47c368a00aae3b -->

**Date**: 2026-11-24
**Task**: M6.1 D4 验证完成（PDF/Office 方案）
**Branch**: `rewrite/v2`

### Summary

子会话 M6.1（Codex 写原型 7 轮，Claude 桌面实测）：WebView2+pdf.js 冷 957 ms/+360 MB；Windows.Data.Pdf 104/13 ms 无文字层；系统预览处理程序慢且不可控；Office COM 首次 2-5 s、热实例 0.2-0.35 s；PDFium 进程内 22/5 ms，独立宿主进程预启动后 12.8/5.1 ms、宿主 13.6 MB、Low-IL 可用、崩溃可重启。用户定 D4：PDFium（独立宿主进程）+ 原生 D2D 阅读器，Office COM 热实例 → PDF，OCR 用 Windows.Media.Ocr，不用 WebView2/lopdf/预览处理程序。无正式代码。PRD 已写入 D4 与 M6.6–M6.9 调整，m6.2-brief.md 已写。

### Main Changes

- .trellis/tasks/11-23-m6-preview/{prd.md,m6.1-notes.md,m6.2-brief.md,handoff.md,task.json}

### Git Commits

(No commits - planning session)

### Testing

- [OK] 无（原型步骤，未跑 check.ps1）

### Status

[OK] **Completed**

### Next Steps

- 用户批准后提交 M6 Trellis 文件，再开 M6.2 预览面板框架


## Session 31: M6.2 预览面板框架完成（待用户手动检查）
<!-- trellis-session: v=2 fp=41f811de3204d814 -->

**Date**: 2026-11-24
**Task**: M6.2 预览面板框架完成（待用户手动检查）
**Branch**: `rewrite/v2`

### Summary

子会话 M6.2（Codex 3 轮写码）：oriel-preview 纯逻辑（类型表/嗅探/门控/格式化/可见性/分屏/宽度/防抖）、每窗口预览工作线程（不 join）、每窗格预览列（2 px 分隔条、最小 320、记住最后非零宽度）、Ctrl+Shift+P/命令栏/窗格头按钮、分屏进出规则、Miller 收起、回收站/主页/多窗格不预览、元数据表可复制。主区 check.ps1 两遍 773/0/1、0 警告。性能 vs f48051e：冷启动 +2–4 ms（≤150）、工作集 +0.15 MB、开关 2.5–3.8 ms、选中→显示 4.6–15.6 ms、按住↓ p99 ≤2.01 ms 且中间项 0 次请求；关闭→退出带请求在途中位 124–136 ms，一次 303 ms 离群记为风险。

### Main Changes

- crates/oriel-preview, crates/oriel-ui (window/preview*, command bar, split, tabs, strings), crates/oriel-shell/src/fileops.rs (.lnk 目标), crates/oriel-core/src/cli.rs (--hold-bench), tools/perf/hold.ps1, Cargo.lock

### Git Commits

(No commits - planning session)

### Testing

- [OK] check.ps1 x2 绿 773/0/1，0 警告（D:/codex/m6-hub/check62-*.log）

### Status

[OK] **Completed**

### Next Steps

- 用户按 D:/codex/m6-manual62/手动检查步骤.md 检查，批准后提交，再开 M6.3


## Session 32: M6.3 原生预览渲染完成（待提交）
<!-- trellis-session: v=2 fp=01fa72847a361a49 -->

**Date**: 2026-11-24
**Task**: M6.3 原生预览渲染完成（待提交）
**Branch**: `rewrite/v2`

### Summary

子会话 M6.3：Codex 写第 1 轮（纯逻辑、工作线程负载、文本/高亮/Hex/ZIP/哈希/图标）后额度用完，第 2 轮与修复由 Claude 接手写（图片查看器与延迟高清、WIC 解码、DirectWrite 私有字体、字体卡片、ANSI 代码页、ZIP 读取、主题钩子）；用户手动检查后要求加密 ZIP 单独提示（Codex 写）。主区 check.ps1 两遍 790/0/1、0 警告。性能 vs d6eaf05：冷启动不变、按住↓ p99 ≤3.05 ms 中间项 0 请求、各类型 preview_ready 6–44 ms（24 MP JPEG 24–31 ms）、缩放 1.2–5 ms、大图 +2.3–2.8 MB、关闭→退出 ≤119 ms。

### Main Changes

- crates/oriel-preview (encoding/highlight/hex/font/archive/zoom), crates/oriel-ui window/preview/*, crates/oriel-shell (WIC preview decode, PreviewShell), crates/oriel-render (private_font), oriel-ui Cargo features (BCrypt, Registry)

### Git Commits

(No commits - planning session)

### Testing

- [OK] check.ps1 x2 绿 790/0/1，0 警告（D:/codex/m6-hub/check63-*.log）

### Status

[OK] **Completed**

### Next Steps

- 用户确认后提交 M6.3，再写 M6.4 媒体简报


## Session 33: M6.4 音视频预览完成（子会话已提交 bf34945）
<!-- trellis-session: v=2 fp=1902019b4c7f0aa9 -->

**Date**: 2026-11-25
**Task**: M6.4 音视频预览完成（子会话已提交 bf34945）
**Branch**: `rewrite/v2`

### Summary

子会话 M6.4（Codex 4 轮）：属性系统元数据、封面优先、点播放才在播放器线程启动 Media Foundation（帧服务器模式、独立 D3D 设备 + 共享纹理）、换选中即释放、退出不等待、Quick Look 可复用 PlayerView。check.ps1 两遍 799 绿、0 警告。达标：冷启动/工作集/退出不变、播放中关闭→退出 188 ms、按住↓ 0 引擎、播放中滚动 p99 ≤2.06 ms。未达标并记为风险：音频起播 300–530 ms（预算 200）、带音轨首帧 440–590 ms（预算 300）、停止后残留 +22–30 MB（预算 10）。用户在子会话里手动检查后让子会话提交。

### Main Changes

- crates/oriel-preview (media), crates/oriel-ui window/preview/{media,media_engine,...}, crates/oriel-render (video.rs)

### Git Commits

| Hash | Message |
|------|---------|
| `bf34945` | feat(m6.4): 音视频预览——属性系统元数据、封面优先、点播放才启动 Media Foundation 的播放器与 Quick Look 可复用组件 |

### Testing

- [OK] check.ps1 x2 绿 799，0 警告（子会话）

### Status

[OK] **Completed**

### Next Steps

- M6.4b：预览面板可缩窄、内容等比缩小、双向滚动


## Session 34: M6.4b 预览面板缩窄与双向滚动完成（待提交）
<!-- trellis-session: v=2 fp=1723c6d5be62c502 -->

**Date**: 2026-11-25
**Task**: M6.4b 预览面板缩窄与双向滚动完成（待提交）
**Branch**: `rewrite/v2`

### Summary

子会话 M6.4b（Codex 3 轮）：面板最小 160 DIP、列表至少 200、窄于 320 时按 s=clamp(w/320,0.5,1) 等比缩放（文本类字号下限 0.85、超出裁切）、横向滚动条与 Shift/倾斜滚轮、方向键/PageUp/PageDown/Home/End 翻页、内层卡片到面板的链式滚动；≥320 外观与 bf34945 像素一致。子会话 check.ps1 两遍 807 绿、0 警告；冷启动/工作集/退出/按住↓ 不变；输入→画面 2–4 ms。用户确认左右翻页即内容左右滚动。正式版后 bug：长文件名压缩包拖宽/滚轮一帧 20–33 ms（PR-4）、160 DIP 时标题文件名偏小（PR-5）。新规则：同一里程碑内不重复测试，复测全部放 M6.10。

### Main Changes

- crates/oriel-preview (panel.rs 宽度/缩放/滚动规则), crates/oriel-render (visible_text.rs), crates/oriel-ui window/preview/*, oriel-core cli

### Git Commits

(No commits - planning session)

### Testing

- [OK] 子会话 check.ps1 x2 绿 807/0/1；主区按新规则不复跑

### Status

[OK] **Completed**

### Next Steps

- 用户批准后提交 M6.4b，开 M6.5 Quick Look


## Session 35: M6.5 Quick Look 窗口完成（待提交）
<!-- trellis-session: v=2 fp=035919ae60ac9bfc -->

**Date**: 2026-11-25
**Task**: M6.5 Quick Look 窗口完成（待提交）
**Branch**: `rewrite/v2`

### Summary

子会话 M6.5：Codex 写第 1 轮与第 2 轮大部分（纯逻辑、窗口、绘制、Markdown/CSV），额度用完后 Claude 接手（编译修复、钩子、动作按钮、toast、延迟销毁等）。check.ps1 绿、0 警告。Quick Look 性能：打开 图片 86.7 / 文本 67.5 ms，切换 14.5 / 10.2 ms，输入→帧 2.6 ms，播放中关闭→退出 134 ms（p90 186）。冒烟：19 种样例、按键、选中同步、删除→下一项、JPEG 只改方向标记且扫描数据不变、PNG/BMP/GIF 无损重编码、媒体、主题切换。正式版后 bug QL-1..8 记为 PR-6..13。按新规则主区不复跑。

### Main Changes

- crates/oriel-preview (quicklook 纯逻辑、markdown、csv)、crates/oriel-ui window/quicklook*、oriel-shell (WIC 旋转保存)

### Git Commits

(No commits - planning session)

### Testing

- [OK] 子会话 check.ps1 绿，0 警告

### Status

[OK] **Completed**

### Next Steps

- 用户批准后提交 M6.5；M6.6 PDFium 宿主进程（需定 pdfium.dll 放置方式）


## Session 36: M6.6 PDF 阅读器完成（子会话已提交 638da7b）
<!-- trellis-session: v=2 fp=0610c65af501b884 -->

**Date**: 2026-11-25
**Task**: M6.6 PDF 阅读器完成（子会话已提交 638da7b）
**Branch**: `rewrite/v2`

### Summary

子会话 M6.6（Codex 3 轮）：oriel-pdfhost 低权限宿主进程（RID 4096、Job、只读共享内存、命名管道仅当前用户、看门狗与坏文档隔离、崩溃重启、退出只发信号）、preview-cache-v2 私有快照（旧 preview-cache 未碰）、面板与 Quick Look 原生阅读器（翻页、缩放、缩略图、选字复制）、pdfium.dll 放 vendor/pdfium-8138/x64/。check 846 绿、0 警告。性能：面板首页 15.5 ms、Quick Look 切到 PDF 22–34 ms、翻页 ≤23 ms、宿主空闲 9.2 MB、崩溃恢复 ~75 ms、关闭→退出 117 ms。用户批准后子会话提交。主区按子会话清单更新了规范（crate-boundaries/identity-and-data/windows-and-workspaces/threading）。正式版后 bug PR-14..18。

### Main Changes

- .trellis/spec/rust/{crate-boundaries,identity-and-data,windows-and-workspaces,threading}.md, prd/handoff/task.json

### Git Commits

| Hash | Message |
|------|---------|
| `638da7b` | feat(m6.6): PDF 阅读器——PDFium 低权限宿主进程、私有快照与 preview-cache-v2、面板与 Quick Look 原生阅读器 |

### Testing

- [OK] 子会话 check.ps1 846/0/1，0 警告

### Status

[OK] **Completed**

### Next Steps

- M6.7 Office 预览


## Session 37: M6.7 Office 预览完成（待用户检查 / 提交）
<!-- trellis-session: v=2 fp=6e283b680f0bfe66 -->

**Date**: 2026-11-25
**Task**: M6.7 Office 预览完成（待用户检查 / 提交）
**Branch**: `rewrite/v2`

### Summary

子会话 M6.7（Codex 4 轮，之后 Codex 额度用完至 11-28）：oriel-officehost（中等权限 STA、IDispatch、IMessageFilter、只用证明是自己的私有实例、热实例 120 s 空闲退出、父进程消失自退）、私有快照、OOXML 外链检查（miniz_oxide）、5 步进度、45 s 超时、复用 ≤4、面板与 Quick Look 接入 PDFium 阅读器。check 861 绿；真实 Office 与冒烟通过。首次 2.3–4.4 s，热实例 0.63–0.99 s 未达 0.6（PR-19）。主区更新规范，记 PR-19..25。

### Main Changes

- crates/oriel-officehost, oriel-preview::office, oriel-shell::office, oriel-ui, tools/build-dev.ps1, Cargo.toml member, .trellis/spec/rust

### Git Commits

(No commits - planning session)

### Testing

- [OK] 子会话 check.ps1 861/0/4、真实 Office 测试与冒烟通过

### Status

[OK] **Completed**

### Next Steps

- 用户检查后提交 M6.7；M6.8 批注与导出


## Session 38: M6.8 批注与导出完成（子会话已提交 8fca816）
<!-- trellis-session: v=2 fp=803de1fc9fb27e07 -->

**Date**: 2026-11-26
**Task**: M6.8 批注与导出完成（子会话已提交 8fca816）
**Branch**: `rewrite/v2`

### Summary

子会话 M6.8（Codex 额度用完，Claude 写）：Quick Look 10 种原生批注工具（预设、粗细、按工具不透明度、撤销、常用标签、分组排序）、遮挡文字不可选、PDFium 宿主协议 v2 导出（矢量批注、马赛克/遮挡页栅格化、另存到共享内存）、图片复制与导出、marked-files 输出不覆盖。check 890 绿。性能：500 笔划时输入→帧 5.7 ms、导出 10 页 22–39 ms、含栅格页 70–99 ms、复制 24 MP 图片 0.7 s。主区更新规范，记 PR-26..33。

### Main Changes

- oriel-preview::annotate, oriel-render::ink, oriel-shell::{marked,pdf::export}, oriel-pdfhost v2, oriel-ui quicklook ink, .trellis/spec/rust

### Git Commits

| Hash | Message |
|------|---------|
| `8fca816` | feat(m6.8): 批注与导出——Quick Look 10 种原生批注工具、遮挡文字不可选、PDFium 宿主导出（矢量 / 遮挡页栅格化）、图片复制与导出 |

### Testing

- [OK] 子会话 check.ps1 890/0/4

### Status

[OK] **Completed**

### Next Steps

- M6.9 OCR（Claude 写）


## Session 39: M6.9 OCR 文字层完成（待用户检查 / 提交）
<!-- trellis-session: v=2 fp=c119e67efe968dd2 -->

**Date**: 2026-11-26
**Task**: M6.9 OCR 文字层完成（待用户检查 / 提交）
**Branch**: `rewrite/v2`

### Summary

子会话 M6.9（Claude 写）：Windows.Media.Ocr 服务（oriel-ocr MTA 线程、中文优先、当前页、可取消、退出不等待），Quick Look 里扫描 PDF / Office 页和图片自动生成可选文字层，遮挡词不可复制，失败提示。check 905 绿。OCR 中位 364 ms（预算 600），UI 卡顿最大 7.9 ms，OCR 进行中退出 141–160 ms。主区更新规范，记 PR-34..39。

### Main Changes

- oriel-preview::ocr, oriel-shell::ocr, oriel-ui preview/ocr + quicklook/image_text, .trellis/spec/rust

### Git Commits

(No commits - planning session)

### Testing

- [OK] 子会话 check.ps1 905/0/x，0 警告

### Status

[OK] **Completed**

### Next Steps

- 用户检查后提交 M6.9，然后 M6.10 总验收


## Session 40: M6.10 M6 总验收完成（待用户手动检查）
<!-- trellis-session: v=2 fp=1af5c4fd027776f5 -->

**Date**: 2026-11-27
**Task**: M6.10 M6 总验收完成（待用户手动检查）
**Branch**: `rewrite/v2`

### Summary

子会话 M6.10（只测不改）：check.ps1 两遍 905 绿；与 f48051e 配对，除冷启动 149.3 ms（基线 139.0，压线，+10 ms 全在 main 之前：新静态导入 comdlg32/bcrypt/WinRT + exe 大 1.4 MB，PR-40）外全部达标，已知 PR-3 / PR-19 未变，PR-21 未复现；72 次退出全为 0、≤176 ms。清单 08：33✅/5◐/2⏭。暂存脚本已备好未运行。新增 PR-40..45。主区建议 M6.10b：延迟加载 comdlg32/bcrypt（实测 -4 ms）并写启动规则。

### Main Changes

- .trellis/tasks/11-23-m6-preview/{m6.10-notes,m6-checklist}.md, prd/handoff, post-release task

### Git Commits

(No commits - planning session)

### Testing

- [OK] 子会话 check.ps1 x2 905/0/6，0 警告

### Status

[OK] **Completed**

### Next Steps

- 用户决定 M6.10b；用户手动检查 D:/codex/m6-manual610；运行暂存脚本；M6 收尾


## Session 41: [Antigravity + Codex] 批次 F 提交与诊断批（PR-7/39/42/45）实现验证
<!-- trellis-session: v=2 fp=973e4f22373372de -->

**Date**: 2026-11-30
**Task**: [Antigravity + Codex] 批次 F 提交与诊断批（PR-7/39/42/45）实现验证
**Branch**: `rewrite/v2`

### Summary

排查确认沙箱下 0xC0000008 来自第三方输入法 wetype_tip_core.dll 对已关闭句柄调用 CancelIo 触发外层沙箱 StrictHandleCheck=0x3，非应用问题；全量 check 通过后提交批次 F（3adc2e1）。随后委派 Codex 完成诊断批 PR-7/39/42/45，完成全量 check 与进程内实测：PR-7 Quick Look 视频帧统计恢复正常，PR-39 测试抖动消除，PR-45 滚动基准支持并发 hook，PR-42（及 PR-22）进程内实测确认首卡绘制仅 0.14–0.23 ms、Office 广播仅 2–17 us、1200 帧并发冷启动 Word 滚动最大帧 4.92 ms（满足 ≤16 ms 预算）。

### Main Changes

- 提交批次 F 源码（3adc2e1）：PR-20 Office 占用分应用提示+重试、PR-23 次要热实例 20s 提前空闲退出
- 诊断批（未提交，17 个源码/测试文件）：PR-7 Quick Look 视频帧与窗口 CPU 统计、PR-39 改名夹具独占目录+RAII 清理与 shell 500ms 退出余量、PR-45 scroll-bench 并发执行 test-hook、PR-42 Dev 专属 office_card_painted / ui_slow_msg / ui_office_msg 采样

### Git Commits

| Hash | Message |
|------|---------|
| `3adc2e1` | 正式版后 bug 批次 F：Office 占用提示与多热实例提前空闲退出 |

### Testing

- [OK] tools/check.ps1 全量通过（0 警告）；tools/build-dev.ps1 通过；D:/codex/m6-diag 进程内隔离实测通过且无残留进程

### Status

[OK] **Completed**

### Next Steps

- 请用户确认是否提交诊断批源码，随后委派 Codex 执行性能批 C（PR-4/15/17+43/18/19/26/34）


## Session 42: [Antigravity + Codex] 诊断批提交与性能批 C（PR-4/15/17+43/18/19/26/34）完成验证
<!-- trellis-session: v=2 fp=0315b57e573e79a4 -->

**Date**: 2026-11-30
**Task**: [Antigravity + Codex] 诊断批提交与性能批 C（PR-4/15/17+43/18/19/26/34）完成验证
**Branch**: `rewrite/v2`

### Summary

提交诊断批（b99cbad）后，按模块边界拆分为 C1 与 C2 委派 Codex 完成性能批 C 全部 7 个条目（27 个 crate 文件，未提交），通过全量 check.ps1 与 Release 实测：PR-4 长文件名压缩包滚轮 2.5ms/拖动 7.7ms/宽度 8.7ms；PR-15/17+43 Quick Look 首开 PDF 69.4ms、重开 22.2ms、主线程关闭释放 0.19ms；PR-18 PdfHost 空闲 5s 收缩至 0.07MB；PR-19 热 Office 转换降至 PPT 217ms / Excel 435ms / Word 452ms；PR-26 高倍缩放单马赛克 41.5ms；PR-34 保留 2px/pt 识别精度并持续显示识别状态。冷启动中位数 145.1ms、首帧内存 32.4MB 未退化。Codex 于 12:21 触发额度限制（14:24 恢复）。

### Main Changes

- 提交诊断批源码与测试文件（b99cbad，17 个文件）
- C1（未提交，17 个文件）：单色可见字形缓存裁剪与压缩包行保留（PR-4）、Quick Look 隐藏壳驻留复用与后台线程释放设备（PR-15/17/43）、马赛克 1600px 预览合成上限（PR-26）、OCR 不透明行快速路径与状态持续显示（PR-34）
- C2（未提交，10 个文件含新文件 pipe.rs）：PdfHost 5s 空闲 EmptyWorkingSet（PR-18）、OfficeHost 重叠管道唤醒 + 单次会话配置 + OFH2 SHA-256 免重复解压 + 并发预启动（PR-19）

### Git Commits

| Hash | Message |
|------|---------|
| `b99cbad` | 正式版后 bug 诊断批：Quick Look 帧统计、测试防抖、scroll-bench hook 与 Office 耗时采样 |

### Testing

- [OK] tools/check.ps1 全量通过（0 警告）；tools/build-dev.ps1 通过；D:/codex/m6-bench-c 全项 Release 基准与冷启动复核通过；D:/codex/m6-manual-a 演示包及第 19-22 项已更新

### Status

[OK] **Completed**

### Next Steps

- 请用户确认提交批次 C（27 个 crate 文件）；待 14:24 Codex 额度恢复后继续执行批次 E（PR-16/35）与批次 D（PR-1/2/3 WASAPI）


## Session 43: M6 post-release Batch E (panel reader & live OCR parity)
<!-- trellis-session: v=2 fp=1605a7e92408f370 -->

**Date**: 2026-11-30
**Task**: M6 post-release Batch E (panel reader & live OCR parity)
**Branch**: `rewrite/v2`

### Summary

Implemented and verified Batch E (PR-16 side-panel PDF/Office reader parity + PR-35 side-panel scanned PDF & image live OCR + notice) via Codex work account; tools/check.ps1 green.

### Git Commits

(No commits - planning session)

### Status

[OK] **Completed**


## Session 44: M6 post-release Batch D (WASAPI + MF Source Reader) & full task completion
<!-- trellis-session: v=2 fp=43aac502d78b3b6c -->

**Date**: 2026-11-30
**Task**: M6 post-release Batch D (WASAPI + MF Source Reader) & full task completion
**Branch**: `rewrite/v2`

### Summary

Implemented and verified final Batch D (PR-1, PR-2, PR-3: WASAPI shared-mode audio + IMFSourceReader replacing IMFMediaEngine) via Codex work account; all PR-1..45 items in 11-26-m6-post-release-bugs verified green (tools/check.ps1 exit 0, 0 warnings); awaiting user approval to commit Batches C, E, and D.

### Git Commits

(No commits - planning session)

### Status

[OK] **Completed**


## Session 45: Commit M6 post-release Batches C, E, and D
<!-- trellis-session: v=2 fp=3844f53f0294d21c -->

**Date**: 2026-11-30
**Task**: Commit M6 post-release Batches C, E, and D
**Branch**: `rewrite/v2`

### Summary

Committed verified Batches C, E, and D on rewrite/v2 per user approval; all PR-1..45 post-release items complete.

### Git Commits

| Hash | Message |
|------|---------|
| `c74ec11` | 正式版后 bug 批次 C：长文件名压缩包、Quick Look 秒开秒关、PDF/Office 宿主提速与高倍马赛克优化 |
| `913e840` | 正式版后 bug 批次 E：预览面板 PDF/Office 缩略图、页码输入、选区复制与扫描件/图片实时 OCR |
| `4779175` | 正式版后 bug 批次 D：自研共享模式 WASAPI 音频渲染器与 IMFSourceReader 媒体引擎 |

### Status

[OK] **Completed**


## Session 46: M6 收尾（任务关闭）
<!-- trellis-session: v=2 fp=b46affb6fcead58b -->

**Date**: 2026-11-30
**Task**: M6 收尾（任务关闭）
**Branch**: `rewrite/v2`

### Summary

用户：M6 现在收尾。M6.10 已提交 969f0e7（用户手动验收通过）；正式版后 PR-1..45 已由 Antigravity/Codex 与 M6.10 子会话全部修完并提交（bdc03d9..4779175），该任务 completed。核对了 Antigravity 的 Trellis 更新与 git 一致。补写规范：启动规则（不加首帧外的静态导入、opt-level s、加依赖就复测冷启动）、M6 性能事件、M6 测试钩子、不可信子进程模式、播放器与 Quick Look 预热线程。11-27 的暂存已由用户安装，之后开发规划又被修改，旧暂存作废；新两文件补丁放在 D:/codex/m6final-staging。M6 任务关闭。

### Main Changes

- .trellis/spec/rust/{threading,logging-and-perf,testing-and-verification,error-handling}.md, M6 prd/handoff/task.json, post-release task files (Antigravity)

### Git Commits

(No commits - planning session)

### Testing

- [OK] 无新测试（收尾文档）

### Status

[OK] **Completed**

### Next Steps

- 用户批准提交收尾文件；运行 install-m6final.ps1；M7


## Session 47: M7.1 快捷键体系（命令注册表、绑定持久化、帮助浮层）
<!-- trellis-session: v=2 fp=017d6188b72861f1 -->

**Date**: 2026-11-30
**Task**: M7.1 快捷键体系（命令注册表、绑定持久化、帮助浮层）
**Branch**: `rewrite/v2`

### Summary

M7 hub: M7.1 accepted on the child's notes; uncommitted, waiting for the user's commit approval.

### Main Changes

- Command registry (110 span.* ids), KeyBindingsJson merge/release rules, one global dispatch path, text-box protection, scan-code fallback, conflict/recorder pure logic, settings-toggle commands, help overlay (Shift+/, F1, sidebar button)
- Spec windows-and-workspaces.md: Commands and shortcuts section, WM_APP+69

### Git Commits

(No commits - planning session)

### Testing

- [OK] check.ps1 green 941/0/7, 0 warnings; smoke seeded bindings; cold start 148.0 vs 145.9 ms; overlay 7.9 ms; user manual check passed

### Status

[OK] **Completed**

### Next Steps

- Commit M7.1 after approval; write m7.2-brief.md (search syntax + matcher core, crate oriel-search)


## Session 48: M7.2 搜索语法与匹配核心（新 crate oriel-search）
<!-- trellis-session: v=2 fp=bf4cb8da6a2ad8b3 -->

**Date**: 2026-12-01
**Task**: M7.2 搜索语法与匹配核心（新 crate oriel-search）
**Branch**: `rewrite/v2`

### Summary

M7 hub: M7.2 accepted on the child's notes; uncommitted, waiting for the user's commit approval.

### Main Changes

- New pure crate oriel-search: tokenizer/parser, kind/size/date/ext filters, 09 §1.7 tolerant matcher (NFKC via unicode-normalization =0.1.26), one never-exponential wildcard engine
- Spec crate-boundaries.md: oriel-search row and dependency line

### Git Commits

(No commits - planning session)

### Testing

- [OK] check.ps1 green 956/0/7, 0 warnings; legacy parser tests + §1.7 table ported; micro parse 2.3 us, 1.5-2.1 M names/s

### Status

[OK] **Completed**

### Next Steps

- Commit M7.2 after approval; M7.3 matching/ranking layer (pinyin source to choose)


## Session 49: M7.3 匹配与排序层（拼音、缩写、路径关键词、排序、增量筛选）
<!-- trellis-session: v=2 fp=9332b23a5b20161a -->

**Date**: 2026-12-01
**Task**: M7.3 匹配与排序层（拼音、缩写、路径关键词、排序、增量筛选）
**Branch**: `rewrite/v2`

### Summary

M7 hub: M7.3 accepted on the child's notes; uncommitted, waiting for the user's commit approval.

### Main Changes

- oriel-search: Corpus of distinct names, Session with refine-on-append and streaming watermarks, pinyin (pinyin =0.11.0 MIT), acronyms, path keywords, ranking + top-K, Picks

### Git Commits

(No commits - planning session)

### Testing

- [OK] keystroke 100k 5-19 ms (budget 30), 1M 54-135 ms; 969 tests pass, 1 pre-existing thumbs flake (PR-M7-1)

### Status

[OK] **Completed**

### Next Steps

- Commit M7.3 after approval; M7.4 search box + recursive streaming search


## Session 50: M7.4 搜索框与递归流式搜索
<!-- trellis-session: v=2 fp=133d701a2eee2b88 -->

**Date**: 2026-12-01
**Task**: M7.4 搜索框与递归流式搜索
**Branch**: `rewrite/v2`

### Summary

M7 hub: M7.4 (committed f854b03 by its child) accepted on the notes; Trellis/spec synced; decision 5 asked.

### Main Changes

- Search box as-you-type, parallel walker oriel-fs::search, per-window search owner, results view with Location column, open rules, picks/frecency
- Spec: crate-boundaries (oriel-fs/oriel-ui -> oriel-search), windows-and-workspaces (WM_APP+70, EDIT 104, timer 35)

### Git Commits

| Hash | Message |
|------|---------|
| `f854b03` | M7.4 搜索框与递归流式搜索：输入即搜索、并行遍历与每窗口搜索线程、结果视图与位置列、打开所在文件夹、上次选中优先 |

### Testing

- [OK] check 984 green; first results 13-50 ms; keystroke 100k ~29 ms median (PR-M7-2); held-down p99 2.9 ms; user manual check passed

### Status

[OK] **Completed**

### Next Steps

- Decision 5 (index) with the user; M7.5 favorites


## Session 51: [Antigravity] M7.5 收藏夹（侧边栏与主页 Windows 快速访问）
<!-- trellis-session: v=2 fp=d98fbc340a2c38ac -->

**Date**: 2026-12-01
**Task**: [Antigravity] M7.5 收藏夹（侧边栏与主页 Windows 快速访问）
**Branch**: `rewrite/v2`

### Summary

M7 hub (Antigravity) dispatched child M7.5 (1eaa4296); Codex 2 rounds (gpt-6.2-astra high default, Work) implemented M7.5 deliverables 1-7; child verified check.ps1 green (0 warnings), build-dev, quick_access desktop test (5.23 s, 0 leftover pins), GUI smoke (01..10.png) and budgets, and prepared m7.5-notes.md + D:\codex\m7-manual75. Hub accepted and synced specs/Trellis.

### Main Changes

- oriel-core: favorites.rs, identity.rs (favorites-snapshot.json), paths.rs, settings.rs
- oriel-shell: quick_access.rs, quick_access_native.rs (shared STA worker + pin/unpin + custom icons), home/native.rs unified, tests/quick_access.rs
- oriel-ui: window/favorites.rs (WM_APP+71), sidebar flat/tree (#16 hidden rule) + OLE DROPEFFECT_LINK drop + reorder, context menus, Home 120x80 cards, Dev hooks
- Trellis/spec: identity-and-data.md, windows-and-workspaces.md, prd.md, handoff.md, task.json, m7.5-notes.md

### Git Commits

(No commits - planning session)

### Testing

- [OK] tools/check.ps1 green (0 warnings; oriel-core 27/27, oriel-ui 330/0/2); build-dev.ps1 OK (4,983,808 B)
- [OK] cargo test -p oriel-shell --test quick_access -- --ignored --nocapture pass (5.23 s, 0 leftover pins)
- [OK] Desktop smoke (D:\codex\m7-smoke75, 01..10.png): first-frame zero I/O, snapshot painted 36-38 ms (<=50), WM_FAVORITES 13.1-15.9 ms (<=16), close in flight 83 ms (<=200)

### Status

[OK] **Completed**

### Next Steps

- User runs D:\codex\m7-manual75\demo.cmd manual check and authorizes commit; then proceed to M7.6 or M7.9


## Session 52: [Antigravity] M7.6 颜色标签与文件夹标签
<!-- trellis-session: v=2 fp=867610c3a4c25fc2 -->

**Date**: 2026-12-01
**Task**: [Antigravity] M7.6 颜色标签与文件夹标签
**Branch**: `rewrite/v2`

### Summary

Committed M7.5 (3f2989e, 44 files) per user approval; drafted m7.6-brief.md and dispatched child M7.6 (931445dd). Codex Round 1 (gpt-6.2-astra high default, Work, exit 0) implemented Deliverables 1-8 across 34 files; child verified check.ps1 green (1015/0/10, 0 warnings), build-dev OK, desktop smoke (01..06.png) and budgets, and created m7.6-notes.md + D:\codex\m7-manual76. Hub accepted and synced specs/Trellis.

### Main Changes

- oriel-core: tags.rs (FolderTagColor, strict folder-tags.json v1, corrupt read-only safe mode, desktop.ini fallback, None shadow, move_paths), identity.rs, lib.rs, paths.rs, settings.rs (FolderTagsEnabled, ColorLabelsExpanded)
- oriel-ui: window/tags.rs (WM_APP+72 singleton service + broadcast), sidebar 8 dots + ColorLabels section (favorites -> color_labels -> drives), folder/file context submenus (#17), Details ColorTag lazy lookup, labels://<Color> view with Location column (#19), M4 move/rename follow, tags:* Dev hooks
- Trellis/spec: identity-and-data.md, windows-and-workspaces.md, m7.6-brief.md, m7.6-notes.md, handoff.md, task.json

### Git Commits

(No commits - planning session)

### Testing

- [OK] tools/check.ps1 green (1015 passed / 0 failed / 10 ignored, 0 warnings); build-dev.ps1 OK (5,096,960 B)
- [OK] Desktop smoke (D:\codex\m7-smoke76, 01..06.png): 0 tags_* before first_frame, tags_load 0 ms (<=15), tags_write 4-17 ms (<=20), tags_category 0 ms (<=100), close with pending write 6-41 ms (<=200)

### Status

[OK] **Completed**

### Next Steps

- User runs D:\codex\m7-manual76\demo.cmd manual check and authorizes commit; then proceed to M7.7 Shelf or M7.9 persistent index


## Session 53: [Antigravity] M7.7 Shelf 暂存架
<!-- trellis-session: v=2 fp=ba37beb1ceb74cb8 -->

**Date**: 2026-12-02
**Task**: [Antigravity] M7.7 Shelf 暂存架
**Branch**: `rewrite/v2`

### Summary

Preserved uncommitted M7.6 per user request ('继续7.7先，不用复制标签') and dispatched child M7.7 (ea06271d). Codex Round 1 (gpt-6.2-astra high default, Work, exit 0) implemented Deliverables 1-7; Round 2 hit 'Your workspace is out of credits' on work (invoke-codex exited 1 without switching to personal), so child applied 2 small fixes directly under same scope/checks. Child verified check.ps1 green (1025/0/10, 0 warnings), build-dev OK, smoke (01..10.png) and budgets, and created m7.7-notes.md + D:\codex\m7-manual77. Hub accepted and synced specs/Trellis.

### Main Changes

- oriel-core: shelf.rs (MAX_SHELF_ITEMS=50, validate_items, ShelfItemsJson serde, apply_move_results #20), lib.rs, perf.rs, settings.rs (ShelfEnabled, ShelfSaveEnabled, ShelfItemsJson, AnimationsEnabled)
- oriel-shell: clipboard.rs, dragdrop.rs (SHELF_SOURCE, drag_shelf, shelf_effect, Unicode fallback, DropHandler::source_formats)
- oriel-ui: strings/shelf.rs (#20 full zh/en), window/shelf.rs + input/paint/test_hook/tests (WM_APP+73/74, timers 36..=39, per-window state + session-owner persistence, AnimationsEnabled #20, OLE drop-in/drag-out, M4 Move/Copy integration, shelf:* Dev hooks)
- Trellis/spec: windows-and-workspaces.md, m7.7-brief.md, m7.7-notes.md, handoff.md, task.json

### Git Commits

(No commits - planning session)

### Testing

- [OK] tools/check.ps1 green (1025 passed / 0 failed / 10 ignored, 0 warnings); build-dev.ps1 OK (5,208,576 B)
- [OK] Desktop smoke (D:\codex\m7-smoke77, 01..10.png): 0 shelf_* before first_frame, shelf_restore 51-72 ms, anim max 2.207 ms (<=16), close while animating 143.01 ms (<=200)

### Status

[OK] **Completed**

### Next Steps

- User checks D:\codex\m7-manual77\demo.cmd, authorizes commit (M7.6 + M7.7), and chooses M7.8 command palette or M7.9 persistent index


## Session 54: [Antigravity] M7.7 Shelf 体验修复：动画开关键、移出即收与常驻切换按钮
<!-- trellis-session: v=2 fp=bfa3c50bcc52cdbf -->

**Date**: 2026-12-02
**Task**: [Antigravity] M7.7 Shelf 体验修复：动画开关键、移出即收与常驻切换按钮
**Branch**: `rewrite/v2`

### Summary

Per user manual feedback on M7.7, revived child M7.7 (ea06271d) to fix AnimationsEnabled toggle/key casing, make pointer-leave collapse immediate (0 ms instead of 500 ms), and add a header keep-open/auto-collapse toggle button persisted via ShelfAutoCollapse. Codex Round 3 hit work credits exhaustion (exited 1), so child applied fixes under same scope/checks; re-verified check.ps1 green (1027/0/10, 0 warnings), build-dev OK, smoke (01..12.png), and updated manual77 scripts.

### Main Changes

- oriel-core/settings.rs + views/miller.rs + window/shelf.rs: unified AnimationsEnabled lookup (fallback animationsEnabled), added KEY_SHELF_AUTO_COLLAPSE + AUTO_COLLAPSE broadcast, verified 0 ms snap when disabled
- window/shelf.rs + input/paint/test_hook/tests + strings/shelf.rs: removed 500 ms COLLAPSE delay (0 ms leave-to-collapse + 50 ms guard poll), added 28x28 Hit::AutoCollapse toggle button with highlighted keep-open state & zh/en tooltips
- D:\codex\m7-manual77: added toggle-setting.ps1 so toggle-*.cmd safely closes manual77 window, verifies write, and relaunches demo.cmd; updated 手动检查步骤.md
- Trellis/spec: windows-and-workspaces.md, m7.7-notes.md, handoff.md, task.json

### Git Commits

(No commits - planning session)

### Testing

- [OK] tools/check.ps1 green (1027 passed / 0 failed / 10 ignored, 0 warnings); build-dev.ps1 OK (5,212,672 B)
- [OK] Desktop smoke (D:\codex\m7-smoke77, 01..12.png): AnimationsEnabled=false 0 anim frames; anim max 8.401 ms (<=16); 0 ms leave collapse; keep-open button highlighted & persisted; close 189.68 ms (<=200)

### Status

[OK] **Completed**

### Next Steps

- User re-checks D:\codex\m7-manual77\demo.cmd, authorizes commit (M7.6 + M7.7), and decides M7.8 or M7.9 next


## Session 55: [Antigravity] M7.8 命令面板 (Ctrl+K)
<!-- trellis-session: v=2 fp=cc1fe6a16334b1d8 -->

**Date**: 2026-12-02
**Task**: [Antigravity] M7.8 命令面板 (Ctrl+K)
**Branch**: `rewrite/v2`

### Summary

Committed M7.6 + M7.7 (21344e6, 69 files) per user approval; drafted m7.8-brief.md and dispatched child M7.8 (32ac2791). Codex invoke-codex.ps1 failed exit 1 ('Your workspace is out of credits' on work), so child implemented Deliverables 1-6 directly under fallback rule across 22 files; verified check.ps1 green (0 warnings), build-dev OK, desktop smoke (01..11.png, <=16 ms budgets), and created m7.8-notes.md + D:\codex\m7-manual78. Hub accepted and synced specs/Trellis.

### Main Changes

- oriel-core/settings.rs: KEY_RECENT_COMMAND_IDS (RecentCommandIds), decode/record/push/save (max 8, dedup)
- oriel-ui: command/palette.rs (dynamic catalog, Hangul initials + oriel-search pinyin/acronym/tolerant + #21 scoring, 60/80 caps, §7.3 availability), strings/palette.rs (#21 zh/en), window/palette.rs (WM_APP+75, EDIT 108, #40000000 modal overlay, 560 DIP card, focus return, palette:* hooks)
- oriel-ui integration: command/registry.rs, help.rs, host.rs, session.rs (WINDOW_PREFS_SKIP), shortcuts.rs, window.rs, render.rs, edit.rs
- Trellis/spec: windows-and-workspaces.md, m7.8-brief.md, m7.8-notes.md, handoff.md, task.json

### Git Commits

(No commits - planning session)

### Testing

- [OK] tools/check.ps1 green (0 warnings; oriel-core 38, oriel-ui lib 348/0/2); build-dev.ps1 OK (5,289,984 B)
- [OK] Desktop smoke (D:\codex\m7-smoke78, 01..11.png): 0 palette_* before first_frame, palette_open 4.087-7.777 ms (<=16), palette_query 3.201-7.646 ms (<=16), close_requested->shutdown_done 161.77 ms (<=200)

### Status

[OK] **Completed**

### Next Steps

- User checks D:\codex\m7-manual78\demo.cmd, authorizes M7.8 commit, and proceeds to M7.9 persistent index


## Session 56: [Antigravity] M7.9 持久名称索引、USN 追赶与内容搜索
<!-- trellis-session: v=2 fp=b251738862d4c63d -->

**Date**: 2026-12-02
**Task**: [Antigravity] M7.9 持久名称索引、USN 追赶与内容搜索
**Branch**: `rewrite/v2`

### Summary

由 M7 主区派发子会话 M7.9 持久索引（5aa58780），全部 27 个源码/测试文件经 Codex（gpt-6.2-astra high default）编写，零新增第三方 crate 与静态 DLL 导入；完成桌面 check.ps1（71 测试集 1,051/0/11，0 warnings）、成对冷启动、100k 索引与离线 USN 追赶冒烟验证，主区按笔记验收并同步 Trellis 与 Rust 规范。

### Main Changes

- 新增 crates/oriel-fs/src/index/*：ORIX v1 二进制持久化、列式去重存储、惰性目录墓碑 (>25% 压缩)、FSCTL_READ_UNPRIVILEGED_USN_JOURNAL 启动追赶、HDD 寻道检测与 30s 空闲门控、4-8 低优先级扫描、1s 递归监听防抖及 <1ms shutdown 不 join
- 新增 crates/oriel-shell/src/wsearch.rs：严格懒加载 COM SystemIndex 查询与 4 MiB 可取消 UTF-8 纯文本内容扫描平滑降级
- 扩展 crates/oriel-search（content: 过滤语义）、crates/oriel-core（name-index.bin 标识与 ORIEL_INDEX_ROOTS/索引设置）与 crates/oriel-ui（首帧后启动索引、流式检索接入 index/walk/wsearch/content_fallback 与 index:* Dev hooks）
- 同步 .trellis/spec/rust/{identity-and-data,windows-and-workspaces,logging-and-perf}.md 与任务 handoff/task.json；产出 D:/codex/m7-manual79 人工检查包

### Git Commits

(No commits - planning session)

### Testing

- [OK] [OK] tools/check.ps1（二次桌面全绿）：71 测试集 1,051 passed / 0 failed / 11 ignored，0 warnings（首次因并行全盘扫描导致 single_instance 在 20s 超时，单跑 3/3 1.69s 通过）
- [OK] [OK] real_ntfs_offline_catchup（0.03s）与 tools/build-dev.ps1（5,443,584 B，+150 KiB）；dumpbin /imports 静态 27 / 延迟 9（新增 0 DLL）
- [OK] [OK] 15 轮成对冷启动（main_entered 36.639 ms，first_frame 106.761 ms，Δ +2.314 ms，首帧前 0 索引事件）
- [OK] [OK] D:/codex/m7-smoke79（100k 首结果 16.46 ms、按键 18.04 ms、USN 0.53 ms fallback=false、content: 6 ms fallback、损坏重建、扫描中退出 144.47 ms）

### Status

[OK] **Completed**

### Next Steps

- 等待用户按 D:/codex/m7-manual79/手动检查步骤.md 完成人工检查并授权提交 M7.9
- 提交 M7.9 后进入最终收官步骤 M7.10（全量验收、基线对比与 90 号清单结算）


## Session 57: M7.10 M7 总验收
<!-- trellis-session: v=2 fp=8b8cb7a60db518a4 -->

**Date**: 2026-12-02
**Task**: M7.10 M7 总验收
**Branch**: `rewrite/v2`

### Summary

M7 hub: M7.10 acceptance accepted on the child's notes; waiting for the user's manual check and decisions (PR-M7-7, staging row, commit).

### Main Changes

- m7.10-notes.md, m7-checklist.md (09: 68/2/2 of 72), staging D:/codex/m7close-staging prepared
- prd: PR-M7-4 closed, PR-M7-5..8 added, Acceptance ticked

### Git Commits

(No commits - planning session)

### Testing

- [OK] check runs 8+9 green; paired perf vs 40a54c2 all budgets met at the median; content: via Windows Search never used (PR-M7-7)

### Status

[OK] **Completed**

### Next Steps

- User manual check D:/codex/m7-manual710; decide PR-M7-7; run staging; hub writes spec follow-ups and closes M7


## Session 58: M7 收尾：任务关闭
<!-- trellis-session: v=2 fp=c744ddaa753eaa0e -->

**Date**: 2026-12-03
**Task**: M7 收尾：任务关闭
**Branch**: `rewrite/v2`

### Summary

M7 hub: user ran the M7.10 manual package and the dev-plan staging; M7 task marked completed.

### Main Changes

- task.json status completed (2026-12-03); handoff Current State = M7 CLOSED

### Git Commits

(No commits - planning session)

### Testing

- [OK] Read-only check: development-plan shows M7 done, M8 可以开工; after-main rows 8-12 added

### Status

[OK] **Completed**

### Next Steps

- Optional: follow-up staging to update the dev-plan M7 row for 3d77c04 (PR-M7-6/7/8 fixed); next milestone M8


## Session 59: M8 主区规划：压缩包与外部集成
<!-- trellis-session: v=2 fp=54eca4037f1bb4b0 -->

**Date**: 2026-12-03
**Task**: M8 主区规划：压缩包与外部集成
**Branch**: `rewrite/v2`

### Summary

Created task 12-03-m8-archives-integrations; prd.md (budgets, 12 decisions, ids, 11 steps / 3 tracks), m8-rules.md, all briefs m8.1-m8.11 (user: write all at once, Antigravity runs part). Waiting for decisions and go.

### Git Commits

(No commits - planning session)

### Status

[OK] **Completed**

### Next Steps

- User answers prd decisions 1-12 and says 开始; then M8.1 child session.


## Session 60: M8.2 ZIP reading and browsing
<!-- trellis-session: v=2 fp=39e2256135e40861 -->

**Date**: 2026-12-03
**Task**: M8.2 ZIP reading and browsing
**Branch**: `rewrite/v2`

### Summary

Implemented M8.2 (oriel-archive, oriel-preview migration, ZipLegacyCodePage, oriel-fs::archive, 4-view UI/preview/search integration), verified check.ps1, cold-start, ZIP perf, GUI smoke, and staged D:\codex\m8-manual2 (uncommitted)

### Main Changes

- Added crates/oriel-archive and migrated oriel-preview archive/ooxml ZIP reading onto it
- Added ZipLegacyCodePage setting, oriel-fs::archive lazy ArchiveProvider/LRU cache/NLS ACP decoder/dynamic time lookup
- Wired 4-view ZIP browsing, Miller+preview summary, RO gating, M8.3 placeholder toasts, live codepage refresh (WM_APP+77), and archive search

### Git Commits

(No commits - planning session)

### Testing

- [OK] tools\check.ps1 (desktop): suites=73 passed=1076 failed=0 ignored=11, 0 warnings; PE imports 36/36 unchanged
- [OK] Paired cold-start vs e201614: 110.251 -> 111.862 ms, 0 pre-first-frame archive events; 10k 84.033 ms, 100k 87.002 ms, cached nav 2.264 ms
- [OK] 4-run desktop GUI smoke + PrintWindow shots + manual package D:\codex\m8-manual2: exit 0, bad=0

### Status

[OK] **Completed**

### Next Steps

- User manual check in D:\codex\m8-manual2 and explicit commit authorization before M8.3
