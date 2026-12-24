# Design — BUG-003: Listary 6 插件与全链路集成

## 1. 插件工程 (`plugins/listary/Listary.FileAppPlugin.OrielFolder/`)
- TargetFramework: `net48`，引用 `Listary.FileAppPlugin 1.0.0`、`Microsoft.NETFramework.ReferenceAssemblies.net48 1.0.3`（本地 `.tools/nuget-packages` 可完全离线恢复）。
- 通过 MSBuild 属性 `OrielIdentity`（`Release` / `Dev`）切换：
  - `Release`：`AssemblyName=Listary.FileAppPlugin.OrielFolder`、`ORIEL_RELEASE` 宏、进程名 `OrielFolder`、消息 `OrielFolder.Listary.GetCurrentFolder.v1`、清单 `Id="OrielFolder"` / `DisplayName="OrielFolder"`。
  - `Dev`：`AssemblyName=Listary.FileAppPlugin.OrielFolderDev`、进程名 `OrielFolderDev`、消息 `OrielFolderDev.Listary.GetCurrentFolder.v1`、清单 `Id="OrielFolderDev"` / `DisplayName="OrielFolder Dev"`。
- 构建脚本 `tools/build-listary-plugin.ps1 -Identity <Dev|Release> -OutputDir <dir>` 产出并校验 3 文件：`ListaryPluginManifest.json`、`Listary.FileAppPlugin.OrielFolder[Dev].dll`、`Icon.png`。

## 2. Rust 插件核心 (`crates/oriel-shell/src/listary_plugin.rs`)
- `PluginSpec::current()` 按 `oriel_core::identity::CURRENT` 生成严格隔离的 `plugin_id` / `dll_name` / `dir_name` / `display_name`。
- `detect_status(exe_path)`：
  - 检测 Listary 6（运行中 `Listary.exe` 映像路径 → HKLM/WOW6432Node/HKCU Uninstall 注册表 → `Program Files\Listary` / `Program Files (x86)\Listary` / `%LOCALAPPDATA%\Programs\Listary`），校验 `Listary.exe` 主版本 == 6 且存在 `Listary.FileAppPlugin.dll`。
  - 校验 `<exe_dir>\plugins\listary` 下 3 文件完整且清单 `Id`/`Entry`/`ApiVersion=1` 匹配当前身份。
  - 校验目标 `<listary_dir>\FileAppPlugins\<dir_name>` 归属（若存在不同 `Id`/`Entry` 清单则标为 `ForeignConflict` 拒绝覆盖），逐字节比对区分 `InstalledUpToDate` 与 `UpdateAvailable`。
- `install_direct` / `install_with_uac_fallback`：直接复制遇 `PermissionDenied` 时通过 `ShellExecuteExW("runas")` 拉起自身 `--install-listary-plugin <bundled_dir> <listary_dir>`。
- `run_cli_helper(&[OsString])`：在 `oriel-app/src/main.rs` 最早期（互斥锁与窗口之前）处理 `--install-listary-plugin` 与 `--uninstall-listary-plugin`（返回码 `0`=成功、`5`=需管理员权限、`2`=校验失败、`1`=IO错误）。

## 3. 设置独立「插件」页 (`Page::Plugins`)
- `crates/oriel-ui/src/controls/mod.rs`：在 `Page::Tools` 后新增 `Page::Plugins`（`id="plugins"`、`glyph=0xEA86`），更新 `Page::COUNT` / `Page::ALL` / `NAV_ROWS` 与 `move_by` 边界；同步更新 `command/registry.rs` (`span.settings.open.plugins`) 及全部 10 语 locale。
- `crates/oriel-ui/src/window/settings_window/plugins_page.rs` + `plugins_actions.rs`：
  - 复用 `Card` + `CardRow` 视觉规范与 `advanced_page` 异步探测模式（独立线程探测/安装，通过 `Message::Plugins` 回到设置窗口，不阻塞 UI）。
  - 卡片 1（Listary 6 集成）：状态说明 + 一键安装/更新、重新检测、打开插件目录、复制插件路径按钮 + 反馈提示条。
  - 卡片 2（安装与启用教程）：分步列出“自动安装后的重启/启用步骤”以及“手动复制 3 个文件到 `FileAppPlugins\<Id>` 的完整步骤”。

## 4. 安装器集成 (`tools/installer/OrielFolder.iss`)
- `build-installer.ps1` 与 `build-release.ps1` 将对应身份插件放入 `$payload\plugins\listary\`。
- `OrielFolder.iss` 在 `InitializeWizard` 探测 Listary 6；非静默且非静默更新且检测到 Listary 6 时展示自定义选项页（默认勾选安装 Listary 插件，并注明不勾选也可在「设置 → 插件」查看教程与安装）。
- `CurStepChanged(ssPostInstall)` 勾选后调用 `{app}\{#MainExe} --install-listary-plugin`（返回 5 自动 `ShellExec('runas', ...)`）；安装成功在完成页弹出/展示重启 Listary 并在「选项 → 集成」中启用的手动步骤提示。
- `CurUninstallStepChanged(usUninstall)` 最佳努力安全清理属于当前身份的插件目录（不提权失败则静默记日志，不阻塞卸载）。
