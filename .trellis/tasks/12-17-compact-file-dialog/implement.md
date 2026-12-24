# Implementation Plan — 12-17-compact-file-dialog

## Ordered Implementation Checklist

1. **Step 1 — 核心协议、身份常量、CLI 与十语词条（`crates/oriel-core`）**
   - 在 `crates/oriel-core/src/identity.rs` 为 `DEV` 与 `RELEASE` 增加 `filedlg_proxy_dll_name` 与 `filedlg_pipe_name`。
   - 新建 `crates/oriel-core/src/file_dialog.rs`：实现 `PickerMode`、`FileTypeFilter`、`PickerRequest`、`PickerResponse` JSON 编解码，以及通配符匹配、保存默认扩展名补全、文件名合法性校验纯函数 + 单元测试。
   - 在 `crates/oriel-core/src/cli.rs` 增加 `--file-dialog-picker <pipe_name>` 解析支持 + 单元测试。
   - 在 `crates/oriel-core/locales/{de,en,es,fr,ja,ko,pl,pt-BR,zh-Hans,zh-Hant}.txt` 补齐紧凑框与「设置 → 高级」接管开关词条。

2. **Step 2 — 注册表归属权管理与自愈清理模块（`crates/oriel-shell`）**
   - 新建 `crates/oriel-shell/src/file_dialog_reg.rs`（并在 `lib.rs` 导出）：实现基于隔离测试根 `HKCU\Software\OrielFolderDevTest\` 与实机 `HKCU\Software\Classes` 的查询、启用、停用、第三方覆盖冲突保护与主程序缺失自愈清理。
   - 编写完整隔离注册表单元测试（覆盖启用/停用往返、非自身 `InProcServer32` 绝不覆盖与绝不误删、自愈触发清理）。

3. **Step 3 — 原生自愈式 COM 代理 DLL（`crates/oriel-filedlg-proxy` + 构建脚本接入）**
   - 在根 `Cargo.toml` 注册新成员 `crates/oriel-filedlg-proxy`（`cdylib` + `rlib`）。
   - 实现 `%SystemRoot%\System32\comdlg32.dll!DllGetClassObject` 动态加载与内部真实 `IFileSaveDialog` / `IFileOpenDialog` 实例创建。
   - 实现 `IClassFactory`、`ProxyFileSaveDialog`、`ProxyFileOpenDialog`（含 `IFileDialog`、`IFileDialog2`、`IOleWindow`、`IFileDialogCustomize` 转发、状态记录、`STR_FILE_SYS_BIND_DATA` 虚拟保存 `IShellItem` 构造、`IFileDialogEvents::OnFileOk` 通知、主程序缺失自愈 + `inner.Show` 无缝回退、STA 消息泵模态等待）。
   - 更新 `tools/build-support/identity-map.ps1`、`tools/build-dev.ps1`、`tools/build-installer.ps1`、`tools/build-release.ps1` 与 `tools/installer/OrielFolder.iss`（部署代理 DLL 并在卸载 R2 步骤清理正式版归属的 CLSID 键）。

4. **Step 4 — 极简紧凑保存/打开 D2D 窗口、「一键跳转当前文件夹」与设置页开关（`crates/oriel-ui` & `crates/oriel-app`）**
   - 在 `crates/oriel-ui/src/window/hub.rs` 暴露获取当前所有已打开主窗口/标签页本地目录快照的线程安全查询接口，并启动热进程命名管道监听。
   - 新建 `crates/oriel-ui/src/window/file_dialog_picker/`（模型、紧凑布局渲染、边栏快捷跳转、地址栏/当前打开文件夹一键切换/新建文件夹/原系统框回退、文件列表扩展名过滤与 120Hz 滚动、底部文件名原生 `EDIT` + 文件格式下拉 + 覆盖确认与模态返回）。
   - 在 `crates/oriel-app/src/main.rs` 接入 `--file-dialog-picker <pipe_name>` 冷启动轻量入口。
   - 在 `crates/oriel-ui/src/window/settings_window/{advanced_page.rs, advanced_actions.rs}` 接入「接管系统保存/打开对话框」开关与状态显示（Dev 与 Release 均可手动开关，默认关闭）。

5. **Step 5 — 端到端集成测试与 Dev 包编译验证**
   - 编写 COM 代理端到端测试（通过 `DllGetClassObject` 调起代理：测试正常保存不存在路径返回合法 `IShellItem`、打开单/多文件、主程序路径不存在时自动清理隔离测试注册表并回退、`FallbackToNative` 状态同步等）。
   - 运行全套定向验证与 `tools/build-dev.ps1`。

## Validation Commands

- `cargo fmt --check`
- `cargo test -p oriel-core --test catalogue`
- `cargo test -p oriel-core --lib file_dialog`
- `cargo test -p oriel-shell --lib file_dialog_reg`
- `cargo test -p oriel-filedlg-proxy`
- `cargo test -p oriel-ui --lib file_dialog_picker`
- `cargo clippy -p oriel-core -p oriel-shell -p oriel-filedlg-proxy -p oriel-ui -p oriel-app --all-targets -- -D warnings`
- `cargo check -p oriel-app --features release`
- `cargo check -p oriel-filedlg-proxy --features release`
- `powershell -ExecutionPolicy Bypass -File tools\build-dev.ps1`

## Risky Files & Rollback Points

- **共享且含未提交改动的文件**（严禁 `git checkout` / `restore` / `reset`）：
  - `crates/oriel-core/locales/*.txt`（保留 `BUG-044` 的 `Settings_AutostartDescription` `{0}`）
  - `crates/oriel-core/src/cli.rs`（保留 `BUG-046` 的 `/select,` 解析）
  - `crates/oriel-ui/src/window.rs`、`crates/oriel-ui/src/window/settings_window*`（保留 `BUG-045` 与 `BUG-047` 的渲染与滚动改动）
  - `tools/installer/OrielFolder.iss`（保留 `BUG-046` 的 5 项关联 R2 清理）
- **运行态安全回滚点**：所有注册表写入仅限 `HKCU\Software\Classes\CLSID` 下的两个对话框 GUID，且默认关闭；任何异常随时可通过「设置 → 高级」关闭开关或调用 `file_dialog_reg::disable` 毫秒级恢复原生 `comdlg32.dll`。

## Follow-up Checks Before `task.py start`

- [x] `prd.md` 已完成收敛（无残留阻塞问题、无重复章节）。
- [x] `design.md` 与 `implement.md` 已就绪。
- [ ] `implement.jsonl` 与 `check.jsonl` 已注入真实 `.trellis/spec/` 规范条目并通过 `task.py validate`。
- [ ] 用户明确批准最终规划摘要后再执行 `task.py start` 并委派 Codex 实施。
