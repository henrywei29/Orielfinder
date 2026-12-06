# M9 handoff

## Current State

- **M9.2 实现、自动验证与用户人工验收均通过；用户2026-12-06明确授权“删除 提交”，四路径清理已完成，本次提交写入后回填实际号。** M9.1 已通过用户测试并提交 `5a9b679`；本次只授权 M9.2，决定1–7继续按 PRD 默认，未开始 M9.3。
- 分支 `rewrite/v2`，提交前HEAD `5a9b679769b3754a47c9dadee4530320074c5122`；基线 `e32e6a1`。task整体仍 `in_progress`；本次提交写入后回填实际commit。仅暂存本步110文件，未推送、stash/reset/切分支或历史改写。
- **已完成**：纯Lang/LangSetting与schema规范化、746键十语静态目录（en/zh-Hans完整、226语义对安全复用）、全窗口Arc快照/代号/M9.1广播、原生控件与预览缓存重建、十一语言命令/多语检索、Dev pseudo与lang hooks/applied+painted事件；106产品文件详见 `m9.2-notes.md` 和D盘清单。
- **自动验证**：最终 `tools/check.ps1` exit0，84 suites /1289 passed/0 failed/15 ignored/0 warnings；无参数 `tools/build-dev.ps1` exit0。已全绿，不再重跑。前三轮仅旧测试对Language/默认错误语言预期与批准规范不符，已修正精确断言并定向复验，未跳过测试/放宽预算；完整失败日志保留。
- **实测**：独立profile/scope/index的优化Dev韩语启动与重启保存通过；双窗口三次切换apply max2.350ms，paint max9.497ms≤150；Quick Look+Action Log共3目标apply5.675ms，QL状态zh-Hans。与e32e6a1相同设置、各warmup后5对交替新进程启动：热缓存列表中位数169.629ms vs199.833ms，差−30.204ms，≤200；GPU ready全部true。未声称重启后首次启动或用户视觉验收通过。
- **导入/体积**：27静态+14延迟DLL；Dev exe9,422,848B，比基线+523,264B（511KiB）。没有新第三方crate/正式版/安装包/签名；core现有workspace依赖与windows Globalization feature已检查。
- **人工包**：`D:\codex\m9-manual2\demo.cmd` 与中文 `人工检查步骤.md`，独立LOCALAPPDATA/USERPROFILE/scope/index、样本/损坏ZIP/截断文本；可选 `demo-pseudo.cmd`。六个exe/DLL与实测构建逐字节相同，manual1未动；2026-12-06用户确认其余项通过，并明确损坏ZIP提示切到English后也变为英文，人工验收通过。
- **已知页面问题**：PR-M9-3已在PRD登记；打开的远程属性Spec、网络浏览预格式化状态可能保留旧语言，源码审查证据，无真实网络自动重现；非底层，按硬规则正式版后修。其余8语的519/520/544缺键按English回退，M9.16补全，详见 `missing-keys.tsv`。
- **实际设计/后续约束**：目录在 `oriel-core/locales`，避免下层反向依赖UI；native MUI首帧后初始化；用户批准的决定5优先：Shell/公共文件选择器/系统属性页保留OS语言；Display无窗口上下文时读取进程语言生成文字；日期/数字原行为与稳定 `_标记` 文件后缀不变。后续新增文案必须进目录，不再引入zh bool。M9.17需写入spec/ADR的事项详见notes，本步未写docs联接/主检出/legacy。
- **证据**：`D:\codex\m9-work92` 保存94份构建辅助/日志/exit/import、完整目录/缺译/复用/文件报告、`smoke-result.json`与原始run日志、基线优化Dev快照 `baseline-app`、人工包一致性 `preservation-result.json`。旧M9.1证据在m9-work91。首轮smoke字段解析脚本错误后只恢复未执行阶段，没有重复通过阶段。
- **授权清理已完成**：用户2026-12-06明确回复“删除 提交”后重新核对绝对路径、顶层/内部无联接、目标进程0、两套保留二进制逐字节一致，原生PowerShell删除 `D:\project\Orielfolder\oriel-v2\build\m92-target`、`D:\codex\m9-acc\base-src`、`D:\codex\m9-acc\base-target`、`D:\codex\m9-work92\baseline.tar`，四路径均不存在；证据、基线Dev快照和manual1/2保留。旧自动审批拒绝发生在用户授权前；未运行旧拒绝脚本，采用本次已批准的 `m92-cleanup-approved.ps1`。第一轮中文路径误解码在删除前退出1，Unicode路径修正后第二轮exit0。见D盘cleanup-result.json及cleanup-approved2.log。
- **改动归属**：106产品文件 + 本步notes/task/handoff/prd属本任务；原有M9.1提交号回填保留。`crates/oriel-shell/tests/thumbs.rs`原换行差异、M8未跟踪文档未动；workspace journal/index本就含M8内容，只按要求追加本步session，仍不可暂存。后续其他M9 brief/rules/gpt规划文件未随意纳入提交。
- **下一动作**：完成用户已授权的M9.2本地提交，回填实际提交号并记录session后停下。人工验收与清理均完成，无产品半成品或底层阻塞；不推送，不自动开始M9.3。

## Checkpoint Log

| 日期 | 步 | 结果 | 提交 | 待用户 |
|---|---|---|---|---|
| 2026-12-05 | 规划 | prd、m9-rules、m9.1–m9.17 brief、gpt-handoff、handoff、task.json 写完 | 未提交 | 决定 1–7；批准提交大纲 |
| 2026-12-05 | M9.1 | 实现与定向回归完成；完整 check 三轮失败，最新是崩溃转储 0 字节 / 超过 20 秒的底层阻塞；按规则停下 | 未提交 | 授权独立崩溃/转储修复步骤，之后回本步补齐验收；不开始 M9.2 |
| 2026-12-05 | 授权底层修复 | 用户“先解决”；加载器锁回归red→green，真实helper超时/partial发布与10项crash回归通过 | 未提交 | 原early inline边界保留，partial留作诊断 |
| 2026-12-05 | M9.1 done | 最终check全绿0警告、优化Dev/实际多窗口冒烟、1.984ms、静态DLL27、人工包与Trellis更新 | 未提交 | 用户人工检查；明确“提交”才提交；不开始M9.2 |
| 2026-12-05 | M9.1 用户验收与提交 | 用户确认测试通过；31文件本地提交；未推送，未重复已通过检查 | `5a9b679` | 停在M9.1，等用户点名后续步骤 |
| 2026-12-05 | M9.2 实现/自动验证完成 | 746键十语目录、live切换；check1289/0/15/0警告，Dev/smoke exit0；双窗paint9.497ms，启动169.629ms，静态DLL27；manual2/Trellis完成；清理被自动审批拒绝、生成路径保留 | 未提交，HEAD `5a9b679` | 用户人工检查；授权四个生成路径清理；明确“提交”才提交；不开始M9.3 |
| 2026-12-06 | M9.2 用户人工验收 | 用户确认其余项OK；damaged.zip故意无效，损坏提示符合预期，且切到English后变为英文，人工验收通过；仅澄清步骤，无产品改动或重复检查 | 未提交，HEAD `5a9b679` | 仍等明确提交授权及四路径清理授权，不开始M9.3 |
| 2026-12-06 | M9.2 清理与提交授权 | 用户明确“删除 提交”；四个生成路径已核对并删除，证据/基线快照/manual1/2保留；复用已通过验证，准备本步110路径提交 | 本次写入后回填 | 完成本次提交后停下，不推送或开始M9.3 |

M9.1历史收尾：target已删除、用户验收通过并完成31文件本地提交5a9b679；提交后task/handoff回填和Session82留在工作区，未额外提交。M9.2的target仍保留，两者不可混淆。

Trellis 实际记录：`add_session.py --commit - --no-commit` exit0，Session **83** 已追加到 `journal-2.md` 并更新 `index.md`；未自动提交，混合工作日志仍不暂存。

2026-12-06 人工验收 Trellis 记录：Session **84**，`add_session.py --commit - --no-commit` exit0；仍未暂存/提交。
