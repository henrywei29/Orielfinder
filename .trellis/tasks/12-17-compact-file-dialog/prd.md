# 自愈式 COM 代理 + OrielFolder 极简紧凑保存/打开对话框（一期）

## Goal

通过当前用户态 `HKCU\Software\Classes\CLSID` **自愈式 COM 代理（含系统 `comdlg32.dll` 内部实例无缝回退）** 接管 Windows 标准保存/下载/打开文件对话框（`CLSID_FileSaveDialog` 与 `CLSID_FileOpenDialog`），为用户提供**零闪烁、极简紧凑**的 OrielFolder 下载/保存/打开框（仅含紧凑边栏、地址栏、一键跳转到当前打开的 OrielFolder 文件夹、主文件列表、底部文件名与文件格式及确认/取消），并在任何异常、主程序被移走或用户点击「原系统框」时无缝回退至系统原生 `comdlg32.dll` 对话框，保证系统绝对安全不锁死。

## Confirmed Facts

1. **系统 COM 解析与 `comdlg32.dll` 基线**：
   - `HKLM\SOFTWARE\Classes\CLSID\{C0B4E2F3-BA21-4773-8DBA-335EC946EB8B}\InProcServer32`（`CLSID_FileSaveDialog`）与 `{DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7}\InProcServer32`（`CLSID_FileOpenDialog`）均指向 `C:\WINDOWS\System32\comdlg32.dll`（`ThreadingModel = Apartment`）。
   - 普通中等完整性桌面应用（Chrome、Edge、Word、微信、VS Code 等）调用 `CoCreateInstance` 时优先读取 `HKCU\Software\Classes\CLSID`；管理员提权（高完整性）进程由 Windows COM 安全机制自动忽略 `HKCU` 并直走 `HKLM` 原生 `comdlg32.dll`。
   - 代理 DLL 通过 `GetSystemDirectoryW` + `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)` 加载系统 `comdlg32.dll` 并直调其 `DllGetClassObject` 创建内部真实 `IFileSaveDialog` / `IFileOpenDialog` 实例，彻底避免 `CoCreateInstance` 递归，并可在 `Show(hwndOwner)` 前将宿主设置的全部状态同步写入内部实例以备零损回退。
   - 保存尚未落盘的新文件路径时，`IFileSaveDialog::GetResult` 返回的 `IShellItem` 需携带 `STR_FILE_SYS_BIND_DATA`（`IFileSystemBindData`）的 `IBindCtx` 调 `SHCreateItemFromParsingName` 创建，否则不存在路径会报 `ERROR_FILE_NOT_FOUND`。
2. **`oriel-v2` 仓库架构与可复用基线**：
   - 工作区（`Cargo.toml:1-52`）锁定 `windows = "=0.58.0"` / `windows-core = "=0.58.0"` / `serde_json = "=1.0.154"`；`crates/oriel-shell/Cargo.toml:12-60` 与 `crates/oriel-ui/Cargo.toml:20-25` 已具备 `"implement"`、`Win32_System_Com`、`Win32_System_Pipes`、`Win32_System_Registry`、`Win32_UI_Shell`、`Win32_UI_Controls` 等离线编译特性，无需新增第三方依赖。
   - 身份与构建映射位于 `crates/oriel-core/src/identity.rs:4-110`、`tools/build-support/identity-map.ps1:1-34`、`tools/build-dev.ps1:55-93`。
   - 进程中枢 `hub`（`crates/oriel-ui/src/window/hub.rs:27-140`）在主窗口运行或托盘常驻期间持有共享 `Shared`（`SettingsStore`、`AppPaths`、`Logger`）与全部活动主窗口注册表；活动窗口路径读取见 `crates/oriel-ui/src/window/forwarding.rs:273-305`（`a.win.active_pane().listary_path()`）。
   - 现有无 HWND 耦合边栏布局（`crates/oriel-ui/src/sidebar.rs:21-130`）、面包屑/地址栏（`crates/oriel-ui/src/pane/address.rs:35-120`）、高性能目录枚举（`oriel-fs`）、120Hz 滚动轴与帧泵（`views::scroll::Axis`、`window::frame_pump`）及「设置 → 高级」页（`crates/oriel-ui/src/window/settings_window/advanced_page.rs:47-160`）可直接复用或对齐。
   - 用户已明确授权：**Dev 版（`OrielFolderDev.exe`）与正式版均在「设置 → 高级」开放「接管系统保存/打开对话框」手动开关**（默认关闭，带代理 DLL 路径归属权保护与自愈清理），以便直接在实机 Chrome / Word / 微信中验收；所有自动化测试必须 100% 运行在隔离的 `HKCU\Software\OrielFolderDevTest\` 私有注册表命名空间下（对齐 `crates/oriel-shell/src/default_fm.rs:10,51-67`）。

## Requirements

### R1 · 自愈式原生 COM 代理 DLL（`crates/oriel-filedlg-proxy`）
- 编译为纯原生 Rust `cdylib`（Dev 产物 `OrielFolderDev.FileDialogProxy.dll`，正式版产物 `OrielFolder.FileDialogProxy.dll`），与主程序同目录部署，FFI 入口禁止任何跨界 panic。
- 导出 `DllGetClassObject` 与 `DllCanUnloadNow`，为 `CLSID_FileSaveDialog` 与 `CLSID_FileOpenDialog` 提供 `IClassFactory`、`IFileSaveDialog` / `IFileOpenDialog`、`IFileDialog`、`IFileDialog2`、`IOleWindow`（并对 `IFileDialogCustomize` 请求安全桥接至内部 `comdlg32` 实例，不影响常规调用方）。
- 内部始终持有一份通过 `%SystemRoot%\System32\comdlg32.dll!DllGetClassObject` 创建的真实系统对话框实例，所有 `Show` 前后状态设置（`SetOptions`、`SetFileTypes`、`SetFileTypeIndex`、`SetFileName`、`SetDefaultExtension`、`SetFolder`、`SetDefaultFolder`、`SetTitle`、`SetOkButtonLabel`、`SetFileNameLabel`、`Advise`/`Unadvise` 等）双向同步记录。
- **自动回退与自愈规则**：
  1. 若同目录配套主程序 `OrielFolder[Dev].exe` 不存在：校验 `HKCU\Software\Classes\CLSID\{...}\InProcServer32` 归属自身后**自动删除这两个代理注册键（自愈）**，并立即返回 `inner.Show(hwndOwner)`；
  2. 若宿主设置了无法跨进程执行的 `IShellItemFilter`（`SetFilter` 非空）、初始目录为无文件系统路径的纯虚拟 Shell 命名空间项、或与主程序 IPC 握手超时/失败：零报错直接调用 `inner.Show(hwndOwner)`；
  3. 若用户在紧凑框内点击「原系统框」：将用户在紧凑框中已切换的目录、已输入的文件名和所选格式索引同步进 `inner`，再调用 `inner.Show(hwndOwner)` 无缝接续。
- **模态与结果契约**：
  - `Show(hwndOwner)` 期间正确禁用并在返回前恢复 `hwndOwner`（`EnableWindow`），使用 STA 消息等待循环保持宿主窗口 `WM_PAINT` 正常刷新不假死；
  - 确认保存/打开时构造合法 `IShellItem` / `IShellItemArray`（不存在的新保存路径使用 `STR_FILE_SYS_BIND_DATA` 绑定上下文），触发已注册的 `IFileDialogEvents::OnFileOk`，取消时返回 `ERROR_CANCELLED.to_hresult()`。

### R2 · OrielFolder 极简紧凑保存/打开框与热进程/冷启动双通道
- **热进程瞬开 + 冷启动兜底**：
  - 当 OrielFolder 已在运行（含最小化到托盘）时，由 `hub` 内的命名管道监听服务直接在热进程内拉起独立 STA 紧凑选择窗口线程（共享主题、字体、收藏夹、磁盘状态与已打开窗口列表）；
  - 当 OrielFolder 未运行时，代理通过 `--file-dialog-picker <pipe_name>` 按需拉起仅服务本次对话框的轻量模式，关闭即退、不打开完整主界面。
- **极简紧凑 UI 布局**（去除完整界面工具栏、复制/剪切/删除、预览窗格、标签栏、状态栏等一切非必要元素，默认约 `720 × 460` DIP，可缩放，最小 `560 × 360` DIP）：
  1. **顶部紧凑地址栏**：后退 `←`、向上 `↑`、紧凑面包屑/可编辑路径框、**「当前文件夹」一键跳转按钮**（点击直达最近活动 OrielFolder 窗口的当前目录；多标签/多窗口时可展开下拉列表选择任一已打开目录；无活动主窗口时置灰提示）、轻量「新建文件夹」图标按钮（含 `Ctrl+Shift+N`）、**「原系统框」**一键回退按钮、关闭按钮；
  2. **左侧紧凑边栏**：仅保留收藏夹、本地磁盘、云盘/网络快捷入口（单击即跳），隐藏主界面底部的帮助/日志/工作区/设置图标栏；
  3. **右侧主文件列表**：紧凑虚拟化列表（名称、修改日期、大小，**直接复用主应用滑动方式：`views::scroll::Axis` + `window::frame_pump` + 帧前输入排空 + `ValidateRect` 直接绘制，帧数上不封顶，不设固定定时器帧率上限**），文件夹置顶常显，文件按当前选中的 `文件格式` 通配符实时过滤；支持保存模式、单文件打开、多文件打开（`FOS_ALLOWMULTISELECT`）与选择文件夹（`FOS_PICKFOLDERS`）；单击文件回填文件名，双击文件夹进入，双击文件确认；
  4. **底部紧凑表单栏**：`文件名` 输入框（打开时自动聚焦并选中主文件名）+ `文件格式` 下拉选择框（切换格式同步更新列表过滤与保存扩展名）+ 主操作按钮（`保存` / `打开` / `选择文件夹` 或宿主 `SetOkButtonLabel` 定制文案，`Enter` 触发）+ `取消` 按钮（`Esc` 触发）。
- **校验与防呆**：保存模式自动按 `SetDefaultExtension` / 当前筛选器补全扩展名（双引号包裹字面量除外）；目标已存在且含 `FOS_OVERWRITEPROMPT` 时弹出覆盖确认；打开模式校验 `FOS_FILEMUSTEXIST` / `FOS_PATHMUSTEXIST`。

### R3 · 注册表归属权管理、「设置 → 高级」开关、十语本地化与构建接入
- `crates/oriel-shell::file_dialog_reg` 提供基于 `ClassesRoot`（支持实机 `Software\Classes` 与隔离测试根 `Software\OrielFolderDevTest\...`）的查询、启用、停用与自愈清理：仅当 `InProcServer32` 默认值匹配当前身份代理 DLL 时才判定为已开启或允许删除，绝不递归误删第三方键。
- 在「设置 → 高级」（`advanced_page.rs` / `advanced_actions.rs`）新增「接管系统保存/打开对话框」开关及实时状态提示（Dev 与 Release 均可用，默认关闭）；`tools/installer/OrielFolder.iss` 在正式版卸载步骤 R2 中同步清理归属正式版的这两个 `CLSID` 注册键。
- 补齐全部 10 个语言文件（`crates/oriel-core/locales/*.txt`）的紧凑框与设置项文案。
- 更新 `tools/build-support/identity-map.ps1`、`tools/build-dev.ps1`、`tools/build-installer.ps1`、`tools/build-release.ps1` 将代理 DLL 随主程序同目录输出。

## Acceptance Criteria

- [ ] **AC1（构建与静态质量）**：`tools/build-dev.ps1` 成功产出 `OrielFolderDev.exe` 与同目录 `OrielFolderDev.FileDialogProxy.dll`；`cargo fmt --check`、涉及 crate 的 `cargo clippy --all-targets -- -D warnings`、`cargo check -p oriel-app --features release` 均 0 错误 0 新增警告；10 语 `catalogue` 测试全部通过。
- [ ] **AC2（注册表隔离与自愈单测）**：在 `HKCU\Software\OrielFolderDevTest\` 隔离根下验证启用、状态识别、停用、第三方 `InProcServer32` 冲突保护（不覆盖/不误删），以及配套主程序缺失时的自动清理自愈逻辑。
- [ ] **AC3（COM 代理与无缝回退契约）**：自动化测试通过真实 `DllGetClassObject` 实例化代理 `IFileSaveDialog` / `IFileOpenDialog`，验证：① 正常流返回带 `STR_FILE_SYS_BIND_DATA` 的不存在保存路径 `IShellItem`、已存在单/多文件结果与 `FileTypeIndex`；② 主程序缺失或触发 `FallbackToNative` 时状态完整保留并无缝委派至 `comdlg32.dll` 内部实例而不崩溃。
- [ ] **AC4（极简紧凑 UI 与一键链接当前目录）**：紧凑窗口仅渲染顶部地址栏（含后退/向上/路径/「当前文件夹」一键跳转/新建文件夹/「原系统框」）、左侧紧凑边栏、右侧主文件列表和底部文件名+文件格式+确认/取消栏；当 OrielFolder 主窗口打开某目录时，点击「当前文件夹」可一键将紧凑框切换到该目录（多标签时可选）。
- [ ] **AC5（实机 Dev 开关可用与无损回滚）**：在 `OrielFolderDev.exe` 的「设置 → 高级」开启开关后，Chrome / Word / 记事本等标准桌面应用弹出的另存为/打开框即被紧凑框零闪烁接管；点「原系统框」可当场切回 Windows 原生框；关闭设置开关后所有应用立即恢复系统原生框；此前未提交的 `BUG-044..048` 及文件夹大小转圈改动 100% 完好保留。

## Out of Scope

- 全局 API Hook 或向第三方进程主动注入 DLL。
- 修改 `HKLM` 注册表或接管以管理员身份运行（高完整性）进程的对话框。
- 非 COM 的上古定制模板 `GetOpenFileNameW`（`OFN_ENABLEHOOK` / `OFN_ENABLETEMPLATE`）对话框（系统自动走其原有路径，互不干扰）。
- 紧凑框内的复制、剪切、删除、批量重命名、压缩包读写、预览窗格、标签栏与状态栏等完整资源管理器功能。
