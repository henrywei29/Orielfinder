# M10 handoff

## Current State
- 2026-12-15：M10.0（A/B 组 + PdfHost 测试 + 用户追加主题外观）**已完成，全部未提交**（rewrite/v2 工作区，110 个文件变更，暂存区为空）。最终全量 check 全绿（D:\codex\m10-0\check-final-2.log，113 个测试结果 ok，"All workspace checks passed"）。
- 仍开放：PR-M8-14（5k 暖导航 p95 head 17.9 ms，预算 16；同次 base 21.7，基线本身也不达标）、PR-M8-16（真实 FTP/FTPS/SFTP 服务器测试，用户决定正式版后）。
- 待用户决定：是否提交（暂存时只按路径；不暂存 skills-lock.json、journal/index；thumbs.rs 有 PR-M7-1 真实改动需先问）。M10 后续（设备、安装工具）由主区处理。
- 证据目录：D:\codex\m10-0\（codex-ab-round1~5 任务书与报告、shots-r1、shots-cjk、perf.py、check-final-2.log）。

## Checkpoint Log
- 2026-12-14 M10 主区（Claude）：建任务 12-14-m10-packaging-release；A 组 4 项实际未修；B 组 8 项未修（PR-M7-5 已修）；PdfHost 已用 JOB_LIST，孤儿风险待测试确认。
- 2026-12-14 用户决定（原话）："先修 A/B 组" → M10.0 = A 组 PR-M9-4/12/14/15 + B 组 PR-M8-8/9/11/14/15、PR-M7-1/2/3 + PdfHost 确认测试；设备与安装工具仍待答复。
- 2026-12-14 M10.0 子会话（Claude）：排查 A/B 组 12 项 + PdfHost 测试，修复计划已交用户确认，尚未派 Codex、未改代码。thumbs.rs 的工作区"改动"只是 CRLF（index LF、autocrlf=true），无内容差异。
- 2026-12-14 M10.0 子会话：用户追加"主题外观"（圆角、文字对齐、恢复 v1 颜色标签竖条、去掉 Miller 小蓝条），Codex 第 1 轮已改 46 个文件（未提交）；oriel-ui/oriel-render clippy 0 警告，测试 1 项既有语言竞态失败（修法已写进 A/B 说明）；Dev 已构建，截图 12 张在 D:\codex\m10-0\shots-r1\。按用户要求截图后暂停，A/B 组（说明 D:\codex\m10-0\codex-ab-round1.md，另含 PR-M9-18、路径比较、语言竞态三项测试修复）尚未派发。
- 2026-12-15 M10.0 子会话：主题第 2 轮（图标视图标签改 v1 左上角 9px 圆点、斑马纹与选中背景同圆角同缩进）Codex 完成，定向 18 测试通过，Dev 重建并重拍 8 张截图确认（D:\codex\m10-0\shots-r1\）。按用户"先修两处再派"已派 A/B 组（D:\codex\m10-0\codex-ab-round1.md，日志 codex-ab-round1.log）。全部未提交。
- 2026-12-15 M10.0 子会话：A/B 第 1 轮报告 D:\codex\m10-0\codex-ab-round1-report.md；沙箱外复跑 PdfHost 孤儿测试通过（JOB_LIST 确认有效）、settings_pages/thumbs/crash_notice/settings_about 通过。第 2 轮修两个重复性测试失败（实例作用域名 >32 字符；UNC 补全并行时地址框焦点竞争 + 启动期计时），沙箱外 nav_completion 6/6×2、settings_shortcuts 5/5×2。PR-M9-15 四语截图确认（D:\codex\m10-0\shots-cjk\）。用户批准"改底层"→ 第 3 轮 PR-M8-9（临时名+journal+退出取消）、PR-M7-2（可见页快照、并行排名、增量查询）已派（codex-ab-round3.md）。全部未提交。
- 2026-12-15 M10.0 子会话：A/B 第 3 轮完成（报告 codex-ab-round3-report.md）。工作账号额度用完，已切换到 personal。用户决定服务器测试推迟到正式版之后，已在 M8 prd 加 PR-M8-16。第一次全量 check 失败于 settings_window（last_main_close… 退出 530–1200 ms）。
- 2026-12-15 M10.0 子会话：查明根因：许可列表返回后，设置线程同步预建隐藏的许可 EDIT（CreateWindowExW、字体、文本），被阻塞约 700–860 ms，关闭请求一直排队。基线 7fd5d1b 本来就有这个问题，整文件并行跑也失败（241/265 ms）。第 4 轮（codex-ab-round4-report.md）改为队列空闲 250 ms 后再预建，只在正文就绪后建，关闭或退出时跳过；顺带修掉关闭时把缺省浏览偏好写盘（pane/shell.rs、core/settings.rs）。第 5 轮只改测试：settings_window.rs 加 RwLock，退出预算用例独占运行（11 个 Dev 进程并行抢 CPU 时测不准单实例预算）。
- 2026-12-15 M10.0 子会话：最终全量 check 全绿（check-final-2.log）。Dev 重建后在桌面配对测导航（perf.py，base 与 head 交替，各 6 轮 × 5 帧）：nav p95 base 21.7 / head 17.9 ms，首帧中位 19.3 / 16.0；nogit p95 20.0 / 18.1。PR-M8-14 比基线有改善但仍未达 16 ms，保持开放。全部未提交。
