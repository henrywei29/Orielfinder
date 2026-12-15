# M10 handoff

## Current State
- 2026-12-15 M10.1（版本号 + Dev/正式身份拆分）**代码完成并验证，未提交**。版本 2.0.0（workspace 唯一来源，VERSIONINFO 2.0.0.0，关于页 2.0.0）；四个 exe 嵌入 VERSIONINFO（主 exe 带 blue.ico）；正式版开机启动开关接通；cargo 产物名→身份 exe 名映射（Identity::exe_mapping、build-dev.ps1 表）；tools/print-version.ps1 供 M10.2 Inno Setup 读版本。证据：D:\codex\m10-1\（m10-1-audit.md、codex-m10-1-round1-report.md、claude-*.log、claude-versioninfo.json、claude-release-smoke-result.json）。正式身份测试二进制已删除。
- 2026-12-15 主区更正：M10.0 已本地提交 55f4bb6 + eaf7434（PR-M7-1 thumbs.rs），未推送；下行"未提交"为提交前旧状态。下一步 M10.1（版本号与身份拆分），子会话审计后交用户定版本号等。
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
- 2026-12-15 M10 主区：用户"继续"→ 开 M10.1 子会话。现状：identity.rs 已有 Dev/正式两套常量与 release feature（M1 起），workspace version 0.1.0。
- 2026-12-15 M10.1 子会话（Claude）：只读审计完成，报告 D:\codex\m10-1\m10-1-audit.md。版本号已经只有一处来源（workspace version）。缺漏：G1 正式版开机启动开关不可用；G2 四个 exe 无 VERSIONINFO 和图标；G3 thumbhost/pdfhost 无 release feature；G4 cargo 产物名固定为 Dev 名，正式版回退名失效；G5 正式身份没有测试；G6 folder-tags.json 与 v1 同名同目录（待确认）。待用户定：起始版本号（建议 2.0.0）、是否允许在 D:\codex 下用 --features release 编译测试二进制、公司名、exe 图标、G6。未派 Codex，未改代码。
- 2026-12-15 用户决定（原话）："安装工具用 Inno Setup，版号用2.0" → 安装工具 Inno Setup；起始版本 2.0（按 semver 记为 2.0.0）。已转达 M10.1 子会话。测试设备仍待答复。
- 2026-12-15 M10.1：M10 主区转达用户原话"安装工具用 Inno Setup，版号用2.0"→ workspace 2.0.0，VERSIONINFO 2.0.0.0，"关于"页显示 2.0.0。release 测试二进制、公司名、图标、G6 仍待用户答复。
- 2026-12-15 M10.1：用户本人在 M10.1 会话的提问里答复（选项原话）："同意编译 (Recommended)"（正式身份测试二进制只放 D:\codex\m10-1\target-release，不改名、不打包、不签名，数据目录指到 D:\codex 下，和 Dev 同时跑核对隔离，不开开机启动、不设默认文件管理器，测完删除）；"OrielFolder (Recommended)"（公司名和版权行）；"嵌入 blue.ico (Recommended)"；folder-tags.json "有意共用，保持"。这是用户为 M10.1 测试特批的正式身份编译，不延伸到以后的任务。
- 2026-12-15 M10.1 子会话（Claude）：Codex 第 1 轮完成（报告 D:\codex\m10-1\codex-m10-1-round1-report.md），共 24 个文件。Claude 审查 diff 后在沙箱外补跑（Codex 沙箱写注册表被拒）：core lib Dev 71/71、--features release 70/70（含开机启动注册表测试根往返），release m59b 6/6，worker 回退 3/3，version_resource 1/1（四个 exe），settings_about 3/3。fmt 通过。build-dev.ps1 成功（主 exe 10.90 MB，比 M10.0 多 0.1 MB，是图标）。8 个 exe 的 VERSIONINFO 全部对上（Dev / 正式产品名、原始文件名、2.0.0.0、OrielFolder、©）。正式身份冒烟（用户已批准）：和 Dev 同时运行，两者都出首帧、退出码 0；窗口类 OrielFolder.Main / OrielFolderDev.Main 分开，中枢类分开；数据只写各自 LOCALAPPDATA 下的 OrielFolder / OrielFolderDev；真实 %LOCALAPPDATA%\OrielFolder 时间戳不变；Run 键没有任何 OrielFolder* 值。target-release（1.49 GB）已删除。附注：正式版按设计忽略 ORIEL_INDEX_ROOTS，冒烟 8 秒内未写 name-index.bin；冒烟时两个实例冷启动各有 1–2 次 ui_stall（约 350–390 ms，机器刚完成编译、负载高），与身份无关，未深究。thumb-bench 示例仍按数据目录名拼回退名（只是示例，未改）。全量 check 留到 M10 总验收。
