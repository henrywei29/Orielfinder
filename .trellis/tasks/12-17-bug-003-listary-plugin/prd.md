# PRD — BUG-003: Listary 6 插件、安装器集成与设置「插件」页

## 1. 目标与背景
- **关联 Bug**：BUG-003（S2，PR-M10-8）——正式版 `OrielFolder.exe` 已响应 `OrielFolder.Listary.GetCurrentFolder.v1`，但安装包不带插件，且旧 `legacy/v1` 插件硬编码仅识别 `OrielFolderDev`。
- **用户新需求**（2026-12-17）：
  1. 做出支持正式版与 Dev 身份的 Listary 6 插件，先解决 BUG-003。
  2. 安装器安装时自动查找本机是否安装了 Listary 6；若检测到则询问用户是否安装插件；若安装则直接添加到 Listary 的插件目录（`FileAppPlugins`），并向用户展示剩余需要手动操作的教程（重启 Listary、在 Listary 设置中确认启用）。
  3. 如果用户选择不安装（或之后才安装 Listary），在 OrielFolder 设置左侧导航新增独立「插件」页面，提供状态检测、一键安装/更新/打开插件目录/复制路径以及完整手动安装教程。
  4. 本轮按用户确认仅做 Dev 开发分支实现与 Dev/沙箱验证（改好 `.iss` 与构建脚本，不输出正式版安装包，不触碰本机正式版 OrielFolder 或真实 `C:\Program Files\Listary`）。

## 2. 验收标准
1. `plugins/listary/Listary.FileAppPlugin.OrielFolder/` 独立可离线构建，按 `-Identity Dev|Release` 分别产出对应进程名、消息名、清单 `Id`/`Entry`/`DisplayName` 的 Listary 6 插件（修齐 M8.10 #22 与 #23）。
2. `tools/build-dev.ps1`、`tools/build-installer.ps1`、`tools/build-release.ps1` 分别把对应身份的 3 文件插件打包至 `plugins\listary\`（Release 保持无 `OrielFolderDev*` 隔离）。
3. `oriel-shell::listary_plugin` 提供：Listary 6 检测（进程/卸载表/默认路径 + 主版本 6 校验）、插件清单与所有权校验（防覆盖第三方冲突插件、防重解析点穿越）、直接/UAC 提权安装与安全卸载、`--install-listary-plugin` / `--uninstall-listary-plugin` 无窗 CLI 入口；全部由隔离临时目录单元测试覆盖。
4. 设置窗口左侧导航新增独立「插件」（`Page::Plugins`）页与命令面板入口 `span.settings.open.plugins`（10 语完整），后台异步检测 Listary 6 状态，支持一键安装/更新、重新检测、打开插件目录、复制插件路径与完整的自动后/纯手动安装教程。
5. `tools/installer/OrielFolder.iss` 在非静默、非自动更新安装时自动检测 Listary 6，检测到则展示可选勾选页询问是否安装插件，勾选时调用 `{app}\{#MainExe} --install-listary-plugin`（遇权限不足自动 UAC 提权）并在完成时提示重启 Listary 与启用步骤；不勾选时引导到「设置 → 插件」；卸载时安全清理本插件文件。
6. `cargo fmt --check`、定向单测（`oriel-core` catalogue、`oriel-shell` listary_plugin、`oriel-ui` settings/controls/command）、Clippy 0 警告、`cargo check -p oriel-app --features release`、`tools/build-listary-plugin.ps1` 及 `tools/build-dev.ps1` 全部通过。
