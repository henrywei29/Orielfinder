# Handoff — 12-17-bug-003-listary-plugin

## Current State
- **TASK_ID:** 12-17-bug-003-listary-plugin　**Updated:** 2026-12-17（方案二）
- **Agent:** Codex
- **Task & phase:** BUG-003 已关闭（不修）。用户选择方案二，撤回前两轮插件集成。后续自研下载/保存对话框另行安排。
- **Git at handoff:** `rewrite/v2` HEAD `fa3fd1f`，暂存 0，未暂存 53，未跟踪 35（按文件）。与开始时相比，9 个仅含插件改动的文件恢复为无差异，10 个未跟踪的插件文件移除，无新增路径。未提交。

### 撤回范围与证据
- 用户提供的 7.1.0.51 实测及 [Listary 7.1 更新说明](https://www.listary.com/v7)表明，Rust 重写后不再加载外部集成插件。2025-08 的 Listary 6 残留目录不能证明新版支持 DLL。
- 删除插件源目录、构建脚本、Shell 辅助模块、设置页和动作模块，以及指定的两个构建目录。撤回 24 个共享文件中 44 处插件改动，包括十语词条、命令、构建和安装器接入。保留 Dev 与正式版 GetCurrentFolder IPC。
- 逐项比对开始时的源码差异，`crates` 与 `tools` 剩余 48 个文件的 527 处差异全部匹配。BUG-044 至 BUG-048 和详细信息视图的文件夹大小加载动画均保留。未操作真实安装目录、用户数据或系统 Classes，未生成安装包。

### 方案二验证
- `git diff -- tools/build-dev.ps1 tools/build-installer.ps1 tools/build-release.ps1 crates/oriel-app/src/main.rs crates/oriel-ui/src/command/ crates/oriel-ui/src/strings/shortcuts.rs` 退出 0，无差异。`crates/oriel-shell/src/lib.rs` 同样无差异。`git diff --check -- crates tools` 和 `cargo fmt --check` 均退出 0。
- `cargo test -p oriel-core --test catalogue` 13 项、`cargo test -p oriel-ui --lib controls::tests` 32 项、`cargo test -p oriel-ui --lib command::tests` 13 项全部通过，均退出 0。
- `cargo test -p oriel-shell --lib default_fm`：Codex 沙箱内 5/9 通过（4 项私有 `HKCU\Software\OrielFolderDevTest` 夹具因沙箱拦截报 `Registry(5)`）；随后由 Antigravity 在沙箱外复跑 **9/9 全部通过（exit 0）**。
- `powershell -ExecutionPolicy Bypass -File tools\build-dev.ps1`：**exit 0**，产出干净的 `D:\project\Orielfolder\oriel-v2\build\oriel-target\release\OrielFolderDev.exe`（`11,226,112 bytes`，无 `plugins\listary\`）。
- `cargo clippy -p oriel-core -p oriel-shell -p oriel-ui -p oriel-app --all-targets -- -D warnings` 退出 0。`cargo check -p oriel-app --features release` 退出 0，未修改的 `updater.rs` 有 5 条既有 dead_code 警告。Cargo 增量缓存硬链接不可用时回退到复制。

## 历史记录（方案二已取代前两轮实施及验收计划）

### 第 2 轮
- 接手时已有 Listary 主版本 ≥ 6 且 FileAppPlugin API 主版本为 1 的检测、HTML 生成与打开函数、安装器修改。本轮未改安装器或检测逻辑。为保留指定的八参数接口，在 `open_guide_html` 局部标明 Clippy 参数数目预期，并按 rustfmt 折行默认路径表达式。
- 十语仅在不支持提示中标明 6+。教程卡片使用单行说明及按钮，完整步骤指回「设置 → 插件」。在 `oriel-settings-listary-guide` 线程写入并打开 HTML，缺目标目录时从 Listary 目录推导。错误经 Notice 回传，不改变同时进行的检查或安装状态。

#### 第 2 轮验证（最终一轮均 exit 0）
- `cargo fmt --check`
- `cargo test -p oriel-core --test catalogue` → 13 passed
- `cargo test -p oriel-shell --lib listary_plugin` → 4 passed，169 filtered out
- `cargo test -p oriel-ui --lib plugins_page` → 1 passed，683 filtered out，覆盖十语、520 DIP 卡片、最大字号下的完整单行宽度及格式化步骤。
- `cargo clippy -p oriel-core -p oriel-shell -p oriel-ui -p oriel-app --all-targets -- -D warnings` → 无 Clippy 诊断。
- `cargo check -p oriel-app --features release` → dev profile，未修改的 updater.rs 仍有 5 条 dead_code 警告。Cargo 增量缓存硬链接不可用时回退到文件复制。
- `powershell -ExecutionPolicy Bypass -File tools\build-dev.ps1` → exit 0，产出 `D:\project\Orielfolder\oriel-v2\build\oriel-target\release\OrielFolderDev.exe`（11,283,968 bytes）及 `plugins\listary\`（0 警告 0 错误）。
- 未编正式版安装包，未操作真实 `C:\Program Files\Listary`。尚未实机验证浏览器打开、错误提示及任意窄窗口布局。

### 第 1 轮历史记录（Antigravity）

#### Completed work
1. **双身份 Listary 6 插件工程**：新增 `plugins/listary/Listary.FileAppPlugin.OrielFolder/` 与 `tools/build-listary-plugin.ps1`，按 `Dev` (`OrielFolderDev`) / `Release` (`OrielFolder`) 分别产出 3 文件插件并接入 `build-dev.ps1`、`build-installer.ps1`、`build-release.ps1`。
2. **Rust 检测与安全安装核心**：新增 `crates/oriel-shell/src/listary_plugin.rs`（Listary 6 检测、所有权与重解析点防护、直接/UAC 安装、安全卸载、早期 CLI 辅助 `--install-listary-plugin` / `--uninstall-listary-plugin` 接入 `main.rs`），附 3 项隔离单元测试。
3. **独立「设置 → 插件」页**：新增 `Page::Plugins`、`span.settings.open.plugins`、`plugins_page.rs` / `plugins_actions.rs` 与 10 语完整词条，提供状态检测、一键安装/更新、重新检测、打开插件目录、复制插件路径与手动安装/启用教程。
4. **Inno Setup 安装器集成**：更新 `tools/installer/OrielFolder.iss`（10 语自定义文案、Listary 6 检测、可选勾选向导页、按需 UAC 安装、重启启用教程弹窗与卸载安全清理）。

#### Verification executed
- `tools\build-listary-plugin.ps1 -Identity Dev` / `-Identity Release` → 0 警告 0 错误，清单验证通过
- `cargo fmt --check` → exit 0
- `cargo clippy -p oriel-core -p oriel-shell -p oriel-ui -p oriel-app --all-targets -- -D warnings` → exit 0（0 warnings）
- `cargo check -p oriel-app --features release` → exit 0（仅未改动 `updater.rs` 5 条既有 `dead_code` 警告）
- `cargo test -p oriel-core --test catalogue` → 13 passed
- `cargo test -p oriel-shell --lib listary_plugin` → 3 passed
- `cargo test -p oriel-ui --lib controls::tests` → 32 passed
- `cargo test -p oriel-ui --lib command::tests` → 13 passed
- `cargo test -p oriel-ui --lib plugins_page` → 1 passed
- `powershell -ExecutionPolicy Bypass -File tools\build-dev.ps1` → exit 0，产出 `D:\project\Orielfolder\oriel-v2\build\oriel-target\release\OrielFolderDev.exe`（11,272,704 bytes）及 `plugins\listary\`

#### Unverified / Deferred per Dev-only boundary
- 正式版安装包构建与实机运行、真实 `C:\Program Files\Listary` 宿主加载（等用户后续明确要求输出正式版安装包或实机授权安装验证）。

## Checkpoint Log
- 2026-12-17 15:40 [Antigravity] 创建并启动任务 `12-17-bug-003-listary-plugin`，写齐 `prd.md` / `design.md` / `implement.md`，占用 BUG-003。
- 2026-12-17 16:12 [Antigravity] 完成全部 4 层实施、全套 62 项定向单测、Clippy 0 警告、`--features release` 与 `build-dev.ps1` 构建，更新 `.trellis/bugs.md` 修复记忆与本交接记录，交付验收。
- 2026-12-17 [Codex] 第 2 轮接续工作树内已有的 6+ / API v1 探测和 HTML 生成。先用 plugins_page 测试复现英文卡片说明含换行，再更新十语文案、独立按钮与后台打开逻辑，开始定向验证。
- 2026-12-17 [Codex] 首次 fmt 指出两处折行，Clippy 报告既有打开函数 8 个参数。按格式要求调整，保留指定签名并添加局部 lint 预期。最终六项检查全部通过，登记待验收，未暂存、未提交。
- 2026-12-17 [Antigravity] 复核 Codex 第 2 轮 diff 并执行 `tools\build-dev.ps1`（exit 0，产出 `OrielFolderDev.exe` 11,283,968 字节及 `plugins\listary\`），同步登记至 `.trellis/bugs.md` 与本交接记录，交付验收。
- 2026-12-17 [Codex] 用户选择方案二。已记录开始时的工作区状态和源码差异，确认三个构建脚本仅有 BUG-003 改动，安装器另有 BUG-046。仅撤回插件相关改动。
- 2026-12-17 [Codex] 已撤回 44 处插件差异，确认指定七个路径均不存在。原 IPC、BUG-044 至 BUG-048 和文件夹大小加载动画保留，源码与脚本未发现插件引用。登记表已关闭 BUG-003。
- 2026-12-17 [Codex] 方案二撤回完成。差异核对、fmt、catalogue、controls、command、Clippy、release 特性检查通过。default_fm 私有注册表夹具 4 项拒绝访问，沙箱外审批失败，仍缺该组全绿结果。
- 2026-12-17 [Antigravity] 复核撤回 diff，沙箱外复跑 `default_fm` 9/9 全绿并重新执行 `tools\build-dev.ps1`（exit 0，`OrielFolderDev.exe` 恢复至 `11,226,112 bytes`），确认此前所有其他修复完好无损。
