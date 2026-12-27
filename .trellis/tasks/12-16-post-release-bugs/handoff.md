# Handoff — 12-16-post-release-bugs

## Current State

- 2026-12-20 发布更新优先于下方历史状态。[v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2) 已按用户要求纳入 BUG-004–011、046 后续、051–054 和 IMP-001–004。发布提交 f4a5a97，双语正文、安装附件及更新清单已核对。发布不代表未实测场景已验收。

- **TASK_ID:** 12-16-post-release-bugs　**Updated:** 2026-12-19
- **Agent:** Codex（Bug 区，只登记 / 审查 / 汇报；不写代码）
- **Status:** [共享登记表](../../bugs.md) 已登记至 BUG-052。BUG-052 详细信息视图打开短目录闪退已由用户验收，已修（`c682b94`）。BUG-051 待验收（Dev，未提交）。
- **修复记忆**：所有修复会话在[原 BUG 明细](../../bugs.md#修复记忆)记录原因、解决方法、验证和 GitHub 更新说明草稿。发布会话按[发布流程第 7 节](../../spec/project/release-process.md)整理正文、核实后回填版本和链接。
- **Git:** `rewrite/v2` 本地修复提交 `c682b94`，未推送。保留其他任务的现有改动。
- **范围（用户 2026-12-16）：** 本区只记录截图 / bug，不修改、不查找代码、不开修复子会话。登记表：`.trellis/bugs.md`。

## Checkpoint Log (append-only)
- 2026-12-16 Bug 区（Claude）：`task.py create` 建任务；读 M6–M10 prd / handoff 与 `D:\codex\m10-0\` 报告，排除已修项
  （M6 PR-1..45 全修；M10.0 修 PR-M7-1/2/3、PR-M8-8/9/11/15、PR-M9-4/12/14/15/18；M7.10 关 PR-M7-4..8；M9.18 修
  PR-M9-28/29/34/35，PR-M9-31/32 撤销），导入其余 43 条到 `bugs.md`。PR-M9-19 拆为产品风险 BUG-002 与测试 BUG-038；
  PR-M9-20/24 合并为 BUG-039；推迟的补测（TDR、网络共享、机械硬盘、WSL）单列不编号。
- 2026-12-16 用户："这个区只是用来我截图或提bug，然后记录，不进行修改" → prd / bugs.md 改为只记录；修复流程删去，
  原硬规则保留为将来修复会话的参考。
- 2026-12-16 登记 BUG-044（用户截图：正式版"开机启动"说明显示 OrielFolder Dev；10 语 locales 写死产品名）。
- 2026-12-16 登记 BUG-045（详细信息列头切换升降序卡顿、快速第二次点击不变；推测双击消息在列头被交给默认处理）。
- 2026-12-16 用户："以后这个区只用于记录，不做任何修改查找…把bug记录放进所有agent都能读到的地方" → 登记表移到
  `.trellis/bugs.md`（未被 git 忽略，提交后跟仓库走），加"所有 agent 必读"规则与变更记录表；本机 `AGENTS.md`（git 忽略，
  Codex / Claude（经 CLAUDE.md）/ Antigravity 都读）加「Shared bug register」一节。本区今后不读代码定位。
- 2026-12-17 Codex 补记独立修复会话（Dev，基于 `51c10e2`）。Work CLI 修复 BUG-001 和 BUG-002，62 项定向测试通过。Windows N 缺库仅做了模拟和导入表检查。设置并发复测未再误读可写默认值，另有两次保存报错。验收步骤见 [BUG-001、BUG-002](../../bugs.md)，原始记录在 `D:\codex\bug-001-002-20261217\`。登记区仍只负责记录。
- 2026-12-17 Codex（共享记忆）：项目父目录和 v2 的 Agent 入口指向同一登记表，BUG-001、BUG-002 已补原因与发布草稿，仍待验收。核对 46 条编号和状态未变，Git 状态对比只新增项目规范索引、发布流程两项修改。登记表和本交接原已未跟踪，未提交、未发布。
- 2026-12-17 Codex / Work CLI（BUG-002 追加修复）：保存遇短暂替换冲突会重试，跨进程保护临时文件，读侧增加对较慢占用和首次写入锁的处理。Dev 构建、37 项定向测试通过，最终 6,000 次保存和 201,155 次读取无失败。原两次失败只有一次记录到 1175，详见共享登记表。待验收，未提交。
- 2026-12-17 Codex（验收提交）：用户确认两项 S1 验收。BUG-001 提交 `e3b9dd0`，BUG-002 提交 `fa3fd1f`。复跑 74 项定向测试、格式和差异检查均通过，复核 Dev 延迟加载导入表。Windows N 缺库实机未测。未推送或发布。
- 2026-12-18 Codex（Bug 区）：登记 BUG-051，保留用户原话。WeCom「另存为」与 BUG-046 微信「在文件夹中显示」是不同操作，分开记录。未复现、未排查或修复。
- 2026-12-18 Codex（独立分析会话，HEAD `709ccb7`）：登记 BUG-052。2.0.1 两份转储与主日志均指向详细信息可见范围计算，UI Automation 查询时旧起点 9 或 24 超过新列表长度 4。未实机重放、未改源码，待修。
- 2026-12-18 23:43 Codex（独立修复会话，HEAD `21dc964`）：BUG-052 新回归测试在原代码复现 `min = 9, max = 4`。临时方案通过 42 项定向测试，按用户要求由 Work CLI 编写最终修复，主会话复核。
- 2026-12-18 23:50 Codex + Work（独立修复会话）：Work 仅改 `views/details/rows.rs`，主会话新增 `tests/views.rs` 用例。对比 `work/bug-052-2338/status-before.txt` 只新增这两项 Git 状态，登记表、交接及日志在原有修改上补记，暂存区空。定向 `cargo test -p oriel-ui --test views --test details --test details_groups --test navigation --test refresh` 42 项及 `--lib window::uia::` 39 项通过，fmt、Clippy、Dev 构建通过（无关代理 DLL 有 LNK4104 警告）。首次启动测试因隔离用户目录影响 Rust 工具链定位，保留工具链路径后成功。最终 `oriel-tests/runs/bug052-uia-navigation.ps1` 实测 UIA 可见行、4 项和空目录，退出 0。详见 BUG-052。待用户鼠标复测，未提交、未发布。
- 2026-12-19 Codex（验收提交）：用户确认 BUG-052 通过。复跑 `details_visible_range_during_navigation_to_a_shorter_folder` 通过，修复和回归测试已在本地提交 `c682b94`，登记表标为已修。未推送、未发布。
- 2026-12-19 [Codex Work / S2] BUG-004–011/046/051 独立修复会话已原处更新登记表，004–011 待验收，046 部分待验收，051 缺 x86 标准库，仍待修。 详见 12-19-s2-dev/handoff.md 和共享登记表。未提交、未发布。
- 2026-12-19 [Codex Work / S2] BUG-051 双位数 Dev 代理已部署，原生加载和隔离 COM 调用通过。管道自连拒绝访问，未写注册表或实测企业微信。验收范围见共享登记和 12-19-s2-dev/handoff.md。

- 2026-12-20 Codex 发布 [v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)，核对 GitHub Latest、标签、附件和正文后已回填原登记表。未覆盖已安装的正式版。详细验证见项目 work/releases/release-2.0.2/scope.md。
