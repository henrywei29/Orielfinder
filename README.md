# OrielFolder

[中文](#中文) · [English](#english) · [下载最新版 / Download](https://github.com/henrywei29/Orielfinder/releases/latest)

## 中文

OrielFolder 是 Windows 10 / 11 上的文件管理器，支持 Miller 列、标签页、多窗格和空格键快速查看。2.x 用 Rust 重新编写，界面直接由 Win32、Direct2D 和 DirectWrite 绘制。

### 下载和安装

1. 打开[最新版 Release](https://github.com/henrywei29/Orielfinder/releases/latest)，下载 `OrielFolder-<版本>-x64-Setup.exe`。
2. 双击运行。程序只为当前用户安装，不需要管理员权限。

系统要求：64 位（x64）Windows 10 2004（内部版本 19041）或更新版本，或 Windows 11。

**提示「Windows 已保护你的电脑」？** 安装包没有代码签名，所以 Windows 会显示未知发布者。请只从本仓库的 Releases 下载，点「更多信息 → 仍要运行」继续。想先核对文件，可以把下面命令的结果和 Release 附带的 `.sha256` 文件对比，不一致就不要运行：

```powershell
Get-FileHash .\OrielFolder-*-x64-Setup.exe -Algorithm SHA256
```

**已经装了 2.x？** 在「设置 → 关于 → 检查更新」里更新，或者直接运行新安装包覆盖。不要先卸载，卸载默认会删除设置和数据。

**还在用 1.x？** 1.x 不会自动升级到 2.x，两者可以同时安装。先在 1.x 里导出配置，再到 2.x 的「设置 → 常规 → 配置备份」导入。

### 主要功能

- **视图**：Miller 列、详细信息、列表、图标，用 `Ctrl+1` 到 `Ctrl+4` 切换；支持排序、分组和批量重命名。
- **标签页和多窗格**：双窗格，或最多 2×2 的平铺、浮动窗格；布局可以存成命名工作区。
- **预览**：按空格键快速查看图片、PDF、Office 文档、代码和音视频；扫描件可以识别文字并复制。
- **文件操作**：本地文件的复制、移动和移到回收站可以撤销，进度可以暂停或取消；暂存架用来临时收集不同文件夹里的文件。
- **压缩包**：直接浏览 ZIP；可以解压 ZIP、7z、RAR、TAR、CAB 等格式，也可以压缩为 ZIP。
- **搜索和整理**：递归搜索、搜索语法、收藏夹、颜色标签和文件夹标签。
- **连接**：FTP、FTPS、SFTP、网络共享、WSL、云盘和 Git 状态。
- **系统集成**（默认关闭）：设为默认文件管理器，或接管其他程序的打开和保存对话框。
- **外观**：浅色、深色和多套配色主题，可以换强调色、字体和图标包；界面有 10 种语言。

Office 版式预览需要本机装有对应的 Microsoft Office 应用。Windows N 版需要先装「媒体功能包」才能预览音视频。每个版本的改动和已知问题见 [Releases](https://github.com/henrywei29/Orielfinder/releases)。

### 隐私

2.x 不收集使用数据，崩溃信息只保存在本机。程序每小时读取一次 GitHub 上的更新清单，不发送设备或用户标识，可以在「设置 → 关于」里关闭。

### 反馈

遇到问题或有建议，请[提交 Issue](https://github.com/henrywei29/Orielfinder/issues)，并写上「设置 → 关于」里显示的版本号和你的 Windows 版本。

### 源代码

| 分支 | 内容 |
|---|---|
| [`rewrite/v2`](https://github.com/henrywei29/Orielfinder/tree/rewrite/v2) | 2.x 的 Rust 源码，目前在这里开发 |
| `main`（当前页面） | 1.x 的 WinUI 3 / .NET 8 源码，已停止开发 |

### 许可证和来源

OrielFolder 以 [GPL-3.0](LICENSE) 发布，UnRAR 例外条款见 [LICENSE.md](LICENSE.md)。第三方组件的许可证，1.x 见 [OpenSourceLicenses.md](OpenSourceLicenses.md)，2.x 见 [`assets/licenses`](https://github.com/henrywei29/Orielfinder/tree/rewrite/v2/assets/licenses)。

1.x 修改自 LumiBear Studio 的 GPL-3.0 项目 [SPAN Finder](https://github.com/LumiBearStudio/SpanFinder)，压缩功能使用同一作者的 [OtterZip](https://github.com/LumiBearStudio/OtterZip)。OrielFolder 是独立维护的项目，与 LumiBear Studio 没有隶属关系。

---

## English

OrielFolder is a file manager for Windows 10 and 11 with Miller columns, tabs, multiple panes and Quick Look on the Space key. Version 2.x is a rewrite in Rust that draws its interface directly with Win32, Direct2D and DirectWrite.

### Download and install

1. Open the [latest release](https://github.com/henrywei29/Orielfinder/releases/latest) and download `OrielFolder-<version>-x64-Setup.exe`.
2. Run it. It installs for the current user only and does not need administrator rights.

Requires 64-bit (x64) Windows 10 version 2004 (build 19041) or later, or Windows 11.

**Seeing "Windows protected your PC"?** The installer is not code-signed, so Windows reports an unknown publisher. Download it only from this repository's Releases, then choose **More info → Run anyway**. To check the file first, compare the output of this command with the `.sha256` file attached to the release, and do not run the installer if they differ:

```powershell
Get-FileHash .\OrielFolder-*-x64-Setup.exe -Algorithm SHA256
```

**Already on 2.x?** Update from **Settings → About → Check for updates**, or run the new installer over the existing version. Do not uninstall first: uninstalling deletes your settings and data by default.

**Still on 1.x?** 1.x does not upgrade itself to 2.x, and the two can be installed side by side. Export your configuration in 1.x, then import it in 2.x under **Settings → General → Configuration backup**.

### Features

- **Views**: Miller columns, details, list and icons, switched with `Ctrl+1` to `Ctrl+4`; sorting, grouping and batch rename.
- **Tabs and panes**: dual pane, or up to 2×2 tiled or floating panes; save a layout as a named workspace.
- **Preview**: press Space for a quick look at images, PDFs, Office documents, code, audio and video; text in scanned pages can be recognized and copied.
- **File operations**: undo for local copies, moves and deletions to the Recycle Bin; pause or cancel long operations; the Shelf collects files from different folders.
- **Archives**: browse ZIP files in place; extract ZIP, 7z, RAR, TAR, CAB and more; compress to ZIP.
- **Search and organize**: recursive search with query syntax, favorites, color tags and folder tags.
- **Connections**: FTP, FTPS, SFTP, network shares, WSL, cloud drives and Git status.
- **System integration** (off by default): set OrielFolder as the default file manager, or use it for other apps' Open and Save dialogs.
- **Appearance**: light, dark and several color themes, with a choice of accent color, fonts and icon packs; 10 interface languages.

Office layout preview needs the matching Microsoft Office app installed. Windows N editions need the Media Feature Pack to preview audio and video. See [Releases](https://github.com/henrywei29/Orielfinder/releases) for what changed in each version and its known issues.

### Privacy

2.x collects no usage data, and crash information stays on your computer. The app reads an update manifest from GitHub once an hour without sending any device or user identifier. You can turn this off in **Settings → About**.

### Feedback

To report a problem or suggest something, [open an issue](https://github.com/henrywei29/Orielfinder/issues). Include the version shown in **Settings → About** and your Windows version.

### Source code

| Branch | Contents |
|---|---|
| [`rewrite/v2`](https://github.com/henrywei29/Orielfinder/tree/rewrite/v2) | Rust source for 2.x, where development happens |
| `main` (this page) | WinUI 3 / .NET 8 source for 1.x, no longer developed |

### License and origin

OrielFolder is released under [GPL-3.0](LICENSE); see [LICENSE.md](LICENSE.md) for the UnRAR exception. Third-party licenses are listed in [OpenSourceLicenses.md](OpenSourceLicenses.md) for 1.x and in [`assets/licenses`](https://github.com/henrywei29/Orielfinder/tree/rewrite/v2/assets/licenses) for 2.x.

1.x is a modified version of [SPAN Finder](https://github.com/LumiBearStudio/SpanFinder), a GPL-3.0 project by LumiBear Studio, and archive support uses [OtterZip](https://github.com/LumiBearStudio/OtterZip) by the same author. OrielFolder is maintained independently and is not affiliated with LumiBear Studio.
