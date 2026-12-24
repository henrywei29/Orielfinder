# M9 交接说明（给接手某一步的 agent：GPT / Codex / Claude / Antigravity）

你看不到任何其他会话。本目录里的文件就是全部上下文；`m9-rules.md` 和每一步的 brief 都有约束力。

**一次只做用户点名的那一步**（例如"做 M9.1"）。做完、更新完 Trellis、汇报之后就停下，不自己开始下一步。
下一步可能交给另一个 agent，所以每步结束时 `handoff.md` 和 `m9.N-notes.md` 必须写到别人不看你的对话也能接着做的程度：
做到哪、哪个提交、哪些没做完 / 没验证、改了哪些文件、下一步要注意什么。中途被叫停也一样：先把当前状态写进 `handoff.md`。

## 1. 读文件的顺序（每次新开对话都按这个顺序）

1. 仓库根 `AGENTS.md`
2. `.trellis/spec/project/index.md`，`.trellis/spec/rust/index.md`（以及 brief 点名的 spec 子文件）
3. `.trellis/tasks/12-05-m9-settings-appearance/m9-rules.md`（硬规则，原样遵守）
4. `prd.md`（目标、预算、决定 1–14、编号分配、步骤表、正式版后 bug 表）
5. `handoff.md`（当前状态：上一步做到哪、哪个提交、遗留什么）
6. 本步的 `m9.N-brief.md`，以及 brief 里点名要读的上一步 `m9.(N-1)-notes.md`

## 2. 开工前（只做一次）

- `git status` 看工作区：分支必须是 `rewrite/v2`；下面这些未提交的文件**不是你的**，不动、不暂存：
  `crates/oriel-shell/tests/thumbs.rs`（只有换行符差异，永不暂存）、`.trellis/tasks/12-03-m8-archives-integrations/` 下未跟踪文件、
  `.trellis/workspace/developer/` 下的 journal / index 改动。出现其他陌生改动 → 停下问用户。
- 写入探针：在 `build\` 下建一个文件再删掉，确认沙箱可写；`D:\codex\` 写不进 → 走审批，不要关沙箱。
- `python ./.trellis/scripts/task.py start 12-05-m9-settings-appearance`
- 检查 `prd.md` 里决定 1–7 是否已有用户答复（handoff.md 会记录）。**某一步依赖的决定还没答复 → 先问用户，不要按默认做。**
  **决定 1–7 已定**：2026-12-05 用户确认全部按 PRD 默认（见 `prd.md` 决定一节），不用再为它们停下来问。

## 3. 步骤顺序

整体按 9.1 → 9.17 顺序，但每次只做用户点名的一步；同一个 worktree，单人写入（换 agent 前上一个必须已经停止写入）。
底层步骤：9.1 设置基础层、9.2 本地化框架、9.3 主题令牌、9.6 设置窗口外壳、9.14 UIA 框架 —— 这些步骤出问题不能绕过去。

| 步 | 内容 | 依赖的决定 |
|---|---|---|
| 9.1 | 设置基础层（schema、单一写入路径、广播、损坏文件处理） | — |
| 9.2 | 本地化框架与语言即时切换 | 5 |
| 9.3 | 主题令牌：浅 / 深 / 跟随系统 / 高对比 | 8 |
| 9.4 | 自定义主题、强调色、状态矩阵、阴影 | 7、9、10 |
| 9.5 | 字体、缩放、密度、图标包、产品图标 | 4、5 |
| 9.6 | 设置窗口外壳 + 控件库（+ 侧边栏页） | — |
| 9.7 | 常规 / 浏览 / 工具页 | — |
| 9.8 | 外观 / 快捷键页 | — |
| 9.9 | 高级 / 关于 / 开源许可 + 日志崩溃 | 11、12 |
| 9.10 | 配置备份与旧版导入 | 2、13 |
| 9.11 | 引导页 | 3 |
| 9.12 | 导航补全（M5 留下的 7 项） | — |
| 9.13 | 动画补全 A1–A21 + 统一开关 | 8 |
| 9.14 | UIA（一）：框架、窗格、文件列表 | — |
| 9.15 | UIA（二）+ 高对比度全检 + UIA 冒烟层 | — |
| 9.16 | 翻译补全（其余 8 种语言） | 6 |
| 9.17 | 总验收（只测量和写文档，不修非底层 bug） | 全部 |

决定 1 决定提交节奏：默认每步用户验收后提交一次；用户若选"连做多步再验收"，照用户说的做。

## 4. 每一步的流程

1. 读完第 1 节的文件和本步 brief；在 `handoff.md` 的 Current State 写"M9.N 进行中"。
2. 实现。`CARGO_TARGET_DIR=build\m9N-target`（N 去掉点，例如 `build\m96-target`），步骤结束删掉。
   每个启动应用的测试进程都设 `ORIEL_INDEX_ROOTS`；临时目录名带原子计数器；测试文件只放 `D:\codex\` 或 `build\`。
3. 检查（本步只跑一次，不重复）：
   - `powershell -NoProfile -ExecutionPolicy Bypass -File tools\check.ps1`（fmt、clippy -D warnings、test、release 特性检查）必须全绿、0 警告。
   - `powershell -NoProfile -ExecutionPolicy Bypass -File tools\build-dev.ps1`
   - 需要真窗口的冒烟 / 性能 / 截图：走沙箱外审批，用 Dev 钩子 `--test-hook "ops=…"`，截图只用 PrintWindow 截 Dev 窗口，不移动鼠标。
   - 新 DLL 必须延迟加载：`dumpbin /imports` 静态 DLL 仍是 27 个。
   - brief 要求的配对性能对比用基线 `e32e6a1`（`git archive` 到 `D:\codex\m9-acc\base-src`，不切分支），两边设置一致、交替运行。
4. 写 `m9.N-notes.md`（本目录）：做了什么、文件清单、数字（性能事件、预算对照）、偏离 brief 的地方和原因、
   正式版后 bug（PR-M9-n，同时追加到 `prd.md` 表里）、after-main / 未来方向候选。
5. 人工检查包：`D:\codex\m9-manualN\demo.cmd`（独立的 LOCALAPPDATA 范围、数据、索引根）+ 中文步骤写在 notes 的"人工检查"一节。
6. 更新 Trellis：
   - `task.json`：`notes` 追加一行"M9.N done …"，必要时更新 `status`（全部做完前保持 `in_progress`）。
   - `handoff.md`：Current State 改成本步结束状态；Checkpoint Log 追加一行（日期、步、结果、待用户的事）。
   - `python ./.trellis/scripts/add_session.py --title "M9.N <中文标题>" --commit - --no-commit`
     （它会改 `.trellis/workspace/developer/` 下的 journal / index —— 这些文件里有 M8 的未提交内容，**不要暂存**，提交时问用户怎么处理）。
7. 用中文简短汇报给用户：做了什么、检查结果（只说实际跑过的）、预算对照、人工检查怎么做、要用户决定的事。
8. 等用户人工检查。用户明确说"提交"才提交：只按路径逐个 `git add` 本步文件（代码、测试、本步 notes、task.json、handoff.md、prd.md），
   中文提交说明，按用户给你的提交规则写结尾。不推送。
9. 停下。不自己开始下一步；等用户点名下一步（可能交给别的 agent）。

## 5. 问题分类

- **底层问题**（影响设置存储、广播、本地化 / 主题框架、窗口线程模型、COM / UIA、退出、冷启动等基础，或底层预算不达标）：
  停下，记录证据（命令、返回码、关键输出、数字），汇报给用户，等用户决定是否开修复步骤。不要绕过去。
- **非底层问题**（某个页面 / 控件 / 动画的 bug、外观小问题、非底层预算未达标）：记为"正式版后 bug"PR-M9-n，写进 `prd.md` 表和本步 notes，继续往下做。
- **已完成功能的优化**：记进 notes 的 after-main 候选（M9.17 统一做 `docs/after-main-checklist.md` 的 staging 脚本）。
- **没做过的新功能想法**：记进 notes 的"未来方向"候选。

## 6. 什么时候必须停下来问用户

- 本步依赖的决定（prd 决定 1–7）用户还没答复。
- 底层问题（见上）。
- 沙箱拒绝且审批没通过；需要关沙箱或改权限。
- 工作区出现不是你写的、不在第 2 节名单里的未提交改动。
- 需要新 crate、新的第三方资产缺许可证、或资产来源不明。
- 需要改 Windows 系统设置（深浅色、强调色、高对比、动画、缩放）—— 永远不用脚本改，用 `sys:*` 钩子模拟；真实切换写进人工检查让用户做。
- 需要碰 `legacy/`（只读）、`docs/`（只能做 staging 脚本）、主检出 `D:\project\Orielfolder\Orielfolder`、`main`、`dist/`、签名、正式版。
- 想提交但用户没明确批准。

## 7. 提交规则（摘要，全文见 m9-rules.md）

- 没有用户明确批准不提交、不推送；"可以继续做"不等于"可以提交"。
- 只暂存本步文件，按路径逐个加；永不 `git add -A` / `git add .`；永不暂存 `thumbs.rs`、M8 Trellis 文件、workspace journal（除非用户明确说）。
- 不 stash、不 reset、不切分支、不改历史。
- 提交说明中文。

## 8. 结束 M9

9.17 汇报后，等用户运行 `D:\codex\m9close-staging\install-m9close.ps1`（你只准备，不运行）和最终批准；
然后 `task.json` 的 `status` 改 `completed`，`handoff.md` 写"M9 完成，M10 可以开工"，再按用户批准提交。
