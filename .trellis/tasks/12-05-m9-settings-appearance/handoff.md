# M9 handoff

## Current State

- **M9 完成，M10 可以开工（2026-12-14，用户批准提交）。** M9.17 总验收 + M9.18 性能修复一起本地提交（未推送）。正式版后 bug 见 `prd.md` 的 PR-M9 表（PR-M9-28/29/34/35 已修、31/32 撤销、30 观察、33 部分修复）；验收证据 `m9.17-notes.md`、`m9-checklist.md`、`m9.17-manual-checks.md`、`m9.18-notes.md`、`m9.18-manual-checks.md`。docs 已由用户两次 staging 更新（docs 不在 git 中）。待用户授权清理：`build/m910…m918-target`、`build/m918-codex*`、`D:/codex/m9-acc`、`D:/codex/m9-work9*`、`D:/codex/m9-manual*`。

- **M9.18 性能修复：完成，未提交（2026-12-14，起点 1f07311 + M9.17 未提交收尾；Codex 第 1–3 轮、agy 第 4–7 轮编写，Claude 协调与普通桌面测量）。** 详见 D:/codex/m9-work918/m9.18-notes.md。
  - PR-M9-28 首次引导 508–556 → 99–151 ms；PR-M9-29 热激活 83–95 → 1–4 ms、各页 ≤11.4、常规页回访 ≤10.6；PR-M9-35 主题最慢 65、语言 ≤144；PR-M9-34 关闭 → 退出各场景 52–194 ms（动画 9 次中 1 次 232，用户确认通过）。
  - PR-M9-33 对 e32e6a1 配对 6×10：键盘就绪 235.3 → 234.9 回基线；首列表 156.9 → 171.9 仍 +15，其中 main 前 +8.9 是杀毒按 exe 体积扫描，记部分修复。
  - 退出契约变化（用户批准）：数据全部落盘后 TerminateProcess；整个程序退出时设置 / 引导窗口先提交再隐藏、不 DestroyWindow，线程 unregister 后 park；显卡设备后台释放并在 exit_released 前等待（≤300 ms）。用户决定 MinimizeToTray 默认开。
  - 检查：完整 check 1,717 通过 / 0 失败 / 19 忽略 / 0 警告；导入 27 + 15 不变；exe 11,562,496 → 10,771,456 B。
  - 用户 2026-12-14 人工检查 8 项全部通过。
  - 用户 2026-12-14 20:18 已运行 D:/codex/m9-18-staging/install-m918.ps1，三份 docs 已更新（备份 D:/codex/m918-docs-backup-20261214-201810-584）。
  - **下一动作**：已提交（见最上方）。prd-addendum.md 已由主区并入 prd.md。清理 build/m918-target、build/m918-codex*、D:/codex/m9-work918 需授权。不开 M10。

- **M9.17 部分验收，仍 in_progress**（2026-12-13 Codex 沙箱内测；2026-12-14 Claude 普通桌面复测，1f07311 对 e32e6a1）。check5、check6 连续两遍全绿（1,704 通过 / 19 忽略 / 0 警告），check4 只因 PR-M9-18 看门狗偶发失败（串行也会出现）。5k 导航、滚动、UIA、备份、语言达标；PR-M9-31、32 撤销，28、29 保留，30 保留为观察。用户 12-14 决定“接受，记入待修”：冷启动相对基线 +15 / +32 ms → PR-M9-33，有附属窗口时关闭 → 退出 209–314 ms → PR-M9-34，多窗主题更新 115–130 ms → PR-M9-35，都在正式版后修（暂记在 D:/codex/m9-acc/prd-addendum.md，提交时由主区并入 prd.md）。用户 12-14 人工清单全部通过。剩下的是用户决定是否运行 staging（D:/codex/m9close-staging/install-m9close.ps1）、清理、提交。暂不安装 staging，不开 M10。详见 D:/codex/m9-acc/m9.17-notes.md「普通桌面复测」和 codex-final.md。

- **M9.16 翻译补全：完成，未提交，等用户人工检查（2026-12-12，基线 `11987db`；Codex Work 编写第 1/2/3/3b/3c/3d 轮，Claude 协调）。** 详见 `m9.16-notes.md`。
  - 10 种语言均 1146/1146，缺译 0；完整性门禁（缺键 / 空值、占位符、访问键）在 `oriel-core/tests/catalogue.rs`，全绿。每种语言另复用旧版 119–129 条，新译 749–783 条；术语表 `crates/oriel-ui/locales/glossary.md`。
  - 英文原文改了 3 处，10 种语言都已同步；简中改了 2 处。主题名保持原文。语言名称 10 种都用本名（简中由用户 12-12 决定改为本名，命令面板补了中文别名）。
  - 布局修复：网络 / 远程原生对话框、快捷键页按钮、引导页标签页示意、预览元数据标签列、设置下拉框、卡片按钮。最终 PrintWindow 截图 `D:/codex/m9-work916/shots-final/`（伪本地化 / 德 / 波 / 日）。
  - 检查：`check.ps1` 第 1 遍真回归（提示框，3b 修复）；第 2 遍偶发 PR-M9-26；`--no-fail-fast` 补跑 1698 passed / 2 failed（PR-M9-20 偶发 + 测试间进程语言泄漏，3d 修复后定向复跑全绿）；fmt / clippy 0 警告；release 特性检查 exit 0。
  - build-dev 11,562,496 B（+533,504）；导入 27 静态 + 15 延迟，未变；两窗口在 10 种语言间切换，最慢 35.6 ms（≤ 150 ms）。
  - 人工包 `D:/codex/m9-manual16/demo.cmd`。新增正式版后 bug：PR-M9-26（偶发）、PR-M9-27（波兰语复数）。
  - **下一动作**：已验收并本地提交 `1f07311`（未推送）；下一步 M9.17 总验收，由主区开子会话。清理 `build/m916-target`、`build/m916-codex*`、`D:/codex/m9-work916`、人工包冒烟 profile，需用户授权。不开始 M9.17。
- **M9.15 UIA（二）+ 高对比度全检 + UIA 冒烟层：用户验收通过（“都通过了，提交”），已本地提交 `11987db`（2026-12-12，117 个文件，未推送；完成于 2026-12-11，起点 `a7e63ba`，Codex Work 编写，Claude 协调）。未暂存 / 提交。** 详见 `m9.15-notes.md`；派单 / 结果 `D:/codex/m9-work915/`（`codex-jobs.txt`），Codex 任务书 `build/m915-codex/`。
  - 中途用户“先暂停吧” → 取消第 3b 轮；用户“继续塞” → `--resume-last` 续做。全程 Work 账号。
  - 实现：主窗口其余界面全部接 UIA（kind 32–49）；设置 / 引导 / Quick Look / 日志窗口各自 root（按 HWND 隔离上下文，协调者决定，非底层失效）；原生 EDIT / RichEdit 用 `IAccPropServices` 动态注解命名（无新导入）；F6 / Shift+F6 区域循环 + 焦点环（高对比 2 px）；高对比禁用态改不透明 GrayText、按钮 ButtonFace / ButtonText；冒烟层 `tests/uia_smoke.rs` + 树导出 `tests/uia_tree.rs`（19 份骨架）。
  - 检查：桌面 `uia_tree` 19/19、`uia`、`uia_smoke` 通过；check 第 1 遍真失败（catalogue 未使用键，第 4g 轮修）、第 2 遍偶发 PR-M9-25（onboarding），之后 `cargo test --workspace --no-fail-fast` 113 段 1687 passed / 0 failed / 19 ignored / 0 警告 + release check 0。build-dev 11,028,992 B；导入 27 + 15（不变）。
  - 性能：无客户端 Details 导航 / 滚动对 M9.14 无变化；冷启动对 M9.14 +7.9 ms（M9.17 复测）；带客户端 WS +3.83 MB、焦点 p95 20.4 ms、关闭 → 退出 107 ms。
  - 高对比复拍 `D:/codex/m9-work915/hc-shots-final/`（四套各 23 张 + 拼图）。
  - **下一动作**：M9.16 由主区另开子会话进行（在 M9.15 之上）。清理 `build/m915-target`、`build/m915-codex*`、`build/m915-uia-dumps`、`D:/codex/m9-work915`、人工包冒烟 profile 需授权。
- **M9.14 UI Automation（一）：用户验收通过，已本地提交 `a7e63ba`（2026-12-11，起点 `3a50df1`，Codex Work 编写，Claude 协调）。未推送。** 详见 `m9.14-notes.md`。
  - 底层停点 → 用户选方案 A：`#[implement]` 对象是 agile 的，provider 与线程无关，读写状态时用 `SendMessageTimeoutW(WM_APP+95)` 转到界面线程；销毁时 dead + `UiaReturnRawElementProvider(None)` + 断开。timer 54 未用。
  - 内容区树：Details DataGrid、List / Icons List、Miller 每列一个 List、内联 TreeItem、主页 / 回收站 / 日志列表；焦点 / 选择 / 结构 / 重命名事件；钩子 `uia:state`。
  - 检查：UIA 客户端测试（真实桌面，四种视图）通过；`run-check.cmd` 第 5 遍全绿 111 段 / 1645 passed / 0 failed / 17 ignored / 0 警告（前 4 遍：偶发 PR-M9-23 / 24 / 20，和一次颜色字面量扫描的真问题，已修）。
  - build-dev 10,690,560 B；导入 27 静态（不变）+ 15 延迟（+UIAutomationCore）。
  - 性能：导航 / 滚动对 M9.13 无变化；冷启动对 M9.13 −9.5 ms；带客户端 WS +1.9–4.1 MB、焦点事件客户端 p95 ≤ 19.6 ms、关闭 → 退出 ≤ 131 ms。本机有常驻系统级 UIA 客户端（首帧后约 400 ms 建 root）。
  - 人工包 `D:/codex/m9-manual14/demo.cmd`（7 节中文步骤，讲述人由用户自己开）。
  - **下一动作**：停在 M9.14，等用户点名下一步（M9.15）。清理 `build/m914-target`、`D:/codex/m9-work914`、人工包冒烟 profile 需授权。不开始 M9.15。
- **M9.13 动画补全：完成，等用户人工检查（2026-12-10，起点 `b688c53`，代码由 Claude 编写，用户指示）。未暂存、未提交、未推送。** 详见 `m9.13-notes.md`。人工检查反馈轮（12-10）：侧栏悬停淡入缓存、主页多卡片阴影交叉淡入已修；滚动按显示器刷新出帧 + 触控板增量直接应用已完成（滚动代码由 Codex 编写），check 第 11 遍全绿，等用户人工检查。
  - 动画：
    - 每个主窗口一个时钟（timer 52，53 保留；17、36 退役）。
    - 开关 = 设置 + `SPI_GETCLIENTAREAANIMATION`，`WM_SETTINGCHANGE` 实时生效；钩子 `anim:*` / `sys:anim`；事件 `anim_frame` / `anim_switch` / `anim_state`。
    - A3 / A4 平滑横向滚动、A15 按钮悬停淡入；Miller / Toast / 主页阴影 / Shelf 迁到时钟并受开关控制；Miller 超过 9 列后往深一级也滑入。
    - 设置说明文案（en / zh-Hans 正式，其余 8 种 M9.16 翻译）。
  - 底层修复（用户指示“先修好再跑测试”）：PdfHost 和缩略图宿主改为在 CreateProcess 内加入 kill-on-close 作业（JOB_LIST），不再挂起后才加入。之前父进程在这段窗口里退出会留下挂起孤儿，锁住 exe。加了两个回归测试。
  - 检查：第 8 遍 `run-check.cmd` exit 0，110 段 / 1593 passed / 0 failed / 15 ignored / 0 警告。
    - 第 1–7 遍：第 3 遍是我用了非惯例环境；第 4、5 遍被 PdfHost 锁住；其余是既有偶发，记为 PR-M9-18 / 19 / 20。
    - 之后 Miller 修正补跑了 fmt / clippy / oriel-ui lib 548 / animations 2/2。
  - build-dev 10,535,424 B；导入 27 + 14 不变。
  - 性能：动画帧 p99 ≤ 2.12 ms（Shelf 有一帧偏大，after-main 候选）；空闲 0 tick；两种开关关闭时 0 帧。滚动 p99 List 不变、Icons +0.27 ms；冷启动对 M9.12 −3.2 ms。
  - 人工包 `D:/codex/m9-manual13/demo.cmd`（main / fresh / dark / en / off，11 节中文步骤，Windows 开关由用户手动切换）。
  - **下一动作**：等用户人工检查。用户说“提交”后，按 notes 第十节逐个路径暂存。清理 `build/m913-target`、`build/m913-perf`、`D:/codex/m9-work913`、人工包冒烟 profile 需授权。不开始 M9.14。

- **M9.12 导航补全：完成，用户人工检查通过（2026-12-09，“通过了，提交”），已本地提交（起点 `ea9ad79`，提交号见 task.json），未推送。** 详见 `m9.12-notes.md`。
  - 分工：Codex（gpt-6.1-sol，配置 effort high，非 fast）personal 写第 1、2 轮和第 3 轮大部分；第 3 轮中途 personal、Work 先后额度用完，用户“暂停”后指示 **“你自己做，继续”** → Claude 收尾（编译 / clippy、修集成测试前提、焦点顺序断言、release cfg、建议弹层与地址框同宽）。
  - 7 项：历史下拉（右键 / 长按，≤15，`Navigation::jump`，每窗格独立）；地址栏建议（空 → 15 最近，输入 → ≤10，worker + 2 s / 64 LRU 缓存，可取消，ZIP 用索引，UNC / 远程只读缓存）；地址栏命令（spec 4.7，先按原规则查存在）；面包屑 `›`（worker，当前子目录打勾，ZIP / 远程可用）；折叠规则 spec 4.6 + 提示 + `…` 渐变；主栏复制路径（同 `Command::CopyPath`，按钮复制当前文件夹，Ctrl+Shift+C 仍复制选中项）；List / Icons 分组 None/Name/Type/Date/Size（`ExplicitViewGroupBy`，可折叠，键盘 / 框选跨组）。
  - 检查：最终 check.ps1 exit 0，109 段 / 1580 passed / 0 failed / 15 ignored / 0 警告（前 5 次失败原因见 notes）；build-dev exit 0，EXE 10,519,040 B；导入 27 + 14 不变；Run 键无 Oriel 条目。
  - 性能：弹层 ≤ 17.2 ms（历史中位 2.18，建议中位 2.14 / 最大 8.28，坏 UNC 弹层 10.05 ms 不阻塞）；分组 关 / 开 25k 导航 p95 List 8.8 / 18.3、Icons 8.12 / 15.96 ms，滚动 p99 无差别；冷启动 vs `e32e6a1` 配对中位 +4.7 ms（11 对）。
  - 截图 `D:/codex/m9-work912/shots/`（浅色 zh + 深色 en 各 12 张）；人工包 `D:/codex/m9-manual12/demo.cmd`（main / fresh / dark / en / zip / unc，中文步骤，`app\` EXE SHA256 `BCBFECC0…D042`）。
  - 用户人工检查（2026-12-09）：其他都 OK；“zip 不能展开”“列表视图找不到分组”都不是 bug（ZIP：Miller 单击 / 列表双击即可进入，ZIP 无就地展开箭头按 spec；分组：须先切列表视图，入口为工具栏 A↕ 排序 → 分组依据、空白处右键 → 分组依据，已用真实菜单路径验证），已更新 `人工检查步骤.md`；新增 PR-M9-17（Miller 打开 ZIP 后左列图标消失，M9.11 已有）。
  - 英文 `₩` 沿用 PR-M9-15；after-main 候选：25k 分组导航 +8–10 ms、Details 无组折叠、List 折叠组仍占一列宽。
  - **下一动作**：停在 M9.12，等用户点名后续步骤（不自动开始 M9.13）；原：用户说“提交”后按 `D:/codex/m9-work912/step-files.txt` + notes / task.json / handoff 逐个暂存。不开始 M9.13。清理 `build/m912-*`、`D:/codex/m9-work912` 需授权。

- **M9.11 引导页：完成并已本地提交（2026-12-09，起点 `a3fda56`）。** Codex personal 写第 1、2 轮（第 2 轮末额度用完）；第 3 轮按用户“都限额了，你自己写吧”由 Claude 写（开场演示等 GPU / 图标就绪、空闲预热各页、打开分段计时、标签演示外形）。独立线程 1200×780 无边框圆角窗口、6 页、下一步 / 开始使用 / 页点 / → Enter ← Esc、0.45 s 换页 + 精简演示动画（遵守动画开关、Windows 动画、高对比）、10 语言（pl 新写）、首帧后首次运行、打开即写 Completed、关于页重新查看 / 不再显示、钩子 `onboarding:*`、事件 `onboarding_*`、`WM_APP+93`、timer 49、Dev `ORIEL_NO_ONBOARDING`。check 1551 passed / 0 failed / 15 ignored / 0 警告（第一次因真实鼠标点到测试窗口致 theme 测试失败，重跑全绿）；onboarding 集成 11/11；EXE 10,381,824 B、导入 27+14 与 `e32e6a1` 同；首开 243–281 ms、重开 44–59 ms、每帧 ≤4.4 ms；冷启动 vs M9.10 +0.6 ms（vs `e32e6a1` +12.4 ms，差距在 M9.10 构建上已存在，M9.17 复核）、全新 vs 已完成 −0.6 ms。无新 PR-M9。详见 `m9.11-notes.md`；人工包 `D:/codex/m9-manual11/demo.cmd`。**用户人工检查通过（“通过了，提交”；中途反馈的“重新点 demo.cmd 还会弹”是人工包每次新建 profile 所致，已改包并复测）**，已本地提交 `ea9ad79`（51 个路径），未推送。**下一动作**：无待办，等用户点名下一步；是否清理 `build/m911-target`、`D:/codex/m9-work911` 需授权。不开始 M9.12。

- **M9.10 配置备份导出 / 导入与旧版导入（D2）：完成并已本地提交（2026-12-08，起点 `ea381ae`）。** Codex 写第 1、2 轮（personal → 额度用完后按用户“切work继续”换 Work）；第 3 轮按用户“不用codex了你自己修”由 Claude 写（自导出再导入不误报“已调整”、钩子路径去 `\\?\` 前缀）。常规页导出 / 导入按钮 + 状态行、IFileSaveDialog / IFileOpenDialog、TaskDialog 确认（默认取消）、安全副本、`import_batch` 事务（设置 + 工作区原字节回滚）、`WM_APP+87` 广播即时生效、`WM_APP+92` 完成消息、旧版 SPAN Dev Configuration 导入、钩子 `backup:*`、事件 `config_export` / `config_import`。check 1514 passed / 0 failed / 15 ignored / 0 警告；第 3 轮目标测试全过；EXE 10,225,152 B、导入 27+14 与 `e32e6a1` 同；导出 ≤17.7、1.1 MB 导入 ≤25.7、UI 线程 ≤0.005、两窗口应用 ≤8.8 ms，冷启动配对 +0.8 ms；PR-M9-16。详见 `m9.10-notes.md`；人工包 `D:/codex/m9-manual10/demo.cmd`。**用户人工检查通过（“通过了，提交”），已本地提交 34 个文件，未推送。** **下一动作**：无待办，等用户点名下一步；是否清理 `build/m910-target`、`D:/codex/m9-work910` 需授权。不开始 M9.11。

- **M9.9 高级 / 关于 / 开源许可 + 日志与崩溃：实现与自动验证完成，未提交（2026-12-08，起点 `e826cba`）。** 由 Codex 写码，共 3 轮，模型 gpt-6.1-sol，按用户要求用 personal 账号。第 2 轮末 personal 额度用完一次，用户告知已重置后继续。

  **已完成的内容**
  - 高级页：
    - 终端选择。
    - Git 行：首次进入时在后台线程检测，检测不到则禁用。
    - Hex / 哈希开关。
    - 缩略图隔离行：禁用并写明原因。
    - 日志 / 转储：打开、复制路径。
    - 默认文件管理器卡片：Dev 下全部禁用；release 路径只在私有测试根上做单测。
    - 打开数据文件夹。
  - 关于页：
    - 大图标，显示版本、构建哈希和 Dev 标记，可复制。
    - “不再显示引导”同时写 `OnboardingDisabled` 和 `OnboardingCompleted`。
    - “重新查看引导”禁用，留给 M9.11。
  - 开源许可页：
    - 清单签入仓库并经人工审核：`assets/licenses/third-party.json`，182 项 + 156 份许可证文本。
    - 由 `tools/gen-third-party.ps1` 手动生成，构建时不生成。
    - 有完整性测试。
  - 日志与崩溃：
    - 日志末行写 `clean_exit`。
    - 首帧后弹“上次异常退出”Toast（`WM_APP+91` wParam0）。
    - UI 卡顿看门狗：每 50 ms ping 一次，延迟 ≥150 ms 记 `ui_stall`。

  **检查**
  - `check.ps1`（第 2 轮后，一次）exit 0：1468 passed / 0 failed / 15 ignored / 0 warnings。
  - 第 3 轮：定向测试；真实桌面补跑沙箱受限用例。
  - Dev EXE 10,130,944 B，导入 27 + 14，与 `e32e6a1` 相同。

  **性能**

  | 项目 | 结果 |
  |---|---|
  | 高级页首开 | ≤54.3 ms |
  | 高级页页构建 | ≤34.7 ms |
  | 回切 | ≤14.8 ms |
  | Git 检测（后台线程） | ≤89.6 ms |
  | 应用到窗口 | ≤2.9 ms |
  | 许可证文本切换 | ≤1.21 ms |
  | 阻塞 250 ms / 100 ms | 记 1 条 / 0 条 |
  | 退出 | ≤132.3 ms，码 0，末行 `clean_exit` |
  | 崩溃提示 | 首帧后 71.8–91.2 ms |
  | 空闲 5 分钟 CPU | 0.019 %（全核） |
  | 冷启动（M9.9 − M9.8 配对中位） | +2.9 ms |

  **记录与注册表**
  - 新增 PR-M9-15：英文界面中 CJK 回退为 Malgun Gothic，反斜杠显示成 ₩；属 M9.5 既有问题，已写入 prd.md。
  - 本步记录在 `m9.9-notes.md`，含 215 个待提交路径。
  - 截图在 `D:/codex/m9-work99/shots/`，人工包为 `D:/codex/m9-manual9/demo.cmd`。
  - 真实 Run 键不变，未写文件关联或 WER 注册表键。
  - 以下需授权才能清理：`build/m99-target`、`D:/codex/m9-work99`（含重建的 base / m98 对照构建）。

  **人工检查反馈（同日）**
  - 4B：被结束进程的日志是 0 字节。原因是 Logger 用了 BufWriter，只在关闭或 fatal 时才写入磁盘。
  - 用户决定：在 M9.9 里修。
  - Codex 第 4 轮：改为每写一行就立即写入文件，补了单测和强杀测试。
  - 第 4b 轮：修正 `tests/support/m99.rs` 的实例隔离名。原来 35 个字符，超过 32 个字符的上限被忽略，测试进程会转发给已经开着的 Dev 窗口。人工包 `demo.ps1` 的同类问题也一起修了。
  - 真实桌面验证：
    - 旁边开着一个没有隔离名的 Dev 实例时，crash_notice 6/6 通过。
    - EXE 大小不变，导入表不变。
    - 强杀后日志里保留了启动行；plain → 结束 → again 弹出提示。
    - 冷启动比第 3 轮 −2.6 ms。
  - 人工包已更新。

  **验收**：用户复测 4B 通过，原话“通过了，提交”。已按路径本地提交 `ea381aed382d02e723b435c709656ac06929ef91`（父提交 `e826cba`，215 个文件），未推送。

  **下一动作**：无待办。等用户点名下一步，不自动开始 M9.10。是否清理 `build/m99-target` 与 `D:/codex/m9-work99` 需用户授权。

- **M9.8 外观 / 快捷键页：实现、自动验证与用户人工验收完成，已本地提交 `e826cbabbabf1d283fc479e021a96a2636dc2934`（2026-12-08，父提交 `77449c1`，52 文件；未推送）。** Codex（gpt-6.1-sol，Work）3 轮写码：外观页全部行（应用图标、11 张主题卡、HSV 自定义强调色实时且每帧最多一次重建、三个滑块实时、图标包无重启提示、文件夹颜色标签开关 + 7 个名称回车 / 失焦保存、“颜色分类”在 owner 窗口开 `labels://`、动画、字体）+ 快捷键页（懒构建、M7.1 录制 / 冲突 / 重置规则不变、逐键删除、A12–A14 200 ms 受动画开关控制、保存 / 放弃 + 离页询问、录制期间全窗口屏蔽全局快捷键、写 `KeyBindingsJson`）。第 2 轮恢复了第 1 轮误改的 `iconFontScale` 存储类型（M9.1 schema 与 HEAD 一致）；第 3 轮修截图问题（快捷键文字居中、徽章 / ×、EDIT 字体映射 `edit_faces.rs` 等）。`check.ps1`（第 2 轮后一次）exit0：1422 passed / 0 failed / 15 ignored / 0 warnings；第 3 轮后真实桌面设置集成 32/32；Run 键不变。Dev EXE 10,010,624 B，导入 27+14 与 `e32e6a1` 相同。性能：首开 ≤74.6、快捷键页构建 ≤6.0、切页 ≤13.9、滑块步 ≤2.0、强调色步 ≤2.2、主题切换 ≤28.0 ms，33 次切换 WS 无增长，退出 ≤159.4 ms 码0，冷启动配对 158.3 vs 153.0 ms。用户人工检查发现下拉框被原生 EDIT 盖住 → PR-M9-14（prd.md，用户：M9 结束后一起修）。timer 47/48、native id 312–318。记录 `m9.8-notes.md`（含 52 个待提交路径）；截图 `D:/codex/m9-work98/shots/`；人工包 `D:/codex/m9-manual8/demo.cmd`。`build/m98-target` 与 D 盘证据保留，清理需授权。用户经主区转达原话“通过了，提交”。**下一动作**：无待办；等用户点名下一步，不自动开始 M9.9；PR-M9-14 在 M9 结束后一起修。

- **M9.7 常规 / 浏览 / 工具三页：实现、自动验证与用户人工验收完成，已本地提交 `77449c1fd4d9d9a8ebfa1500212a2f3b9a1f7a4e`（2026-12-07，父提交 `22c80ca`，78 文件；未推送）。** Codex（gpt-6.1-sol）3 轮写码：三页全部接线（开机启动走 Dev 专用 `ORIEL_AUTOSTART_TEST_ROOT` 私有 HKCU 测试键，托盘即时开关，文件夹选择器起始桌面，拒绝带凭据路径，索引卡片，`span.settings.toggle.{checkboxes,windowPosition,copilot}`）、四视图复选框选择模式（勾选 = `Selection.selected`，Details 表头三态）、可复用分组卡片 `controls/layout.rs`。`check.ps1`（第 2 轮后一次）exit0：90 suites / 1383 passed / 0 failed / 15 ignored / 0 warnings；第 3 轮 `settings_pages` 11/11（真实桌面），真实 Run 键始终未变。Dev EXE 9,839,104 B，导入 27+14 不变。性能：首开中位 63.1 / 最大 123.7 ms，切页 ≤8.8 ms（切回常规页 13.8–32.0 ms → PR-M9-12），控件改动 ≤3.1 ms，每窗口应用 ≤10.96 ms，带设置窗口退出 ≤97.4 ms 码 0，复选框开 / 关滚动 p99 1.62 / 1.63 ms，冷启动配对 156.6 vs 181.4 ms。无底层问题；新增 PR-M9-10~13（prd.md）。记录 `m9.7-notes.md`（含 78 个待提交路径）；截图 `D:/codex/m9-work97/shots/`；人工包 `D:/codex/m9-manual7/demo.cmd`。`build/m97-target`、`build/m96-target`、D 盘证据保留，清理需授权。用户经主区转达原话“通过了，提交”。**下一动作**：无待办；等用户点名下一步，不自动开始 M9.8。

- **M9.6 设置窗口外壳与控件库：实现、自动验证与用户人工验收完成，已本地提交 `22c80ca628dca2e2e96b422e278c3330211251d0`（2026-12-07，父提交 `5495036`，38 文件；未推送）。** Codex（gpt-6.1-sol）3 轮写码，Claude 子会话审查/检查/性能/人工包。设置窗口独立 UI 线程（`ToolKind::Settings`、`WM_APP+90` hub inbox、共享 `window/frame.rs`），`oriel-ui::controls` 控件库，侧边栏页 7 开关，入口 Ctrl+, / 底栏齿轮 / `span.settings.open.*`，Dev 钩子事件与 Dev 专用控件页。`check.ps1` exit0：89 suites / 1341 passed / 0 failed / 15 ignored / 0 warnings。性能：首次打开 43.6/46.2 ms，再开 1.9/3.0 ms，切页 ≤3.08 ms，其他窗口应用 ≤11.3 ms，带设置窗口退出 ≤85.3 ms 码 0，冷启动配对 140.6 vs 141.7 ms；Dev EXE 9,710,592 B，导入 27+14 不变。新增 PR-M9-7/8/9（prd.md）。记录 `m9.6-notes.md`；证据 `D:/codex/m9-work96/`；人工包 `D:/codex/m9-manual6/demo.cmd`。用户经主区转达原话“通过了，提交”；人工反馈的下拉框滚动/悬停已修正。`build/m96-target` 与 D 盘证据保留，清理需授权。

- **M9.4、M9.5 已完成实现、自动验证及用户人工验收，并合并本地提交。** 产品实现提交为 `533e7d60a10d53efbcd5e06e43467fb9c9bf4f9d`（父提交 `2497215`），共 106 路径（105 产品/资源/测试 + task.json），未推送。用户于 2026-12-07 先确认 M9.5 通过并授权提交，再明确确认 M9.4 人工检查也通过。
- **工作区与任务**：`D:\project\Orielfolder\oriel-v2`，分支 `rewrite/v2`。M9 整体仍为 `in_progress`；M9.6–M9.17 未开始，本次只收尾 M9.4 / M9.5。
- **M9.4**：8 套自定义主题、强调色覆盖/派生/精确重置、组件状态矩阵、D2D 缓存阴影、深色原生表面及预览/Quick Look 同步完成；原全检 1302 passed / 0 failed / 15 ignored / 0 warnings，Dev 构建完成，主题切换最大 9.065 ms。完整记录 `D:/codex/m9-work94/m9.4-notes.md`，人工包 `D:/codex/m9-manual4/`。
- **M9.5**：14 字体选项、4 份按需后台加载的 bundled 字体、按语言选择 CJK 后备、等宽/图标字体保护、字号/密度/列宽同步、system/remix/phosphor/tabler 图标包及 blue/classic 产品图标同步完成。Ctrl+滚轮保留原来的视图序列切换。
- **M9.5 已有自动证据**：原全检日志为 88 suites / 1311 passed / 0 failed / 15 ignored / 0 warnings；Dev EXE 9,581,568 B，27 静态 +14 延迟 DLL。默认/字体图标包配置的热缓存新进程启动中位数为 119.509 /116.267 ms（<=200 ms）；scale 单步最大 2.391 ms（<=16 ms）；本步四视图滚动 p99 全部 <=1.962 ms（<=4 ms）。此次仅更新文档和元数据，不重复已通过测试。
- **交付核对**：19 份资源在源码/构建/人工包三处匹配，6 二进制与已测构建一致；复制后的人工包双窗口字体、Remix、classic 产品图标同步冒烟通过，首帧前资源事件 0、资源错误 0，测试进程正常关闭。证据 `D:/codex/m9-work95/codex-closeout-smoke.json`；记录 `D:/codex/m9-work95/m9.5-notes.md`；入口 `D:/codex/m9-manual5/demo.cmd`。
- **PR-M9-4、PR-M9-5、PR-M9-6 已正式写入本目录 `prd.md` 的“正式版后 bug”表**，不再只是 D 盘候选：
  - PR-M9-4：缩略图/自定义位图等待 GPU 上传时，四视图可能短暂缺少占位图标；后续让位图绘制失败时继续 Shell/generic/pack 后备路径。
  - PR-M9-5：稳定空目录、过滤为空或错误页的提示可能在切换字体后保留旧 TextLayout；后续使普通及 Miller panel 的字体缓存正确失效。
  - PR-M9-6：继承的旧版名称到字形映射问题，已确认 Remix CSV 对应列车/Wi-Fi、Tabler 分栏对应 Pac-Man；按实际字体元数据修正映射。
  - 前两项来自静态调用链/缓存审查，未声称新增 GPU 预算或空态桌面复现；第三项已有截图、TTF 元数据及与旧版逐项一致的证据。按 M9 规则正式版后修复，无已确认的基础框架阻断。
- **本次交接与元数据提交**：用户明确要求更新现有 handoff、把三个 PR 写进 Markdown 并提交元数据；本次提交 `handoff.md`、`prd.md` 和 `task.json`。`task.json.commit` 记录产品实现提交 `533e7d6`；文档提交自身以 Git 历史为准，不为回填自身 SHA 再制造未提交元数据。新增备份、报告及 D 盘同步记录均放在 `D:/codex/m9-work95/metadata-followup/`。
- **保留项**：`build/m94-target`、`build/m95-target`、M9 人工包和全部 D 盘证据保留，没有删除或推送授权。M8 文档、`crates/oriel-shell/tests/thumbs.rs`、混合 workspace journal/index、旧 M9.3 notes 和未跟踪 `skills-lock.json` 不属于本次，不修改、不暂存。
- **下一动作**：M9.6 已提交，无待办；等待用户点名下一步骤，不自动开始 M9.7。正式版后 bug 读 `prd.md` 的 PR-M9-1–9 表；完整历史和旧测量留在下方 Checkpoint Log 及各步 notes。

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
| 2026-12-06 | M9.2 已提交 | 用户验收通过；四个生成路径已删除；核对恰好110文件，保护文件排除；未推送，未重复检查 | `71a9d1a` | 停在M9.2，等用户点名后续步骤 |
| 2026-12-06 | M9.3 实现/自动验证完成 | 主题令牌与 79 产品/测试文件迁移完成；check 全绿(86 suites/1295 passed/0 warnings)；Dev 构建与 27 静态 DLL 一致；3 表面切换 ≤13.5ms、滚动 p99 1.11–2.35ms、启动 143.9ms；15 张 PrintWindow 截图与 `D:\codex\m9-manual3` 就绪 | 未提交，HEAD `d811b96` | 用户人工检查；授权清理 `build\m93-*`；明确“提交”才提交；不开始 M9.4 |
| 2026-12-06 | M9.3 提交与清理授权 | 用户明确“提交然后删除”；准备仅暂存并提交 82 路径（79 产品/测试 + 3 本步文档），随后核对并清理 `build\m93-*` 临时项，保留 `m9-work93` 与 `m9-manual3` | 本次写入后回填 | 提交并清理后停在 M9.3，不推送或开始 M9.4 |
| 2026-12-06 | M9.3 已提交并清理 | 82 文件本地提交完成；已核对无联接/无进程并删除 `build\m93-*` 共 15 项临时文件/目录；`m9-work93`、`m9-manual3` 与基线快照完整保留 | `2497215` | 停在 M9.3，等用户点名后续步骤（M9.4） |
| 2026-12-06 | M9.4 完成（未提交） | Codex 执行并经协调器修复 `BinEmpty` 危险色；45 产品/测试文件；`check.ps1` 0 (`1302 passed`, 0 warnings)；`build-dev` 0 (`9,511,424 B`, `27 static + 14 delay`, 0 新增导入)；4 视图滚动 p99 `0.746-1.633 ms`；11 主题+强调色带 QL 切换最大 `9.065 ms`；21 张截图核验；`m9-manual4` 就绪；`m9.4-notes.md` 含状态矩阵 `✅/◐` 表 | `2497215`（未提交） | 等用户人工验证与提交/清理 `build\m94-target` 授权；不进入 M9.5 |
| 2026-12-07 | M9.4 / M9.5 用户验收与本地提交 | 用户分别确认两步人工检查通过；105 产品/资源/测试 + task.json 共106路径提交，未推送；人工包、证据、两步 target 保留 | `533e7d6` | 无验收/提交待办；等待用户点名后续步骤 |
| 2026-12-07 | 交接、PR 正式登记与元数据提交 | 更新 Current State，PR-M9-4/5/6 写入 prd.md 正式版后表；将产品提交号回填、验收及本次授权的 task.json 一并提交；仅本次3个指定文件 | 本次文档/元数据提交（以 Git 历史为准） | 不推送、不清理、不开始 M9.6 |
| 2026-12-07 | M9.6 完成（未提交） | 设置窗口外壳 + 控件库 + 侧边栏页 + 入口；check 89 suites/1341 passed/0 failed/15 ignored/0 警告；首开 46.2 ms 最大、再开 3.0、切页 3.08、跨窗口 11.3、退出 85.3 ms 码0、冷启动 Δ−1.1 ms；导入 27+14；PR-M9-7/8/9；manual6 就绪 | 未提交 | 人工检查 M9.6；明确批准后才提交；是否清理 build/m96-target |
| 2026-12-07 | M9.6 人工反馈修正（未提交） | 下拉框列表独立滚动：滚轮滚列表不移高亮，高亮跟随鼠标；clippy 0 警告，controls 24 / settings_window 8 通过；Dev EXE 9,715,200 B，manual6 已更新，冒烟通过 | 未提交 | 继续人工检查 M9.6；明确批准后才提交 |
| 2026-12-07 | M9.6 用户验收与本地提交 | 用户原话“通过了，提交”（主区转达）；仅暂存 38 个本步文件（8 新增 + 26 修改 + notes/task/handoff/prd），排除 thumbs.rs、skills-lock.json、journal/index；未推送，未重复检查 | `22c80ca` | 停在 M9.6，等用户点名后续步骤；是否清理 build/m96-target |
| 2026-12-07 | M9.7 完成（未提交） | 三页 + 复选框模式 + 分组卡片；check 90 suites/1383 passed/0 failed/15 ignored/0 警告；settings_pages 11/11；EXE 9,839,104 B、导入 27+14；首开 ≤123.7、切页 ≤8.8（常规页回切 ≤32.0 → PR-M9-12）、应用 ≤10.96、退出 ≤97.4 ms 码0、冷启动 156.6 vs 181.4 ms；PR-M9-10~13；manual7 就绪 | 未提交 | 人工检查；明确批准后才提交；是否清理 build/m97-target |
| 2026-12-07 | M9.7 用户验收与本地提交 | 用户原话“通过了，提交”（主区转达）；仅暂存 78 个本步文件（9 新增 + 65 修改 + notes/task/handoff/prd），排除 thumbs.rs、skills-lock.json、journal/index；未推送，未重复检查 | `77449c1` | 停在 M9.7，等用户点名后续步骤；是否清理 build/m97-target |
| 2026-12-08 | M9.8 完成（未提交） | 外观页 + 快捷键页；Codex 3 轮；check 1422 passed/0 failed/15 ignored/0 警告；第 3 轮设置集成 32/32；EXE 10,010,624 B、导入 27+14；快捷键页构建 ≤6.0、滑块 ≤2.0、强调色 ≤2.2、主题 ≤28.0、退出 ≤159.4 ms 码0、冷启动 158.3 vs 153.0 ms；无新 PR；manual8 就绪 | 未提交 | 人工检查；明确批准后才提交；是否清理 build/m98-target |
| 2026-12-08 | M9.8 人工检查反馈 | 用户发现设置窗口下拉框被原生 EDIT 盖住（常规页右侧启动、外观页字体）→ 记为 PR-M9-14 写入 prd.md，用户：M9 结束后一起修；无代码改动 | 未提交 | 继续人工检查；明确批准后才提交 |
| 2026-12-08 | M9.8 用户验收与本地提交 | 用户原话“通过了，提交”（主区转达）；仅暂存 52 个本步文件（19 新增 + 29 修改 + notes/task/handoff/prd），排除 thumbs.rs、skills-lock.json、journal/index；未推送，未重复检查 | `e826cba` | 停在 M9.8，等用户点名后续步骤；是否清理 build/m98-target |
| 2026-12-08 | M9.9 完成（未提交） | 高级 / 关于 / 开源许可三页 + clean_exit + 上次异常退出提示 + UI 卡顿看门狗；Codex（personal）3 轮；check 1468 passed / 0 failed / 15 ignored / 0 警告；EXE 10,130,944 B、导入 27+14；首开 ≤54.3、页构建 ≤34.7、回切 ≤14.8、Git ≤89.6（后台）、退出 ≤132.3 ms 码 0、空闲 0.019 %、冷启动比 M9.8 +2.9 ms；PR-M9-15；manual9 就绪；注册表未写 | 未提交 | 人工检查（任务管理器结束进程一项由用户做）；明确说“提交”才提交；是否清理 build/m99-target 与 D:/codex/m9-work99 |
| 2026-12-08 | M9.9 人工反馈修正（未提交） | 4B 强杀日志为空 → Logger 每行直接 write_all（Codex 第 4 轮）；m99 测试 / demo 实例隔离名超 32 字符被忽略 → 缩短并校验（第 4b 轮）；crash_notice 6/6（旁开无隔离 Dev 实例）、oriel-core 全过；EXE 10,130,944 B、导入 27+14；冷启动 −2.6 ms；人工包已更新 | 未提交 | 用户复测 4B；明确说“提交”才提交 |
| 2026-12-08 | M9.9 用户验收与本地提交 | 用户原话“通过了，提交”；仅暂存 215 个本步文件（31 修改 + 180 新增 + notes/task/handoff/prd），排除 thumbs.rs、skills-lock.json、journal/index；未推送，未重复检查 | `ea381ae` | 停在 M9.9，等用户点名后续步骤；是否清理 build/m99-target |
| 2026-12-08 | M9.10 完成（未提交） | 配置备份导出 / 导入 + 旧版导入；Codex 2 轮（personal→Work）+ Claude 第 3 轮（用户指示）；check 1514 passed / 0 failed / 15 ignored / 0 警告；EXE 10,225,152 B、导入 27+14；导出 ≤17.7、1.1 MB 导入 ≤25.7、UI ≤0.005、广播应用 ≤8.8 ms、冷启动 +0.8 ms；PR-M9-16；manual10 就绪；注册表未写 | 未提交 | 人工检查（真实点击导出 / 导入由用户做）；明确说“提交”才提交；是否清理 build/m910-target 与 D:/codex/m9-work910 |
| 2026-12-08 | M9.10 用户验收与本地提交 | 用户原话“通过了，提交”；仅暂存 34 个本步文件（18 修改 + 12 新增 + notes/task/handoff/prd），排除 thumbs.rs、skills-lock.json、journal/index；未推送，未重复检查 | `a3fda56` | 停在 M9.10，等用户点名后续步骤；是否清理 build/m910-target 与 D:/codex/m9-work910 |
| 2026-12-09 | M9.11 完成（未提交） | 引导页；Codex 2 轮（personal，额度用完）+ Claude 第 3 轮（用户指示）；check 1551 passed / 0 failed / 15 ignored / 0 警告（首跑被真实点击干扰，重跑全绿）；EXE 10,381,824 B、导入 27+14；首开 243–281、重开 44–59、帧 ≤4.4 ms；冷启动 vs M9.10 +0.6 ms、全新 vs 已完成 −0.6 ms；manual11 就绪；注册表未写 | 未提交 | 人工检查；明确说“提交”才提交；是否清理 build/m911-target 与 D:/codex/m9-work911 |
| 2026-12-09 | M9.11 用户验收与本地提交 | 用户原话“通过了，提交”；人工包改为默认复用固定 profile（产品未改）；仅暂存 51 个本步路径（40 修改 + 8 新增 + notes/task/handoff），排除 thumbs.rs、skills-lock.json、journal/index；未推送，未重复检查 | 见 task.json | 停在 M9.11，等用户点名后续步骤；是否清理 build/m911-target 与 D:/codex/m9-work911 |
| 2026-12-09 | M9.12 进行中，用户叫停（未提交） | Codex 第 1、2 轮完成并审查通过（历史下拉、折叠规则、复制路径、地址栏命令、子目录 worker、面包屑下拉、地址栏建议）；第 3 轮分组写到一半，personal 与 Work 先后额度用完；用户“暂停”，后台任务已停 | 未提交 | 等用户指示；恢复时同一 Codex 线程续第 3 轮 |
| 2026-12-09 | M9.12 完成（未提交） | 导航补全 7 项；Codex 2 轮 + 第 3 轮大部分（personal / Work 额度用完）+ Claude 收尾（用户“你自己做，继续”）；check 1580 passed / 0 failed / 15 ignored / 0 警告（第 6 次；前 5 次见 notes）；EXE 10,519,040 B、导入 27+14；弹层 ≤17.2 ms；25k 分组导航 +8–10 ms；冷启动 +4.7 ms；manual12 就绪 | 未提交 | 等用户人工检查；“提交”后逐个暂存本步文件 |
| 2026-12-09 | M9.12 用户人工检查反馈 | 用户：“zip我不能展开，列表视图我没找到分组。其他都ok了”。两项复现均非 bug（ZIP 单击 / 双击可进入，分组入口在列表视图的排序下拉与空白右键，真实菜单路径 group_set 11 / 5 组）；更新人工步骤；新增 PR-M9-17（既有：Miller 打开 ZIP 后左列图标消失）；产品代码未改 | 未提交 | 等用户复核这两项后说“提交” |
| 2026-12-09 | M9.12 用户验收与本地提交 | 用户原话“通过了，提交”；仅暂存 65 个本步路径（51 修改 + 10 新增 + notes/task/handoff/prd），排除 thumbs.rs、skills-lock.json、journal/index；未推送，未重复检查 | 见 task.json | 停在 M9.12，等用户点名后续步骤；是否清理 build/m912-* 与 D:/codex/m9-work912 |

M9.1历史收尾：target已删除、用户验收通过并完成31文件本地提交5a9b679；提交后task/handoff回填和Session82当时留在工作区，未额外提交。M9.2 target已于2026-12-06另获明确授权后删除，实际结果见本步清理记录。

Trellis 实际记录：`add_session.py --commit - --no-commit` exit0，Session **83** 已追加到 `journal-2.md` 并更新 `index.md`；未自动提交，混合工作日志仍不暂存。

2026-12-06 人工验收 Trellis 记录：Session **84**，`add_session.py --commit - --no-commit` exit0；仍未暂存/提交。

2026-12-08 M9.9 Trellis 记录：Session **94**，`add_session.py --commit - --no-commit` exit0；未暂存 / 提交，journal / index 仍不暂存。

2026-12-06 提交后记录：实际提交 `71a9d1a`，Trellis Session **85** 使用 `--commit 71a9d1a --no-commit` exit0；task/handoff提交号回填与session未另行提交。


2026-12-09 M9.12 Trellis 记录：Session **98**，`add_session.py --commit - --no-commit` exit0；未暂存 / 提交，journal / index 仍不暂存。

2026-12-10 M9.13 阻塞：check.ps1 5 遍未过——第 1、2 遍 watchdog 偶发（PR-M9-18，既有）；第 3 遍非惯例环境（我的失误）；第 4、5 遍 run-check.cmd 重新链接被 3 个挂起的 PdfHost 孤儿锁住（launch.rs 挂起 → 加入作业 → 恢复的窗口，M6.6 起，底层问题）。按主区指示停下汇报；证据 D:/codex/m9-work913/。未暂存 / 提交。

2026-12-10 M9.13 完成，等人工检查：PdfHost / 缩略图宿主孤儿按用户“先修好再跑测试”修复（JOB_LIST），check 第 8 遍全绿（1593 passed / 0 failed / 15 ignored / 0 警告），build-dev 10,535,424 B，导入 27+14，动画帧 p99 ≤ 2.12 ms，冷启动对 M9.12 −3.2 ms；新增 PR-M9-18/19/20。未暂存 / 提交。

2026-12-10 M9.13 Trellis 记录：Session **99**，`add_session.py --commit - --no-commit` exit0；未暂存 / 提交，journal / index 仍不暂存。

2026-12-10 M9.13 人工检查反馈轮：侧栏 PanelKey 加淡入指纹（悬停要移出才显示）、主页 Hover 改为每卡片阴影交叉淡入；fmt / clippy 0 / oriel-ui lib 550 passed / animations 2/2；build-dev 10,543,616 B，导入 27+14（ADVAPI32 大小写重复不计）；人工包 app 已换（EXE SHA256 6C8505C9…9047）。滚动卡顿只调查未改，等用户决定。未暂存 / 提交。

2026-12-10 M9.13 反馈轮·滚动：用户“两项都改”（出帧按显示器刷新 + 触控板增量直接应用），做到一半用户说“先暂停，等 codex 好了给他修”。已写未编译：oriel-render VBlank、oriel-ui window/frame_pump.rs（新，占用 WM_APP+96）、window.rs / platform.rs / anim_clock.rs 接线、views/scroll.rs Axis::wheel + 4 个视图调用点。接手说明见 `m9.13-scroll-handoff.md`。未暂存 / 提交。

2026-12-10 M9.13 反馈轮·滚动：非代码部分完成——Codex 任务书 `m9.13-scroll-codex-brief.md`（规则、现状、待做、验收），prd id 表登记 WM_APP+96，notes 第十一节、人工检查步骤第 12 节已更新。等 Codex 可用后按任务书派发（work → personal 账号，gpt-6.1-sol，非 fast）。性能实测和人工包更新留给 Claude 在正常桌面完成。未暂存 / 提交。

2026-12-10 M9.13 反馈轮·滚动：Codex（Work 账号）已补完代码，报告见 `build/m913-scroll-codex-notes.md`：fmt/clippy 0、oriel-render 25、oriel-ui lib 557、视图集成 30、animations 3（+1 ignored）通过；它沙箱里的 check.ps1 因注册表 / 托盘 / 共享权限失败（环境问题）。Claude 在正常桌面重跑 run-check（第 9 遍）时用户说“暂停全部”，已中止，无残留进程。待做：正常桌面 run-check、perf A（脚本已加帧间隔统计）、build-dev、人工包、notes。未暂存 / 提交。

2026-12-10 M9.13 反馈轮·滚动：正常桌面 run-check 第 9 遍在第 15 段停于 settings_window::gallery_controls_are_keyboard_driven_and_never_write_settings（“tooltip focus delay never fired”，设置窗口自己的 timer 35，与 frame pump 无关）；单独重跑 3/3、整文件 3/3 通过 → 偶发，待记 PR-M9-21。第 10 遍开跑后用户说“先暂停全部”，已中止，无残留进程。证据 D:/codex/m9-work913/check-run9-scroll.log。待做不变。未暂存 / 提交。

2026-12-10 M9.13 反馈轮·滚动完成：Codex 补完代码（frame pump 按 vblank 出帧 + 触控板增量直接应用）；正常桌面 run-check 第 11 遍全绿 1605/0/16、0 警告（第 9、10 遍为偶发 PR-M9-21）；build-dev 10,548,736 B，导入 27+14；perf A 帧间隔 p50 4.41 ms（之前约 15 ms），空闲 0 tick；人工包已换（D2D52A81…2620）。等用户人工检查。未暂存 / 提交。

2026-12-10 M9.13 反馈轮 2（滚轮连续转动走走停停，用户视频）：Codex（Work）把整格滚轮改成速度连续的 Hermite 曲线、时长自适应（scroll.rs，新增 9 项测试）；run-check 第 12 遍全绿 1614/0/16；build-dev 10,550,272 B，导入 27+14；perf A 帧间隔 p50 4.45 ms；人工包 1694BA68…E617。等用户人工检查。未暂存 / 提交。

2026-12-10 M9.13 反馈轮 3（开头顿一下）：用户滚轮记录证明输入均匀（12–15 ms），根因是主循环同步 paint + posted 帧消息让输入饥饿；Codex（Work）改主循环为 帧 → 排空输入 → 一条计时器 → 绘制（startup.rs + 新 startup/scheduling.rs，7 项测试）。run-check 第 13 遍全绿 1621/0/16；build-dev 10,550,272 B，导入 27+14；perf A 复测正常（第一次有负载噪声）；人工包 48D026AC…E817。等用户人工检查。未暂存 / 提交。

2026-12-10 M9.13 用户结论：滚动“好一些先这样吧，暂时定位稳定版后修改”→ 剩余差距记 PR-M9-22（prd 正式版后列表）。M9.13 反馈轮结束；等用户说“提交”。未暂存 / 提交。

2026-12-11 M9.14 UIA（一）完成（未提交）：底层停点（windows-rs 0.58 对象强制 agile）→ 用户选方案 A（显式转界面线程）；Codex（Work）4 轮；UIA 客户端测试四视图通过；run-check 第 5 遍全绿 1645/0/17；build-dev 10,690,560 B，导入 27+15；导航 / 滚动对 M9.13 无变化，冷启动 −9.5 ms；带客户端 WS ≤ +4.1 MB、焦点 p95 ≤ 19.6 ms、退出 ≤ 131 ms；PR-M9-23 / 24 登记。人工包 D:/codex/m9-manual14。等用户人工检查。

2026-12-11 M9.14 用户验收与本地提交：用户原话“通过了，提交”；仅按路径暂存 38 个本步文件（15 新增 + 23 修改，含 notes/task/handoff/prd），排除 thumbs.rs、skills-lock.json、journal/index；提交 `a7e63ba`，未推送，未重复检查。停在 M9.14。

2026-12-11 M9.15 暂停（用户“先暂停吧”）：Codex 第 1/1b/2/3 轮完成（主窗口其余界面、F6 区域循环、设置 / 引导 / Quick Look / 日志窗口 root、高对比夹具、冒烟层与树导出）；桌面 uia 测试通过，uia_smoke / uia_tree 有测试工具问题，第 3b 轮被取消（可能留半成品测试改动）；高对比首轮截图发现禁用态 / ButtonText 问题，第 4 轮任务书已写未派。未暂存 / 提交，无残留进程。
2026-12-11 M9.15 完成（未提交）：Codex Work 第 3b（续）、4、4b–4g 轮；桌面 uia_tree 19/19、uia、uia_smoke 通过；check 第 1 遍真失败（未使用键，已修）、第 2 遍偶发 PR-M9-25，补跑 --no-fail-fast 全绿 1687 passed / 0 failed / 19 ignored / 0 警告；build-dev 11,028,992 B、导入 27+15；导航 / 滚动对 M9.14 不变、冷启动 +7.9 ms、带客户端关闭 → 退出 107 ms；高对比复拍完成；notes m9.15-notes.md；人工包 D:/codex/m9-manual15/demo.cmd。等用户人工检查，未暂存 / 提交。
2026-12-12 M9.15 用户验收与本地提交：用户原话“都通过了，提交”；仅按路径暂存 M9.15 文件（排除 thumbs.rs、skills-lock.json、journal/index，以及正在进行的 M9.16 文件：8 个语言文件、catalogue.rs、glossary.md）；未推送。
2026-12-12 M9.15 提交号回填：`11987db`（父 `a7e63ba`），117 个文件，未推送。
2026-12-12 M9.16 完成（未提交）：Codex Work 第 1/2/3/3b/3c/3d 轮；10 种语言 1146/1146、门禁全绿；check 第 1 遍真回归（3b 修）、第 2 遍偶发 PR-M9-26，--no-fail-fast 补跑 1698/2（PR-M9-20 + 语言泄漏，3d 修后定向全绿）；build-dev +533,504 B；切换最慢 35.6 ms；人工包 m9-manual16；等用户检查。
2026-12-12 M9.16 第 4 轮（用户决定“改成本名”）：简中 9 个语言名改为本名，命令面板补中文别名 + 测试，术语表去掉简中例外；Codex Work；catalogue 12/0、palette 8/0、localisation 4/0、fmt/clippy 0 警告；build-dev exit0（exe 大小不变），人工包 app 已更新（SHA256 dfeea793…）。仍未提交。
2026-12-12 M9.16 用户人工验收：用户原话“验证通过了”。尚未提交，等待用户说“提交”。
2026-12-12 M9.16 提交：用户原话“提交”；按路径暂存 40 个文件（排除 thumbs.rs、skills-lock.json、journal/index、build/），本地提交 `1f07311`（父 `11987db`），未推送。

2026-12-13 M9.17 检查点（Codex）　check1 exit 0，check2 看门狗 2 次而预期 1 次，定向 3/3，check3 通过该项后因复制路径被拒退出。私有注册表也被拒。两版 build-dev 及 imports 通过，证据 D:/codex/m9-acc/logs。继续隔离测量，未改产品、未提交。

2026-12-13 M9.17 交接（Codex）　两轮配对、三轮双窗、UIA 和 ZIP 补测已留证。§11/12 共 56 完成、14 部分、3 不适用。PR-M9-28…32 见 D:/codex/m9-acc/prd-addendum.md。未取得连续两次全绿，真实讲述人和系统开关等待测。人工包 D:/codex/m9-manual917，文档仅备于 D:/codex/m9close-staging。未删文件，未改产品，未提交。会话仅记录在验收目录的独立 Trellis 副本。

2026-12-14 M9.17 普通桌面复测（Claude）　rerun.cmd：check4 看门狗偶发（PR-M9-18，串行），check5/6 全绿。M8 方法冷启动配对 6×10：203.2 → 218.3 ms，键盘 316.6 → 348.7，WS +2.37 MiB（后台 CPU 31–39%）。cross.py 两轮。PR-M9-31/32 撤销。未改产品，未提交，未清理。

2026-12-14 M9.17 用户决定　“接受，记入待修”：启动相对变慢、有附属窗口时退出超 200、多窗主题更新超 100 记为 PR-M9-33/34/35（prd-addendum.md），正式版后修。

2026-12-14 M9.17 人工验收　用户“人工清单我做完了，都通过”（D:/codex/m9-manual917，6 项）。等用户决定 staging、清理、提交。

2026-12-14 M9.18 性能修复　28/29/34/35 达标，33 部分修复（exe 体积）；退出改为落盘后 TerminateProcess、附属窗口隐藏不销毁；MinimizeToTray 默认开；完整 check 全绿；未提交，等用户人工检查与 staging。

2026-12-14 M9.18 人工验收　用户“人工检查做完了，都通过”（D:/codex/m9-manual918，8 项）。等用户决定 staging、清理、提交。

2026-12-14 M9.18 docs 安装　用户运行 install-m918.ps1 成功（development-plan.md、spec/01、spec/11）；第二次运行因哈希已变在核对处停止，未改文件。等用户决定清理、提交。

2026-12-14 M9 主区收尾　用户“提交”。PR-M9-28…35 并入 prd.md，验收文件复制进任务目录，task.json → completed，M9.17 + M9.18 本地提交（未推送）。M9 完成，M10 可以开工。
