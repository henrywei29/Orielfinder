# M9 handoff

## Current State

- **2026-12-05 / Codex：M9.1 代码、自动验收及用户测试通过；用户已明确授权本次本地提交。M9.2 未开始。** 用户“先解决”授权的崩溃/转储底层阻塞已修复并回归；原现场精确触发条件未断言，已复现/修复持loader-lock时的无效转储路径。
- 分支 `rewrite/v2`，提交前 HEAD/性能基线 `e32e6a1`；用户已授权本次本地提交，不推送；决定1–7按PRD默认。`task.json` 仍 `in_progress`，仅M9.1 done。
- 实现81项schema、统一规范化/内存发布/后台原子写、WM_APP+87每窗口grouped apply、内存故障回退、损坏文件3份保留和四关键键恢复、索引热重启、Dev设置钩子。27个产品文件详见notes。
- 最终 `tools/check.ps1` exit0，1273 pass/0 fail/15 ignored，0警告；fmt/clippy/workspace/release编译检查全绿。全程offline、jobs2、incremental0、串行测试；Git测试根须设置到D盘工作树外，TEMP可在task target内。前五轮失败和环境错误未隐瞒，见notes；M8测试候选PR-M9-1/2不在本步修。
- `tools/build-dev.ps1` 无参数日志完整结束、产物齐全（运行会话回收，退出码未取回，未重跑）；主Dev exe 8,968,192B，静态DLL 27；优化版双窗口/工具窗口/索引/重启/损坏冒烟exit0，最大apply 1.984ms≤16ms。设置核心9、UI4、真实exe1；崩溃定向10通过。
- 崩溃helper复用同exe；首帧后监督线程active由工作闭包设置。helper写partial、关闭后不覆盖发布dmp；监督9s超时发终止，不等待、不做文件I/O，report原10s等待保留。强制终止可留`.dmp.partial`诊断；早期inline fallback原边界未扩展。
- 人工包 `D:\codex\m9-manual1\demo.cmd` + `人工检查步骤.md`，独立profile/user/scope/index样例。文档、81行表、完整日志、JSON结果和原0字节证据均在 `D:\codex\m9-work91`；task target清理结果见其verification-summary.json。
- 用户已回复“测试通过了，提交”，人工检查通过且授权本次本地提交；只暂存 M9.1 的 27 个产品文件和 notes/task/handoff/prd。M8 日志/计划、thumbs.rs 及 M9 后续步骤规划文件留在工作区；不推送，不开始 M9.2。

## Checkpoint Log

| 日期 | 步 | 结果 | 提交 | 待用户 |
|---|---|---|---|---|
| 2026-12-05 | 规划 | prd、m9-rules、m9.1–m9.17 brief、gpt-handoff、handoff、task.json 写完 | 未提交 | 决定 1–7；批准提交大纲 |
| 2026-12-05 | M9.1 | 实现与定向回归完成；完整 check 三轮失败，最新是崩溃转储 0 字节 / 超过 20 秒的底层阻塞；按规则停下 | 未提交 | 授权独立崩溃/转储修复步骤，之后回本步补齐验收；不开始 M9.2 |
| 2026-12-05 | 授权底层修复 | 用户“先解决”；加载器锁回归red→green，真实helper超时/partial发布与10项crash回归通过 | 未提交 | 原early inline边界保留，partial留作诊断 |
| 2026-12-05 | M9.1 done | 最终check全绿0警告、优化Dev/实际多窗口冒烟、1.984ms、静态DLL27、人工包与Trellis更新 | 未提交 | 用户人工检查；明确“提交”才提交；不开始M9.2 |

本步收尾：已核对绝对路径并删除 `build\m91-target`，确认目标进程为 0；人工 Dev 快照和所需证据保存在 D:\codex。

用户验收（2026-12-05）：测试通过并明确授权本次 M9.1 提交；复用既有验收证据，本轮不重复测试。
