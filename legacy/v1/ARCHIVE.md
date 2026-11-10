# OrielFolder v1 — 归档（只读）

归档日期：2026-11-10
归档来源：分支 `rename/orielfolder` 的提交 `3c77214`（v1.0.3 之后，含“开机启动”开关）
归档分支：`rewrite/v2`（在该分支上把旧版整体移入 `legacy/v1/`）

这里是旧版 OrielFolder（WinUI 3 / .NET 8，SPAN Finder 的 GPL-3.0 分支）的全部代码、脚本、
安装器、测试和文档。新版软件按 `docs/spec/*.md` 在仓库根目录重新实现，**不要再修改这里的文件**，
只把它当作参考实现来读。

## 内容

| 路径 | 说明 |
|------|------|
| `src/` | 旧版全部源码（OrielFolder、Thumbs、DocumentPreview.Worker、Listary 插件、Tests） |
| `tests/` | 测试 |
| `installer/`、`dist/` | 发布用安装器脚本与产物（发布资产，勿动） |
| `third_party/`、`tools/` | 第三方依赖与工具 |
| `OrielFolder.sln`、`global.json` | 解决方案与 SDK 版本 |
| `*.ps1` | 构建 / 运行 / 打包脚本 |
| `README.md`、`FEATURES.md` 等 | 旧版文档 |
| `agent-handoffs/` | 更早期的 agent 交接记录（未纳入 git） |

## 旧版本在 git 里的位置

- 分支 `rename/orielfolder`（未改动）、`release/1.0.3`、`main`（已发布版本）
- 各发布标签，如 `v1.0.3`

想完整取回旧版目录结构，可以另开一个工作树：

```
git worktree add D:\codex\orielfolder-v1 rename/orielfolder
```

## ⚠ Dev 包注意事项

`LocalDevelopment.OrielFolderDev` 仍注册在**旧路径**
`<仓库根>\src\OrielFolder\OrielFolder\bin\x64\Debug\...`，该路径已不存在，所以旧 Dev 版目前无法启动，
但它的数据（设置、会话、收藏顺序等）仍保留在包数据目录里。

`legacy/v1/start-dev.ps1` 会在注册路径不同的时候执行 `Remove-AppxPackage` 再重新注册，
**这会永久清空 Dev 数据**。所以该脚本已加保护：除非设置 `ORIEL_LEGACY_ALLOW_REREGISTER=1` 否则直接退出。
运行前请先备份 Dev 数据。

另外，构建脚本用 `..\.tools` 找本地工具链，移到 `legacy/v1/` 后路径会变成 `legacy\.tools`，
如需在这里重新构建旧版，需要先调整脚本或改用上面的工作树方式。

## 旧版 Trellis 规范

`.trellis/spec/` 中 backend / frontend / project 层的内容描述的是这份旧代码；
其中写的 `src/...` 路径现在都对应 `legacy/v1/src/...`。
