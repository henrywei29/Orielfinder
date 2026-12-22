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
| 2026-12-22 | Claude（2.0.3 · S3 批修区） | BUG-015 | 复测：与 12-19 / 12-21 旧版配对没有变慢；键盘就绪约 311 ms、文件 Shell 菜单约 403 ms 仍超，但后台约 20% 负载，不作结论，未改代码 |
| 2026-12-22 | Claude（2.0.3 · S3 批修区） | BUG-020 | 普通桌面复测 12 轮 List 滚动 p99 全部低于 4 ms，未复现，未改代码 |
| 2026-12-22 | Claude（2.0.3 · S3 批修区） | BUG-016 | 首次进入先画页面、再显示正文文本框，去掉重复摆放；桌面配对首次进入中位 8.9 → 2.4 ms，回访不变 |
| 2026-12-22 | Claude（2.0.3 · S3 批修区） | BUG-014 | 标明需真实低配机：本机限核的近似数据不能作结论，本轮未改代码 |
| 2026-12-22 | Claude（2.0.3 · S3 批修区） | BUG-016 | 认领：开源许可页首次进入，先剖析原生正文文本框 |
| 2026-12-22 | Claude（2.0.3 · S3 批修区） | BUG-026 | 设置窗口文本框改用与界面一致的内置字体（后台按需注册，失败回退）；截图与首开配对通过，中文系统 + 英文界面按规则保持回退 |
| 2026-12-22 | Claude（2.0.3 · S3 批修区） | BUG-026 | 认领，修复中。字体真名和注册耗时已先实测，代码由 Codex 写。 |
| 2026-12-22 | Claude（2.0.3 · S3 批修区） | BUG-021 | 改为右键菜单里出现「连接服务器」时才分步准备对话框，启动不预建。停留 0.8 秒后打开 335 / 255 → 145 / 60 ms，仍高于 16 ms 预算，剩余已写明。 |
| 2026-12-22 | Claude（2.0.3 · S3 批修区） | BUG-013 | 剖析完，未改代码：35/128 张没有内嵌缩略图、必须整图解码，占总耗时八到九成；读取和转换不到 5%，不动线程模型省不出时间。建议改为有内嵌图的先显示，最后汇总时问用户。 |
| 2026-12-22 | Claude（2.0.3 · S3 批修区） | BUG-019 | 分析完，未改代码：exe 可省 0.95 MB 但首列表只快约 4 ms（在波动内），代价是维护改过的 FTP 库；main 后的大头是系统画图初始化。建议关闭，最后汇总时问用户。 |
| 2026-12-22 | Claude（Bug 区） | BUG-059 | 用户补充：正式版，所有 7z 都这样；RAR 也要一起支持。 |
| 2026-12-22 | Claude（Bug 区） | BUG-059 | 新增，待修。双击 7z 不能像 ZIP 一样在 OrielFolder 里打开，会跳到资源管理器。 |
| 2026-12-22 | Claude（2.0.3 · S3 批修区） | BUG-021 | 认领，修复中。先剖析再改，代码由 Codex 写。 |
| 2026-12-22 | Claude（2.0.3 · S3 批修区） | BUG-017 | 配对复测达标，未单独改代码：标准 5,000 项 p95 改前 11.1 / 改后 12.1 ms（预算 16）；有改动的仓库里 27.1 → 15.6 ms，由 BUG-024 修好。 |
| 2026-12-22 | Claude（2.0.3 · S3 批修区） | BUG-024 | 待验收（未提交）。Git 状态改为只算读到的行并缓存；改 `pane/model.rs`、`views/miller.rs`、`window/git.rs`（测试）。旧代码先失败，29 项、fmt、clippy 通过。桌面配对：2.5 万项仓库文件夹暖导航中位 49.1 → 15.3 ms，p95 70.6 → 23.0 ms。 |
| 2026-12-22 | Claude（2.0.3 · S3 批修区） | BUG-024 | 认领，修复中（顺带测 BUG-017）。代码由 Codex 写。 |
| 2026-12-22 | Claude（2.0.3 · S3 批修区） | BUG-022 | 待验收（未提交）。实测慢帧只在显卡就绪前的软件画图阶段；该阶段转圈由 20 ms 降为 90 ms 一次，显卡就绪后不变。改 `pane/navigate.rs`、`pane/state.rs`；旧行为先失败，12 项、fmt、clippy 通过。用户决定不改底层画图方式，单帧耗时保留。 |
| 2026-12-22 | Claude（2.0.3 · S3 批修区） | BUG-022 | 移交新开的 S3 批修区继续修；此前只剖析，未改代码。 |
| 2026-12-22 | Claude（2.0.3 区 · S3 批修） | BUG-022 | 接手 Trellis 任务 12-22-s3-dev（用户安排），认领，修复中。代码由 Codex 写。 |
| 2026-12-22 | Antigravity（S3 批修）/ Codex | BUG-023 | 待验收（未提交）。分离 `git.exe` 路径查找与 `--version` 探测，首次 `git status` 找到可执行文件即运行，设置 → 高级按需探测并缓存版本号；改 `crates/oriel-fs/src/git/mod.rs`、`git/tests.rs`。旧逻辑先失败，修后真实仓库 `git::` 19/19、fmt、clippy 通过。按用户指示修完本条暂停。 |
| 2026-12-22 | Antigravity（S3 批修） | BUG-023 | 认领，修复中（修完本条暂停）。代码由 Codex 写。 |
| 2026-12-22 | Antigravity（S3 批修）/ Codex | BUG-029、BUG-030 | 待验收（未提交）。设置项说明与备份状态行改为 DirectWrite 自动换行并缓存布局，卡片与分组子行高度、滚动范围、命中与焦点框随内容扩展；改 `controls/layout.rs`、`controls/paint.rs`、`controls/tests.rs`、`window/settings_window.rs`、`window/settings_window/advanced_page.rs`。旧代码 2 项先失败，修后 85 项、fmt、clippy 通过。 |
| 2026-12-21 | Antigravity（S3 批修） | BUG-029、BUG-030 | 认领，修复中（一起做）。代码由 Codex 写。 |
| 2026-12-21 | Antigravity（S3 批修）/ Codex | BUG-028 | 待验收（未提交）。信息条键盘聚焦时，说明已完整可见就不再弹同文 tooltip，截断时仍弹全文；改 `controls/paint.rs`、`window/settings_window.rs`。旧逻辑先失败，47 项、fmt、clippy 通过。 |
| 2026-12-21 | Antigravity（S3 批修） | BUG-028 | 认领，修复中。代码由 Codex 写。 |
| 2026-12-21 | Antigravity（S3 批修）/ Codex | BUG-033 | 待验收（未提交）。缩略图 / 图标绘制返回实际位图矩形，大 / 超大图标视图云徽标贴实际图片右下角，无位图沿用原锚点。改 `views/image.rs`、`views/icon/mod.rs`。旧算法 3 项先失败，18 项、fmt、clippy 通过。 |
| 2026-12-21 | Antigravity（S3 批修） | BUG-033 | 认领，修复中。代码由 Codex 写。 |
| 2026-12-21 | Antigravity（S3 批修）/ Codex | BUG-027 | 待验收（未提交）。危险按钮改用专用令牌（正常 `#C42B1C` / 悬停 `#D1342A` / 按下 `#A4261B`，白字），11 个内置主题三态最低 4.96:1；高对比度仍走系统色。改 `theme.rs`、`controls/paint.rs`、`tests/theme_tokens.rs`。旧代码先失败，56 项、fmt、clippy 通过。 |
| 2026-12-21 | Antigravity（S3 批修） | BUG-027 | 认领，修复中。代码由 Codex 写。 |
| 2026-12-21 | Antigravity（S3 批修）/ Codex | BUG-025 | 待验收（未提交）。`Panel::prepare` 缓存键加入 `TextEngine::font_generation`，切字体后空态 / 错误页文字与「重试」重建；只改 `pane/state.rs`，普通视图与 Miller 共用。旧代码先失败，21 项、fmt、clippy 通过。 |
| 2026-12-21 | Antigravity（S3 批修） | BUG-025 | 认领，修复中。代码由 Codex 写。 |
| 2026-12-21 | Antigravity（S3 批修）/ Codex | BUG-032 | 只读查明原因，未改代码，改回待修（待用户决定）：规格 03 章要求本地 `C:\`，07 章与 90 清单明确要求压缩包 `D:`，统一就要改规格。建议统一为 `D:\`。 |
| 2026-12-21 | Antigravity（S3 批修） | BUG-032 | 认领，修复中。代码由 Codex 写。 |
| 2026-12-21 | Antigravity（S3 批修）/ Codex | BUG-031 | 待验收（未提交）。新增 `navigation::path_label`，网络错误文字与标签标题只对 UNC 去末尾分隔符，导航路径不变；改 `navigation.rs`、`strings.rs`、`tabs.rs`。旧代码 2 项先失败，修后 30 项、fmt、clippy 通过。 |
| 2026-12-21 | Antigravity（S3 批修） | BUG-031 | 认领，修复中。代码由 Codex 写。 |
| 2026-12-21 | Antigravity（S3 批修）/ Codex | BUG-035 | 待验收（未提交）。远程 / 网络类错误统一用 `0xE871`，FTP/SFTP 的拒绝访问、目录不存在也按来源用网络图标；本地不变。改 `pane/state.rs`、`pane/model.rs`、`views/miller/column.rs`，旧代码先失败，23 项定向测试、fmt、clippy 通过。 |
| 2026-12-21 | Antigravity（S3 批修） | BUG-035 | 用户「把所有 s3 的修复一下，一个个来」：认领，修复中。代码由 Codex 写。 |
| 2026-12-21 | Claude（2.0.3 区） | BUG-057、BUG-058 | 用户「提交」：BUG-057 已提交 `eaa0bbc`；BUG-058 与 IMP-007 同批提交 `d4b7186`（同文件 `fileops.rs` 交织）。rewrite/v2，未推送。 |
| 2026-12-21 | Claude（2.0.3 · BUG-058） | BUG-058 | 用户 Dev 复测原话「通过」：iCloud 测试文件弹出确认后永久删除成功。改为已修（未提交），等 2.0.3 区按路径提交（`fileops.rs` 的 BUG-058 改动块 + 本条记录）。 |
| 2026-12-21 | Claude（2.0.3 · BUG-058）/ Codex | BUG-058 | 待验收（未提交）：用户回收删除遇 379（iCloud 拒绝移入回收站）改记「无法回收」，走 IMP-007 的确认后永久删除；只改 `fileops.rs`。单元测试先失败后通过，真实 Shell 回归 3 项、fmt、clippy 通过。等用户用丢弃用的 iCloud 测试文件复测。 |
| 2026-12-21 | Claude（2.0.3 · BUG-058） | BUG-058 | 用户「现在修」，认领，修复中（OneDrive 正常、iCloud 仍失败）。代码由 Codex 写；改动叠在 IMP-007 未提交的 `fileops.rs` 上。 |
| 2026-12-21 | Claude（2.0.3 · BUG-058） | BUG-058 | 新增，待修（待 2.0.3 区 / 用户决定是否纳入、由谁修）。iCloud 云盘文件夹里删除文件失败，提示 0x8007017B（379，云同步提供程序不支持）。只读排查：移入回收站时 iCloud 提供程序拒绝，`fileops.rs` 把它当普通失败，没走 IMP-007 的「无法移入回收站 → 确认后永久删除」。原因与建议修法已写入明细。 |
| 2026-12-21 | Claude（2.0.3 · IMP-007） | BUG-057 | 用户 Dev 复测原话「都通过」：预览 MP4 不再闪退。待 2.0.3 区提交（仅 `payload.rs` + 本条记录）。 |
| 2026-12-21 | Claude（2.0.3 · IMP-007） | BUG-057 | 待验收（未提交）：`payload.rs` 一行修复 + 回归测试（Codex 写，旧代码先失败），Claude 沙箱外补跑预览测试通过，Dev 已构建，等用户复测。与 IMP-007 文件不重叠，可分开提交。 |
| 2026-12-21 | Claude（2.0.3 · IMP-007） | BUG-057 | 登记并认领，修复中：预览任何音频 / 视频文件都会让程序闪退（`preview/payload.rs:283` 切片长度不一致，自 M8.9 起，v2.0.0–v2.0.2 都有）。用户复测 IMP-007 时选中 MP4 触发。用户「先修闪退再修删除」，代码由 Codex 写。 |
| 2026-12-21 | Claude（2.0.3 · BUG-056） | BUG-056 | 已提交 `c98e928`（rewrite/v2，未推送），补提交号。 |
| 2026-12-21 | Claude（2.0.3 · BUG-056） | BUG-056 | 用户运行修后测试脚本 S0–S4 全部 PASS（x86 present），原话「测试通过了」：改为已修（未提交），等 2.0.3 区按路径提交后补提交号。 |
| 2026-12-21 | Claude（2.0.3 · BUG-056）/ Codex | BUG-056 | 待验收（未提交）。安装前把旧对话框代理 DLL 改名为 `*.old-<时间>`，新文件写原名；成功后删能删的旧文件，失败时补回原名，卸载时删或移到 TEMP。隔离目录实装：修前包占用中 /UPDATE 退出码 5 且还原失败、备份残留；修后包 S0–S4（x64+x86 占用更新、占用中途失败回滚、释放后清理、占用中卸载）全过。 |
| 2026-12-21 | Claude（2.0.3 · BUG-056） | BUG-056 | 认领，修复中。代码由 Codex 写。 |
| 2026-12-21 | Claude（2.0.3 · BUG-055） | BUG-055 | 已提交 `7ed4f1a`（rewrite/v2，未推送），补提交号。 |
| 2026-12-21 | Claude（2.0.3 · BUG-055） | BUG-055 | 用户实机复测原话「测试通过了」：改为已修（未提交），等 2.0.3 区按路径提交后补提交号。 |
| 2026-12-21 | Claude（2.0.3 · BUG-055）/ Codex | BUG-055 | 待验收（未提交）。设置页能认出另一 OrielFolder 身份占用并经行内确认切换，第三方仍受保护；注册测试 14/14、设置窗口测试 62/62。等待用户实机复测。 |
| 2026-12-21 | Claude（2.0.3 · BUG-055） | BUG-055 | 认领，修复中。代码由 Codex 写。 |
| 2026-12-21 | Claude（2.0.3 区） | BUG-056 | 新增，待修。2.0.1 发布时记下的安装包风险，2.0.2 仍未处理：安装程序直接覆盖对话框代理 DLL，被占用时 `/UPDATE` 回滚。纳入 2.0.3。 |
| 2026-12-21 | Claude（2.0.3 区） | BUG-004–011、044、049、050、051、053、054 | 用户 2026-12-21 原话「A目前来讲都验收通过了」：全部改为已修（提交号见汇总）。均已随正式版发布：044、049、050 在 v2.0.1，其余在 [v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)。 |
| 2026-12-21 | Claude（Bug 区） | BUG-003 | 用户决定"有关Listary的彻底删掉，我们不需要用它了"：BUG-003 保持已关闭（不修）；BUG-003 当时保留的 `*.Listary.GetCurrentFolder.v1` 消息响应等残留，改由改进登记 IMP-010（`D:\project\Orielfolder\work\improve-zone\improvements.md`）彻底删除。 |
| 2026-12-20 | Codex | BUG-055 | 新增，待修。正式版将 Dev 版的文件对话框接管显示为“其他应用”。本机已切回正式版，双架构打开和保存对象均加载正式版组件。 |
| 2026-12-20 | Codex | BUG-004–011、046、051–054 | 已核对 [v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2) 双语正文和安装附件。按用户要求全部纳入，原待验收项未改为已验收。 |
| 2026-12-19 | Codex | BUG-054 | 23:40:01 优化 Dev 独立桌面复测通过 12/12，7 次 UIA 选区正确，另跑 4 项桌面测试通过。仍待用户验收，未提交。 |
| 2026-12-19 | Codex Work | BUG-054 | 第八轮待验收（未提交）。修复纯移动误撤销并清除临时跟踪。113 通过、4 桌面忽略。23:40:01 优化 Dev 核对 8 个 PE 和 184 份配套，已通知父测。 |
| 2026-12-19 | Codex Work | BUG-054 | 第八轮修复中。第七轮父测 A/B 共 6 次通过，续修系统交还时纯移动误取消，清理临时跟踪。 |
| 2026-12-19 | Codex Work | BUG-054 | 第七轮待验收（未提交）。新窗在原标签和视图下允许一次初始化复显。离线 112 通过、4 桌面忽略，23:29:47 调试 Dev 已交父测。 |
| 2026-12-19 | Codex Work | BUG-054 | 第七轮修复中。23:22:39 父测确认刷新与销毁修复，最小化后单选仍因新窗自动 SHOW 撤销。 |
| 2026-12-19 | Codex Work | BUG-054 | 第六轮待验收（未提交）。复核同目录刷新后的目标，区分销毁后 SHOW 和真实归还。23:22:39 调试 Dev 交父测，108 通过、4 桌面忽略。 |
| 2026-12-19 | Codex Work | BUG-054 | 第六轮修复中。父测确认同目录刷新换代和 DESTROY 引发的 SHOW 分别阻断补前移，另查 repeat_show。 |
| 2026-12-19 | Codex Work | BUG-054 | 第五轮待验收（未提交）。修正销毁期 SHOW 失败误报归还，细分 UI 拒绝原因。23:15:00 调试 Dev 已交父测，105 通过、4 桌面忽略。 |
| 2026-12-19 | Codex Work | BUG-054 | 第五轮修复中。23:00:31 父测两次投递后 UI 返回 None，另一次销毁时报告已归还。复核回执与恢复竞态。 |
| 2026-12-19 | Codex Work | BUG-054 | 待验收（未提交）。仅原前台为被接管 Explorer 时识别系统交还，103 通过、4 桌面忽略，23:00:31 调试及 23:05:22 优化 Dev 已核对。 |
| 2026-12-19 | Codex Work | BUG-054 | 修复中。父测 22:49:56 版确认被隐藏的 Explorer 本身仍在前台，销毁后自动交还遮挡窗，补前移未投递。 |
| 2026-12-19 | Codex Work | BUG-054 | 待验收（未提交）。增强接管仅在激活被拒且原窗销毁后按需补一次视觉前移。100 通过、4 桌面忽略，22:49:56 调试 Dev 和 22:54:58 优化 Dev 已核对。 |
| 2026-12-19 | Codex Work | BUG-054 | 修复中。父测 22:39:21 版首次前移 9/9，4.5 秒保持 5/9。定位增强接管原窗销毁后的回退。 |
| 2026-12-19 | Codex Work | BUG-054 | 待验收（未提交）。按实际窗口顺序判断，仍被挡时短暂置顶并立即撤销。离线 97 通过、4 桌面忽略，22:39:21 Debug Dev 交父测。 |
| 2026-12-19 | Codex Work | BUG-054 | 修复中。父测 22:28:24 版 4/9，普通前移后仍被遮挡。续查实际层级、临时置顶撤销和回执时机。 |
| 2026-12-19 | Codex Work | BUG-054 | 待验收（未提交）。外部打开时请求激活，必要时在原层级调序一次，绘制时复核。离线 93 通过、4 桌面忽略，22:28:24 Debug Dev 交父测。 |
| 2026-12-19 | Codex Work | BUG-054 | 登记并认领，修复中。关联 BUG-046、BUG-053。外部打开目录或定位文件后，目标窗口仍可能被遮挡。 |
| 2026-12-19 | Codex | BUG-053 | 22:07:33 优化 Dev 独立桌面验证。移动鼠标 9/9、静止对照 3/3，另测 4 个桌面用例及中途退出恢复均通过。真实客户端自然移动仍待验收。 |
| 2026-12-19 | Codex Work | BUG-053 | 待验收（未提交）。复核已脱离的旧占位直到销毁，首次移动历史缺目标时刻时延迟重查。六组 86 通过、4 桌面忽略，22:07:33 优化 Dev 双架构及配套已核对。 |
| 2026-12-19 | Codex Work | BUG-053 | 修复中。父测 21:54:51 目录 3/3、2/3，预热旧占位脱离原标签后仍存活 32–47 ms。续查销毁前误撤销和移动历史未命中。 |
| 2026-12-19 | Codex Work | BUG-053 | 待验收（未提交）。移除临时诊断，六组离线 83 通过、4 桌面忽略。21:54:51 优化 Dev 主程序及双架构配套核对通过。最终版父测、客户端自然移动仍待验收。 |
| 2026-12-19 | Codex Work | BUG-053 | 修复中。父测 21:36:15 调试 Dev 无输入 9/9 成功。清理临时诊断，重建优化 Dev，真实点击后自然移动仍待复测。 |
| 2026-12-19 | Codex Work | BUG-053 | 待验收（未提交）。首显同视图核对浏览器地址，移动历史首次为空时延迟重查。离线 83 通过、4 桌面忽略，21:36:15 调试 Dev 交父测。 |
| 2026-12-19 | Codex Work | BUG-053 | 修复中。父测无输入连续三轮第二次打开目录均超时，核查首显同视图与鼠标历史就绪时机。 |
| 2026-12-19 | Codex Work | BUG-053 | 待验收（未提交）。改为按输入时间回看移动记录，恢复五个鼠标按钮检查。离线 80 通过、4 桌面忽略，交回 21:29:07 调试 Dev 实测。 |
| 2026-12-19 | Codex Work | BUG-053 | 修复中。21:22:58 调试版自然移动后 20 ms 取消，history=false。续查按时间回看移动历史，恢复五个鼠标按钮检查。 |
| 2026-12-19 | Codex Work | BUG-053 | 待验收（未提交）。核对移动取样与历史，离线 77 通过，4 桌面忽略。21:22:58 调试 Dev 保留布尔诊断，交还父会话实测。 |
| 2026-12-19 | Codex Work | BUG-053 | 修复中。18:10:22 调试版真实 Codex 点击在 49 ms 因 input_changed 取消，静止对照成功。单独核查移动取样和输入保护，仅 debug Dev。 |
| 2026-12-19 | Codex Work | BUG-053 | 待验收（未提交）。父测调试版直接打开目录 3/3。移除临时跟踪，同批离线 72 项通过。18:21:55 优化 Dev 及 184 份配套副本核对通过，待父测最终版及用户实际点击。 |
| 2026-12-19 | Codex Work | BUG-053 | 待验收（未提交）。直接打开目录三项先失败后通过，72 项离线通过。已交还 18:10:22 调试 Dev，等隔离实测提前归还原因。 |
| 2026-12-19 | Codex Work | BUG-053 | 修复中。用户点击目录链接后回到 Explorer，父测直接打开目录两次未接管。续查预热空选区、同窗复显与输入取消。 |
| 2026-12-19 | Codex | BUG-053 | 17:34:48 优化 Dev 独立桌面两轮 6/6 成功，累计可见 31–94 ms。中途正常退出可恢复原窗和选区。微信、Codex 客户端仍待验收。 |
| 2026-12-19 | Codex Work | BUG-053 | 待验收（未提交）。预热旧占位销毁竞态先复现后修复，离线 69 项通过，已移除临时输出并核对优化 Dev 与 184 个配套文件。待父测及客户端验收。 |
| 2026-12-19 | Codex Work | BUG-053 | 修复中（Codex Work，2026-12-19）。第四轮父测 8/9，核查预热视图枚举和父子关系检查之间的销毁竞态，收尾优化 Dev。 |
| 2026-12-19 | Codex Work | BUG-053 | 待验收（未提交）。首个快照前允许预热原窗一次自动复显并补藏，Explorer 定向 43 项通过，待父测。 |
| 2026-12-19 | Codex Work | BUG-053 | 修复中（Codex Work，2026-12-19）。父测发现预热同窗首快照前自动复显，续修 debug Dev。 |
| 2026-12-19 | Codex Work | BUG-053 | 待验收（未提交）。预热同标签双视图等待，定向 64 项通过，保留 BUG053TRACE 待父测。 |
| 2026-12-19 | Codex Work | BUG-053 | 修复中（Codex Work，2026-12-19）。父测预热单标签短暂双视图误撤销，限定 debug Dev。 |
| 2026-12-19 | Codex Work | BUG-053 | 待验收（未提交）。第二轮 debug Dev 在 build/053-sync-debug，定向 62 项通过，后台同步隐藏耗时和归还待父测。 |
| 2026-12-19 | Codex Work | BUG-053 | 修复中（Codex Work，2026-12-19）。父测标记及时、实际隐藏滞后，第二轮验证后台同步隐藏与迟到恢复，仅 debug Dev。 |
| 2026-12-19 | Codex Work | BUG-053 | 待验收（未提交）。实现首显后后台核实及临时隐藏、独立恢复与缩短重试。离线 61 项通过，双架构 Dev 已核对。真实闪窗时间及接管耗时待父会话实测。 |
| 2026-12-19 | Codex Work | BUG-053 | 续修，限定 Dev。先写回归测试，再缩短 Explorer 可见时间和导航等待。真实桌面由父会话验证。 |
| 2026-12-19 | Codex | BUG-046、BUG-053 | 同一版 Dev 再测，用户确认微信、Codex “这次都成功了”。BUG-046 恢复已修，保留偶发反馈。BUG-053 仍待速度验收。未更换程序。 |
| 2026-12-19 | Codex | BUG-046、BUG-053 | 加速版复测用户反馈微信或 Codex 定位时仅打开 Windows 资源管理器。重新认领 BUG-046，暂停速度验收。 |
| 2026-12-19 | Codex | BUG-053 | 待验收（部分提速，未提交）。预热窗口实测较快，独立 Explorer 新窗口耗时波动，未证实改善。 |
| 2026-12-19 | Codex | BUG-053 | 用户在 BUG-046 功能验收后反馈“速度太慢了，加快一些”。登记增强接管延迟并开始修复。 |
| 2026-12-19 | Codex | BUG-046 | 用户反馈“成功了”，第五轮功能验收通过，已修（未提交）。 |
| 2026-12-19 | Codex | BUG-046 | 第五轮待验收（未提交）。55 项定向、2 个桌面探针和 6 次限定样本接管通过，双架构 Dev 已构建。微信和 Codex 客户端待复测。 |
| 2026-12-19 | Codex | BUG-046 | Work 额度耗尽，用户指定 Codex 接手第五轮。实测发现后续预建窗口在首次显示时才报告标签，补测并修复。 |
| 2026-12-19 | Codex Work / S2 | BUG-046 | 第五轮继续修复中。父测第四轮 /select 通过，Shell 预热窗首显 93 ms 后创建视图触发 revoked。先复现并核对撤销条件，本轮仅增量编译探针和离线验证。 |
| 2026-12-19 | Codex Work / S2 | BUG-046 | 第四轮探针待验收（未提交）。3 项先红，修后离线 26 项通过。父会话可按[交接](tasks/12-19-s2-dev/handoff.md)复测两条路径，完整 Dev 仍是第三轮。 |
| 2026-12-19 | Codex Work / S2 | BUG-046 | 第四轮继续修复中。父会话第三轮实测 /select 标题未就绪，Shell 预建窗被当成旧窗。先补失败测试，限增量编译和离线验证。 |
| 2026-12-19 | Codex Work / S2 | BUG-046 | 第三轮待验收（未提交）。修复两种 SHOW 时序，3 项先红，修后定向 48 通过。新目录 046-r3-target 的探针及完整 Dev 已就绪，父会话待实测。 |
| 2026-12-19 | Codex Work / S2 | BUG-046 | 第三轮继续。父会话首测两个探针均误报成功。第二版已编译，修正 /select, 参数、隐藏预建窗口跟踪及失败退出。15 项离线测试通过，待父会话实测。 |
| 2026-12-19 | Codex Work / S2 | BUG-046 | 第三轮修复中，已交接两个只观测的 Dev 测试。沙箱内 11 项通过，父会话待回传实测。 |
| 2026-12-19 | Codex Work / S2 | BUG-046 | 认领第三轮。用户复测 12:02 Dev 版微信和 Codex 均失败，先制作仅观测独立假文件的原生探针，交父会话实测。 |
| 2026-12-19 | Codex Work / S2 | BUG-046 | 第二阶段待验收（未提交）。新增可选接管和托盘驻留，57 项定向检查通过。默认目录更新被拒，项目内独立 Dev 双架构构建通过。实际入口及隔离桌面步骤见 [交接](tasks/12-19-s2-dev/handoff.md)。 |
| 2026-12-19 | Codex Work / S2 | BUG-046 | 认领第二阶段。用户复测 Codex 与微信仍走 Explorer，实施独立可选的事件接管与后台驻留。 |
| 2026-12-19 | Codex | BUG-051 | 沙箱外复测 x64、x86 命名管道测试各 3/3 通过，仍待企业微信验收。 |
| 2026-12-19 | Codex Work / S2 | BUG-051 | 待验收（未提交）。修复 Dev 构建跳过 x86 和复制源路径错误。两种位数均通过实际 DLL 加载、类工厂和私有清单 COM 激活。管道、注册及企业微信实机场景见明细。 |
| 2026-12-19 | Codex Work / S2 | BUG-051 | 续接方案 A，使用项目内标准库验证 Dev 双架构构建、部署与隔离 COM 调用。 |
| 2026-12-19 | Codex Work / S2 | BUG-004–011、046、051 | 复核完成。70 项定向测试、fmt、Clippy、差异检查及 Dev x64 构建通过。051 未生成 x86 代理，046 微信路径未实测。详见 [交接](tasks/12-19-s2-dev/handoff.md)。 |
| 2026-12-19 | Codex Work / S2 | BUG-046 | 待验收（部分修复，18a05ff + 未提交，微信路由待确认）。原测试只得到 D:\WeChat。见本条验证与复测。 |
| 2026-12-19 | Codex Work / S2 | BUG-051 | 待修（方案 A 已编码，未提交，缺 x86 标准库及实测）。旧视图测试只返回 1 份。见本条验证与复测。 |
| 2026-12-19 | Codex Work / S2 | BUG-011 | 待验收（未提交）。旧逻辑提前拒绝离线替身路径，修后缺失路径可交给加载器，空值拒绝；已知目录测试通过。见本条验证与复测。 |
| 2026-12-19 | Codex Work / S2 | BUG-010 | 待验收（未提交）。旧代码复现 2 elementów。见本条验证与复测。 |
| 2026-12-19 | Codex Work / S2 | BUG-009 | 待验收（未提交）。原属性未标记刷新，网络状态保留英文。见本条验证与复测。 |
| 2026-12-19 | Codex Work / S2 | BUG-008 | 待验收（未提交）。Remix 和 Phosphor 旧值分别复现失败。见本条验证与复测。 |
| 2026-12-19 | Codex Work / S2 | BUG-007 | 待验收（未提交）。原工具页提示缺失断言失败。见本条验证与复测。 |
| 2026-12-19 | Codex Work / S2 | BUG-006 | 待验收（未提交）。原逻辑在列表重排后选中第 0 行而非第 1 行。见本条验证与复测。 |
| 2026-12-19 | Codex Work / S2 | BUG-005 | 待验收（未提交）。旧代码 archive 批次断言失败。见本条验证与复测。 |
| 2026-12-19 | Codex Work / S2 | BUG-004 | 待验收（未提交）。旧代码严格介质和非法路径两项失败。见本条验证与复测。 |
| 2026-12-19 | Codex Work / S2 | BUG-046 | 占用，Dev 定向复现与修复。 |
| 2026-12-19 | Codex Work / S2 | BUG-051 | 占用，Dev 定向复现与修复。 |
| 2026-12-19 | Codex Work / S2 | BUG-004 | 占用，Dev 定向复现与修复。 |
| 2026-12-19 | Codex Work / S2 | BUG-011 | 占用，Dev 定向复现与修复。 |
| 2026-12-19 | Codex Work / S2 | BUG-010 | 占用，Dev 定向复现与修复。 |
| 2026-12-19 | Codex Work / S2 | BUG-009 | 占用，Dev 定向复现与修复。 |
| 2026-12-19 | Codex Work / S2 | BUG-008 | 占用，Dev 定向复现与修复。 |
| 2026-12-19 | Codex Work / S2 | BUG-005 | 占用，Dev 定向复现与修复。 |
| 2026-12-19 | Codex Work / S2 | BUG-007 | 占用，Dev 定向复现与修复。 |
| 2026-12-19 | Codex Work / S2 | BUG-006 | 占用，Dev 定向复现与修复。 |
| 2026-12-19 | Codex（验收提交） | BUG-052 | 用户确认“052过了”，标记已修（`c682b94`）。本地提交修复与回归测试，未推送。 |
| 2026-12-18 | Codex + Codex Work | BUG-052 | 待验收（未提交）。旧代码复现同一崩溃，Work 修复后 81 项测试通过，隔离 Dev 开启 UI Automation 实测从长列表进入 4 项及空目录均正常。 |
| 2026-12-18 | Codex（S1 修复） | BUG-052 | 占用，先复现滚动后切换短目录时的可见范围查询，再验证刷新前后及空目录。 |
| 2026-12-18 | Codex（崩溃分析） | BUG-052 | 新增 S1，待修。2.0.1 两份转储和主日志确认详细信息视图在切换到短列表时计算可见范围崩溃。 |
| 2026-12-18 | Claude（2.0.2 · BUG-051 子会话） | BUG-051 | 查明原因，未改代码，状态改回 `待修`。企业微信 5.0.16 主程序 `WXWork.exe` 是 32 位（WOW64，未提权），读不到只在 64 位视图注册的代理，属 2.0.1 已列明的限制。明细写入证据和 A（新增 32 位代理）/ B（写明限制）/ C（注入，不建议）三种方案，待用户决定。 |
| 2026-12-18 | Claude（2.0.2 · BUG-051 子会话） | BUG-051 | 占用，开始查原因（先只读排查企业微信位数、对话框 API 与提权情况）。 |
| 2026-12-18 | Codex（Bug 区） | BUG-051 | 新增，待修。企业微信（WeCom）另存文件时仍弹出系统保存对话框。 |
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
| BUG-004 | 从 Outlook 复制附件 / 邮件后粘贴不能用 | S2 | PR-M10-6 | 已修（c8f5854） |
| BUG-005 | Miller 视图单击 ZIP 后左边一列图标全部消失 | S2 | PR-M9-17 | 已修（c8f5854） |
| BUG-006 | 工具页索引列表按行号移除，刷新同时点移除可能删错项 | S2 | PR-M9-10 | 已修（c8f5854） |
| BUG-007 | 工具页"添加文件夹…"失败时看不到错误提示 | S2 | PR-M9-11 | 已修（c8f5854） |
| BUG-008 | 部分图标名与实际字形不符（CSV 显示成列车，分栏显示成吃豆人） | S2 | PR-M9-6 | 已修（c8f5854） |
| BUG-009 | 切换语言后已打开的远程属性 / 网络浏览对话框残留旧语言 | S2 | PR-M9-3 | 已修（c8f5854） |
| BUG-010 | 波兰语数量词复数形式错误 | S2 | PR-M9-27 | 已修（c8f5854） |
| BUG-011 | 界面线程上的 `is_dir()` 可能碰到 UNC 路径而卡住界面 | S2 | PR-M8-1 | 已修（c8f5854） |
| BUG-012 | 窗口移到另一块显卡的屏幕时界面卡 0.1–0.9 s | S3 | PR-M10-1 | 待修 |
| BUG-013 | 手机 HEIC 照片冷缓存时首屏缩略图很慢 | S3 | PR-M10-2 | 待修（已剖析，需改缩略图调度，待用户决定） |
| BUG-014 | 低配（4 小核近似）多项性能超预算 | S3 | PR-M10-3 | 待修（需真实低配机复测） |
| BUG-015 | 键盘就绪与 Shell 右键菜单热启动略超预算 | S3 | PR-M10-4 | 待修（仍需安静桌面复测） |
| BUG-016 | 设置 → 开源许可页首次进入变慢 | S3 | PR-M10-7 | 待验收（未提交） |
| BUG-017 | 5000 项文件夹暖导航 p95 超 16 ms | S3 | PR-M8-14 | 待验收（随 BUG-024，未提交） |
| BUG-018 | 滚轮 / 触控板滚动顺滑度仍不如 RustyFiles | S3 | PR-M9-22 | 待修 |
| BUG-019 | 冷启动比 M8 慢约 15 ms（exe 变大，杀毒扫描） | S3 | PR-M9-33 | 待修（已分析，建议关闭，待用户决定） |
| BUG-020 | 首次运行 + 自动引导时 List 滚动 p99 略超 | S3 | PR-M9-30 | 待修（复测达标，建议关闭，待用户确认） |
| BUG-021 | 连接服务器对话框首次打开卡界面约 0.2 s | S3 | PR-M8-6 | 待验收（未提交） |
| BUG-022 | 文件夹加载中遮罩每次重绘 8–19 ms | S3 | PR-M8-10 | 待验收（未提交） |
| BUG-023 | 冷启动直接进 Git 仓库时 Git 徽标出现慢 | S3 | PR-M8-12 | 待验收（未提交） |
| BUG-024 | Git 仓库内 25k 项文件夹暖导航比关 Git 慢 | S3 | PR-M8-13 | 待验收（未提交） |
| BUG-025 | 空目录 / 错误页停留时切换字体，提示文字不更新 | S3 | PR-M9-5 | 待验收（未提交） |
| BUG-026 | 设置窗口文本框字体回退、中文字距偏宽 | S3 | PR-M9-7 | 待验收（未提交） |
| BUG-027 | 危险按钮（红底白字）对比度低于 4.5:1 | S3 | PR-M9-8 | 待验收（未提交） |
| BUG-028 | 信息条获得焦点时 tooltip 重复显示说明（Dev 控件页） | S3 | PR-M9-9 | 待验收（未提交） |
| BUG-029 | 设置项说明文字不换行，英文 / 大字号下被省略号截断 | S3 | PR-M9-13 | 待验收（未提交） |
| BUG-030 | 配置备份状态行末尾省略，长路径的文件名被截掉 | S3 | PR-M9-16 | 待验收（未提交） |
| BUG-031 | 网络路径错误文字与标签标题末尾多一个分隔符 | S3 | PR-M8-2 | 待验收（未提交） |
| BUG-032 | 压缩包面包屑盘符显示 `D:`，本地显示 `D:\` | S3 | PR-M8-3 | 待修（待用户决定：规格两处写法冲突） |
| BUG-033 | 超大 / 大图标视图的云徽标偏离图片 | S3 | PR-M8-4 | 待验收（未提交） |
| BUG-034 | 详细信息默认带"状态"列，开预览窗格时出现水平滚动条 | S3 | PR-M8-5 | 待修 |
| BUG-035 | 远程错误状态图标码点与规格不符 | S3 | PR-M8-7 | 待验收（未提交） |
| BUG-036 | 测试偶发：压缩包预览缓存测试受全局 ZIP 代码页影响 | S4 | PR-M9-1 | 待修 |
| BUG-037 | 测试偶发：FTP 丢弃会话测试握手超时 | S4 | PR-M9-2 | 待修 |
| BUG-038 | 测试偶发：appearance 测试读 settings.json 得到 NotFound | S4 | PR-M9-19 ①、PR-M9-26 | 待修（与 BUG-002 同源） |
| BUG-039 | 测试偶发：nav_completion 启动时序（钩子早于状态就绪） | S4 | PR-M9-20、PR-M9-24 | 待修（M10.0 修过同文件的并行竞态，先核） |
| BUG-040 | 测试偶发：设置窗口控件库键盘测试 | S4 | PR-M9-21 | 待修 |
| BUG-041 | 测试偶发：自定义强调色测试等主题事件超时 | S4 | PR-M9-23 | 待修 |
| BUG-042 | 测试偶发：引导页 reduced_motion 测试读不到过渡事件 | S4 | PR-M9-25 | 待修 |
| BUG-043 | 真实 FTP / FTPS / SFTP 服务器集成测试没跑 | S4 | PR-M8-16 | 待修（需下载测试服务器，先问用户） |
| BUG-044 | 正式版设置"开机启动"说明写着"OrielFolder Dev" | S3 | 用户报告 2026-12-16（截图） | 已修（18a05ff） |
| BUG-045 | 详细信息视图点列头切换升降序会卡，快速点第二次有时不变 | S2 | 用户报告 2026-12-16 | 已修（18a05ff） |
| BUG-046 | 已设为默认文件管理器，微信「在文件夹中显示」仍无法打开 OrielFolder | S2 | 用户报告（2026-12-17） | 已修（c8f5854，加速版复测通过） |
| BUG-047 | 设置界面翻页帧率很低、严重卡顿，「外观」页面卡死 | S2 | 用户报告（2026-12-17） | 已修（5c2647e） |
| BUG-048 | OrielFolder 运行一段时间后内存占用极高，且频繁写入磁盘 | S3 | 用户报告（2026-12-17） | 已修（181133f） |
| BUG-049 | 紧凑保存和打开框未实时跟随外观和浏览设置 | S3 | 用户报告 2026-12-18 | 已修（582c344） |
| BUG-050 | 紧凑框「当前文件夹」空闲时有选中色，移入标题栏后悬停残留 | S3 | 用户实测 2026-12-18 | 已修（582c344） |
| BUG-051 | 企业微信（WeCom）另存文件时仍弹出系统保存对话框 | S2 | 用户报告 2026-12-18 | 已修（c8f5854） |
| BUG-052 | 详细信息视图向下滚动后打开项目较少的文件夹会闪退 | S1 | 用户报告 2026-12-18 | 已修（c682b94） |
| BUG-053 | 增强接管定位文件时等待较长 | S3 | 用户报告 2026-12-19 | 已修（c8f5854） |
| BUG-054 | 外部打开文件夹或定位文件后主窗口仍在后台 | S2 | 用户报告 2026-12-19 | 已修（c8f5854） |
| BUG-055 | Dev 版接管打开和保存对话框后，正式版只提示“其他应用”且无法切换 | S2 | 用户报告 2026-12-20 | 已修（`7ed4f1a`） |
| BUG-056 | 一键更新时对话框代理 DLL 正被其他应用加载，覆盖失败导致更新回滚 | S2 | 2.0.1 发布遗留风险（2.0.3 区 2026-12-21 登记） | 已修（`c98e928`） |
| BUG-057 | 预览音频 / 视频文件时程序闪退 | S1 | 用户复测 IMP-007 时发现 2026-12-21 | 已修（eaa0bbc） |
| BUG-058 | iCloud 云盘文件夹里删除文件失败（0x8007017B，云同步提供程序不支持） | S2 | 用户报告 2026-12-21（验收 IMP-010 时发现） | 已修（d4b7186） |
| BUG-059 | 7z 压缩包不能像 ZIP 一样在 OrielFolder 里直接打开，双击会跳到资源管理器（RAR 一起支持） | S2 | 用户报告 2026-12-22 | 待修 |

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

- **已发布**　[v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)（2026-12-20，发布提交 f4a5a97，实现 c8f5854），已核对中英文正文。用户批准纳入发布，未实测项仍待复核。
- **严重**：S2　**来源**：PR-M10-6（M10.7 手测 06-052，用户原话"不重要，放到正式版之后在解决"）　**状态**：已修（c8f5854；用户 2026-12-21 验收通过）
- **现象**：从经典 Outlook 复制附件或邮件（Ctrl+C）后在 OrielFolder 里粘贴，"整个都不能运行"；测试实例日志里没有粘贴相关的错误记录。只含虚拟文件的拖放按 M4.6 偏差 5 本来就拒绝。
- **复现**：经典 Outlook 选中一封带附件的邮件 → 选附件 Ctrl+C（或选邮件本身 Ctrl+C）→ OrielFolder 某文件夹 Ctrl+V。
- **期望**：附件 / 邮件（.msg）粘贴为文件，重名自动编号，防路径穿越。
- **影响**：用经典 Outlook 的用户。
- **修法提示**：先查 Outlook 来源下 `CF_FILEGROUPDESCRIPTORW` / `FileContents` 的实际格式（IStream / HGLOBAL、lindex），以及粘贴命令是否把虚拟文件剪贴板识别为可粘贴。修时需用户用真实 Outlook 手测（不碰用户自己的 Office 进程）。

- **原因（2026-12-19，Codex Work）**：复制虚拟附件时，旧实现仅识别宽字符描述符，且只发一次组合介质请求。严格匹配单一介质的模拟源会拒绝，复合存储邮件也没有写出路径。未取真实 Outlook 数据，用户实例具体命中哪种条件待确认。
- **修复说明（Dev，未提交）**：oriel-shell/src/clipboard.rs 支持 W/A 描述符，按原索引分别尝试流、全局内存和复合存储，再兼容旧组合请求。仅单项允许 -1。复用 location.rs 导出的安全路径检查，拦截重解析点、设备名和数据流，独占新建，失败仅清理本次创建的文件。
- **验证与复测**：旧代码严格介质和非法路径两项失败。clipboard::tests 6 项通过，含真 COM 合成数据、读回 .msg 内部流、同名编号和原件不变。未操作 Office，待用经典 Outlook 分别复制单封邮件、多个附件并重复粘贴。
- **GitHub 更新说明（草稿）**：改进了从 Outlook 等应用粘贴虚拟附件和邮件的兼容性，支持更多数据格式，重名时保留原文件并自动编号。


### BUG-005 Miller 视图单击 ZIP 后左边一列图标全部消失

- **已发布**　[v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)（2026-12-20，发布提交 f4a5a97，实现 c8f5854），已核对中英文正文。用户批准纳入发布，未实测项仍待复核。
- **严重**：S2　**来源**：PR-M9-17（M9.12 用户人工检查，既有问题）　**状态**：已修（c8f5854；用户 2026-12-21 验收通过）
- **现象**：Miller 列视图单击 ZIP 打开压缩包后，ZIP 所在文件夹那一列的文件夹 / 文件图标全部消失，2 s 后仍不恢复；继续点 `archive-root` 后上一列同样无图标。ZIP 本身可正常浏览。
- **复现**：Miller 视图 → 进入含 ZIP 的文件夹 → 单击 ZIP。
- **期望**：上一列图标保持显示。
- **影响**：Miller 视图浏览压缩包的所有用户。
- **修法提示**：查当前位置变为 `archive://` 时本地列图标请求被跳过 / 作废的原因；补"进入压缩包后上一列仍有图标"回归测试。证据 `D:/codex/m9-work912/probe/`。

- **原因（2026-12-19，Codex Work）**：当前位置切到 archive:// 后，外层判断直接跳过整批图标，Miller 无机会为本地父列规划请求。
- **修复说明（Dev，未提交）**：oriel-ui/src/pane/shell.rs 在虚拟位置继续调用 Miller 的逐列筛选，保留对虚拟路径的隔离。
- **验证与复测**：旧代码 archive 批次断言失败。修后入口及 views/miller/tests.rs 双列请求测试通过，批次只含本地父列。未测桌面，待以系统图标单击 ZIP 再进内层目录。
- **GitHub 更新说明（草稿）**：修复在分栏视图浏览 ZIP 时左侧文件夹图标消失的问题，进入压缩包后仍会加载本地列图标。


### BUG-006 工具页索引列表按行号移除，刷新同时点移除可能删错项

- **已发布**　[v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)（2026-12-20，发布提交 f4a5a97，实现 c8f5854），已核对中英文正文。用户批准纳入发布，未实测项仍待复核。
- **严重**：S2　**来源**：PR-M9-10（源码审查，未并发复现）　**状态**：已修（c8f5854；用户 2026-12-21 验收通过）
- **现象**：设置 → 工具页的索引根目录 / 排除路径列表，在状态通知刷新列表的同时点"移除"，按行号从最新列表移除，可能删掉另一项。
- **复现**：难手动复现；需测试钩子让刷新与移除交错。
- **期望**：移除的永远是用户点的那一项。
- **修法提示**：按路径值移除；补"刷新与移除交错"回归测试。

- **原因（2026-12-19，Codex Work）**：按钮保存的是行号，刷新后同一行号可能已指向其他路径，读取与写回也存在时间差。
- **修复说明（Dev，未提交）**：settings_window/actions.rs 取按钮所显示的路径，oriel-core/src/settings/changes.rs 在一次设置更新内匹配与写入，已移除的目标不再操作。settings_window.rs 重建工具页时取消未完成的按压。
- **验证与复测**：原逻辑在列表重排后选中第 0 行而非第 1 行。最终测试使用实际控件与 SettingsStore，覆盖根目录、排除项重排和再次移除，均通过。未实测桌面并发，待在刷新时移除并核对列表。
- **GitHub 更新说明（草稿）**：修复索引列表刷新时可能移除其他文件夹的问题，移除操作会核对所选路径。


### BUG-007 工具页"添加文件夹…"失败时看不到错误提示

- **已发布**　[v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)（2026-12-20，发布提交 f4a5a97，实现 c8f5854），已核对中英文正文。用户批准纳入发布，未实测项仍待复核。
- **严重**：S2　**来源**：PR-M9-11（源码审查）　**状态**：已修（c8f5854；用户 2026-12-21 验收通过）
- **现象**：工具页文件夹选择器失败时只写日志，错误信息条挂在常规页，工具页看不到。
- **复现**：让选择器失败（如选一个无权限 / 不存在的路径，或测试钩子注入失败）。
- **期望**：在工具页（或设置窗口顶层）显示错误。
- **修法提示**：信息条按所在页显示，补失败路径测试。

- **原因（2026-12-19，Codex Work）**：选择器错误只在常规页追加，工具页看不到。
- **修复说明（Dev，未提交）**：settings_window.rs 与 settings_window/actions.rs 记录触发按钮，在对应按钮下插入并滚动显示本地化提示，处理 COM 未就绪，取消或成功后清除提示。
- **验证与复测**：原工具页提示缺失断言失败。修后实际卡片布局中的警告行可见，测试通过。未触发真实系统选择器错误，待在工具页复测失败和取消。
- **GitHub 更新说明（草稿）**：修复工具页添加文件夹失败时看不到错误提示的问题，提示会显示在对应按钮下。


### BUG-008 部分图标名与实际字形不符

- **已发布**　[v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)（2026-12-20，发布提交 f4a5a97，实现 c8f5854），已核对中英文正文。用户批准纳入发布，未实测项仍待复核。
- **严重**：S2　**来源**：PR-M9-6（继承 v1 旧数据）　**状态**：已修（c8f5854；用户 2026-12-21 验收通过）
- **现象**：Remix 图标包 CSV 显示为列车 / Wi-Fi，Tabler 分栏显示为吃豆人。
- **复现**：设置 → 外观 → 图标包选 Remix，看 CSV 文件图标；选 Tabler，看分栏按钮。
- **期望**：图标与名称语义一致。
- **位置**：`iconpack/glyphs.rs:62`（Remix table-fill=U+F1B2 实为 subway-wifi-fill）；`iconpack.rs:91`（Tabler split_view=U+EEBC 实为 pacman）。
- **修法提示**：按字体实际码点核对全部名称映射；保留资源许可证与旁置加载方式。

- **原因（2026-12-19，Codex Work）**：旧版码点与附带字体不符，例如 Remix 的 F1B2 是列车，Tabler 的 EEBC 是吃豆人。Phosphor 多个结构图标也不匹配。
- **修复说明（Dev，未提交）**：oriel-core/src/iconpack.rs、iconpack/glyphs.rs 按自带字体修正名称和结构码点，未改字体、许可或加载方式。Remix 的 java-fill 缺同名字形，保留 file-code-fill 回退。
- **验证与复测**：Remix 和 Phosphor 旧值分别复现失败。appearance 两项通过。核对 TTF cmap/post，Remix 82 项除上述回退、Tabler 100 项均同名。Phosphor 无可用 post 名称，使用本地字形图逐项查看 89 项及结构常量。待在 Dev 切换三包复测 CSV、分栏、光盘、回收站。
- **GitHub 更新说明（草稿）**：修复部分图标包显示错误图形的问题，例如 CSV 文件显示列车、分栏按钮显示吃豆人。


### BUG-009 切换语言后已打开的远程属性 / 网络浏览对话框残留旧语言

- **已发布**　[v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)（2026-12-20，发布提交 f4a5a97，实现 c8f5854），已核对中英文正文。用户批准纳入发布，未实测项仍待复核。
- **严重**：S2　**来源**：PR-M9-3（源码审查）　**状态**：已修（c8f5854；用户 2026-12-21 验收通过）
- **现象**：远程属性对话框，以及网络浏览对话框里已生成的搜索 / 数量 / 错误状态文字，切换语言后仍是旧语言（通用标题 / 字段已更新）。
- **复现**：打开远程属性或网络浏览对话框 → 设置里切换语言。
- **期望**：所有文字即时换成新语言。
- **修法提示**：页面保存状态事实 / 错误键，语言代号变化时重建文字。

- **原因（2026-12-19，Codex Work）**：远程属性缓存了已翻译的窗口内容，网络浏览的后台结果也携带生成时的文字。
- **修复说明（Dev，未提交）**：window/remote.rs 仅保留属性数据，语言切换后重新生成窗口内容。dialogs.rs 更新只读值，network.rs 保存状态键和数量，显示时按当前窗口语言格式化。
- **验证与复测**：原属性未标记刷新，网络状态保留英文。两项回归通过，含标题、字段、文件夹类型及共享数。未连接真实服务器，待保持两个对话框分别打开并切换语言，检查搜索、数量和错误。
- **GitHub 更新说明（草稿）**：修复切换语言后远程属性和网络浏览仍显示旧语言的问题，包括后台查询返回的数量与错误信息。


### BUG-010 波兰语数量词复数形式错误

- **已发布**　[v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)（2026-12-20，发布提交 f4a5a97，实现 c8f5854），已核对中英文正文。用户批准纳入发布，未实测项仍待复核。
- **严重**：S2　**来源**：PR-M9-27　**状态**：已修（c8f5854；用户 2026-12-21 验收通过）
- **现象**：数量词只有单数 / 复数两个键，波兰语 2–4 用错形式（"2 elementów" 应为 "2 elementy"）；将来俄语等同样。
- **期望**：按 CLDR 复数类别（one / few / many / other）选键。

- **原因（2026-12-19，Codex Work）**：数量词只有单数和通用复数两种选择，波兰语 2–4 等整数错误地套用属格复数。
- **修复说明（Dev，未提交）**：strings.rs、strings/{preview,workspaces,ops}.rs、pane/status.rs、file_dialog_picker/paint.rs 和十语目录加入 few 变体。按整数规则选择波兰语 one、few、many（沿用复数键），其他语言保留原选择方式。部分波兰语提示调整为不依赖数字变格的表达。
- **验证与复测**：旧代码复现 2 elementów。修后目录 13 项和波兰语数量回归通过，覆盖 1、2–4、12–14、22、102、112、千分位、标签页和回收站。待切波兰语复测列表与预览。
- **GitHub 更新说明（草稿）**：修复波兰语项目数和标签页数的复数形式，例如现在显示“2 elementy”和“12 elementów”。


### BUG-011 界面线程上的 `is_dir()` 可能碰到 UNC 路径而卡住界面

- **已发布**　[v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)（2026-12-20，发布提交 f4a5a97，实现 c8f5854），已核对中英文正文。用户批准纳入发布，未实测项仍待复核。
- **严重**：S2（UNC 不通时可能卡死界面数秒）　**来源**：PR-M8-1（未测）　**状态**：已修（c8f5854；用户 2026-12-21 验收通过）
- **现象**：`window/split.rs:320`（右窗格路径，可能是 UNC）、`split.rs:84`（`USERPROFILE`，可能被重定向）、`split.rs:79`（`SystemDrive`）、`window/instance.rs:221`（解析后的 `shell:` 文件夹）在界面线程调 `is_dir()`。
- **复现**：设置分割视图右侧启动路径为一个不通的 UNC 路径 → 打开分割视图 / 启动。
- **期望**：界面不卡，路径检查走加载器后台线程（同地址栏）。

- **原因（2026-12-19，Codex Work）**：当前 split.rs 的右侧启动路径、用户目录及系统盘已交由加载器验证。instance.rs 对已知文件夹仍使用默认验证并同步调用 is_dir，重定向时有阻塞风险。
- **修复说明（Dev，未提交）**：window/instance.rs 用 KF_FLAG_DONT_VERIFY 获得路径，只排除空值，由既有加载器检查可用性。未改 split.rs。
- **验证与复测**：旧逻辑提前拒绝离线替身路径，修后缺失路径可交给加载器，空值拒绝；已知目录测试通过。未访问断网共享或测延时，待在重定向环境验证 shell: 和分栏启动。
- **GitHub 更新说明（草稿）**：减少打开重定向的系统文件夹时界面等待网络响应的情况，目录可用性由后台检查。


### BUG-012 窗口移到另一块显卡的屏幕时界面卡 0.1–0.9 s
- **严重**：S3　**来源**：PR-M10-1（M10.5 跨显卡测试；用户"记入正式版后修 (推荐)"）　**状态**：待修
- **现象**：窗口移到另一块显卡驱动的屏幕后，界面线程同步重建显卡设备（WM_MONITOR → rebuild_gpu → recover），期间界面无响应：到 RTX 4060 屏 538–870 ms，到 Intel 屏 130–203 ms。
- **复现**：混合显卡笔记本，外接屏接集显口 → 把窗口在内外屏之间拖动。
- **期望**：切屏不卡（≤ 一两帧）。
- **修法提示**：后台线程建设备，建好前继续用旧设备跨显卡呈现。**属渲染 / 线程层，修前先问用户。** 复测切屏、退出；**本机不做真实 TDR**。证据 `D:\codex\m10-5\cross\`。

### BUG-013 手机 HEIC 照片冷缓存时首屏缩略图很慢
- **严重**：S3　**来源**：PR-M10-2　**状态**：待修（已剖析，需改缩略图调度，待用户决定）
- **现象**：128 个可见 HEIC 缩略图冷缓存本机 1258.9 ms、4 小核近似 3028.7 ms（预算 150）；合成 12 MP JPEG 本机 335.7 ms（M10.7 配对两边都约 260–270，非回归）。
- **复现**：清缩略图缓存 → 打开 `D:\project\09`（只读）用大图标视图。
- **修法提示**：先剖析 HEIC 路径（是否用内嵌缩略图 / 预览图、HEVC 解码次数与线程）；不动线程模型的改法直接做，需要改缩略图线程模型时先问。
- **剖析（2026-12-22，Claude，没有改代码；用 `thumb-probe` 的程序自有解码路径，只读样本，测时后台有编译负载）**：128 张首屏照片里，
  93 张有内嵌缩略图，已经直接用内嵌图，单线程每张约 9–15 ms；另外 35 张没有可用的内嵌图（多为手机截图类，1 张为 4800 万像素），
  只能把整张图的 18–54 个分块全部解码，单线程每张约 117 ms，最大的一张约 1.0 s。这 35 张占总耗时约八到九成。
- **单张各段（单线程中位，整图 1320×2868，96 px）**：打开文件 0.2 ms、解析 0.2 ms、读数据 1.3 ms、系统 HEVC 解码约 112 ms、颜色转换与缩小 3.2 ms。
  每个线程的解码器只建一次；没有发现重复读文件、重复解析或重复解码。读取和转换加起来不到 5%，所以不动线程模型的改法省不出明显时间，没有改。
- **为什么到不了 150 ms**：128 张的纯解码量合计约 6 s（单线程），8 个线程理想分摊也要约 0.8 s。
- **需要用户决定的方案**：
  1. **先显示便宜的**（建议）：有内嵌图的先解，整图解码的排后面。估计多数照片约 0.2–0.3 s 出现，最后一张的时间不变。属于调度改动，解码结果和清晰度不变。
  2. **显卡硬件解码**：整图可能快很多，但涉及显卡设备、驱动差异和同时解码数量限制，风险高，暂不建议。
  3. 保持现状，作为已知代价关闭。
- **未验证**：没有重新测整个程序从打开文件夹到首屏补齐的总时间；上面的估计是按单张耗时推算的。
- **复测方法**：`python -X utf8 D:\project\Orielfolder\work\s3-fixes\tools\heicgroup.py <thumb-probe.exe> 40 96 1`（需要带分段计时的隔离版 `thumb-probe`，在 `build\s3\bug022\target\release\examples\`）。

### BUG-014 低配（4 小核近似）多项性能超预算
- **严重**：S3　**来源**：PR-M10-3　**状态**：待修（需真实低配机复测）
- **现象**：同机限制 4 个小核时，冷启动到列表、键盘就绪、5k 暖导航、Miller / 详细视图滚动、合成冷缩略图与磁盘缓存热缩略图、Shell 右键菜单超预算（数据见 M10 prd "M10.5 补测结果" L 列）。
- **修法提示**：真实低配机器复测再定；逐项剖析涉及底层先问。
- **处理结论（2026-12-22，Claude / 2.0.3 · S3 批修区）**：没有改代码。原数据是在高性能机上限制 4 个小核得到的近似值，不能代表真实低配机；本机没有可用的低配设备，继续在这台机器上测不会给出新结论。
- **本轮相关改动**：BUG-024（大文件夹 Git 状态改为按可见行计算）和 BUG-022（加载转圈降频）减少了界面线程的工作，对低配机应有帮助，但没有在低配机上测过。
- **需要什么**：一台真实的 4 核低压或更低的机器，接电、关掉后台下载，用 Dev 版跑 `tools/perf` 的冷启动、5k 暖导航、滚动、缩略图和右键菜单五项，再逐项判断。涉及渲染或线程的改法先问用户。

### BUG-015 键盘就绪与 Shell 右键菜单热启动略超预算
- **严重**：S3　**来源**：PR-M10-4　**状态**：待修（仍需安静桌面复测）
- **现象**：键盘就绪 261.5 ms（250）；Shell 右键菜单热启动 326.5–359.3 ms（300）；当时后台忙、充电器功率不足。M10.7 配对未复现。
- **修法提示**：安静、充电正常时复测，仍超再查。
- **复测（2026-12-22，Claude，普通桌面，接电、电量 100%，没有编译在跑；但后台 CPU 仍约 17–25%，电源计划为「平衡」，达不到「安静」，所以下面的数字只供参考，不作最终结论）**：
  - **键盘就绪**：当前代码 15 次，中位 310.8 ms、p95 338.6（预算 250）。同时交替对比旧版（各 15 次，中位）：12-19 的 Dev 321.8、12-21 的 Dev 319.7、当前 314.6 ms，**没有变慢**。
    同一轮里进入 main 前就占约 90 ms，首列表 221–230 ms，也比 M10 时的约 172 ms 慢，说明这台机器现在整体偏慢。
  - **Shell 右键菜单（热启动 14 次）**：全部中位 358.7 ms（预算 300）。空白处 132 ms，达标；文件上 403 ms、最大 1288 ms，其中约 327 ms 是系统和第三方扩展在建菜单（`build_ms`），本程序自己的部分约 66 ms。
  - **应用菜单**：中位 40.9 ms，达标（预算 50），最大 120.7 ms。
- **看到的线索（没有改）**：首帧到键盘就绪约 90 ms；其中启动收尾结束到开始建地址栏之间约有 36 ms 空档，建地址栏约 15 ms。安静条件下仍超时，可以先从这段的先后顺序查起。
- **结论**：没有变慢；是否真的超预算，要在安静的桌面上再测一次才能定。没有改代码。
- **复测方法**：关掉同步盘、浏览器等后台程序，接电，电源计划选「最佳性能」，然后：
  `python -X utf8 D:\project\Orielfolder\work\s3-fixes\tools\startpair.py <输出目录> 15 <5000 项文件夹> 当前=<exe>`；`tools\perf\context-menu.ps1 -Rounds 6 -Exe <exe>`。

### BUG-016 设置 → 开源许可页首次进入变慢
- **严重**：S3　**来源**：PR-M10-7（未超预算，观察）　**状态**：待验收（未提交）
- **现象**：首次进入 9.7–15.9 ms（base 2.8–5.5，预算 16）；回访不变。可能是 M10 新增依赖使许可列表变长，或首次排版 / 加载 `third-party.json`。
- **修法提示**：剖析首次进入耗时分布；低配机上更可能超。
- **原因（2026-12-22，Claude 桌面实测 / Codex 分段计时）**：清单和正文在打开设置后约 1 秒就已在后台读好，不是原因。首次进入时，界面线程要先把显示许可正文的系统文本框显示出来（`ShowWindow` 约 5–6 ms），再画页面；另外每次进入都重复摆放一次位置（沙箱测约 0.9 ms）。
- **修复说明**（Codex 写代码，Claude 审查 / 实测，Dev，未提交）：首次进入先画出页面，下一轮消息马上显示正文文本框；尺寸没变就不再重复摆放。没有新增线程、定时器或状态。改 `settings_window/opensource_page/text_view.rs`、`settings_window.rs`、`edit.rs`，测试在 `oriel-app/tests/settings_window.rs`。
- **桌面配对（同条件交替各 5 次，中位 / 最大）**：首次进入 8.9 / 13.3 → **2.4 / 8.5 ms**；正文文本框在进入后约 9.2 ms（最大 17.4）出现，和以前页面整体出现的时间差不多；再次进入 10.5 → 9.3 ms，不变。
- **已知剩余**：系统文本框本身的显示耗时（约 5 ms）还在，只是不再拖住首帧；再次进入时仍包含这一段，仍在 16 ms 预算内。
- **验证**：新测试在旧代码上先失败（重复摆放 1 次；首帧仍显示文本框 6.1 ms），修后真实窗口测试 1/1、`settings_about` 3/3、相关单元测试 14/14；覆盖文本框出现前按 Tab 焦点不丢、切走后焦点请求取消、正文 / 选中 / 滚动位置恢复；fmt、clippy（-D warnings）、两种 cargo check 通过。直接打开该页的截图正常。
- **未验证**：读屏、快速连续切页的手感没有人工试过；低配机没有测。
- **用户复测**：打开设置后点「开源许可」，页面应立即出现，正文不应闪烁或空白；选几条许可、滚动正文，切到别的页再切回，选中项和滚动位置应保留；刚进入就连按 Tab，焦点能走到正文里。
- **GitHub 更新说明（草稿）**：
  - 中文：设置里的「开源许可」页首次打开更快。
  - English: The Open source licenses page in Settings opens faster the first time.

### BUG-017 5000 项文件夹暖导航 p95 超 16 ms
- **严重**：S3　**来源**：PR-M8-14　**状态**：待验收（随 BUG-024，未提交）
- **现象**：M10.0 改过 `git/mod.rs`、`pane/model.rs` 后桌面配对 p95 head 17.9 / base 21.7 ms，仍 > 16；M10.7 配对本机本次 11.8 / 10.7 达标，M10.5 最大 17.0。
- **修法提示**：先剖析导航 / Git 应用热点再最小修复；多跑几轮看是否只是负载波动。
- **2026-12-22 复测（Claude，普通桌面，交替 8 轮，后台 CPU 约 39%，没有单独改代码）**：标准夹具 `build/fs-bench/5000` 暖导航帧 p95：BUG-024 修复前 11.1 ms、修复后 12.1 ms，
  都低于 16 ms 预算，两者差别在波动范围内。在有改动的 Git 仓库里打开 5,000 项文件夹，p95 由 27.1 ms 降到 15.6 ms，这部分超预算来自 BUG-024 的原因，已随它修好。
- **结论**：标准条件下已达标；之前 17–21.7 ms 的记录有负载波动，仓库内的部分由 BUG-024 解决。低配机的情况归 BUG-014。
- **GitHub 更新说明（草稿）**：与 BUG-024 合并成一条，不单独写。

### BUG-018 滚轮 / 触控板滚动顺滑度仍不如 RustyFiles
- **严重**：S3　**来源**：PR-M9-22（用户"好一些先这样吧，暂时定位稳定版后修改"）　**状态**：待修
- **现象**：已按 vblank 出帧、Hermite 曲线，用户对比 RustyFiles 仍觉得不够顺；帧间隔 p50 5.17 ms（之前 4.45）。
- **修法提示**：新包重录视频 / 滚轮记录量化差距；评估每格距离、曲线时长、惯性；waitable swap chain 降一帧延迟（**呈现路径属底层，先问**）。证据 `D:/codex/m9-work913/video/`。

### BUG-019 冷启动比 M8 慢约 15 ms
- **严重**：S3　**来源**：PR-M9-33（M9.18 部分修复）　**状态**：待修（已分析，建议关闭，待用户决定）
- **现象**：首列表 156.9 → 171.9 ms：进入 main 前 +8.9 ms 是杀毒按 exe 大小扫描（约 5.4 ms/MB），main 后 +3.9 ms。键盘就绪已回到基线。
- **修法提示**：继续压 exe 体积（UIA、设置窗口、引导、十语目录）；其余视为已知代价。
- **分析（2026-12-22，Claude，没有改代码）**：Dev exe 11.5 MB，其中代码段 9.21 MB、只读数据 1.78 MB、可写数据 0.21 MB、资源 0.11 MB。
  代码段里本程序界面约 3.1 MB，Rust 标准库约 2.6 MB，SSH / FTP 约 1.02 MB，完整正则引擎约 0.43 MB；十语目录、图标都在只读数据和资源里，压不出大头。
- **唯一找到的单项较大空间**：完整正则引擎只由 FTP 库 `suppaftp` 的默认选项带入。隔离副本里换成轻量版后，exe 从 11.51 MB 降到 10.55 MB（少 951,296 字节）。
  交替冷启动 25 轮：进入 main 前 100.5 → 98.1 ms，首列表 234.9 → 230.4 ms，差别在波动范围内（后台 CPU 约 37%）。
  代价是要长期自己维护一份改过的 `suppaftp`，所以没有采用。
- **main 之后**：到首列表约 134 ms。到开始建窗口约 19 ms（设置、文字预热、系统组件初始化、主题）；其余主要是系统初始化软件画图目标（39–45 ms）、
  首帧绘制（约 35 ms）、建主窗口（约 8 ms）。没有找到可以推到首帧后的本程序工作；再往下省就要改底层画图方式，用户在 BUG-022 已决定不改底层。
- **结论**：剩余为已知代价，建议关闭；是否为约 4 ms 维护改过的 FTP 库，留到最后一起问用户。
- **复测方法**：`python -X utf8 D:\project\Orielfolder\work\s3-fixes\tools\startpair.py <输出目录> 25 <文件夹> 改前=<exe> 改后=<exe>`。

### BUG-020 首次运行 + 自动引导时 List 滚动 p99 略超
- **严重**：S3　**来源**：PR-M9-30（观察）　**状态**：待修（复测达标，建议关闭，待用户确认）
- **现象**：沙箱测得 4.31 / 4.50 ms（预算 4）；普通桌面日常 p99 3.49。
- **修法提示**：普通桌面按首次运行 + 自动引导条件复测，仍超再查。
- **复测（2026-12-22，Claude，普通桌面，接电、电量 100%，后台 CPU 约 17–25%，没有编译在跑）**：同一程序、同一 5000 项文件夹、List 视图，首次运行 + 自动引导和日常各 6 轮交替。
  - 首次运行 + 引导：p99 中位 **3.26 ms**、最大 3.44 ms（每轮都确认引导确实出现）。
  - 日常：p99 中位 3.35 ms、最大 3.51 ms。
- **结论**：12 轮全部低于 4 ms 预算，首次运行也不比日常慢，没有复现。原来的 4.31 / 4.50 ms 是在沙箱里测的；今天早些时候 Codex 同时编译时，日常也会到 4.33 ms，说明超标来自外部负载。没有改代码，**建议关闭**。
- **复测方法**：`python -X utf8 D:\project\Orielfolder\work\s3-fixes\tools\scroll020.py <输出目录> <exe> 6`。

### BUG-021 连接服务器对话框首次打开卡界面约 0.2 s
- **严重**：S3　**来源**：PR-M8-6　**状态**：待验收（未提交）
- **现象**：远程操作后第一次打开连接对话框阻塞界面 177–231 ms（预算 16）；之后 24–97 ms。
- **修法提示**：首帧后预热控件（comctl32、组合框、字体），或按页懒建。
- **原因（2026-12-22，普通桌面逐段打点）**：打开时要在界面线程一次建完约 27 个系统原生控件。建控件约 130–180 ms（两个下拉框最贵），设字体 20–28 ms，
  显示窗口 40–70 ms，测量和宿主窗口约 20 ms，其余是逐个填内容和显隐。读取已保存连接不在这段时间里。这台机器建系统控件本来就偏慢（单独的测试程序里一个下拉框也要 10 ms 以上）。
- **否决的做法**：启动后空闲时预建隐藏对话框。首次打开能降到 123 ms，但每次启动都多占界面约 750 ms、最长一步 104 ms，不用这个功能的人也要付，所以没有采用。
  `WM_SETFONT` 不立即重绘、去掉父窗口通知也试过，没有收益。
- **修复说明**（Claude 剖析 / 审查 / 实测，Codex 写代码）：改 `crates/oriel-ui/src/window.rs`、`window/popup.rs`、`window/dialogs.rs`、`window/remote.rs`、`window/remote/hooks.rs`。
  侧边栏空白处右键的菜单显示后，如果里面有「连接服务器」，就趁菜单开着每 25 ms 准备一步；选中后补齐剩下的并显示。取消菜单、选别的命令或关窗口都会停止并销毁草稿。
  主题、语言、缩放变了就丢弃重建；填过内容的对话框不复用。启动时不做任何准备。
- **实测（同一程序交替 5 轮，后台 CPU 约 40–50%，中位）**：直接打开（等于修复前）首次 335 ms、第二次 255 ms；菜单停留 0.3 秒后选 231 / 124 ms；停留 0.8 秒后选 **145 / 60 ms**。
- **已知剩余**：仍高于 16 ms 预算。菜单停留期间，建两个下拉框的那两步各约 100 ms 和 66 ms（其余多在 10 ms 左右），菜单高亮可能短暂跟手慢一下。
  从地址栏输入 `sftp://` 或编辑已有连接打开时，耗时不变。要彻底消除，需要把对话框改成自绘控件，属于大改。
- **验证**：新增测试在上一版代码上先失败 3 项（启动安排预建、取消后草稿仍在、菜单显示后没有准备），修后 `window::dialogs::`、`window::remote::`、`window::network::` 共 10/10；
  fmt、oriel-ui clippy、`cargo check -p oriel-app`（含 `--features release`）通过。**未验证**：读屏、键盘手感和菜单期间切主题 / 语言没有人工试过。
- **复测步骤**：
  1. 在侧边栏空白处右键，停约 1 秒，点「连接服务器」，对话框应明显比以前快出现；关闭后再来一次应更快。
  2. 右键后按 Esc、点别处、选「浏览网络」，都应正常，不应冒出隐藏或空白窗口。
  3. 对话框里按 Tab 依次走一遍，切换协议和「SSH 密钥」登录方式，字段显隐、默认按钮、Esc 都和以前一样。
- **GitHub 更新说明（草稿）**：
  - 中文：加快了从侧边栏菜单打开「连接服务器」的速度。对话框会在菜单打开时提前准备，不影响启动。
  - English: Opening "Connect to server" from the sidebar menu is faster. The dialog is now prepared while the menu is open, with no cost at startup.

### BUG-022 文件夹加载中遮罩每次重绘 8–19 ms
- **严重**：S3　**来源**：PR-M8-10（M8.7 既有）　**状态**：待验收（未提交）
- **现象**：加载态遮罩约 7 次/s 重绘，每次 8–19 ms；等不通的 UNC 时帧 p99 ≈ 18 ms。
- **修法提示**：缓存静态加载层，只重绘转圈区域。
- **原因**：2026-12-22 在普通桌面实测（等不通的 UNC，详细信息 / 分栏各 3 轮，逐段打点）：显卡设备就绪后，整窗重画一帧约 1.1 ms，并不慢。
  慢帧（中位 13–15 ms，最大 39 ms）只出现在显卡就绪之前（首帧后约 0.7 s）用软件目标画图的阶段；其中绑定窗口画布和开始绘制约 10 ms，
  结束绘制 3–4 ms，命令录制只有约 0.3 ms。转圈定时器固定 20 ms 触发一次，软件阶段界面线程因此一直忙于重画。登记时设想的「只重画转圈区域」不是瓶颈所在。
- **修复说明**（2026-12-22，Claude 剖析 / 审查，Codex 写代码）：改 `crates/oriel-ui/src/pane/navigate.rs`、`pane/state.rs`。`loading_tick`
  按当前渲染目标选间隔：显卡目标仍为 20 ms，软件目标改为 90 ms，正好每次转过一个圆点。显示加载态的 150 ms 延迟、停止时机、渲染和线程都没改。
- **用户决定（2026-12-22）**：「没必要改底层，就先这样」，不改底层画图方式。**已知剩余**：显卡就绪前单帧耗时不变（中位 13–15 ms），只是次数减少。
- **验证**：间隔测试在旧行为（固定 20 ms）下先失败，修后 `pane::state::` 5/5、`--test refresh` 7/7、fmt、clippy 通过。
  **未验证**：桌面上转圈观感、降频后的界面占用未重新测量。
- **复测步骤**：完全退出 Dev 再启动，马上在地址栏打开 `\\192.0.2.1\unreachable`（详细信息和分栏各一次）。转圈应逐点转动，约 2 秒后显示错误页；等待中切换标签、返回上一个文件夹，动画应立即停止。
- **GitHub 更新说明（草稿）**：
  - 中文：程序刚启动、显卡尚未就绪时打开很慢的文件夹或网络路径，加载动画会频繁重画整个窗口，占用界面。现在这段时间减少重画次数，显卡就绪后恢复原来的流畅度。
  - English: Right after launch, before the GPU is ready, the loading animation for slow folders and network paths repainted the whole window too often. It now repaints less during that time and returns to full smoothness once the GPU is ready.

### BUG-023 冷启动直接进 Git 仓库时 Git 徽标出现慢
- **严重**：S3　**来源**：PR-M8-12　**状态**：待验收（未提交）
- **现象**：徽标比列表晚 290–420 ms：`git --version` 探测（110–140 ms）在首帧后串行跑完才开始第一次 status。
- **修法提示**：找到 exe 路径就开始第一次 status；`--version` 并行或跳过。
- **原因（2026-12-22，Codex 核对）**：`Service::detect()` 找到 `git.exe` 后必须同步跑完 `git --version`（约 110–140 ms）才允许后续 `git status`；而版本号只用于「设置 → 高级」展示与诊断，不参与 Git 命令参数选择或能力判断。
- **修复说明（2026-12-22，Antigravity 审查 / Codex 写，Dev，未提交）**：`crates/oriel-fs/src/git/mod.rs` 将 `Discovery` 拆分为 `OnceLock<Option<PathBuf>>`（可执行文件路径）与按需探测缓存 `Mutex<Option<Option<String>>>`（版本号）；仓库状态查询调 `detect()` 找到路径即开始首次 `git status`（并用 `try_lock` 读取已缓存版本，绝不等待正在进行的版本探测）；`Service::discover()` 供设置页按需获取并缓存版本号。线程模型、超时、进程管理不变。
- **验证**：`git/tests.rs` 新增假 Git 运行器测试 `first_status_precedes_the_optional_version_probe`，旧逻辑先失败（先收到 `["--version"]`）、修后通过；Antigravity 补跑真实 Git 仓库 `cargo test --offline -p oriel-fs --lib git:: -- --test-threads=1` 19/19 全部通过（无跳过）；fmt、clippy（`-p oriel-fs --all-targets -D warnings`）通过。未实测冷启动后徽标出现的桌面耗时。
- **用户复测**：完全退出 Dev → 冷启动直接打开有未提交改动的 Git 仓库，观察状态徽标在列表出现后快速显示（目标 ≤ 300 ms）；再打开「设置 → 高级」确认 Git 版本号正常显示。
- **GitHub 更新说明（草稿）**：冷启动直接打开 Git 仓库时，状态徽标原本要等 Git 版本检测完成才开始查询；现在找到 Git 程序后立即查询状态，徽标出现更快，设置页的版本信息仍正常显示。

### BUG-024 Git 仓库内 25k 项文件夹暖导航比关 Git 慢
- **严重**：S3　**来源**：PR-M8-13　**状态**：待验收（未提交）
- **现象**：中位 6.7 vs 4.1 ms，p95 11.9 vs 6.6 ms：导航时在界面线程把缓存快照应用到每一行。
- **修法提示**：按可见行 / 已实现的 Miller 列懒解析徽标状态。可与 BUG-017 一起看。
- **原因**：每次进入文件夹，界面线程都给列表里的每一行（含已展开的内联文件夹）拼一次完整路径并查一次 Git 状态。仓库里有改动时，2.5 万项就查 2.5 万次，和屏幕上能看见几行无关。
- **修复说明**（2026-12-22，Claude 审查 / 测量，Codex 写代码）：改 `crates/oriel-ui/src/pane/model.rs`、`views/miller.rs`、`window/git.rs`（只加测试）。
  状态改为读到某行时才算，算过的（含未改动的行）缓存；列表重建、换快照、改名时清空。内容相同的新快照不再触发重排和文字重建。
  按 Git 状态排序时每行只算一次。分栏视图里上级文件夹改名后会重新取快照。
- **验证**：2.5 万项导航后、读取任何行之前，旧代码算 25,000 次（测试先失败），新代码 0 次；`window::git::` 12/12、相关集成测试 17/17、fmt、clippy 通过。
  普通桌面配对测量（交替 8 轮，仓库各 2% 文件有改动，后台 CPU 约 39%），Git 状态就绪后的暖导航帧：

  | 文件夹 | 改前 中位 / p95 | 改后 中位 / p95 | 关闭 Git 对照（改后） |
  |---|---|---|---|
  | 25,000 项 | 49.1 / 70.6 ms | 15.3 / 23.0 ms | 12.8 / 16.9 ms |
  | 5,000 项 | 18.6 / 27.1 ms | 12.8 / 15.6 ms | 8.4 / 11.5 ms |

  数据在 `oriel-tests\runs\bug-024\`。**未验证**：桌面上徽标的外观由用户复测。
- **复测步骤**：打开一个有未提交改动、文件很多的 Git 仓库文件夹，在它和别的文件夹之间来回切换，应当马上打开；滚动时各行的 M / A / ? 徽标正确；按「Git」列排序、展开子文件夹、改名一个有改动的文件后徽标仍正确；分栏视图同样检查一次。
- **GitHub 更新说明（草稿）**：
  - 中文：在 Git 仓库里打开文件很多的文件夹时会变慢，因为程序一次给所有文件计算 Git 状态。现在只计算看得见的文件，打开速度接近关闭 Git 功能时的水平。
  - English: Opening large folders inside a Git repository was slow because the status of every file was resolved at once. Only visible files are resolved now, so these folders open almost as fast as with Git integration turned off.

### BUG-025 空目录 / 错误页停留时切换字体，提示文字不更新
- **严重**：S3　**来源**：PR-M9-5（静态审查）　**状态**：待验收（未提交）
- **现象**：停在空目录、过滤为空或错误页时切字体，提示文字保留旧 TextLayout，直到页面或几何变化；普通视图和 Miller 列都可能。
- **位置**：`window/appearance_assets.rs:462` 起只清行文字 / 视图缓存，未使 `Panel.shown` 失效；`pane/state.rs:61` 缓存 key 无字体代号。
- **修法提示**：panel 缓存随字体变化失效；补稳定空态 / 错误页切字体测试。
- **原因（2026-12-21，Codex 核对）**：`Panel::prepare` 的缓存键只含页面、区域、图标就绪与过滤状态，不含字体代号；切字体时这些都不变，直接复用旧 `TextLayout`。
- **修复说明（2026-12-21，Antigravity 审查 / Codex 写，Dev，未提交）**：`pane/state.rs` 把已有的 `TextEngine::font_generation` 加入面板缓存键，字体应用后下一帧重建提示文字与「重试」按钮布局。普通视图（`pane/browse.rs`）与 Miller 列（`views/miller/column.rs`）共用 `Panel::prepare`，一并覆盖。
- **验证**：`stable_panel_rebuilds_message_and_retry_on_font_change`（空目录、过滤为空、错误页）旧代码先失败；修后 `pane::state::` + `views::miller::` 21 项通过；fmt、clippy（-D warnings）通过。未做桌面视觉复测。
- **用户复测**：Dev 版分别停在空目录、过滤无结果、错误页 → 窗口不动，在设置里切换两种差别明显的字体 → 提示文字与「重试」立即更新；Miller 分栏重复。
- **GitHub 更新说明（草稿）**：停在空文件夹、过滤无结果或错误页时切换界面字体，提示文字会一直用旧字体；现在普通视图和分栏视图都会立即更新。

### BUG-026 设置窗口文本框字体回退、中文字距偏宽
- **严重**：S3　**来源**：PR-M9-7　**状态**：待验收（未提交）
- **现象**：设置窗口文本框是原生 EDIT（GDI 字体），只经 DirectWrite 加载的内置字体在 EDIT 里回退为系统字体；CJK 字距比 D2D 文字略宽。
- **修法提示**：`AddFontMemResourceEx` 为 EDIT 私有注册内置字体，或改自绘文本框。
- **原因（2026-12-22，Claude / Codex 核对）**：设置窗口的文本框是系统原生 EDIT，用 GDI 选字体；内置字体只交给了 DirectWrite，原代码遇到内置字体直接跳过，改用系统字体。所以选 Inter / Geist / 思源黑体 / Pretendard 时，文本框和旁边文字字体不同，中文字更宽。
- **修复说明**（Claude 计划 / 审查 / 实测，Codex 写代码，Dev，未提交）：
  - `oriel-core/src/fonts.rs` 记下四款内置字体的 GDI 名称；`settings_window/edit_faces.rs` 先看系统里有没有，没有再把随程序附带的字体用 `AddFontMemResourceEx` 只注册给本进程，每款只注册一次，失败就沿用原来的回退字体。
  - 读字体文件和注册都在已有的字体后台线程里做，不占启动，也没有新增常驻线程；就绪后通知已打开的文本框换字体（`appearance_assets.rs`、`edit.rs`、`host.rs`、`settings_window.rs`、`native_edit.rs`）。
  - 规则：简体中文界面选 Inter / Geist / 思源黑体时用 Noto Sans SC；韩文选 Pretendard 用它自己；界面和系统代码页都不是中日韩时用所选字体本身；**其余组合保持原来的回退**（EDIT 不会像 DirectWrite 那样逐字换字体，硬用会让中文变方框）。例如中文版 Windows 上用英文界面 + Inter，文本框仍是 Segoe UI。
- **验证**：旧代码回归测试先失败（简中 Inter 首选是 Microsoft YaHei UI），修后相关测试 12/12、`oriel-app --test settings_appearance` 标签文本框 1/1（真实窗口）、`oriel-core --test appearance` 5/5；四款字体真实注册都成功，字重 400；fmt、三个 crate 的 clippy（-D warnings）、两种 cargo check 通过。
  - 桌面截图对比（外观页标签名称）：简中 Inter / Geist / 思源黑体、韩文 Pretendard 的文本框已和左侧文字同款，没有方框、极细字或裁切；英文界面（本机代码页 936）按规则不变。
  - 设置窗口首开配对（各 5 次，中位）：简中 + Inter 旧 110.4 → 新 104.5 ms；默认字体的「常规」页 63.2 → 63.3 ms，没有变慢。
- **未验证**：跨不同缩放的显示器拖动、繁体中文 / 日文界面没有人工看过。GDI 和 DirectWrite 的字距仍可能有约 1 像素的差别，彻底一致需要自绘文本框，没有做。
- **用户复测**：
  1. 设置 → 外观 → 字体选 Inter，打开「文件夹颜色标签」，看标签名称文本框里的字和左边文字是不是同一种字体。
  2. 再换 Geist、思源黑体各看一次；切换后不用重开窗口，文本框应跟着变。
  3. 在文本框里输入中文和英文，应没有方框或被裁掉的字；主窗口地址栏进入编辑状态也看一眼。
- **GitHub 更新说明（草稿）**：
  - 中文：选择内置字体（Inter、Geist、思源黑体、Pretendard）后，设置窗口里的文本框现在会使用一致的字体，中文不再显得偏宽。
  - English: With a built-in font selected (Inter, Geist, Noto Sans SC or Pretendard), text boxes in Settings now use a matching font instead of a system fallback.

### BUG-027 危险按钮对比度低于 4.5:1
- **严重**：S3（可访问性）　**来源**：PR-M9-8　**状态**：待验收（未提交）
- **现象**：红底白字按钮在浅色、深色主题下对比度都 < 4.5:1。
- **修法提示**：调危险按钮令牌，补令牌对比度测试。
- **原因（2026-12-21，Codex 核对）**：危险按钮复用错误提示色 `#EB5757`，文字用各主题 `text_primary`，三种状态共用同一底色：浅色 4.44:1、深色 3.20:1、其他内置主题 1.55–3.27:1。
- **修复说明（2026-12-21，Antigravity 审查 / Codex 写，Dev，未提交）**：`theme.rs` 新增危险按钮专用令牌（正常 `#C42B1C`、悬停 `#D1342A`、按下 `#A4261B`，文字 `#FFFFFF`）；`controls/paint.rs` 按交互状态取色。高对比度系统主题、普通 / 强调按钮、错误提示色不变。
- **验证**：`tests/theme_tokens.rs` 新增全主题三态对比度测试，旧代码先失败（4.44:1）；修后 11 个内置主题正常 5.66 / 悬停 4.96 / 按下 7.31；`theme_tokens` 16/16、`controls::` 40/40、fmt、clippy 通过。未做桌面视觉验收。
- **用户复测**：Dev 版用 `settings:open:gallery` 打开控件页，切浅色 / 深色 / Solarized Light，看危险按钮正常、悬停、按下是否清晰；Windows 高对比度下仍用系统色。
- **GitHub 更新说明（草稿）**：删除等危险操作按钮在部分主题下文字不够清晰；现在调整了红色底色及悬停、按下配色，所有内置主题都达到 WCAG AA 对比度。

### BUG-028 信息条获得焦点时 tooltip 重复显示说明
- **严重**：S3　**来源**：PR-M9-9（只在 Dev 控件页可见）　**状态**：待验收（未提交）
- **现象**：信息条已显示完整说明，键盘聚焦时又弹同文 tooltip。
- **原因（2026-12-21，Codex 核对）**：设置窗口在控件没有独立 tooltip 时直接用说明文字做提示；InfoBar 键盘聚焦时不判断说明是否已完整显示。
- **修复说明（2026-12-21，Antigravity 审查 / Codex 写，Dev，未提交）**：`controls/paint.rs` 保留信息条说明的实际文字宽度；`window/settings_window.rs` 键盘聚焦时跳过完整可见的同文提示，截断全文提示、独立提示、鼠标悬停及无障碍名称 / 描述保留。
- **验证**：`info_focus_skips_only_visible_duplicate_descriptions` 旧逻辑先失败；修后 `controls::` + 设置窗口 tooltip / gallery / accessibility 47/47、fmt、clippy 通过。未做桌面与屏幕阅读器实测。
- **用户复测**：Dev 版 `settings:open:gallery` → Tab 聚焦普通信息条和警告条，等 600 ms 以上不再弹重复说明；缩窄窗口或加大字号使说明截断时仍能看到全文提示。
- **GitHub 更新说明（草稿）**：设置窗口里的信息条获得键盘焦点时会重复弹出已经显示的说明；现在只在说明被截断时才提示全文。

### BUG-029 设置项说明文字不换行，被省略号截断
- **严重**：S3　**来源**：PR-M9-13　**状态**：待验收（未提交）
- **现象**：英文或大字号下，说明文字只排一行，放不下用省略号截断（如 ZIP 编码说明）。
- **修法提示**：允许换行、卡片高度随内容；与 BUG-030 一起做。
- **原因（2026-12-21，Codex 核对）**：设置项说明文字默认走单行省略排版，卡片和分组子行用固定高度，未计入说明换行后的实际高度。
- **修复说明（2026-12-22，Antigravity 审查 / Codex 写，Dev，未提交）**：`controls/paint.rs` 说明文字改走 DirectWrite 自动换行并复用 `ControlText` 缓存（按宽度 / 字体 / 文本 / DPI 失效，滚动期间不重建）；`controls/layout.rs` 与 `window/settings_window.rs` 按实际文字高度扩展卡片与分组行，同步更新滚动范围、后续控件坐标、命中区域与焦点框，保留 BUG-028 提示抑制与 BUG-047 逐卡裁剪 / vblank 调度；`advanced_page.rs` 移除重复的固定宽度单行覆盖。
- **验证**：`settings_wrap_zip_description_grows_card_and_moves_next_hit` 旧代码先失败、修后通过；`oriel-ui` 定向 83 项、`oriel-render` 2 项、fmt、clippy（-D warnings）通过。未做桌面视觉与滚动帧率实测。
- **用户复测**：Dev 版切英文、字号调最大并缩窄设置窗口，看「浏览」页 ZIP 编码说明是否完整换行；滚动并用 Tab 切焦点确认无重叠或错位。
- **GitHub 更新说明（草稿）**：英文或较大字号下，设置窗口中较长的说明文字会被省略号截断；现在说明会自动换行，设置卡片高度也随内容自适应。

### BUG-030 配置备份状态行末尾省略，长路径的文件名被截掉
- **严重**：S3　**来源**：PR-M9-16　**状态**：待验收（未提交）
- **现象**：常规页"配置备份"状态行路径较长时，安全副本 / 导出文件名被截掉（完整路径只在悬停提示里）。原记录里英文下反斜杠显示为"₩"那部分属 PR-M9-15，已在 M10.0 修，修时顺带确认。
- **修法提示**：中间省略（保留文件名）或换行。
- **原因（2026-12-21，Codex 核对）**：备份结果与完整路径存放在 `general.backupStatus` 状态行标题中，单行末尾省略会隐藏末尾的文件名。
- **修复说明（2026-12-22，Antigravity 审查 / Codex 写，Dev，未提交）**：与 BUG-029 统一采用自动换行方案，`general.backupStatus` 标题按卡片可用宽度自动换行并撑高所在分组子行。顺带核对 `oriel-render` 的 `text::settings_path::tests` 2 项通过，确认英文下 `\` 字形回退正常。
- **验证**：`settings_wrap_backup_status_keeps_filename_inside_grouped_row` 旧代码先失败、修后通过；其余同 BUG-029。未做桌面视觉实测。
- **用户复测**：Dev 版「常规 → 配置备份」导出到较深目录，确认长路径与导出文件名完整换行显示；导入测试配置后检查安全副本路径及英文下 `\` 显示正常。
- **GitHub 更新说明（草稿）**：导出或导入配置备份到较深路径时，状态提示末尾的文件名会被截断；现在长路径会自动换行完整显示导出文件名和安全副本位置。

### BUG-031 网络路径错误文字与标签标题末尾多一个分隔符
- **严重**：S3　**来源**：PR-M8-2　**状态**：待验收（未提交）
- **现象**：如 `\\192.0.2.1\x\`。**期望**：显示时去掉末尾分隔符。
- **原因（2026-12-21，Codex 核对）**：UNC 路径解析会为共享根保留末尾 `\`；网络错误文案直接用完整路径，标签标题在取不到文件名时也回退到完整路径。
- **修复说明（2026-12-21，Antigravity 审查 / Codex 写，Dev，未提交）**：`pane/navigation.rs` 新增 `path_label`，仅对 UNC / `\\?\UNC` 路径去末尾分隔符；`strings.rs::network_path` 与 `window/tabs.rs` 标签标题回退改用它。导航、历史、标签快照里的路径值不变；`C:\` 仍显示 `C:\`。
- **验证**：`unc_display` 2 项旧代码先失败、修后通过；标签模块、导航历史、`--test navigation` 共 30 项通过；fmt、clippy（-D warnings）通过。未做真实网络与桌面视觉复测。
- **用户复测**：Dev 地址栏输入 `\\192.0.2.1\x` → 等失败，错误文字和标签标题末尾无 `\`；再打开 `C:\` 确认盘符根正常。
- **GitHub 更新说明（草稿）**：访问不可用的网络共享时，错误提示和标签页标题末尾会多一个反斜杠；现在网络路径按规范显示，不影响导航。

### BUG-032 压缩包面包屑盘符显示 `D:`，本地显示 `D:\`
- **严重**：S3　**来源**：PR-M8-3　**状态**：待修（待用户决定）
- **期望**：两处用同一标签规则。
- **原因（2026-12-21，Codex 只读核对）**：本地面包屑 `crates/oriel-ui/src/pane/breadcrumb.rs:58` 保留盘符根反斜杠；压缩包面包屑 `crates/oriel-core/src/location/provider.rs:244` 用 `trim_end_matches('\\')` 去掉。两边的现有测试各自断言这两种结果。规格本身冲突：`docs/spec/03-views-miller-details-list.md:66` 要求本地 `C:\`，`07-archives.md:163` 与 `90-checklist.md:459` 明确要求压缩包 `D:`。
- **待决定**：是否统一为 `D:\`（建议；需同时改 07 章与 90 清单的写法），还是保持现状并关闭本条。修法：在 `oriel-core` 提取共用盘符标签函数供两处调用，补一致性测试。

### BUG-033 超大 / 大图标视图的云徽标偏离图片
- **严重**：S3　**来源**：PR-M8-4　**状态**：待验收（未提交）
- **现象**：云徽标锚在图标格右下角，图片比格子小时明显离开图片。**修法提示**：锚到实际绘制的位图矩形。
- **原因（2026-12-21，Codex 核对）**：缩略图和系统图标绘制时算了实际显示矩形，但只返回是否绘制成功，云徽标只能用图标格右下角定位。
- **修复说明（2026-12-21，Antigravity 审查 / Codex 写，Dev，未提交）**：`views/image.rs` 返回实际绘制的位图矩形，并用布局纯函数算徽标位置；`views/icon/mod.rs` 仅大图标 / 超大图标用它定位云徽标。无位图时沿用原锚点；徽标尺寸、外伸量、Git 徽标和其他视图不变。
- **验证**：`views::image::tests::cloud_badge` 旧算法横图 / 竖图 / 小图标 3 项先失败；修后 `views::image::` + `pane::cloud_badge::` 10/10、`--test icon` 8/8、fmt、clippy 通过。未做桌面视觉验证。
- **用户复测**：Dev 版打开 OneDrive 同步目录，大图标 / 超大图标下看横向长图、竖向长图、小图标，云徽标贴着图片右下角；列表、详细信息视图位置不变。
- **GitHub 更新说明（草稿）**：大图标和超大图标视图里，图片比图标格小时云同步状态徽标会离开图片；现在徽标跟随实际图片或图标的右下角显示。

### BUG-034 详细信息默认带"状态"列，开预览窗格时出现水平滚动条
- **严重**：S3　**来源**：PR-M8-5　**状态**：待修
- **修法提示**：默认宽度 72 → 40，或非云文件夹隐藏该列（需用户定）。

### BUG-035 远程错误状态图标码点与规格不符
- **严重**：S3　**来源**：PR-M8-7　**状态**：待验收（未提交）
- **现象**：用 `0xE783`，规格 10 §2.12 要求 `0xE871`（`pane/state.rs:231`）。
- **原因（2026-12-21，Codex 核对）**：`error_icon()` 只对 `NetworkDisconnected` 返回 `0xE871`，其余远程错误落入默认 `0xE783`，`NetworkPathNotFound` 返回 `0xE701`；规格 10 §2.12 与 03 章（UNC 不存在 / 断开）都要求 `0xE871`。FTP/SFTP 的拒绝访问、目录不存在与本地共用 `AccessDenied` / `FolderNotFound`，只改枚举映射会漏掉。
- **修复说明（2026-12-21，Antigravity 审查 / Codex 写，Dev，未提交）**：`pane/state.rs` 远程 / 网络类错误统一映射 `0xE871`，`Panel` 记录错误来源 `remote_error`，远程来源的共用错误也用网络图标；`pane/model.rs` 设错误时用已有远程路径判断写入来源；`views/miller/column.rs` 同步到分栏。本地错误图标不变。已确认 Segoe Fluent Icons / MDL2 Assets 都有 U+E871。
- **验证**：新测试 `remote_and_network_errors_use_the_network_glyph` 旧代码先失败（ConnectionNotFound 得 0xE783），修后连同共用错误测试 2/2、Miller 18/18、加载 / 重试 / 历史 3/3 通过；`cargo fmt --check`、`clippy -p oriel-ui --all-targets -D warnings` 通过。未实机看图标，未连真实 FTP/SFTP / UNC。
- **用户复测**：Dev 版地址栏输入未连接的 `sftp://example.test:22/` → 错误页为网络图标；分栏视图重复；回本地打开无权限文件夹仍是锁形图标。
- **GitHub 更新说明（草稿）**：FTP / SFTP 和网络共享加载失败时，部分错误页显示的是普通文件夹错误图标；现在远程连接失败、认证失败、超时、网络路径不存在等都显示统一的网络错误图标，本地文件夹不变。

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
- **严重**：S3（文字错误）　**来源**：用户报告 2026-12-16，截图（原话"开机启动的正式版里还显示着dev"）　**状态**：已修（18a05ff；用户 2026-12-21 验收通过）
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

- **已发布**　[v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)（2026-12-20，发布提交 f4a5a97，实现 c8f5854），已核对中英文正文。本版追加增强型资源管理器接管及含空格路径处理，保留 2.0.1 的原记录。

- **来源**：用户报告（2026-12-17）「现在用微信的在文件夹中显示打开文件不能用Orielfolder，设置里开了设为默认管理器也不行」。附图显示微信菜单项「在文件夹中显示」。
- **现象**：已在 OrielFolder 设置中开启「设为默认管理器」，在微信中对文件选择「在文件夹中显示」仍无法用 OrielFolder 打开。
- **期望**：微信「在文件夹中显示」能用 OrielFolder 打开文件所在的文件夹。
- **严重程度**：S2
- **状态**：已修（未提交，加速版复测通过）。第五轮 Dev 用户复测确认“成功了”，随后反馈加速版微信或 Codex 定位只打开 Windows 资源管理器。
- **追加复测（2026-12-19）**：同一 16:18 加速版从托盘状态开始，两种系统调用均匹配临时目录且未残留目标窗口，用户随后确认微信和 Codex “这次都成功了”。独立只读观察 150 秒，5 次得到稳定选区、3 次因输入变化中止。未记录目标路径或输入内容，不能将中止与特定客户端或早先失败关联。偶发原因待确认。无产品改动，未降低关窗保护。
- **第五轮原因与修复（2026-12-19，Codex Work、Codex）**：Windows 预建窗口首次显示后替换占位视图，后续预热窗口还可能在显示时才报告标签。window/explorer.rs 和 explorer/native.rs 在视图替换时核对标签，仅允许在第一个有效快照前替换一次占位视图。保留导航、选中、绘制回执及关闭前复查。
- **验证**：回归测试先失败后通过。55 项定向通过，两条真实 Windows 定位入口均读到准确选区并通过复查。限定假文件的隔离 Dev 连续定位不同目录、重复定位同目录各 3 次，均收到绘制回执且对应临时窗口关闭。fmt、Clippy、Dev 双架构构建完成。未使用实际微信、Codex 操作。退出旧 Dev 后运行 build/046-r3-target/release/OrielFolderDev.exe，开启增强接管，分别反复定位文件。见 [交接](tasks/12-19-s2-dev/handoff.md)。
- **GitHub 更新说明（第五轮草稿）**：修复部分 Windows 11 设备从其他应用定位文件时，因资源管理器预加载窗口或窗口事件顺序不同导致增强接管失效的问题。现在会等待选中项稳定，并在文件显示后复核原窗口。
- **原因**：排查确认两层因素：① 代码侧缺口——OrielFolder 原先仅注册 HKCU `{Folder,Directory,Drive}\shell\open`，未覆盖 `Folder\shell\explore`（本机仍残留旧的 `rustyfiles.exe`）与 `CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow`（Win+E / 新窗口）；`is_default_at` 仅检查 `Folder\shell\open` 的文件名，无法识别部分注册或非空 `DelegateExecute`；命令行解析不支持 Explorer 风格 `/select,"..."` / `/e,/select,"..."` / `/e,"..."`，且 `launch.rs:99` 的 `is_shell_prefix` 存在中文路径第 6 字节 UTF-8 边界切片 panic 隐患。② Windows 平台边界（用户确认微信点「在文件夹中显示」实际弹出 Windows 自带资源管理器而非 RustyFiles）——Windows 11 上应用若直接启动 `explorer.exe /select,...` 或调用原生 `SHOpenFolderAndSelectItems` 走 Explorer COM 服务，系统会绕过普通 HKCU 文件夹动词关联（不替换系统 `explorer.exe`、不做 IFEO/进程注入时无法保证拦截）。
- **修复说明**（2026-12-17，Codex Work 实施 / Antigravity 规划与审查）：
  - `crates/oriel-core/src/launch.rs` 与 `crates/oriel-core/src/cli.rs`：修复 `is_shell_prefix` UTF-8 切片安全问题（改用 `text.get(..6)`）；新增 Explorer 风格参数解析（`/select,"..."`、`/select,...`、`/e,/select,"..."`、`/n,/select,"..."`、`/e,"..."`，兼容空格、中文与文件名内逗号），归一化到现有冷启动与单实例选中文件流程。
  - `crates/oriel-shell/src/default_fm.rs` 与 `default_fm_tests.rs`：默认文件管理器覆盖扩展至 5 项 HKCU 关联（`Folder/Directory/Drive\shell\open`、`Folder\shell\explore`、`CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow`）；`is_default_at` 校验全部 5 项的精确命令形态与空 `DelegateExecute`；运行时取消默认与还原 `.reg` 导出均做所有权校验，绝不误删第三方文件管理器接管后的命令，保留 `ddeexec` 等同级元数据，且无同级元数据时删除完整动词键以防空 `open` 键引发 `ERROR_NO_ASSOCIATION (1155)`；完整保留 Dev 禁止访问真实 `HKCU\Software\Classes` 的防护。
  - `tools/installer/OrielFolder.iss`：R2 卸载清理同步支持上述 5 项关联的所有权核验与非递归空父键清理。
  - 验证：`cargo test -p oriel-core --lib`（82 + 1 沙箱外 autostart Dev/Release 全部通过）、`cargo test -p oriel-shell --lib default_fm`（沙箱外私有测试根 9/9 通过）、`cargo clippy -p oriel-core -p oriel-shell -p oriel-ui --all-targets -- -D warnings`（0 警告）、`cargo check -p oriel-app --features release`、`tools/build-dev.ps1` 全部通过。未验证项：正式版实机重新切换默认文件管理器后的 Win+E 与微信「在文件夹中显示」实测（受 Dev-only 边界限制，须下个正式版或专门授权实测）。
  - 用户复测步骤：Dev 下可用命令行测试 `OrielFolderDev.exe /select,"<含空格或中文的文件路径>"`、`OrielFolderDev.exe /e,/select,"D:\ab中文\file.txt"` 确认可打开父目录并选中目标且不崩溃；下个正式版重新开关“设为默认文件管理器”后复测 Win+E 与微信「在文件夹中显示」——若微信仍直接弹资源管理器，则确认属 Windows 11 `SHOpenFolderAndSelectItems` / 硬编码 `explorer.exe` 系统边界。
- **GitHub 更新说明（草稿）**：增强了默认文件管理器关联校验与恢复保护，补充支持 `Folder\shell\explore` 与 `Win+E`（`opennewwindow`）用户级关联，并新增兼容 `/select,`、`/e,` 等资源管理器风格命令行参数，修复了特定中文路径启动解析时的崩溃风险。（注：若第三方软件直接调用系统 `explorer.exe` 或绕过文件夹关联的系统选中接口，仍可能打开 Windows 资源管理器。）
- **已发布**：2.0.1（[v2.0.1](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.1)），2026-12-18；已核对 Release 正文包含本条。

- **原因（2026-12-19，Codex Work）**：可支持的入口还存在未加引号的 /select, 路径被空格截断，以及开关与逗号之间有空格时误解析的问题。微信是否向本程序传递参数仍未确认。
- **修复说明（Dev，未提交）**：oriel-core/src/launch.rs 保留选择参数中的完整绝对路径和文件名内逗号，兼容分隔空格。沿用原有动词关联与命名空间拒绝规则，不接管系统进程。
- **验证与复测**：原测试只得到 D:\WeChat。启动与 Explorer 参数 7 项通过，覆盖中文、空格、逗号和原有带引号形式。未改真实关联、未操作微信。待复测由应用收到 /select, 的场景，直接调用 explorer.exe 或经系统选择服务绕开关联的情形仍不支持。
- **GitHub 更新说明（草稿）**：修复收到包含空格且未加引号的“在文件夹中显示”参数时路径截断的问题。直接调用 Windows 资源管理器的应用仍可能打开系统窗口。

- **用户复测与原因（2026-12-19，第二阶段）**：Codex 右键「在资源管理器中打开」及微信「在文件夹中显示」仍出现 Explorer。用户观察 RustyFiles 先出现 Explorer 再转交并保留选中。此前仅处理关联和传给 Oriel 的启动参数，没有监听外部新建窗口，无法覆盖绕开关联的调用。尚未确定两个应用各自实际使用的 API。
- **修复说明（Codex Work / S2，Dev）**：设置 → 高级 → 默认文件管理器下新增「增强型资源管理器接管」独立开关和十语驻留提示。默认关闭，启用后复用托盘，原托盘偏好不变，可随时停用或退出。oriel-core 的 settings 与 locales、oriel-ui 的 window/explorer、hub、settings、advanced_page、forwarding、tabs、render 和 pane/menus 负责事件、转发与确认。进程外事件筛选新建独立窗，工作线程取得真实本地目录和稳定多选。唤起主窗口、复用匹配标签或新建，核验加载代次、完整选择、焦点可见和绘制结果后复查进程、窗口、标签、视图、目录、选区及开关，仅对原 Shell 对象请求关闭。旧窗口、多标签、特殊位置、用户交互、目标变化、超时或不确定时保留 Explorer。没有改系统关联、预先隐藏或强关窗口。
- **验证与复测**：旧代码的独立设置绑定断言失败。改后 UI 定向 33 项、十语目录 13 项通过，含隔离设置重载、目录真实加载及多选滚动。未触碰用户桌面。请在独立测试登录会话或虚拟机按 [S2 交接](tasks/12-19-s2-dev/handoff.md) 核验开启、关闭、驻留唤起、新旧窗口、并发、多标签和选中项。真实 WinEvent、Shell 调用、微信、Codex、视觉与性能仍待验证。未知标签结构、旧窗复用或输入变化时可能跳过，Explorer 可能短暂显示或保留。
- **补充验证**：启动与备份 8 项、视图 3 项通过，合计 57 项。fmt、定向 Clippy 和 Git 差异检查通过。默认目录替换主程序被拒，未操作用户进程。使用原入口在 `oriel-v2/build/046-dev-target/release/` 独立构建 Dev 成功，x64 主程序及 x64/x86 代理架构均已核对。请使用此目录测试，默认目录仍是旧主程序。
- **GitHub 更新说明（第二阶段草稿）**：部分应用直接打开 Windows 资源管理器，会绕过默认文件管理器设置。现在可选择让 OrielFolder 在托盘运行，接管新开的本地文件夹窗口并保留选中项。无法确认安全交接时，原窗口会保留。

- **第三轮（2026-12-19，Codex Work）** 用户反馈 046-dev-target 12:02 版 PID 84504 在微信、Codex 均未成功。代码会在输入时间戳变化或首次 COM 采样失败时退出，实际拒绝点尚未确定。已交接 [独立 Dev 探针](tasks/12-19-s2-dev/handoff.md)，仅对全新假文件观测事件和选区，未放宽保护或改接管策略。沙箱内 11 项通过，两个桌面用例未执行，待父会话回传。未新增修复或发布结论。
- **第三轮探针复测（2026-12-19，Codex Work）** 父会话实测两个入口均未匹配窗口却返回成功。命令行入口把开关和含空格路径一起引用，打开主页。Shell 入口已选中假文件，但初始集合排除了 Win11 隐藏预建窗口。第二版探针拆分参数，跟踪同一隐藏窗口变为可见，区分真实 CREATE、SHOW、旧集合、初始隐藏、拒绝点和快照。未匹配或原生候选被拒均返回失败。三个回归用例先失败，修正后定向 15 项通过，两个桌面用例仅编译并列出。仍待父会话按[交接](tasks/12-19-s2-dev/handoff.md)实测，未改接管策略或发布草稿。

- **第三轮实测原因（2026-12-19，Codex Work）** 父会话第二版探针两条路径都得到稳定、准确的文件选区，但窗口被提前排除。`/select,` 在 SHOW 后 592 ms 才收到 CREATE，原策略要求 CREATE 在先。`SHOpenFolderAndSelectItems` 复用了启动时隐藏的窗口，仅发 SHOW，原策略拒绝整个启动集合。微信和 Codex 的实际调用方式仍待验证。
- **第三轮修复** 在 oriel-ui 的 window/explorer.rs 和 explorer/native.rs 让新窗口首次 SHOW 立即建立候选，同身份迟到的 CREATE 不重置资格。启动时隐藏、非最小化、独立且无已有文件视图或多标签迹象的窗口，仅同一身份首次显示可尝试接管。此类窗口和创建后隐藏超过 2 秒的预热窗口都必须有两次一致的非空选区。保留 4 秒期限，允许初次 COM 未就绪时短暂重试。同一子窗口的重复通知不撤销候选。区分有系统移动记录的鼠标移动和其他输入。仍须核实进程、标签、视图、路径、选区和绘制回执，不能确认就留窗。
- **第三轮验证** explorer/tests.rs 三项回归先失败。修后定向 48 项通过，含旧窗、最小化、身份变化、迟到事件、标签、视图替换、真实加载和选中。explorer/native/probe.rs 复用生产工作线程、时限和采样判定，额外核对唯一假文件，在提交导航前停止。两项真实桌面测试交父会话，未验证真实应用、托盘唤起或最终关闭。详见[本轮交接](tasks/12-19-s2-dev/handoff.md)。
- **第三轮 Dev** 格式、定向 Clippy、差异检查通过。复用 work/s2-1219/build-dev.ps1 在 `oriel-v2/build/046-r3-target/release/` 构建成功。已核对 x64 主程序及三个辅助程序、x64/x86 文件对话框代理架构和导出、176 项资源、PDFium 和 OtterZip。x64 代理仍有原 LNK4104 提示。请用此目录开启「增强型资源管理器接管」复测微信、Codex 及旧窗保护。旧两份 Dev 未覆盖。
- **GitHub 更新说明（第三轮草稿）** 开启增强型资源管理器接管后，Windows 有时会先显示窗口再通知创建，或直接显示预先准备的隐藏窗口，导致“在文件夹中显示”留在资源管理器。现在能识别这两种情况，并在确认选中项稳定、OrielFolder 已显示目标后再关闭对应窗口。
- **第四轮原因（2026-12-19，Codex Work）** 父测第三轮 0/2。/select 在 +1245 ms 收到 SHOW，探针只等 180 ms 就因标题未就绪退出。Shell 在 +284 ms 首显已有隐藏窗，被拒为旧窗。父测 Win11 预建窗已有单标签和文件视图，首显后才注册到 ShellWindows。视图存在不足以判断用户已使用该窗。
- **第四轮修复和验证** window/explorer.rs、explorer/native.rs 改为后台 STA 核实启动隐藏窗，登记中、注册状态不明或首显早于核实完成的均保留。允许隐藏期视图重建，首显要求稳定非空选区。explorer/native/probe.rs 在原期限内重试标题，精确匹配后复用生产关闭前复查，止于只读，不导航、不模拟绘制回执、不关窗。explorer/tests.rs 和探针 3 项回归先失败，修后离线 26 项通过，两个真实入口待父会话按[交接](tasks/12-19-s2-dev/handoff.md)实测。尚未重建完整 Dev，未验收微信、Codex 或最终关闭。
- **GitHub 更新说明（第四轮草稿）** Windows 11 有时会提前准备好资源管理器的文件视图，导致“在文件夹中显示”被误判为复用旧窗口。增强型接管现会在后台核对预建窗口的注册状态，并在首次显示时确认选中文件已稳定。无法确认时保留原窗口。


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

- **状态** 已修（582c344；用户 2026-12-21 验收通过）
- **复现** 打开紧凑保存框，在设置中切换图标包、密度和文件扩展名。已打开的窗口未同步，独立进程启动时也无法收到设置通知。
- **原因** 选择器只在创建时取设置，读取隐藏项时直接查旧键。工具线程未安装图标包，独立启动后无法接收主进程内存通知，资源加载完成也没有投递目标。
- **修复说明** 2026-12-18 Codex 在 oriel-ui 的 file_dialog_picker、hub、settings、appearance 和 appearance_assets 中接入独立的窗口观察者、后台目录变更监视和统一的设置应用流程。更新原生输入框、字体、图标、调色板、布局和两侧滚动范围，名称显示与实际文件名分离。
- **验证** 选择器 16 项、设置高级页 4 项、词条 13 项、帧泵和调度各 7 项通过。含真实子进程替换测试配置，以及隐藏窗口软件 D2D 绘制。未验证第三方应用接管与实机手感。复测时分别在主窗已启动和未启动时打开下载框，保持窗口打开，再从设置切换主题、图标、字号、隐藏项、扩展名和边栏选项，确认内容立即更新且保存路径正确。
- **GitHub 更新说明（草稿）** 修复紧凑保存和打开窗口只在启动时读取设置的问题。现在从其他应用独立打开的窗口也能跟随主题、字体、图标和文件显示选项变化，无需关闭重开。
- **已发布**：2.0.1（[v2.0.1](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.1)），2026-12-18；已核对 Release 正文包含本条。

### BUG-050 紧凑框「当前文件夹」空闲底色及悬停残留

- **状态** 已修（582c344；用户 2026-12-21 验收通过）
- **复现** 打开已有主窗口目录的紧凑框，观察「当前文件夹」空闲颜色，再从按钮移至标题栏或窗口外，检查高亮是否消失。
- **原因** 缓存目录非空时始终绘制选中底色。已有离开跟踪只在首次悬停时请求，移到标题栏的非客户区消息由共享窗口框架处理，可能留下客户区悬停状态。
- **修复说明** 2026-12-18 Codex 更新 file_dialog_picker 的 paint、mod、native、input、layout 和 tests。底栏跳转按钮与取消使用同一中性底色和描边，分段单独响应悬停和按下。移动时跟踪离开，并在共享框架处理前记录非客户区移动，由消息循环清除悬停并重绘。
- **验证** 原代码回归测试复现标题栏残留。修复后选择器 18/18、格式、五包 Clippy、release 特性检查与 `tools\build-dev.ps1`（`OrielFolderDev.exe` `11,399,680 bytes`）全部通过。待可见桌面复测：分别保留零个、一个和多个可跳转目录，检查空闲、移入、按下、移出、菜单关闭和空列表重新发现。
- **GitHub 更新说明（草稿）** 修复紧凑保存和打开框中「当前文件夹」因已有可跳转目录而一直高亮、鼠标移到标题栏后仍保持悬停的问题。现在它与「取消」使用相同的空闲底色，鼠标移出后高亮会消失。
- **已发布**：2.0.1（[v2.0.1](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.1)），2026-12-18；已核对 Release 正文包含本条。

### BUG-051 企业微信（WeCom）另存文件时仍弹出系统保存对话框

- **已发布**　[v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)（2026-12-20，发布提交 f4a5a97，实现 c8f5854），已核对中英文正文。正式版已补齐 x86 组件、双视图注册和卸载清理。新增测试先复现正式身份缺少 32 位视图，再验证 8 项注册测试和 10 项 x86 正式组件测试。已核对安装载荷，企业微信实际另存仍待复测。用户批准纳入发布，未实测项仍待复核。

- **追加验证（2026-12-19，Codex）**：在沙箱外分别运行两个架构的 Dev 测试程序，筛选 `transport::ipc::tests`，各 3 项通过，退出码 0。分帧往返与对端身份、超时取消、缺少模块均通过。沙箱内的拒绝访问未复现。未修改系统注册，尚未验证企业微信实际保存。

- **来源**：用户报告（2026-12-18）「WeCom现在另存文件还是弹的文件管理器保存」。
- **现象**：在企业微信中另存文件时，弹出的仍是系统文件管理器的保存对话框，未出现 OrielFolder 紧凑保存对话框。
- **复现**：在 WeCom 中对文件选择「另存为」，观察弹出的保存窗口。仅据用户反馈记录，尚未独立复现。WeCom 和 OrielFolder 版本、紧凑对话框开关状态待确认。
- **期望**：启用 OrielFolder 紧凑保存对话框后，WeCom 另存文件时使用该窗口选择保存位置。
- **影响**：无法在此场景使用 OrielFolder 选择保存位置。用户未报告文件保存失败。
- **严重程度**：S2（功能异常）。
- **状态**：已修（c8f5854；用户 2026-12-21 验收通过）
- **原因（已确认）**：企业微信 5.0.16.6016 的主程序 `WXWork.exe` 是 32 位程序，在 64 位 Windows 上以 WOW64 方式运行。32 位进程查 COM 类注册时读的是 32 位视图（`HKCU\Software\Classes\CLSID` 在 WOW64 下重定向到 `Wow6432Node`），而 OrielFolder 只在 64 位视图注册了 64 位代理 DLL，所以企业微信拿到的仍是系统 32 位 `comdlg32.dll`；即便能看到，64 位 DLL 也无法载入 32 位进程。这是 2.0.1 设计时已列明的限制（`.trellis/tasks/12-17-compact-file-dialog/design.md`「32 位宿主兼容性说明」），不是现有 64 位路径的漏洞。
- **排查证据（2026-12-18，Claude，只读，未启动或操作企业微信）**：
  1. 卸载项（`HKLM\...\WOW6432Node\...\Uninstall`）：企业微信 5.0.16.6016，安装在 `D:\app\WXWork`。`WXWork.exe` 的 PE 机器类型为 `0x014C`（x86），版本目录内绝大多数 DLL 同为 x86。运行中进程 `IsWow64Process = True`。内置网页组件 `updated_web\WXWorkWeb.exe` 是 64 位。
  2. 未以管理员身份运行：进程令牌 `TokenElevation = 0`。
  3. 对话框 API：`WXWork.exe` 导入 `COMDLG32!GetSaveFileNameW / GetOpenFileNameW` 和 `ole32!CoCreateInstance`；`WXWork.exe` 与 `DuiLib.dll` 都含 `CLSID_FileSaveDialog`、`CLSID_FileOpenDialog` 的 GUID 字节。界面库为 DuiLib，不是 Qt。两种调用方式都存在，「另存为」具体走哪条**待确认**。
  4. 注册视图对比：64 位视图 `HKCU\Software\Classes\CLSID\{C0B4E2F3-…}\InProcServer32` 指向正式版 `OrielFolder.FileDialogProxy.dll`，说明用户用的是正式版且已打开「接管系统保存和打开对话框」（只读注册表得知，未读 `%LOCALAPPDATA%\OrielFolder`）。用 32 位 PowerShell 读同一路径为空，`HKCR` 合并视图返回 `C:\WINDOWS\System32\comdlg32.dll`（32 位进程实际映射到 SysWOW64）。
  5. 未另写复现程序：第 4 条的 32 位视图读取已直接证明 32 位进程拿不到代理。
- **可选方案（待用户决定）**：
  - **A. 新增 32 位代理 DLL（若要支持企业微信等 32 位程序）**：把 `oriel-filedlg-proxy` 另编一份 `i686-pc-windows-msvc`（如 `OrielFolder[Dev].FileDialogProxy32.dll`）；`oriel-shell::file_dialog_reg` 在开关打开、关闭、查询、冲突检查和自愈时同时处理 32 位视图（`KEY_WOW64_32KEY`）；设置页状态同时反映两份注册；`tools/build-support/identity-map.ps1`、`build-dev.ps1`、`build-installer.ps1`、`build-release.ps1` 和安装程序 `OrielFolder.iss`（含卸载与 `RestoreFileDialogProxy`）带上 32 位 DLL。已核对：代理与主程序之间走 JSON 命名管道（`owner_hwnd` 按数字传，与位数无关）；代理从自身目录按名字启动 64 位主程序；内层用 `LOAD_LIBRARY_SEARCH_SYSTEM32` 载入 `comdlg32.dll`，在 32 位进程里会落到 SysWOW64 的 32 位版本，可沿用。前置条件：本机需 `rustup target add i686-pc-windows-msvc`（联网下载，目前只装了 x86_64；VS BuildTools 已有 x86 库）。工作量中等（约 1–2 轮 Codex，含 32 位测试程序），风险：所有 32 位程序的保存/打开框都会改走 OrielFolder，测试面变大；正式版要改安装程序，需用户明确「放进正式版本」。注意：若企业微信「另存为」实际走 `GetSaveFileNameW` 并带钩子或模板，系统会用旧式对话框，32 位代理也接管不到，需做完后实测。
  - **B. 维持已知限制**：在「设置 → 高级」该开关说明和 Release 说明里写明「32 位程序（如企业微信）和以管理员身份运行的程序仍使用系统对话框」。只改十语词条，风险极低。
  - **C. 注入或挂钩 comdlg32**：不建议。企业微信带安全组件（`libsecsdk.dll`、沙箱程序），注入容易被拦截或被安全软件报毒，也影响稳定性。
- **待用户确认**：在企业微信里是对聊天中的文件用「另存为」（走 32 位主程序），还是在文档、微盘等网页里下载（走 64 位 `WXWorkWeb.exe`，理论上已被接管，未验证）。

- **原因（2026-12-19，Codex Work）**：方案 A 已选。缺少 32 位代理和 WOW64 注册视图已由前次排查确认，企业微信具体保存 API 仍待实测。
- **修复说明（Dev，未提交）**：仅 Dev。identity.rs、identity-map.ps1、build-dev.ps1 在有 i686 标准库时构建并旁置 OrielFolderDev.FileDialogProxy32.dll。file_dialog_reg.rs 分视图查询、检查冲突、写入、回滚、关闭和清理，代理 transport/ipc.rs 按宿主位数识别本方文件。缺 x86 产物时构建明确警告并保留 x64 开关。无注入，未改安装器、正式版或系统配置。
- **验证与复测**：旧视图测试只返回 1 份。修后视图及归属、身份映射、x64 类工厂通过。实际 x86 构建 E0463，缺 i686-pc-windows-msvc 标准库。项目内下载 DNS 失败，两次沙箱外审批请求均失败。未跑写注册表的测试，未生成 x86 DLL，缺 x86 类工厂与真实企业微信验证。需在具备该目标的 Dev 环境构建、验证双视图冲突与恢复，再复测企业微信聊天文件另存为。
- **续修（2026-12-19，Codex Work / S2，Dev）**：上轮缺少的标准库已在项目内解压。实际构建测试先复现脚本只查全局标准库、跳过 x86，再复现从 `release/i686-pc-windows-msvc/release` 复制失败。修正 `tools/build-dev.ps1`，识别 Cargo 目标级 sysroot，并从 Cargo 目标根目录解析已有 proxy32 映射。后续可从项目根运行 `pwsh -NoProfile -File work/s2-1219/build-dev.ps1`，只在该进程使用匹配的标准库。
- **续验**：Dev x86 / x64 代理均已构建并按映射部署，逐字节比对通过。独立 32 / 64 位 STA 进程按名称调用两个导出，保存和打开对象创建、选项与文件名读写、释放和卸载通过。私有清单下两种位数的 `CoCreateInstance` 也通过。x64 LNK4104 提示导入库符号应为 PRIVATE，未影响上述调用。详见 [S2 交接](tasks/12-19-s2-dev/handoff.md)。
- **验收边界**：x86 单测 8 项通过，管道自连在 x86、x64 沙箱内均报 0x80070005，沙箱外审批请求失败。未写注册表、改关联或运行企业微信。后续在获准的独立 Dev 环境复核管道、双视图冲突与关闭恢复，再用企业微信聊天文件「另存为」检查紧凑框、取消和保存。旧式 API 或自定义窗口仍可能绕开 COM。
- **GitHub 更新说明（草稿）**：此前只有 64 位对话框代理，32 位应用无法加载。新增 32 位代理，支持使用现代 Windows 打开和保存对话框的 32 位应用，旧式或自定义对话框仍可能不受接管。


### BUG-052 详细信息视图向下滚动后打开项目较少的文件夹会闪退

- **已发布**　[v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)（2026-12-20，发布提交 f4a5a97，实现 c682b94），已核对中英文正文。

- **状态**：已修（c682b94）
- **来源 / 现象**：2026-12-18 用户截图选中 `D:\codex\oriel-tests`，报告打开即闪退，附 `20261218-145308-108548.dmp`。S1。该目录现场有 3 个文件夹和 1 个文件，与日志上限 4 一致。日志未记录目标路径。
- **证据**：正式版 2.0.1，本地时间 22:53:08 和 22:53:46。主日志 `20261218-135149-108548.log`、`20261218-145315-117964.log` 均记录主线程在 `crates/oriel-ui/src/views/details/rows.rs:676:45` panic，分别是 `min = 9, max = 4`、`min = 24, max = 4`。两份同 PID 对应转储的主线程返回地址一致，结合匹配的程序映像定位到 UI Automation 观察逻辑和可见范围计算（RVA 0x302231 → 0x305388 → 0x3287f3）。
- **原因 / 影响**：切换目录后，模型已更新，详细信息视图在下一次刷新前还保留旧滚动位置和行数。UI Automation 在 `window/uia/monitor.rs:227` 查询可见范围时，`visible_range` 仅限制了返回范围的左端，右端仍用旧的 `start` 作为 `clamp` 下限。下限大于新列表长度会使整个主程序退出。其他短目录也可能触发。
- **复现与期望**（据日志推导，未实机重放）：详细信息视图中将长目录向下滚动，使首个可见项索引大于 4，再打开含 4 项的子目录。应正常显示新目录首屏。修复时先覆盖刷新前查询、刷新后首屏和空目录，再验证同路径导航。此次只分析，未改代码。
- **修复说明（2026-12-18）**：Codex 在 `crates/oriel-ui/tests/views.rs` 新增导航回归测试，原代码在相同行复现 `min = 9, max = 4`。验证方案后撤回临时源码改动，Codex Work CLI 在 `crates/oriel-ui/src/views/details/rows.rs` 实施最终修复。先把可见起点限制在新列表长度内，再用这个起点限制终点。刷新前超出范围时返回空区间，刷新后沿用原逻辑显示新目录首屏。
- **验证**：Codex 独立复跑视图、详细信息、分组、导航、刷新 42 项及 UI Automation 39 项，全部通过。覆盖起点 9、24 切到 4 项，9 切到空目录及部分重叠。格式、Clippy、Dev 构建通过。隔离 Dev 在 100 项父目录定位末项并回车，Windows UI Automation 确认 `dir100` 及打开后的首项 `item1` 可见。返回父目录后进入空目录 `dir099`，计数为 0，进程正常退出。证据在 `oriel-tests/runs/bug052-234949100/events.jsonl`。
- **用户复测**：2026-12-19 用户确认“052过了”。复测步骤为在 Dev 详细信息视图中向下滚动多屏，双击只有几项的目录，确认首项可见，再返回打开空目录。
- **GitHub 更新说明（草稿）**：修复了详细信息视图向下滚动后打开项目较少的文件夹偶尔闪退的问题。切换文件夹时，程序会按新列表的长度计算可见范围，避免无障碍服务查询到超出范围的旧滚动位置。

### BUG-053 增强接管定位文件时等待较长

- **已发布**　[v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)（2026-12-20，发布提交 f4a5a97，实现 c8f5854），已核对中英文正文。用户批准纳入发布，未实测项仍待复核。

- **最终独立复测（2026-12-19 22:11，Codex）**　22:07:33 优化 Dev，桌面 Shell 直接打开原链接目录、空目录与普通目录，调换顺序并比较两种模拟移动速度与静止对照，9/9 成功。另测移动时单选、全新 /select 和双选 3/3。每次均匹配目标标题、原窗口已销毁且对应 Explorer 剩余 0。原链接目录三次可见 63/281/31 ms，首显到 Oriel 目标标题 1063/1375/1093 ms。4 项桌面测试及隔离 Dev 正常退出归还窗口和选区通过。脚本不代替用户从微信和 Codex 点击后的实际验收，见 12-19-s2-dev 交接。
- **GitHub 更新说明草稿**　修复直接打开文件夹链接时，资源管理器短暂消失又重新出现的问题。增强接管可以识别没有选中文件的本地目录，并减少连续打开文件夹、移开鼠标时的误取消。
- **预热占位脱离（2026-12-19，Codex Work）**　父测 21:54:51 优化 Dev 无输入两轮目录 3/3、2/3。失败时目标目录首显后 31 ms 隐藏、531 ms 归还。21:36:15 调试版同路径在 257 ms 报 window_changed。独立采样发现原标签从双视图变成只剩新视图后，旧占位在 250 或 265 ms 已脱离，到 297 ms 才销毁。旧判断在此间会误撤销。另有鼠标历史非空却缺少目标输入时刻，旧逻辑立即重查可能仍读不到。
- **处理**　explorer/native/cover.rs 和 native.rs 复用后台 STA 每 8 ms 复查。仅在原预热占位脱离、复查原标签唯一且只剩同一新子视图时，最多等 80 ms，沿用原租期。旧句柄必须失效，换标签、换视图、失去子项关系、仍存活超时或用户干预均撤销。移动历史首次缺目标时刻时在锁外等 3 ms，只再查一次，证据要求不变。native/probe.rs 补测非空历史。
- **验证**　旧逻辑两项回归先失败，修后六组离线 86 通过、4 桌面忽略，fmt、严格 Clippy 和差异检查通过。22:07:33 优化 Dev 已核对 8 个 PE 及 184 份配套。待父会话复测两轮目录、单选双选、取消和恢复。用户点击同一 Codex 目录链接后自然移开、持续移动及静止对照，核对是否进入目标且原窗不再恢复。
- **GitHub 更新说明（草稿，待验收）**　从其他应用打开文件夹时，资源管理器清理预加载视图或更新鼠标移动记录可能稍有延迟，导致原窗口重新出现。增强接管现在会短暂等待并复核，确认旧视图已销毁且输入正常后再继续。

- **优化 Dev 收尾（2026-12-19，Codex Work）**　连续打开目录时，预热窗首显可能已加载目标，继续等视图替换会超时。保留首秒等待、同视图空选区稳定前后的地址核对，以及鼠标历史首次为空时在工作线程锁外等 3 ms 再查一次的逻辑。仅在 explorer/native.rs 移除临时跟踪和诊断状态，按 Clippy 提示以借用的 Path 比较解码路径。输入保护、绘制确认、关闭前复查和失败归还不变。
- **验证和复测**　六组离线 83 通过、4 桌面忽略，fmt、Clippy、差异检查通过。21:54:51 优化 Dev 主程序及双架构配套已核对，184 份配套副本与来源一致。待父会话复测下列两轮目录和三种选区。用户在 Codex 点「打开测试版所在文件夹」后分别自然移开、持续移动、静止，核对目标目录、无误选和原窗去向。微信、Codex 定位文件另核对选中状态与等待时间。
- **GitHub 更新说明（草稿，待验收）**　连续从其他应用打开文件夹时，资源管理器有时在首次显示前就已加载目标目录，增强接管仍会等待视图重建。现在会核对当前地址和稳定后的目录，并在首次未读到鼠标移动记录时再查一次。

- **21:36:15 调试 Dev 父测（2026-12-19）**　无输入自动测试 9/9 成功。ShellExecute 依次打开「空目录、链接指向的 release 目录、普通目录」和「链接指向的 release 目录、空目录、普通目录」，两轮各 3/3，原窗均回收。每轮第二次都记录到 `initial_empty reason=same_view` 和 `stable_empty`，目标标题分别在 1437、1375 ms 出现。链接排在首位时为 1063 ms。Shell 单选、全新 `/select`、Shell 双选 3/3，目标标题分别为 562、1453、531 ms。标题出现时间不能证明选区绘制完成。
- **客户端仍待验收**　21:22:58 版点击后自然移开鼠标仍失败。21:36:15 版观察三分钟未等到用户操作，没有新的真实点击样本。无输入结果不能证明自然移动已修复。

- **首显同视图（2026-12-19，Codex Work）**　父测 21:29:07 版，无输入三轮均在第二次打开目录时隐藏后超时，缺少首个空快照。旧判断会把创建时不可见、首显已是目标的空选区视图一直当占位。离线已复现该分支，现场原因待新诊断确认。
- **修复及验证**　explorer/native.rs、native/cover.rs、native/probe.rs。保留首秒占位替换，同视图无选区时在稳定期前后核对同一浏览器文件地址和真实本地目录。首次移动查询无记录时仅工作线程在锁外等 3 ms 再查一次。两项回归先失败，修后离线 83 通过、4 桌面忽略。待复测连续打开目录、点击后移动和单选双选。
- **GitHub 更新说明（草稿）**　直接打开文件夹时，资源管理器可能在首次显示前已加载目标目录。增强接管现在会核对当前地址和目录，避免一直等待视图重建。

- **自然移动复现（2026-12-19，Codex Work）**　21:22:58 调试版点链接后移开鼠标，20 ms 报 input_changed。未按鼠标，时间和位置均变，中间读数可解释，精确坐标加时间查询无历史。旧逻辑离线复现相同八个布尔值。移动期间，读到的物理位置可能已经领先于最后输入时间。旧判断还要求中间时间恰好在第二条。
- **本轮修复与验证**　仅改 explorer/native.rs 与 native/probe.rs。以物理位置和 time=0 查询最多 64 条移动记录，未找到目标时刻仅刷新位置再查一次。核对观测到的变化时刻，同像素保留区间内另一条记录要求。恢复五个鼠标按钮检查，未解释的输入仍取消。不监视键盘，不能区分同刻重合或两次采样之间的所有动作。两个回归先失败，修后六组离线 80 通过、4 桌面忽略。待实测同一链接自然移开、持续移动、静止和主动操作。
- **GitHub 更新说明（自然移动草稿）**　从其他应用点击文件夹链接后移开鼠标，系统记录的输入时间和指针位置有时不同步，导致资源管理器重新出现。增强接管现在会回看近期鼠标移动，遇到无法解释的输入仍保留原窗口。

- **独立复现（2026-12-19，父会话）**　18:10:22 调试 Dev，真实 Codex「打开测试版所在文件夹」。普通点击后原窗在 32 ms 闪过，469 ms 复显，工作线程 38 ms 隐藏、49 ms 报 input_changed。原实例再点后静止，24 ms 隐藏、449 ms 替换为空选区视图、1037 ms 稳定、1178 ms 成功。已定位到输入检查，旧日志无法区分具体分支。
- **移动判定（Codex Work）**　先读坐标再读时间可能拼出不属于同一事件的读数，同像素连续移动也会被拒绝。用前后输入时刻核对物理坐标，变化时只重读一次。时刻变化须命中同刻同显示坐标的移动历史，同像素还需本区间第二条记录。复读不可跳过未解释的时间。按住键或鼠标按钮、证据不足或采样失败时放弃接管，保留原窗口恢复、身份、绘制和关闭前复核。
- **移动判定验证**　旧判断三个用例先失败，追加的过期中间记录用例也先失败。修后六组离线 77 通过、4 桌面忽略。真实点击后移动、主动输入取消、同链接静止对照待父会话验收。采样不能证明两次检查间的每个短暂动作。
- **GitHub 更新说明（移动判定草稿）**　开启增强接管后，点击文件夹链接再移动鼠标，有时会让资源管理器重新出现。现在会核对系统的鼠标移动记录，减少误取消。检测到按键、按下鼠标按钮或无法确认输入时，会保留原窗口。
- **最终优化 Dev 独立复测（2026-12-19，Codex）**　17:34:48 版使用隔离配置。两轮 Shell 单选、全新 /select 和 Shell 双选均匹配目标标题并回收原窗。按 WinEvent 从首次显示计，含复显共可见 31–94 ms，目标标题分别在 562–641、1359–1422、406–453 ms 出现。单独在隐藏后正常退出 Dev，原窗可见且原文件仍选中。另跑 4 项桌面探针全部通过。详见 12-19-s2-dev 交接。未直接在微信、Codex 客户端点击，仍待用户验收。
- **现象及来源**：2026-12-19 用户验收 BUG-046 后反馈“速度太慢了，加快一些”。开启增强接管，从外部应用定位文件，等待 OrielFolder 选中目标。
- **严重**：S3　**状态**：已修（c8f5854；用户 2026-12-21 验收通过）。期望缩短已有明确选区时的等待，保留关闭前复查。
- **直接打开目录复现**　用户点击 Codex「打开测试版所在文件夹」，Explorer 闪现后恢复。父测 17:34:48 Dev 直接打开同一目录两次，首显后 63 / 62 ms 隐藏，547 / 515 ms 复显且去标记，零选区，未匹配到目标。期间输入时间有变化，具体取消点待诊断。此前成功用例均含选区。
- **隔离对照（2026-12-19，父会话实测）**　无输入变化时，17:34:48 优化 Dev 直接打开 `oriel-v2/build/053-fast-target/release`，首显后 46 ms 隐藏，4015 ms 归还，选区为零，Dev 未进入目录。18:10:22 调试 Dev 预热后打开同一路径，首显后 47 ms 隐藏，492 ms 真实视图替换且无选区，1043 ms 确认空选区稳定，1125 ms 出现目标标题，1165 ms 完成。另测全新空目录、预热普通目录均成功，共 3/3。此前有输入变化且一秒内取消的样本原因仍未确认，不能归为同一原因。用户实际点击尚待复测。
- **原因和修复（2026-12-19，Codex Work）**　预热窗一直强制要求非空选区，首个空快照还会结束复显等待。原逻辑可能将尚未替换的占位视图固定为目标。直接打开目录时先排除原预热空视图，核实唯一活动视图、同一标签和真实本地目录，稳定至少 280 ms，预热窗等过首秒，新窗保留 460 ms 下限。预热原窗在空选区等待期内仍可按原首秒限制复显一次。迟到的实际选区按原流程复核。保留输入、身份、恢复和绘制回执检查。约半秒提前归还的直接原因仍待父测。
- **验证**　3 个回归先失败，修改后离线定向 72 通过，4 个桌面用例忽略。按交接复测直接打开本地目录、文件定位、取消与恢复。
- **直接打开目录收尾（2026-12-19，Codex Work）**　仅移除 `window/explorer/native.rs` 的临时跟踪，接管条件和安全检查保持不变。同批 72 项通过，4 个桌面用例忽略，fmt、Clippy、差异检查通过。18:21:55 优化 Dev 主程序、双架构代理及 184 份配套副本核对通过。待父会话实测该版。用户复测 Codex「打开测试版所在文件夹」，确认进入目标目录、没有误选文件、原窗不再恢复。另测微信和 Codex 定位文件的选中状态。
- **GitHub 更新说明（草稿）**　开启增强接管后，从其他应用直接打开文件夹时，预加载的资源管理器窗口可能因没有选中文件而留在屏幕上。现在会在确认目录稳定后接管，并等待可能稍晚出现的选中项。
- **原因**：旧实现固定等 180 ms 才读 Shell，非空选区再等 100 ms，首次未就绪按 120 ms 重试。新窗口还需等 Windows 注册和返回选区。
- **修复说明（2026-12-19，Codex）**：window/explorer/native.rs 按预热视图状态提前读取，Shell 未就绪逐步延长重试间隔。非空选区 24 ms 后复查，空选区保留原等待下限。关闭前仍要求绘制完成和窗口、选区复核。native/probe.rs 补测延迟及桌面计时。
- **验证**：56 项定向与 2 项桌面探针通过，fmt、Clippy、双架构 Dev 构建通过。隔离调试副本两轮顺序交叉，每版预热、全新、预热各两组，均正常选中并关闭临时窗口。从 SHOW 至绘制完成，预热中位数 558.5 → 488 ms，新建 /select, 1319 → 1417.5 ms。样本小，后者未证实改善。额外试跑有输入或视图变化导致保留窗口，不计为接管成功。详细原始数据见 S2 交接。用户复测微信、Codex 连续定位的手感和选中状态。
- **GitHub 更新说明（草稿）**：开启增强接管后，预加载的资源管理器窗口准备好选中文件时，OrielFolder 会更早读取并复核目标，减少固定等待。
- **续修原因（2026-12-19，Codex Work）**：前版在整个 Shell 注册、选区准备、Oriel 加载绘制和复核期间持续显示 Explorer，空选区轮询最长间隔 280 ms。恢复产生的再次 SHOW 虽未启动新任务，却也没有撤销原任务。
- **续修方法**：沿用增强开关。window/explorer.rs、explorer/native.rs 和新增 native/cover.rs 在后台核实新窗或未使用预热窗、系统映像、独立单标签和输入后异步隐藏，按窗口生命周期标记恢复。单独看护超时、撤销和存活窗口，hub.rs 接入退出撤销。保留隐藏根以下的可见性检查、稳定多选、真实加载绘制回执和关闭前复核。减少占位视图等待，16 ms 复查非空选区，空选区和 Shell 重试最长间隔 64 ms。测试见 explorer/tests.rs、native/cover.rs、native/probe.rs。
- **续修验证**：旧逻辑复现轮询间隔过长、重复 SHOW 未撤销。修后定向 61 项、fmt、Clippy、差异检查、独立双架构 Dev 构建及副本核对通过。4 项桌面测试仅编译列出。父会话按 12-19-s2-dev/handoff.md 限定新建样本，分开测首显到隐藏、到选中绘制与失败恢复。用户复测微信、Codex 单选、多选和连续定位。此次未实测速度，未动用户桌面。Explorer 消息线程挂起时恢复请求需等其处理，强杀进程不保证归还。
- **GitHub 更新说明（续修草稿）**：从其他应用定位文件时，等待系统返回选区会让资源管理器窗口停留较久。开启增强接管后，OrielFolder 会先临时隐藏符合条件的新窗口，更快复查选区，接管失败时恢复原窗口。
- **第二轮原因（2026-12-19，Codex Work）**：父测首版三个窗口在可见后 0–16 ms 已标记，采样可见时长 937/469/469 ms。首例未获确认已归还。异步隐藏排在初始化消息之后尚属推测。
- **第二轮实验**：仅改 explorer/native/cover.rs。在已有后台 STA 上，启动看护并释放 ACTIVE 后复核，再用 ShowWindow(SW_HIDE)。即使先前 SW_SHOWNA 已投递，撤销时也保留尚未返回的隐藏记录，看护可重投，迟到返回后再次归还。原关闭条件不变。调试输出只含调用微秒数与两个布尔值。
- **第二轮验证**：新增模拟用例在旧恢复逻辑上失败，修后定向 62 项通过，4 项桌面用例未运行。新版 private_restore 及实际闪窗、导航与失败归还均留父测。Explorer 卡住时同步调用可能占用一个后台名额，不保证即时隐藏。未认定提速。
- **GitHub 更新说明（第二轮草稿，待实测）**：开启增强接管后，OrielFolder 在后台请求隐藏符合条件的新资源管理器窗口。如果接管取消时隐藏操作仍未完成，OrielFolder 会在操作结束后再次请求恢复窗口。
- **第三轮（2026-12-19，Codex Work）** 父测两次 SHOpenFolderAndSelectItems 均失败。单标签切换时两个 DefView 被误判为多标签。仅对已隐藏的预热窗，在首次快照前核实原标签与占位视图，双视图同属原标签时每 8 ms 复核，收敛到一个再读，沿用原租期与恢复。两项模拟先失败，修后 64 项通过，4 项桌面忽略。待父测。
- **GitHub 更新说明（第三轮草稿）** 修复了从其他应用定位文件时，资源管理器在同一标签内切换视图可能导致 OrielFolder 中断接管的问题。
- **第四轮（2026-12-19，Codex Work）** 父测 SHOpenFolderAndSelectItems 在首显后约 313–390 ms 自动复显，事件和可见性检查均可能中断接管。仅在首秒且首个有效快照前，对带原标记、需要选区的预热原窗匹配一次 SHOW，原 STA 复核输入和原单标签后补藏一次，沿用原租期、复核和恢复。+313 ms 回归先失败，修后 Explorer 43 项通过，4 项桌面忽略，待父测。
- **GitHub 更新说明（第四轮草稿）** 从其他应用定位文件时，Windows 有时会再次显示预加载的资源管理器窗口。OrielFolder 现在会识别这次自动显示，继续核对并选中目标文件。
- **第四轮调试版父测（2026-12-19）** 共 8/9 成功。末轮 Shell 单选、全新 `/select,`、Shell 双选均成功，依次累计可见 47 / 0 / 93 ms（WinEvent，第二项独立采样 15 ms），首显到 Oriel 目标标题 656 / 1672 / 578 ms。首轮单选失败一次，隐藏后 270 ms、自动复显前报 `phase=initial stage=window_changed`，`placeholder=false`，390 ms 已归还。该日志无法定位到具体检查，标题时间也不能证明选区绘制完成。
- **第五轮原因和修复（2026-12-19，Codex Work）** 模拟证实，原标签枚举到旧占位和新视图后，若旧占位在 IsChild 前销毁，原逻辑会误撤销。第四轮那次失败的具体原因仍待确认。仅在 explorer/native/cover.rs 对首个有效快照前的预热双视图额外复核一次。新视图须属于原标签，旧句柄须已失效，再枚举只剩同一标签和该新视图才回到原检查循环。旧视图仍存活但移出标签、换标签、出现其他视图或身份不明均撤销。保留租期、输入、绘制、关闭与失败恢复检查。清除该文件及 explorer/native.rs 的临时调试输出。
- **第五轮验证**　旧判断回归测试先报 window_changed，修后六组离线测试 69 项通过、4 个桌面用例忽略，fmt、定向 Clippy、差异检查通过。17:34:48 优化 Dev 主程序和双架构代理已核实，184 个配套文件与来源逐字节一致。父会话将独立实测最终版，微信、Codex 客户端单选、多选及连续定位的速度与选中状态仍未验收。
- **GitHub 更新说明（第五轮草稿）** 从其他应用定位文件时，如果资源管理器恰好在检查期间销毁了预加载的旧视图，OrielFolder 可能中断接管。现在会复核原标签中是否只剩刚才识别的新视图，确认后继续核对选区。

### BUG-054 外部打开文件夹或定位文件后主窗口仍在后台

- **已发布**　[v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)（2026-12-20，发布提交 f4a5a97，实现 c8f5854），已核对中英文正文。用户批准纳入发布，未实测项仍待复核。

- **来源** 用户报告（2026-12-19）“现在选中后他不能窗口置顶，改成打开文件夹自动让他置顶”。关联 BUG-046、BUG-053。
- **现象和复现** 让已有主窗口被其他应用遮挡，从外部打开目录或定位文件，目标已打开或选中，窗口却可能仍在后面。
- **期望和影响** 用户应立即看到目标。恢复最小化或托盘隐藏的目标窗，请求激活并一次性排到普通窗口前面，切换应用后可以正常遮盖。
- **严重程度** S2
- **状态** 已修（c8f5854；用户 2026-12-21 验收通过）
- **优化版父测（2026-12-19，Codex）** 23:40:01 优化 Dev，隔离实例后台、最小化、托盘各 4 次。Shell 接管 9/9 原窗销毁，直接转发 3/3 成功。约 3.9 秒或 3.2 秒时目标均列可见普通窗口第一，未持续置顶，临时测试窗均可重新遮盖。UIA 读到单选 5/5、双选 2/2。6 次系统交还前台时观测到短暂退后，约 27–36 ms 恢复，键盘焦点仍在原应用。另跑第八轮忽略的桌面测试 4/4 通过。没有模拟输入，未实点微信或 Codex。详见[交接](tasks/12-19-s2-dev/handoff.md)。
- **第七轮父测** 23:29:47 调试 Dev 两组共 6 次通过。非预热最小化单选确认 rehide=true、preloaded=false。两组 UIA 实读单选和双选均正确。3.88 秒后 6 次 rank=0，均无永久置顶，临时普通窗能重新遮盖。4 次 Windows 交还前台时短暂退后，约 34–61 ms 恢复。
- **父测首轮** 22:28:24 版增强接管 2/6 成功，3 次标题已变但 4.5 秒内始终被挡，Explorer 还原，另 1 次最小化未接管。普通转发 2/3 成功，背景可见窗同样被挡。
- **验证** 旧逻辑离线模拟 2 项失败，修后 93 项通过，4 项桌面忽略，fmt、差异检查及 Debug Dev 构建通过。22:28:24 调试版主程序副本逐字节一致。未运行桌面测试，见 [交接](tasks/12-19-s2-dev/handoff.md)。
- **原因** 普通启动者可尝试授权前台，增强接管没有这一步。旧代码忽略激活结果，绘制后只核对可见、非最小化及目标内容，被其他窗口挡住也可能回执成功。具体客户端是否被系统拒绝激活待实测。
- **修复说明（2026-12-19，Codex Work）** window/hub.rs 区分外部和内部请求，forwarding.rs 恢复自有主窗口，在排队及恢复期间检查前台变化。请求激活未生效时用 HWND_TOP 在原层级前移一次，不增减置顶样式。explorer.rs 在目标绘制后只读核对前台或层级，失败不给回执，保留 BUG-053 的选区、取消、回收与归还逻辑。
- **第二轮原因及修复** HWND_TOP 成功仍可能被挡，原逻辑也会把附属窗当成遮挡。改用 EnumWindows 复核实际顺序。普通前移一次仍被挡且窗口组可安全恢复时，临时 HWND_TOPMOST 后立即 HWND_NOTOPMOST，两次都不激活。预先安排清理，验证置顶位，撤销失败只重试撤销。首帧未到位仅多等一帧，不重选或再前移，未核实不给回执。
- **第二轮验证** 旧行为定向 3 项失败，修后定向 97 通过、4 桌面忽略，格式、严格 Clippy、差异检查、离线 debug 构建通过。22:39:21 Debug Dev 主程序副本逐字节一致，最小化未接管原因和真实层级仍待父测。
- **第二轮父测** 22:39:21 版首次前移 9/9，4.5 秒保持 5/9。普通 IPC 3/3。增强接管激活被拒的 4 次，绘制回执成功后原 Explorer 销毁，Windows 将原前台窗移回 Dev 前。无输入时最小化单选、托盘双选分别在销毁后约 1 ms 回退。
- **第三轮修复** 仅增强接管中激活未生效、原前台一致且已收到绘制回执的请求，在 Quit 成功后由原接管线程等原窗口真正销毁，再等 16 ms 复核，向原主窗投递一次。原窗自然销毁后只沿用请求序号、代次和原截止时间。若失败归还、输入切换、前台变化、接管关闭、退出、目标隐藏或最小化、窗格或加载代次变化则放弃。仅普通层被挡且附属窗安全才无激活前移，立即撤销置顶。未增加线程。
- **第三轮验证** 离线模拟回执后重排先失败，修后 100 通过、4 桌面忽略，fmt、严格 Clippy、差异检查通过。22:49:56 Debug Dev 已交父测。22:54:58 优化 Dev 已核对 8 个 PE、184 份配套。真实销毁后层级及主动切换待验收。
- **第三轮父测与第四轮修复** 零输入下最小化单选 1138→1139 ms、托盘双选 386→387 ms，原前台是隐藏的 Explorer，自身销毁后 Windows 自动交还遮挡窗，原前台等值判断导致未投递。仅对此路径在 Quit 前记录最前的正常可见外部主窗。空前台只短等，确认原窗销毁且系统交还同一候选、输入和原请求未变，才允许原目标再做一次无激活视觉前移。其他前台切换仍取消。
- **第四轮验证** 原判断 3 项离线回归失败。修后定向 103 通过、4 桌面忽略，fmt、严格 Clippy、差异检查通过。23:00:31 调试 Dev 和 23:05:22 优化 Dev 各核对 8 个 PE、184 份配套。真实层级与主动切换仍待父测。
- **第五轮** 23:00:31 父测最小化多选、托盘目录分别于 588、1083 ms 销毁，1 ms 后回退。已投递但 UI 返回 None，新增逐项诊断，具体条件待父测。另证实销毁期 SHOW 失败也会被记为已归还。现仅原窗已可见或 SHOW 成功投递才据此取消，销毁后同步复核在途结果。旧逻辑 1 项失败，修后离线 105 通过、4 桌面忽略，fmt、严格 Clippy、差异检查通过。23:15:00 调试 Dev 已核对。
- **第六轮（2026-12-19，Codex Work）** 23:15:00 父测 A 组仅加载代次不符，B 组销毁事件引发的 SHOW 仍能投递。explorer.rs 和 native.rs 保留绘制代次检查，关闭后按原窗口、活动窗格、目录和完整选区复核，允许同目录刷新。native/cover.rs 保留恢复和重试，区分销毁撤销与既有回退。两项旧判断失败，修后离线 108 通过、4 桌面忽略。23:22:39 调试 Dev 已核对。最小化单选 repeat_show 仅补诊断，原因和真实层级待父测。
- **第七轮（2026-12-19，Codex Work）** 23:22:39 父测确认同目录刷新和销毁竞态修复。最小化单选时新窗没有复显状态，Shell 再次 SHOW 即撤销。旧代码离线复现相同诊断。现仅在首显起一秒内、已标记且预期 HIDE 已消费、尚未采到非空选区时匹配一次，复核输入、身份、原单标签及首个视图。无占位替换权，普通目录仍等至少 460 ms。112 通过、4 桌面忽略，格式、严格 Clippy、差异及调试副本核对通过。23:29:47 版待父测。
- **第八轮原因与修复（2026-12-19，Codex Work）** Windows 交还候选窗时，接管线程已确认纯鼠标移动，随后又要求输入时间和 Quit 前相同，导致放弃补前移。explorer/native.rs 现传递最后一次核实的输入时间，UI 只复读最新时间，读不到或投递后有新输入均取消。保留原前台和身份、请求序号、撤销、期限、恢复和目标检查。清除 forwarding.rs、explorer.rs、explorer/native.rs、explorer/native/cover.rs 临时跟踪及专用字段和分支，同步 explorer/tests.rs。绘制回执仍核对代次。
- **第八轮验证** 原候选窗判断离线 26 通过、1 失败，修后定向 113 通过、4 桌面忽略。格式、严格 Clippy、差异检查及指定优化 Dev 构建通过。23:40:01 主程序与 deps、184 份配套与来源逐字节一致，8 个 PE 架构正确，未检出临时诊断。已通知父测，最终版桌面结果待验收。见[交接](tasks/12-19-s2-dev/handoff.md)。
- **复测** 背景、最小化、托盘隐藏各测外部打开目录、单选和多选，核对选区、原窗去向、前台和窗口顺序。对比静止和点击后自然移开鼠标，检查主动点击、按键或切换应用后不会再前移。再测普通 Folder 和 Select、打开后切换及已有置顶偏好。
- **GitHub 更新说明（草稿）** 从其他应用打开文件夹或定位文件时，资源管理器在初始化时再次显示，或关闭时 Windows 把其他窗口移回前面，都可能让目标窗口被挡住。现在会核实原窗口和选区，识别正常移开的鼠标，必要时将目标窗口移到普通窗口前面，之后仍可正常切换应用。

### BUG-055 Dev 版接管打开和保存对话框后，正式版只提示“其他应用”且无法切换

- **来源** 用户报告 2026-12-20，截图及原话“他现在显示这个，帮我看是哪个应用在用”“直接更改给我，然后把这个计入新bug”。
- **现象与影响** 正式版 v2.0.2 的“接管系统保存和打开对话框”开关灰显，提示“其他应用正在管理这些对话框。”用户无法从设置中识别占用者或切回正式版。
- **复现** 在 Dev 版开启对话框接管，退出 Dev 版并保留注册，再打开正式版的高级设置查看该项。
- **原因** 现场 Dev 主进程已退出，当前用户 32 位和 64 位的打开、保存共四项注册仍指向 Dev 版代理。file_dialog_reg.rs 的 query_at 按当前版本代理文件名判断归属，advanced_page.rs 统一显示外部冲突并禁用开关。
- **期望** 明确标出占用者为 OrielFolder Dev，提供安全的切换指引或经用户确认后切换。保留未知第三方注册的冲突保护。
- **现场处理与验证** 2026-12-20 Codex 已备份原值，将本机四项注册切回正式版。核对两个架构的有效注册，分别创建打开和保存 COM 对象，4/4 成功并观察到对应正式版代理加载。未操作真实文件选择窗口，未改产品代码。
- **修复说明（2026-12-21，Claude 2.0.3 · BUG-055 计划和审查，Codex 编码，未提交）**
  - **原因（已确认）**：`file_dialog_reg::query_at` 只认本身份的代理文件名，凡不是自己的一律记为 `has_foreign_conflict`；设置页据此灰掉开关、只显示「其他应用正在管理这些对话框」。另一个 OrielFolder 身份（Dev ↔ 正式版）的注册和未知第三方被当成同一种情况，所以既看不出占用者，也没有切换入口。卸载（`OrielFolder.iss` 的 `RestoreDialogView`）和 `disable_at` / 宿主缺失自愈本来就只删除指向自己代理的项，不会误删对方，这部分未改。
  - **做法**：
    - `crates/oriel-shell/src/file_dialog_reg.rs`：每个视图（x64 / x86）、每个槽位分别归为本身份 / 另一 OrielFolder 身份（按对方同视图的代理文件名 `OrielFolderDev.FileDialogProxy(32).dll` / `OrielFolder.FileDialogProxy(32).dll` 识别，沿用原有路径校验）/ 未知第三方。`RegState` 新增 `sibling_owner`（对方的显示名），`has_foreign_conflict` 只表示未知第三方。新增 `switch_at` / `switch_current`，复用 `enable_with` 的写入和单次回滚：允许覆盖对方身份的项，仍拒绝第三方（不写任何东西）；写入中途失败时把对方原值和 `ThreadingModel` 还原。普通开启 `enable_at` 不变，遇对方身份仍报冲突，不静默抢占。
    - `crates/oriel-ui/src/window/settings_window/advanced_page.rs`、`advanced_actions.rs`：被对方占用时开关仍禁用，说明改为「{对方} 正在管理这些对话框。」，卡片下出现「改用 {本应用}」按钮；点后行内出现警告提示（本应用将接管、对方不再接管、可在对方设置里切回）和「切换」「取消」，点「切换」才在工作线程切换并刷新；失败时显示失败提示并重新查询归属。第三方（含第三方与对方混合）仍显示原冲突文案、不出现切换按钮。文件对话框这一项改为一张卡片（高级页卡片 4 → 5）。
    - `crates/oriel-core/locales/*.txt`（10 种语言）：新增 `Settings_FileDialogTakeoverOwner` / `Switch` / `ConfirmPrompt` / `Confirm`。
  - **验证**：`cargo test -p oriel-shell --lib file_dialog_reg` 14/14（新增 6 条：Dev↔正式版两个方向的占用识别和确认切换、切换后对方 `disable_at` 与宿主缺失自愈不删本身份的项、第三方优先且切换不写入、x64/x86 不一致和部分为空可切换、跨视图写入失败还原对方路径和 ThreadingModel；注册夹具在 Codex 沙箱内拒绝访问，由 Claude 在沙箱外运行，只写 `HKCU\Software\OrielFolderDevTest\…`）；`cargo test -p oriel-ui --lib settings_window` 62/62（含新增行内确认、忙碌、第三方无切换按钮测试）；`cargo test -p oriel-core --test catalogue all_` 2/2；`cargo fmt --check`、`cargo clippy -p oriel-shell -p oriel-ui -p oriel-core --all-targets -- -D warnings`、`cargo check -p oriel-app --features release` 均通过（release 检查有 5 条 `updater.rs` 原有 dead_code 警告，与本条无关）；`tools\build-dev.ps1` 退出码 0，产物 `build\oriel-target\release\OrielFolderDev.exe`（本机未装 i686 目标，32 位适配器未重编，沿用 12-20 的旧文件；本条未改适配器）。未读写真实 `HKCU\Software\Classes\CLSID`。
  - **未验证**：实机界面（提示换行、按钮位置）和真实注册切换需用户复测；正式版看到 Dev 占用这一方向要等 2.0.3 正式版发布后才能实机看到（本机正式版是 2.0.2）。已知边界：真实注册下若某身份的 x86 代理文件不存在，会跳过 x86 视图（原有行为，未改），此时该视图的占用不参与判断和切换。
  - **用户复测步骤**（会改真实注册；本机现状四项指向正式版）：① 用 `tools\run-dev.ps1` 启动 Dev，打开 设置 → 高级 →「接管系统保存和打开对话框」：应显示「OrielFolder 正在管理这些对话框。」，开关灰，下面有「改用 OrielFolder Dev」按钮。② 点按钮，出现黄色提示和「切换」「取消」；点「取消」收起；再点按钮 →「切换」。③ 状态变为「已开启」、开关可用；在记事本里「另存为」应弹 Dev 的保存框（32 位程序同理）。④ **还原到正式版**：在 Dev 里关掉这个开关（只删 Dev 的四项），退出 Dev，打开正式版设置开启接管，确认记事本「另存为」弹正式版的框。
- **GitHub 更新说明（草稿）**
  - 中文：同时装有 OrielFolder 和 OrielFolder Dev 时，若对话框接管被另一个版本占用，设置里只显示「其他应用正在管理」且无法切回。现在会显示具体是哪个版本在管理，并可在确认后一键切换到当前版本；未知的第三方程序仍受保护、不会被覆盖。
  - English: When the Open/Save dialog takeover was held by the other OrielFolder edition, Settings only said “Another application manages these dialogs” and offered no way back. Settings now names the edition in charge and lets you switch to the current one after confirming; registrations from unknown third-party apps are still left untouched.
- **用户验收** 2026-12-21 用户在 Dev 实机复测，原话「测试通过了」。
- **严重程度** S2。**状态** 已修（`7ed4f1a`）。

### BUG-056 一键更新时对话框代理 DLL 正被其他应用加载，覆盖失败导致更新回滚

- **来源** 2.0.1 发布时记下的风险（`release-2.0.1`、`release-2.0.2/scope.md`「发布前必做」），2.0.2 只在发布正文里提醒用户先退出相关应用。2.0.3 区 2026-12-21 核对后登记。
- **现象与影响** 开启「接管系统保存和打开对话框」后，任何弹过打开 / 保存框的应用都会加载 `OrielFolder.FileDialogProxy.dll`（x64）或 `OrielFolder.FileDialogProxy32.dll`（x86）。一键更新或手动覆盖安装时，Inno 直接覆盖被占用的 DLL 会失败；`/UPDATE` 模式随即从 `{app}.update-backup` 还原，用户看到更新失败。
- **位置（登记时只读核对，修前再核）** `tools/installer/OrielFolder.iss` 第 140–141 行：`{#ProxyDll}` 单独一行 `ignoreversion`，`{#ProxyDll32}` 随 `{#Payload}\*` 通配复制，都没有先改名旧文件的处理。
- **期望** 安装前把正在使用的旧代理 DLL 改名（同目录，例如 `*.dll.old-<时间>`），新文件写入原名；已加载的进程继续用改名后的旧文件，新进程加载新文件。改名后的旧文件在下次安装 / 卸载时清理，卸载不留残留。失败时 `/UPDATE` 回滚仍能还原。
- **原因** 安装脚本 `[Files]` 直接覆盖 `{app}` 里的代理 DLL。被其他进程加载（映像映射）的 DLL 不能覆盖，静默安装在该文件处默认 Abort（退出码 5）；`/UPDATE` 的还原又要把备份里的旧代理复制回同一个仍被占用的原名，同样失败，结果是「更新失败 + 还原失败 + `{app}.update-backup` 残留」（2026-12-21 修前包实测，比登记时描述的更糟）。同卷改名已加载的 DLL 则可以成功。
- **修复说明**
  - 2026-12-21，Claude（计划 / 审查 / 实测）+ Codex（代码，2 轮）。只改安装脚本，两个身份共用 `[Code]`，未改 `[Files]`、`[Setup]`、Release 专用段、`PrepareToInstall` / `/CLOSEAPP`，不需要管理员权限。
  - `tools/installer/OrielFolder.iss`：
    - ssInstall（备份和 `RemoveStale` 之后）：先删以前留下的 `<代理名>.old-*`（删不掉就留着），再把 x64 / x86 两个代理改名为同目录 `<代理名>.old-<yyyymmddhhnnsszzz>`（重名加 `-1`…），记下本次改名。新文件由 `[Files]` 写到原名；已加载旧文件的进程继续用改名后的文件。
    - ssPostInstall（成功）：本次改名的若原名缺失（载荷没带）就改回去，否则尝试删掉旧文件（仍被加载就留到下次）；再清一遍旧文件。没人占用时一次更新后不留 `.old-*`。
    - 失败（`DeinitializeSetup`）：先照旧 `/UPDATE` 还原备份，再对本次改名的：原名缺失就改回原名（Inno 自己的回滚会删掉刚写入的新代理，非 `/UPDATE` 失败时靠这一步避免注册指向不存在的 DLL）。
    - 备份 / 还原：`CopyTreeNoReparse` 和 `PruneExtraFiles` 在 `{app}` 顶层跳过 `.old-*` 代理文件，被占用的旧文件不进备份、不被覆盖或删除，还原不再因它中断；改名在备份之后，所以还原后的原名一定是旧版代理。
    - 卸载（`usUninstall`，在 `RestoreFileDialogProxy` 之后，顺序不变）：原名的两个代理也改名，然后所有 `.old-*` 能删就删，删不掉就同卷移到 `%TEMP%`（跨卷或失败则留下并记日志），`{app}` 因此能被 `dirifempty` 删掉。未用 `restartreplace` / 重启删除（低权限安装下需要管理员）。
  - `tools/build-installer.ps1`：Dev 载荷在构建目录里有 `OrielFolderDev.FileDialogProxy32.dll` 时也带上（没有只警告），与正式版载荷一致，Dev 安装包可测 x86。
  - **验证**：测试脚本 `D:\project\Orielfolder\oriel-tests\tools\bug-056\Test-Bug056.ps1`（隔离：`/DIR` 到 `oriel-tests\runs\bug-056\<run>\app`，子进程 `ORIEL_INSTANCE_SCOPE=m10test`、`LOCALAPPDATA` / `TEMP` 指向 run 目录；用测试 AppId 和测试注册根 `Software\OrielFolderDevTest\m10-2\Classes`；x64 / x86 PowerShell 进程 `LoadLibraryW` 占用代理；按 NTFS 文件 ID 判断哪个是被占用的旧文件）。修前包（HEAD 版脚本）`-Expect Broken`：S1 占用中 `/UPDATE` 退出码 5，`Defaulting to Abort … FileDialogProxy.dll`，还原 `FileCopy failed`、备份残留，PASS（复现成立）。修后包 `-Expect Fixed`：S0 全新安装；S1 x64+x86 占用中 `/UPDATE` 退出码 0、原名换成新文件、各留一个 `.old-*` 且就是被占用的那个、无备份残留；S2 占用中 `/UPDATE /M10TESTFAIL` 中途失败，退出码 5、备份还原并删除、原名在、被占用的旧文件仍在；S3 结束占用后 `/UPDATE` 退出码 0、`{app}` 无 `.old-*`；S4 占用中卸载，`{app}`、卸载项、开始菜单快捷方式都已删除，被占用的旧文件移到 TEMP——全部 PASS。第 1 次修后实跑发现 `GetDateTimeString` 的 Char 参数传了空字符串（运行时 Type Mismatch，改名没发生），第 2 轮已修。ISCC 7.1.1 编 Dev 包通过（只有原有的 `FileCopy` 改名提示）。结果：`D:\project\Orielfolder\work\releases\release-2.0.3\BUG-056\results\`；修后测试包：`D:\project\Orielfolder\oriel-tests\runs\bug-056\post-installer\`。未改 Rust，未跑 cargo。
  - **未验证**：非 `/UPDATE` 安装中途失败时把原名改回（逻辑已审查，S2 日志证实 Inno 回滚会删掉新代理，但该分支没有实装触发）；改名重名编号；卸载时 TEMP 跨卷 / 不可写；正式身份安装包未编译（只做静态核对，与 Dev 同一段 `[Code]`）；真实用户场景（正式版一键更新时记事本等进程正占用代理）要等 2.0.3 正式包。
  - **用户复测步骤**（可选，本机不装正式版）：① PowerShell 运行 `powershell -NoProfile -ExecutionPolicy Bypass -File D:\project\Orielfolder\oriel-tests\tools\bug-056\Test-Bug056.ps1 -Installer D:\project\Orielfolder\oriel-tests\runs\bug-056\post-installer\OrielFolderDev-2.0.2-x64-Setup.exe -Expect Fixed`，应输出 S0–S4 PASS 和 `PASS Fixed, x86 present`（会短暂出现隔离的 Dev 窗口并被自动关闭；开始菜单会临时出现再删掉「OrielFolder Dev」）。② 正式版发布后：开启对话框接管，开着记事本「另存为」框（或用过另存为的记事本），在关于页一键更新，应更新成功；记事本再次「另存为」正常。
- **GitHub 更新说明（草稿）**
  - 中文：开启「接管系统保存和打开对话框」后，如果其他应用正加载着对话框组件，一键更新会失败并可能还原不完整。现在安装程序会先把正在使用的旧组件改名让位、再写入新版本，旧组件在下次安装或卸载时清理，更新无需先关闭其他应用。
  - English: With the Open/Save dialog takeover enabled, a one-click update could fail, and its rollback could be incomplete, when another app had the dialog component loaded. The installer now moves the in-use component aside before writing the new one and cleans up the old copy on the next install or uninstall, so other apps no longer need to be closed first.
- **用户验收** 2026-12-21 用户运行 `Test-Bug056.ps1 -Expect Fixed`（run `20261221-131036-004`），S0–S4 全部 PASS、x86 present，原话「测试通过了」。
- **严重程度** S2。**状态** 已修（`c98e928`）。

### BUG-057 预览音频 / 视频文件时程序闪退

- **来源** 2026-12-21 用户复测 IMP-007：在 `Downloads` 选中一个 MP4 准备删除，程序直接闪退（日志 `%LOCALAPPDATA%\OrielFolderDev\Logs\20261221-070158-80904.log`、`20261221-070250-80636.log`，dump `dumps\20261221-070233-80904.dmp`、`20261221-070253-80636.dmp`）。
- **现象与影响** 只要预览窗格或快速预览加载音频 / 视频文件就闪退，删除等后续操作也来不及执行。Dev 和正式版都有，v2.0.0、v2.0.1、v2.0.2 都受影响。
- **位置** `crates/oriel-ui/src/window/preview/payload.rs:283`：`values[4..].clone_from_slice(&media_values(kind, &props))`。日志：`panic thread=Some("preview"): ... destination and source slices have different lengths`。
- **原因** M8.9（`a78c14f`，2026-12-04）为「Git 最后提交」把预览属性数组从 9 项扩成 10 项（`worker.rs`、`payload.rs`），这一行没跟着改：目标切片 `values[4..]` 变成 6 项，`media_values` 只返回 5 项，`clone_from_slice` 必然 panic。
- **修复说明**
  - 2026-12-21，Claude（计划 / 审查 / 沙箱外补测）+ Codex（代码）。只改 `crates/oriel-ui/src/window/preview/payload.rs`：`values[4..4 + fields.len()].clone_from_slice(&fields)`，按 `media_values` 实际返回的 5 项写入索引 4–8，保留索引 9 的 Git 最后提交。排查了预览代码里其他按 9 / 10 项的下标与切片（`preview.rs`、`quicklook.rs` 用 `zip` 只迭代 5 项，`panel.rs` 单独更新 Git 字段），没有同类问题。
  - 回归测试 `media_tests::load_media_preserves_git_last_commit`：`shell = None`（不读文件、不启动 Media Foundation），MP4 / MP3 各一次，断言不 panic、索引 4–8 为媒体字段、索引 9 不被覆盖。
  - **验证**：旧代码上新测试在原位置 panic（`payload.rs:283:17 ... different lengths`），修后通过；`cargo test -p oriel-ui --lib preview` 沙箱内 31 项通过，另 2 项（`uia_pdf_snapshot_...`、`archive_render_uses_staged_file_in_both_views`）沙箱写不了测试目录，由 Claude 在沙箱外补跑（日志 `D:\project\Orielfolder\work\releases\release-2.0.3\BUG-057\claude-tests.log`）；`cargo fmt --check`、`cargo clippy -p oriel-ui --all-targets -D warnings` 通过。
  - **未验证**：真实媒体文件的预览窗格 / 快速预览、封面与播放，待用户在 Dev 实机复测。
  - **用户复测步骤**：运行 `Start-Process 'D:\project\Orielfolder\oriel-v2\build\oriel-target\release\OrielFolderDev.exe'` → 打开含 MP4 / MP3 的文件夹（例如 `Downloads`）→ 打开预览窗格，单击视频和音频文件、按空格快速预览：不闪退，显示分辨率 / 时长 / 比特率等属性。
- **GitHub 更新说明（草稿）**
  - 中文：修复预览音频或视频文件时程序闪退的问题。v2.0.0、v2.0.1、v2.0.2 都受影响：在预览窗格或快速预览里选中 MP4、MP3 等文件会让 OrielFolder 直接退出。原因是加入「Git 最后提交」预览项后，音视频属性写入位置没有跟着调整。
  - English: Fixed a crash when previewing audio or video files. v2.0.0, v2.0.1 and v2.0.2 are affected: selecting an MP4, MP3 or similar file in the preview pane or Quick Look closed OrielFolder. The audio/video details were written to the wrong slots after the "last Git commit" preview field was added.
- **用户验收** 2026-12-21 用户在 Dev 预览 `Downloads` 里的 MP4 并继续删除测试，原话「都通过」。
- **严重程度** S1。**状态** 已修（`eaa0bbc`，用户 2026-12-21 复测通过）。

### BUG-058 iCloud 云盘文件夹里删除文件失败（0x8007017B，云同步提供程序不支持）

- **来源** 2026-12-21 用户验收 IMP-010 时发现（与 IMP-010 无关）。用户截图：在 `%USERPROFILE%\iCloudDrive\…\` 选中 `report.docx`（0 KB，Word 文档，带云同步绿勾）按删除，底部提示「删除 report.docx 失败 %USERPROFILE%\iCloudDrive\…\report.docx: 操作不受云同步提供程序支持。(0x8007017B) (379)」。用户说正式版（2.0.2）和 Dev 都会出现。
- **现象与影响** iCloud 云盘（Windows 版 iCloud，Cloud Files 提供程序）同步文件夹里的文件按 Delete 删不掉，只弹失败提示，文件原样留着；用户只能改用资源管理器。其他 Cloud Files 提供程序（例如不支持回收的第三方云盘）可能同样受影响；OneDrive 未见报告。
- **环境（只读核对）** 同步根 `iCloudDrive!<SID>!Personal`（显示名「iCloud 云盘」）已注册，`iCloudDrive.exe` 在运行；`report.docx` 长度 0、属性 `Archive | ReparsePoint`（0x420，已在本地、未固定），同目录其他文件同样是 0x420 占位文件。日志不记录删除失败的错误码（只有 `command: Delete`），无法从日志进一步确认。
- **位置（只读，2.0.3 工作区含 IMP-007 未提交改动，修前再核）**
  - `crates/oriel-shell/src/fileops.rs` `delete_batch`：普通 Delete 用 `IFileOperation`，标志 `FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE`（IMP-007 后走 `recycle_only`）。
  - 同文件 `Sink::PreDeleteItem`：IMP-007 只在 Shell 预先判定「不能回收」（`flags` 不含 `TSF_DELETE_RECYCLE_IF_POSSIBLE`）时记 `NotRecyclable` 并否决。
  - 同文件 `Sink::PostDeleteItem`：`hr` 不是成功码时一律记 `DeleteResult::Failed { code, message }`；`code()` 把 `0x8007017B` 折成 `379`，消息即系统文案「操作不受云同步提供程序支持」。
  - `crates/oriel-ops/src/executor.rs`（约 364 行）：只有 `NotRecyclable` 会变成 `NOT_RECYCLABLE` 错误，触发 IMP-007 的「无法移入回收站，是否永久删除」确认（`crates/oriel-ui/src/pane/edit_ops.rs` `ask_delete(.., refused = true)`）；`Failed` 只显示失败提示。
- **原因（推断，待真实 iCloud 环境确认）** C 盘有回收站，Shell 在 `PreDeleteItem` 时认为可以回收（带 `TSF_DELETE_RECYCLE_IF_POSSIBLE`），IMP-007 的否决不触发。真正移入回收站时，要把文件改名 / 移出同步根到 `C:\$Recycle.Bin`，iCloud 的 Cloud Files 过滤驱动在这一步拒绝，返回 `ERROR_CLOUD_FILE_NOT_SUPPORTED`（379，`0x8007017B`），于是 `PostDeleteItem` 收到失败 `hr`。OrielFolder 把它当普通失败，既不回收也不提供永久删除。资源管理器在同一情况下通常会弹「无法移入回收站，是否永久删除」（或在提供程序也拒绝删除时报同样的 0x8007017B）；本机没有真实复测资源管理器（不在用户 iCloud 文件上做删除），这点待用户在一个丢弃用的测试文件上对照。2.0.2 正式版代码同样走这条路径（IMP-007 之前只是没有 `PreDeleteItem` 否决），所以正式版和 Dev 都会出现。
- **复现** 需要真实 iCloud 云盘同步文件夹（本机有，但按要求不删用户文件）；`oriel-tests\` 下没有 Cloud Files 提供程序环境，自动化无法复现。建议用户复现：在 iCloud 云盘里新建一个丢弃用的 `bug058-test.txt`，等出现绿勾后分别用资源管理器和 OrielFolder 按 Delete 对照。
- **建议修法（未实施）**
  1. `fileops.rs` 回收模式（`recycle = true`）下，`PostDeleteItem` 的 `hr` 若是云文件错误（至少 `0x8007017B` ERROR_CLOUD_FILE_NOT_SUPPORTED；同族 `ERROR_CLOUD_FILE_*` 其他码（例如 362 提供程序未运行）是否也要这样处理，修时按实测定范围）且文件仍存在，记为 `DeleteResult::NotRecyclable` 而不是 `Failed`。这样直接复用 IMP-007 已有的「无法移入回收站 → 确认后永久删除」流程，不新增界面和文案。
  2. 用户确认永久删除后走 `recycle = false` 的 `IFileOperation` 删除（在同步根内删除，提供程序会把删除同步到云端，iCloud 网页版「最近删除」通常还能找回）。若提供程序连永久删除也拒绝（同样 379），保持现在的失败提示即可（与资源管理器一致），不要循环再问。
  3. 测试：单元测试覆盖「回收模式 + `PostDeleteItem` 返回 0x8007017B → `NotRecyclable`」与「永久删除模式下 379 仍是 `Failed`」；无法自动化真实 iCloud，由用户在丢弃用测试文件上实机复测。
  4. 依赖 IMP-007（`NotRecyclable` → 确认永久删除的流程在 IMP-007 未提交改动里），应在 IMP-007 提交之后修，或同一批提交。
- **用户补充** 2026-12-21：「现在修，目前OneDrive可以用但icloud还是不行」（用户在含 IMP-007 的 Dev 上对照：OneDrive 文件夹删除正常，iCloud 仍失败）。
- **修复说明**
  - 2026-12-21，Claude（计划 / 审查 / 补测）+ Codex（代码，1 轮）。只改 `crates/oriel-shell/src/fileops.rs`，复用 IMP-007 的「无法移入回收站 → 确认后永久删除」流程，不新增界面和文案。
  - BUG-058 的改动块（叠在 IMP-007 未提交改动上，可按块拆分）：① 新增常量 `CLOUD_NOT_SUPPORTED` 和函数 `delete_failure(recycle_only, e)`：只有用户回收删除（`recycle_only`）遇到 379 时记 `NotRecyclable`，其余照旧 `Failed`；② 新增函数 `batch_vetoed`：除原有「有 `NotRecyclable`」外，整批 `PerformOperations` 返回 379 且排队多于 1 项时也算否决，让没有回调的项目逐个重试；③ `delete_batch` 里三处调用：`DeleteItem` 入队失败改用 `delete_failure(false, ..)`（行为不变）、`vetoed` 改用 `batch_vetoed`、无回调的单项继承整批 379 时归为 `NotRecyclable`；④ `Sink::PostDeleteItem` 失败分支改用 `delete_failure`；⑤ 原 `failed()` 不再使用已删除；⑥ 3 个单元测试 `bug058_*`。③④ 改了 IMP-007 已有的几行（原 `vetoed` 表达式、`failed(e)` 调用），其余为新增。
  - 永久删除（Shift+Delete、确认后的永久删除）和替换冲突时回收旧文件（`only = false`）遇到 379 仍是失败，不会循环询问。只处理 379；同族其他云文件错误码（例如 362 提供程序未运行）不在本次范围。
  - **验证**：Codex 先写的 3 个 `bug058_*` 测试在旧逻辑下失败（退出码 101：379 记成 `Failed`、混合批次该重试的项目没入队），修后通过。Claude 沙箱外补跑：`cargo test -p oriel-shell --lib -- bug058 imp007` 7 通过（3 项真实 Shell 用例按标记忽略），再用 `--ignored imp007` 跑 3 项真实 Shell 回归（同批否决、UNC + 本地、3 个 UNC + 本地）全部通过；`cargo fmt --check`、`cargo clippy -p oriel-shell --all-targets -- -D warnings` 通过。日志 `D:\project\Orielfolder\work\releases\release-2.0.3\BUG-058\claude-tests.log`。
  - **未验证**：真实 iCloud 删除（没有云同步提供程序测试环境，也不碰用户文件），iCloud 是否允许确认后的永久删除。待用户用丢弃用的测试文件复测。
  - **用户复测步骤**：关掉 Dev → 构建 Dev → 在 iCloud 云盘里新建丢弃用的 `bug058-test.txt`，等出现绿勾 → Dev 里选中按 Delete：应弹「无法移入回收站，是否永久删除」，确认后文件消失；取消则文件保留。另在 OneDrive 或本地删一个测试文件，应照旧进回收站、能撤销。
- **GitHub 更新说明（草稿）**
  - 中文：修复在 iCloud 云盘文件夹里删除文件失败、提示「操作不受云同步提供程序支持」的问题。iCloud 不允许把文件移入回收站，OrielFolder 之前直接报错；现在会提示无法移入回收站，确认后永久删除。
  - English: Fixed deleting files in iCloud Drive folders failing with "The operation is not supported by the cloud sync provider". iCloud does not let files be moved to the Recycle Bin; OrielFolder now says so and permanently deletes them after you confirm.
- **用户验收** 2026-12-21 用户在新构建的 Dev 上用丢弃用的 iCloud 测试文件复测，原话「通过」（弹出无法移入回收站的确认，确认后删除成功）。用户追问能否改为移入回收站：iCloud 本身拒绝移出同步根，只能「先复制到本地再回收」，用户决定不做（原话「不用，现在这样就行」）。
- **严重程度** S2。**状态** 已修（`d4b7186`，与 IMP-007 同批提交；用户 2026-12-21 复测通过）。

### BUG-059 7z 压缩包不能像 ZIP 一样在 OrielFolder 里直接打开，双击会跳到资源管理器

- **来源** 用户报告 2026-12-22，原话「7z不能像普通zip一样直接本地打开，双击会弹去explorer」。
- **现象** 双击 `.7z` 文件时，没有在 OrielFolder 里打开浏览，而是弹出 Windows 资源管理器。
- **复现** 在 OrielFolder 里找一个 `.7z` 文件 → 双击。对照：双击普通 `.zip` 会在 OrielFolder 里直接打开。
- **期望** `.7z` 和 `.zip` 一样，双击后直接在 OrielFolder 里浏览内容，不跳到资源管理器。
- **影响** 用 OrielFolder 打开 7z 压缩包的用户。
- **用户补充** 2026-12-22，原话「正式版，所有7z都这样，RAR也要一起支持」。
- **范围** 7z 和 RAR 都要能像 ZIP 一样双击后直接在 OrielFolder 里打开（用户已确认）。
- **原因** 待确认。
- **严重程度** S2。**状态** 待修。
