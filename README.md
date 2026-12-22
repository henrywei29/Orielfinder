<div align="center">

<img src=".github/readme/icon.png" width="112" alt="OrielFolder 图标">

# OrielFolder

**Windows 上的分栏文件管理器：每一层文件夹都看得见，按空格键就能预览。**

[![最新版本](https://img.shields.io/github/v/release/henrywei29/Orielfinder?label=%E6%9C%80%E6%96%B0%E7%89%88%E6%9C%AC&color=2f7de1)](https://github.com/henrywei29/Orielfinder/releases/latest)
[![Stars](https://img.shields.io/github/stars/henrywei29/Orielfinder?color=f0a92e)](https://github.com/henrywei29/Orielfinder/stargazers)
![Windows 10 | 11](https://img.shields.io/badge/Windows-10%20%7C%2011-2f7de1)
[![GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-4c9a6a)](LICENSE)

**中文** · [English](README.en.md)

</div>

<p align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/readme/zh/hero-dark.webp">
  <img src=".github/readme/zh/hero-light.webp" alt="OrielFolder 主窗口：左边是侧边栏，中间三列依次是文件夹、子文件夹和照片，右边是照片预览">
</picture>
</p>

<div align="center">

[![下载 OrielFolder](https://img.shields.io/badge/%E4%B8%8B%E8%BD%BD%20OrielFolder-Windows%20x64-2f7de1?style=for-the-badge)](https://github.com/henrywei29/Orielfinder/releases/latest)

免费开源 · 安装包约 23 MB · 不需要管理员权限 · [安装说明](#安装)

<table>
  <tr>
    <td align="center" width="25%"><b>约 0.13 秒</b><br>从启动到看到文件</td>
    <td align="center" width="25%"><b>约 30 MB</b><br>刚打开时的内存</td>
    <td align="center" width="25%"><b>约 8 倍</b><br>复制 1 万个小文件的速度，对比 Windows 系统复制</td>
    <td align="center" width="25%"><b>0</b><br>使用数据收集</td>
  </tr>
</table>

<sub>前三项是在开发者的一台笔记本上实测的，<a href="#性能数据">测试条件见下方</a>。</sub>

</div>

## 为什么用它

- **不会在文件夹里迷路。** 点开一个文件夹，内容出现在右边的新一列，上一层还留在原处。
- **不用打开软件就能看。** 图片、PDF、Office 文档、代码、压缩包，选中后按空格键就能预览。
- **大量小文件复制得快。** 可以暂停、继续、取消，复制错了按 `Ctrl+Z` 撤销。
- **一个窗口做完整理。** 多窗格、标签页、暂存架、批量重命名和颜色标签都在里面。
- **不打扰你。** 没有广告，不用注册账号，不收集使用数据。

## 功能一览

<table>
  <tr>
    <td width="50%" valign="top">
      <img src=".github/readme/zh/quick-look.webp" alt="快速查看窗口里的一张极光照片"><br>
      <b>空格键快速查看</b><br>
      不离开当前文件夹就能看大图，左右方向键切换上一个和下一个。
    </td>
    <td width="50%" valign="top">
      <img src=".github/readme/zh/panes.webp" alt="2×2 四个窗格，分别用不同视图显示四个文件夹"><br>
      <b>多窗格</b><br>
      双窗格、2×2 平铺或浮动窗格。每格有自己的路径和视图，常用布局可以存成工作区。
    </td>
  </tr>
  <tr>
    <td valign="top">
      <img src=".github/readme/zh/documents.webp" alt="右侧预览面板显示一份 PDF"><br>
      <b>文档预览和批注</b><br>
      翻看 PDF 和 Office 文档，用画笔、荧光笔、文字和马赛克做标记，另存为新的 PDF，不改原文件。
    </td>
    <td valign="top">
      <img src=".github/readme/zh/ocr.webp" alt="扫描收据上的文字被选中"><br>
      <b>复制扫描件里的文字</b><br>
      图片和扫描版 PDF 会自动识别文字，像普通文本一样选中、复制。
    </td>
  </tr>
  <tr>
    <td valign="top">
      <img src=".github/readme/zh/search.webp" alt="搜索 kind:image 列出所有子文件夹里的图片"><br>
      <b>按条件搜索</b><br>
      <code>kind:image size:&gt;5MB date:thisweek</code> 这样写，就能按类型、大小、日期、扩展名和内容查找。
    </td>
    <td valign="top">
      <img src=".github/readme/zh/archive.webp" alt="直接浏览 ZIP 里的文件并预览图片"><br>
      <b>像文件夹一样打开压缩包</b><br>
      ZIP、7z 和 RAR 不解压就能浏览和预览，也能只复制需要的那几个文件。加密的压缩包可以直接输入密码。
    </td>
  </tr>
  <tr>
    <td valign="top">
      <img src=".github/readme/zh/operations.webp" alt="右下角的进度卡片，两个复制任务，其中一个已暂停"><br>
      <b>看得清的复制进度</b><br>
      显示速度和剩余时间，每个任务可以单独暂停或取消。
    </td>
    <td valign="top">
      <img src=".github/readme/zh/batch-rename.webp" alt="批量重命名窗口，下方列出改名前后的对照"><br>
      <b>批量重命名</b><br>
      查找替换、加前后缀、编号，支持正则表达式。改之前先看到结果，改完也能撤销。
    </td>
  </tr>
  <tr>
    <td valign="top">
      <img src=".github/readme/zh/shelf.webp" alt="右侧暂存架里放着四张海报"><br>
      <b>暂存架</b><br>
      先把不同文件夹里的文件放在一起，再到目标位置一次移动或复制过去。
    </td>
    <td valign="top">
      <img src=".github/readme/zh/git.webp" alt="代码文件夹显示 Git 状态徽标、分支和代码预览"><br>
      <b>Git 状态</b><br>
      直接看到哪些文件改过、当前分支和文件的最后一次提交，代码预览带语法高亮。需要本机装有 Git。
    </td>
  </tr>
  <tr>
    <td colspan="2" valign="top">
      <img src=".github/readme/zh/themes.webp" alt="同一个窗口拼接展示五种主题"><br>
      <b>11 种主题选择</b><br>
      跟随系统、浅色、深色，以及 Solarized Light、Nord、One Dark、Dracula、Tokyo Night、Catppuccin、Gruvbox、Monokai。强调色、字体、图标包和行间距也能换。
    </td>
  </tr>
</table>

<sub>截图来自开发版，里面的文件都是演示用的。主题图由五张截图拼成。</sub>

### 全部功能

| 类别 | 内容 |
|---|---|
| **视图** | 分栏（Miller 列）、详细信息、列表、四种大小的图标；排序、分组、文件夹大小、当前文件夹筛选 |
| **标签页和窗口** | 多标签、多窗口、双窗格、平铺和浮动窗格、命名工作区；关闭主窗口后可以保留标签 |
| **预览** | 图片、HEIC 照片 ¹、PDF、Office、Markdown、CSV、代码、字体、音频和视频 ²；缩放、旋转、批注、文字识别 |
| **文件操作** | 复制、移动、回收站、撤销和重做、同名文件处理、批量重命名、创建副本、粘贴为快捷方式、操作日志 |
| **压缩包** | 直接浏览 ZIP、7z、RAR，包括加密的和压缩包里的压缩包；解压 ZIP、7z、RAR、TAR、GZ、BZ2、XZ、CAB；压缩为 ZIP；旧 ZIP 中文文件名乱码可以手动选编码 |
| **搜索** | 包含子文件夹的搜索，条件 `kind:` `size:` `ext:` `date:` `content:`，通配符 `*` 和 `?`，后台索引（可关闭） |
| **整理** | 7 种颜色标签（可改名，不修改文件本身）、收藏夹、暂存架 |
| **连接** | FTP、FTPS、SFTP、网络共享、WSL ³；识别 OneDrive、iCloud、Dropbox 等云盘并显示同步状态 |
| **接管系统** | 设为默认文件管理器、接管资源管理器新开的窗口、把其他软件的打开和保存对话框换成 OrielFolder 的。三项都默认关闭，随时可以关掉还原 |
| **个性化** | 主题、强调色、字体、图标包、应用图标、行间距；快捷键可以自定义；设置可以导出和导入 |
| **语言** | 简体中文、繁體中文、English、日本語、한국어、Deutsch、Español、Français、Polski、Português (Brasil) |

<sub>¹ 预览 HEIC 照片需要电脑上装有 HEVC 解码组件。<br>
² 2.0.0 到 2.0.2 预览音频或视频时可能闪退，请更新到最新版。Windows N 版还需要先装「媒体功能包」。Office 预览需要本机装有对应的 Microsoft Office 应用。<br>
³ WSL 还没有在装有 Linux 发行版的电脑上测试过，遇到问题请反馈。</sub>

<details>
<summary><b>常用快捷键</b></summary>

| 按键 | 作用 |
|---|---|
| `空格` | 快速查看 |
| `←` `→` | 在分栏之间移动 |
| `Ctrl+1` … `Ctrl+4` | 分栏、详细信息、列表、图标 |
| `Ctrl+T` / `Ctrl+W` | 新建 / 关闭标签页 |
| `Ctrl+Shift+E` | 打开或关闭多窗格 |
| `F6` | 切换窗格 |
| `Ctrl+Shift+P` | 打开或关闭预览面板 |
| `Ctrl+F` | 搜索 |
| `Ctrl+Shift+F` | 筛选当前文件夹 |
| `Ctrl+B` / `Ctrl+Shift+B` | 打开暂存架 / 把选中的文件放进去 |
| `F2` | 重命名；选中多个文件时批量重命名 |
| `Ctrl+Z` / `Ctrl+Y` | 撤销 / 重做 |
| `Ctrl+Shift+S` / `Ctrl+Shift+W` | 保存 / 打开工作区 |
| `F1` | 查看全部快捷键 |

平铺和浮动窗格在「设置 → 常规 → 窗格布局」里切换。

</details>

## 安装

1. 打开[最新版 Release](https://github.com/henrywei29/Orielfinder/releases/latest)，下载 `OrielFolder-<版本>-x64-Setup.exe`。
2. 双击运行。程序只为当前用户安装，不需要管理员权限。

系统要求：64 位（x64）Windows 10 2004（内部版本 19041）或更新版本，或 Windows 11。

**提示「Windows 已保护你的电脑」？** 安装包没有代码签名，所以 Windows 会显示未知发布者。请只从本仓库的 Releases 下载，点「更多信息 → 仍要运行」继续。

<details>
<summary>安装前核对文件</summary>

把下面命令的结果和 Release 附带的 `.sha256` 文件对比，不一致就不要运行：

```powershell
Get-FileHash .\OrielFolder-*-x64-Setup.exe -Algorithm SHA256
```

</details>

**已经装了 2.x？** 在「设置 → 关于 → 检查更新」里更新，或者直接运行新安装包覆盖。不要先卸载，卸载默认会删除设置和数据。

**还在用 1.x？** 1.x 不会自动升级到 2.x，两者可以同时安装。先在 1.x 里导出配置，再到 2.x 的「设置 → 常规 → 配置备份」导入。

## 性能数据

2.x 用 Rust 重新编写，界面直接由 Win32、Direct2D 和 DirectWrite 绘制。

| 项目 | OrielFolder | Windows 系统复制 |
|---|---|---|
| 启动到显示第一个文件列表 | 127 毫秒 | |
| 首屏内存（主进程工作集） | 29.9 MiB | |
| 复制 1 万个小文件（共 169 MB） | 4.0 秒 | 33.1 秒 |
| 在同一磁盘移动含 1 万个文件的文件夹 | 0.04 秒 | 0.17 秒 |
| 复制一个 2 GiB 的文件 | 0.59 秒 | 0.57 秒 |

<sub>开发过程中的内部测试，不是第三方评测：i7-13650HX、32 GB 内存、NVMe 固态硬盘、Windows 11。启动和内存测于 2026 年 12 月（2.0.0 发布前），内存是还没加载缩略图时的数值；复制和移动测于 2026 年 11 月，取 3 次的中位数，安全软件保持开启。「Windows 系统复制」指系统的 IFileOperation 接口。你的电脑上结果会不同。</sub>

## 隐私

2.x 不收集使用数据，崩溃信息只保存在本机。程序每小时读取一次 GitHub 上的更新清单，不发送设备或用户标识，可以在「设置 → 关于」里关闭。

## 路线图

<p align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/henrywei29/Orielfinder/roadmap/roadmap-zh-dark.svg">
  <img src="https://raw.githubusercontent.com/henrywei29/Orielfinder/roadmap/roadmap-zh-light.svg" alt="OrielFolder 路线图。已发布 2.0.3：直接打开 7z 和 RAR、预览 HEIC 照片、预览音频和视频不再闪退、删除更稳妥、更新更可靠。计划中：推荐设置、下载文件自动归类、主页显示近期访问、侧边栏拖动排序、窄窗口的工具栏">
</picture>
</p>

想先要哪一项，或者有新的想法，欢迎[提 Issue](https://github.com/henrywei29/Orielfinder/issues/new/choose) 告诉我们。

## 反馈

遇到问题或有建议，请[提交 Issue](https://github.com/henrywei29/Orielfinder/issues)，并写上「设置 → 关于」里显示的版本号和你的 Windows 版本。每个版本的改动和已知问题见 [Releases](https://github.com/henrywei29/Orielfinder/releases)。

觉得好用的话，欢迎点一个 Star，让更多人看到它。

## 源代码

| 分支 | 内容 |
|---|---|
| [`rewrite/v2`](https://github.com/henrywei29/Orielfinder/tree/rewrite/v2) | 2.x 的 Rust 源码，目前在这里开发 |
| `main`（当前页面） | 1.x 的 WinUI 3 / .NET 8 源码，已停止开发 |

## 许可证和来源

OrielFolder 以 [GPL-3.0](LICENSE) 发布，UnRAR 例外条款见 [LICENSE.md](LICENSE.md)。第三方组件的许可证，1.x 见 [OpenSourceLicenses.md](OpenSourceLicenses.md)，2.x 见 [`assets/licenses`](https://github.com/henrywei29/Orielfinder/tree/rewrite/v2/assets/licenses)。

1.x 修改自 LumiBear Studio 的 GPL-3.0 项目 [SPAN Finder](https://github.com/LumiBearStudio/SpanFinder)，压缩功能使用同一作者的 [OtterZip](https://github.com/LumiBearStudio/OtterZip)。OrielFolder 是独立维护的项目，与 LumiBear Studio 没有隶属关系。
