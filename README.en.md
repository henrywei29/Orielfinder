<div align="center">

<img src=".github/readme/icon.png" width="112" alt="OrielFolder icon">

# OrielFolder

**A column-based file manager for Windows. See every folder level at once, and press Space to preview.**

[![Latest release](https://img.shields.io/github/v/release/henrywei29/Orielfinder?label=release&color=2f7de1)](https://github.com/henrywei29/Orielfinder/releases/latest)
[![Stars](https://img.shields.io/github/stars/henrywei29/Orielfinder?color=f0a92e)](https://github.com/henrywei29/Orielfinder/stargazers)
![Windows 10 | 11](https://img.shields.io/badge/Windows-10%20%7C%2011-2f7de1)
[![GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-4c9a6a)](LICENSE)

[中文](README.md) · **English**

</div>

<p align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/readme/en/hero-dark.webp">
  <img src=".github/readme/en/hero-light.webp" alt="OrielFolder main window: sidebar on the left, three columns with folders, subfolders and photos, and a photo preview on the right">
</picture>
</p>

<div align="center">

[![Download OrielFolder](https://img.shields.io/badge/Download%20OrielFolder-Windows%20x64-2f7de1?style=for-the-badge)](https://github.com/henrywei29/Orielfinder/releases/latest)

Free and open source · 24 MB installer · No administrator rights needed · [How to install](#install)

<table>
  <tr>
    <td align="center" width="25%"><b>About 0.13 s</b><br>from launch to seeing your files</td>
    <td align="center" width="25%"><b>About 30 MB</b><br>of memory right after opening</td>
    <td align="center" width="25%"><b>About 8×</b><br>as fast as Windows system copy with 10,000 small files</td>
    <td align="center" width="25%"><b>0</b><br>usage data collected</td>
  </tr>
</table>

<sub>The first three were measured on one of the developer's laptops. <a href="#performance">See the test conditions below</a>.</sub>

</div>

## Why use it

- **You don't get lost in folders.** Open a folder and its contents appear in a new column on the right, while the level above stays in place.
- **You can look without opening an app.** Select an image, PDF, Office document, code file or archive and press Space.
- **You can search from anywhere.** Double-press `Ctrl` while you're in another app to find files, apps and Windows settings, including files on cloud and external drives. Turn it on in **Settings → Search**.
- **Downloads land in the right place.** Use the built-in queue, or let it take over downloads from Chrome and Edge and sort them into a folder for each site.
- **It copies lots of small files quickly.** Pause, resume or cancel at any time, and press `Ctrl+Z` if you copied the wrong thing.
- **You can sort things out in one window.** Panes, tabs, the Shelf, batch rename and colour labels are all built in.
- **It leaves you alone.** No ads, no account, no usage data collected.

## Features

<table>
  <tr>
    <td width="50%" valign="top">
      <img src=".github/readme/en/quick-look.webp" alt="Quick Look window showing an aurora photo"><br>
      <b>Quick Look on the Space key</b><br>
      See a large preview without leaving the folder, and use the left and right arrow keys to move between files.
    </td>
    <td width="50%" valign="top">
      <img src=".github/readme/en/panes.webp" alt="Four panes in a 2×2 grid, each showing a folder in a different view"><br>
      <b>Multiple panes</b><br>
      Dual pane, a 2×2 grid or floating panes. Each has its own path and view, and you can save a layout as a workspace.
    </td>
  </tr>
  <tr>
    <td valign="top">
      <img src=".github/readme/en/documents.webp" alt="A PDF in the preview pane"><br>
      <b>Read and mark up documents</b><br>
      Page through PDFs and Office documents, then add pen, highlighter, text or mosaic marks. They are saved to a new PDF, so the original stays unchanged.
    </td>
    <td valign="top">
      <img src=".github/readme/en/ocr.webp" alt="Text selected on a scanned receipt"><br>
      <b>Copy text from scans</b><br>
      Text in images and scanned PDFs is recognized automatically, so you can select and copy it.
    </td>
  </tr>
  <tr>
    <td valign="top">
      <img src=".github/readme/en/search.webp" alt="Searching kind:image lists the images in all subfolders"><br>
      <b>Search with filters</b><br>
      Type something like <code>kind:image size:&gt;5MB date:thisweek</code> to search by type, size, date, extension or content.
    </td>
    <td valign="top">
      <img src=".github/readme/en/archive.webp" alt="Browsing a ZIP file and previewing an image inside it"><br>
      <b>Open archives like folders</b><br>
      Browse and preview ZIP, 7z and RAR files without extracting them, or copy out only the files you need. Encrypted archives ask for the password in place.
    </td>
  </tr>
  <tr>
    <td valign="top">
      <img src=".github/readme/en/operations.webp" alt="Progress card with two copy tasks, one of them paused"><br>
      <b>Clear copy progress</b><br>
      See the speed and time left, and pause or cancel each task separately.
    </td>
    <td valign="top">
      <img src=".github/readme/en/batch-rename.webp" alt="Batch rename window with names before and after"><br>
      <b>Batch rename</b><br>
      Find and replace, add a prefix or suffix, number files, or use regular expressions. Check the result first, and undo it later if needed.
    </td>
  </tr>
  <tr>
    <td valign="top">
      <img src=".github/readme/en/shelf.webp" alt="The Shelf holding four posters"><br>
      <b>Shelf</b><br>
      Gather files from different folders, then move or copy them to their destination in one go.
    </td>
    <td valign="top">
      <img src=".github/readme/en/git.webp" alt="A code folder with Git badges, branch name and code preview"><br>
      <b>Git status</b><br>
      See which files changed, the current branch and each file's last commit. Code previews have syntax highlighting. Requires Git on your computer.
    </td>
  </tr>
  <tr>
    <td colspan="2" valign="top">
      <img src=".github/readme/en/themes.webp" alt="One window shown in five themes side by side"><br>
      <b>11 theme choices</b><br>
      Follow the system, light, dark, Solarized Light, Nord, One Dark, Dracula, Tokyo Night, Catppuccin, Gruvbox and Monokai. You can also change the accent colour, font, icon pack and row spacing.
    </td>
  </tr>
</table>

<sub>Screenshots come from an earlier development build, so some details differ from the latest version. It ran on a Chinese version of Windows, which is why file types appear in Chinese. All files shown are demo files. The theme image combines five screenshots.</sub>

### Everything it does

| Area | What it does |
|---|---|
| **Views** | Miller columns, details, list, and icons in four sizes; sorting, grouping, folder sizes, and a filter for the current folder |
| **Tabs and windows** | Tabs, multiple windows, dual pane, tiled and floating panes, named workspaces; can keep your tabs after you close the main window |
| **Preview** | Images, HEIC photos ¹, PDF, Office, Markdown, CSV, code, fonts, audio and video ²; zoom, rotate, annotate, and text recognition |
| **File operations** | Copy, move, Recycle Bin, undo and redo, name conflict handling, batch rename, duplicate, paste as shortcut, an operation log, and optional byte-by-byte checks after copying |
| **Archives** | Browse ZIP, 7z and RAR in place, including encrypted archives and archives inside archives; extract ZIP, 7z, RAR, TAR, GZ, BZ2, XZ and CAB; compress to ZIP; choose the encoding when an old ZIP has garbled file names |
| **Search** | Searches subfolders, with `kind:` `size:` `ext:` `date:` `content:` filters and `*` and `?` wildcards; a background index you can turn off covers cloud drives, external drives and the network shares you add |
| **Search window** | Double-press `Ctrl` or use your own shortcut to find files, apps, Windows settings and websites; preview files and add your own commands. Off by default |
| **Downloads** | A download queue with pause, resume and a speed limit; Chrome and Edge extensions ³, with takeover off by default; sort by site into one or more folders, with undo; or use IDM or Mister DM instead. Web videos aren't supported |
| **Organize** | 7 colour labels you can rename (the files themselves aren't changed), favorites, and the Shelf; the 20 files and folders you used last on Home; a sidebar you can collapse, reorder and give new icons; disk usage |
| **Connections** | FTP, FTPS, SFTP, network shares, WSL ⁴; detects cloud drives such as OneDrive, iCloud and Dropbox and shows their sync status |
| **System integration** | One switch, **Take over new File Explorer windows**: become the default file manager, open archives ⁵, respond to `Win+E`, take over newly opened File Explorer windows, and replace the Open and Save dialogs of other apps. Off by default, and turning it off restores everything |
| **Personalization** | Theme, accent colour, font, icon pack, app icon and row spacing; custom keyboard shortcuts; the main feature switches on one **Recommended** page; settings export and import |
| **Languages** | English, 简体中文, 繁體中文, 日本語, 한국어, Deutsch, Español, Français, Polski, Português (Brasil) |

<sub>¹ Previewing HEIC photos needs an HEVC decoder on your computer.<br>
² Windows N editions need the Media Feature Pack. Office preview needs the matching Microsoft Office app installed.<br>
³ The extensions aren't in the browser stores. Load them by hand with the steps in **Settings → Downloads → Browser extensions**.<br>
⁴ WSL has not been tested on a computer with a Linux distribution installed. Please report any problems.<br>
⁵ After you turn this on, also choose OrielFolder for .zip, .rar and .7z when Windows opens **Default apps**.</sub>

<details>
<summary><b>Common keyboard shortcuts</b></summary>

| Keys | Action |
|---|---|
| `Space` | Quick Look |
| Double-press `Ctrl` | Open the search window, even from other apps (turn it on first in **Settings → Search**) |
| `←` `→` | Move between columns |
| `Ctrl+1` … `Ctrl+4` | Miller columns, details, list, icons |
| `Ctrl+T` / `Ctrl+W` | New tab / close tab |
| `Ctrl+Shift+E` | Turn multiple panes on or off |
| `F6` | Switch pane |
| `Ctrl+Shift+P` | Show or hide the preview pane |
| `Ctrl+F` | Search |
| `Ctrl+Shift+F` | Filter the current folder |
| `Ctrl+B` / `Ctrl+Shift+B` | Open the Shelf / add the selected files to it |
| `F2` | Rename, or batch rename when several files are selected |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo |
| `Ctrl+Shift+S` / `Ctrl+Shift+W` | Save / open a workspace |
| `F1` | Show all shortcuts |

Switch between dual, tiled and floating panes in the pane layout option under **Settings → General**.

</details>

## Install

1. Open the [latest release](https://github.com/henrywei29/Orielfinder/releases/latest) and download `OrielFolder-<version>-x64-Setup.exe`.
2. Run it. It installs for the current user only and does not need administrator rights.

Requires 64-bit (x64) Windows 10 version 2004 (build 19041) or later, or Windows 11.

**Seeing "Windows protected your PC"?** The installer is not code-signed, so Windows reports an unknown publisher. Download it only from this repository's Releases, then choose **More info → Run anyway**.

<details>
<summary>Check the file before installing</summary>

Compare the output of this command with the `.sha256` file attached to the release, and do not run the installer if they differ:

```powershell
Get-FileHash .\OrielFolder-*-x64-Setup.exe -Algorithm SHA256
```

</details>

**Already on 2.x?** Update from **Settings → About → Check for updates**, or run the new installer over the existing version. Do not uninstall first: uninstalling deletes your settings and data by default.

## Performance

OrielFolder is written in Rust and draws its interface directly with Win32, Direct2D and DirectWrite.

| Test | OrielFolder | Windows system copy |
|---|---|---|
| Launch to first file list | 127 ms | |
| Memory on the first screen (main process working set) | 29.9 MiB | |
| Copy 10,000 small files (169 MB in total) | 4.0 s | 33.1 s |
| Move a folder of 10,000 files on the same drive | 0.04 s | 0.17 s |
| Copy one 2 GiB file | 0.59 s | 0.57 s |

<sub>Internal tests made during development, not an independent benchmark: i7-13650HX, 32 GB of memory, NVMe SSD, Windows 11. Launch and memory were measured in December 2026, before the 2.0.0 release, with no thumbnails loaded. Copy and move were measured in November 2026 as the median of 3 runs, with antivirus software running. "Windows system copy" means the system's IFileOperation interface. Your results will differ.</sub>

## Privacy

OrielFolder collects no usage data, and crash information stays on your computer. Apart from downloads you add and the servers and network shares you connect to, it goes online only for these:

- **Update checks.** It reads an update manifest from GitHub once an hour without sending any device or user identifier. You can turn this off in **Settings → About**.
- **Search suggestions.** When you search the web with a keyword in the search window, such as `g weather`, the text after the keyword goes to that site, without cookies. File searches are never sent. This is on by default, and you can turn it off in **Settings → Search**.
- **Browser download takeover.** Off by default. When it's on, the extension passes the sign-in cookies a download needs to OrielFolder. They stay in memory, are never written to disk, and go only to the sites they belong to.

## Roadmap

<p align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/henrywei29/Orielfinder/roadmap/roadmap-en-dark.svg">
  <img src="https://raw.githubusercontent.com/henrywei29/Orielfinder/roadmap/roadmap-en-light.svg" alt="OrielFolder roadmap. Released in 2.1.0: download queue, take over browser downloads, sort downloads by site, search the whole computer from Home, verify after copying. Next: a bar at the top of the screen. Planned: delete many files faster, copy many small files faster, faster extraction, faster short searches">
</picture>
</p>

Want something sooner, or have a new idea? [Open an issue](https://github.com/henrywei29/Orielfinder/issues/new/choose) and let us know.

## Feedback

To report a problem or suggest something, [open an issue](https://github.com/henrywei29/Orielfinder/issues). Include the version shown in **Settings → About** and your Windows version. See [Releases](https://github.com/henrywei29/Orielfinder/releases) for what changed in each version and its known issues.

If you like OrielFolder, a star helps other people find it.

## Source code

| Branch | Contents |
|---|---|
| `main` (this page) | Source of the released version |
| [`rewrite/v2`](https://github.com/henrywei29/Orielfinder/tree/rewrite/v2) | The next version, in development |

<details>
<summary>Build from source</summary>

You need 64-bit Windows 10 or 11, stable [Rust](https://rustup.rs/) with the MSVC toolchain, and the **Desktop development with C++** workload from Visual Studio or Build Tools.

```powershell
git clone --depth 1 https://github.com/henrywei29/Orielfinder.git
cd Orielfinder
cargo fetch --locked
powershell -ExecutionPolicy Bypass -File tools\build-dev.ps1
```

The first build takes about 10 minutes. Then run `build\oriel-target\release\OrielFolderDev.exe`. This is a development build that keeps its own settings and can't be set as the default file manager.

</details>

## License and origin

OrielFolder is released under [GPL-3.0](LICENSE); see [LICENSE.md](LICENSE.md) for the UnRAR exception. Third-party licenses are in [`assets/licenses`](assets/licenses).

A small amount of data and logic is carried over from [SPAN Finder](https://github.com/LumiBearStudio/SpanFinder), a GPL-3.0 project by LumiBear Studio, and archive support uses [OtterZip](https://github.com/LumiBearStudio/OtterZip) by the same author. OrielFolder is maintained independently and is not affiliated with LumiBear Studio.
