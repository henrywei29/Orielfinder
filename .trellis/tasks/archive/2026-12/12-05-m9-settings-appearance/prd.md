# M9 — Settings, appearance, localisation, accessibility

> Planning written by the Claude M9 hub on 2026-12-05 (outline only; no product code). The user's words: "M8都做完了，
> gpt也解决了，现在做M9的所有大纲，我让gpt做". **GPT runs M9** (in the user's own Codex) from `gpt-handoff.md`.
> Binding rules for every step: `m9-rules.md`. Step briefs: `m9.1-brief.md` … `m9.17-brief.md`.

## Goal

On top of M8 (HEAD `e32e6a1`, code = `1fc6bab`; cold start median ≈ 130.5 ms warm, keyboard ≈ 176 ms, first-frame
WS ≈ 29.8 MiB, Dev exe 8,899,584 B, 27 static DLLs): everything of spec chapters **11** (settings & data, 42 checklist
items) and **12** (visual system & animation, 31 items), plus every item earlier milestones moved to M9 (list below).

Done when (dev plan §3 M9): **10 languages complete; usable in high contrast; Narrator reads file names and selection
state; checklists 11 and 12 fully ticked** (✅ / ◐ with reason / n/a with reason, each owned by a step or a later
milestone), budgets below met, user manual check §4.3 M9 + §4.4 regression baseline passed.

## Sources of truth

- `docs/development-plan.md` §3 M9 (incl. "从前面阶段转来的"), §1.4 (Narrator row), §2 (D2, D3, D5), §4.1 (UIA test
  layer "M9 起"), §4.2, §4.3 M9 manual list, §4.4.
- `docs/spec/11-settings-data.md` (whole chapter; A / B / C setting tables, backup format, localisation, fonts, icon
  packs, themes, accent, density / scale, product icon, onboarding, logs / crash, startup, Dev uninstall, 本章功能清单 42,
  已知 bug 19), `docs/spec/12-visual-animation.md` (tokens, materials, caption buttons, component state matrix,
  animation table A1–A21, theme switch flow, 本章功能清单 31, 已知 bug 13), `docs/spec/04-views-icon-home-special.md`
  §设置视图外壳 / §引导窗口 (8 settings-shell checklist items), `docs/spec/02-window-shell.md` §4.3–§4.7, §5.3, §6.7,
  §7.2–§7.3, §9 (the M5 navigation items, font scaling of chrome), `docs/spec/03-views-miller-details-list.md`
  (grouping, checkbox selection, density / zoom), `docs/spec/09-search-organize.md` §快捷键 (settings page of the
  shortcut editor), `docs/spec/90-checklist.md` §11 §12, `docs/spec/91-known-issues.md` §11 §12.
- `docs/rewrite-architecture.md` ADR-004 (UIA provider over the element tree), ADR-011 (settings + legacy migration),
  ADR-013 (logs / crash), ADR-017 (localisation, "all live?" open), ADR-018 (UIA-driven tests).
- `.trellis/spec/rust/` (all; especially `crate-boundaries.md`, `threading.md`, `windows-and-workspaces.md` id table,
  `identity-and-data.md` settings keys, `logging-and-perf.md` startup rule + budgets, `testing-and-verification.md`
  hooks / `ORIEL_INDEX_ROOTS`, `unsafe-and-com.md` COM rules).
- Earlier checklists naming M9: `.trellis/tasks/11-12-m3-views/m3-checklist.md`, `11-15-m4-file-ops/m4-checklist.md`,
  `11-17-m5-workspaces/m5-checklist.md`, `11-23-m6-preview/m6-checklist.md`, `11-30-m7-search-organize/m7-checklist.md`
  (section "Carried — M5 'unassigned' navigation items"), M8 `D:\codex\m8-acc\m8-checklist.md` (#25, #51–#53).
- Legacy reference (read-only, `legacy/v1/src/OrielFolder/OrielFolder/`): `Services/{SettingsService,
  ConfigurationBackupService,LocalizationService,LocalizationData,LocalizationPolish,IconService,ProductIconService,
  FolderIconService,StartupLaunchService,CrashReportingService,KeyBindingService}.cs`, `Helpers/{FontScaleService,
  AppFontCatalog,DebugLogger,PerfTrace,HoverShadow,CustomWindowFrame}.cs`, `Views/{SettingsWindow.cs,SettingsModeView.*,
  OnboardingWindow.*,Controls/CaptionButtons.*}`, `MainWindow.SettingsHandler.cs`, `App.xaml(.cs)`, `icons*.json`,
  `Assets/{Fonts,ProductIcons,Onboarding}/`.

## What exists today (facts found while planning — verify against the code, the code wins)

- **Settings store** `oriel-core::settings` (M1.4 / M5.3): one `settings.json`, versioned, unknown keys preserved,
  per-window snapshots merged on save (`save_merged` / `publish_merged`), atomic replace, written off the UI thread.
  Typed getters exist for a subset; keys are spread over modules (`settings.rs`, `view_mode.rs` …). **v2 key spelling
  differs from legacy for some keys**: v2 writes `showHiddenFiles`, `showFileExtensions`, `showThumbnails`, `density`,
  `iconFontScale`, `millerClickBehavior`, `autoFitColumnWidth`, `listColumnWidth`, `viewMode`, `iconSize`,
  `lastUsedFolderViewMode`, `detailsSortAscending`, `placement`; most M5–M8 keys use the legacy PascalCase names.
  There is **no** general "setting changed" broadcast; a few features re-read on their own.
- **Theme** `oriel-ui::theme` is a minimal **light-only** palette (13 constants) and ~205 hex colour literals sit in
  ~39 painter files. High contrast is only detected for the marquee and zebra rows. The preview / Quick Look viewers
  already follow light / dark (M6, `AppsUseLightTheme`, hook `theme:<light|dark>`). Mica only with the Dev `--mica`
  flag. Caption buttons are the frozen M1.2 painting path.
- **Strings** `oriel-ui::strings` (+ 11 sub-modules, ~1,740 lines): English + Simplified Chinese chosen once per window
  from `GetUserDefaultUILanguage`; `zh: bool` flags in ~22 files. No other language. Legacy has ~1,046 keys × 9
  languages + Polish (~952) in `LocalizationData.cs` / `LocalizationPolish.cs`.
- **UI Automation**: none (no `WM_GETOBJECT` handling, no providers). Native EDIT children (rename, address bar edit,
  search, filter) are accessible by themselves. Narrator reading list items is the open §1.4 row.
- **Commands** (M7.1 registry): 23 ids still `Command::Unavailable` waiting for M9: `span.window.settings`,
  `span.settings.toggle.{checkboxes,windowPosition,copilot}`, `span.settings.theme.{system,light,dark}`,
  `span.settings.language.{system,en,ko,ja,de,es,fr}`, `span.settings.iconPack.{remix,phosphor,tabler}`,
  `span.settings.open.{general,appearance,browsing,sidebar,tools,shortcuts,advanced}`.
- **Crash / logs** (M1.4): per-launch log + retention, panic hook / unhandled-exception filter writing a log line and a
  minidump to `<data>\dumps`. **No** clean-exit marker, **no** "last run crashed" notice, **no** UI-stall watchdog.
- **Autostart** (M5.9b): `oriel-core::autostart` HKCU `Run` with the Dev name; settings switch missing.
- **Default file manager** (M8.10): `oriel-shell::default_fm` service, Dev disabled, test root only; UI missing.
- Ids: highest `WM_APP + 86` (M8.10 `WM_LISTARY_PERF`); highest timer `44` (M8.9). Delay-loaded system DLLs are listed
  in `crates/oriel-app/build.rs` (`/DELAYLOAD:` lines).

### Items moved here by earlier milestones

| From | Item | Step |
|---|---|---|
| M3 | `DefaultViewMode` when leaving Home; checkbox selection mode (`ShowCheckboxes`); settings / log mode hides sidebar + preview (n/a: settings is its own window); settings window shell (8 items of 04 §设置视图外壳) | M9.7 / M9.7 / M9.6 / M9.6 |
| M4 | `UndoHistorySize` settings UI | M9.7 |
| M5 | system accent colour + hover / dim; language, icon pack, structural glyphs before the first window; SettingsWindow (same window pattern as main windows); live tray icon on `MinimizeToTray` change, product icon change; autostart switch + explanations; onboarding window; font scaling of tabs / toolbar / status bar, sidebar width 200 + 6L; sidebar bottom-bar settings button; `DefaultViewMode`, `Left/RightViewMode`; **7 navigation items** (history drop-down, address-bar recent / completion popup, address-bar commands, breadcrumb `›` drop-down, collapsed-segment rule + segment tooltips, main-bar copy-path button, List / Icon grouping) | M9.3 / M9.2+M9.5 / M9.6 / M9.7+M9.5 / M9.7 / M9.11 / M9.5 / M9.6 / M9.7 / M9.12 |
| M6 | `ShowFileHash` / `ShowHexPreview` settings UI; Quick Look Mica, custom themes, font sync; the other 8 languages of all preview strings (08 #18) | M9.9 / M9.4+M9.5 / M9.16 |
| M7 | settings pages: tag names (7 rows) + toggle + "查看分类"; shortcut recorder page (09 #5, #8); persistent index on / off / roots / excludes + hot restart of the index service; Shelf / favorites toggles; palette items for theme / language / icon pack / settings sections; the 23 `Command::Unavailable` ids above | M9.8 / M9.8 / M9.7 / M9.6+M9.7 / M9.2–M9.6 / per feature step |
| M8 | settings UI for `ZipLegacyCodePage` (6 options, 07 #25), Git toggle (disabled when Git missing), sidebar cloud / network toggles; default-FM switch + repair card + `.reg` export panel (10 #51–#53, Dev: disabled) | M9.7 / M9.9 / M9.6 / M9.9 |

### Not M9 (do not build)

Installer, release identity, signing, release Listary plugin, third-party notice file for the installer (M10 — M9.9
only shows the in-app open-source page from what exists); post-release bugs PR-M3…PR-M8 (stay in their tables unless the
user moves one); the dev plan's "正式版之后的方向" (downloader); dead legacy settings with no reader (`EnableWasdNavigation`,
`ShowDeveloperMenu`, `StartupBehavior`, `LastSessionPath` / `LastSessionViewMode`, `ListShowSize` / `ListShowDate`,
`ViewGroupBy`) → n/a; Store rating (`AppLaunchCount`, `RatingCompleted`, `FirstLaunchDate`) → n/a (no Store);
MSIX-only behaviour (LocalSettings container, `ApplicationData`, StartupTask, package removal) → the v2 equivalents
named in the briefs.

## Budgets (exit criteria; judged in M9.17 against `e32e6a1`, same settings, normal desktop)

| Metric | Target |
|---|---|
| Cold start → list (warm, median), first launch after boot, close → exit (`exit_released`), working set | **≤ 200 ms** warm median; **≤ 1 s** first launch after boot; close ≤ 200 ms, exit code 0; WS ≤ 150 MB. **Before the first frame only**: reading `settings.json` (already done), system dark / accent / high-contrast state (registry + `SystemParametersInfoW`, ≤ 1 ms total), the selected language table (static data, no file I/O) and — only if the user selected one — the bundled font file reference. No UIA, no onboarding, no font scan, no icon-pack load before the first frame; **no new static imports** (`dumpbin /imports`; `UIAutomationCore.dll`, `uxtheme.dll` additions, `comdlg32` etc. delay-loaded). Cold start re-measured in every step that adds a dependency or a large module (startup rule) |
| Theme / accent / high-contrast switch (setting or Windows change) | every open window (main, Quick Look, settings, onboarding) repainted with the new palette ≤ 100 ms after the change; no allocation per frame afterwards; nav / scroll budgets unchanged |
| Language switch | every open window re-texted (menus, tooltips, status bar, headers, settings, palette) ≤ 150 ms; **live, no restart** unless decision 5 says otherwise |
| Font family / scale / density change | all windows re-laid out ≤ 200 ms; dragging the scale / density slider keeps the UI thread ≤ 16 ms per step (live preview) |
| Settings window | first open (process already running) painted ≤ 150 ms; re-open / activate ≤ 50 ms; page switch ≤ 16 ms; any control change: UI thread ≤ 16 ms, file write off the UI thread; closing it never blocks a main window |
| Config backup | export ≤ 200 ms, import (validate + safety backup + apply + broadcast) ≤ 500 ms for a 1 MiB file, UI thread never blocked > 16 ms; a failed import leaves every setting and workspace unchanged |
| Onboarding | never delays the first frame of the main window (shown ≥ 1 idle frame after it); window painted ≤ 300 ms after it is requested; page transition frames ≤ 16 ms |
| Animations | each animation frame CPU p99 ≤ 4 ms (scroll budget); no timer / repaint while nothing animates (idle CPU unchanged); animations off (setting or Windows "show animations" off — decision 8) → final state at once |
| Navigation popups (M9.12) | history / breadcrumb drop-down painted ≤ 50 ms (sub-folder listing on a worker, cached; UNC / remote never touched on the UI thread); address-bar suggestions ≤ 50 ms after a keystroke for local paths |
| UI Automation | **zero cost while no UIA client listens** (nav warm p95 5 k / 25 k and scroll p99 per view unchanged with Narrator off, `UiaClientsAreListening` gates every event); with a client: focus / selection change → event ≤ 100 ms, provider calls never do I/O, 25 k-entry folder exposes only realised rows (+ `ItemContainer` / `VirtualizedItem`), WS + ≤ 10 MB; close → exit ≤ 200 ms with Narrator running |
| Window drag, scroll, nav, preview, search, archive, remote budgets | unchanged (§4.2, M6–M8 prd) |
| Exe size | recorded per step; translations + fonts are data, not code: fonts / icon packs ship as files next to the exe (not embedded), language tables compiled in (estimate < 1.5 MB) |

## Decisions for M9 (hub proposals 2026-12-05; 决定 1–7 原为 ⚠ 待答，2026-12-05 用户确认全部按默认，已定)

Defaults below apply when the user says "按默认". A step that needs an unanswered ⚠ decision asks the user first
(`gpt-handoff.md` → "停下来问").

**用户答复（2026-12-05）：决定 1–7 全部按本 PRD 默认。当前只授权 M9.1；每步完成并更新 Trellis 后停下，用户明确说“提交”才提交，不自动开始 M9.2。**

1. 已定（2026-12-05 用户确认：按默认） **Who runs M9 and how** (user: "我让gpt做"): proposal — GPT runs **all 17 steps sequentially in the one worktree**
   `D:\project\Orielfolder\oriel-v2` (`rewrite/v2`), writing the code itself (it is the Codex). After each step: user
   manual check → commit only on the user's explicit word → next step. Alternative: several steps back to back without
   committing in between (like M8's overnight mode: a patch snapshot per step under `D:\codex\m9-steps\`), the user
   checks and commits later.
2. 已定（2026-12-05 用户确认：按默认） **D2 legacy data import** (dev plan: "M9 前" open; ADR-011): proposal **B** — import the legacy "配置备份导出" JSON
   (`OrielFolder Configuration` / `SPAN Dev Configuration`, version 1) through the same importer as v2 backups,
   mapping legacy PascalCase keys to v2 keys (table in M9.1), workspaces merged; unsupported keys listed as "ignored" in
   the confirm dialog. Not imported: legacy `folder-tags.json`, `connections.json` / `credentials.dat`, action log,
   thumbnail cache, MSIX `settings.dat`. Alternatives: A no migration; C read the legacy MSIX package folder directly
   (`settings.dat` is a registry hive — fragile, needs the package path).
3. 已定（2026-12-05 用户确认：按默认） **Onboarding implementation**: proposal — **native D2D window** (6 pages as legacy, page transition + a reduced set
   of the CSS demo animations redrawn with D2D), no WebView2 (consistent with D4 "no WebView2"). Alternative: WebView2
   hosting the legacy HTML (runtime dependency, slow first open, copied assets).
4. 已定（2026-12-05 用户确认：按默认） **Bundled fonts** (spec 11 §字体: Inter 0.9 MB, Geist 0.2 MB, Noto Sans SC 17 MB, Pretendard 6.5 MB, all OFL):
   proposal — ship all four as files under `<exe dir>\fonts\` with their licence texts and a SHA256SUMS check, loaded
   **only when selected** (DirectWrite font set from file, lazily) → no cost for anyone who keeps the default.
   Alternative: ship only Inter + Geist (≈ 1 MB) and offer Noto Sans SC / Pretendard only when installed on the system.
5. 已定（2026-12-05 用户确认：按默认） **Live vs restart** (ADR-017 open): proposal — language **and** icon pack switch live in every window (own-drawn UI
   can re-text / re-glyph everything), so the legacy "需要重启" notices are dropped; only system-drawn surfaces keep the
   OS language (Shell context menus, common file dialogs, properties sheets) — the settings page says so in one line.
   Alternative: keep the legacy restart notices (language non-system, icon pack).
6. 已定（2026-12-05 用户确认：按默认） **Translations** for ko / ja / zh-Hant / de / es / fr / pt-BR / pl: proposal — reuse the legacy translation where
   the legacy key / English text matches, GPT translates the rest itself (no online translation service), all 10
   languages complete (fixes the legacy Polish gaps); a completeness test + a per-language report (from legacy / new);
   the user spot-checks zh-Hans / zh-Hant / en (and any language they read). Alternative: ship en + zh-Hans + zh-Hant
   only now, others fall back to English until reviewed.
7. 已定（2026-12-05 用户确认：按默认） **Native menus / scrollbars / common dialogs in dark themes**: Win32 menus (Shell context menu), standard
   scrollbars in native EDITs and the common file dialogs stay light unless the undocumented `uxtheme` ordinals
   (`SetPreferredAppMode` #135, `AllowDarkModeForWindow` #133, `FlushMenuThemes` #136) are used. Proposal — use them,
   guarded by a Windows build check and loaded dynamically (`GetProcAddress` by ordinal; failure → light, logged once),
   plus documented `DWMWA_USE_IMMERSIVE_DARK_MODE`. Alternative: documented APIs only (Shell menus stay light in dark
   themes).
8. **System animation / high-contrast following** (fixes 12 已知 bug "动画开关覆盖不全" and "系统深浅色/强调色运行时不监听"):
   default — Windows "显示动画" off (`SPI_GETCLIENTAREAANIMATION`) behaves like `AnimationsEnabled = false`; system
   dark / light, accent and high-contrast changes are followed live (`WM_SETTINGCHANGE` `ImmersiveColorSet`,
   `WM_SYSCOLORCHANGE`, `WM_THEMECHANGED`). Not ⚠ (behaviour fix), but the user may veto.
9. **Unified accent rules** (12 已知 bug): default — keep the spec values (system accent hover = RGB + 30, custom =
   HSL ± 0.10; path highlight α 0x60 system / 0x20 custom) so the checklist matches; unify only if the user asks.
10. **Mica** (spec: set but invisible under opaque chrome): default — keep the opaque "matte" look; Mica stays the Dev
    `--mica` switch; checklist item recorded ◐ with reason (no visible difference by design). Quick Look the same.
11. **Dev uninstall** (spec 11 §Dev 卸载, MSIX-specific): default — n/a for v2 (plain-installer plan D1; uninstall belongs
    to the M10 installer). The advanced page shows "打开数据文件夹" instead; nothing deletes data.
12. **Crash reporting** (D5 open, ADR-013): default — local only (no upload, no `EnableCrashReporting` UI, legacy Sentry
    n/a); M9.9 adds the clean-exit marker, a "上次异常退出" notice after the first frame on the next start (open logs /
    dumps folder), the UI-stall watchdog line (≥ 150 ms, after the first frame), and **does not** register WER
    `LocalDumps` (own minidumps already exist; avoids a system-registry write) → that checklist item n/a with reason.
13. **Key naming**: default — keep every key v2 already writes (existing Dev users' `settings.json` stays valid); new
    keys use the spec 11 PascalCase names; the M9.1 schema table lists `legacy_keys` aliases for import.
14. **Known issues fixed while porting** (default): 11 #1 (`ShowContextMenu` text says what it does: "显示应用右键菜单"),
    #2 / #3 (n/a with D5), #4 (dead settings not built), #5 (`PreviewShowFolderInfo` stays hidden — legacy), #6 (n/a),
    #7 (custom accent reset restores every token), #8 (system changes followed, decision 8), #9 (import applies live and
    broadcasts), #10 (import rollback covers workspaces), #12 (no legacy brand names in new files / hosts / log names),
    #13 (10 languages everywhere incl. onboarding), #14 (n/a — catalogue returns `Option`, fallback explicit), #16
    (icon packs carry their own structural glyph maps); 12: path-highlight alpha kept (decision 9), invalid colour keys
    n/a (typed tokens), DWM light border = light chrome `#FFFFFF`? — **kept as spec `#F1F0EE`** unless the user asks,
    ThemeShadow without Z → real shadows for Shelf / palette / Toast (blur 16–32, low opacity), animation switch covers
    all (decision 8), system changes followed (decision 8), `UnifiedButtonStyle` 150 ms fade really animates (M9.13).

## Ids (pre-allocated per step; a step that needs more takes the next number inside its own range and notes it in the owning module comment)

`WM_APP + 86` is the highest taken. M9: `+87` M9.1 settings changed (process hub fan-out), `+88` M9.3 palette changed
(system colour / theme / high contrast fan-out), `+89` M9.5 font set ready (bundled font loaded off-thread), `+90` M9.6
settings window control (open / section / owner across threads), `+91` M9.9 crash notice / logs, `+92` M9.10 backup
job done, `+93` M9.11 onboarding, `+94` M9.12 navigation popup data ready, `+95` M9.14 UIA (deferred event raise),
`+96` M9.13 feedback display-paced frame (`frame_pump`), `+97`–`+99` spare (ask the hub / note in handoff before taking one). Timers (taken ≤ 44): `45` M9.3 theme debounce,
`46`–`47` M9.6 (slider / scroll), `48` M9.8 (accent picker / key recorder), `49` M9.11 onboarding animation, `50`–`51`
M9.12 (drop-down / tooltip), `52`–`53` M9.13 animation clock, `54` M9.14. Native control ids (settings EDITs, dialogs):
`300`–`349` M9.6–M9.9, `350`–`359` M9.10, `360`–`369` M9.12.

## Steps (all sequential in one worktree; brief = `m9.N-brief.md` + `m9-rules.md`)

**M9.1 用户验收（2026-12-05）：用户确认“测试通过了，提交”；本步验收通过并授权本地提交。不推送，不开始 M9.2。**

| Step | Name | Scope (one line) | Depends on |
|---|---|---|---|
| M9.1 | 设置基础层 | typed settings schema (key / type / default / range / normalisation / effect / backup / legacy aliases), change broadcast to every window (`WM_APP + 87`), live-apply registry, corrupt-file handling, index-service hot restart | M8 |
| M9.2 | 本地化框架与语言切换 | key-based string catalogue for 10 languages (en + zh-Hans filled, others fallback until M9.16), language resolution, live switch in every window, `span.settings.language.*` | M9.1 |
| M9.3 | 主题令牌：浅/深/跟随系统/高对比 | `Palette` tokens per spec 12, every painter on tokens (no colour literals), system accent + live system changes, caption buttons + DWM colours, high-contrast palette, `span.settings.theme.*` | M9.1 |
| M9.4 | 自定义主题与强调色 | 8 custom palettes + caption palettes, custom accent override + HSL derivations, Quick Look / preview / PDF surround sync, component state matrix audit, dark native menus (decision 7), Mica (decision 10) | M9.3 |
| M9.5 | 字体、缩放、密度、图标包、产品图标 | font family (14 options, bundled fonts lazily, CJK fallback by language), `IconFontScale` 13–18 px with 7 derived sizes + chrome scaling, `Density` 0–12, `ListColumnWidth`, icon packs (system / remix / phosphor / tabler), product icon blue / classic | M9.2, M9.3 |
| M9.6 | 设置窗口外壳与控件库 | single-instance non-modal settings window on its own thread, 9 nav items / 3 groups, card pages, control library (toggle, combo, slider, radio cards, button, text box, info bar, link), keyboard + focus, sidebar page (first real page), `span.window.settings` / `span.settings.open.*`, sidebar settings button | M9.1–M9.3, M9.5 |
| M9.7 | 设置页：常规 / 浏览 / 工具 | every A-table row of those pages wired with its effect timing, incl. features not built yet (checkbox selection mode, `DefaultViewMode` 4 = follow last, startup paths with folder picker, live tray icon, autostart switch), index settings card + hot restart, `ZipLegacyCodePage`, `span.settings.toggle.*` | M9.6 |
| M9.8 | 设置页：外观 / 快捷键 | theme cards, custom accent panel + colour picker, density / scale / list width sliders, icon pack, product icon, font, animations, folder icons, folder tags toggle + 7 names + 查看分类; shortcut editor (categories with A12–A14, record / add / remove keys, reserved + conflict rules, reset one / all, save / discard) | M9.4, M9.5, M9.6 |
| M9.9 | 设置页：高级 / 关于 / 开源许可 + 日志与崩溃 | terminal, Git (disabled + text when missing), Hex, hash, isolated thumbnails, logs open / copy, default-FM card (Dev disabled, `.reg` panel), data folder; about (version, onboarding replay / disable); open-source page; clean-exit marker + "上次异常退出" notice + UI-stall watchdog | M9.6 |
| M9.10 | 配置备份与旧版导入 | export / import per spec 11 (whitelist from the schema, validation, before-import safety copy, rollback incl. workspaces, live apply + broadcast), legacy backup import (decision 2) | M9.1, M9.7 |
| M9.11 | 引导页 | first-run onboarding (decision 3): 6 pages, keyboard, theme pick live, default-FM toggle (Dev disabled), marks completed on open, replay / disable from About, 10 languages | M9.2, M9.3, M9.9 |
| M9.12 | 导航补全（M5 的 7 项） | history drop-down, address-bar recent / completion popup, address-bar commands, breadcrumb `›` drop-down, collapse rule + segment tooltips, main-bar copy-path button, List / Icon grouping | M9.2, M9.3 |
| M9.13 | 动画补全 | inventory A1–A21 vs v2, one time-based tween / spring clock (idle = no timer), missing animations (Miller A1–A4 check, Toast A5 / A6, home card shadow A11, button fade A15, tab lift A17), one switch for all decorative animations + Windows "show animations" | M9.3, M9.8 |
| M9.14 | UI Automation（一）：列表与窗格 | UIA provider framework (fragment root per HWND, COM threading, delay-loaded `UIAutomationCore.dll`, disconnect on destroy), panes + Miller / Details / List / Icons items with Name, SelectionItem, Selection, Grid / Table (Details), ScrollItem, ItemContainer / VirtualizedItem, focus + selection events gated by `UiaClientsAreListening`, UIA client test | M9.12 |
| M9.15 | UI Automation（二）+ 高对比度全检 | tabs, toolbar, sidebar, address bar / breadcrumb, status bar, preview panel, Quick Look, palette, help overlay, menus, toasts (`UiaRaiseNotificationEvent`), settings window controls (Toggle / Value / RangeValue / ExpandCollapse / Selection / Invoke), onboarding, dialogs; keyboard reachability; high-contrast pass of every surface; UIA-driven smoke script (dev plan §4.1 layer) | M9.14, M9.6–M9.11 |
| M9.16 | 翻译补全 | all 8 remaining languages for every key (decision 6), completeness / placeholder tests, long-text layout pass (German / Polish screenshots), per-language report | all string-adding steps |
| M9.17 | 总验收 | `check.ps1` ×2, paired perf vs `e32e6a1` (every budget row), `m9-checklist.md` (11 ×42, 12 ×31, moved items, known issues), §4.3 M9 manual list, §4.4 baseline, docs staging `D:\codex\m9close-staging\`, spec follow-ups, cleanup | all |

**Test economy (user rule 2026-11-25)**: inside M9 nothing already tested is re-tested; each step verifies only what it
changes (one green `check.ps1`; perf only for metrics the step can affect; cold start when it adds a dependency / large
module); every full re-run happens once in M9.17.

### Checklist ownership (who ticks what in M9.17)

- **11 设置窗口 (4)** → M9.6 (theme / font / scale of the window itself via M9.3–M9.5). **设置项 (5)** → A table: M9.6
  (sidebar), M9.7, M9.8, M9.9; restart notices → decision 5 (M9.2 / M9.5); autostart switch → M9.7; Git + default FM
  → M9.9. **持久化 (5)** → M9.1 (v2 equivalents of LocalSettings, change event, corrupt handling, legacy value
  normalisation; window placement is M5 — re-listed). **配置备份 (5)** → M9.10. **本地化 (3)** → M9.2 + M9.16.
  **外观 (10)** → M9.3 / M9.4 / M9.5 (+ folder custom icons M7.5, UI M9.8). **引导页 (3)** → M9.11. **日志/崩溃 (5)** →
  M9.9 (retention M1.4 re-listed; WER n/a decision 12). **Dev 卸载 (2)** → n/a (decision 11).
- **12 (31)**: tokens / system accent / chrome / radii / font sizes / two icon fonts / Mica / DWM → M9.3, M9.4, M9.5;
  hover shadow ×2 → M9.13; caption buttons + snap → M1 (recolour M9.3); row states / focus / zebra / Miller column /
  sidebar / tabs / buttons / address bar / panes / drop overlay → M9.4 audit (+ M9.13 for transitions); Miller
  animation, animation switch, Toast, Shelf (M7.7) → M9.13; settings shortcut collapse → M9.8; onboarding animations →
  M9.11; 8 custom palettes, theme-switch cache refresh + Quick Look sync, custom accent → M9.4.

## 正式版后 bug (post-release bugs)

User rule 2026-11-25: any bug or budget miss that does not touch the foundation / framework (threading, exit, render,
data model, crate boundaries, APIs other steps build on) is recorded here and fixed after release — not inside M9.
Optimisations of finished features → `docs/after-main-checklist.md` (via staging in M9.17); unbuilt ideas → the dev
plan's "未来方向" / "正式版之后的方向" (via staging). Optimisations that need foundation changes are asked first.

| # | Step | Item | Measured vs budget | Planned fix |
|---|---|---|---|---|
| PR-M9-1 | M9.1 验证（既有 M8 测试） | `archive::staging::tests::preview_policy_cache_reuse_and_eviction` 并发偶发失败；同进程 `archive::tests` 会切换全局 ZIP code page，预览 key 也包含该值，需补测试隔离。不是本步产品代码回归。 | 第 1 次完整运行通过；第 2 次 `RUST_TEST_THREADS=2` 路径复用断言失败；独立串行重试 1 passed / 0 failed | 后续测试维护串行保护全局编码页的夹具；本步不修改 M8 代码，不跳过用例，以串行全套复验 |
| PR-M9-2 | M9.1 验证（既有 M8 测试） | FTP `dropping_an_active_session_never_waits_for_a_completion_reply` 在 open_write handshake 的80ms夹具读取超时，未到drop断言；与设置/崩溃源码无依赖。 | 第4轮全检 Timeout；独立串行重试1 passed/0 failed（0.01s），最终串行全检通过 | 后续测试维护将握手超时与drop<200ms断言分开；本步不改M8源码、不放宽用例 |
| PR-M9-3 | M9.2 本地化审查（既有 M8 页面） | 已打开的远程属性对话框 Spec，以及网络浏览对话框已生成的搜索/数量/错误状态 String，切换语言后可能保留原文字；通用标题/字段已更新，缺口在页面保存的预格式化业务文案。 | 源码审查发现；本步未连接真实网络自动重现，无耗时数字；非广播/语言快照底层问题 | 正式版后保留状态事实/错误键，并在语言代号变化时重建页面文字；M9.2不扩大到页面修复 |
| PR-M9-4 | M9.5 图标绘制审查（新增回归） | 快速滚动、设备重建或首次批量显示缩略图时，已有 thumbnail/per-file bitmap 但尚未驻留 GPU 且本帧上传预算耗尽，会暂时没有占位图标，四视图均受影响。 | 静态调用链确认：`crates/oriel-ui/src/views/image.rs:90–92` 调 `draw_thumb_or_icon(..., thumb, custom, None)` 后直接返回；`oriel-render::Frame::bitmap*` 允许返回 false，因此丢失原有 Shell/generic/pack 后备。未执行该条件的自动 GPU 预算复现，无新增耗时数字；属非底层绘制问题。 | 正式版后先补上传等待的回归测试，保留缩略图/自定义位图优先，但在未实际绘制时继续后备路径；M9.5 不扩展修复。 |
| PR-M9-5 | M9.5 字体即时刷新审查（新增遗漏） | 窗口稳定停留在空目录、过滤为空或错误页后切换字体，提示文字可能保留旧 TextLayout，直到页面或几何状态改变；普通视图与 Miller panel 均可能受影响。 | 静态缓存审查确认：`window/appearance_assets.rs:462` 起只清行文字/视图缓存，未使 `Panel.shown` 失效；`pane/state.rs:61` 的缓存 key 没有字体代号，Miller column.panel 独立缓存亦未处理。未执行该特定桌面复现，无性能数字；非字体广播/加载底层问题。 | 正式版后先补稳定空态/错误页切字体测试，使普通和 Miller panel 缓存随字体变化失效或观察字体代号；M9.5 不扩展修复。 |
| PR-M9-6 | M9.5 图标语义核验（继承旧版数据） | 部分图标名称与所附字体实际图形不一致：Remix CSV 显示为列车/Wi-Fi，Tabler 分栏显示为 Pac-Man。 | 原有截图及 TTF cmap/post 元数据确认：`iconpack/glyphs.rs:62` 的 Remix table-fill=U+F1B2 实为 subway-wifi-fill；`iconpack.rs:91` 的 Tabler split_view=U+EEBC 实为 pacman。3 份 TTF 与 legacy 一致，82/89/100 项名称映射和结构常量逐项匹配旧版；属于旧数据缺陷，非本次 renderer 转换回归。 | 正式版后按字体实际码点/字形语义核对并修正名称映射，检查 CSV 和分栏等示例；保留资源许可证及旁置加载方式，M9.5 不扩展修复。 |
| PR-M9-7 | M9.6 控件库截图审查（新增） | 设置窗口文本框是托管原生 EDIT，使用 GDI 字体：只经 DirectWrite 加载的内置字体在 EDIT 内可能回退为系统字体；CJK 字距比 D2D 绘制文字略宽。 | PrintWindow 控件页截图（`D:/codex/m9-work96/shots/`）可见字距差；未测耗时影响；非窗口/线程/渲染底层问题。 | 正式版后为 EDIT 私有注册内置字体（`AddFontMemResourceEx`）或改自绘文本框，并对齐字距；M9.6 不扩展。 |
| PR-M9-8 | M9.6 控件库对比度审查（新增） | 危险按钮（红底白字）文字对比度低于 4.5:1，浅色与深色主题均如此。 | `contrast_ratio()` 计算与截图确认 < 4.5:1；非底层问题。 | 正式版后调整危险按钮令牌（加深底色或改文字色）使对比度 ≥ 4.5:1，并补令牌测试；M9.6 不扩展。 |
| PR-M9-9 | M9.6 控件展示页（Dev，新增） | 信息条获得键盘焦点时 tooltip 重复显示其说明文字。 | Dev 控件页人工/截图观察；仅 Dev 控件页可见，无性能影响。 | 正式版后信息条已显示完整说明时不再弹同文 tooltip；M9.6 不扩展。 |
| PR-M9-10 | M9.7 工具页索引列表审查（新增） | 索引根目录 / 排除路径列表在外部更新（状态通知刷新）的同时点“移除”，按行号从最新列表移除，可能删错项。 | 源码审查发现，未并发复现；无性能影响；非线程 / 数据模型底层问题。 | 正式版后按路径值（而非行号）移除，并补“刷新与移除交错”回归测试；M9.7 不扩展。 |
| PR-M9-11 | M9.7 工具页文件夹选择器（新增） | 工具页“添加文件夹…”的选择器失败时只写日志，错误信息条挂在常规页，工具页看不到。 | 源码审查确认信息条只在常规页渲染；未做选择器失败的桌面复现。 | 正式版后信息条按所在页显示（或挂到设置窗口顶层），并补失败路径测试；M9.7 不扩展。 |
| PR-M9-12 | M9.7 设置窗口性能（预算未达标） | 切回常规页耗时 13.8–32.0 ms，超过切页 ≤16 ms 预算：常规页是唯一带原生 EDIT（左右启动路径）的页，离开时销毁、回来重建（CreateWindow + GDI 字体）。浏览 / 工具页 ≤8.8 ms。 | `D:/codex/m9-work97/perf-m97.json` 5 轮 `settings_page` 事件；非线程 / 渲染底层问题。 | 正式版后离开页面时隐藏而非销毁 EDIT（或缓存 GDI 字体 / 窗口），复测切回 ≤16 ms；M9.7 不扩展。 |
| PR-M9-13 | M9.7 设置页截图审查（新增） | 英文或大字号下设置项说明文字只排一行，放不下时以省略号截断（如 ZIP 编码说明）。 | PrintWindow 截图（`D:/codex/m9-work97/shots/03-dracula-*`）可见；无性能影响。 | 正式版后说明文字允许换行、卡片高度随内容；与 M9.16 长文本排版统一处理。 |
| PR-M9-14 | M9.8 用户人工检查（穿模，M9.7 / M9.8 共有） | 设置窗口下拉框展开后，列表被原生 EDIT 盖住（“穿模”）：① 常规页“分割视图 · 右侧启动”下拉，下方禁用的路径框压在“恢复上次会话”一行上；② 外观页“字体”下拉向上展开，“灰色”标签名输入框连同占位文字“灰色”压在“Segoe UI Variable / Inter”两行上。原因：原生 EDIT 是子 HWND，永远在 D2D 绘制的下拉弹层之上。 | 用户截图（`D:/codex/m9-work98/user-shots/edit-over-combo-{general,appearance}.png`）；无性能影响；非线程 / 渲染底层问题。 | **用户 2026-12-08：M9 结束后一起修。** 下拉弹层打开期间隐藏（或裁掉）与弹层矩形相交的原生 EDIT，关闭后恢复；或把弹层做成独立的顶层弹出窗口。补“弹层与 EDIT 相交”的 UI 测试，覆盖常规页 2 个启动路径框和外观页 7 个标签名框。 |
| PR-M9-15 | M9.9 截图（M9.5 既有，非本步回归） | 英文界面下反斜杠显示成“₩”：默认字体的 CJK 回退链首位是 Malgun Gothic（`crates/oriel-core/src/fonts.rs:99`），回退映射覆盖整个 Unicode 范围，且文字格式 locale 为空串（`crates/oriel-render/src/text/assets.rs:134,154,236,291`）→ DirectWrite 把 U+005C 映射到 Malgun Gothic 的韩元字形。英文下地址栏编辑态、属性、提示等含反斜杠的文字可能同样受影响；拉丁字母是否也落到 Malgun 需一并核实。 | M9.9 第 2 轮截图 `D:/codex/m9-work99/shots-r2/0{2,3}-*-dracula-en.png`；Codex DirectWrite 探针：英文默认配置下 U+005C 字形取自 Malgun Gothic；M9.8 HEAD 已存在。M9.9 只把高级页 logs / dumps / data 三个路径标签改用局部 `Segoe UI / en-US` 格式（`oriel-render/src/text/settings_path.rs`）。无性能影响。 | 正式版后修（属 M9.5 字体底层，提前修需用户同意）：英文 / 非 CJK 语言的回退链不把韩文字体排第一，或给文字格式设正确 locale；补 U+005C 字形来源测试；修好后可撤掉 `settings_path.rs` 的局部格式。 |
| PR-M9-16 | M9.10 截图（新增） | 常规页“配置备份”状态行用末尾省略：路径较长时安全副本 / 导出文件名被截掉（完整路径只在悬停提示里）；英文下该行反斜杠同样显示为“₩”（PR-M9-15 又一处）。 | `D:/codex/m9-work910/shots/0{2,3}-card-*`；信息行渲染器只支持末尾省略；无性能影响。 | 正式版后改为中间省略（保留文件名）或允许换行；与 PR-M9-13 / M9.16 长文本排版一起处理。 |
| PR-M9-17 | M9.12 用户人工检查（既有，非本步回归） | Miller 列视图单击 ZIP 打开压缩包后，左边那一列（ZIP 所在文件夹）的文件夹 / 文件图标全部消失，2 s 后仍未恢复；继续点 `archive-root` 后上一列同样无图标。ZIP 本身可正常浏览（单击打开下一列、展开内部目录）。 | PostMessage 点击复现（`D:/codex/m9-work912/probe/click-a.png`、`click-c-root.png`）；同样操作在 M9.11 构建（`D:/codex/m9-manual11/app`，`ea9ad79`）截图 `clickm911-a.png` 同样无图标 → 既有问题；无性能数字；非底层问题。 | 正式版后查 Miller 列在当前位置变为 `archive://` 时本地列图标请求被跳过 / 作废的原因，补“进入压缩包后上一列仍有图标”的回归测试；M9.12 不扩展修复。 |
| PR-M9-18 | M9.13 `check.ps1` 第 1 次（既有，非本步回归；只在测试并行时出现，惯例的 `RUST_TEST_THREADS=1` 串行检查不受影响） | 集成测试 `crash_notice::watchdog_threshold_and_exit_marker` 并行运行时偶发失败（`crash_notice.rs:151` 期望 `ui_stall` 恰为 1，实际 2）：debug 构建首帧后的启动工作在同文件 6 个测试并行时会让 UI 线程卡 160–500 ms，被看门狗记成 `ui_stall`，与测试的 `stall:block:250` 计数冲突。单独跑 5/5 通过。 | `D:/codex/m9-work913/check-run{1,2}-watchdog.log`（M9.13 的两次 `check.ps1` 都只因此失败）；整文件反复跑（含交替 A/B 各 10 次，`watchdog-ab.txt`）：**M9.12 的测试二进制 + M9.12 debug 程序**（`build/m912-target/debug`）19 次失败 9 次，M9.13 18 次失败 8 次（含两次 check），同一行，失败率相同；失败运行的事件里 `stall_block` 之前已有 1–2 条 `ui_stall`（`build/m99-tests/*/events-*.jsonl`）→ 既有问题；无性能影响；非底层问题。 | 正式版后改测试：先等启动安静（没有新 `ui_stall` 后再计数），或只统计 `stall:block` 之后的 `ui_stall`；顺带看 debug 首帧后哪一步卡 UI 线程。 |
| PR-M9-19 | M9.13 `check.ps1` 第 6 遍（既有，非本步回归） | 集成测试 `appearance::fonts_scale_density_width_icons_and_product_switch_live_in_two_windows` 偶发失败。`appearance.rs:221` 在 Dev 进程**还在运行**时读 `settings.json`，得到 NotFound。原因：最后一步 `producticon:set:blue` 的保存还在进行，`settings::replace_file` 用 `ReplaceFileW`，替换过程中目标文件会短暂不存在（`ReplaceFileW` 不是原子的）。跑完后文件完好（212 B，含 logs / favorites-snapshot）。 | `D:/codex/m9-work913/check-run6-appearance.log`；现场 `build/m913-target/tmp/m95-33356-1796868336039193700-2/`；同环境单独重跑 3/3 通过；第 1–3 遍也都通过；M9.13 没有改设置写入。无性能影响。 | 正式版后：①测试改成等进程退出或等保存事件后再读；②评估跨进程读者（`--new-instance` / 第二实例启动时读设置）恰好碰上替换窗口时会被当成“无设置”（`Settings::load` 对 NotFound 返回默认值）——是否改用“写临时文件 + `MoveFileExW(REPLACE_EXISTING)`”，或读取时遇到 NotFound 短暂重试。 |
| PR-M9-20 | M9.13 `check.ps1` 第 7 遍（既有，非本步回归） | 集成测试 `nav_completion::dead_unc_queries_are_cache_only_and_state_keeps_answering_without_toast_storm` 偶发超时。测试只等 `first_frame` + `edit_ready` 就开始发钩子；第 7 遍里整串钩子在启动后 150–300 ms 内发完，`crumb:menu:0` 到达时面包屑还没排版（GPU 首帧在 544 ms 才到），`AddressBar::segment_menu` 返回 None，钩子什么也不做（`window/nav_completion.rs:608-620`），于是 25 s 等不到 `nav_popup`。第 3 遍（并行）里同一个测试失败在 `nav_completion.rs:458`（建议 >1 s），也是启动阶段时序问题。 | `D:/codex/m9-work913/check-run7-deadunc.log`；现场 `build/m99-tests/15084-1796868903518237100-2/nav-2.jsonl`；同环境交替 A/B：单测 M9.12 / M9.13 各 0/6 失败，整文件各 0/4 失败（`deadunc-ab.txt`）。M9.13 没有改地址栏 / 面包屑。无性能影响。 | 正式版后改测试：先等 `first_gpu_frame` 或面包屑布局就绪事件再发钩子；钩子在 `segment_menu` 为 None 时记一条事件，方便诊断，而不是静默返回。 |
| PR-M9-21 | M9.13 反馈轮 `run-check` 第 9、10 遍（偶发，与本步改动无关） | 集成测试 `settings_window::gallery_controls_are_keyboard_driven_and_never_write_settings` 在全量检查中两次失败，断言不同：一次是设置窗口 600 ms 的悬停提示计时器 5 s 内没触发，一次是 combo 按 Enter 后取值不对。 | `D:/codex/m9-work913/check-run9-scroll.log`、`check-run10-scroll.log`；单独 3/3、整文件 3/3、check 构建出的同一二进制直接跑 3/3、`cargo test --workspace` 一遍、第 11 遍 check 均通过；设置窗口在独立线程上，用 raw SetTimer，不经过 frame pump；无性能影响；非底层问题。 | 正式版后：测试改为等事件或状态，不按时间断言；顺带查设置窗口线程在机器负载高时是否会延迟处理 hook。 |
| PR-M9-22 | M9.13 人工检查反馈轮（用户：“好一些先这样吧，暂时定位稳定版后修改”） | 滚轮 / 触控板滚动已比之前顺（按 vblank 出帧、速度连续的 Hermite 曲线、动画期间输入不再饥饿），但用户对比 RustyFiles 仍觉得不够顺。 | 用户视频 `explorer_MBtVo2bMna.mp4`、`OrielFolderDev_Lko3MkICgK.mp4`；分析脚本与结果在 `D:/codex/m9-work913/video/`；滚轮记录 `wheel-log.csv`；最后一版 perf A 帧间隔 p50 5.17 ms（之前 4.45 ms，可能是负载影响）。 | 正式版后：①用新包再录视频 / 跑滚轮记录，量化剩余差距；②评估每格距离、曲线时长、惯性；③Present 改为 waitable swap chain / 降低一帧延迟；④查帧间隔 p50 上升的原因。 |
| PR-M9-23 | M9.14 `check.ps1` 第 1 遍（偶发，非本步回归） | 集成测试 `settings_appearance::custom_accent_drags_save_apply_everywhere_and_reset_keeps_the_last_colour` 在全量检查中 35 s 超时（等主题事件）。 | 单独 3/3、整文件 8/8 通过；日志 `D:/codex/m9-work914/check-run1-accent.log`、`rerun-accent*.log`。 | 正式版后：查等待条件是否依赖帧时序。 |
| PR-M9-24 | M9.14 `check.ps1` 第 2 遍（偶发，非本步回归） | 集成测试 `nav_completion::archive_index_supplies_crumbs_and_suggestions_without_local_directory_probes` 在全量检查中地址栏建议返回 0 行（应 2）。 | 整文件单独 3/3 通过；日志 `D:/codex/m9-work914/check-run2-navcompletion.log`、`rerun-nav.log`。 | 正式版后：与 PR-M9-20 同类（钩子早于状态就绪），一起修。 |
| PR-M9-25 | M9.15 `check.ps1` 第 2 遍（偶发，非本步回归） | 集成测试 `onboarding::reduced_motion_is_instant_and_dev_default_fm_is_disabled` 在全量检查中找不到 `onboarding_transition` 事件（`onboarding.rs:250` unwrap None）。 | 单独 3/3、整文件 3/3 通过；日志 `D:/codex/m9-work915/check2.log`、`onb-*.log`、`onbfile-*.log`；`--no-fail-fast` 补跑全绿。 | 正式版后：测试改为等 `onboarding_transition` 事件出现再断言，而不是在 `page` 返回后立即读事件。 |
| PR-M9-26 | M9.16 `check.ps1` 第 2 遍（偶发，非本步回归） | 集成测试 `appearance::fonts_scale_density_width_icons_and_product_switch_live_in_two_windows` 在全量检查中结尾读 `settings.json` 报 NotFound（`appearance.rs:221`）。 | 单独 3/3 通过；日志 `D:/codex/m9-work916/check2.log`、`appear-*.log`。 | 正式版后：测试等设置写盘事件（或轮询文件出现）后再读，而不是关窗后立即读。 |
| PR-M9-27 | M9.16 翻译补全 | 目录的数量词只有单数 / 复数两个键：波兰语 2–4 的形式错误（如 “2 elementów” 应为 “2 elementy”），将来的俄语等同样。 | 由 M9.16 译文审查确认；目前复数一律用复数属格。 | 正式版后：按 CLDR 复数类别（one / few / many / other）选键，目录格式加复数变体。 |
| ~~PR-M9-28~~ | M9.17 验收 → **M9.18 已修** | 首次自动引导打开 / 翻页过渡超预算。 | 普通桌面：修前 508–556 ms → 99–151 ms（预算 300）。证据 `m9.17-notes.md`「普通桌面复测」、`m9.18-notes.md`。 | 已修：引导请求不再排在首帧后工作之后；首次运行 GPU 初始化有界等待引导渲染器（≤150 ms）。 |
| ~~PR-M9-29~~ | M9.17 验收 → **M9.18 已修** | 设置窗口热激活与非“常规”页切换超预算。 | 热激活 83–95 → 1–4 ms（50）；开源 7–13、外观 ≤11.4、其余页 ≤9.9、常规页回访 ≤10.6 ms（16）；冷开 74–136 ms（150）。 | 已修：原生 EDIT 隐藏保留复用、几何 / 字体缓存、开源许可 EDIT 首帧后预建、热激活延后刷新。 |
| PR-M9-30 | M9.17 验收（观察） | 带自动引导的首次运行时 List 滚动 p99 略超。 | 沙箱 4.31 / 4.50 ms（预算 4）；普通桌面日常 p99 3.49（基线 2.73），初测条件未在普通桌面复测。 | 正式版后：在普通桌面按首次运行 + 自动引导条件复测，仍超再查。 |
| ~~PR-M9-31~~ | M9.17 验收 → **撤销** | 自动引导同场打开文本 Quick Look 首开 >150 ms。 | 普通桌面基线 155–232、M9 180–274 ms，两版都超，非 M9 回归。 | 不在 M9 处理（Quick Look 首开属 M6 范围）。 |
| ~~PR-M9-32~~ | M9.17 验收 → **撤销** | 已打开 ZIP 进入子目录再返回根 >16 ms。 | 普通桌面基线 13.4 / 19.0、M9 18.6 / 14.8 ms，同样波动。 | 不处理。 |
| PR-M9-33 | M9.17 验收 → **M9.18 部分修复** | 冷启动相对 M8 基线变慢。 | 对 `e32e6a1` 配对 6×10：键盘就绪 235.3 → 234.9 ms（已回到基线，原 +32）；首列表 156.9 → 171.9 ms 仍 +15：其中进入 main 之前 +8.9 ms 是杀毒软件按 exe 大小扫描（约 5.4 ms/MB；exe 8,899,584 → 10,771,456 B），main 之后 +3.9 ms。 | 正式版后：继续压 exe 体积（M9 新增的 UIA、设置窗口、引导、十语目录），剩余视为 M9 功能的已知代价。 |
| ~~PR-M9-34~~ | M9.17 验收 → **M9.18 已修**（用户批准改退出契约） | 有附属窗口时关闭 → 进程退出超 200 ms。 | 普通桌面：空闲 52–116、开过设置 116–130、开着引导 80–133、首次运行 87–123、两主窗 + 设置 + 引导 + QL 118–181、动画后 108–194 ms（9 次中 1 次 232，用户确认算通过）。 | 已修：退出跳过 OleUninitialize（先 flush 剪贴板）、显卡设备后台释放、数据全部落盘后 TerminateProcess、整个程序退出时设置 / 引导窗口先提交再隐藏不销毁（后两项 agy 编写）。同步：`MinimizeToTray` 改为默认开（用户 12-14）。 |
| ~~PR-M9-35~~ | M9.17 验收 → **M9.18 已修** | 多窗口主题 / 语言更新偶尔超预算。 | 五窗深色最慢 65 ms、其余主题 ≤58 ms、语言 ≤144 ms（预算 100 / 150）；修前 115–130 / 187 ms。 | 已修：主题先画后刷新、去掉重复刷新、不再清空位图缓存。 |

PR-M9-18（看门狗测试偶发）补充：M9.17 在普通桌面 `RUST_TEST_THREADS=1` 串行下也出现过一次（`crash_notice.rs:142`，计数 2 / 期望 1），不只限于并行。

Carried, still open, not M9 work: PR-M7-1 (`thumbs.rs` flake), PR-M7-2, PR-M7-3, PR-M8-1 … PR-M8-15 (see the M8 prd).

**Candidates for `docs/after-main-checklist.md`** (filled by the steps, staged in M9.17): (none yet).
**未来方向 candidates**: (none yet).

## Safety

See `m9-rules.md` (binding for every step). In short: one writer in the worktree; Dev only; no commit / push without
the user's explicit approval; never stage `crates/oriel-shell/tests/thumbs.rs` or M8's uncommitted Trellis files;
isolated `LOCALAPPDATA` + `ORIEL_INSTANCE_SCOPE` + `ORIEL_INDEX_ROOTS` for every automated launch; **never change
Windows settings** (theme, accent, high contrast, display language, animation switch, Narrator) from a script — use Dev
hooks that simulate them, the user does the real switches in the manual check; test data only under `D:\codex\m9-*` /
`build\`; main checkout read-only (docs via staging); `legacy/` read-only, never run `legacy/v1/start-dev.ps1`;
PrintWindow screenshots only, never move the mouse; Chinese reports.

## Acceptance

Status 2026-12-14: accepted by the user (M9.17 acceptance + M9.18 performance fixes). Evidence: `m9.17-notes.md`,
`m9-checklist.md`, `m9.17-manual-checks.md`, `m9.18-notes.md`, `m9.18-manual-checks.md`.

- [x] Budgets above (paired vs `e32e6a1`, same settings, normal desktop) — all met after M9.18 except PR-M9-33 (partial,
      +15 ms first list, mostly antivirus scan of the larger exe) and PR-M9-30 (observation).
- [x] `tools/check.ps1` green twice, 0 warnings — M9.17 check5 + check6 on the normal desktop (1,704 passed); M9.18
      final check 1,717 passed / 0 failed / 19 ignored / 0 warnings.
- [x] Manual §4.3 M9 (user): every setting applies immediately or at its documented time; 10 languages switched one by
      one; themes and accent colours; high contrast; Narrator reads list items and selection; backup export → import;
      import from the legacy backup; plus §4.4 regression baseline 1–10; M2–M8 behaviour unchanged.
      M9.17 manual list passed 2026-12-14; M9.18 manual list (8 items) passed 2026-12-14.
- [x] 11 ×42 and 12 ×31 recorded ✅ / ◐ / ⏭ / n/a in `m9-checklist.md` (+ items moved here by M3–M8, + known issues) —
      73 items: 56 ✅ / 14 ◐ / 0 ⏭ / 3 n/a.
- [x] Decisions 1–7 answered by the user; dev plan updated via the M9.17 staging (D2 recorded, ADR-017 answer) and the
      M9.18 staging (`development-plan.md`, spec 01, spec 11; user ran both 2026-12-14).
