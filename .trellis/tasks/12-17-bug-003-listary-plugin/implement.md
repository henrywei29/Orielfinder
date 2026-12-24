# Implementation Checklist — 12-17-bug-003-listary-plugin

1. 插件工程与构建脚本：
   - 新增 `plugins/listary/Listary.FileAppPlugin.OrielFolder/{Listary.FileAppPlugin.OrielFolder.csproj,OrielFolderPlugin.cs,ListaryFolderPath.cs,ListaryPluginManifest.Release.json,ListaryPluginManifest.Dev.json,Icon.png}`
   - 新增 `tools/build-listary-plugin.ps1` 并用 `.tools/dotnet` 验证 Dev 与 Release 双身份构建及清单核验
   - 接入 `tools/build-dev.ps1`、`tools/build-installer.ps1`、`tools/build-release.ps1`
2. Rust 检测/安装核心与 CLI 辅助：
   - 新增 `crates/oriel-shell/src/listary_plugin.rs`（导出到 `crates/oriel-shell/src/lib.rs`）+ 完整隔离单元测试
   - 在 `crates/oriel-app/src/main.rs` 接入早期 `--install-listary-plugin` / `--uninstall-listary-plugin`
3. 设置独立「插件」页 + 10 语本地化：
   - 更新 10 份 `crates/oriel-core/locales/*.txt`
   - 更新 `crates/oriel-ui/src/controls/mod.rs`、`controls/tests.rs`、`command/registry.rs`、`command/tests.rs`
   - 新增 `crates/oriel-ui/src/window/settings_window/{plugins_page,plugins_actions}.rs` 并接入 `settings_window.rs`
4. Inno Setup 安装脚本：
   - 更新 `tools/installer/OrielFolder.iss`（10 语 `CustomMessages` + Listary 6 检测 + 自定义勾选页 + 安装/提权 + 手动启用教程提示 + 安全卸载清理）
5. 全套验证与 Dev 构建：
   - `tools/build-listary-plugin.ps1`（Dev & Release 到临时目录验证）
   - `cargo fmt --check`
   - `cargo test -p oriel-core --test catalogue`
   - `cargo test -p oriel-shell --lib listary_plugin`
   - `cargo test -p oriel-ui --lib`（controls + command + settings_window + plugins_page）
   - `cargo clippy -p oriel-core -p oriel-shell -p oriel-ui -p oriel-app --all-targets -- -D warnings`
   - `cargo check -p oriel-app --features release`
   - `tools/build-dev.ps1`（Dev-only，确认 `OrielFolderDev.exe` 与 `plugins\listary\` 产物）
