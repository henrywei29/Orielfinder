# M10 打包与发布准备

来源：`D:\project\Orielfolder\Orielfolder\docs\development-plan.md` §M10（210–214）、"M10 前必须完成" A/B/E（216–222）、§1.4、D1、§4.3 M10 行；`docs/spec/14-platform-packaging.md`、`docs/spec/90-checklist.md`（701 项）。

## 范围
D1 普通安装程序、版本号、Dev / 正式身份、补测（跨显卡、TDR、其他机器）、发布流程（14 章）。只做 Dev；产出正式版 / exe / 安装包须用户明说"放进正式版本"或"输出exe"。签名由用户自己做。

## 完成标准
90 号清单 701 项全部打勾；§1.4 未验证项全部补测；性能目标在至少两台机器达标；§4.3 M10 手测（安装、升级、卸载；跨显卡；TDR；第二台机器全部性能测试）。

## 前置核对（M10.0，2026-12-14 主区只读核对）
- A 组：PR-M9-4 / 12 / 14 / 15 在 M9 prd.md 中仍写"正式版后修"，未修（PR-M9-14 用户曾说"M9 结束后一起修"）。与规划"M10 前必须完成"冲突，待用户定。
- B 组：PR-M8-8/9/11/14/15、PR-M7-1/2/3 均未修；PR-M7-5 已在 3d77c04 修。用户曾说 B 组不另开会话，与规划冲突，待用户定。
- E 组：需外部设备，待用户告知可用设备。
- PdfHost 孤儿：`crates/oriel-shell/src/pdf/launch.rs` 用 PROC_THREAD_ATTRIBUTE_JOB_LIST 在 CreateProcess 内加入 KILL_ON_JOB_CLOSE job（注释 134 行），挂起→恢复之间父进程退出也会被 job 关闭杀掉；风险看来已消除，待一个小测试确认（父进程在 resume 前被 TerminateProcess）。
- 90 号清单当前 0/701 打勾（docs/spec 未回填），需逐章回填。

## 步骤（待用户批准）
见 handoff.md。
