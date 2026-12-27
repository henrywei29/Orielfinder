# Handoff — 12-17-compact-file-dialog

## Current State
- **TASK_ID** 12-17-compact-file-dialog · 2026-12-18 · Codex + Antigravity · Phase 3 · Dev-only，未提交。
- **桌面反馈回合** BUG-050 待验收。修改范围仅为 file_dialog_picker/{layout,paint,input,native,mod,tests}.rs 及 Trellis 记录。分隔条宽度只在当前对话框内保留。560 DIP 窗口按指定上限留出 260 DIP 列表宽度，地址栏所在区域还要容纳「原系统框」及间距，输入框本身保留至少 100 DIP。
- **验证** `cargo fmt --check`、`cargo test --offline -p oriel-ui --lib file_dialog_picker`（18/18）、`cargo clippy --offline -p oriel-core -p oriel-shell -p oriel-filedlg-proxy -p oriel-ui -p oriel-app --all-targets -- -D warnings`、`cargo check --offline -p oriel-app -p oriel-filedlg-proxy --features release`、`powershell -ExecutionPolicy Bypass -File tools\build-dev.ps1`（`OrielFolderDev.exe` `11,399,680 bytes`、`OrielFolderDev.FileDialogProxy.dll` `343,040 bytes`）全部退出 0。release 特性检查仍有 updater.rs 既有未使用代码警告。待用户在可见桌面上实测光标、弹出菜单与拖动手感。

### 上一轮 BUG-049
- **本轮范围** BUG-049 与选择器改版。保留上轮功能和所有既有改动，未改代理、注册、主窗 Details、设置高级页、安装器或技能文件。上轮 Dev 构建记录仅对应上轮代码。
- **视觉取舍** 使用 30 DIP 标题栏与默认 38 DIP 工具栏，标题背景独立拖动，保留 Windows 标题按钮、Snap、调整大小、最大化工作区和圆角。使用主窗 Palette、字体、图标和 Details 的排序规则。文件区保留三个可排序列，大小右对齐。名称列可隐藏后缀，选择、保存、原系统框回退始终使用实际文件名。
- **设计参考** 查阅 apple-design 及指定的 11 篇 HIG。按 layout.md › Visual hierarchy 的 “Group related items” 对收藏、磁盘、云盘、映射网络驱动器分组。应用 toolbars.md › Actions 的 “Prefer system-provided symbols without borders” 和 buttons.md › Best practices 的 “Always include a press state for a custom button”。地址段和动作文案均按 DirectWrite 实测，默认 76 DIP 双行底栏保留独立的次要取消按钮、主操作、焦点描边和行内提示。字号和行距跟随主窗 Metrics，保留两侧 Axis、frame_pump、finish_turn 和 ValidateRect。
- **同步** 在 window/hub.rs 单独登记和注销观察窗口，settings.rs、appearance.rs 和 appearance_assets.rs 只投递通知，不加入主窗退出或确认等待。prepare_tool 刷新 STA 的 ICON 和 METRICS。独立窗口在 watch.rs 用目录通知监测配置文件原子替换及标签与收藏快照，在工作线程读取，停止事件退出，不 join。live.rs 刷新调色板、语言、编辑框、产品图标、字号、动画、过滤和边栏。Windows 系统外观变化也投递到同一 STA。切换隐藏项时沿用正在导航的目标，边栏异步结果按版本丢弃过期回复。
- **修改文件** oriel-ui/src/window.rs、window/{frame,hub,appearance,appearance_assets,settings}.rs，window/file_dialog_picker 下的布局、绘制、输入、模型、窗口、边栏、工作线程和测试，新增 live.rs 与 watch.rs。ipc.rs 未改。
- **验收边界** 自动化隐藏窗口使用软件 D2D。仍需在普通桌面确认第三方应用下载/打开、Snap 浮层、多显示器 DPI 切换、高刷手感和最后主窗口退出耗时。未启用系统接管或生成发布包。

### 本轮验证（2026-12-18，全部退出码 0）

- `cargo fmt --check` → 通过
- `cargo test --offline -p oriel-ui --lib file_dialog_picker` → 16/16，含独立进程保存、通知停止、隐藏 STA 真实图标绘制、主题、排序、协议和输入
- `cargo test --offline -p oriel-ui --lib advanced_page` → 4/4
- `cargo test --offline -p oriel-core --test catalogue` → 13/13
- `cargo clippy --offline -p oriel-core -p oriel-shell -p oriel-filedlg-proxy -p oriel-ui -p oriel-app --all-targets -- -D warnings` → 通过
- `cargo check --offline -p oriel-app -p oriel-filedlg-proxy --features release` → 通过，原有 updater.rs 第 121、145、151、157、166 行共 5 条 dead_code 警告
- `cargo test --offline -p oriel-ui --lib frame_pump` 和 `cargo test --offline -p oriel-ui --lib scheduling` 各 7/7。
- `git diff --check` 通过。工作树 rewrite/v2，HEAD fa3fd1f，暂存 0，未暂存 70 → 74，未跟踪 64 → 66。相对起点新出现的路径仅为四个共享窗口模块和 live.rs、watch.rs。其余本轮编辑均在已修改或未跟踪文件中，保留前序记录。
- `powershell -ExecutionPolicy Bypass -File tools\build-dev.ps1` → 通过（exit 0），产出 `D:\project\Orielfolder\oriel-v2\build\oriel-target\release\OrielFolderDev.exe`（`11,397,120 bytes`）与同目录 `OrielFolderDev.FileDialogProxy.dll`（`343,040 bytes`）；同时加固了 `tools/build-dev.ps1` 对已被宿主进程映射 DLL 的同哈希跳过与重命名更新保护。
- **状态** 本轮实现、定向自动化（47/47）与最新 Dev 包构建全部完成，BUG-049 待用户实机验收，未提交。

## 上轮交付记录（2026-12-17）
- **TASK_ID:** 12-17-compact-file-dialog　**Updated:** 2026-12-17 22:07
- **Agent:** Codex（Stage A 协议/COM 包装与 Stage B 紧凑 D2D 窗口/管道服务）+ Antigravity（方案设计、代码审查、`comdlg32.dll!DllGetClassObject` 零递归直调 + 系统 `CLSID` 自愈注册 + 「设置 → 高级」开关接入与全套编译测试）
- **Task & phase:** 一期开发与自动化验证全部完成（Dev-only 交付，待用户实机开启验收，未提交）。
- **Git at handoff:** `rewrite/v2` HEAD `fa3fd1f`；全部既有未提交改动（`BUG-044..048` + 详细信息大小列加载转圈）均完好保留，暂存区为空。

## Completed Work Summary

1. **核心协议、路径扩展名规则与十语词条（`crates/oriel-core`）**：
   - `identity.rs`：新增 `filedlg_proxy_dll_name`（`OrielFolder[Dev].FileDialogProxy.dll`）与 `filedlg_pipe_name`（`OrielFolder[Dev].FileDialog.v1`）。
   - `file_dialog.rs`：实现四模式（`Save`、`OpenSingle`、`OpenMulti`、`PickFolders`）`PickerRequest` / `PickerResponse` 无损 JSON 编解码（支持含非配对代理项的 Windows 宽路径）、通配符筛选匹配、保存扩展名自动补全与切换格式替换扩展名、文件名合法性校验。
   - `cli.rs`：新增 `--file-dialog-picker <session_pipe>` 冷启动单会话参数。
   - `locales/*.txt`：10 个语言全部补齐 28 个紧凑对话框与设置开关词条。
2. **用户态 `HKCU\Software\Classes\CLSID` 归属权管理与自愈（`crates/oriel-shell::file_dialog_reg`）**：
   - 管理 `CLSID_FileSaveDialog`（`{C0B4E2F3-BA21-4773-8DBA-335EC946EB8B}`）与 `CLSID_FileOpenDialog`（`{DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7}`）的 `InProcServer32`。
   - 严格校验 `InProcServer32` 默认值文件名归属当前身份、防第三方冲突、第二键写入失败原子回滚、叶键非递归删除（仅清理空的 `{CLSID}` 父键，绝不触碰 `CLSID` 根）及宿主缺失自愈；`#[cfg(test)]` 下硬性封禁真实 `Software\Classes`，100% 跑在 `HKCU\Software\OrielFolderDevTest\`。
3. **原生自愈式 COM 代理 DLL（`crates/oriel-filedlg-proxy` → `OrielFolderDev.FileDialogProxy.dll`，343,040 bytes）**：
   - 仅依赖 `oriel-core`、`windows`、`windows-core`（PE 导入表无 `mfplat.dll` / MediaFoundation / WIC）。
   - 通过 `LoadLibraryExW("comdlg32.dll", LOAD_LIBRARY_SEARCH_SYSTEM32)` + `GetProcAddress("DllGetClassObject")` 零递归创建真实系统 `IFileSaveDialog` / `IFileOpenDialog` 内部实例，双向同步全部 `Set*` 与 `IFileDialogCustomize` 状态。
   - **自愈与无缝回退**：同目录主程序缺失时自动校验归属权清理 `HKCU` CLSID 键并直调 `inner.Show(owner)`；IPC 超时/自定义 `IShellItemFilter`/虚拟目录自动回退；点击紧凑框「原系统框」时带当前目录、文件名与格式索引无缝移交 `inner.Show(owner)`。
   - 支持不存在的新保存路径（`STR_FILE_SYS_BIND_DATA` 虚拟 `IShellItem`）、多选 `IShellItemArray`、`IFileDialogEvents::OnFileOk` 与 `EnableWindow` + `MsgWaitForMultipleObjectsEx` STA 消息泵。
4. **极简紧凑 D2D 保存/打开框 + 不封顶主应用滑动 + 一键跳当前文件夹（`crates/oriel-ui::window::file_dialog_picker` & `advanced_page`）**：
   - 热端 `oriel-filedlg-hub` 命名管道监听（同用户 SID DACL + 远程拒绝，不阻塞最后主窗口 200ms 退出）+ 冷端 `--file-dialog-picker` 分派；连接后立即写 `PICKER_READY` 满足 `<5ms` 握手。
   - 默认 `720 × 460` DIP（最小 `560 × 360`），仅含：① 顶栏（后退/向上、面包屑/原生 `EDIT` 路径框、**「当前文件夹」一键跳转 + 多窗口下拉列表**、地址栏内新建文件夹 `Ctrl+Shift+N`、**「原系统框」**一键回退）；② 左侧紧凑边栏（收藏、常用目录、磁盘）；③ 右侧主文件列表（**直接复用主应用滑动管线 `views::scroll::Axis` + `window::frame_pump` + `startup::finish_turn` 输入排空 + `ValidateRect`，帧数上不封顶**，按所选格式实时过滤）；④ 底部紧凑表单（`文件名` 原生 `EDIT` + `保存类型/文件类型` 下拉 + `保存/打开/选择文件夹` & `取消` + 覆盖确认）。
   - 「设置 → 高级」新增「接管系统保存和打开对话框」开关（`advanced.fileDialog`，Dev 与 Release 均开放，默认关闭）；`OrielFolder.iss` R2 卸载同步清理归属的 `CLSID` 键。

## Verification Executed (All Exit 0)
- `cargo fmt --check` → PASS
- `cargo clippy --offline -p oriel-core -p oriel-shell -p oriel-filedlg-proxy -p oriel-ui -p oriel-app --all-targets -- -D warnings` → PASS (0 warnings)
- `cargo check --offline -p oriel-app -p oriel-filedlg-proxy --features release` → PASS
- `cargo test --offline -p oriel-core --test catalogue --test identity_map` → 14/14 passed
- `cargo test --offline -p oriel-core --lib file_dialog` & `--lib cli` → 9/9 passed
- `cargo test --offline -p oriel-shell --lib file_dialog_reg` → 4/4 passed
- `cargo test --offline -p oriel-shell --lib default_fm` → 9/9 passed
- `cargo test --offline -p oriel-filedlg-proxy` → 10/10 passed（含系统 `CLSID` 零递归直调 `comdlg32` 与宿主缺失隔离自愈单测）
- `cargo test --offline -p oriel-ui --lib file_dialog_picker` → 10/10 passed
- `cargo test --offline -p oriel-ui --lib advanced_page` → 4/4 passed
- `powershell -ExecutionPolicy Bypass -File tools\build-dev.ps1` → PASS：
  - `D:\project\Orielfolder\oriel-v2\build\oriel-target\release\OrielFolderDev.exe`（`11,357,696 bytes`）
  - `D:\project\Orielfolder\oriel-v2\build\oriel-target\release\OrielFolderDev.FileDialogProxy.dll`（`343,040 bytes`）

## Remaining Desktop Acceptance (For User)
- 打开新版 `OrielFolderDev.exe` →「设置 → 高级」开启「接管系统保存和打开对话框」，在 Chrome / Edge 下载、Word 另存为、微信保存文件等场景实机体验紧凑框、「当前文件夹」一键跳转、「原系统框」回退及高刷显示器下的不封顶滑动手感。

## Checkpoint Log
- 2026-12-17 20:30 [Antigravity] 启动任务 `12-17-compact-file-dialog`，锁定不封顶主应用滑动管线，委派 Codex 执行 Stage A。
- 2026-12-17 20:53 [Codex] 完成 Stage A 核心协议、十语词条、构建脚本与 COM 代理包装主体（因 Codex 安全策略限制未接入真实系统 CLSID）。
- 2026-12-17 21:48 [Codex] 完成 Stage B 紧凑 D2D 窗口、主应用不封顶滑动（`Axis` + `frame_pump` + 输入排空 + `ValidateRect`）、「当前文件夹」发现与冷热双通道命名管道服务（29/29 测试通过）。
- 2026-12-17 22:07 [Antigravity] 补齐 `comdlg32.dll!DllGetClassObject` 零递归直调、真实 `CLSID_FileSaveDialog`/`CLSID_FileOpenDialog` 工厂分派、宿主缺失自愈清理及「设置 → 高级」开关；全套 60 项定向测试、5 包 Clippy `-D warnings`、`--features release` 与 `tools\build-dev.ps1` 全部通过，交付实机验收。
- 2026-12-18 [Codex] 接手紧凑框改版。已核对 11 篇指定 HIG、主窗绘制、设置通知与当前工作树。将复用主窗 frame 和 Details 排序，补齐独立进程异步资源唤醒与配置监听，登记 BUG-049。
- 2026-12-18 [Codex] 先跑新增回归，缺少新布局、设置与排序接口（exit 101）。已接共享 frame、独立 HWND 观察者、资源通知和后台目录监视，正接入边栏、输入与绘制。
- 2026-12-18 [Codex] 接通列表、分组边栏、面包屑、双行表单和图标。编译发现提示色在 shortcut_tokens 中，已按配对的提示背景色修正。
- 2026-12-18 [Codex] 监听测试初次捕获原子替换的重复通知，增加读前后时间戳核对并改由独立子进程写配置。选择器 16 项通过，含隐藏 HWND 软件 D2D、11 主题及图标包。继续复核长标签与最大缩放布局。
- 2026-12-18 09:11 [Codex] 最终版六条指定命令全部退出 0，额外验证帧泵和调度各 7 项。工作树复核完毕，BUG-049 待验收，未改注册或代理。
- 2026-12-18 09:26 [Antigravity] 复核 Codex 改版 diff，加固 `tools/build-dev.ps1` 已加载代理 DLL 无损更新逻辑，完成 `build-dev.ps1` 构建（`OrielFolderDev.exe` `11,397,120 bytes` + `OrielFolderDev.FileDialogProxy.dll` `343,040 bytes`），交付实机验收。
- 2026-12-18 [Codex] 接手桌面反馈 BUG-050 与四项布局交互调整。已有首次移入跟踪和客户区离开处理，共享 frame 先处理非客户区移动。保留 BUG-049 外观同步及此前未提交改动。
- 2026-12-18 [Codex] 先用原代码复现工具栏位置与标题栏悬停残留（14 通过、2 失败）。完成布局、绘制与拖动后首次 18/18 通过，继续验证隐藏 HWND 的实际捕获、地址 EDIT 位移及双击复位。
- 2026-12-18 [Codex] BUG-050 修复空闲底色与移出残留。「当前文件夹」移到取消左侧，菜单向上展开。「新建文件夹」移到地址栏左侧。地址栏与收藏夹、名称列对齐。分隔条可拖动，双击复位。最终四项检查通过，含隐藏 HWND 捕获丢失及 EDIT 位移，560/1200 DIP、三密度及 96/144/192 DPI 布局。Git 状态与接手时相同（0 暂存、74 未暂存、66 未跟踪），未改代理、Shell 或注册。
- 2026-12-18 10:01 [Antigravity] 复核 BUG-050 改动并执行 `tools\build-dev.ps1` 完成最新 Dev 包构建（`OrielFolderDev.exe` `11,399,680 bytes` + `OrielFolderDev.FileDialogProxy.dll` `343,040 bytes`），交付用户实机验收。
- 2026-12-18 [Claude · 2.0.2 BUG-051 子会话] 只读排查 BUG-051（企业微信仍弹系统保存框）。企业微信 5.0.16 主程序 `WXWork.exe` 是 32 位（WOW64、未提权），读不到只注册在 64 位视图的代理，属本任务 design.md 已列明的 32 位限制。未改代码。证据与 A（新增 32 位代理）/ B（写明限制）/ C（注入，不建议）三种方案见 `.trellis/bugs.md` BUG-051，待用户决定。
- 2026-12-19 [Codex Work / S2] BUG-051 已按用户方案 A 接入 Dev x86 构建、双视图与代理本位数清理，实际 x86 构建缺标准库（E0463），未注册或实测。 详见 12-19-s2-dev/handoff.md 和共享登记表。未提交、未发布。
- 2026-12-19 [Codex Work / S2] BUG-051 续修 Dev 脚本目标检测与复制路径，x86、x64 均通过具名导出和私有清单 CoCreateInstance。LNK4104 不影响实测调用。管道自连两端位数均报拒绝访问，未实测双视图注册与 WeCom。待验收（未提交），构建入口与证据见 12-19-s2-dev/handoff.md。
