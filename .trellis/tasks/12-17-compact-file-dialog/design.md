# Technical Design — 自愈式 COM 代理 + 极简紧凑保存/打开对话框

## 1. Architecture & Crate Boundaries

严格遵循 `.trellis/spec/rust/crate-boundaries.md` 与 `unsafe-and-com.md` 的单向依赖与 `unsafe` 边界：

```
oriel-filedlg-proxy (cdylib) ──► oriel-core, windows (=0.58.0), serde_json
oriel-app ──► oriel-ui ──► oriel-render / oriel-fs / oriel-shell ──► oriel-core
```

1. **`crates/oriel-core`（纯逻辑与协议，零 UI 依赖）**：
   - `identity.rs`：`Identity` 新增 `filedlg_proxy_dll_name`（Dev: `"OrielFolderDev.FileDialogProxy.dll"`，Release: `"OrielFolder.FileDialogProxy.dll"`）与 `filedlg_pipe_name`（Dev: `"OrielFolderDev.FileDialog.v1"`，Release: `"OrielFolder.FileDialog.v1"`，自动支持 `instance_scope`）。
   - `file_dialog.rs`：
     - IPC 消息结构：`PickerRequest`（`mode: PickerMode { Save, OpenSingle, OpenMulti, PickFolders }`、`options: u32`、`title: Option<String>`、`ok_label: Option<String>`、`file_name_label: Option<String>`、`initial_folder: Option<PathBuf>`、`initial_file_name: String`、`default_ext: Option<String>`、`file_types: Vec<FileTypeFilter>`、`file_type_index: u32`、`owner_hwnd: isize`）与 `PickerResponse`（`Accepted { paths: Vec<PathBuf>, file_type_index: u32 }`、`Cancelled`、`FallbackToNative { folder: Option<PathBuf>, file_name: String, file_type_index: u32 }`）。
     - 纯函数：通配符筛选器解析与文件名匹配（如 `"*.docx;*.doc"` / `"*.*"`）、保存扩展名补全规则（双引号包裹不补、已有匹配扩展名不重复补、切换筛选器时替换扩展名）、非法文件名字符校验。
   - `cli.rs`：新增 `--file-dialog-picker <pipe_name>`，用于主程序未运行时的按需轻量冷启动单次服务模式。
   - `locales/*.txt`（10 语）：新增紧凑框按钮/标签/提示及「设置 → 高级」开关词条。

2. **`crates/oriel-filedlg-proxy`（新增工作区成员，原生 `cdylib`）**：
   - `Cargo.toml`：`crate-type = ["cdylib", "rlib"]`（`rlib` 便于集成测试直接调用工厂函数验证！），Cargo 输出名 `oriel_filedlg_proxy.dll`，由 `build-dev.ps1` / `build-installer.ps1` / `build-release.ps1` 按 `identity-map.ps1` 复制为 `OrielFolderDev.FileDialogProxy.dll` / `OrielFolder.FileDialogProxy.dll`。
   - **内部 `comdlg32.dll` 聚合与零递归加载**：
     - 使用 `GetSystemDirectoryW` 拼出 `<System32>\comdlg32.dll`，调 `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)` + `GetProcAddress("DllGetClassObject")`，取得系统原生 `IClassFactory` 并实例化 `inner: IFileDialog`（Save 为 `IFileSaveDialog`，Open 为 `IFileOpenDialog`）。
     - 代理对象 `ProxyFileDialog` 使用 `windows::core::implement` 实现 `(IFileSaveDialog, IFileDialog2, IOleWindow, IFileDialogCustomize)`（Save 分支）与 `(IFileOpenDialog, IFileDialog2, IOleWindow, IFileDialogCustomize)`（Open 分支）。
     - 所有 `Set*` 方法一方面更新 `Mutex<DialogState>`，另一方面同步转发给 `self.inner`，确保任何时刻触发回退时 `self.inner` 都拥有宿主的完整配置（包括 `IFileDialogCustomize` 添加的控件、`ClientGuid`、`Advise` 的回调等）。
   - **自愈与回退判定（`Show(hwndOwner)`）**：
     1. 通过 `GetModuleFileNameW(dll_hmodule)` 获取代理 DLL 所在目录，定位同目录 `CURRENT.exe_name`。
     2. **自愈分支**：若同目录主程序文件不存在（`!exe_path.is_file()`），立即调用归属权校验清理函数删除 `HKCU\Software\Classes\CLSID\{C0B4E2F3-...}` 与 `{DC1C5A9C-...}` 下指向本 DLL 的键，然后直接执行 `self.inner.Show(hwndOwner)`（标记本次会话 `delegated_to_inner = true`，后续 `GetResult` / `GetResults` 直接由 `self.inner` 返回）。
     3. **能力边界自动回退分支**：若宿主调用过 `SetFilter(Some(_))`（自定义进程内 `IShellItemFilter` 回调）或显式指定了无文件系统路径（`SIGDN_FILESYSPATH` 失败）的虚拟文件夹，直接执行 `self.inner.Show(hwndOwner)`。
     4. **正常 IPC 与模态等待**：
        - 生成一次性随机/PID+计数器命名管道 `\\.\pipe\OrielFolder[Dev].Picker.<pid>.<seq>`（仅限当前登录用户访问），优先尝试向已运行的 `oriel-hub` 控制管道投递打开请求；若 `oriel-hub` 未运行，则 `CreateProcessW` 启动 `"<exe>" --file-dialog-picker "<session_pipe>"`。
        - 若连接/握手在 `1500 ms` 内未就绪，立即回退 `self.inner.Show(hwndOwner)`。
        - 模态等待期间：若 `hwndOwner` 有效且启用，先 `EnableWindow(hwndOwner, FALSE)`；在等待管道响应句柄时运行 `MsgWaitForMultipleObjectsEx(..., MWMO_INPUTAVAILABLE)` 消息泵处理当前 STA 线程的 `WM_PAINT` / COM 消息，防止宿主界面白屏假死；收到响应后先 `EnableWindow(hwndOwner, TRUE)` 再恢复焦点。
     5. **结果处理**：
        - `FallbackToNative`：将用户在紧凑框内的最新 `folder` / `file_name` / `file_type_index` 写回 `self.inner`，随即调用 `self.inner.Show(hwndOwner)`（`delegated_to_inner = true`）。
        - `Cancelled`：返回 `ERROR_CANCELLED.to_hresult()`。
        - `Accepted`：将路径构造为 `IShellItem`（已存在路径直接 `SHCreateItemFromParsingName(path, None)`；Save 模式尚不存在的目标路径通过实现 `IFileSystemBindData` + `CreateBindCtx` 注册 `STR_FILE_SYS_BIND_DATA` 后调 `SHCreateItemFromParsingName`），更新当前 `file_type_index`，向已通过 `Advise` 注册的 `IFileDialogEvents` 发送 `OnFileOk`；之后 `GetResult` / `GetResults` / `GetFolder` / `GetFileName` / `GetFileTypeIndex` 均返回选定结果。

3. **`crates/oriel-shell::file_dialog_reg`（注册表开关与隔离测试支持）**：
   - 复用 `default_fm::ClassesRoot` 设计模式（支持 `ClassesRoot::current_user_classes()` 与 `ClassesRoot::test_hkcu("Software\\OrielFolderDevTest\\...")`）。
   - 目标键：
     - `{C0B4E2F3-BA21-4773-8DBA-335EC946EB8B}`（`CLSID_FileSaveDialog`）
     - `{DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7}`（`CLSID_FileOpenDialog`）
   - 启用时写入 `<CLSID>\InProcServer32` 默认值为代理 DLL 绝对路径，`ThreadingModel = "Apartment"`；写前校验若已存在非 OrielFolder 代理的第三方 `HKCU` 覆盖则返回冲突错误绝不强行覆盖。
   - 停用/自愈时仅在 `InProcServer32` 默认值文件名忽略大小写匹配当前身份 `filedlg_proxy_dll_name` 时才删除叶键 `InProcServer32`，并在父 `<CLSID>` 为空时删除空父键（绝不递归删除）。
   - `#[cfg(test)]` 下硬性拒绝 `is_system_classes() == true`，确保单元测试永远不会触碰开发者实机 `HKCU\Software\Classes`。

4. **`crates/oriel-ui::window::file_dialog_picker`（极简紧凑 D2D 选择/保存窗口）**：
   - **双入口统一窗口实现**：
     - 热进程模式：`hub::start` 启动 `oriel-filedlg-hub` 管道监听线程；收到代理发来的会话管道名后，为其派生独立 STA UI 线程 `oriel-filedlg-ui`（与 `settings_window` 类似的自包含 D2D + DirectWrite + `frame_pump` 窗口线程，关闭即销毁，不阻塞任何主浏览窗口，也不影响关闭最后一个主窗口 200ms 退出的契约）。
     - 冷启动模式：`main.rs` 识别 `--file-dialog-picker <session_pipe>` 后初始化 `OleInitialize`、主题与字体资源，直接在当前线程运行同一个 `file_dialog_picker::run_session(...)`，完成后立即退出进程。
   - **「一键链接到当前打开的文件夹」数据流**：
     - 热进程内：在 `hub` / 主窗口注册表中读取所有当前打开主窗口的活动标签页（及后台标签页）本地文件系统路径（最近激活的主窗口排第一），点击顶部「当前文件夹」按钮直接跳转到第一项；若有多个不同路径，点击旁侧下拉小箭头弹出菜单供任选。
     - 冷启动模式下（此时主程序原本未运行，自然无已打开窗口）：通过 `FindWindowW` 探测同机另一身份窗口（若有）或将「当前文件夹」按钮置灰并提示“当前没有已打开的 OrielFolder 窗口”。
   - **紧凑布局规格（DIP）**：
     - 默认窗口尺寸：`720 × 460`（最小 `560 × 360`），跟随 `hwndOwner` 所在显示器居中偏上定位，自适应 DPI 与深浅色/自定义主题。
     - **顶栏（`38` DIP）**：`[←] [↑]` + `[可点击面包屑 / 点击切换原生 EDIT 地址框]` + `[📍 当前文件夹 (▾)]` + `[新建文件夹]` + `[原系统框]` + `[×]`。
     - **中区（自适应高度）**：
       - 左栏（`164` DIP）：紧凑收藏夹 + 本地磁盘 + 云盘/网络快捷项（复用 `oriel-core::favorites` 与磁盘列表，垂直平滑滚动）。
       - 右栏（剩余宽度）：紧凑文件列表（列：`名称`、`修改日期`、`大小`，行高 `28` DIP，复用 `oriel-fs` 快速目录读取、系统文件图标缓存，**滚动完全采用主应用同款滑动管线 `views::scroll::Axis` + `window::frame_pump` + 帧前输入排空 + `ValidateRect` 直接绘制，帧数上不封顶，禁止固定定时器锁帧**；按当前选中的 `FileTypeFilter` 过滤文件，目录常显；键盘支持上下键、PageUp/Down、Home/End、Backspace 向上、Enter 进入目录或确认选择、`Ctrl+L`/`Alt+D` 聚焦地址栏、`Alt+N` 聚焦文件名、`Ctrl+Shift+N` 新建文件夹、`Esc` 取消）。
     - **底栏（`64` DIP，紧凑双排/并排栅格）**：
       - 第一行：`文件名:` `[原生 EDIT 输入框]` +（非 `PickFolders` 模式时）`格式:` `[自绘下拉框 Combo]`
       - 第二行（或右侧紧凑区）：状态摘要（如当前筛选器/多选计数） + `[保存 / 打开 / 选择文件夹]`（主强调色按钮） + `[取消]`。

## 2. Compatibility, Risk Mitigation & Rollback

- **防宿主死锁**：COM `IFileDialog::Show` 运行在宿主应用自己的 STA UI 线程上，代理等待紧凑框返回时**绝不能**裸调 `WaitForSingleObject` 阻塞宿主消息队列，必须使用 `MsgWaitForMultipleObjectsEx` 分发宿主重绘与 COM 套间消息，同时用 `EnableWindow(hwndOwner, FALSE)` 阻止用户重入点击宿主窗口。
- **32 位宿主兼容性说明**：一期编译 `x86_64` 代理 DLL（64 位 Windows 下 `HKCU\Software\Classes\CLSID\...\InProcServer32` 由 64 位进程加载；32 位 WOW64 进程读取 `Wow6432Node\CLSID` 仍自动走系统 32 位 `comdlg32.dll` 原生框，天然不崩不报错！）。
- **随时一键回滚**：在「设置 → 高级」关闭开关（或运行卸载 / 删除主程序触发自愈）即可 100% 清除两个 `HKCU` CLSID 键，瞬间恢复系统默认对话框。
