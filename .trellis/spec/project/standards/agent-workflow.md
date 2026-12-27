# 代理协作流程（Claude Code / Codex / agy）

> 2026-12-18 整理。以前只记在 Claude 的个人记忆和 m8 / m9 规则文件里，Codex 和 agy 看不到。
> 单写入者、交接模板、Git 安全、Dev / 正式版边界的详细规则不在这里重复，见
> [multi-agent-handoff](../multi-agent-handoff.md)、[git-workspace-safety](../git-workspace-safety.md)、
> [dev-release-boundary](../dev-release-boundary.md)。账号、登录方式等个人机器细节不写进仓库。

## 分工

- **Claude 负责规划、写任务书、验收；代码由代码代理写。** 默认是 Codex；用户点名某一步用 agy 时，那一步用 agy，
  下一步要重新问。一个代理出错或用完额度时停下来问用户，不悄悄换另一个。两个代理额度都用完时，由 Claude 自己写。
- 用户同意用 Codex / agy **不等于**同意提交。

## 任务书（Codex 和 agy 都一样）

- 只写这一轮的目标、相关路径、约束、验收标准和还没解决的问题；不重发历史、完整 diff 或已经成功的日志。
- 必须带上的约束：工具优先级（PowerShell / CLI → agent-desktop → 截图坐标）；只在 Dev；不 `git add` / commit /
  stash / reset；测试里不弹真实系统对话框；测试文件放 `D:\project\Orielfolder\oriel-tests\`，
  进程设 `ORIEL_INDEX_ROOTS`；只跑相关测试（见 [测试规则](./testing-rules.md)）；动到基础架构之前先停下来报告。
- 修 bug：先复现，再修，再跑相关测试。
- 代理的报告要有：改了哪些文件、跑了哪些命令、结果、没验证的项；失败附直接相关的日志行。
- Claude 按报告验收。只有证据缺失、结果矛盾、代码或环境变了、涉及安全 / 发布等高风险边界时才自己复查，
  复查时说清楚要回答哪个问题，只查新改动和未解决的问题。验收标准满足就停，不为走流程加扫描和重跑。

### 代理的已知限制

- Codex 沙箱只能写 `D:\project\Orielfolder` 下；读不到 / 移不了光标；枚举不了桌面窗口（agent-desktop 要申请沙箱外
  执行）；拿不到字体缓存服务，启动 / 文字计时慢 2–3 倍——性能要在正常桌面上复测。
- Codex 后台任务可能悄悄死掉（任务还显示 running，进程已经没了）：等待时同时检查进程。
- agy 无界面模式不会弹权限询问，没列进允许名单的工具会被**静默拒绝**，进程照样退出码 0。每次运行用单独的
  `--settings` 允许 / 拒绝文件；退出码 0 不代表完成，要看日志和报告文件。任务书里要求它在前台跑测试。
- 卡住 2 分钟没有日志增长就通知用户。

## 会话组织

- **里程碑：** 一个主区会话 + 每一步（M<n>.<k>）一个子会话。规划、写代码、检查都在子会话里做，主区只转达结果、
  验收、提交（提交仍要用户批准）。
- **正式版之后：** 每个补丁版本（2.0.2、2.0.3……）一个"版本区"主会话，每个 BUG / IMP 一个子会话，版本区负责
  验收、提交、发布；下一个版本开新的版本区。
- **每步结束都更新 Trellis：** `task.json` 的状态和备注、`python ./.trellis/scripts/add_session.py` 记一次会话、
  同步 `handoff.md`。不自动提交。
- 里程碑内的测试范围见 [测试规则 → 测哪些](./testing-rules.md#测哪些只测这次改动相关的)。

## 登记

| 内容 | 放哪里 |
|---|---|
| Bug | [`.trellis/bugs.md`](../../../bugs.md)（规则在文件开头：先读、认领"修复中"、修完"待验收"） |
| 界面 / 体验改进 | `D:\project\Orielfolder\work\improve-zone\improvements.md`，编号 IMP-0xx（不进 bugs.md） |
| 已完成功能上的优化想法 | `docs/after-main-checklist.md` |
| 还没做的新功能想法 | 规划文档的"未来方向" |
| 正式版发布 | [release-process.md](../release-process.md)；版本号被占用（tag / Release 已存在）就往后滚一个版本 |
