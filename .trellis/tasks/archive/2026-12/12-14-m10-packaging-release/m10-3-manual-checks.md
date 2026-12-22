# M10.3 手测清单：安装向导里的三个弹窗（Dev 测试包）

自动化实测已经覆盖了静默模式下的全部行为，结果见 `D:\codex\m10-3\live\`。这份清单只测**界面模式下才会弹出的窗口**：文案、默认按钮，以及点了以后的结果。大约需要 10 分钟。

用到的文件：
- 2.0.0 包：`D:\codex\m10-3\out\OrielFolderDev-2.0.0-x64-Setup.exe`
- 2.0.1 包：`D:\codex\m10-3\out\OrielFolderDev-2.0.1-x64-Setup.exe`
- 隔离启动脚本：`D:\codex\m10-3\manual-launch.ps1`

注意：
- Dev 包只认用作用域 m10test 启动的测试实例，**不会关闭你平时用的 OrielFolder Dev**。数据只会清理 `D:\codex\m10-3\lad`，不碰真实的 `%LOCALAPPDATA%\OrielFolderDev`。
- 安装目录用向导默认的 `%LOCALAPPDATA%\Programs\OrielFolder Dev` 或改成 `D:\codex\m10-3\install-manual` 都可以，启动脚本会自己找到。

## 1. 安装，然后在运行中升级（关闭提醒）
1. 双击 2.0.0 包，目录保持默认即可，不勾"创建桌面快捷方式"，装完不勾"启动"。（如果你已经装好了，这一步跳过。）
2. 在 PowerShell 里启动测试实例：
   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File D:\codex\m10-3\manual-launch.ps1
   ```
   窗口出来后，可以点一次关闭，让它缩到托盘。
3. 双击 2.0.1 包，一路点到"安装"。**预期**：弹出"OrielFolder 正在运行，继续将关闭它和附带程序"之类的提醒。
   - 先点"否"：应提示"请手动退出 OrielFolder 后重试"，不会继续安装，程序还在运行。
   - 再运行一次 2.0.1 包并点"是"：程序退出，托盘图标消失，然后完成升级。在 设置 → 应用 里，"OrielFolder Dev" 的版本应显示 2.0.1。

## 2. 降级警告
1. 双击 2.0.0 包。**预期**：在安装界面出现之前，先弹出降级警告，内容提到"已安装 2.0.1，要装的是 2.0.0"，**默认按钮是"否"**（直接按回车就是"否"）。
2. 点"否"：安装程序退出，版本仍是 2.0.1。

## 3. 卸载：关闭提醒 + 删除数据的询问
1. 再运行一次启动脚本（第 1 步第 2 条命令）。
2. 打开 设置 → 应用 → "OrielFolder Dev" → 卸载，或者直接运行安装目录里的 `unins000.exe`（默认是 `%USERPROFILE%\AppData\Local\Programs\OrielFolder Dev\unins000.exe`）。
   - **预期**：先弹关闭提醒（卸载用的文案），点"是"后程序退出。
   - 接着是 Inno 自带的"确定要卸载吗"，点"是"。
   - **预期**：弹出"是否同时删除 OrielFolder 的所有数据……"，**默认按钮是"是"**。点"是"后，`D:\codex\m10-3\lad\OrielFolderDev` 整个被删掉。
3. 想看"保留数据"的效果，可以再装一次、启动一次、再卸载，这次在询问里点"否"。**预期**：缩略图缓存和索引被删除，设置等数据保留，最后提示数据保留在 `D:\codex\m10-3\lad\OrielFolderDev`。

## 已知的小问题（不影响结果）
- 卸载时，关闭提醒出现在 Inno 的"确定要卸载吗"**之前**。如果你在后面这个确认框里点了"否"，程序已经被关掉了。原因是 Inno 在卸载最开始就要检查程序是否在运行。要改的话，可以把关闭逻辑挪到确认之后，告诉我就行。

测完在 设置 → 应用 里把 "OrielFolder Dev" 卸载掉就行，测试目录不需要清理。
