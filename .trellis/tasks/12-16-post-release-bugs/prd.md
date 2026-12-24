# 正式版后 bug 登记与分区修复

## Goal

2.0.0（发布提交 `0ddd87f`）之后的 bug 登记区。用户原话："专门开一个bug分区给我，只用来记录bug然后再分区来改"。
登记表是所有 agent 共用的 `.trellis/bugs.md`（BUG-001 起；2026-12-16 从本任务目录移出），`AGENTS.md`
「Shared bug register」一节写了所有 agent 的读写规则（开工先读、占用标"修复中"、修好标"待验收"、变更记录）。

## Requirements

- 用户报的每条 bug 都登记进 `bugs.md`：编号、标题、现象、复现、期望、影响、严重程度（S1 崩溃 / 数据丢失 > S2 功能错 >
  S3 体验 > S4 测试）、来源、状态（待修 / 修复中 / 待验收 / 已修 + 提交号）。信息不够时问一两个关键问题。可只读代码定位。
- 首次导入各里程碑 prd 里还没修的"正式版后 bug"（PR-Mx-y），注明原编号。
- **本区只记录，不修改（用户 2026-12-16 原话："这个区只是用来我截图或提bug，然后记录，不进行修改"）。** 不改代码、
  不开修复子会话、不跑构建或测试；用户发截图或描述 → 照原话登记进 `.trellis/bugs.md` → 中文回报编号。
- **2026-12-16 用户追加："以后这个区只用于记录，不做任何修改查找"**：不再读代码定位，明细里只写用户给的现象和截图。
  修复由其他 agent 按 `AGENTS.md` 规则做，它们自己在 `bugs.md` 标状态和变更记录。

## 将来修复会话的硬规则（供参考；本区不执行修复）

- 单一写入者：同一时间只能有一个子会话写 `oriel-v2`；开工前 `git status`，有别的会话未提交的改动先问用户。
- 代码由 Codex 写：`CODEX_HOME=%USERPROFILE%\.codex-agents`，`--model gpt-6.3-astra`，不传 `--effort`；用户点名才用 agy；
  Claude 只规划和审查；绝不碰用户自己的 `~/.codex`。
- 只做 Dev：用户没说"放进正式版本"或"输出exe"不产出正式版；不碰 main、不 push、不碰 `legacy/`、不跑
  `legacy/v1/start-dev.ps1`。
- 没有用户明确批准不 commit；提交说明中文，结尾 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`；不暂存
  `crates/oriel-shell/tests/thumbs.rs`、`skills-lock.json`、journal / index。
- 测试文件可按用途放在 OrielFolder 创建的各项目目录或 `D:\codex\bug-xxx\`。只结束自己启动的进程，不移动用户鼠标，不清空真实回收站。
- 只读：`D:\project\09`、`D:\project\Orielfolder\测试文件夹`；不读写 `%LOCALAPPDATA%\OrielFolderDev` 下旧版
  `action_log.json`、`ThumbCache\`、`Logs\Span_Debug_*`。
- 绝不在本机触发显卡重置（TDR）。不碰凭据、签名、证书和已安装的正式版 OrielFolder。
- 每次修复只测改动相关内容，不全量复测。Bash 工具在本机不可用，用 PowerShell。

## Acceptance Criteria

- [x] 登记表建好，已有未修的正式版后 bug 全部导入（2026-12-16：43 条，BUG-001..043）。
- [ ] 用户之后报的每条 bug 都已登记并回报编号（本区不修）。
