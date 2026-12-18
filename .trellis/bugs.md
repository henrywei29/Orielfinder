# OrielFolder 正式版后 bug 登记表

起点：2.0.0 发布提交 `0ddd87f`（`rewrite/v2`）。**这是所有 agent（Claude Code、Codex、Antigravity / agy）共用的唯一
bug 登记表**，`AGENTS.md` 里有指向。用户在「Bug 区」会话里报 bug，由那个会话照原话记录；修复由任何 agent 按用户安排来做。

## 所有 agent 必读：怎么用这张表

1. **开工先读**：每个会话开始时读本文件的「变更记录」和「汇总」，就知道别的 agent 最近改了什么、哪些 bug 正在修。
2. **登记新 bug**：在「汇总」末尾加一行，编号接着最大的号往下排（BUG-0xx），在「明细」末尾加一节（现象、复现、期望、影响、
   严重、来源、状态），并在「变更记录」最上面加一行。
3. **开始修某条**：先看它的状态。已经是"修复中"的不要碰（别的 agent 在修），先问用户。不是的话，把状态改成
   `修复中（agent 名 / 会话，日期）`，并在「变更记录」加一行——这一行就是"我占用了这条"的标记。
4. **修好后**，由修复的 Agent 在原条目补齐[修复记忆](#修复记忆)，汇总和明细同步改为 `待验收（提交号或未提交）`，
   并在「变更记录」加一行。用户确认后改为 `已修`，有提交号时补上。放弃或修不了就改回 `待修`，写明原因。
5. **只改自己负责的那几行**：不删别人的记录，不重新编号。「变更记录」只往最上面加，旧的不改。
6. 修复照 `AGENTS.md` 的规则来：同一时间只能有一个写入者；只做 Dev 版；没有用户明确批准不提交、不 push；每次只测本次改动相关的内容；
   测试文件可按用途放在 OrielFolder 创建的各项目目录或 `D:\codex\bug-xxx\`。本机绝不触发显卡重置（TDR）。

## 修复记忆

每次修复后，在对应 BUG 的明细里填写以下内容。复用已有的修复说明，保留原始报告和历次修复记录。

- **原因**：什么条件触发了问题，为什么会出现这个现象。推测要标明，尚未确认就写「待确认」。
- **修复说明**：日期、修复者、改了哪些文件、如何解决、验证结果、未验证项和用户复测步骤。
- **GitHub 更新说明（草稿）**：用一两句话向用户说明「在什么情况下遇到什么问题、为什么、现在如何处理」。不复制内部路径、日志或个人信息。
- **已发布**：仅在核实 GitHub Release 正文已包含本条后补上版本号和链接，并在变更记录中注明。

准备版本介绍时，按[发布流程第 7 节](spec/project/release-process.md)核对本版实际包含的修复。草稿本身不代表已验收或已发布。

## 字段说明

- **严重程度**：S1 崩溃 / 数据丢失 > S2 功能错 > S3 体验（含性能、外观）> S4 测试（只影响自动测试，不影响用户）。
- **状态**：待修 / 修复中（谁，日期）/ 待验收（提交号）/ 已修（提交号）/ 不修（附原因）。
- **来源**：用户报告（附日期与原话），或里程碑 prd 的原编号 PR-Mx-y（证据和测量数据在对应 prd 与 notes 里，修前先读原文）。
- 明细里的文件位置是登记时只读定位或从原 prd 抄来的，只是推测，修前先核对当前代码。

## 变更记录（最新在上；每次登记、占用、修好都加一行）

| 日期 | 谁 | BUG | 变更 |
|---|---|---|---|
| 2026-12-19 | Codex（验收提交） | BUG-052 | 用户确认“052过了”，标记已修（`c682b94`）。本地提交修复与回归测试，未推送。 |
| 2026-12-18 | Codex + Codex Work | BUG-052 | 待验收（未提交）。旧代码复现同一崩溃，Work 修复后 81 项测试通过，隔离 Dev 开启 UI Automation 实测从长列表进入 4 项及空目录均正常。 |
| 2026-12-18 | Codex（S1 修复） | BUG-052 | 占用，先复现滚动后切换短目录时的可见范围查询，再验证刷新前后及空目录。 |
| 2026-12-18 | Codex（崩溃分析） | BUG-052 | 新增 S1，待修。2.0.1 两份转储和主日志确认详细信息视图在切换到短列表时计算可见范围崩溃。 |
| 2026-12-18 | Claude（2.0.1 发布会话） | BUG-001、002、044..050 | 已发布 2.0.1（[v2.0.1](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.1)，提交 `c6fc774`，tag `v2.0.1`）。核对 Release 正文后，在各条明细补上「已发布」：001、002、045、047、048 列在「问题修复」，044、046（部分修复）、049、050 列在「改进（待你确认）」，验收状态不变。 |
| 2026-12-18 | Claude（2.0.1 发布会话） | BUG-044..050 | 用户授权发布 2.0.1，按任务分组提交到 `rewrite/v2`：BUG-048 `181133f`、BUG-047 `5c2647e`、BUG-044/045/046 + 大小列转圈 `18a05ff`、紧凑对话框 + BUG-049/050 `582c344`。状态改填提交号，验收结论不变；修正「字段说明」里误写入的状态示例。 |
| 2026-12-18 | Codex | BUG-050 | 修复完成，待验收（未提交）。选择器 18/18 通过，含标题栏悬停清除、双色状态及捕获丢失。 |
| 2026-12-18 | Codex | BUG-050 | 登记并占用，紧凑框「当前文件夹」空闲底色及移出后悬停残留。 |
| 2026-12-18 | Codex | BUG-049 | 修复完成，待验收（未提交）。独立进程配置替换、隐藏窗口主题与图标绘制等 16 项选择器测试通过。 |
| 2026-12-18 | Codex | BUG-049 | 登记并占用，紧凑文件对话框未跟随外观、浏览和边栏设置，含独立启动场景。 |
| 2026-12-17 | Codex | BUG-003 | 已关闭（不修）。Listary 7.1.0.51（Rust 重写版）实测与[官方 7.1 更新说明](https://www.listary.com/v7)确认，Listary 7.1+ 不再加载外部 `FileAppPlugins` DLL。实机的 `FileAppPlugins\` 是 2025-08 的 Listary 6 升级残留。按用户方案二撤回插件、设置「插件」页、构建集成和安装器提示，保留原有 IPC。后续由自研下载/保存对话框替代。 |
| 2026-12-17 | Codex | BUG-003 | 按用户决定接手方案二，撤回未提交的插件集成，保留原有 IPC 和其他任务改动。 |
| 2026-12-17 | Antigravity + Codex | BUG-003 | 第 2 轮完成并产出 Dev 包。兼容 Listary 6/7+（API v1），十语插件页改用单行说明及「打开完整教程」按钮，后台生成并弹出独立 HTML 教程。六项定向检查（18 项测试）与 `build-dev.ps1`（`OrielFolderDev.exe` 11,283,968 字节 + `plugins\listary\`）全部通过，待验收（未提交）。 |
| 2026-12-17 | Codex | BUG-003 | 第 2 轮开始，接续现有兼容性和 HTML 生成改动，处理十语文案、设置页独立教程入口与后台打开。 |
| 2026-12-17 | Antigravity | BUG-003 | 完成 Listary 6 双身份插件工程、安全安装器与独立「设置 → 插件」页及 Inno Setup 集成（Dev-only 交付，未编正式版安装包）：① 新建 `plugins/listary/Listary.FileAppPlugin.OrielFolder/` 与 `tools/build-listary-plugin.ps1`，支持 Dev (`OrielFolderDev`) / Release (`OrielFolder`) 离线构建并接入 `build-dev.ps1`/`build-installer.ps1`/`build-release.ps1`；② 新增 `oriel-shell::listary_plugin`（Listary 6 检测、所有权与重解析点校验、直接/UAC 安装、安全卸载与 `--install-listary-plugin`/`--uninstall-listary-plugin` 早期 CLI 辅助）；③ 新增独立设置页 `Page::Plugins`（10 语完整、命令面板入口、后台检测状态、一键安装/更新/打开插件目录/复制路径与完整手动教程）；④ `OrielFolder.iss` 新增 10 语 Listary 6 检测、安装询问勾选页、自动写入/按需 UAC 提权、重启启用教程提示及安全卸载清理。验证：插件 Dev/Release 构建 0 警告、`catalogue` 13、`listary_plugin` 3、`controls` 32、`command` 13、`plugins_page` 1、Clippy 0 警告、`--features release` 与 `build-dev.ps1`（`OrielFolderDev.exe` 11,272,704 字节 + `plugins\listary\`）全绿，标为待验收（未提交）。 |
| 2026-12-17 | Antigravity | BUG-003 | 占用开始修复（任务 `12-17-bug-003-listary-plugin`，因 Codex Work 额度耗尽由 Antigravity 直接实施；Dev-only 交付，不编正式版安装包）：用户确认新增独立「设置 → 插件」页、制作支持正式版/Dev 身份的 Listary 6 插件、完善安装器检测/弹窗询问/自动写入与手动教程、以及设置页插件检测/一键安装/手动安装教程。 |
| 2026-12-17 | Antigravity | BUG-048 | 用户实机复测确认“内存好很多了，算通过吧”，状态改为 `已修（未提交）`（待统一授权提交）。 |
| 2026-12-17 | Antigravity | BUG-048 | 第 2 轮完成（Antigravity 直接实施）：① 启动仅做 ORIX 头部轻量校验（<8 KiB）并信任已有完好索引，非管理员 USN 不可用时不再丢弃索引重扫全盘或重写 181 MB 索引文件；② 按需加载 + 120 秒闲置落盘后释放内存快照（平时 0 MB 索引常驻，休眠期仅监听并记录变动目录路径，退前轻量写入 `name-index.dirty`，搜索排除目录/非索引根不唤醒加载，休眠期溢出延迟至搜索/重建）；③ 256 KiB 流式解码（兼容 ORIX v1/v2）与紧凑内存布局（连续 `StringPool`、无常驻 `intern` 表、排序 `(parent, hash32, entry)` 目录表替代 `HashMap<PathBuf, u32>`、排序 `Vec<(FileId, u32)>` 与按需反推 `path_of`）；顺带修复 USN 与监听大小写路径重复导致 `refresh` 退出的隐患。验证：`cargo fmt --check`、`oriel-fs index` 23 passed（含 4 项新增用例）、`folder_size` 1 passed、`oriel-ui window::search` 10 passed + `window::index` 1 passed、Clippy 0 警告、`--features release` 检查、`build-dev.ps1`（`OrielFolderDev.exe` 11,221,504 字节）全绿，标为待验收（未提交）。 |
| 2026-12-17 | Antigravity | BUG-048 | 第 2 轮启动修复（因 Codex Work 工作区额度已耗尽，按规则由 Antigravity 直接实施；Dev-only）：用户复测反馈静默期磁盘写入已降为 0，但常驻内存仍 523.3 MB 且刚启动时磁盘读写高；已核实 `%LOCALAPPDATA%\OrielFolderDev\name-index.bin` 达 181 MB 且非管理员 USN 失败触发每次启动全盘重扫+重写。本轮实施：启动信任已有索引不再因无 USN 全扫、ORIX v2 头部快速校验 + 按需加载与闲置释放（平时 0 MB 索引常驻 + 旁路脏目录清单）、流式解码与紧凑内存布局（连续字符串池、无常驻 intern 表、紧凑目录树与有序 FileId 表）。 |
| 2026-12-17 | Antigravity | BUG-045、BUG-044、BUG-046 | 用户实机复测确认“045过了”，BUG-045 状态改为 `已修（未提交）`；BUG-044 / BUG-046 待正式版更新后复测，维持 `待验收（未提交）`。 |
| 2026-12-17 | Antigravity + Codex Work | BUG-048 | Codex Work 完成全套 6 项修复与回归测试（最后验证步触发工作区额度耗尽，由 Antigravity 接手完成 Diff 审查、全套 7 项定向验证与 Dev 构建）：60 秒落盘冷却、无变更预检与未改动普通文件行复用、有界去重待处理状态与自写/诊断排除加固、256 KiB 流式 ORIX v1 写盘、释放已完成搜索快照、文件夹大小缓存 8192 上限淘汰；验证与 `build-dev.ps1`（`OrielFolderDev.exe` 11,190,784 字节）全绿，标为待验收（未提交）。 |
| 2026-12-17 | Antigravity + Codex Work | BUG-048 | 占用开始修复（任务 `12-17-bug-048-index-memory-disk-write`，Dev-only，Codex Work 实施）。用户批准全套 6 项修复（60 秒落盘冷却、未改动文件行复用与无变更预检、有界去重待处理队列、流式 ORIX v1 写入、释放已完成搜索快照、文件夹大小缓存上限）。 |
| 2026-12-17 | Antigravity | BUG-047 | 用户实机复测确认“手感好多了，标记通过”，状态改为 `已修（未提交）`（待统一授权提交）。 |
| 2026-12-17 | Antigravity + Codex Work | BUG-047 | 第 2 轮完成：设置窗口直接复用主界面 `views::scroll::Axis`（速度连续 Hermite 曲线 + 精准触控板零延迟位移）、`frame_pump`（显示器 vblank 驱动，含退出/销毁 `forget` 清理与 `SetTimer` 兜底）及 `startup::finish_turn` 帧前排空输入；678 项 `oriel-ui` 单测、Clippy 0 警告、`--features release` 检查与 `build-dev.ps1` Dev 构建（11,170,304 字节）全绿，标为待验收（未提交）。 |
| 2026-12-17 | Antigravity + Codex Work | BUG-047 | 用户复测反馈“顺蛮多了”，并批准第 2 轮升级：直接复用主界面的 `frame_pump`（显示器 vblank 驱动）+ `views::scroll::Axis`（速度连续 Hermite 曲线与精准触控板支持）接入设置窗口。 |
| 2026-12-17 | Antigravity + Codex Work | BUG-047 | Codex Work 完成全套 Stage 1–5 实施（滚轮去空画与系统减弱动画、原生 EDIT 单次批量定位且视口外 0 移动、设置窗口消息循环合并滚轮与防 `WM_TIMER` 饥饿 + 直接绘制 `ValidateRect` + 恢复失败防循环、基于真实 `dt` 的滚动动画、11 张主题卡逐卡裁剪与按需解析 accent）；672 项 `oriel-ui` 单测、Clippy 0 警告、`--features release` 检查与 `build-dev.ps1` Dev 构建全部通过，标为待验收（未提交）。 |
| 2026-12-17 | Antigravity + Codex Work | BUG-047 | 占用开始修复（任务 `12-17-bug-047-settings-scroll-freeze`，Dev-only，Codex Work 实施）。用户补充：正式版 2.0.0 与 Dev 版均在滚轮上下滚动设置页时严重掉帧卡顿，外观页卡死；已批准全套 Stage 1–5（含设置窗口消息循环合并滚轮、`ValidateRect` 直接绘制验证与时间驱动滚动）。 |
| 2026-12-17 | Codex | BUG-048 | 新增，待修。OrielFolder 运行一段时间后内存占用极高，且频繁写入磁盘 |
| 2026-12-17 | Codex | BUG-047 | 新增，待修。设置界面翻页帧率很低、严重卡顿，「外观」页面卡死 |
| 2026-12-17 | Antigravity + Codex Work | BUG-044、BUG-045、BUG-046 | Codex Work 完成三项实施与审查修补，定向测试（含沙箱外私有注册表 9 项与 autostart 2 项）、Clippy、`--features release` 检查及 `build-dev.ps1` Dev 构建全部通过。BUG-044/045 标为待验收（未提交）；BUG-046 已补齐 UTF-8 切片修复、Explorer 风格 `/select,` 参数、5 项 HKCU 关联（含 `Folder\shell\explore` 与 Win+E）及所有权保护/R2 卸载同步，标为待验收（部分修复，未提交；若微信硬编码 Explorer 或走不可拦截的 `SHOpenFolderAndSelectItems` 仍属系统边界）。 |
| 2026-12-17 | Antigravity + Codex Work | BUG-044、BUG-045、BUG-046 | 占用开始修复（任务 `12-17-bug-044-045-046`，Dev-only，Codex Work 实施）。用户补充：BUG-045 任何目录均不跟手（Dev/正式版均有），批准全套修复含 `ValidateRect`；BUG-046 微信点「在文件夹中显示」实际弹出 Windows 资源管理器。 |
| 2026-12-17 | Codex | BUG-001、BUG-002 | 用户确认验收，已在 rewrite/v2 分别提交 `e3b9dd0`、`fa3fd1f`。提交前复跑 74 项定向测试全部通过。Windows N 缺库实机未测，未推送、未发布。 |
| 2026-12-17 | Codex / Work CLI | BUG-002 | 补上写入冲突重试和写入者互斥，延长读取冲突时的等待。最终 6,000 次保存、201,155 次读取均成功，待验收（未提交）。 |
| 2026-12-17 | Codex / Work CLI | BUG-002 | 重新打开写入侧问题，排查并发压测中两次保存失败。保留已通过复测的读取保护。 |
| 2026-12-17 | Codex | BUG-001、BUG-002 | 新增共享修复记忆规则，依据已有修复说明补写原因和 GitHub 更新说明草稿。两项仍待验收，未发布。 |
| 2026-12-17 | Codex / Work CLI | BUG-001、BUG-002 | 补记独立修复会话结果。两项均待验收（未提交），62 项定向测试通过。Windows N 缺库实机验收仍待完成。 |
| 2026-12-17 | Codex | BUG-046 | 新增，待修。已设为默认文件管理器，微信「在文件夹中显示」仍无法打开 OrielFolder |
| 2026-12-16 | Claude（Bug 区） | — | 登记表从 `tasks/12-16-post-release-bugs/bugs.md` 移到 `.trellis/bugs.md`，供所有 agent 共用；`AGENTS.md` 加了指向 |
| 2026-12-16 | Claude（Bug 区） | BUG-045 | 登记：详细信息列头切换升降序卡顿、快速第二次点击不变 |
| 2026-12-16 | Claude（Bug 区） | BUG-044 | 登记：正式版"开机启动"说明写着 OrielFolder Dev |
| 2026-12-16 | Claude（Bug 区） | BUG-001..043 | 首次导入各里程碑未修的正式版后 bug（PR-Mx-y） |

## 导入说明

- 2026-12-16 首次导入：M6 的 PR-1..45 已全部在 `11-26-m6-post-release-bugs` 修完（`4779175` 等），没有导入；M7 的 PR-M7-1/2/3 和 M8 的 PR-M8-8/9/11/15、M9 的 PR-M9-4/12/14/15/18 已在 M10.0（`55f4bb6`、`eaf7434`）修完；PR-M7-4..8 在 M7.10 关闭；PR-M9-28/29/34/35 在 M9.18 修完，PR-M9-31/32 撤销。以上都没有导入。

## 汇总

| 编号 | 标题 | 严重 | 来源 | 状态 |
|---|---|---|---|---|
| BUG-001 | Windows N 版预览音视频疑似整个程序崩溃 | S1 | PR-M10-5 | 已修（e3b9dd0） |
| BUG-002 | 保存设置的瞬间启动另一实例，可能读到"无设置"并覆盖 | S1（已复现误读） | PR-M9-19 ② | 已修（fa3fd1f） |
| BUG-003 | 正式版不支持 Listary | S2 | PR-M10-8 | 已关闭（不修） |
| BUG-004 | 从 Outlook 复制附件 / 邮件后粘贴不能用 | S2 | PR-M10-6 | 待修 |
| BUG-005 | Miller 视图单击 ZIP 后左边一列图标全部消失 | S2 | PR-M9-17 | 待修 |
| BUG-006 | 工具页索引列表按行号移除，刷新同时点移除可能删错项 | S2 | PR-M9-10 | 待修 |
| BUG-007 | 工具页"添加文件夹…"失败时看不到错误提示 | S2 | PR-M9-11 | 待修 |
| BUG-008 | 部分图标名与实际字形不符（CSV 显示成列车，分栏显示成吃豆人） | S2 | PR-M9-6 | 待修 |
| BUG-009 | 切换语言后已打开的远程属性 / 网络浏览对话框残留旧语言 | S2 | PR-M9-3 | 待修 |
| BUG-010 | 波兰语数量词复数形式错误 | S2 | PR-M9-27 | 待修 |
| BUG-011 | 界面线程上的 `is_dir()` 可能碰到 UNC 路径而卡住界面 | S2 | PR-M8-1 | 待修 |
| BUG-012 | 窗口移到另一块显卡的屏幕时界面卡 0.1–0.9 s | S3 | PR-M10-1 | 待修 |
| BUG-013 | 手机 HEIC 照片冷缓存时首屏缩略图很慢 | S3 | PR-M10-2 | 待修 |
| BUG-014 | 低配（4 小核近似）多项性能超预算 | S3 | PR-M10-3 | 待修（先在真实低配机复测） |
| BUG-015 | 键盘就绪与 Shell 右键菜单热启动略超预算 | S3 | PR-M10-4 | 待修（先复测） |
| BUG-016 | 设置 → 开源许可页首次进入变慢 | S3 | PR-M10-7 | 待修（观察） |
| BUG-017 | 5000 项文件夹暖导航 p95 超 16 ms | S3 | PR-M8-14 | 待修 |
| BUG-018 | 滚轮 / 触控板滚动顺滑度仍不如 RustyFiles | S3 | PR-M9-22 | 待修 |
| BUG-019 | 冷启动比 M8 慢约 15 ms（exe 变大，杀毒扫描） | S3 | PR-M9-33 | 待修（部分已修） |
| BUG-020 | 首次运行 + 自动引导时 List 滚动 p99 略超 | S3 | PR-M9-30 | 待修（观察，先复测） |
| BUG-021 | 连接服务器对话框首次打开卡界面约 0.2 s | S3 | PR-M8-6 | 待修 |
| BUG-022 | 文件夹加载中遮罩每次重绘 8–19 ms | S3 | PR-M8-10 | 待修 |
| BUG-023 | 冷启动直接进 Git 仓库时 Git 徽标出现慢 | S3 | PR-M8-12 | 待修 |
| BUG-024 | Git 仓库内 25k 项文件夹暖导航比关 Git 慢 | S3 | PR-M8-13 | 待修 |
| BUG-025 | 空目录 / 错误页停留时切换字体，提示文字不更新 | S3 | PR-M9-5 | 待修 |
| BUG-026 | 设置窗口文本框字体回退、中文字距偏宽 | S3 | PR-M9-7 | 待修 |
| BUG-027 | 危险按钮（红底白字）对比度低于 4.5:1 | S3 | PR-M9-8 | 待修 |
| BUG-028 | 信息条获得焦点时 tooltip 重复显示说明（Dev 控件页） | S3 | PR-M9-9 | 待修 |
| BUG-029 | 设置项说明文字不换行，英文 / 大字号下被省略号截断 | S3 | PR-M9-13 | 待修 |
| BUG-030 | 配置备份状态行末尾省略，长路径的文件名被截掉 | S3 | PR-M9-16 | 待修 |
| BUG-031 | 网络路径错误文字与标签标题末尾多一个分隔符 | S3 | PR-M8-2 | 待修 |
| BUG-032 | 压缩包面包屑盘符显示 `D:`，本地显示 `D:\` | S3 | PR-M8-3 | 待修 |
| BUG-033 | 超大 / 大图标视图的云徽标偏离图片 | S3 | PR-M8-4 | 待修 |
| BUG-034 | 详细信息默认带"状态"列，开预览窗格时出现水平滚动条 | S3 | PR-M8-5 | 待修 |
| BUG-035 | 远程错误状态图标码点与规格不符 | S3 | PR-M8-7 | 待修 |
| BUG-036 | 测试偶发：压缩包预览缓存测试受全局 ZIP 代码页影响 | S4 | PR-M9-1 | 待修 |
| BUG-037 | 测试偶发：FTP 丢弃会话测试握手超时 | S4 | PR-M9-2 | 待修 |
| BUG-038 | 测试偶发：appearance 测试读 settings.json 得到 NotFound | S4 | PR-M9-19 ①、PR-M9-26 | 待修（与 BUG-002 同源） |
| BUG-039 | 测试偶发：nav_completion 启动时序（钩子早于状态就绪） | S4 | PR-M9-20、PR-M9-24 | 待修（M10.0 修过同文件的并行竞态，先核） |
| BUG-040 | 测试偶发：设置窗口控件库键盘测试 | S4 | PR-M9-21 | 待修 |
| BUG-041 | 测试偶发：自定义强调色测试等主题事件超时 | S4 | PR-M9-23 | 待修 |
| BUG-042 | 测试偶发：引导页 reduced_motion 测试读不到过渡事件 | S4 | PR-M9-25 | 待修 |
| BUG-043 | 真实 FTP / FTPS / SFTP 服务器集成测试没跑 | S4 | PR-M8-16 | 待修（需下载测试服务器，先问用户） |
| BUG-044 | 正式版设置"开机启动"说明写着"OrielFolder Dev" | S3 | 用户报告 2026-12-16（截图） | 待验收（18a05ff） |
| BUG-045 | 详细信息视图点列头切换升降序会卡，快速点第二次有时不变 | S2 | 用户报告 2026-12-16 | 已修（18a05ff） |
| BUG-046 | 已设为默认文件管理器，微信「在文件夹中显示」仍无法打开 OrielFolder | S2 | 用户报告（2026-12-17） | 待验收（部分修复，18a05ff；待确认微信调用路由） |
| BUG-047 | 设置界面翻页帧率很低、严重卡顿，「外观」页面卡死 | S2 | 用户报告（2026-12-17） | 已修（5c2647e） |
| BUG-048 | OrielFolder 运行一段时间后内存占用极高，且频繁写入磁盘 | S3 | 用户报告（2026-12-17） | 已修（181133f） |
| BUG-049 | 紧凑保存和打开框未实时跟随外观和浏览设置 | S3 | 用户报告 2026-12-18 | 待验收（582c344） |
| BUG-050 | 紧凑框「当前文件夹」空闲时有选中色，移入标题栏后悬停残留 | S3 | 用户实测 2026-12-18 | 待验收（582c344） |
| BUG-052 | 详细信息视图向下滚动后打开项目较少的文件夹会闪退 | S1 | 用户报告 2026-12-18 | 已修（c682b94） |

### 推迟的补测（不是 bug，不编号；测出问题再登记）

- 真实 TDR 恢复：**本机绝不再做**（上次整机卡死需强制重启），只在别的机器或虚拟机上测。
- 网络共享、真实机械硬盘、Windows N 实机（见 BUG-001）、真实低配机器（见 BUG-014）：M10.5 用户决定推迟。
- 90 号清单 10-026：`\\wsl.localhost` / `\\wsl$` 列出真实 WSL 发行版（本机没装 WSL）。

---

## 明细

### BUG-001 Windows N 版预览音视频疑似整个程序崩溃
- **严重**：S1 崩溃　**来源**：PR-M10-5（M10.5 只读审查，未实测）　**状态**：已修（e3b9dd0）
- **原因**：缩略图子进程启动时依赖 `mfplat.dll`，主程序预览音视频或生成 HEIC 缩略图时也可能直接调用缺失的媒体组件。缺库风险已模拟验证，Windows N / KN 实机崩溃尚未确认。
- **GitHub 更新说明（草稿）**：在未安装媒体功能包的 Windows N / KN 上，调用缺失的组件可能导致预览意外退出。现在会先检查组件，无法播放时显示提示，生成 HEIC 缩略图时改用备用方式。
- **修复说明**（2026-12-17，Codex / Work CLI）：`oriel-thumbhost/build.rs` 改为延迟加载 mfplat。`oriel-shell/src/media.rs` 按需检查系统组件，`thumbs/hevc.rs` 缺库时回退，`oriel-ui/src/window/preview/media_engine.rs` 缺库时提示“系统缺少媒体组件”。已验证 Dev 导入表、模拟缺库及真实缩略图子进程。待在无媒体功能包的 Windows N / KN 播放 MP4、MP3，浏览 HEIC 和 BMP，确认播放有提示、HEIC 能回退、普通图片可显示且程序不退出。
- **现象**：Windows N 版（没装媒体功能包，缺 `mfplat.dll`）下，缩略图子进程 Thumbs.exe 静态导入 mfplat 起不来；主程序延迟加载 mfplat 但没有延迟加载失败钩子，预览音视频时直接调 `MFStartup` → 疑似整个程序崩溃（0xC06D007E）。HEIC 缩略图走主进程时同样有风险。
- **复现**：Windows N 虚拟机、不装媒体功能包 → 安装 OrielFolder → 选中一个 mp4 / mp3 打开预览；再浏览含 HEIC 的文件夹。
- **期望**：不崩溃；音视频预览与 HEVC 缩略图显示"系统缺少媒体组件"，其余功能正常。
- **影响**：只有 Windows N / KN 版且没装媒体功能包的用户。
- **位置**：`crates/oriel-ui/src/window/preview/media_engine.rs:761`（MFStartup）；`crates/oriel-app/build.rs`（delay-load 列表）；Thumbs.exe 的导入。
- **修法提示**：启动时探测 mfplat，缺失就禁用音视频预览和 HEVC 缩略图；Thumbs 改延迟加载。**涉及加载 / 崩溃处理，修前先问用户。** 有 N 版虚拟机后实测。
- **已发布**：2.0.1（[v2.0.1](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.1)），2026-12-18；已核对 Release 正文包含本条。

### BUG-002 保存设置的瞬间启动另一实例，可能读到"无设置"并覆盖
- **严重**：S1 数据丢失（已复现误读可写默认值）　**来源**：PR-M9-19 ②　**状态**：已修（fa3fd1f）
- **原因**：替换设置文件时，文件可能短暂不可见。此时启动的另一实例会把临时读取失败误判成首次使用，允许用默认值覆盖已有设置。
- **写入原因补充**：原来 ReplaceFileW 只尝试一次，瞬时文件冲突也会使保存失败。前次两次失败中一次记录到 1175（旧文件未能移除，两文件仍在），另一次无错误码。1175 的具体触发者未确定。
- **GitHub 更新说明（草稿）**：保存设置时打开另一个窗口实例，文件短暂被占用可能导致保存失败或误用默认设置。现在会自动重试短暂的读写冲突，并防止多个实例争用同一份临时文件。持续读不到已有设置时会提示并暂停保存，避免覆盖原配置。
- **修复说明**（2026-12-17，Codex / Work CLI，第二轮）：`crates/oriel-core/src/settings.rs` 仅在替换已有设置遇到 1175、32、33 时最多重试三次，保留原权限处理。用临时独占锁保护整个保存过程，防止另一写入者接管临时文件。中间一轮 6 次读取触发禁写，错误码未记录。独立复现 65 ms 占用会过早禁写后，仅在发现写入或占用迹象时延长读取重试，并识别首次写入只有锁的情况。
- **第二轮验证**：Dev 构建和 37 项定向测试通过。真实短暂共享冲突从 0/12 恢复至 12/12 成功并读回新值，1175 用构造错误码验证。最终 1 写 3 读、4 轮共 6,000 次保存和 201,155 次完整读取，0 保存失败、0 禁写、0 可写默认值、0 损坏，各轮末值正确且未遗留锁或临时文件。真实持续占用仍报错并保留旧值。复测步骤同下，在隔离 Dev 配置下关闭后重开并核对最后一次修改。原始数据见 `build/bug002-write-0918/final.txt`。
- **修复说明**（2026-12-17，Codex / Work CLI）：`oriel-core/src/settings.rs` 保留 ReplaceFileW，短暂缺失或共享冲突时重试，检测到写入迹象后仍读不到则警告并禁保存。用合成数据并发读写，修复前误读可写默认值 5,465 次，修复后 185,776 次读取中 0 次误读。6,000 次保存有 2 次报错，写入策略未改。手测用隔离的 Dev 配置连续修改图标，同时用 `--new-instance` 启动第二实例，确认已有设置保留，退出后重新打开复核。
- **现象**：`settings::replace_file` 用 `ReplaceFileW`，替换过程中 `settings.json` 会短暂不存在；`Settings::load` 遇到 NotFound 返回默认值。第二个实例（`--new-instance`、跳转列表等）恰好在这时启动，就会当成全新用户；如果它随后保存，用户设置可能被默认值覆盖。
- **复现**：难以手动复现。自动化：一边连续改设置（如反复切产品图标），一边反复启动第二实例，检查它读到的设置是否为默认值。
- **期望**：读设置永远读到旧版本或新版本，不会读到"没有"。
- **影响**：多实例同时运行的用户，概率很低，但后果是设置丢失。
- **位置**：`crates/oriel-core/src/settings.rs`（`replace_file`、`Settings::load`）。
- **修法提示**：写临时文件 + `MoveFileExW(MOVEFILE_REPLACE_EXISTING)`，或读取遇 NotFound 时短暂重试。属数据写入路径，修前先确认方案。
- **已发布**：2.0.1（[v2.0.1](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.1)），2026-12-18；已核对 Release 正文包含本条。

### BUG-003 正式版不支持 Listary
- **最终结论（2026-12-17，用户方案二）**　已关闭（不修）。Listary 7.1+ 已停止加载外部集成插件，后续由 OrielFolder 自研下载/保存对话框替代这项工作流。
- **依据**　用户提供的 Listary 7.1.0.51 实机测试与[官方 7.1 更新说明](https://www.listary.com/v7)（7.1.0.37 Beta 的 What Works Differently）一致。Rust 重写后，官方集成已内置，外部 `FileAppPlugins` DLL 不再加载。实机目录是 2025-08 的 Listary 6 升级残留，不能据此判断兼容性。
- **处理**　撤回未提交的插件工程、安装和卸载辅助命令、设置「插件」页及十语文案、构建脚本接入、安装器询问和清理逻辑。保留既有 `OrielFolder.Listary.GetCurrentFolder.v1` 和 `OrielFolderDev.Listary.GetCurrentFolder.v1` 消息响应。下方两轮记录仅供追溯，复测步骤及 GitHub 更新说明草稿均已撤销。
- **撤回验证**　指定七个路径已清除，原有 527 处非插件源码及脚本差异均保留。fmt、catalogue（13）、controls（32）、command（13）、`default_fm`（沙箱外私有测试键复跑 9/9 全过）、Clippy、release 特性检查与 `tools/build-dev.ps1`（`OrielFolderDev.exe` 11,226,112 字节，与接入插件前大小完全一致）全部通过。详见[交接记录](tasks/12-17-bug-003-listary-plugin/handoff.md)。
- **严重**：S2　**来源**：PR-M10-8（用户 2026-12-16 原话"发布后再做"）　**状态**：已关闭（不修）
- **第 2 轮原因与修复**（2026-12-17，Codex）：设置卡片只有一行说明，原先塞入四步教程导致截断，文案还写死 Listary 6。接续已有的 Listary 6+ / FileAppPlugin API v1 探测和 HTML 生成实现，更新十语词条、`plugins_page.rs` 和 `plugins_actions.rs`。卡片只显示简短说明和「打开完整教程」，后台生成并打开含状态、路径与详细步骤的 HTML，失败时在插件页提示。
  - 验证：原英文多行说明触发回归测试失败。修复后十语在 520 DIP 宽卡片、最大字号下测量均能放下未截断的说明。catalogue 13、listary_plugin 4、plugins_page 1 全过，fmt、Clippy、release 特性检查与 `tools/build-dev.ps1`（`OrielFolderDev.exe` 11,283,968 字节 + `plugins\listary\`）退出码均为 0。未做桌面、真实 Listary 或安装包验证。
  - 复测：在 Dev 的「设置 → 插件」检查说明，点击「打开完整教程」，核对浏览器中的状态、源目录、目标目录和四个步骤，确认插件页仍可操作。
- **GitHub 更新说明（第 2 轮草稿）**：此前多行安装步骤在设置页只能显示一行。现在可以打开独立教程，对照 Listary 逐步安装和启用插件。支持 Listary 6 及以上使用 FileAppPlugin API v1 的版本。
- **原因**：主程序虽已按身份分别响应 `OrielFolder.Listary.GetCurrentFolder.v1` / `OrielFolderDev.Listary.GetCurrentFolder.v1`，但 v2 仓库未包含独立 Listary 6 插件工程，安装包未附带插件，`legacy/v1` 参考插件亦硬编码仅识别 `OrielFolderDev` 进程与开发版消息，且缺少安装器检测询问、UAC 写入与设置页管理/手动安装教程。
- **修复说明**（2026-12-17，Antigravity 实施，任务 `12-17-bug-003-listary-plugin`，Dev-only）：
  - `plugins/listary/Listary.FileAppPlugin.OrielFolder/` 与 `tools/build-listary-plugin.ps1`：新建 `net48` 独立插件工程，按 `OrielIdentity=Release|Dev` 分别编译 `Listary.FileAppPlugin.OrielFolder.dll`（`Id="OrielFolder"`，绑定 `OrielFolder` 与 `OrielFolder.Listary.GetCurrentFolder.v1`）与 `Listary.FileAppPlugin.OrielFolderDev.dll`（`Id="OrielFolderDev"`，绑定 `OrielFolderDev` 与 `OrielFolderDev.Listary.GetCurrentFolder.v1`），配套清单与 `Icon.png`，支持本地 `.tools\dotnet` 与 `.tools\nuget-packages` 离线构建，并接入 `tools/build-dev.ps1`、`tools/build-installer.ps1`、`tools/build-release.ps1`（随包输出至 `plugins\listary\`）。
  - `crates/oriel-shell/src/listary_plugin.rs`、`crates/oriel-shell/src/lib.rs`、`crates/oriel-ui/src/window.rs`、`crates/oriel-app/src/main.rs`：实现 Listary 6 探测（App Paths / Uninstall 注册表 / 常见路径 + `Listary.exe` 主版本 6 与 `Listary.FileAppPlugin.dll` 核验）、清单/所有权/重解析点安全检查（绝不覆盖第三方冲突插件）、直接复制与 `ShellExecuteExW("runas")` UAC 提权安装、安全卸载以及早期无窗 CLI 辅助（`--install-listary-plugin` / `--uninstall-listary-plugin`）。
  - `crates/oriel-core/locales/*.txt`（10 语）、`crates/oriel-ui/src/controls/mod.rs`、`crates/oriel-ui/src/command/{registry,palette,tests}.rs`、`crates/oriel-ui/src/strings/shortcuts.rs`、`crates/oriel-ui/src/window/settings_window/{plugins_page,plugins_actions,actions}.rs`、`settings_window.rs`：在设置左侧导航新增独立「插件」页（`Page::Plugins`）与命令面板入口 `span.settings.open.plugins`，提供 Listary 6 异步检测状态、一键安装/更新、重新检测、打开插件目录、复制插件路径与完整手动安装/重启启用教程。
  - `tools/installer/OrielFolder.iss`：新增 10 语自定义文案与 `InitializeWizard` Listary 6 检测；非静默/非自动更新且检测到 Listary 6 时展示插件安装询问勾选页，勾选后在 `ssPostInstall` 调用 `{app}\{#MainExe} --install-listary-plugin`（遇权限不足自动 UAC 提权）并在完成时弹出“重启 Listary 并在「选项 → 集成」中启用”的手动操作提示；取消勾选时引导前往「设置 → 插件」；卸载时安全清理本插件文件。
  - 验证：`tools/build-listary-plugin.ps1`（Dev & Release 均 0 警告 0 错误）、`cargo fmt --check`、`cargo test -p oriel-core --test catalogue`（13 passed）、`cargo test -p oriel-shell --lib listary_plugin`（3 passed）、`cargo test -p oriel-ui --lib controls::tests`（32 passed）、`cargo test -p oriel-ui --lib command::tests`（13 passed）、`cargo test -p oriel-ui --lib plugins_page`（1 passed）、`cargo clippy -p oriel-core -p oriel-shell -p oriel-ui -p oriel-app --all-targets -- -D warnings`（0 警告）、`cargo check -p oriel-app --features release`、`tools/build-dev.ps1`（`OrielFolderDev.exe` 11,272,704 字节 + `plugins\listary\`）全部通过。未验证项：正式版安装包实机运行与真实 Listary 6 宿主加载（按 Dev-only 边界未编正式版安装包，亦未改动本机 `C:\Program Files\Listary`）。
  - 用户复测步骤：打开最新 Dev 版进入「设置 → 插件」，确认 Listary 6 检测状态、按钮及手动教程显示完整，可点击「打开插件目录」核对 `plugins\listary\` 下的 3 个文件（若需实机验证 Dev 插件，可点「安装插件」按提示提权并重启 Listary 6 测试）；安装器向导与正式版插件待下个正式版安装包打包后实机验收。
- **GitHub 更新说明（草稿）**：新增正式版 Listary 6 集成插件并在安装包中自动检测 Listary 6：安装时如检测到 Listary 6 会询问是否一键添加到 Listary 插件库并提示重启启用步骤；同时在「设置 → 插件」中新增独立插件管理页，提供状态检测、一键安装/更新与完整手动安装教程。
- **现象**：正式版 OrielFolder.exe 已响应 `OrielFolder.Listary.GetCurrentFolder.v1`（`identity.rs:88`），但安装包不带插件；现有插件 `OrielFolderPlugin.cs:25` 只认进程名 `OrielFolderDev`。装 2.0.0 后 Listary 认不出 OrielFolder 窗口。1.x 已装的正式版插件能否认 2.0.0 未测。
- **复现**：装 2.0.0 正式版 → 打开 OrielFolder 某个文件夹 → 在 Listary 里用"当前文件夹"相关功能。
- **期望**：Listary 能识别正式版窗口并拿到当前文件夹。
- **影响**：所有用 Listary 的正式版用户。
- **修法提示**：做正式版插件，绑定 `OrielFolder` 进程与 `OrielFolder.Listary.GetCurrentFolder.v1`，带上 M8.10 只修在插件副本里的 #22；定是否由安装包可选安装。**涉及正式版与安装包，需用户明说"放进正式版本"。** PR-M10-8 已随 `c111608` 写进 M10 prd 并推送。

### BUG-004 从 Outlook 复制附件 / 邮件后粘贴不能用
- **严重**：S2　**来源**：PR-M10-6（M10.7 手测 06-052，用户原话"不重要，放到正式版之后在解决"）　**状态**：待修
- **现象**：从经典 Outlook 复制附件或邮件（Ctrl+C）后在 OrielFolder 里粘贴，"整个都不能运行"；测试实例日志里没有粘贴相关的错误记录。只含虚拟文件的拖放按 M4.6 偏差 5 本来就拒绝。
- **复现**：经典 Outlook 选中一封带附件的邮件 → 选附件 Ctrl+C（或选邮件本身 Ctrl+C）→ OrielFolder 某文件夹 Ctrl+V。
- **期望**：附件 / 邮件（.msg）粘贴为文件，重名自动编号，防路径穿越。
- **影响**：用经典 Outlook 的用户。
- **修法提示**：先查 Outlook 来源下 `CF_FILEGROUPDESCRIPTORW` / `FileContents` 的实际格式（IStream / HGLOBAL、lindex），以及粘贴命令是否把虚拟文件剪贴板识别为可粘贴。修时需用户用真实 Outlook 手测（不碰用户自己的 Office 进程）。

### BUG-005 Miller 视图单击 ZIP 后左边一列图标全部消失
- **严重**：S2　**来源**：PR-M9-17（M9.12 用户人工检查，既有问题）　**状态**：待修
- **现象**：Miller 列视图单击 ZIP 打开压缩包后，ZIP 所在文件夹那一列的文件夹 / 文件图标全部消失，2 s 后仍不恢复；继续点 `archive-root` 后上一列同样无图标。ZIP 本身可正常浏览。
- **复现**：Miller 视图 → 进入含 ZIP 的文件夹 → 单击 ZIP。
- **期望**：上一列图标保持显示。
- **影响**：Miller 视图浏览压缩包的所有用户。
- **修法提示**：查当前位置变为 `archive://` 时本地列图标请求被跳过 / 作废的原因；补"进入压缩包后上一列仍有图标"回归测试。证据 `D:/codex/m9-work912/probe/`。

### BUG-006 工具页索引列表按行号移除，刷新同时点移除可能删错项
- **严重**：S2　**来源**：PR-M9-10（源码审查，未并发复现）　**状态**：待修
- **现象**：设置 → 工具页的索引根目录 / 排除路径列表，在状态通知刷新列表的同时点"移除"，按行号从最新列表移除，可能删掉另一项。
- **复现**：难手动复现；需测试钩子让刷新与移除交错。
- **期望**：移除的永远是用户点的那一项。
- **修法提示**：按路径值移除；补"刷新与移除交错"回归测试。

### BUG-007 工具页"添加文件夹…"失败时看不到错误提示
- **严重**：S2　**来源**：PR-M9-11（源码审查）　**状态**：待修
- **现象**：工具页文件夹选择器失败时只写日志，错误信息条挂在常规页，工具页看不到。
- **复现**：让选择器失败（如选一个无权限 / 不存在的路径，或测试钩子注入失败）。
- **期望**：在工具页（或设置窗口顶层）显示错误。
- **修法提示**：信息条按所在页显示，补失败路径测试。

### BUG-008 部分图标名与实际字形不符
- **严重**：S2　**来源**：PR-M9-6（继承 v1 旧数据）　**状态**：待修
- **现象**：Remix 图标包 CSV 显示为列车 / Wi-Fi，Tabler 分栏显示为吃豆人。
- **复现**：设置 → 外观 → 图标包选 Remix，看 CSV 文件图标；选 Tabler，看分栏按钮。
- **期望**：图标与名称语义一致。
- **位置**：`iconpack/glyphs.rs:62`（Remix table-fill=U+F1B2 实为 subway-wifi-fill）；`iconpack.rs:91`（Tabler split_view=U+EEBC 实为 pacman）。
- **修法提示**：按字体实际码点核对全部名称映射；保留资源许可证与旁置加载方式。

### BUG-009 切换语言后已打开的远程属性 / 网络浏览对话框残留旧语言
- **严重**：S2　**来源**：PR-M9-3（源码审查）　**状态**：待修
- **现象**：远程属性对话框，以及网络浏览对话框里已生成的搜索 / 数量 / 错误状态文字，切换语言后仍是旧语言（通用标题 / 字段已更新）。
- **复现**：打开远程属性或网络浏览对话框 → 设置里切换语言。
- **期望**：所有文字即时换成新语言。
- **修法提示**：页面保存状态事实 / 错误键，语言代号变化时重建文字。

### BUG-010 波兰语数量词复数形式错误
- **严重**：S2　**来源**：PR-M9-27　**状态**：待修
- **现象**：数量词只有单数 / 复数两个键，波兰语 2–4 用错形式（"2 elementów" 应为 "2 elementy"）；将来俄语等同样。
- **期望**：按 CLDR 复数类别（one / few / many / other）选键。

### BUG-011 界面线程上的 `is_dir()` 可能碰到 UNC 路径而卡住界面
- **严重**：S2（UNC 不通时可能卡死界面数秒）　**来源**：PR-M8-1（未测）　**状态**：待修
- **现象**：`window/split.rs:320`（右窗格路径，可能是 UNC）、`split.rs:84`（`USERPROFILE`，可能被重定向）、`split.rs:79`（`SystemDrive`）、`window/instance.rs:221`（解析后的 `shell:` 文件夹）在界面线程调 `is_dir()`。
- **复现**：设置分割视图右侧启动路径为一个不通的 UNC 路径 → 打开分割视图 / 启动。
- **期望**：界面不卡，路径检查走加载器后台线程（同地址栏）。

### BUG-012 窗口移到另一块显卡的屏幕时界面卡 0.1–0.9 s
- **严重**：S3　**来源**：PR-M10-1（M10.5 跨显卡测试；用户"记入正式版后修 (推荐)"）　**状态**：待修
- **现象**：窗口移到另一块显卡驱动的屏幕后，界面线程同步重建显卡设备（WM_MONITOR → rebuild_gpu → recover），期间界面无响应：到 RTX 4060 屏 538–870 ms，到 Intel 屏 130–203 ms。
- **复现**：混合显卡笔记本，外接屏接集显口 → 把窗口在内外屏之间拖动。
- **期望**：切屏不卡（≤ 一两帧）。
- **修法提示**：后台线程建设备，建好前继续用旧设备跨显卡呈现。**属渲染 / 线程层，修前先问用户。** 复测切屏、退出；**本机不做真实 TDR**。证据 `D:\codex\m10-5\cross\`。

### BUG-013 手机 HEIC 照片冷缓存时首屏缩略图很慢
- **严重**：S3　**来源**：PR-M10-2　**状态**：待修
- **现象**：128 个可见 HEIC 缩略图冷缓存本机 1258.9 ms、4 小核近似 3028.7 ms（预算 150）；合成 12 MP JPEG 本机 335.7 ms（M10.7 配对两边都约 260–270，非回归）。
- **复现**：清缩略图缓存 → 打开 `D:\project\09`（只读）用大图标视图。
- **修法提示**：先剖析 HEIC 路径（是否用内嵌缩略图 / 预览图、HEVC 解码次数与线程）；不动线程模型的改法直接做，需要改缩略图线程模型时先问。

### BUG-014 低配（4 小核近似）多项性能超预算
- **严重**：S3　**来源**：PR-M10-3　**状态**：待修（先在真实低配机复测）
- **现象**：同机限制 4 个小核时，冷启动到列表、键盘就绪、5k 暖导航、Miller / 详细视图滚动、合成冷缩略图与磁盘缓存热缩略图、Shell 右键菜单超预算（数据见 M10 prd "M10.5 补测结果" L 列）。
- **修法提示**：真实低配机器复测再定；逐项剖析涉及底层先问。

### BUG-015 键盘就绪与 Shell 右键菜单热启动略超预算
- **严重**：S3　**来源**：PR-M10-4　**状态**：待修（先复测）
- **现象**：键盘就绪 261.5 ms（250）；Shell 右键菜单热启动 326.5–359.3 ms（300）；当时后台忙、充电器功率不足。M10.7 配对未复现。
- **修法提示**：安静、充电正常时复测，仍超再查。

### BUG-016 设置 → 开源许可页首次进入变慢
- **严重**：S3　**来源**：PR-M10-7（未超预算，观察）　**状态**：待修（观察）
- **现象**：首次进入 9.7–15.9 ms（base 2.8–5.5，预算 16）；回访不变。可能是 M10 新增依赖使许可列表变长，或首次排版 / 加载 `third-party.json`。
- **修法提示**：剖析首次进入耗时分布；低配机上更可能超。

### BUG-017 5000 项文件夹暖导航 p95 超 16 ms
- **严重**：S3　**来源**：PR-M8-14　**状态**：待修
- **现象**：M10.0 改过 `git/mod.rs`、`pane/model.rs` 后桌面配对 p95 head 17.9 / base 21.7 ms，仍 > 16；M10.7 配对本机本次 11.8 / 10.7 达标，M10.5 最大 17.0。
- **修法提示**：先剖析导航 / Git 应用热点再最小修复；多跑几轮看是否只是负载波动。

### BUG-018 滚轮 / 触控板滚动顺滑度仍不如 RustyFiles
- **严重**：S3　**来源**：PR-M9-22（用户"好一些先这样吧，暂时定位稳定版后修改"）　**状态**：待修
- **现象**：已按 vblank 出帧、Hermite 曲线，用户对比 RustyFiles 仍觉得不够顺；帧间隔 p50 5.17 ms（之前 4.45）。
- **修法提示**：新包重录视频 / 滚轮记录量化差距；评估每格距离、曲线时长、惯性；waitable swap chain 降一帧延迟（**呈现路径属底层，先问**）。证据 `D:/codex/m9-work913/video/`。

### BUG-019 冷启动比 M8 慢约 15 ms
- **严重**：S3　**来源**：PR-M9-33（M9.18 部分修复）　**状态**：待修
- **现象**：首列表 156.9 → 171.9 ms：进入 main 前 +8.9 ms 是杀毒按 exe 大小扫描（约 5.4 ms/MB），main 后 +3.9 ms。键盘就绪已回到基线。
- **修法提示**：继续压 exe 体积（UIA、设置窗口、引导、十语目录）；其余视为已知代价。

### BUG-020 首次运行 + 自动引导时 List 滚动 p99 略超
- **严重**：S3　**来源**：PR-M9-30（观察）　**状态**：待修（先复测）
- **现象**：沙箱测得 4.31 / 4.50 ms（预算 4）；普通桌面日常 p99 3.49。
- **修法提示**：普通桌面按首次运行 + 自动引导条件复测，仍超再查。

### BUG-021 连接服务器对话框首次打开卡界面约 0.2 s
- **严重**：S3　**来源**：PR-M8-6　**状态**：待修
- **现象**：远程操作后第一次打开连接对话框阻塞界面 177–231 ms（预算 16）；之后 24–97 ms。
- **修法提示**：首帧后预热控件（comctl32、组合框、字体），或按页懒建。

### BUG-022 文件夹加载中遮罩每次重绘 8–19 ms
- **严重**：S3　**来源**：PR-M8-10（M8.7 既有）　**状态**：待修
- **现象**：加载态遮罩约 7 次/s 重绘，每次 8–19 ms；等不通的 UNC 时帧 p99 ≈ 18 ms。
- **修法提示**：缓存静态加载层，只重绘转圈区域。

### BUG-023 冷启动直接进 Git 仓库时 Git 徽标出现慢
- **严重**：S3　**来源**：PR-M8-12　**状态**：待修
- **现象**：徽标比列表晚 290–420 ms：`git --version` 探测（110–140 ms）在首帧后串行跑完才开始第一次 status。
- **修法提示**：找到 exe 路径就开始第一次 status；`--version` 并行或跳过。

### BUG-024 Git 仓库内 25k 项文件夹暖导航比关 Git 慢
- **严重**：S3　**来源**：PR-M8-13　**状态**：待修
- **现象**：中位 6.7 vs 4.1 ms，p95 11.9 vs 6.6 ms：导航时在界面线程把缓存快照应用到每一行。
- **修法提示**：按可见行 / 已实现的 Miller 列懒解析徽标状态。可与 BUG-017 一起看。

### BUG-025 空目录 / 错误页停留时切换字体，提示文字不更新
- **严重**：S3　**来源**：PR-M9-5（静态审查）　**状态**：待修
- **现象**：停在空目录、过滤为空或错误页时切字体，提示文字保留旧 TextLayout，直到页面或几何变化；普通视图和 Miller 列都可能。
- **位置**：`window/appearance_assets.rs:462` 起只清行文字 / 视图缓存，未使 `Panel.shown` 失效；`pane/state.rs:61` 缓存 key 无字体代号。
- **修法提示**：panel 缓存随字体变化失效；补稳定空态 / 错误页切字体测试。

### BUG-026 设置窗口文本框字体回退、中文字距偏宽
- **严重**：S3　**来源**：PR-M9-7　**状态**：待修
- **现象**：设置窗口文本框是原生 EDIT（GDI 字体），只经 DirectWrite 加载的内置字体在 EDIT 里回退为系统字体；CJK 字距比 D2D 文字略宽。
- **修法提示**：`AddFontMemResourceEx` 为 EDIT 私有注册内置字体，或改自绘文本框。

### BUG-027 危险按钮对比度低于 4.5:1
- **严重**：S3（可访问性）　**来源**：PR-M9-8　**状态**：待修
- **现象**：红底白字按钮在浅色、深色主题下对比度都 < 4.5:1。
- **修法提示**：调危险按钮令牌，补令牌对比度测试。

### BUG-028 信息条获得焦点时 tooltip 重复显示说明
- **严重**：S3　**来源**：PR-M9-9（只在 Dev 控件页可见）　**状态**：待修
- **现象**：信息条已显示完整说明，键盘聚焦时又弹同文 tooltip。

### BUG-029 设置项说明文字不换行，被省略号截断
- **严重**：S3　**来源**：PR-M9-13　**状态**：待修
- **现象**：英文或大字号下，说明文字只排一行，放不下用省略号截断（如 ZIP 编码说明）。
- **修法提示**：允许换行、卡片高度随内容；与 BUG-030 一起做。

### BUG-030 配置备份状态行末尾省略，长路径的文件名被截掉
- **严重**：S3　**来源**：PR-M9-16　**状态**：待修
- **现象**：常规页"配置备份"状态行路径较长时，安全副本 / 导出文件名被截掉（完整路径只在悬停提示里）。原记录里英文下反斜杠显示为"₩"那部分属 PR-M9-15，已在 M10.0 修，修时顺带确认。
- **修法提示**：中间省略（保留文件名）或换行。

### BUG-031 网络路径错误文字与标签标题末尾多一个分隔符
- **严重**：S3　**来源**：PR-M8-2　**状态**：待修
- **现象**：如 `\\192.0.2.1\x\`。**期望**：显示时去掉末尾分隔符。

### BUG-032 压缩包面包屑盘符显示 `D:`，本地显示 `D:\`
- **严重**：S3　**来源**：PR-M8-3　**状态**：待修
- **期望**：两处用同一标签规则。

### BUG-033 超大 / 大图标视图的云徽标偏离图片
- **严重**：S3　**来源**：PR-M8-4　**状态**：待修
- **现象**：云徽标锚在图标格右下角，图片比格子小时明显离开图片。**修法提示**：锚到实际绘制的位图矩形。

### BUG-034 详细信息默认带"状态"列，开预览窗格时出现水平滚动条
- **严重**：S3　**来源**：PR-M8-5　**状态**：待修
- **修法提示**：默认宽度 72 → 40，或非云文件夹隐藏该列（需用户定）。

### BUG-035 远程错误状态图标码点与规格不符
- **严重**：S3　**来源**：PR-M8-7　**状态**：待修
- **现象**：用 `0xE783`，规格 10 §2.12 要求 `0xE871`（`pane/state.rs:231`）。

### BUG-036 测试偶发：压缩包预览缓存测试受全局 ZIP 代码页影响
- **严重**：S4　**来源**：PR-M9-1　**状态**：待修
- **现象**：`archive::staging::tests::preview_policy_cache_reuse_and_eviction` 并发偶发失败；同进程 `archive::tests` 会切全局 ZIP code page，预览 key 也含该值。
- **修法提示**：串行保护全局编码页的夹具。

### BUG-037 测试偶发：FTP 丢弃会话测试握手超时
- **严重**：S4　**来源**：PR-M9-2　**状态**：待修
- **现象**：`dropping_an_active_session_never_waits_for_a_completion_reply` 在 open_write 握手的 80 ms 夹具读取超时。
- **修法提示**：把握手超时与 drop < 200 ms 断言分开。

### BUG-038 测试偶发：appearance 测试读 settings.json 得到 NotFound
- **严重**：S4　**来源**：PR-M9-19 ①、PR-M9-26　**状态**：待修（产品侧风险见 BUG-002，可一起修）
- **现象**：`appearance::fonts_scale_density_width_icons_and_product_switch_live_in_two_windows` 在 `appearance.rs:221` 读 `settings.json` 报 NotFound（保存还在进行 / 关窗后立即读）。
- **修法提示**：等进程退出或保存事件后再读。

### BUG-039 测试偶发：nav_completion 启动时序
- **严重**：S4　**来源**：PR-M9-20、PR-M9-24　**状态**：待修（M10.0 第 2 轮修过同文件"UNC 补全并行时焦点竞争 + 启动期计时"，修前先核是否已解决）
- **现象**：`dead_unc_queries_are_cache_only…` 钩子在面包屑排版前发出，`segment_menu` 返回 None 静默跳过，25 s 等不到 `nav_popup`；`archive_index_supplies_crumbs_and_suggestions…` 建议返回 0 行。
- **修法提示**：等 `first_gpu_frame` 或面包屑就绪事件再发钩子；`segment_menu` 为 None 时记事件。

### BUG-040 测试偶发：设置窗口控件库键盘测试
- **严重**：S4　**来源**：PR-M9-21　**状态**：待修
- **现象**：`settings_window::gallery_controls_are_keyboard_driven_and_never_write_settings` 两次失败（600 ms tooltip 计时器 5 s 内没触发；combo Enter 后取值不对）。
- **修法提示**：改为等事件 / 状态，不按时间断言。

### BUG-041 测试偶发：自定义强调色测试等主题事件超时
- **严重**：S4　**来源**：PR-M9-23　**状态**：待修
- **现象**：`settings_appearance::custom_accent_drags_save_apply_everywhere_and_reset_keeps_the_last_colour` 35 s 超时。

### BUG-042 测试偶发：引导页 reduced_motion 测试读不到过渡事件
- **严重**：S4　**来源**：PR-M9-25　**状态**：待修
- **现象**：`onboarding::reduced_motion_is_instant_and_dev_default_fm_is_disabled` 在 `onboarding.rs:250` unwrap None。
- **修法提示**：等 `onboarding_transition` 事件出现再断言。

### BUG-043 真实 FTP / FTPS / SFTP 服务器集成测试没跑
- **严重**：S4　**来源**：PR-M8-16（用户 2026-12-15"目前用不到，正式版后再做"）　**状态**：待修
- **现象**：M8 测试服务器脚本已清理，`ORIEL_M85_SERVERS` 未设，`remote_servers` / `remote_operations` 依赖外部服务的用例全部 SKIP；PR-M8-8 / 9 的修复只在进程内回环验证过。
- **修法提示**：重建 pyftpdlib + asyncssh 测试服务器（**需下载，先问用户**），跑 FTPS 取消清理与传输中关窗用例。

### BUG-044 正式版设置"开机启动"说明写着"OrielFolder Dev"
- **严重**：S3（文字错误）　**来源**：用户报告 2026-12-16，截图（原话"开机启动的正式版里还显示着dev"）　**状态**：待验收（18a05ff）
- **原因**：10 个语言目录文件（`crates/oriel-core/locales/*.txt`）中的 `Settings_AutostartDescription` 直接写死了 `OrielFolder Dev`，设置页常规页初始创建、加载中、加载后及正常态 tooltip 均直接读取原文，未按当前编译身份（`identity::CURRENT.display_name`）格式化。
- **修复说明**（2026-12-17，Codex Work 实施 / Antigravity 规划与审查）：
  - 修改 10 个语言文件 `crates/oriel-core/locales/{zh-Hans,zh-Hant,en,de,es,fr,ja,ko,pl,pt-BR}.txt` 的 `Settings_AutostartDescription`，将 `OrielFolder Dev` 替换为 `{0}`。
  - 修改 `crates/oriel-ui/src/window/settings_window/pages.rs` 与 `actions.rs`，新增 `autostart_base_description` 按 `identity::CURRENT.display_name` 格式化，接入常规页初始化、加载中、6 种加载后状态及普通 tooltip，保留不可更改状态下的第二行说明。
  - 验证：`cargo test -p oriel-core --test catalogue`（13 passed）、`cargo test -p oriel-ui --lib`（663 passed，含 10 语 × Dev/Release 身份测试）、`cargo check -p oriel-app --features release`、`tools/build-dev.ps1` 全部通过。未验证项：正式版实机截图（按 Dev-only 规则未编正式版，已通过 Release 身份单测与 `--features release` 编译验证）。
  - 用户复测步骤：打开新编 Dev 版（`build\oriel-target\release\OrielFolderDev.exe`）进入「设置 → 常规」，确认“开机启动”说明与悬停提示显示 `OrielFolder Dev` 且无 `{0}`，切换任意语言均正常；下个正式版构建后确认显示 `OrielFolder`。
- **GitHub 更新说明（草稿）**：正式版「设置 → 常规」中“开机启动”的说明文字因语言模板写死了开发版名称，曾误显示为 `OrielFolder Dev`。现已改为按当前产品身份动态填充，全部 10 种语言均已修正。
- **现象**：正式版 2.0.0 设置窗口"开机启动"一项的说明是"登录 Windows 时启动 OrielFolder Dev。"
- **复现**：正式版 OrielFolder → 设置 → 常规 → 看"开机启动"说明文字（任意语言）。
- **期望**：正式版显示"OrielFolder"，Dev 版显示"OrielFolder Dev"（按当前身份取产品名）。
- **影响**：所有正式版用户、10 种语言都有。
- **位置**（只读定位）：产品名写死在 10 个语言目录的 `Settings_AutostartDescription` 里——`crates/oriel-core/locales/{zh-Hans,zh-Hant,en,de,es,fr,ja,ko,pl,pt-BR}.txt`（如 `zh-Hans.txt:863`）；使用处 `crates/oriel-ui/src/window/settings_window/pages.rs:278、557`、`actions.rs:19、31`。登记时 locales 里只有这一个键写死了"OrielFolder Dev"。
- **修法提示**：文案改为带产品名占位符，运行时按身份（`identity.rs`）填入；或文案里去掉产品名。`pages.rs:649` 的测试断言需一起看。
- **已发布**：2.0.1（[v2.0.1](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.1)），2026-12-18；已核对 Release 正文包含本条。

### BUG-045 详细信息视图点列头切换升降序会卡，快速点第二次有时不变
- **严重**：S2（点击被吞）+ 卡顿　**来源**：用户报告 2026-12-16（原话"更改上下排序顺序会卡顿，有时点第二次会不变。详细信息下出现的"）；2026-12-17 补充："任何目录都这样，不跟手，dev和正式版都这样"　**状态**：已修（18a05ff）
- **原因**：共确认 4 个叠加原因：① 主窗口启用 `CS_DBLCLKS`，快速点第二次收到 `WM_LBUTTONDBLCLK`，`pane/client.rs` 只处理分隔线双击，将普通列头双击因 `!in_body` 直接 `return None` 丢弃，导致松开时无按下记录、排序不触发；② `ctx.changed(true)` 调 `InvalidateRect` 后，消息循环直接调 `App::paint()` + `Present(1)` 却未调用 `ValidateRect`，残留无效区触发额外 `WM_PAINT` + `Present(1)`，一次点击最多可引发多次整窗垂直同步渲染；③ `resort_items()` 无条件递增 `text_generation`，导致 `views/details/rows.rs` 在纯排序时清空全部 DirectWrite 行文本缓存并重建；④ 列头静止按下时缺乏视觉反馈，叠加冗余帧造成所有目录均“不跟手”。（已排除普通列头排序同步写 `settings.json`。）
- **修复说明**（2026-12-17，Codex Work 实施 / Antigravity 规划与审查）：
  - `crates/oriel-ui/src/pane/client.rs`：保留分隔线双击自动列宽，将 Details 列头上的 `WM_LBUTTONDBLCLK` 转为普通 `press(..., false)`，同时保留全选复选框、不可排序列与捕获丢失重绘逻辑。
  - `crates/oriel-ui/src/views/details/header.rs`：为可排序列头的静止按下态增加 `toolbar_pressed` 即时视觉反馈。
  - `crates/oriel-ui/src/pane/model.rs` 与 `crates/oriel-ui/src/views/details/rows.rs`：区分 `order_generation` 与 `text_generation`，纯排序时保留可复用的 DirectWrite `CachedRow` 并仅重映射可见范围位置与刷新列头排序箭头；顺带消除 Git 列多余的一次完整排序。
  - `crates/oriel-ui/src/window/render.rs` 与 `crates/oriel-ui/src/window.rs`（用户已批准）：直接渲染路径 `App::paint()` 在准备帧前调用 `ValidateRect(hwnd, None)`，消除同一次脏标记引起的重复 `WM_PAINT` + `Present(1)`，而 `WM_PAINT` 仍走 `BeginPaint`/`EndPaint` + `paint_validated()`。
  - `crates/oriel-ui/src/window/marquee_tests.rs` 与 `crates/oriel-ui/tests/details_header.rs`：补充 `Down → Up → DoubleClick → Up` 连续点击、分隔线双击、复选框、不可排序列、拖拽/捕获丢失、纯排序行缓存复用与 `ValidateRect` 回归测试。
  - 验证：`cargo test -p oriel-ui --lib`（663 passed，2 ignored）、`cargo test -p oriel-ui --test details_header --test details --test browse_interaction --test details_tree --test views`（40 passed）、`cargo clippy -p oriel-core -p oriel-shell -p oriel-ui --all-targets -- -D warnings`（0 警告）、`tools/build-dev.ps1` 全部通过。未验证项：桌面真机交互手感与窗口缩放/遮挡重绘实测。
  - 用户复测步骤：打开新编 Dev 版进入任意小目录与大目录的「详细信息」视图，快速连点名称/修改日期/大小/类型列头，确认每次点击都即时有按下反馈、跟手切换升降序且不再吞第二次点击；确认双击列分隔线仍可自动列宽，调整窗口大小与切换遮挡无残影。
- **GitHub 更新说明（草稿）**：修复了在详细信息视图中快速连续点击列头排序时第二次点击被当作双击忽略的问题，同时优化了纯排序时的文本布局复用与重复重绘，并补齐列头按下反馈，减少切换升降序时的卡顿与不跟手现象。
- **现象**：详细信息视图点列头切换升序 / 降序时有卡顿；连续点第二次时，有时排序不变。
- **复现**：详细信息视图 → 点某列列头（如名称）→ 很快再点一次同一列头。
- **期望**：每次点击都切换升 / 降序，界面不卡。
- **影响**：所有用详细信息视图排序的用户。
- **待补信息**：正式版还是 Dev；文件夹大约多少项；点的是哪一列（类型列排序要取类型名，可能更慢）。
- **只读定位（推测，修前核实）**：
  - "第二次不变"：两次点击间隔在系统双击时间内时，第二下是 `WM_LBUTTONDBLCLK`。`crates/oriel-ui/src/pane/client.rs:122-127` 对"双击且不在列表正文"（列头在正文外）直接返回 None → `window/client.rs:216` 交给默认处理，列头按下状态没记录；而详细信息的排序在松开时由 `header_release` 触发（`pane/client.rs:339-347`），所以这次点击被吞掉。`client.rs:111-121` 只对列分隔线双击（自动列宽）做了处理。
  - "卡顿"：`sort_by`（`pane/view_ops.rs:130`）→ `model.set_order` → `arrange` / `permutation`（`pane/model.rs:34-95`）在界面线程上对整个目录重新排序；类型列要解析类型名，Git 列还有二次排序（`model.rs:531、655`）。大目录可能超一帧。可与 BUG-017（5k 暖导航）一起看。
- **修法提示**：列头区域的 `WM_LBUTTONDBLCLK` 按普通单击处理（分隔线双击仍自动列宽）；排序耗时先在大目录测量，超 16 ms 再考虑缓存排序键或后台排序。
- **已发布**：2.0.1（[v2.0.1](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.1)），2026-12-18；已核对 Release 正文包含本条。

### BUG-046 已设为默认文件管理器，微信「在文件夹中显示」仍无法打开 OrielFolder

- **来源**：用户报告（2026-12-17）「现在用微信的在文件夹中显示打开文件不能用Orielfolder，设置里开了设为默认管理器也不行」。附图显示微信菜单项「在文件夹中显示」。
- **现象**：已在 OrielFolder 设置中开启「设为默认管理器」，在微信中对文件选择「在文件夹中显示」仍无法用 OrielFolder 打开。
- **期望**：微信「在文件夹中显示」能用 OrielFolder 打开文件所在的文件夹。
- **严重程度**：S2
- **状态**：待验收（部分修复，18a05ff；待确认微信调用路由）
- **原因**：排查确认两层因素：① 代码侧缺口——OrielFolder 原先仅注册 HKCU `{Folder,Directory,Drive}\shell\open`，未覆盖 `Folder\shell\explore`（本机仍残留旧的 `rustyfiles.exe`）与 `CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow`（Win+E / 新窗口）；`is_default_at` 仅检查 `Folder\shell\open` 的文件名，无法识别部分注册或非空 `DelegateExecute`；命令行解析不支持 Explorer 风格 `/select,"..."` / `/e,/select,"..."` / `/e,"..."`，且 `launch.rs:99` 的 `is_shell_prefix` 存在中文路径第 6 字节 UTF-8 边界切片 panic 隐患。② Windows 平台边界（用户确认微信点「在文件夹中显示」实际弹出 Windows 自带资源管理器而非 RustyFiles）——Windows 11 上应用若直接启动 `explorer.exe /select,...` 或调用原生 `SHOpenFolderAndSelectItems` 走 Explorer COM 服务，系统会绕过普通 HKCU 文件夹动词关联（不替换系统 `explorer.exe`、不做 IFEO/进程注入时无法保证拦截）。
- **修复说明**（2026-12-17，Codex Work 实施 / Antigravity 规划与审查）：
  - `crates/oriel-core/src/launch.rs` 与 `crates/oriel-core/src/cli.rs`：修复 `is_shell_prefix` UTF-8 切片安全问题（改用 `text.get(..6)`）；新增 Explorer 风格参数解析（`/select,"..."`、`/select,...`、`/e,/select,"..."`、`/n,/select,"..."`、`/e,"..."`，兼容空格、中文与文件名内逗号），归一化到现有冷启动与单实例选中文件流程。
  - `crates/oriel-shell/src/default_fm.rs` 与 `default_fm_tests.rs`：默认文件管理器覆盖扩展至 5 项 HKCU 关联（`Folder/Directory/Drive\shell\open`、`Folder\shell\explore`、`CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow`）；`is_default_at` 校验全部 5 项的精确命令形态与空 `DelegateExecute`；运行时取消默认与还原 `.reg` 导出均做所有权校验，绝不误删第三方文件管理器接管后的命令，保留 `ddeexec` 等同级元数据，且无同级元数据时删除完整动词键以防空 `open` 键引发 `ERROR_NO_ASSOCIATION (1155)`；完整保留 Dev 禁止访问真实 `HKCU\Software\Classes` 的防护。
  - `tools/installer/OrielFolder.iss`：R2 卸载清理同步支持上述 5 项关联的所有权核验与非递归空父键清理。
  - 验证：`cargo test -p oriel-core --lib`（82 + 1 沙箱外 autostart Dev/Release 全部通过）、`cargo test -p oriel-shell --lib default_fm`（沙箱外私有测试根 9/9 通过）、`cargo clippy -p oriel-core -p oriel-shell -p oriel-ui --all-targets -- -D warnings`（0 警告）、`cargo check -p oriel-app --features release`、`tools/build-dev.ps1` 全部通过。未验证项：正式版实机重新切换默认文件管理器后的 Win+E 与微信「在文件夹中显示」实测（受 Dev-only 边界限制，须下个正式版或专门授权实测）。
  - 用户复测步骤：Dev 下可用命令行测试 `OrielFolderDev.exe /select,"<含空格或中文的文件路径>"`、`OrielFolderDev.exe /e,/select,"D:\ab中文\file.txt"` 确认可打开父目录并选中目标且不崩溃；下个正式版重新开关“设为默认文件管理器”后复测 Win+E 与微信「在文件夹中显示」——若微信仍直接弹资源管理器，则确认属 Windows 11 `SHOpenFolderAndSelectItems` / 硬编码 `explorer.exe` 系统边界。
- **GitHub 更新说明（草稿）**：增强了默认文件管理器关联校验与恢复保护，补充支持 `Folder\shell\explore` 与 `Win+E`（`opennewwindow`）用户级关联，并新增兼容 `/select,`、`/e,` 等资源管理器风格命令行参数，修复了特定中文路径启动解析时的崩溃风险。（注：若第三方软件直接调用系统 `explorer.exe` 或绕过文件夹关联的系统选中接口，仍可能打开 Windows 资源管理器。）
- **已发布**：2.0.1（[v2.0.1](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.1)），2026-12-18；已核对 Release 正文包含本条。

### BUG-047 设置界面翻页帧率很低、严重卡顿，「外观」页面卡死

- **来源**：用户报告（2026-12-17）「设置界面翻页帧数很低，非常卡，外观界面更是卡死」；用户补充：滚轮上下滚动设置页时掉帧严重、非常卡，正式版 2.0.0 与 Dev 版都复现。
- **现象**：设置界面翻页帧率很低、严重卡顿，「外观」页面卡死。
- **严重程度**：S2
- **状态**：已修（5c2647e）
- **原因**：① 设置窗口在独立线程上跑单消息 `GetMessageW → paint() + Present(1)`，开启动画时 `WM_MOUSEWHEEL` 仅改 `scroll.target` 未改 `offset`，却立刻置 `dirty = true` 和 `edit_sync = true`（且 `request_tooltip(None)` 无条件置脏），导致每次滚轮都重绘旧画面并等待垂直同步；② Win32 队列中 `WM_MOUSEWHEEL` 优先级高于 `WM_TIMER`（ID 46），持续滚轮时无输入合并会饿死 `WM_TIMER`，叠加 `Scroll::tick()` 固定 35%/tick 无时间补偿，拖长动画并造成持续滚动假死；③ 设置窗口直接绘制未调 `ValidateRect`，易引发冗余 `WM_PAINT` + `Present(1)`；④ 外观页开启文件夹标签时，7 个原生 `EDIT` 在视口外仍参与定位且每个 EDIT 连续两次 `SetWindowPos`（每帧最多 14 次）+ 无条件 `InvalidateRect(hwnd, None, true)`；⑤ 11 张主题预览卡无逐卡视口裁剪，且每帧重复两次加锁解析 accent。（永久卡死若在停止输入后仍发生，需桌面实机复测确认。）
- **修复说明**（2026-12-17，Codex Work 实施 / Antigravity 规划与审查）：
  - `crates/oriel-ui/src/controls/mod.rs`、`controls/tests.rs`：新增 `Scroll::tick_dt(dt_ms)` 基于真实经过时间指数衰减收敛（兼容旧 `tick()`）。
  - `crates/oriel-ui/src/window/settings_window.rs`：滚轮不因旧偏移空画/空同步、边界不置脏、`request_tooltip(None)` 无旧提示不置脏、遵守应用+系统组合动画偏好、`SetTimer` 失败立即落地兜底；消息循环用 `PeekMessageW` 合并积压的 `WM_MOUSEWHEEL` 并按 ≥8 ms 时间片（含首下即时步进）推进滚动动画，消除 `WM_TIMER` 饥饿；直接绘制前加独立 `validate_direct_paint(hwnd)`（`WM_PAINT` 走 `paint_validated()`）；绘制恢复失败时不再无限 `invalidate`；仅在外观页自定义强调色可见时解析 accent。
  - `crates/oriel-ui/src/window/edit.rs` 与 `crates/oriel-ui/src/window/settings_window/native_edit.rs`：拆分字体配置 `configure_font` 与几何移动；已隐藏的视口外 EDIT 0 次 `SetWindowPos`；可见变化的 EDIT 经 `BeginDeferWindowPos` / `DeferWindowPos` / `EndDeferWindowPos` 批量单次定位到最终 `edit_content_rect`；移除无条件子窗口 `InvalidateRect`。
  - `crates/oriel-ui/src/controls/paint.rs`：11 张主题预览卡增加 `visible_card` 逐卡视口裁剪。
  - 验证：`cargo fmt --check`、`cargo test -p oriel-ui --lib controls::tests`、`cargo test -p oriel-ui --lib window::settings_window`、`cargo test -p oriel-ui --lib`（672 passed / 2 ignored benchmarks，日志 `build/bug047-verification/1..6.log`）、`cargo clippy -p oriel-ui -p oriel-app --all-targets -- -D warnings`（0 警告）、`cargo check -p oriel-app --features release`、`tools/build-dev.ps1`（产出 `build\oriel-target\release\OrielFolderDev.exe`，11,167,744 bytes）全部通过。未验证项：桌面真机持续滚轮体感、外观页开启标签/自定义强调色实机验证及输入法/焦点回归。
  - 用户复测步骤：打开最新 Dev 版设置窗口，分别在常规、浏览、外观（建议同时开启文件夹标签与自定义强调色）等页面持续快速上下滚轮滚动，确认帧率顺滑跟手、外观页不再卡死；确认文本框光标/输入/失焦保存与组合框下拉不被遮挡。
  - **第 2 轮升级**（2026-12-17，用户要求直接对齐主界面滚动方式）：`controls/mod.rs` 内嵌复用 `views::scroll::Axis`（速度连续 Hermite 曲线 + 精准触控板即时位移 + 边界不重置运行中曲线）；`window/settings_window.rs`、`window/startup.rs`、`window/frame_pump.rs` 复用主界面显示器 vblank `frame_pump`（失败回退 `SetTimer`、再失败即刻落地；隐藏/退出/销毁时调用 `stop` 与 `frame_pump::forget` 保护 ≤200 ms 退出预算）与 `startup::finish_turn` 帧前输入排空。验证：`cargo fmt --check`、`cargo test -p oriel-ui --lib`（678 passed / 2 ignored，含 32 项 `controls::tests`、57 项 `settings_window`、7 项 `scheduling`）、`cargo clippy -p oriel-ui -p oriel-app --all-targets -- -D warnings`（0 警告）、`cargo check -p oriel-app --features release` 与 `tools/build-dev.ps1`（`OrielFolderDev.exe` 11,170,304 字节）全绿。
- **GitHub 更新说明（草稿）**：将设置窗口接入与主界面一致的显示器刷新率同步（vblank）帧泵与速度连续平滑滚动曲线，消除滚轮空画与定时器饥饿，并优化「外观」页主题卡片裁剪及文件夹标签文本框的批量按需定位，修复设置页滚动掉帧卡顿及「外观」页卡死问题。
- **已发布**：2.0.1（[v2.0.1](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.1)），2026-12-18；已核对 Release 正文包含本条。

### BUG-048 OrielFolder 运行一段时间后内存占用极高，且频繁写入磁盘

- **来源**：用户报告（2026-12-17）「运行一段时间后内存占用极高，还经常擦写磁盘」。
- **现象**：OrielFolder 运行一段时间后内存占用极高，且频繁写入磁盘。用户截图显示，截图时 OrielFolder.exe 的内存占用为 1.07 GB，磁盘写入速率为 147.0 MB/s。
- **严重程度**：S3
- **状态**：已修（181133f）
- **原因**：静态排查确认主因集中在持久化文件名索引（`oriel-fs/src/index/`）的资源放大链：① 正式版 2.0.0 默认自动索引并递归监听全机所有固定磁盘（无条目上限，多盘开发机可达数百万条，驻留数百 MB、`name-index.bin` 150–260 MB），且托盘常驻后台；② 常规脏目录刷新无落盘冷却期、无实际变更检查（启动加载完好索引也无条件重写），每次仅 1 秒批处理窗口后就整库同步写盘替换 `name-index.bin`；③ 刷新时 `Arc::make_mut` 深拷贝整份已发布快照，且普通文件无 `FileId` 导致每次刷新把目录下全部未改动兄弟文件重建新行并标死；④ 存盘时 `disk::encode` 在内存中分配整份 200+ MB `Vec<u8>`，旧快照、可变拷贝与序列化缓冲同时驻留将内存推高至 ~1 GB，外部日常文件变动即可持续触发百 MB/s 级整库重写；⑤ 叠加放大器：无界 `mpsc::channel` 堆积脏路径与未合并的溢出全盘重建、已完成索引搜索长期钉住旧 `Arc<IndexSnapshot>`、`FolderSize` 缓存无容量上限。（注：截图当时的具体写入文件名未经正式版实机抓取，属高置信度静态归因。）
- **修复说明**（2026-12-17，Codex Work 实施 / Antigravity 规划、审查与验证收尾；Codex Work 在最后一步测试时工作区额度耗尽）：
  - `crates/oriel-fs/src/index/service.rs` 与 `mod.rs`：解耦实时内存刷新（维持 ~1 秒批处理）与持久落盘，引入默认 60 秒最小落盘冷却期（定时到期自动落盘，首次建库/手动重建立即落盘，启动加载无变化与刷新无实质变化不落盘）；刷新前先对照只读快照预检并保留未改动普通文件行，原地更新变更元数据，避免无谓 `Arc::make_mut` 克隆与兄弟行大面积标死；先发布新快照并释放 `old` 再落盘；用有界去重的 `Mutex<PendingState> + Condvar` 替代无界通道并合并溢出全盘重建；统一规范化索引/临时/诊断输出排除。
  - `crates/oriel-fs/src/index/disk.rs`：保持 ORIX v1 格式、FNV-1a 校验和与原子替换完全兼容，改用 256 KiB `BufWriter` 流式写盘并增量计算校验和（每块检查取消令牌），彻底消除整库 `Vec<u8>` 内存峰值。
  - `crates/oriel-core/src/perf.rs` 与 `crates/oriel-ui/src/window/index.rs`：向索引服务传递已规范化的 `--out` 诊断路径避免潜在自触发反馈环，最终退出走非阻塞 `shutdown()`。
  - `crates/oriel-ui/src/window/search/worker.rs`：索引搜索提取完成后切为 `Input::IndexDone`，立即释放 `Arc<IndexSnapshot>` 与 `Subtree`。
  - `crates/oriel-fs/src/folder_size.rs`：为已完成文件夹大小缓存增加 `MAX_CACHE_ENTRIES = 8_192` 容量上限与访问序淘汰至 75%。
  - 验证：`cargo fmt --check`、`cargo test -p oriel-fs index`（19 passed, 1 ignored NTFS 实机用例）、`cargo test -p oriel-fs folder_size`（1 passed）、`cargo test -p oriel-ui --lib window::search`（10 passed, 1 ignored bench）、`cargo test -p oriel-ui --lib window::index`（1 passed）、`cargo clippy -p oriel-fs -p oriel-ui -p oriel-app --all-targets -- -D warnings`（0 警告）、`cargo check -p oriel-app --features release`、`tools/build-dev.ps1`（`OrielFolderDev.exe` 11,190,784 字节）全部通过。未验证项：数百万条真实全盘长时间驻留的实机内存/磁盘监控复测。
  - 用户复测步骤：运行最新 Dev 版（`build\oriel-target\release\OrielFolderDev.exe`）并在任务管理器观察较长时间使用及搜索/切目录后的内存与磁盘写入速率，确认静默期不再反复百 MB/s 写盘且内存保持平稳（全盘实机验证另需正式版）。
  - **第 2 轮升级**（2026-12-17，Antigravity 直接实施——因 Codex Work 额度耗尽；针对用户复测反馈“磁盘读写静默已好，但常驻内存仍 523.3 MB、刚启动时磁盘读写高”）：
    - 根因补充确认：实机 Dev 索引 `%LOCALAPPDATA%\OrielFolderDev\name-index.bin` 达 181 MB 且时间戳为每次启动时刻。① 非管理员进程调用 NTFS USN 日志（`journal::delta`）返回 `None` 时，原先 `service.rs` 强制 `rebuild = true`，丢弃已有索引并开 8 线程重扫全盘+重写 181 MB；② `disk::load` 整文件 `fs::read` 带来 181 MB 瞬时峰值，且 `IndexSnapshot` 常驻数百万 `Arc<str>`、常驻 `intern` HashMap、45 万个完整 `PathBuf` 的 `directories` HashMap 及启动临时 `directory_paths()`，即使不搜索也常驻 ~450 MB 堆内存。
    - 修改 `crates/oriel-fs/src/index/{mod,disk,journal,service,tests}.rs`、`crates/oriel-ui/src/window/index.rs`、`crates/oriel-ui/src/window/search/worker.rs`：① 启动仅 `peek_header` 校验 ORIX 头部（<8 KiB，兼容 v1/v2），已有完好索引且根目录/排除项一致时直接进入休眠就绪态（0 MB 索引内存、不扫全盘、不重写磁盘），并保持目录监听仅收集变更目录路径（退前最佳努力写入轻量 `name-index.dirty`）；② 仅在用户实际搜索命中索引范围时由搜索后台线程按需流式加载（256 KiB `BufReader`，带取消令牌，释放 `SERVICE` 全局锁后再等待）、跑一次可选 USN 增量（无权限不再触发全扫）并只增量刷新变动目录；搜索结束后闲置 120 秒若脏则流式落盘一次并彻底释放内存快照回归休眠；③ 压缩 `IndexSnapshot` 内存布局（连续 `StringPool` 替代百万 `Arc<str>`、移除常驻 `intern` 表仅在建库/压缩/大批量时临时创建、排序 `(parent, hash32, entry)` 替代 `HashMap<PathBuf, u32>`、排序 `Vec<(FileId, u32)>` 替代 `HashMap<FileId, u32>`、按需反推 `path_of`、容器精确预分配 + `shrink_to_fit`），且连续大块 `Vec` 释放时可直接由 Windows `VirtualFree` 归还内存；④ 修复 USN 原始大小写路径与监听小写路径重复导致 `refresh` 提前退出的隐患。
    - 验证：`cargo fmt --check`、`cargo test -p oriel-fs index`（23 passed, 0 failed, 1 ignored，含 v1 兼容、启动免重扫免加载、休眠溢出不触发后台全扫、闲置刷盘并释放内存 4 项新测试）、`cargo test -p oriel-fs folder_size`（1 passed）、`cargo test -p oriel-ui --lib window::search`（10 passed, 1 ignored）、`cargo test -p oriel-ui --lib window::index`（1 passed）、`cargo clippy -p oriel-fs -p oriel-ui -p oriel-app --all-targets -- -D warnings`（0 警告）、`cargo check -p oriel-app --features release`、`tools/build-dev.ps1`（`OrielFolderDev.exe` 11,221,504 字节）全绿。
- **GitHub 更新说明（草稿）**：重构了后台持久化文件名索引的启动、增量更新与内存驻留策略：启动时优先复用已保存的本地索引而不再因无 USN 权限重复全盘扫描与整库重写；日常不搜索时索引保持磁盘休眠（仅按目录监听记录变更），搜索时再按需流式加载并仅增量刷新改动目录，搜索结束闲置后自动落盘并释放索引内存；同时压缩索引内存结构并改为 60 秒冷却期流式写入，大幅降低启动磁盘读写、持续擦写与常驻内存占用。
- **已发布**：2.0.1（[v2.0.1](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.1)），2026-12-18；已核对 Release 正文包含本条。

### BUG-049 紧凑保存和打开框未实时跟随外观和浏览设置

- **状态** 待验收（582c344）
- **复现** 打开紧凑保存框，在设置中切换图标包、密度和文件扩展名。已打开的窗口未同步，独立进程启动时也无法收到设置通知。
- **原因** 选择器只在创建时取设置，读取隐藏项时直接查旧键。工具线程未安装图标包，独立启动后无法接收主进程内存通知，资源加载完成也没有投递目标。
- **修复说明** 2026-12-18 Codex 在 oriel-ui 的 file_dialog_picker、hub、settings、appearance 和 appearance_assets 中接入独立的窗口观察者、后台目录变更监视和统一的设置应用流程。更新原生输入框、字体、图标、调色板、布局和两侧滚动范围，名称显示与实际文件名分离。
- **验证** 选择器 16 项、设置高级页 4 项、词条 13 项、帧泵和调度各 7 项通过。含真实子进程替换测试配置，以及隐藏窗口软件 D2D 绘制。未验证第三方应用接管与实机手感。复测时分别在主窗已启动和未启动时打开下载框，保持窗口打开，再从设置切换主题、图标、字号、隐藏项、扩展名和边栏选项，确认内容立即更新且保存路径正确。
- **GitHub 更新说明（草稿）** 修复紧凑保存和打开窗口只在启动时读取设置的问题。现在从其他应用独立打开的窗口也能跟随主题、字体、图标和文件显示选项变化，无需关闭重开。
- **已发布**：2.0.1（[v2.0.1](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.1)），2026-12-18；已核对 Release 正文包含本条。

### BUG-050 紧凑框「当前文件夹」空闲底色及悬停残留

- **状态** 待验收（582c344）
- **复现** 打开已有主窗口目录的紧凑框，观察「当前文件夹」空闲颜色，再从按钮移至标题栏或窗口外，检查高亮是否消失。
- **原因** 缓存目录非空时始终绘制选中底色。已有离开跟踪只在首次悬停时请求，移到标题栏的非客户区消息由共享窗口框架处理，可能留下客户区悬停状态。
- **修复说明** 2026-12-18 Codex 更新 file_dialog_picker 的 paint、mod、native、input、layout 和 tests。底栏跳转按钮与取消使用同一中性底色和描边，分段单独响应悬停和按下。移动时跟踪离开，并在共享框架处理前记录非客户区移动，由消息循环清除悬停并重绘。
- **验证** 原代码回归测试复现标题栏残留。修复后选择器 18/18、格式、五包 Clippy、release 特性检查与 `tools\build-dev.ps1`（`OrielFolderDev.exe` `11,399,680 bytes`）全部通过。待可见桌面复测：分别保留零个、一个和多个可跳转目录，检查空闲、移入、按下、移出、菜单关闭和空列表重新发现。
- **GitHub 更新说明（草稿）** 修复紧凑保存和打开框中「当前文件夹」因已有可跳转目录而一直高亮、鼠标移到标题栏后仍保持悬停的问题。现在它与「取消」使用相同的空闲底色，鼠标移出后高亮会消失。
- **已发布**：2.0.1（[v2.0.1](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.1)），2026-12-18；已核对 Release 正文包含本条。

### BUG-052 详细信息视图向下滚动后打开项目较少的文件夹会闪退

- **状态**：已修（c682b94）
- **来源 / 现象**：2026-12-18 用户截图选中 `D:\codex\oriel-tests`，报告打开即闪退，附 `20261218-145308-108548.dmp`。S1。该目录现场有 3 个文件夹和 1 个文件，与日志上限 4 一致。日志未记录目标路径。
- **证据**：正式版 2.0.1，本地时间 22:53:08 和 22:53:46。主日志 `20261218-135149-108548.log`、`20261218-145315-117964.log` 均记录主线程在 `crates/oriel-ui/src/views/details/rows.rs:676:45` panic，分别是 `min = 9, max = 4`、`min = 24, max = 4`。两份同 PID 对应转储的主线程返回地址一致，结合匹配的程序映像定位到 UI Automation 观察逻辑和可见范围计算（RVA 0x302231 → 0x305388 → 0x3287f3）。
- **原因 / 影响**：切换目录后，模型已更新，详细信息视图在下一次刷新前还保留旧滚动位置和行数。UI Automation 在 `window/uia/monitor.rs:227` 查询可见范围时，`visible_range` 仅限制了返回范围的左端，右端仍用旧的 `start` 作为 `clamp` 下限。下限大于新列表长度会使整个主程序退出。其他短目录也可能触发。
- **复现与期望**（据日志推导，未实机重放）：详细信息视图中将长目录向下滚动，使首个可见项索引大于 4，再打开含 4 项的子目录。应正常显示新目录首屏。修复时先覆盖刷新前查询、刷新后首屏和空目录，再验证同路径导航。此次只分析，未改代码。
- **修复说明（2026-12-18）**：Codex 在 `crates/oriel-ui/tests/views.rs` 新增导航回归测试，原代码在相同行复现 `min = 9, max = 4`。验证方案后撤回临时源码改动，Codex Work CLI 在 `crates/oriel-ui/src/views/details/rows.rs` 实施最终修复。先把可见起点限制在新列表长度内，再用这个起点限制终点。刷新前超出范围时返回空区间，刷新后沿用原逻辑显示新目录首屏。
- **验证**：Codex 独立复跑视图、详细信息、分组、导航、刷新 42 项及 UI Automation 39 项，全部通过。覆盖起点 9、24 切到 4 项，9 切到空目录及部分重叠。格式、Clippy、Dev 构建通过。隔离 Dev 在 100 项父目录定位末项并回车，Windows UI Automation 确认 `dir100` 及打开后的首项 `item1` 可见。返回父目录后进入空目录 `dir099`，计数为 0，进程正常退出。证据在 `oriel-tests/runs/bug052-234949100/events.jsonl`。
- **用户复测**：2026-12-19 用户确认“052过了”。复测步骤为在 Dev 详细信息视图中向下滚动多屏，双击只有几项的目录，确认首项可见，再返回打开空目录。
- **GitHub 更新说明（草稿）**：修复了详细信息视图向下滚动后打开项目较少的文件夹偶尔闪退的问题。切换文件夹时，程序会按新列表的长度计算可见范围，避免无障碍服务查询到超出范围的旧滚动位置。
