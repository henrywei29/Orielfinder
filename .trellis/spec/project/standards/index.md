# 标准总目录

> 2026-12-18 在 M1–M10 收尾时建立。每条标准只有**一个权威位置**；别处只留一行指向这里。
> 本文件夹只放以前没有权威位置、或有多份副本的标准；已经有一份权威详细文件的，直接链过去。
> `docs/`（只读、git 忽略）里的规划和这里不一致时，以这里为准。

| 标准 | 权威位置 |
|---|---|
| 性能预算（含各里程碑后加的） | [performance-budgets.md](./performance-budgets.md) |
| 完整检查 `check.ps1`、测试范围、偶发失败、测试文件位置、隔离、本机禁区、配对性能、手动回归基线、汇报 | [testing-rules.md](./testing-rules.md) |
| Claude / Codex / agy 分工、任务书、会话组织、Trellis 记录、登记入口 | [agent-workflow.md](./agent-workflow.md) |
| 单写入者、交接、开工流程 | [../multi-agent-handoff.md](../multi-agent-handoff.md) |
| Git 安全、提交 / 推送需批准 | [../git-workspace-safety.md](../git-workspace-safety.md) |
| Dev / 正式版边界 | [../dev-release-boundary.md](../dev-release-boundary.md) |
| 正式版发布流程、版本号、更新说明 | [../release-process.md](../release-process.md) |
| 身份与数据目录 | [../../rust/identity-and-data.md](../../rust/identity-and-data.md) |
| 日志与性能事件名、启动规则（延迟加载 DLL 等） | [../../rust/logging-and-perf.md](../../rust/logging-and-perf.md) |
| Bug 登记 | [../../../bugs.md](../../../bugs.md) |
| 测试做了什么、结果、证据在哪 | [../testing-summary.md](../testing-summary.md) |
