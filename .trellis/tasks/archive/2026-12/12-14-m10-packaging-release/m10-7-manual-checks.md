# M10.7 人工清单（M10 总验收）

大约需要 40–60 分钟。请按 A → B → C → D → E 的顺序做。每一节做完，记下"通过"，或者写下看到的问题。做完后告诉我"做完了"，并附上各节的结果。

## 用到的文件（全部是绝对路径）

| 用途 | 路径 |
|---|---|
| 本清单 | `D:\codex\m10-7\m10-7-manual-checks.md` |
| 准备测试文件 | `D:\codex\m10-7\manual\prepare.ps1` |
| 隔离启动测试实例 | `D:\codex\m10-7\manual\launch.ps1` |
| 核对结果（只读） | `D:\codex\m10-7\manual\verify.ps1` |
| 清理 | `D:\codex\m10-7\manual\cleanup.ps1` |
| 2.0.0 安装包 | `D:\codex\m10-4\out\OrielFolderDev-2.0.0-x64-Setup.exe` |
| 2.0.1 安装包（只用于一键更新，由本机测试服务器提供） | `D:\codex\m10-4\out\OrielFolderDev-2.0.1-x64-Setup.exe` |
| 拖动采样 | `D:\codex\Orielfolder-dev\window-drag-stutter-20261106\drag-sampler.ps1` |

这两个安装包是 M10.4 编的，和 M10.3 的安装包出自同一份 `.iss`，是最新的一次编译。M10.4 之后只改过测试代码。

## 安全说明

- **只用 `launch.ps1` 启动测试实例。** 安装结束页如果有"运行 OrielFolder Dev"的勾选，请取消；开始菜单和桌面上的 "OrielFolder Dev" 快捷方式也不要点。这些方式启动的程序会用你真实的 Dev 数据。
- 测试实例的作用域是 m10test，数据放在 `D:\codex\m10-4\lad`（M10.4 测试包规定的清理位置）。它不会关闭或影响你平时用的 OrielFolder Dev。
- 一键更新只连本机的 `http://127.0.0.1:18764`，不会联网。
- 06-008 会在 C: 建一个临时文件夹 `C:\m10-7-xvol`（你已同意），最后用 `cleanup.ps1` 删除。
- 开机启动里那个孤立的值 `StartupApproved\Run\OrielFolderDev`，我已经备份到 `D:\codex\m10-7\startupapproved-backup.txt`。你做完后，我来核对，有变化就按原样恢复。

## 0. 准备（1 分钟）

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File D:\codex\m10-7\manual\prepare.ps1
```

这一步会在 `D:\codex\m10-7\` 下建样例文件，在 `xvol-src` 下建大约 8.3 GB 的移动测试文件，然后建 `C:\m10-7-xvol`。

## A. 安装 → 一键更新（§4.3 M10：安装、升级）

1. **安装 2.0.0**：双击 2.0.0 安装包。
   - **预期**：向导是中文（跟随系统语言，不弹语言选择框）；按用户安装，不需要管理员；默认目录是 `%LOCALAPPDATA%\Programs\OrielFolder Dev`；有"创建桌面快捷方式"可选项。
   - 结束页**不要**勾选运行。
   - 装完以后，在 设置 → 应用 里能看到 "OrielFolder Dev"，版本 2.0.0。
2. **14-011 许可证**：
   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File D:\codex\m10-7\manual\verify.ps1 -Part licenses
   ```
   **预期**：最后一行是"结果：PASS"。也可以打开安装目录下的 `Licenses` 文件夹看一眼。
3. **一键更新到 2.0.1**：先启动测试实例，同时启动本机更新服务器：
   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File D:\codex\m10-7\manual\launch.ps1 -Update
   ```
   - 窗口出来以后，打开 设置 → 关于 → "检查更新"。
   - **预期**：显示有新版本 2.0.1，以及更新说明"本机测试版本 2.0.1"。
   - 点下载，下载完成后点安装，在关闭确认里点"是"。
   - **预期**：程序关闭，后台静默安装，程序自动重新打开。关于页显示 2.0.1；设置 → 应用 里也是 2.0.1。
   - 启动脚本的窗口会显示旧进程的退出码。
4. **退出**：右键托盘图标，选"退出"。

## B. §4.4 回归基线（用 2.0.1 测试实例）

先启动一个普通的测试实例（这次不带 `-Update`）：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File D:\codex\m10-7\manual\launch.ps1
```

| # | 怎么做 | 应该看到 |
|---|---|---|
| 1 | 鼠标悬停在最大化按钮上 1–2 秒；再悬停到关闭按钮上 | 弹出 Win11 贴靠布局；关闭按钮变红 |
| 2 | 右键标题栏空白处 | 弹出系统菜单（还原 / 最小化 / 关闭） |
| 3 | 拖动测速：先运行 `powershell -NoProfile -ExecutionPolicy Bypass -File D:\codex\Orielfolder-dev\window-drag-stutter-20261106\drag-sampler.ps1 -Seconds 40 -Out D:\codex\m10-7\manual\drag-dev`，然后按住 Dev 窗口标题栏连续拖动约 20 秒。再开一个资源管理器窗口，把 `-Out` 换成 `D:\codex\m10-7\manual\drag-explorer` 重做一遍 | 拖动跟手，没有卡顿。数据由我来分析 |
| 4 | 如果有两块缩放不同的屏幕（例如 150% 和 200%），把窗口在两块屏之间来回拖 | 清晰，大小正确，不闪烁。没有这种屏幕就记"无设备" |
| 5 | 选中 `Readme.txt` 按 F2，用微软拼音输入几个字；再按 Ctrl+L，在地址栏里用拼音输入 | 候选窗紧贴输入框；按 Esc 能清掉拼音 |
| 6 | 分别用右键、`Shift+F10`、菜单键对文件弹出菜单 | 原生菜单只弹一次，子菜单有图标；执行一个不会改动文件的命令（例如"复制为路径"），命令生效 |
| 7 | 在样例文件夹 `D:\codex\m10-7\sample` 和资源管理器之间双向拖放文件，再双向复制粘贴 | 有拖动预览图；不按 Shift 拖进来是"复制"；源文件还在 |
| 8 | 在 Dev 窗口里按 `Ctrl+F9`（调试注入设备丢失） | 画面闪一下后自动恢复，不黑屏 |
| 9 | 最后做这一项：先在 设置 → 常规 里关掉"关闭到托盘"，再点窗口的关闭按钮 | 窗口立刻消失。启动脚本窗口显示"退出码 0；关闭 → 退出 xx ms"，应该 ≤200 |
| 10 | 冷启动 5 次，首屏 ≤200 ms | 不用手测：由自动配对性能测量覆盖（结果写在验收记录里） |

第 9 项做完程序会退出。C、D 两节要先再运行一次启动脚本（不带 `-Update`）。

## C. 06-008 真实跨盘移动（D: → C:）

1. 在测试实例的地址栏（Ctrl+L）输入 `D:\codex\m10-7\xvol-src`。选中 `move-ok` 文件夹，按 Ctrl+X；再进入 `C:\m10-7-xvol`，按 Ctrl+V。
   - **预期**：出现进度，然后完成。`C:\m10-7-xvol\move-ok` 里有 200 个文件，`xvol-src` 里的 `move-ok` 消失。
2. 回到 `D:\codex\m10-7\xvol-src`，选中 `move-cancel`，按 Ctrl+X，再到 `C:\m10-7-xvol` 按 Ctrl+V。趁那个 8 GB 文件还在复制时（几秒钟），在进度里点"取消"。
   - **预期**：操作停止。C: 上没有留下半截的大文件；D: 上没移完的源文件还在。
   - 如果来不及取消就已经移完了，告诉我，我把文件换大一些。
3. 核对：
   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File D:\codex\m10-7\manual\verify.ps1 -Part xvol
   ```
   **预期**：最后一行是"结果：PASS"。

## D. 06-052 从 Outlook 粘贴虚拟文件

用你已登录的 Outlook（经典版 Outlook）。测试实例打开 `D:\codex\m10-7\paste` 这个文件夹。

1. 在 Outlook 里打开一封带附件的邮件，右键附件选"复制"，切到测试实例的窗口，按 Ctrl+V。
   - **预期**：附件以原来的文件名出现在 `paste` 里，双击能正常打开。
2. 再按一次 Ctrl+V。
   - **预期**：多出一个自动编号的同名文件（例如 `名字 (2).pdf`），原来的文件没有被覆盖。
3. 在 Outlook 的邮件列表里选中一封邮件，按 Ctrl+C，到测试实例里按 Ctrl+V。
   - **预期**：出现一个以邮件主题命名的 `.msg` 文件。
4. （只看现象）把一封邮件从 Outlook 直接拖进测试实例。
   - 按 M4.6 的设计，只含虚拟文件的拖放会被拒绝，看到拒绝就是正常的；如果拖进来了也告诉我。
5. 核对：
   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File D:\codex\m10-7\manual\verify.ps1 -Part outlook
   ```
   粘贴进来的是你自己的邮件内容，只留在本机，我不会上传到任何地方。测完你可以自己删掉 `D:\codex\m10-7\paste`。

## E. 卸载（§4.3 M10：卸载）+ 清理

1. 测试实例保持运行。打开 设置 → 应用 → "OrielFolder Dev" → 卸载。
   - **预期**：先弹出关闭提醒，点"是"，程序退出。接着是 Inno 的"确定要卸载吗"，点"是"。然后询问"是否同时删除 OrielFolder 的所有数据"，**默认按钮是"是"**，点"是"。
   - 卸载结束后，安装目录和 `D:\codex\m10-4\lad\OrielFolderDev` 都应该没有了；设置 → 应用 里没有 "OrielFolder Dev"；开始菜单里没有 "OrielFolder Dev"。
   - 已知小问题（M10.3 起就有）：关闭提醒出现在 Inno 的"确定要卸载吗"**之前**。
2. 清理：
   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File D:\codex\m10-7\manual\cleanup.ps1
   ```
   会停掉本机更新服务器，删除 `C:\m10-7-xvol` 和 `D:\codex\m10-7\xvol-src`。

做完告诉我。我会核对卸载有没有留下注册表、快捷方式或文件，并恢复开机启动的孤立值。

## 不需要你手测的项（只列结论）

- **跨显卡移动窗口**：M10.5 已测，功能达标；切屏卡顿已登记 PR-M10-1，正式版后修。
- **TDR**：本机做真实 TDR 会整机挂起，已推迟到有其他机器时再测；设备丢失恢复由第 B 节第 8 项的调试注入覆盖。
- **第二台机器上跑全部性能测试**：M10.5 按你的决定，用同机 4 个小核近似，多项超预算已登记 PR-M10-3。
- **10-026 真实 WSL 发行版**：你已决定推迟到正式版后。
