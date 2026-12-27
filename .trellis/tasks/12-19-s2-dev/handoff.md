# Handoff — 12-19-s2-dev

## Current State

- 2026-12-20 发布更新优先于下方历史状态。[v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2) 已按用户要求纳入 BUG-004–011、046 后续、051–054 和 IMP-001–004。发布提交 f4a5a97，双语正文、安装附件及更新清单已核对。发布不代表未实测场景已验收。


### BUG-054 第八轮独立桌面复测（2026-12-19，Codex，待用户验收，未提交）

- **交付版** `build/053-fast-target/release/OrielFolderDev.exe`，23:40:01。旧 Dev 109380 已按用户授权正常退出。四个隔离 Dev 分别自动退出，退出码均为 0。RustyFiles 进程在场，未控制该应用。
- **真实桌面** Win32 临时遮挡窗，每组依次测后台、最小化和托盘。三组 Shell 分别为目录／单选／双选、单选／双选／目录、explorer.exe /select／目录／单选。9 次均核对到该 Dev 标记的原 Explorer 窗口销毁，3.88 秒时普通层排名均为第一。直接转发目录／--select／目录 3 次，3.15 秒时同样通过。全部 12 次目标目录匹配，未残留置顶，临时测试窗重新前移后均可遮盖 Dev。UIA 对 5 次单选及 2 次双选独立核对示例文件，全部匹配。
- **时序和边界** 6 次 Shell 恢复时键盘前台留在原应用，窗口曾短暂退后，间隔约 18 ms 的轮询测得约 27–36 ms 后重回最前。Shell 单选／双选目标标题约 130–390 ms，目录约 993–1267 ms，单次 explorer.exe /select 约 1995 ms。标题匹配时间不代表首帧渲染时间。未实点微信或 Codex，未操作鼠标键盘，移动与期间主动切换仅有定向回归依据，未验证用户已有置顶偏好。
- **独立补跑** `build/053-fast-target/debug/deps/oriel_ui-e8a85d0ceb69327f.exe --ignored bug053_desktop_ bug046_desktop_ --nocapture --test-threads=1` 退出 0，4 通过，包括私有窗口恢复、/select、Shell 单选和双选。3 个本轮单标签示例窗均已收起。

### BUG-054 第八轮（2026-12-19，Codex Work，优化 Dev 已通知父测，待验收，未提交）

- **最终入口** `D:\project\Orielfolder\oriel-v2\build\053-fast-target\release\OrielFolderDev.exe`，23:40:01，11,473,408 字节。只构建 Dev。下列调试版入口及跟踪说明均为历史记录，本轮未复制调试版。
- **父测依据** 第七轮 23:29:47 调试版 A/B 共 6 次通过。非预热最小化单选 rehide=true、preloaded=false，两组 UIA 实读单选和双选正确。3.88 秒后全部 rank=0，无永久置顶，能被临时普通窗重新遮盖。4 次系统交还前台时退后约 34–61 ms 即恢复。
- **修复** `crates/oriel-ui/src/window/explorer/native.rs` 中原候选窗分支要求输入时间等于 Quit 前的时间，会推翻 STA 已确认的纯移动。现每轮只接受 input.check 的成功样本并更新回执时间，UI 复查最后一次核实的 tick，不等移动历史。仍拒绝检测到的点击、按键、无法解释的输入、主动切换、撤销、过期、窗口或目标不符。自然销毁仍与归还区分。两次采样间未观测到的瞬时输入无法重建，最后取样后到 UI 复查间的任何新 tick 均保守放弃。
- **清理** 同目录 forwarding.rs、explorer.rs、explorer/native.rs、explorer/native/cover.rs 移除临时输出、诊断参数、分支、宏及回执上仅供跟踪的加载代次，同步 explorer/tests.rs。保留绘制代次核对、同目录刷新复核、原窗恢复及撤销置顶重试。未新增监听。
- **离线验证** 绝对 CARGO_TARGET_DIR 为 `D:\project\Orielfolder\oriel-v2\build\053-fast-target`。沿用第二轮列出的 bug054_ 命令，修前 26 通过、1 失败（101）。修后 `cargo test --locked --offline -p oriel-ui --lib -- window::forwarding::tests:: window::explorer:: window::tray_tests:: window::registry::tests:: window::settings_window::advanced_page::tests:: window::settings::tests:: window::hub::tests::forwarded_requests --test-threads=1` 113 通过、4 桌面忽略。`cargo fmt -p oriel-ui --check`、`cargo clippy --offline --locked -p oriel-ui --lib --tests -- -D warnings`、`git diff --check`、`pwsh -NoProfile -File ../work/s2-1219/build-dev.ps1` 均退出 0。缓存硬链接回退复制，代理既有 LNK4104 提示。编译 x64 4 分 08 秒，x86 0.46 秒。
- **核对** 主程序与 deps、其余 7 个 PE、176 份资源和 UNRAR 许可与各自来源逐字节一致。32 位代理 014C，另 7 个 PE 均为 8664。源码、新编译的测试程序和最终 8 个 PE 均无临时跟踪标记。见 `../work/s2-1219/054-cleanup-{red,green,clippy,dev,verify}.log`。工作树 rewrite/v2，HEAD 46f92ee，接手前后状态路径一致，0 暂存、81 已跟踪修改、12 未跟踪。保留原有工作。
- **父测待办** 用上方优化 Dev 复跑 A/B，加入点击后自然移开鼠标、静止及主动切换，核对 UIA 选区、原窗去向、普通窗口顺序与可重新遮盖。未启动应用、操作桌面、注入按键、变更系统或正式版。未暂存、提交或推送。

### BUG-054 第七轮（2026-12-19，Codex Work，待父测，未提交）

- **入口** `build/053-sync-debug/OrielFolderDev.exe`，23:29:47，47,860,736 字节，8664，fc.exe /b 一致。旧版 `../work/s2-1219/054-fresh-before-232239.exe`。仅调试 Dev，已通知父测。
- **复测** 普通目录 4.5 秒后最小化 Dev，SHOpenFolderAndSelectItems 单选。旧版非预热窗未建 Reshow，in_time=false 无法证明超时。现首秒仅允许一次，原标记、HIDE、租约、输入、单标签及首个视图均须通过，非空选区后不再接受新 SHOW。普通目录 460 ms、预热一秒和置前路径保持原样。原 BUG054TRACE 保留。看 `reshow_notified=true preloaded=false`、`rehide=true preloaded=false`，失败看 `reshow_layout`、`repeat_show`、`failed`。核对 UIA 选区、普通层及主动切换。

### BUG-054 第六轮（2026-12-19，Codex Work，待父测，未提交）

- **入口** `build/053-sync-debug/OrielFolderDev.exe`，23:22:39，47,855,104 字节，8664，BUG054TRACE 和 fc.exe /b 已核对。旧版在 `../work/s2-1219/054-refresh-before-231500.exe`。仅调试 Dev。
- **A 组** 23:15:00 版最小化双选、托盘目录 UI 仅 generation=false。explorer.rs 绘制仍严格检查代次。绘制后传递原目标，native.rs 复核原窗、活动窗格、有效目录列表及完整选区。request_refresh 保留旧列表，故允许同目录 Refresh 在途，其他导航仍拒绝。输入、前台、请求序号和期限检查不变。拒绝时看 target、loading。
- **B 组** 托盘多选销毁中 SHOW 投递成功。native/cover.rs 仍恢复和重试，若 DESTROY 首先撤销租约，单凭随后 SHOW 入队不算归还。已可见、已有归还和先前回退仍有效。仍须 Quit 成功且原窗消失。看 destroyed、returned、after_quit_posted 及最终顺序。最小化单选 repeat_show 原因未定，CREATE 到达时已可见或先收到 SHOW 都可能没有预热标志。仅加 initial、preloaded、expect_hide、armed、notified、in_time、placeholder 诊断，未放宽重显规则。父测请复跑两组及主动切换。

### BUG-054 第五轮（2026-12-19，Codex Work，部分修复，待父测，未提交）

- **入口** `build/053-sync-debug/OrielFolderDev.exe`，23:15:00，47,846,912 字节，8664，含三组新增 BUG054TRACE，与 Cargo 产物逐字节一致。旧版在 `../work/s2-1219/054-current-before-230031.exe`。仅调试 Dev。
- **父测** 23:00:31 版零输入最小化多选、托盘目录均已投递但 UI 返回 None。看 `current=false` 的各布尔值，另看 `valid=false`、`foreground=false`、`after_quit_restoring=true` 和 `after_quit_order=false`。回执核对绘制窗格和加载代次，普通导航完成不会自行换代，后续刷新可能换代。UI 与 STA 都读 GetLastInputInfo。未放宽检查。BUG-053 若激活前 failed=revoked 看 revoke、lease_live、epoch、covered、expect_hide，Quit 后 destroy 属正常。
- **已修** 托盘双选报告 restored。cover.rs 先前仅尝试 SHOW 就标归还。现保留已可见或成功投递的记录，失败仍重试，销毁后与在途投递同步。看 restore_posted 和 returned。另改 explorer.rs、explorer/native.rs、forwarding.rs 细分诊断。真实拒绝条件及主动切换待父测。

### BUG-054 第四轮（2026-12-19，Codex Work，调试版已交父测，未提交）

- **优化入口** `build/053-fast-target/release/OrielFolderDev.exe`，23:05:22，11,472,896 字节。指定脚本离线退出 0，8 个 PE 均无 BUG054TRACE，x86 代理 014C，其余 8664。主程序与 deps、184 份配套与来源逐字节一致。保留既有代理 LNK4104 提示。见 `../work/s2-1219/054-shell-{dev,verify}.log`。
- **调试入口** `build/053-sync-debug/OrielFolderDev.exe`，23:00:31，47,841,792 字节。与 Cargo 产物逐字节一致。8 个 PE 架构及 184 份配套通过核对。旧版保存在 `../work/s2-1219/054-shell-before-{224956,225458}.exe`。
- **依据及改动** 父测最小化单选和托盘双选中，隐藏的 Explorer 销毁后约 1 ms，Windows 将前台交还遮挡窗。仅改 `window/explorer/native.rs`。绘制回执后、最终 Shell 复核前，仅当前台源等于本次 Explorer，记录最前的普通可见外部主窗。Quit 前前台须未变。沿用原 STA、请求序号、截止时间和主窗校验。销毁后至少等一轮 16 ms，空前台只等待，约 96 ms 仍未交还则放弃。仅匹配原候选的窗口、进程、线程和可见性且输入时钟未变才补一次视觉前移。普通 IPC、撤销置顶逻辑未改。
- **诊断** 调试版 `BUG054TRACE` 中 `source_is_shell` 表示原前台是被接管窗，`auto_return=true` 表示销毁后匹配候选并准备投递，`after_quit_posted` 表示投递结果。早退看 `after_quit_no_candidate`、`switched`、`uncovered`、`stale`、`restored`、`input_changed`、`reused`、`foreground_changed`、`empty_foreground`、`delivery_failed`（均带 `after_quit_` 前缀）。继续看第三轮的 raise、层级及撤销结果。父测核对零输入两例和主动切换。
- **验证** 沿用第二轮离线命令和第三轮绝对目标目录。红测 14 通过、3 失败，修后定向 103 通过、4 桌面忽略。fmt、严格 Clippy、差异检查及 debug 构建通过。日志 `../work/s2-1219/054-shell-*.log`。

### BUG-054 第三轮（2026-12-19，Codex Work，待父测，未提交）

- **优化入口** `build/053-fast-target/release/OrielFolderDev.exe`，22:54:58，11,470,336 字节。仅 Dev 身份。使用绝对 CARGO_TARGET_DIR 为 `D:\project\Orielfolder\oriel-v2\build\053-fast-target`，离线运行 `pwsh -NoProfile -File ../work/s2-1219/build-dev.ps1` 退出 0。8 个 PE 架构符合要求，均无 BUG054TRACE。主程序与 deps、副本与 184 份来源逐字节一致。日志 `../work/s2-1219/054-quit-{dev,verify}.log`。保留已有代理 LNK4104 提示，增量缓存硬链接失败自动复制。

- 父测第二版首次前移 9/9，4.5 秒保持 5/9。原窗销毁 940/428 ms，层级回退 941/429 ms。只处理增强接管激活被拒的视觉前移，桌面由父会话独占。
- **调试入口** `build/053-sync-debug/OrielFolderDev.exe`，22:49:56，47,836,160 字节，PE 8664。仅替换主程序，与 Cargo 产物 fc.exe /b 一致。旧版在 `../work/s2-1219/054-quit-before-223921.exe`，上一优化版在同目录 `054-quit-before-220733.exe`。
- **改动** window/forwarding.rs、explorer.rs 和 explorer/tests.rs 将仅视觉前移的窗口号、窗格、加载代次和原前台随绘制回执带回。explorer/native.rs 在 Quit 成功并释放 COM 对象后，用现有 STA 在原 4 秒期限内等 IsWindow 失效，16 ms 后复核一次。explorer/native/cover.rs 标记归还尝试，hub.rs 收到新 IPC 时使旧补前移失效，普通 IPC 激活逻辑不变。新接管同样递增序号。复用 hub::deliver 定向发给原窗口，复核代次、开关、退出、前台、输入、窗格和可见性后才允许一次不激活的临时置顶并立即撤销。销毁后不要求原 lease.live，不续期，不新建线程。
- **诊断** Debug Dev 的 BUG054TRACE 中，after_quit_posted 表示原接管线程是否投递，after_quit=raise 表示进入前移尝试。after_quit=Some(true) 表示复核已在前，结合 topmost=Some(false) 核对普通层。若已在前则不出现 raise。None 表示取消或未能确认。普通 IPC 和成功激活没有补前移消息。未记录路径、标题、句柄或输入内容。
- **验证** 复用下方第二轮的绝对目标目录和离线命令。修前 bug054_ 11 通过、1 失败，修后扩大筛选 98 通过，补仅测试代码后 100 通过，两次各忽略 4 个桌面用例。fmt、严格 Clippy、git diff --check、debug 构建均退出 0。日志 `../work/s2-1219/054-quit-{red,green,retest,debug,final-tests,clippy,finaldiff}.log`，green 为已修正的编译错误。未操作桌面、启动程序或改系统。
- **待父测** 第二轮同矩阵记录标题首次出现、原窗销毁及 4.5 秒层级。检查原前台不变、置顶位清除、主动切换或改标签后不补前移。

### BUG-054 第二轮（2026-12-19，Codex Work，待父测，未提交）

- **入口** `D:\project\Orielfolder\oriel-v2\build\053-sync-debug\OrielFolderDev.exe`，22:39:21，47,785,472 字节，PE 8664，含 BUG054TRACE，fc.exe /b 与 Cargo 产物一致。仅替换主程序，184 份配套未动。上版留在 work/s2-1219/054-z-before-222824.exe。
- **父测依据** 22:28:24 版 4/9。增强接管有 3 次标题已变，实际顺序仍在遮挡窗和原前景之后，Explorer 被还原。另 1 次最小化未接管。普通转发背景可见时同样被挡。
- **本轮代码** window/forwarding.rs 用 EnumWindows 查看普通窗实际顺序，跳过最小化、隐藏、DWM 隐藏及自有附属窗。普通 HWND_TOP 后仍被挡时，确认前台未切换且主窗未置顶、无已置顶或跨线程附属窗，再安排清理并连续执行 HWND_TOPMOST 和 HWND_NOTOPMOST。均不激活。撤销复核置顶位，失败同步再撤销一次，仍失败报错并由自窗定时器仅重试撤销，确认恢复即停。window/explorer.rs 和 explorer/tests.rs 增加一次绘制复核，未确认或超时无回执。原窗关闭条件不变。explorer/native.rs 只补失败阶段诊断。
- **诊断** 仅 debug 且非 release 身份的标准错误流。BUG054TRACE activated 表示即时前台，front 表示实际顺序，若有两行则先普通前移、后最终结果。topmost=Some(false) 表示已核实普通层。failed=owner 表示跳过不安全的临时置顶，failed=unpin 表示同步撤销未确认，failed=paint 表示再绘仍未到位。ack 是接管方实际收到的回执，无路径、标题、输入内容。
- **验证** 绝对 CARGO_TARGET_DIR 沿用下方路径。旧行为 `cargo test --locked --offline -p oriel-ui --lib -- bug054_ --test-threads=1` 退出 101，3 项失败。最终 `cargo test --locked --offline -p oriel-ui --lib -- window::forwarding::tests:: window::explorer:: window::tray_tests:: window::registry::tests:: window::settings_window::advanced_page::tests:: window::settings::tests:: window::hub::tests::forwarded_requests --test-threads=1` 97 通过、4 桌面忽略。`cargo fmt -p oriel-ui --check`、`cargo clippy --offline --locked -p oriel-ui --lib --tests -- -D warnings`、`git diff --check`、`cargo build --locked --offline -p oriel-app` 均退出 0。增量缓存硬链接失败时自动复制。见 work/s2-1219/054-z-{red,green,final-green,clippy,debug,diff}.log。
- **待父测** 重跑遮挡、最小化、托盘与主动切换，核实普通层顺序、置顶位、原窗去向和附属窗。没有运行桌面用例或启动应用。未做优化版，等待父测结果。

### BUG-054 外部打开主窗口前移（首轮，2026-12-19，Codex Work，父测 4/9，已由第二轮接替）

- **父测入口** `D:\project\Orielfolder\oriel-v2\build\053-sync-debug\OrielFolderDev.exe`，22:28:24，47,776,256 字节，PE 8664，fc.exe /b 一致。只换主程序，复用 184 份配套，未启动。原副本在 work/s2-1219/054-front-before-213615.exe。
- **实现** window/hub.rs 记录外部请求排队前的前台窗口用于比较。forwarding.rs 恢复目标主窗，前台已切换则不追抢。激活未生效时仅用 HWND_TOP 和 SWP_NOACTIVATE 在原层级前移一次。explorer.rs 复核绘制、选区及窗口顺序，失去前台时最多查看上方 32 个窗口，无法确认时不给回执。原窗归还与关闭前复核沿用 BUG-053。没有添加追焦、置顶开关或诊断。
- **验证** 绝对 CARGO_TARGET_DIR 为 `D:\project\Orielfolder\oriel-v2\build\053-fast-target`。cargo test --locked --offline -p oriel-ui --lib 定向 93 通过、4 桌面忽略，cargo fmt -p oriel-ui --check、git diff --check、cargo build --locked --offline -p oriel-app 通过。日志 work/s2-1219/054-front-{red,green,paint,debug}.log。增量缓存硬链接失败自动复制。
- **仍待父测** 背景、最小化和托盘隐藏时依次打开目录、单选、双选，检查实际前台、普通层顺序、置顶位、目标选区与原窗。另测 IPC Folder/Select、用户切换、取消与失败归还。未操作桌面、系统或正式版，未暂存、提交或推送。等待通知再做优化 Dev。

### BUG-053 最终优化 Dev 独立桌面复测（2026-12-19 22:11，Codex，待验收）

`build/053-fast-target/release/OrielFolderDev.exe`，22:07:33，11,461,632 字节。均使用隔离配置。用户同意提前通知后小幅移动鼠标，不点击、不按键，移后恢复。9 次每次移动 18 步，均检查到输入时间变化并确认恢复鼠标位置。以下按顺序记录从 Explorer 首显起累计可见时间（含复显）与目标标题出现时间，单位 ms，WinEvent 时钟粒度约 16 ms。

| 操作顺序 | 累计可见 | 目标标题 |
|---|---|---|
| 移动，原链接 release / 空目录 / 普通目录 | 63 / 187 / 31 | 1063 / 1422 / 1031 |
| 较慢移动，空目录 / 原链接 release / 普通目录 | 31 / 281 / 15 | 1156 / 1375 / 1125 |
| 移动，Shell 单选 / 全新 explorer.exe /select / Shell 双选 | 141 / 47 / 126 | 937 / 1156 / 828 |
| 静止，原链接 release / 空目录 / 普通目录 | 31 / 219 / 16 | 1093 / 1375 / 1032 |

12/12 titleMatch=True、frame_alive=False、ExplorerLeft=0，4 个实例退出码均为 0。另以 --exit-after-ms 3410 在隐藏后正常退出，原窗和选区 restored=True、exact=True，退出 0。测试程序 --ignored bug053_desktop_ bug046_desktop_ --nocapture --test-threads=1 通过 4 项，三个只读探针选区 1/1/2 与复核均 exact=true，另一个验证取消和超时归还。仅收起本轮仍匹配的四个测试窗口，结束后测试窗口和 Dev 进程均为 0。未修改用户偏好。测试使用系统 Shell 接口和模拟移动，未测最终版客户端实点、真实鼠标轨迹或从点击起的总耗时，保留待验收。

### BUG-053 预热占位脱离（2026-12-19 22:08，Codex Work，待验收，未提交）

- **本轮父测入口**　`D:\project\Orielfolder\oriel-v2\build\053-fast-target\release\OrielFolderDev.exe`，22:07:33，11,461,632 字节，未启动。以下各轮为历史记录。
- **复现与修复**　21:54:51 版目录 3/3、2/3，目标 release 在 31 ms 隐藏、531 ms 归还，调试版 257 ms window_changed。采样旧占位 250 或 265 ms 脱离，297 ms 销毁。仅改 explorer/native.rs、native/cover.rs 及 native/probe.rs 测试。原 STA 8 ms 轮询在原租期内最多等 80 ms，锁定同一新子视图，每轮复核原窗、单标签、输入，旧句柄失效才继续。移动历史首次没有目标 tick 时在锁外等 3 ms 仅重查一次。无新增诊断。
- **验证**　绝对目标目录沿用上方程序所在 release 的父目录，离线执行 `pwsh -NoProfile -File ../work/s2-1219/build-dev.ps1` 成功。8 个 PE 架构和 184 份配套逐字节核对通过，保留原 x64 代理 LNK4104 提示。六组 86 通过、4 桌面忽略。未操作桌面、系统或正式版，未暂存、提交或推送。
- **交还父测**　连续两轮依次打开空目录、目标 release、普通目录，再按目标 release、空目录、普通目录复测。另测三种选区、主动取消和失败归还。客户端点击后自然移开、持续移动和静止对照另待用户验收。

### BUG-053 最终优化 Dev（2026-12-19 21:55，Codex Work，待验收，未提交）

- **父测入口**　`D:\project\Orielfolder\oriel-v2\build\053-fast-target\release\OrielFolderDev.exe`，21:54:51，11,461,120 字节。以此时间区分中间构建。未启动。21:36:15 调试副本保留在 build/053-sync-debug，下方各轮为历史记录。
- **调试版父测**　21:36:15 无输入 9/9 成功。ShellExecute 两轮分别按「空目录、链接 release、普通目录」「链接 release、空目录、普通目录」各 3/3，原窗都回收。两轮第二次均出现 `initial_empty reason=same_view` 和 `stable_empty`，目标标题 1437 / 1375 ms。链接排首位 1063 ms。Shell 单选、全新 `/select`、Shell 双选 3/3，目标标题 562 / 1453 / 531 ms。仅记录标题时间，不能据此认定选区已绘制。
- **仍待验收**　父会话用上述优化版复测两轮目录和三种选区，核对实际目录、选中项、原窗去向及耗时。21:22:58 调试版客户端自然移动仍失败，21:36:15 观察三分钟未等到用户操作。用户点击同一 Codex 目录链接后自然移开、持续移动及静止对照，另测主动输入取消与失败归还。无输入成功不能证明真实移动已修复。优化版无临时跟踪。
- **本轮范围**　产品仅改 explorer/native.rs。移除 BUG053TRACE 和专用诊断状态，借用 Path 比较解码路径。保留首显同视图地址复核、空选区稳定等待、移动历史回查与首次为空时锁外等 3 ms、五键检查及原恢复、绘制和关闭条件。未改探针或构建脚本。
- **最终验证**　复用绝对目标目录 `D:\project\Orielfolder\oriel-v2\build\053-fast-target` 离线执行 `pwsh -NoProfile -File ../work/s2-1219/build-dev.ps1`，最终复建退出 0，x64 5 分 33 秒、x86 0.52 秒。主程序与 Cargo deps 相同。主程序、三辅助程序、PDFium、OtterZip 和 x64 代理为 8664，x86 代理为 014C。8 个 PE 及源码均无临时标记。三辅助、两代理、176 份资源、PDFium、OtterZip 和 UNRAR 许可共 184 份逐字节一致。六组离线 83 通过、4 桌面忽略，fmt、定向 Clippy、git diff --check 通过。保留原 x64 代理 LNK4104 提示，增量缓存硬链接失败时自动复制。见 `work/s2-1219/053-close-213615-{summary,final-dev,verify,final-green,final-fmt,final-clippy,final-diff}.log`。
- **工作区**　rewrite/v2，HEAD 46f92ee。接手时未暂存 81、未跟踪 12、暂存 0。未操作桌面、系统或正式版，未暂存、提交或推送。

### BUG-053 首显同视图（2026-12-19，Codex Work，待父测，未提交）

- `build/053-sync-debug/OrielFolderDev.exe`，21:36:15，47,775,232 字节，PE 8664，fc.exe /b 一致，未启动。旧版留存 work/s2-1219/053-same-before-212907.exe。
- 同视图首秒保留替换，空选区稳定前后核实浏览器文件地址。首次无移动历史时 STA 在锁外等 3 ms 后重查。父测沿用三次目录间隔 4850 ms，看 initial_wait 首因、same_view_grace、same_view_location（无可核对的匹配地址）、initial_empty 的 same_view 或 view_replaced、stable_empty、finish。另测移动及单选双选。

### BUG-053 移动历史回看（2026-12-19，Codex Work，待实测，未提交）

- **入口**　`D:\project\Orielfolder\oriel-v2\build\053-sync-debug\OrielFolderDev.exe`，21:29:07，47,770,624 字节，PE 8664。旧版 21:22:58 已留存 work/s2-1219/053-lookback-before-212258.exe。确认文件释放后仅复制调试主程序，fc.exe /b 一致，保留 BUG053TRACE，未启动。下方为历史版本。
- **修复**　旧版自然移动时 20 ms 取消。仅改 explorer/native.rs 和 native/probe.rs。用 time=0 回看物理位置最近 64 条移动记录，缺少目标时间则刷新物理位置重查一次，保留原输入时间。中间时间也须能解释。去掉全键扫描，只检查原五个鼠标按钮。目录、选区、窗口恢复及关窗条件未变。
- **复测**　点同一 Codex 目录链接后自然移开、持续移动、静止，核对目录、选区和原窗。另测主动点击或独立按键取消。若失败，核对 finish 以及 input_changed 各布尔值。pressed 只表示鼠标按下，history 表示查到记录，motion 表示找到目标时刻，prior 表示有多条记录，accounted 表示首个读数可解释。轮询无法辨别同一时刻重合的输入或采样间所有动作。未做桌面实测或最终打包。

### BUG-053 点击后移动鼠标（2026-12-19，Codex Work，待父测，未提交）

- **本轮入口**　`D:\project\Orielfolder\oriel-v2\build\053-sync-debug\OrielFolderDev.exe`，21:22:58，47,767,552 字节。仅替换调试主程序，PE 8664，诊断标记已核对，fc.exe /b 一致，未启动。旧 18:10:22 副本已核对保留在 work/s2-1219/053-motion-before-181022.exe。下方优化版为上一轮，未重建。
- **依据与范围**　真实 Codex 旧调试版先在 49 ms 报 input_changed，后一次静止成功。不能从旧日志判定具体分支。本轮产品改动仅 explorer/native.rs 和 native/probe.rs。取输入时间、物理坐标、输入时间，变化则再读一次坐标并确认时间稳定。核对精确显示点及时间，同像素需第二条区间内移动记录。无法解释的中间读数、回退、按键或鼠标按下仍拒绝。未改接管租期、撤销、恢复、绘制回执及关窗复核。轮询不能重建两次采样间的全部短暂输入。
- **父测**　同一实例点击 Codex「打开测试版所在文件夹」，分别自然移动、持续移动和静止。核对目录、无误选、原窗去向和耗时。另测按键、按下鼠标或主动接管时是否归还原窗。调试 stderr 的 BUG053TRACE 看 hidden、initial_empty、stable_empty 和 finish 的 ms、reason、preloaded，计时起点为 STA 开始。input_changed 另看 pressed、tick_changed、same_pos、resampled、accounted、history、motion、prior。motion 为时间和坐标精确匹配，prior 仅表示有第二条，accounted 表示首个时间读数可解释。input_unavailable 表示取样失败或复读仍不稳定。只使用固定名称和布尔分类，不输出路径、坐标或键值。
- **验证**　沿用绝对目标目录 D:\project\Orielfolder\oriel-v2\build\053-fast-target 和第五轮六组筛选，77 通过，4 个桌面忽略。cargo fmt -p oriel-ui --check、cargo clippy --offline --locked -p oriel-ui --lib --tests -- -D warnings、cargo build --offline --locked -p oriel-app 均退出 0。日志 work/s2-1219/053-motion-{red,intermediate-red,final-green,debug,final-clippy,verify}.log。增量缓存硬链接失败时自动复制。未操作桌面或系统、未构建最终版、未暂存或提交。

### BUG-053 直接打开目录优化 Dev（2026-12-19，Codex Work，待验收，未提交）

- **父会话实测入口**　`D:\project\Orielfolder\oriel-v2\build\053-fast-target\release\OrielFolderDev.exe`，18:21:55，11,458,560 字节。与 17:34:48 旧版长度相同，以时间区分。已完成覆盖和核对，未启动。18:10:22 调试副本保留。下方旧轮次的交付与待测说明为历史记录。
- **变更范围**　仅从 `crates/oriel-ui/src/window/explorer/native.rs` 移除临时 BUG053TRACE 方法及 8 个调用点，共 47 行。源码与本次核对的 8 个 PE 文件均无该标记。保留原测试探针、预热视图替换、空选区等待、迟到选区和首秒复显策略。输入、身份、租期、绘制回执、关窗复查及失败归还未变。
- **验证**　复用绝对目标目录 `D:\project\Orielfolder\oriel-v2\build\053-fast-target`，从 oriel-v2 离线运行 `pwsh -NoProfile -File ../work/s2-1219/build-dev.ps1`，退出 0。x64 用时 5 分 42 秒，x86 用时 0.74 秒。主程序、三个辅助进程、PDFium、OtterZip 和 x64 代理为 8664，x86 代理为 014C。三个辅助进程、两个代理、176 份资源、PDFium、OtterZip 及 UNRAR 许可共 184 份与来源逐字节一致。沿用下方第五轮六组筛选，72 通过、4 桌面忽略，fmt、Clippy 及差异检查通过。既有 x64 代理 LNK4104 提示仍在，增量缓存硬链接失败时 Cargo 自动复制。日志见 `work/s2-1219/053-folder-final-{dev,verify,green,fmt,clippy,diff}.log`。
- **待验收**　父会话用该优化版重测同一路径、全新空目录和预热普通目录，区分无输入与期间输入变化，核对实际目录、空选区、原窗去向和完成时间。另测单选、双选、用户介入及失败归还。调试版隔离 3/3 的结果见下，尚未验证最终优化版及用户实际点击。未操作桌面、系统或正式版，未暂存、提交、推送。

### BUG-053 直接打开目录（2026-12-19，Codex Work，调试轮历史记录）

- **父会话隔离复测**　计时从 Explorer 首显开始，单位 ms。同一目录 `oriel-v2/build/053-fast-target/release`，旧优化版 17:34:48 无输入变化，46 隐藏、4015 归还，零选区且 Dev 未进入目录。18:10:22 调试版预热后 47 隐藏、492 真实视图替换且无选区、1043 空选区稳定、1125 出现目标标题、1165 完成。全新空目录、预热普通目录也成功，共 3/3。之前有输入变化且一秒内取消的样本原因未定。该结果仅适用于隔离调试版，实际用户点击尚未确认。

- **本次交付**　build/053-sync-debug/OrielFolderDev.exe，18:10:22，47,763,968 字节。仅替换该调试主程序，未启动。原 17:34:48 优化 Dev 未变。待父测反馈后再收尾。
- 17:34:48 优化 Dev 的直接目录复现见原 BUG-053。约半秒归还早于四秒租期，输入时间变化本身无法证明具体中止原因。
- 只改 window/explorer.rs、explorer/tests.rs、explorer/native.rs、native/cover.rs、native/probe.rs。首次显示时已有的预热视图若仍无选区，继续等替换或真实选区。空选区必须核对枚举出的唯一 DefView 与活动视图，真实本地目录与同一标签、视图、选区至少稳定 280 ms。预热从工作线程开始至少等 1 秒，新建保持 460 ms。迟到选区继续按 16 ms 复核。首秒允许标记预热原窗一次复显并补藏，非空快照或稳定目录结束该机会。保留原始输入检查、身份、租期、绘制和关窗复核。
- 非 release 的 debug 构建向 stderr 写 BUG053TRACE。查看 retry 的原因、initial_empty、view_replaced、reshow、rehide、stable_empty 或 stable_selected 和 finish。input_changed 表示输入核查拒绝，revoked 表示原候选已撤销，timeout 表示超时。未记录路径、输入值、窗口标识或标题。若一直为 placeholder，旧视图没有可核实的交接，不接管。待父测直接目录、单选、双选、交互与取消恢复。

### BUG-053 最终优化 Dev 独立桌面复测（2026-12-19，Codex，未提交）

程序为 `build/053-fast-target/release/OrielFolderDev.exe`，17:34:48，11,458,560 字节。用项目内独立临时配置和实例、随机新目录及示例文件。按首次 SHOW 到 HIDE 的 WinEvent 时间差计时，累计时长计入同一 HWND 第二次显示。目标标题按主窗口抽样，计时从首次 SHOW 起，系统时钟粒度约 16 ms，未测用户点击到首次 SHOW 或客户端实际画面。

| 路径 | 首次可见 ms 两轮 | 含复显累计 ms 两轮 | 到目标标题 ms 两轮 |
|---|---|---|---|
| SHOpenFolderAndSelectItems 单选 | 31 / 16 | 94 / 32 | 641 / 562 |
| explorer.exe /select, 单选 | 47 / 78 | 47 / 78 | 1422 / 1359 |
| SHOpenFolderAndSelectItems 双选 | 16 / 16 | 48 / 31 | 453 / 406 |

两轮共 6 次，全部匹配目录标题、原窗口已销毁且对应 Explorer 剩余 0，两个 Dev 均退出 0。另用 --exit-after-ms 3410 测正常退出，首次隐藏后归还，原窗可见且选区精确匹配，退出 0。单独执行 oriel_ui 测试程序 --ignored bug053_desktop_ bug046_desktop_ --nocapture --test-threads=1，退出 0，4 通过。三个只读探针的选区 1/1/2 和复核全部 exact=true，另一个验证取消和超时。已收起仍匹配原样本和选区的测试窗口。用户微信、Codex 客户端速度和真实选中状态待验收。未改实际偏好，未切换正式版。

### BUG-053 预热占位视图销毁（2026-12-19，Codex Work，第五轮，未提交）

- **本轮交付，待父测**　`build/053-fast-target/release/OrielFolderDev.exe`，2026-12-19 17:34:48，11,458,560 字节。默认 Dev 身份，未启动。第四轮 debug 副本保留，下面的实测数据只适用于第四轮。
- **构建与核对**　从 oriel-v2 执行 `pwsh -NoProfile -File ../work/s2-1219/build-dev.ps1` 退出 0，复用原目标目录，x64 优化构建 4 分 19 秒，x86 0.59 秒。保留原 x64 代理 LNK4104 警告。PE 主程序、三个辅助进程和 x64 代理为 8664，x86 代理为 014C。代理分别为 343,040 和 216,064 字节。三个辅助进程、两个代理与 Cargo 产物，176 份资源、PDFium、OtterZip 和 UNRAR 许可与来源逐字节相同，共 184 份。源码与优化主程序均未检出两类临时输出。见 `work/s2-1219/053-r5-{dev,verify}.log`。
- **第四轮调试版父测**　`build/053-sync-debug/OrielFolderDev.exe` 共 8/9 成功。末轮三项均成功，时间单位为 ms。首显到标题只计目标标题出现，选区和绘制仍需独立确认。

| 入口 | WinEvent 累计可见 | 首显到 Oriel 目标标题 |
|---|---:|---:|
| Shell 单选 | 47 | 656 |
| 全新 `/select,` | 0（独立采样 15） | 1672 |
| Shell 双选 | 93 | 578 |

- **唯一失败**　首轮单选在隐藏后 270 ms、自动复显前报 `phase=initial stage=window_changed`，`placeholder=false`，390 ms 已归还。该标志在收到替换视图的创建事件时就可置为 false。首个有效快照前仍可保有原占位句柄。日志未细分 window_changed 的来源，不能认定实机失败由本次模拟的竞态触发。
- **改动**　仅动 explorer/native.rs 和 explorer/native/cover.rs。移除临时 BUG053TRACE、sync_hide_us 输出。原预热标签的双视图通过布局检查后，如果已知新视图仍属原标签，旧占位的 IsChild 失败且 IsWindow 确认旧句柄已失效，才再次枚举一次。必须仍是原单标签且只剩该新视图，复查新视图归属和旧句柄失效后，按原 8 ms 等待回到 guard。不会直接采信双视图快照。未增加通用重试、租期或复显次数。输入、标记、COM 身份、稳定选区、加载绘制回执、Quit 前复查及独立归还逻辑不变。
- **离线验证**　在 oriel-v2 下进程级使用绝对目标目录 `D:\project\Orielfolder\oriel-v2\build\053-fast-target`，临时文件及日志在 `work/s2-1219`。日志前缀 `053-r5-`。旧判断模拟返回 window_changed（red，101）。修后两种枚举顺序、新视图失配、旧句柄仍存活、标签改变、视图数量异常及无预热句柄均已覆盖。
  - `cargo test --locked --offline -p oriel-ui --lib -- window::explorer:: window::tray_tests:: window::registry::tests:: window::settings_window::advanced_page::tests:: window::settings::tests:: window::hub::tests::forwarded_requests --test-threads=1` 通过 69 项，含 Explorer 45 项，忽略 4 个桌面用例（green）。
  - `cargo fmt --all --check` 和 `cargo clippy --locked --offline -p oriel-ui --lib --tests -- -D warnings` 退出 0（fmt、clippy）。Cargo 增量缓存硬链接失败自动转复制。
- **待验收**　父会话独立实测最终优化 Dev 的 Shell 单选、全新 `/select,`、双选、用户介入与失败归还，分别核对累计可见时间、目标和实际选区。微信、Codex 客户端连续定位的速度及选中状态仍未验收。此轮未操作桌面、系统或正式版。下面各轮的程序时间、调试输出和父测安排保留作历史记录。

### BUG-053 预热窗自动复显（2026-12-19，Codex Work，第四轮，待父测）

- `build/053-sync-debug/OrielFolderDev.exe` 17:25:04，47,765,504 字节，x64，fc.exe /b 相同。仅更新 debug Dev 主程序。父测请复核 SHOpenFolderAndSelectItems 单选、双选、/select、主动操作及失败归还。BUG053TRACE 中 stage=reshow 的 take=Ok(false) 表示等事件，Ok(true) 表示消费一次，stage=rehide 表示补藏调用已返回，实际可见性仍看采样。
- 原 STA 仅在首秒、首个有效快照前接受一次原标记预热窗复显，仍检查输入、单标签、身份、稳定快照和绘制回执。复用原看护和 4 秒租期。同步补藏仍可能等 Explorer。未操作桌面或测耗时。

### BUG-053 预热视图交接（2026-12-19，Codex Work，第三轮，待父测）

- `build/053-sync-debug/OrielFolderDev.exe` 17:17:40，47,757,312 字节。仅替换 debug Dev 主程序，fc.exe /b 一致，BUG053TRACE 存在。父测请复核 SHOpenFolderAndSelectItems 双视图收敛、/select 和失败归还。未实测耗时。
- explorer/native.rs、native/cover.rs、native/probe.rs。首显记录原占位视图，隐藏后仅原单标签含原占位视图的交接可以等待，首次快照后严格复查。原超时和恢复不变。

### BUG-053 后台同步隐藏实验（2026-12-19，Codex Work，第二轮，未提交）

- **本次交付**　`build/053-sync-debug/OrielFolderDev.exe`，x64 debug，17:07:02，47,745,024 字节。仅主程序新编，184 个配套文件来自首版 Dev。未运行桌面，待父测。优化 Dev 留待结果反馈。
- 父测首版 SHOW→HIDE 563/0/391 ms。独立线程 2 ms 采样标记晚 0–16 ms，可见 937/469/469 ms，其中首例未确认已归还。异步请求等待队列是待验证假设。
- 本轮产品代码仅动 `crates/oriel-ui/src/window/explorer/native/cover.rs`。候选 STA 启动独立看护、标记并发布后释放 ACTIVE，再复核输入、窗口、单标签、标记及租期，随后同步 ShowWindow(SW_HIDE)。返回后仍须证实不可见并通过原复查。未改开关、观察器、输入规则、COM、选区、绘制和 Quit 条件。
- 撤销或 4 秒超时后立即尝试异步 SW_SHOWNA，隐藏尚未返回时保留标记、看护可重投，完成后再投，失败保留重试。仅按原 PID/TID/窗口标记恢复。同步调用仍可能等 Explorer，该 STA 占用原四个名额之一，系统挂起或进程被强杀时不能保证及时恢复。
- 父测沿用隔离 Dev 实例及独立样本，按下方原范围限制，只看新建样本。新版私窗用例可用下方同一探针命令单跑，现覆盖同步隐藏及发布后取消。重复原 2 ms GetProp + IsWindowVisible 与 WinEvent 观测，分别报告首次可见→标记、标记→不可见、再次 SHOW、绘制/退出或归还。可选 Dev 调试输出 `BUG-053 sync_hide_us=… was_visible=… revoked=…` 仅计调用时间和布尔状态，不含路径、标题或句柄。调试输出不能代替实际不可见时间。

### BUG-053 首显与恢复（2026-12-19，Codex Work，Dev，未提交）

- **待验收**　完整 Dev 入口 `build/053-fast-target/release/OrielFolderDev.exe`，16:58:29，11,456,512 字节。未启动。保留原 build/053-dev-target。代码已完成本轮离线验证，待父会话隔离实测。
- **范围**　沿用已有增强接管开关。分支 rewrite/v2，HEAD 46f92ee。工作区原有 81 个未暂存、11 个未跟踪，含 BUG-046/053 源码和本交接，全部保留。新增 crates/oriel-ui/src/window/explorer/native/cover.rs。修改 window/explorer.rs、explorer/{native.rs,native/probe.rs,tests.rs}、window/hub.rs 和原登记、交接、工作日志。
- **实现**　监听前枚举旧窗口，排除旧可见窗、最小化、所有者不符、第二次显示和多标签。监听前已有的隐藏窗口沿用后台同一标签、未注册和时间顺序证明。监听期间从 CREATE 起观察的预建窗须一直未显示且未失效。先取得 STA 名额、核验系统 Explorer 映像、独立根窗口和单标签，再临时标记并异步隐藏。没有名额或无法启动恢复线程时不隐藏。只消费一次匹配线程的预期 HIDE，后续 SHOW 撤销，不重新接管。子视图逐级检查 WS_VISIBLE，只豁免本次隐藏的根。原 COM 身份、路径、输入、稳定选区、多选、实际加载绘制及最后复核继续约束 Quit。
- **恢复**　独立线程每 20 ms 检查撤销或 4 秒期限，失败时另有立即恢复，关开关、主动打开 Explorer、托盘退出与 hub 释放同步撤销。按原 HWND/PID/TID 和窗口属性核验，目标变化仍将同一窗口归还。即使 HIDE 尚未执行也排队非激活 SHOW，投递失败保留重试。已销毁或属性不符不追随句柄。Quit 返回后仍看护尚存窗口。不能中断卡住的跨进程调用，Explorer 消息泵挂起时实际显示要等其恢复。强杀 Oriel、系统崩溃、外部移除标记或系统持续拒绝投递无法保证恢复。
- **等待**　预热占位视图的等待与 Shell 集合初始化重叠，首显没有视图时省略该等待。首次重试及非空复查从 24 调到 16 ms，初始重试和空选区轮询上限从 120/280 降到 64 ms，空目录认可仍需启动后至少 460 ms 且连续空选区至少 280 ms。真实耗时取决于 Shell 注册、视图、选区和本地加载，不能据等待常量认定用户体感或耗时改善。

#### 本轮离线验证

在 oriel-v2 用进程级 CARGO_TARGET_DIR 指向 build/053-fast-target，TEMP、TMP 指向项目 work/s2-1219。日志位于 work/s2-1219/053-fast-*.log。

- `cargo test --locked --offline -p oriel-ui --lib -- bug053_late bug053_reshow` 先在旧实现复现两项失败，退出 101，见 red。
- `cargo test --locked --offline -p oriel-ui --lib -- window::explorer:: window::tray_tests:: window::registry::tests:: window::settings_window::advanced_page::tests:: window::settings::tests:: window::hub::tests::forwarded_requests --test-threads=1` 最终退出 0，61 项通过、4 项桌面忽略，见 ui-final。覆盖并发任务之间的事件隔离、仅一次预期 HIDE、二次 SHOW 撤销、超时、开关代次失效、投递失败再试、标记失配、观察探针跳过隐藏、目录加载和多选绘制条件。未执行桌面操作或实测耗时。测试中临时目录均由项目测试助手新建并自行清理。
- `cargo clippy --locked --offline -p oriel-ui --lib --tests -- -D warnings` 退出 0，见 clippy-final。增量缓存硬链接失败自动转复制。`cargo fmt --all --check` 和 `git diff --check` 退出 0，Git 有原工作区换行提示。

#### 父会话实机验证（本会话不操作桌面）

在 oriel-v2 下运行，先确保隔离桌面没有另一个接管器干扰。第一个用例只创建自己的屏外 STATIC 窗口，验证隐藏根下的可见子控件、隐藏子控件、标记不符、超时和取消恢复。后三个只观察，分别走 /select,、系统单选、系统双选，创建独立测试目录并留下样本和窗口，探针本身没有导航、隐藏、关窗动作。

```powershell
$probe = '.\build\053-fast-target\debug\deps\oriel_ui-e8a85d0ceb69327f.exe'
& $probe --ignored bug053_desktop_private_restore --nocapture --test-threads=1
& $probe --ignored bug046_desktop_ bug053_desktop_multi --nocapture --test-threads=1
```

观察 exact=true、rechecked、stable_exact，双选须 selection=2。真正接管另用父会话独立测试副本、独立 Dev 数据和实例。**样本限制必须放到 self.hide_for_takeover() 之前**，仅在确认新建样本窗口身份时允许操作。旧版只在 snapshot 或 Quit 前核对目录不足以限制早隐藏。无法确认即跳过。保持退出与取消保护，不对用户窗口试验。分别记录 SHOW 到实际不可见、到 Oriel 首次选中绘制回执、到样本退出或恢复的时间，区分预热和全新 /select,，与旧版交替。另核对真实失败、切换开关、退出、COM 延迟、选区变化、旧窗和多标签均不误关。原 16:18 版数据和历次记录保留在下方。

- 2026-12-19 16:34 加速版复测。用户先反馈只打开 Explorer，后确认微信、Codex “这次都成功了”。期间未改代码或切换版本。原 16:18 Dev 两种定位调用也都成功。临时只读诊断已结束，3 次 input_changed 无法归因到具体入口。BUG-046 已修并保留偶发反馈，BUG-053 仍待速度验收。若再出现，先核对原窗口是否已存在及输入保护触发时机。临时观察程序属于 work/s2-1219/046-watch 副本，重跑正式测试前从仓库执行 cargo test 重新编译。

### BUG-053 增强接管速度（2026-12-19）

- 入口为 oriel-v2/build/053-dev-target/release/OrielFolderDev.exe（16:18:36）。原 BUG-046 的 13:19 版功能已验收。此次仅 Dev，未提交。日志在 work/s2-1219/053-{ui,clippy,dev}.log，限测试文件的调试副本在 work/s2-1219/053-e2e。
- 从 WinEvent SHOW 到实际选中绘制回执，单位 ms。按系统接口、/select,、系统接口顺序，第一组旧 694/1337/510、新 532/1423/464，第二组交换顺序新 512/1412/462、旧 607/1301/466。每次均选中成功且未残留对应窗口。第一组后台有编译，第二组已停。未包含外部应用启动 Explorer 至 SHOW 的时间。
- 补充短组按 /select,、系统接口顺序，旧 962/输入变化、新 1007（绘制后输入变化保留窗口）/573、新 1291/672、旧 1269/983。后续仅 /select, 试跑因输入或视图变化未完整完成。保留原有保护，未采用额外实验方案。预热路径有改善，新建 Explorer 尚未测得稳定提升。真实客户端待验收。

- 2026-12-19 用户确认第五轮接管“成功了”。BUG-046 功能已验收，未提交、未发布。

### BUG-046 第五轮（2026-12-19，Work → Codex）

- 用户确认接手。第四轮实测系统调用在 SHOW 后 93 ms 创建文件视图，原逻辑撤销了空视图被替换的候选。修后首次接管成功，但同一进程连续第三次定位又失败。两次隔离运行均为前两次绘制成功，第三次 revoked。后续预热窗口的标签是在 SHOW 枚举时才发现的。
- 新增回归测试复现失败后，改为在替换时检查标签。仅首次显示的隐藏候选允许一次占位视图替换，得到第一个有效快照立即停止允许。标签变化和后续视图变化仍撤销。
- 原仓库 55 项定向通过，另单独实跑 2 个桌面探针，均 stable_exact 并通过 rechecked。隔离实验副本在 work/s2-1219/046-e2e，额外限定新建的 b046 临时目录和唯一选中样本，记录绘制回执。使用独立 Dev 数据、实例作用域及 18 秒自动退出。不同目录和重复同一目录均按 SHOpenFolderAndSelectItems、/select,、SHOpenFolderAndSelectItems 顺序，6/6 均匹配标题、paint_ack=true、Candidate Ok、ExplorerLeft=0。未直接操作用户微信和 Codex，未验收托盘唤醒或用户多标签窗口。已收起 8 个仍准确匹配的单标签诊断窗口。
- 测试版只用 oriel-v2/build/046-r3-target/release/OrielFolderDev.exe。debug 子目录主程序是受限实验副本，不用于交付。退出旧 Dev 托盘后打开新版，设置 → 高级 → 增强型资源管理器接管。用户复测两款应用及连续定位。原第三轮、第四轮记录仅为历史。

### BUG-046 第四轮探针交接（2026-12-19，Codex Work，未提交）

- **父会话可直接运行**。原路径已更新为 13:01:10、54,753,792 字节。仅编译探针，完整 Dev 仍是第三轮，等待实测后再决定重建。无需再运行 Cargo。

```powershell
Set-Location D:\project\Orielfolder\oriel-v2
$probe = '.\build\046-r3-target\debug\deps\oriel_ui-e8a85d0ceb69327f.exe'
& $probe --ignored bug046_desktop_ --nocapture --test-threads=1
$LASTEXITCODE
```

- 两条路径均应出现 `production=stable selection=1 exact=true`、`production=rechecked exact=true`、`stop=stable_exact`，2/2 通过且退出 0。请保留 046 行，特别是 `initial_check=unregistered`、`old=true initial_hidden=true` 和 `SHOW=candidate_selection_required`。若两条都用新窗，即使通过也未覆盖预建窗。测试留下独立假文件和窗口，不操作已有用户文件。无真实 hub，不发导航、绘制回执或 Quit，不能证明实际接管成功。
- 第三轮父测 /select 标题滞后，Shell 预建窗有单个标签和视图，首显才注册。现由共享上限的后台 STA 在启动时核实系统映像、同 HWND/PID/TID、独立隐藏非最小化、单标签及 ShellWindows 未注册。核实前后复查框架和标签，已注册、无法确认、已显示或 SHOW 时间不晚于核实完成均放弃。视图在隐藏期可重建，首显时重新记录，随后变化撤销。隐藏候选需稳定非空选区。探针发起测试前最多等 4 秒供后台核实，标题只在绑定前按 120 ms 间隔在原候选 4 秒内重试。两条路径均核实精确目录和唯一假文件，再隔 120 ms 复查 COM 身份、映像、标签、视图、选区、输入和有效期。生产仍要求真实绘制回执。阻塞中的 COM 调用仍无法中断。
- 修改限 window/explorer.rs、explorer/{native.rs,native/probe.rs,tests.rs} 和共享登记、交接、日志。沿用 build/046-r3-target 和 work/s2-1219 临时目录。`cargo test --locked --offline -p oriel-ui --lib -- bug046_pending_shell bug046_hidden_view_rebuild bug046_marker_not_ready` 原逻辑 3 失败。修后 `cargo test --locked --offline -p oriel-ui --lib --no-run` 退出 0，缓存硬链接失败自动改为复制。`& $probe --ignored --list bug046_desktop_` 列出两个入口。`& $probe window::explorer:: --skip bug046_toggle_persists --skip bug046_real_loader --test-threads=1` 离线 26 通过、2 桌面忽略。两项会自动删除临时目录的用例本轮跳过。日志 work/s2-1219/046-r4-{red,compile,offline}.log。未操作桌面、用户数据、系统设置或正式版，未委派。

### BUG-046 第三轮实施（2026-12-19，Codex Work，待验收，未提交）

- **完整 Dev 已就绪**，入口 `D:\project\Orielfolder\oriel-v2\build\046-r3-target\release\OrielFolderDev.exe`。在 oriel-v2 进程内将 CARGO_TARGET_DIR 指向 build/046-r3-target 的绝对路径、TEMP/TMP 指向项目 work/s2-1219，运行 `pwsh -NoProfile -File ../work/s2-1219/build-dev.ps1` 退出 0。未写旧两套产物。日志 work/s2-1219/046-r3-dev.log 及 046-r3-verified-final.log。
- PowerShell 读取 PE 确认主程序 8664（11,444,736 字节）、三个辅助程序 8664、代理 8664（343,040 字节）及 014C（216,064 字节）。双架构指 x64 主程序与 x64/x86 代理。部署副本与 Cargo 产物逐字节相同，dumpbin 确认双代理都导出 DllGetClassObject 和 DllCanUnloadNow。原 x64 代理有 LNK4104。176 项资源、PDFium、OtterZip 及 UNRAR 许可与源文件一致。初次 fc.exe 无法识别斜杠相对路径，改用解析出的绝对路径全部通过。固定探针 54,704,640 字节，最后写入时间 UTC 04:47:15 未变。
- Git rewrite/v2，46f92ee。work/s2-1219/046-r3-fix-before.txt 与 046-r3-fix-after.txt 的路径状态相同，暂存 0、未暂存 81、未跟踪 11。未操作真实桌面、改系统、改正式版、提交或委派。真实复测由父会话执行，结果尚未收到。

- 继续同一认领。父会话第二版探针实测两项均失败。新窗 /select, 在 +1129 ms 收到 SHOW，+1721 ms 才 CREATE。SHOpenFolderAndSelectItems 在 +199 ms 首次显示启动时隐藏的旧句柄。两者均已读取到两次稳定且精确的单文件选区，旧策略分别报 reject_missing_create、reject_existing，最终均 no_candidate。调用来自独立测试，微信和 Codex 的具体 API 仍未知。
- 改动限 crates/oriel-ui/src/window/explorer.rs、explorer/{native.rs,tests.rs,native/probe.rs} 和共享记录。首次 SHOW 可直接建立新窗候选。相同 PID/TID 的后到 CREATE 不重置候选。启动集合中仅隐藏、非最小化、独立、无已有文件视图及多标签迹象的框架保留一次资格，匹配 HWND、PID、TID。隐藏创建等候超过 2 秒也按预热处理，必须连续两次取得相同的非空真实选区。隐藏、销毁、标签或视图替换均撤销。首次创建及同一子句柄的重复通知不误撤销。
- 保留系统映像、窗口、单标签、唯一 Shell 对象、本地真实目录、开关、代次、主动打开避让、绘制回执及关闭前复核。每个 STA 在原 4 秒期限内只重试初始未就绪的 COM / 视图阶段，间隔 120 ms。首次有效快照后禁止失败重启，仅允许同路径空选区转非空后再次核验。时间戳变化需同时有位置变化和同刻系统移动记录，按住鼠标按钮或输入无法确认时留窗。输入采样无法证明两次读取间的所有动作，阻塞中的 COM 调用无法中断，过期结果不得关窗。
- **父会话复测入口已固定**。测试 exe 位于新目录，后续直接调用，勿用 cargo test 重编。探针走生产事件、线程上限、STA、期限、身份、输入、重试及稳定判定。单测进程没有 Oriel hub，仅此处跳过 hub 存活查询，另要求随机标题、测试目录和唯一假文件精确匹配。在导航前截断，绝不发送 UI 请求或 Quit。测试会留下假文件和窗口。测试时应没有其他接管程序干扰。

```powershell
Set-Location D:\project\Orielfolder\oriel-v2
$probe = '.\build\046-r3-target\debug\deps\oriel_ui-e8a85d0ceb69327f.exe'
& $probe --ignored bug046_desktop_ --nocapture --test-threads=1
$LASTEXITCODE
```

- 回传 046 行及退出码即可。仅 stop=stable_exact 且两项通过说明原生候选和选区通过。marker_not_ready 表示首次检查时标题尚无本次随机标记。未匹配、无候选、工作线程不可用或超时均失败。真实 UI 回执、关窗、托盘恢复和第三方应用须用完整 Dev 另验。
- 新目录 build/046-r3-target，临时目录使用项目 work/s2-1219。原代码 `cargo test --locked --offline -p oriel-ui --lib -- bug046_show_first bug046_hidden_precreation bug046_initial_unused` 3 失败。修后 `cargo test --locked --offline -p oriel-ui --lib --no-run` 成功。上述 exe `--ignored --list bug046_desktop_` 核对 2 入口。直接运行 `& $probe bug046 window::tray_tests:: window::registry::tests:: window::settings_window::advanced_page::tests:: window::settings::tests:: window::hub::tests::forwarded_requests --test-threads=1` 48 通过、桌面 2 忽略，含真实目录加载、多选滚动和绘制条件。日志 work/s2-1219/046-r3-{red,compile,ui}.log。

- `cargo fmt --all --check`、`cargo clippy --locked --offline -p oriel-ui --lib --tests -- -D warnings`、`git diff --check` 均通过。Clippy 首次仅报测试 Trace 中的类型过于复杂，提取等价类型别名 Observation 后复查通过。此变动仅涉及测试源码的类型写法，通知父会话后没有重编测试 exe。日志见 work/s2-1219/046-r3-{fmt-final,clippy-final,diff-final}.log。
- **本轮完整 Dev 复测** 使用 `oriel-v2\build\046-r3-target\release\OrielFolderDev.exe` 和同目录文件。下方第二阶段隔离步骤仅供参考，启动路径改为本轮目录，/select, 开关和路径必须分开传，例如 `explorer.exe /select, "$a\示例 119.txt"`。原有 Dev 可能接收同作用域单实例请求，不能把旧进程结果算入本轮。请在隔离会话核对开关启停、托盘唤起、两种显式选择、新窗与预热、选中项滚动可见。再验证最小化还原、原有可见窗口、多标签、切换目录、改变选区和超时均保留 Explorer。预热窗没有选区时应保留。另测轻微鼠标移动，以及真实微信和 Codex。

### 第三轮早期诊断（历史，旧程序及旧复测指令已由上文取代）

- 用户复测 046-dev-target 12:02 版 PID 84504，微信和 Codex 均失败。保留第二阶段代码，未替换运行版本。第三轮仅做诊断。单写入，未委派。下方第二阶段验收状态已被本次反馈取代。
- 修改 crates/oriel-ui/src/window/explorer/native.rs，在实际 WinEvent 回调分流到测试观察器，共用窗口校验、IShellWindows、单标签及快照读取，返回固定阶段与 HRESULT。新增 explorer/native/probe.rs，限非 release 单元测试。观察器在启动接管工作线程前截住所有候选，不提交导航、不调用 Quit。独有目录在 oriel-tests/runs/cargo/b046-<GUID>，每次只创建一个假文件，均保留。
- **父会话首测反馈与第二版诊断** 两入口均输出 no_new_marked_CabinetWClass 却显示 ok。前者把 /select, 和含空格的路径整体加引号，仅打开主页。后者在 Shell 已选中 1 个假文件，Win11 隐藏预建窗却被窗口差集排除。仅修改测试模块 explorer/native/probe.rs。拆分参数，记录启动前可见性和进程、线程身份，跟踪新窗口和初始隐藏后显示的同一窗口。原本可见窗口不进入快照。未改产品接管策略。
- **父会话在沙箱外 PowerShell 手动运行**。使用无其他接管程序干扰的测试桌面，避免原先运行的 Dev 独立接管假文件。无需更改设置或操作用户窗口。逐条执行并保持静止。两次分别保留假文件目录及窗口。

```powershell
Set-Location D:\project\Orielfolder\oriel-v2
$probe = '.\build\oriel-target\debug\deps\oriel_ui-e8a85d0ceb69327f.exe'
& $probe --ignored --exact window::explorer::native::probe::bug046_desktop_select --nocapture --test-threads=1
"select exit=$LASTEXITCODE"
& $probe --ignored --exact window::explorer::native::probe::bug046_desktop_shell --nocapture --test-threads=1
"shell exit=$LASTEXITCODE"
```

- 仅回传 046 行和两个退出码。old 和 initial_hidden 表示在启动集合中及初始隐藏。绑定时显示当时收到的 CREATE_count、SHOW_count，之后以逐条事件为准。只读系统 Explorer 且标题含本次随机标记的候选，精确核对 Shell 目录后才查文件和选区。未绑定时也输出匿名窗口事件及筛选原因。无需回传标题、路径或截图。
- SHOW=reject_existing 表示真实监听器排除了旧窗口，仍继续只读采样。采样时间从首个 SHOW 起算，缺失时从发起时算。guard 记录候选、存活、输入和 4 秒时限，reject 和 hr 记录快照拒绝点。只有原生 guard=ok 且连续两次快照一致、准确选中唯一假文件才报 stop=stable_exact。无匹配、无候选、超时、选区变化或最终未稳定均失败，若选中正确但候选被拒也返回非零。6 秒循环无法中断阻塞的 COM 调用。未测 hub、UI 回执或关窗。
- 在 oriel-v2，TEMP/TMP 指向项目 work/s2-1219。先运行 `cargo test --locked --offline -p oriel-ui --lib bug046_probe` 得缺失诊断函数 E0425。实现后修正宏可见性，`cargo test --locked --offline -p oriel-ui --lib -- bug046 --skip real_loader` 11 通过，2 桌面测试默认跳过。`cargo fmt -p oriel-ui --check`、`cargo clippy --locked --offline -p oriel-ui --lib --tests -- -D warnings` 通过。测试程序 `--ignored --list bug046_desktop_` 核实两个入口。未启动真实 Explorer、Oriel 或操作桌面。原有状态均保留，对比 work/s2-1219/046-r3-before.txt 只增加 probe.rs 路径。下一步拿到实测后先写失败复现再改。

- **第二版验证** 同一目录和临时目录，`cargo test --locked --offline -p oriel-ui --lib bug046_probe` 原逻辑 3 失败、2 通过。增加旧窗仅 SHOW 的离线模拟后，`cargo test --locked --offline -p oriel-ui --lib -- bug046 --skip real_loader` 15 通过、2 忽略。`cargo fmt -p oriel-ui --check`、`cargo clippy --locked --offline -p oriel-ui --lib --tests -- -D warnings`、`git diff --check` 通过，Cargo 缓存硬链接不可用时改用复制。上方程序 `--ignored --list bug046_desktop_` 列出两个入口，未运行桌面测试。对照 work/s2-1219/046-probe2-before.txt，Git 路径状态相同，暂存 0、未暂存 81、未跟踪 11。父会话回传后再决定接管方案。

### 第二阶段历史状态

- **TASK_ID** 12-19-s2-dev，2026-12-19，Codex Work，阶段 3，部分完成。唯一写入者，未委派。
- **Git** rewrite/v2，HEAD 46f92ee。第二阶段开始前暂存 0、未暂存 71、未跟踪 6。比较项目 work/s2-1219/before.txt，原 33 项状态均保留，第一阶段新增 44 条状态，含本任务目录的 5 个文件。第二阶段对照 046-before.txt 与 046-after.txt，原 77 项保留，新增 10 个修改状态、3 个未跟踪的 explorer 模块文件和 Trellis 按行数自动新开的 journal-3.md，合计暂存 0、未暂存 81、未跟踪 10。没有提交、推送、安装或改系统配置。
- **结果** BUG-004 至 011 待验收，046 在原有参数修复基础上新增可选接管，真实桌面待验证。051 方案 A 已构建和部署 Dev x86、x64 代理，隔离 COM 验证通过，待验收（未提交）。逐项原因、证据、复测与 GitHub 草稿见 ../../bugs.md。

### BUG-046 第二阶段（2026-12-19，Codex Work）

- **当前待验收（未提交）**。只使用 `oriel-v2\build\046-dev-target\release\OrielFolderDev.exe` 及同目录配套文件。不要用默认 build/oriel-target 下的旧主程序验证本轮。未运行 Dev GUI，未接管桌面或动用户窗口。
- 用户复测 Codex「在资源管理器中打开」、微信「在文件夹中显示」仍走 Explorer。观察到 RustyFiles 先显示 Explorer 再转交选中项。具体调用 API 未取证。前一轮的启动参数修复仍保留。
- 设置 → 高级 → 默认文件管理器卡片下增加独立开关「增强型资源管理器接管」。默认关闭，即时生效，不随备份导入自动开启。单实例所有者复用托盘，关闭最后一个主窗口时隐藏并可再唤起。关闭开关遵循原来的最小化到托盘偏好。无开机启动更改，托盘退出后停止。
- 本轮文件包括 oriel-core 的 settings.rs、settings/schema.rs、十语 locales，以及 oriel-ui 的 pane/menus.rs、window.rs 和 window 下的 explorer.rs、explorer/{native,tests}.rs、hub.rs、forwarding.rs、render.rs、tabs.rs、settings.rs、settings_window/advanced_page.rs。其余原有修改保持原状。
- 进程外 WinEvent CREATE → SHOW，启用前快照排除旧窗。校验独立 CabinetWClass、进程映像、PID/TID、单 ShellTabWindowClass（含隐藏标签）、唯一 Shell 自动化对象和活动视图。每候选独立 STA，最多 4 个。COM 只在工作线程使用。首次延迟 180 ms，选区稳定间隔 100 ms，空选区 280 ms，后到的非空选区再验证一次。无周期扫描，不预先隐藏 Explorer。
- 本地固定或可移动盘，要求真实目录、文件系统路径和 Shell 解析路径一致，拒绝桌面根、重定向至不同目标的链接和虚拟位置。仅接受同一目录内完整选中项，最多 4096 个。最近激活的 Oriel 主窗口优先复用匹配目录的已加载标签，重新请求列表。异步等候指定窗格和加载代次，全部选中、滚动、绘制并确认。每次请求独立回执，串行交给 UI，创建后从显示事件起限 4 秒。重新核实同一 COM 对象、窗口、标签、视图、路径、选区及开关，再仅向原对象请求 Quit。无按标题关窗、无按句柄补关、无注入。
- 安全边界包括用户输入变化、Oriel 主动要求用 Explorer（3 秒内避让）、遇到多标签或视图更换、目录加载失败、选中项不可见、超时、切换标签、关闭开关和退出。无法确认就保留 Explorer，可能同时显示两个窗口。后台阻塞的 COM 调用不会等待 UI 或阻止进程退出，超期回报不能关窗。未知标签结构及缺少 ShellTabWindowClass 的系统保守跳过。Windows 没有将跨进程检查和关闭合为一个原子操作，最终核验后仍可能发生外部变化。

#### 本轮验证

- 原版 `cargo test --offline --locked -p oriel-ui --lib bug046` 在缺少独立设置绑定处失败。未在用户桌面复现。改后在 oriel-v2 执行以下定向检查，临时目录指向项目 work/s2-1219。
- `cargo test --locked --offline -p oriel-ui --lib -- bug046 window::tray_tests:: window::registry::tests:: window::settings_window::advanced_page::tests:: window::settings::tests:: window::hub::tests::forwarded_requests` → 33 通过。其中 10 项 BUG-046，含隔离设置落盘与重载、托盘隐藏窗口仍可路由、已有标签、创建和销毁、瞬时多标签、导航、选区后到、路径、选中匹配、回执条件。实际加载 oriel-tests/runs/cargo/s2 临时目录的 40 个文件，核验多选、滚动可见范围、窗格和代次。未创建 GUI 窗口。
- `cargo test --locked --offline -p oriel-core --test catalogue` → 13 通过。 `cargo clippy --locked --offline -p oriel-core -p oriel-ui --lib --tests -- -D warnings`、`cargo fmt --all --check`、`git diff --check` 均通过。Cargo 有增量缓存硬链接转复制提示，Git 有换行提示。日志在 work/s2-1219/046-{ui-final,catalogue,clippy-verified,diff}.log。

- `cargo test --locked --offline -p oriel-core --lib -- launch:: cli::tests::explorer config_backup::tests::every_backup_entry_has_one_unique_export_name_and_legacy_type` → 8 通过。两段 PowerShell 已用 Parser 验证语法，C# 多选调用声明已用 Add-Type 编译，未调用 Shell。

- `cargo test --locked --offline -p oriel-ui --test views -- switching_views_keeps_selection list_keyboard_moves_scroll details_visible_range_during_navigation` → 3 通过。合计 57 项，重复运行不重复计数。证据见 work/s2-1219/046-launch.log、046-views.log。

#### Dev 构建与产物

- 在项目根执行 `pwsh -NoProfile -File work/s2-1219/build-dev.ps1`，初次和加上焦点可见核验后复跑均在更新默认目录 OrielFolderDev.exe 时报 os error 5，退出 1。原文件 11,414,528 字节。沙箱外只读进程查询、隔离构建两次审批均返回 approval request failed，未确认是文件占用还是权限原因。未终止进程或手工覆盖，日志为 work/s2-1219/046-dev-build.log 和 046-dev-final.log。
- 最终在沙箱内项目根的独立 PowerShell 进程执行下列命令，退出 0。沿用项目内 i686 标准库，没有改全局设置。产物目录名 release 是 Cargo 优化级别，默认 Dev 身份。日志见 work/s2-1219/046-dev-isolated.log。x64 代理仍有原有 LNK4104 导出警告。

```powershell
$env:TEMP=$env:TMP=(Resolve-Path work/s2-1219).Path
$env:CARGO_TARGET_DIR=Join-Path $PWD 'oriel-v2/build/046-dev-target'
pwsh -NoProfile -File work/s2-1219/build-dev.ps1
```

- PowerShell BinaryReader 核验 PE，OrielFolderDev.exe 为 8664（11,439,104 字节），OrielFolderDev.FileDialogProxy.dll 为 8664（343,040 字节），OrielFolderDev.FileDialogProxy32.dll 为 014C（216,064 字节）。两份部署 DLL 分别与对应 Cargo 输出用 fc.exe /b 比对均无差异。没有构建 x86 主程序。

#### 父会话沙箱外隔离验证步骤

1. 仅重跑模拟和隔离加载可在项目 oriel-v2 下执行 `cargo test --locked --offline -p oriel-ui --lib bug046`，不启用真实监听。原生验证请在**独立 Windows 11 测试虚拟机或无用户窗口的专用测试登录会话**执行。私有 LOCALAPPDATA 和实例名只隔离 Oriel，不能隔离同一桌面的 WinEvent。不要在日常桌面开启测试。无需改文件关联、注册表、正式版或开机启动。
2. 在隔离环境使用相同的 D 盘项目路径与整套 Dev 构建目录。以下 PowerShell 7（pwsh -STA）片段仅给测试进程设置独立目录和作用域。不要传 --new-instance，它没有监听所有权。启动后先保持接管关闭。

```powershell
Set-Location D:\project\Orielfolder
$scope = 'b046-' + [guid]::NewGuid().ToString('N').Substring(0,12)
$root = Join-Path $PWD "oriel-tests\runs\$scope"
$data = Join-Path $root 'OrielFolderDev'
$a = Join-Path $root '聊天 文件 A'
$b = Join-Path $root '聊天 文件 B'
$null = New-Item -ItemType Directory -Path $data,$a,$b
foreach ($dir in @($a,$b)) {
    1..120 | ForEach-Object { [IO.File]::WriteAllText((Join-Path $dir ('示例 {0:D3}.txt' -f $_)), '046') }
}
[IO.File]::WriteAllText((Join-Path $data 'settings.json'),'{"version":1,"Language":"zh-Hans","MinimizeToTray":false,"RestoreTabsOnStartup":false,"PersistentIndexEnabled":false,"ShowGitIntegration":false,"DefaultPreviewEnabled":false}')
$psi = [Diagnostics.ProcessStartInfo]::new((Join-Path $PWD 'oriel-v2\build\046-dev-target\release\OrielFolderDev.exe'))
$psi.UseShellExecute = $false
foreach ($k in 'LOCALAPPDATA','USERPROFILE','TEMP','TMP') { $psi.Environment[$k] = $root }
$psi.Environment['ORIEL_INSTANCE_SCOPE'] = $scope
$psi.Environment['ORIEL_INDEX_ROOTS'] = $root
$psi.Environment['ORIEL_NO_ONBOARDING'] = '1'
$psi.ArgumentList.Add($a)
$dev = [Diagnostics.Process]::Start($psi)
```

3. 关闭状态用 `explorer.exe "/select,$b\示例 119.txt"` 留一个旧测试窗口。开启独立开关，旧窗和在其中导航、加标签都应保持。执行 `explorer.exe "/select,$a\示例 119.txt"`，保持鼠标静止，不再按键，确认系统实际新建独立窗时 A 标签被复用、文件选中并滚动可见。旧 B 不关闭。系统复用旧窗口时应跳过，不能当作成功。分别测试 `explorer.exe "$a"` 的空选区和 `explorer.exe "/select,$a\示例 120.txt"`。每次记录窗口数、标签数和选中结果，避免截取无关内容。
4. 在隔离会话用外部调用者对同一文件夹的「示例 117.txt」「示例 120.txt」调用 SHOpenFolderAndSelectItems（下方片段）。确认 Oriel 两项都选中，焦点可见。若系统复用了旧窗，应保留旧窗。关闭最后一个 Oriel 主窗口，确认托盘驻留，再打开全新测试目录，确认唤起。同目录连开、不同目录并发、打开瞬间改导航或开第二标签、选区变化、开关关掉、Oriel 手动「在资源管理器中打开」、特殊位置都要检查未误关。关闭接管后新 Explorer 应保持。再开启后从托盘退出，确认进程退出且不再接管。

```powershell
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class Reveal046 {
    [DllImport("shell32.dll", CharSet=CharSet.Unicode, ExactSpelling=true)]
    static extern IntPtr ILCreateFromPathW(string path);
    [DllImport("shell32.dll")] static extern IntPtr ILFindLastID(IntPtr pidl);
    [DllImport("shell32.dll")] static extern void ILFree(IntPtr pidl);
    [DllImport("shell32.dll")] static extern int SHOpenFolderAndSelectItems(IntPtr parent, uint count, IntPtr[] children, uint flags);
    public static void Pair(string dir) {
        var p=ILCreateFromPathW(dir);
        var x=ILCreateFromPathW(System.IO.Path.Combine(dir,"示例 117.txt"));
        var y=ILCreateFromPathW(System.IO.Path.Combine(dir,"示例 120.txt"));
        try {
            if(p==IntPtr.Zero || x==IntPtr.Zero || y==IntPtr.Zero) throw new InvalidOperationException();
            Marshal.ThrowExceptionForHR(SHOpenFolderAndSelectItems(p,2,new[]{ILFindLastID(x),ILFindLastID(y)},0));
        } finally { ILFree(y); ILFree(x); ILFree(p); }
    }
}
'@
[Reveal046]::Pair($a)
```

5. 原生 WinEvent 顺序、实际 Shell COM 读取和 Quit 行为、Windows 版本差异、托盘图标与焦点、闪烁和性能、十语视觉排版、Codex 与微信真实入口均未实测。以上桌面操作和片段未运行。完成隔离测试后仍需用户验收。未跑全量或正式版。

### Completed work / Files modified

- 006/007 在 settings/changes.rs 和 settings_window{.rs,/actions.rs} 按显示路径在同一锁内更新索引列表，在原按钮下呈现错误。
- 005 在 pane/shell.rs 允许归档浏览时提交本地列图标请求，views/miller/tests.rs 验证请求内容。
- 008 修改 iconpack.rs、iconpack/glyphs.rs、tests/appearance.rs。核对 Remix 82、Tabler 100 项和结构图标。Phosphor 89 项及结构字形对照图保存在 work/s2-1219/phosphor.png、glyph1.png、glyph2.png，资源未修改。
- 009/010 修改 window/{network,remote,dialogs}.rs、strings.rs、strings/{ops,preview,workspaces}.rs、pane/status.rs、window/file_dialog_picker/paint.rs、十语 locales。窗口保留状态数据，按当前语言生成展示，波兰语整数增加 few 变体。
- 011 在 window/instance.rs 交给加载器验证。现有 split.rs 已异步，未改动。
- 004 在 oriel-shell/src/clipboard.rs 处理 W/A 描述符、流、内存、结构化存储、索引与重名保护。复用 oriel-core/src/location.rs 导出的路径校验。合成数据在项目 oriel-tests/runs/cargo/s2，不访问真实剪贴板。
- 051 在 oriel-core/src/identity.rs、tests/identity_map.rs、file_dialog_reg.rs 及测试、oriel-filedlg-proxy/src/{transport/ipc,tests}.rs、tools/{build-dev.ps1,build-support/identity-map.ps1} 增加 Dev x86 适配、双视图注册及回滚，缺 x86 产物时仍可用原 x64 开关。
- 046 在 launch.rs 支持未加引号且含空格的 /select, 选择目标。没有改系统关联或劫持 Explorer。
- 追加原登记交接、12-17-compact-file-dialog 和 12-17-bug-044-045-046 检查点。原有 bugs.md、两份交接、identity.rs 与工作日志按原内容增量更新。其他预存改动（含 cli.rs、split.rs、build-release.ps1、规范与 skills-lock.json）未接手。

### Tests actually executed

以下为最终选中的 70 项，重复执行不重复计数。初次复现失败记录见共享明细。命令均在 oriel-v2 下执行，临时目录为项目 work/s2-1219。

- `cargo test --offline --locked -p oriel-ui --lib -- s2_ settings_window::actions:: settings_window::pages:: window::instance::tests:: views::miller::tests:: file_dialog_toggle` → 37 通过。
- `cargo test --offline --locked -p oriel-shell --lib -- s2_proxy ownership_and_root_guards clipboard::tests` → 9 通过。含真 COM 模拟三种介质，重新打开编号后的复合文件读取流。
- `cargo test --offline --locked -p oriel-core --test appearance -- s2_ real_icon_pack` → 2 通过。
- `cargo test --offline --locked -p oriel-core --test catalogue` → 13 通过。
- `cargo test --offline --locked -p oriel-core --lib -- launch:: cli::tests::explorer` → 7 通过。新增用例已通过实际 Cli::parse_tokens，检验父目录和选中名。
- `cargo test --offline --locked -p oriel-core --test identity_map` → 1 通过。
- `cargo test --offline --locked -p oriel-filedlg-proxy --lib system_clsids` → x64 1 通过。
- `cargo fmt --all --check`、`cargo clippy --locked --offline -p oriel-core -p oriel-shell -p oriel-filedlg-proxy -p oriel-ui --lib --tests -- -D warnings`、`git diff --check` 通过。Cargo 有增量缓存硬链接转复制提示，Git 有换行转换提示。
- Windows PowerShell 默认脚本策略拒绝执行，未调整策略。改用 `pwsh -NoProfile -File tools/build-dev.ps1` → 退出 0，Dev x64 主程序 11,414,528 字节、代理 343,040 字节，代理导出仍有 LNK4104。构建明确警告缺少 x86 标准库。日志见 work/s2-1219/dev-build-pwsh.log。

### BUG-051 续修与验证（2026-12-19，Codex Work）

- **后续 Dev 构建** 从项目根运行 `pwsh -NoProfile -File work/s2-1219/build-dev.ps1`，实测退出 0。入口使用此次解压的 1.99.1 标准库，调用原 Dev 脚本后恢复进程参数。更换 rustc 版本时需匹配的标准库。本机直接运行原脚本且未提供 sysroot 时仍会警告并跳过 x86，不能据留存 DLL 判断本次已更新。
- **编译** 父会话已校验压缩包，解压在 work/s2-1219。仅在进程内设置 `CARGO_TARGET_I686_PC_WINDOWS_MSVC_RUSTFLAGS` 指定解压组件的 sysroot。在 oriel-v2 运行 `cargo build --release --locked --offline -p oriel-filedlg-proxy --target i686-pc-windows-msvc` → 0，默认 Dev 身份。
- **构建回归** 同一进程参数下运行 `pwsh -NoProfile -File ../oriel-tests/tools/bug-051/test-dev.ps1`。原版跳过 x86 → 让 tools/build-dev.ps1 识别目标级 sysroot 后复现复制源多出一层 release → 按原 identity-map.ps1 从 target_directory 解析 proxy32，测试退出 0。两份输出通过 fc.exe /b 比对。未改 Rust、身份映射、安装器或正式版。
- **产物** build/oriel-target/release 下 OrielFolderDev.FileDialogProxy32.dll 为 014C、216064 字节，OrielFolderDev.FileDialogProxy.dll 为 8664、343040 字节。dumpbin /headers /exports 确认均按标准名称导出 DllGetClassObject、DllCanUnloadNow。x64 LNK4104 对应导入库内可见的两个符号，/linkermember:1 已核对。动态调用正常，保留原导出与警告。
- **原生验证** MSVC 分别以 x86 / x64 编译 oriel-tests/tools/bug-051/probe.cpp。在独立 STA 进程直接加载已部署 DLL，验证具名导出、未知 CLSID 拒绝、两类工厂创建、Set/GetOptions 与 Set/GetFileName、DllCanUnloadNow 状态及卸载。另以私有清单按系统 CLSID 调 CoCreateInstance，确认代理有活对象，释放后可卸载。清单须和 DLL 并排，否则报 0x8007007e。Dev 重编后旧 x64 测试副本与新产物不同，保留旧副本，在 deployed 下对两份新副本重新逐字节核对后均通过。未调用实际 Show。
- **证据** work/s2-1219/051-dev-build.txt，oriel-tests/runs/s2-1219-051/{x86,x64}-dev.txt、deployed/{x86,x64}-isolated.txt。在 deployed 目录用 `./com-x86.exe "$PWD\OrielFolderDev.FileDialogProxy32.dll" "$PWD\x86.manifest" "$PWD"` 复测，x64 用 com-x64.exe、无 32 后缀的 DLL 和 x64.manifest。使用 Windows 反斜杠路径，两条命令实测均通过。传混合斜杠路径时 x86 探针的已加载模块未观察到 COM 活对象，不能据此判定激活成功。
- **定向单测** `cargo test --locked --offline -p oriel-filedlg-proxy --target i686-pc-windows-msvc --lib system_clsids` 1 通过。相同命令末尾把 system_clsids 换为 `-- --skip self_heal --skip system_clsids`，7 通过（含测试传输下的 Show）、1 失败。未执行写注册表的 self_heal。

### Unfinished modifications / Failed approaches / Known risks（早期记录，046 第二阶段见文首）

- 上轮 E0463 和下载 DNS 失败已通过父会话提供的标准库解决。没有变更全局工具链。x86 的 split_frame_round_trip_and_peer_identity 在沙箱内报 0x80070005。x64 对照 `cargo test --locked --offline -p oriel-filedlg-proxy --lib split_frame_round_trip_and_peer_identity` 同样失败。两次沙箱外单项复测申请均返回 approval request failed，原因未定。未放宽管道 ACL，未验证真实跨进程选择器通信。
- 未运行会写私有注册表的生命周期与回滚测试，未启用真实开关、未对系统或其他应用注入。真实 WeCom 保存 API、微信调用路由不明。硬编码 Explorer 或绕过普通动词的系统接口无法由本次解析修复接管。
- 未做桌面验收、真实 Outlook、网络共享、不可达 UNC 耗时、性能、全工作区或正式版检查。仅测试相关 Dev 路径。

### Next step / Needs user approval（第一阶段原记录）

在获准的普通 Dev 环境单独核对两种位数的管道自连。双视图冲突与恢复、真实企业微信聊天文件另存为仍待独立验收，未经授权不改注册与系统配置。正式版交付不属于本轮。

## Checkpoint Log
- 2026-12-19 Codex Work BUG-054 第七轮。23:22:39 父测 A 组 3/3，B 组首尾通过，三次自动交还顺序及 UIA 选区正确。中间最小化单选旧逻辑离线 bug054_fresh 失败（101），repeat_show 七项均 false，随后撤销，见 ../work/s2-1219/054-fresh-red.log。旧调试版已备份并比对。
- 2026-12-19 Codex Work BUG-054 第六轮。23:15:00 父测指向换代和销毁后 SHOW。提取原判断后离线 bug054_ 19 通过、2 失败（101），复现同目录刷新被拒和 destroy 后 restore_posted=true returned=true。见 ../work/s2-1219/054-refresh-red.log，旧调试版已留存。
- 2026-12-19 BUG-053 同绝对目录 cargo build --locked --offline -p oriel-app 成功，21:29:07 调试 Dev 复制核对完成。见 work/s2-1219/053-lookback-{debug,verify}.log。
- 2026-12-19 BUG-053 沿用第五轮绝对目标目录及六组离线筛选，80 通过、4 桌面忽略，含回看两项及一次刷新物理坐标的负坐标回归。见 work/s2-1219/053-lookback-green.log。cargo fmt -p oriel-ui --check 和 git diff --check 通过。
- 2026-12-19 BUG-053 离线 bug053_lookback 两项旧判断失败（101），一项完整复现用户的八个布尔值，另一项复现中间时间不在次项。见 work/s2-1219/053-lookback-red.log。
- 2026-12-19 Codex Work 续接 BUG-053。21:22:58 版实际点击移开鼠标，20 ms input_changed，resampled、accounted 为真，history 为假。仅改原输入检查和探针，离线复现后交回调试版。
- 2026-12-19 BUG-053 移动判定调试 Dev 21:22:58 构建和复制核对完成。保留 BUG053TRACE 交还父会话，待真实输入验证，未代验收。
- 2026-12-19 BUG-053 时间区间复核后，同第五轮六组离线 77 通过，4 桌面忽略，新增 5 项均通过。日志 work/s2-1219/053-motion-final-green.log。
- 2026-12-19 BUG-053 首轮定向 76 通过、4 桌面忽略。追加模拟发现旧时间早于上次采样却可匹配历史次项，bug053_motion_does_not_cover 失败（101）。收紧至本次区间，复跑定向。
- 2026-12-19 BUG-053 移动判定。等价提取旧采样顺序与历史首项判断，离线 bug053_motion 三项均失败（101），见 work/s2-1219/053-motion-red.log。覆盖坐标和时间错配、同像素连续记录、仅比较返回时间。真实日志只能确定 input_changed。
- 2026-12-19 Codex Work 续接 BUG-053。18:10:22 真实点击出现 input_changed，鼠标静止对照成功。仅修移动判定，离线调试版交父会话实测。
- 2026-12-19 BUG-053 优化 Dev 18:21:55 构建成功。8 个 PE 架构与 184 份配套副本核对通过。原 BUG-053 待验收（未提交），交还父会话独立实测。
- 2026-12-19 BUG-053 清理后复核。与本轮开工副本逐行比对，explorer/native.rs 仅移除 47 行临时跟踪，无新增行。Explorer 源码复扫通过。与 053-folder-green.log 比对，六组用例名和结果一致，72 通过（含 Explorer 48），4 桌面忽略。沿用第五轮 fmt 与 Clippy 命令，均退出 0。日志 work/s2-1219/053-folder-final-{green,fmt,clippy}.log。
- 2026-12-19 Codex Work 续接 BUG-053 收尾。父测调试 Dev 直接目录 3/3。已核对 053-folder-red.log 的 3 项失败，清理前检查在 explorer/native.rs 检出 BUG053TRACE 和 8 处调用。仅移除临时跟踪，保留测试探针和既有接管策略。
- 2026-12-19 BUG-053 复用 build/053-fast-target 执行 cargo build --offline --locked -p oriel-app 成功，见 work/s2-1219/053-folder-debug.log。fc.exe /b 使用反斜杠核对主程序完全一致，PE 8664，有 BUG053TRACE。未改配套、运行中的优化版、系统或正式版。未操作桌面，未暂存或提交。
- 2026-12-19 BUG-053 直接打开目录。复用第五轮绝对目标目录与六组离线筛选，72 通过、4 桌面忽略，含新增 3 项。Explorer rustfmt --check、git diff --check 通过，日志 work/s2-1219/053-folder-green.log。
- 2026-12-19 BUG-053 直接打开目录。等价提取原空选区、初次快照、复显判断后，离线 bug053_folder 3 个新用例均失败，退出 101，见 work/s2-1219/053-folder-red.log。
- 2026-12-19 Codex Work 续接 BUG-053。单写入，限定原 Explorer 文件，先复现预热窗直接打开目录和空选区期间的同窗复显。父会话负责实测。
- 2026-12-19 BUG-053 第五轮交付优化 Dev 17:34:48，双架构与 184 份文件核对通过，git diff --check 通过。与 work/s2-1219/053-r5-before.txt 对比状态无增减，rewrite/v2，HEAD 46f92ee，未暂存 81、未跟踪 12、暂存 0。未提交、推送或启动 Dev，父会话独立实测，客户端仍待验收。
- 2026-12-19 BUG-053 第五轮。六组离线测试 69 通过、4 桌面忽略，新增两项均通过。fmt、定向 Clippy 通过。核对未跟踪源码，仅 native.rs、native/cover.rs 有本轮产品改动。优化 Dev 增量构建已启动。
- 2026-12-19 BUG-053 第五轮。将原双视图 IsChild 判断等价移入可模拟函数，离线 bug053_destroyed_placeholder 在旧判断上得到 window_changed，退出 101，见 work/s2-1219/053-r5-red.log。
- 2026-12-19 Codex Work 续接 BUG-053 第五轮。第四轮调试版父测 8/9，通过模拟核查原占位视图销毁竞态，限定原 Explorer 文件。沿用 build/053-fast-target，父会话独立实测最终 Dev。
- 2026-12-19 第四轮沿用 build/053-fast-target。离线 `cargo test --locked --offline -p oriel-ui --lib -- window::explorer:: --test-threads=1` 43 通过、4 忽略，`cargo build --locked --offline -p oriel-app` 成功，见 work/s2-1219/053-reshow-{green,build}.log。Explorer rustfmt、git diff --check 通过。
- 2026-12-19 Codex Work BUG-053 第四轮。旧实现离线 bug053_preloaded_reshow 在 +313 ms 复显时撤销原候选，退出 101，见 work/s2-1219/053-reshow-red.log。
- 2026-12-19 Codex Work BUG-053 第三轮。按原判断提取子窗口记录和复核，离线 `cargo test --locked --offline -p oriel-ui --lib -- bug053_handoff --test-threads=1` 两项均复现 window_changed，见 work/s2-1219/053-views-red.log。
- 2026-12-19 Codex Work 续接 BUG-046 第二阶段。已核对用户授权、原有未提交状态与构建入口。限定 Dev、模拟测试，实际 Explorer 交互留给隔离桌面。
- 2026-12-19 Codex Work 006/007 红绿各 2 项，005 旧分支跳过 Miller 已复现。x86 Rust std 缺失，项目内下载 DNS 失败，审批请求失败。
- 2026-12-19 005/008/009/010/011 已红绿。appearance 2、catalogue 13、ui s2_ 8 通过。004 严格介质与路径、051 视图、046 空格截断已复现。未触碰真实应用或关联。
- 2026-12-19 004 真 COM 合成 .msg 和附件、046 启动回归、051 纯视图与 x64 类工厂通过。006 改为设置锁内匹配，Tools/语言/Miller 等共 37 项通过。补查 Phosphor 字形图，新增结构图标测试已复现错误。
- 2026-12-19 Codex Work 定向 70 项通过，Dev x64 构建成功，fmt、Clippy、diff 通过。核对十条登记的状态与明细，051 受阻，046 部分修复，未代验收。
- 2026-12-19 Codex Work 续接 BUG-051。父会话提供的 1.99.1 标准库解压至 work/s2-1219，进程级 sysroot 离线编译成功。dumpbin 检出 014C 和 8664 的具名 COM 导出。复核 Dev 脚本的目标检测与复制路径，准备双架构实测。
- 2026-12-19 x86 Cargo DLL 与 x64 Dev DLL 均已在对应位数的原生 STA 进程中通过具名导出、类工厂和对话框方法测试。x86 单测含模拟 Show 共 8 项通过，另 1 项管道自连在两种位数下均拒绝访问，沙箱外审批请求失败。未运行注册表用例。
- 2026-12-19 Codex Work 修复 Dev 构建两处错误并复跑本机入口，双 DLL 部署与隔离 COM 激活通过。BUG-051 改为待验收，原登记、相关交接和工作日志已更新。work/s2-1219/051-before.txt 与 051-after.txt 的 Git 状态一致，git diff --check 通过，未提交。
- 2026-12-19 Codex Work BUG-046 开关旧版失败，缺少独立绑定。首轮开关、事件、路径、选中、关闭条件模拟测试 5/5。已连接 hub、STA、窗格加载与渲染确认。未挂接真实桌面，继续复核竞态及 Dev 构建。
- 2026-12-19 BUG-046 最终 UI 33、语言 13、启动与备份 8 项通过，含真实加载检查焦点范围。默认目录替换 OrielFolderDev.exe 遇 os error 5，沙箱外只读进程查询与构建审批均返回 approval request failed。未终止进程或手工替换文件，改用沙箱内独立目标目录。
- 2026-12-19 Codex Work 第二阶段另有视图 3 项通过，共 57 项。隔离构建和架构、双代理逐字节比对通过。登记改待验收，原生事件及 Codex、微信入口未实测。
- 2026-12-19 Codex Work 认领 BUG-046 第三轮。用户复测 12:02 版两入口均失败。父会话负责真实桌面，本轮先交接只读探针，不改接管策略。
- 2026-12-19 Codex Work 第三轮仅交接探针。独立测试程序入口已列出，定向 11 项与格式、Clippy 通过，未运行桌面用例。保留修复中状态。
- 2026-12-19 Codex Work 续接第三轮。拆分命令参数、隐藏旧窗口转可见、无匹配误报成功的三个离线用例在原逻辑上均失败。修改探针后首批 14 项通过，继续核验仅 SHOW 的拒绝与退出结果。
- 2026-12-19 第二版探针编译完成。仅 SHOW 模拟验证 reject_existing、no_candidate 和失败返回，定向共 15 项通过。两个桌面入口留给父会话，未修改用户配置、操作桌面或提交。
- 2026-12-19 父会话实测第二版两入口均 no_candidate。第三轮实施前新目录 build/046-r3-target 下三个离线回归用例全部失败，见 work/s2-1219/046-r3-red.log。
- 2026-12-19 第三轮新测试程序固定，已通知父会话。初步离线 24 通过，完整定向 48 通过、桌面两项未运行。
- 2026-12-19 第三轮完整 Dev 双架构构建、配套文件核对、fmt、定向 Clippy、差异检查通过。已交接新目录，待父会话实测。
- 2026-12-19 Codex Work 第四轮。父测 0/2，marker_not_ready 和 reject_existing。原代码三项离线回归全部失败，见 work/s2-1219/046-r4-red.log。沿用原增量目录，本轮只编译探针。
- 2026-12-19 第四轮探针已固定。离线 26 项通过，2 个真实入口已列出，父会话待测。未重建完整 Dev，未提交。
- 2026-12-19 Codex Work 续接 BUG-053，单写入、独立 build/053-fast-target，仅离线执行。已有预热路径部分提速，新建窗口待改。
- 2026-12-19 Codex Work BUG-053 先跑 bug053_late、bug053_reshow，两项均失败（96 ms 间隔、重复 SHOW 未撤销）。日志 work/s2-1219/053-fast-red.log。开始接入后台隐藏与独立恢复。
- 2026-12-19 Codex Work BUG-053 首轮 35 项、扩大 59 项离线通过，4 个桌面入口仅列出。初次编译的 checked! 作用域错误已修复。继续核查超时恢复和身份复用。
- 2026-12-19 Codex Work BUG-053 最终 61 项离线通过，fmt、定向 Clippy 通过。首轮 Dev 双架构构建完成，已核对 PE 及副本。等最终源码重建。
- 2026-12-19 Codex Work BUG-053 最终源码再次运行 `pwsh -NoProfile -File ../work/s2-1219/build-dev.ps1` 退出 0，Dev 主程序及三辅助进程 8664，代理 8664（343040 字节）与 014C（216064 字节），fc.exe /b 比对部署副本与 PDFium 均相同。既有 x64 代理导出 LNK4104 仍在。日志 work/s2-1219/053-fast-{dev-final,verify}.log。对比 053-fast-before.txt，状态只多 cover.rs，未暂存 81、未跟踪 12、暂存 0，未提交或操作用户桌面，登记待验收。
- 2026-12-19 Codex Work 续接 BUG-053 第二轮。父测独立采样可见 937/469/469 ms，标记仅晚 0–16 ms。旧版 private_restore 父测已过。本轮只试后台同步隐藏与独立恢复，保持既有 release 目录。
- 2026-12-19 第二轮旧 recover 首次恢复投递成功即丢失未返回的隐藏记录，`cargo test -p oriel-ui --locked --offline --lib -- bug053_sync_hide` 退出 101。修后按首轮相同六组筛选，62 通过、4 桌面忽略，退出 0。cargo fmt -p oriel-ui -- --check 及 git diff --check 退出 0。日志 work/s2-1219/053-sync-{red,green,diff}.log。
- 2026-12-19 第二轮 `cargo build -p oriel-app --locked --offline` 使用 build/053-fast-target 退出 0，日志 work/s2-1219/053-sync-build.log。隔离目录主程序 fc.exe /b 一致，PE 8664，184 个配套文件逐一核对字节相同，旧 release Dev 16:58:29 和长度未变。与 053-sync-before.txt 比较状态无增减，未暂存 81、未跟踪 12、暂存 0。登记待验收，交还父会话。
- 2026-12-19 第三轮沿用第二轮六组筛选及离线 debug 构建命令。64 项通过，4 项桌面忽略，fmt、差异检查及构建通过，Git 状态无增减。日志 work/s2-1219/053-views-{red,green,build}.log。
- 2026-12-19 BUG-053 父测 21:29:07 版无输入三轮第二次开目录均超时。原判断同视图和移动历史延迟两项回归均失败，见 work/s2-1219/053-same-red.log。
- 2026-12-19 BUG-053 沿用第五轮六组离线筛选，83 通过、4 桌面忽略。cargo fmt -p oriel-ui --check 与 cargo build --locked --offline -p oriel-app 退出 0。日志 work/s2-1219/053-same-{green,debug}.log。仅更新调试 Dev 主程序，桌面交父测。
- 2026-12-19 Codex Work 续接 BUG-053。父测 21:36:15 无输入 9/9 成功，未采到客户端自然移动。清理前检查退出 1，仅 explorer/native.rs 命中临时诊断。见 work/s2-1219/053-close-213615-red.log。
- 2026-12-19 清理后相同检查退出 0。对照接手时的文件，只有 8 处共 52 行临时输出和诊断状态移除。保留测试探针和所有运行判断。复用 build/053-fast-target 离线启动优化 Dev 和六组测试，fmt、首次 git diff --check 通过。
- 2026-12-19 六组测试通过后，首次 Clippy 退出 101，location_matches 触发 cmp_owned。用 Path::new 借用解码结果，仍以 Path 比较。最终 cargo fmt -p oriel-ui --check、cargo clippy --offline --locked -p oriel-ui --lib --tests -- -D warnings 及第五轮同命令六组测试均退出 0。Explorer 59、托盘 5、注册表 11、高级页 5、设置 2、转发 1，共 83 通过，4 桌面忽略。首次优化构建启动早于此修改，须以复建结果为准。
- 2026-12-19 21:55 Codex Work 完成 BUG-053 优化 Dev 复建。21:54:51 主程序、8 个 PE 和 184 份配套核对通过。更新登记为待验收，交父会话实测，客户端正常移动仍未确认。
- 2026-12-19 Codex Work 续接 BUG-053。父测 21:54:51 版目录 3/3、2/3，调试版 257 ms window_changed，独立采样旧占位脱离后 32–47 ms 才销毁。限定 Dev，先复现脱离和非空历史未命中。
- 2026-12-19 旧代码 `cargo test --locked --offline -p oriel-ui --lib -- bug053_detached bug053_nonempty_history --test-threads=1` 两项失败（101），分别为 window_changed、input_changed。修后沿用第五轮六组筛选，86 通过、4 桌面忽略，较上轮仅新增 3 个通过用例。fmt、严格 Clippy、首次 diff 检查通过。见 work/s2-1219/053-detach-{red,green,fmt,clippy,diff}.log。
- 2026-12-19 22:08 优化 Dev 22:07:33 完成，x64 5 分 08 秒、x86 0.70 秒。主程序与 deps 一致，8 个 PE 无临时标记，184 份配套与来源一致。见 work/s2-1219/053-detach-{dev,verify}.log。BUG-053 待验收，交还父会话。
- 2026-12-19 Codex Work 认领 BUG-054，关联 BUG-046、BUG-053。原有增强接管只在导航前请求激活，内部入口也复用 Folder。仅离线测试与 Debug Dev，父会话负责桌面实测。
- 2026-12-19 BUG-054 旧逻辑提取后，离线 bug054_ 1 通过、2 失败（101）。拒绝激活未调序、两项均失败仍继续，见 work/s2-1219/054-front-red.log。
- 2026-12-19 BUG-054 首轮离线 93 通过、4 桌面忽略。继续核对绘制时窗口顺序，不在绘制后重试激活。
- 2026-12-19 BUG-054 补充绘制时只读复核后仍为 93 通过、4 桌面忽略，22:28:24 Debug Dev 已复制核对并交还父测。
- 2026-12-19 Codex Work 续接 BUG-054。父测 22:28:24 仅 4/9 成功，背景窗在普通前移后仍被挡。仅离线复现和 Debug Dev，父会话独占桌面。
- 2026-12-19 BUG-054 第二轮旧行为定向 bug054_ 4 通过、3 失败（101）。普通前移成功但仍被挡、未复核实际结果、首帧未到位即放弃。见 work/s2-1219/054-z-red.log。
- 2026-12-19 BUG-054 第二轮首次定向 96 通过，补充撤销失败重试和真实回执通道后 97 通过，均忽略 4 个桌面用例。fmt 与 diff 检查通过，旧 Debug Dev 在 work/s2-1219/054-z-before-222824.exe，fc.exe /b 一致。
- 2026-12-19 BUG-054 第二轮严格 Clippy、Debug Dev 构建通过。22:39:21 版复制比对一致。work/s2-1219/054-z-{before,after}.txt 对比无增减，未暂存 81、未跟踪 12、暂存 0。未启动、未提交或推送，交回父测。
- 2026-12-19 Codex Work 续接 BUG-054 第三轮。父测第二版普通 IPC 3/3，增强接管拒绝激活后 4 次在原窗销毁时回退。先模拟绘制成功后原前台重排，旧行为 11 通过、1 失败（101）。首编窗格 ID 读取位置错误已改，第二轮同筛选 98 通过、4 桌面忽略。见 work/s2-1219/054-quit-{red,green,retest}.log。fmt、差异检查通过，已保留两份上一版 Dev 主程序。
- 2026-12-19 BUG-054 第三轮 22:49:56 调试版复制并交还父测。补充原已在前、受保护、取消仍清理及激活成功不带补前移信息的测试。100 通过、4 桌面忽略，严格 Clippy、fmt 和差异检查通过。启动离线优化 Dev 构建。
- 2026-12-19 BUG-054 第三轮优化 Dev 22:54:58，x64 编译 4 分 34 秒，x86 0.50 秒，配套 184 项及 8 个 PE 已核对。登记待验收，保持原有工作，未启动应用、操作桌面、暂存、提交或推送。
- 2026-12-19 Codex Work 续接 BUG-054 第四轮。父测 22:49:56 两次原前台均为待销毁的 Shell，原判断离线 bug054_ 14 通过、3 失败（101）。见 work/s2-1219/054-shell-red.log。已保存两份上一版 Dev 主程序。
- 2026-12-19 BUG-054 第四轮 23:00:31 调试 Dev 已通知父测。103 通过、4 桌面忽略，格式、严格 Clippy、差异检查及调试副本核对通过。启动离线优化 Dev 构建。
- 2026-12-19 BUG-054 第四轮优化 Dev 23:05:22 构建及副本核对通过。登记待验收，真实桌面由父测。未启动应用、操作桌面、暂存、提交或推送。
- 2026-12-19 BUG-054 第五轮沿用第二轮离线命令和第三轮绝对目标目录。红测 18 通过、1 失败（101），修后定向 105 通过、4 桌面忽略。fmt、严格 Clippy、差异检查、debug 构建及 fc.exe /b 通过。日志 `../work/s2-1219/054-current-*.log`。23:15:00 调试 Dev 已交父测，未启动应用、操作桌面或构建优化版。
- 2026-12-19 BUG-054 第六轮沿用第二轮离线命令和第三轮绝对目标目录。修后 107 通过，补测试后 108 通过，均忽略 4 项桌面用例。fmt、严格 Clippy、差异检查、debug 构建及 fc.exe /b 通过。日志 `../work/s2-1219/054-refresh-*.log`。23:22:39 调试 Dev 已交父测。未操作桌面，未构建优化版。
- 2026-12-19 BUG-054 第七轮沿用第二轮离线命令和第三轮绝对目标目录。新增 4 项，112 通过、4 桌面忽略。fmt、严格 Clippy、差异检查、debug 构建及副本比对通过。原三个实现文件 14 处诊断均保留，二进制核对 10 个关键标记。日志 `../work/s2-1219/054-fresh-*.log`。未操作桌面，未构建优化版。
- 2026-12-19 Codex Work 第八轮。父测 23:29:47 版 6/6 通过。将原候选窗输入判断原样提取后跑 bug054_，26 通过、1 失败（101），确认移动历史已通过，候选窗仍被旧 tick 拒绝。见 `../work/s2-1219/054-cleanup-red.log`。
- 2026-12-19 Codex Work 第八轮清理跟踪并修复误拒。沿用第二轮离线命令及第三轮绝对目标目录，113 通过、4 桌面忽略，fmt、严格 Clippy 和 git diff --check 退出 0。启动指定优化 Dev 脚本，不复制调试版。
- 2026-12-19 Codex Work 第八轮 23:40:01 优化 Dev 构建退出 0。8 个 PE 架构、184 份配套、主程序副本和临时标记检查通过。已通知父测。BUG-054 待验收（未提交）。

- 2026-12-20 Codex 发布 [v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)，核对 GitHub Latest、标签、附件和正文后已回填原登记表。未覆盖已安装的正式版。详细验证见项目 work/releases/release-2.0.2/scope.md。
