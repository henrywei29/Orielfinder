# M9 硬规则 —— 每一份 `m9.N-brief.md` 的一部分（有约束力，动手前先读）

这些规则来自用户（经重写主区转达，2026-12-05）和 M1–M8 的经验，**适用于 M9 的每一步，不管谁来做**（GPT 在用户自己的
Codex 里，或 Claude 子会话）。简报和本文件冲突时以本文件为准；用户最新的话和两者都冲突时以用户为准，并在 notes 里写明。

## 一、沿用的硬规则（原样）

- **汇报**：给用户的汇报一律中文；提交说明中文，结尾 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`
  （GPT 提交时按用户给它的规则）。
- **提交**：没有用户明确批准不提交、不推送；"同意用 Codex / 同意这一步的做法"不等于批准提交。只暂存本步骤的文件，
  按路径逐个加（`git add -- <path>`，不用 `git add -A` / `.`）。
- **只做 Dev**：除非用户说"放进正式版本"或"输出exe"，不产出正式版或安装包，不碰签名、凭据、`dist/`、`main` 分支、
  已安装的正式版。只用 `tools/build-dev.ps1`（不带参数）。`cargo check -p oriel-app --features release` 只是编译检查。
- **旧版**：永远不运行 `legacy/v1/start-dev.ps1`；`legacy/` 只读（要用旧版的数据或资源，复制出来再用：资源复制进
  本仓库的 `assets/…` 并附许可证，解析用的中间文件放 `D:\codex\m9-*`）。
- **测试文件**只放 `D:\codex\m9-*` 或工作区的 `build\`；不清空真实回收站；`D:\project\09` 和
  `D:\project\Orielfolder\测试文件夹` 只读；不读写、不清理 `%LOCALAPPDATA%\OrielFolderDev` 里旧版的
  `action_log.json`、`ThumbCache\`、`Logs\Span_Debug_*`，也不动用户自己的 Dev 设置。
- **界面操作**：不移动用户鼠标、不发真实输入；用 Dev 钩子（`--test-hook "ops=…"`）或投递消息驱动；截图只用
  `PrintWindow` 截 Dev 窗口（参照 `D:\codex\fastlist-bench\capture.ps1`）。工具优先级：PowerShell / CLI →
  agent-desktop → 截图。
- **主检出** `D:\project\Orielfolder\Orielfolder` 禁写；`docs/` 是 git 忽略的目录（工作区里的 `docs\` 是指向主检出的
  目录联接），开发规划 / spec 的改动做成 `D:\codex\<名字>-staging\` 下**带哈希校验和备份的安装脚本**，由用户自己运行。
- **测试进程隔离**：每个自动启动的应用进程都设独立的 `LOCALAPPDATA`、私有 `ORIEL_INSTANCE_SCOPE` 和
  `ORIEL_INDEX_ROOTS`（指向一个小临时目录）；测试临时目录名 = pid + 纳秒 + 进程内原子计数器，用 `create_dir`。
- **问题分类**：不影响底层 / 框架的 bug 或预算未达标 → 记为"正式版后 bug"（`PR-M9-n` 候选写进 notes，由谁收尾谁加进
  `prd.md` 的表），不在本里程碑修；已完成功能的优化 → `docs/after-main-checklist.md` 候选（M9.17 统一做 staging）；没做过
  的新功能 → 开发规划"未来方向"或"正式版之后的方向"候选。需要改底层才能做的优化先问用户。
- **测试经济**：一个里程碑内不重复测试；每一步只验证自己改的东西（`tools/check.ps1` 一次全绿、0 警告 + 本步能影响的
  性能项）；所有复测放在最后的总验收 M9.17。例外：加了依赖或大模块的那一步重测冷启动（启动规则）。
- **Trellis**：每一步做完都更新 `task.json`（status / notes / 提交后 commit）、`handoff.md`（Current State + 追加一行
  Checkpoint Log）、`python ./.trellis/scripts/add_session.py … --no-commit` 记录。
- **Codex 规则（只在 Claude 会话派单给 Codex 时适用）**：`CODEX_HOME=%USERPROFILE%\.codex-agents`，派单前
  `Switch-CodexAccount.ps1 use work`，遇到 usage limit 换 personal（只在没有其他 Codex 任务时加 `-RestartBrokers`），
  两个都用完由 Claude 自己写；模型 `gpt-6.1-sol`，推理强度用配置里的 max（codex-companion 不接受 `--effort max`，
  所以不传 `--effort`），不用 fast；永远不碰用户自己的 `~/.codex`；命令行用 `codex.cmd`。
  **GPT 自己就在用户的 Codex 里运行**：直接写代码；不要改任何 Codex 配置、账号、沙箱、`~/.codex` 或
  `~/.codex-agents`；`Switch-CodexAccount.ps1` 与你无关。

## 二、工作区与 Git

- **单一写入者**：同一时间只有一个会话在 `D:\project\Orielfolder\oriel-v2` 里写。开工前看 `git status`、
  `handoff.md` 最后一行 Checkpoint Log；有别人的未提交改动或有别的会话在写 → 停下问用户。
- **不属于 M9 的未提交文件，永远不要暂存、不要改、不要还原**：`crates/oriel-shell/tests/thumbs.rs`（只有换行符差异）；
  M8 的 Trellis 文件（`.trellis/tasks/12-03-m8-archives-integrations/` 下的未跟踪文件、`.trellis/workspace/developer/
  journal-2.md`、`index.md` / `journal-1.md` 的修改）—— 用户会单独处理。`add_session.py` 会写 `journal-*.md` 和
  `index.md`：照常运行（它只追加），但提交时**只按路径暂存本步骤的文件**，日志文件是否一起提交问用户。
- 不 stash、不 reset、不 checkout 别的分支、不 clean。每步用自己的 target 目录 `CARGO_TARGET_DIR=build\m9N-target`，
  步骤结束删掉（只留人工检查需要的，写明是哪个）。自己生成的大测试数据也删掉。
- **写入探针**：开工第一件事，在工作区里建一个小文件再删掉；沙箱拒绝（os error 5 / access denied）→ 停下问用户，
  **不要自己改沙箱、权限或配置**。需要在沙箱外运行的命令（启动 Dev 窗口做冒烟、截图、性能测量、枚举桌面窗口）按正常
  审批流程申请，不要自己关闭沙箱。

## 三、M9 新增规则

### 系统设置一律不由脚本改

- **永远不用脚本 / 代码改 Windows 的设置**：深浅色、强调色、高对比度、显示语言 / 区域、"显示动画"、讲述人、DPI、
  字体安装、默认程序。需要验证"系统改了以后应用跟着变"时，用 Dev 钩子**模拟**系统通知（M9.3 起：
  `sys:dark:<0|1>`、`sys:accent:<#RRGGBB>`、`sys:hc:<0|1>`、`sys:anim:<0|1>`），真实切换写进给用户的人工检查清单。
- **讲述人**不由自动化启动（它会出声、是系统级的）；自动化只用 UI Automation 客户端（`IUIAutomation`）读 Dev 窗口的树。
- **开机自启开关**（M9.7）：测试只用 M5 的测试注册表根 / 钩子；不在真实 `HKCU\…\Run` 里留下条目（测完核对没有残留）。
- **默认文件管理器**：Dev 永远禁用（spec 14、M8.10）：不写 `HKCU\Software\Classes\{Folder,Directory,Drive}\shell\open`，
  不 `regedit`、不 `runas`、不写 HKLM、不重启资源管理器；`.reg` 导出面板在 Dev 里禁用。

### 设置、文案、颜色的统一入口（从对应步骤起强制）

- **设置键**（M9.1 起）：每个新键都写进 M9.1 的设置表（类型、默认值、范围、规范化、生效时机、是否进备份白名单、旧版
  别名）；不在模块里随手读写字符串键。已有的 v2 键名不改（用户现有的 `settings.json` 必须照常可用）。
- **文案**（M9.2 起）：每个新的用户可见字符串都进文案目录（键 + 10 种语言；M9.16 之前至少 en + zh-Hans，其他语言
  可暂时回退英文，但必须在完整性报告里列出）。不再新增 `zh: bool` 分支。
- **颜色**（M9.3 起）：绘制代码里不写颜色字面量，只用调色板令牌；M9.3 加一个源码扫描测试守住这一条（白名单只放
  `theme` 模块和非颜色的十六进制常量）。
- **动画**（M9.13 起）：装饰性动画都走同一个动画时钟，受"动画"设置和 Windows"显示动画"控制；没有动画在跑时不能有
  定时器 / 重绘。

### 性能与启动

- 首帧之前不加任何新工作（prd §Budgets 第一行列出的除外）：不建 UIA、不读字体文件、不扫字体、不加载图标包、不打开
  引导页。新的系统 DLL 一律 **delay-load**（在 `crates/oriel-app/build.rs` 加 `/DELAYLOAD:`）并用 `dumpbin /imports`
  核对静态导入表不变（M8 结束时 27 个）。
- **UI Automation**：只有 `UiaClientsAreListening()` 为真时才发事件；提供程序方法不做 I/O、不阻塞；只在界面线程上访问
  窗口状态（提供程序用 `ProviderOptions_UseComThreading`，界面线程是 STA）；窗口销毁时
  `UiaReturnRawElementProvider(hwnd, 0, 0, None)` 并断开提供程序；退出不等 UIA 客户端。
- 主题、语言、字体切换：只在界面线程上换一份不可变的数据（`Arc` + 代号），绘制时按代号重建 D2D 画刷 / 文字格式缓存；
  不允许每帧分配。

### 新依赖与资源

- **不加第三方 crate**，除非先问用户（M9 预计不需要：UIA、DirectWrite 字体集、DWM、uxtheme 都在 `windows =0.58.0` 的
  feature 里；加 `windows` 的 feature 不算新依赖，但要测冷启动和导入表）。
- 从旧版复制的字体、图标字体、产品图标：放进 `assets/`（按 M9.5 简报的目录），附原许可证文本和 `SHA256SUMS`，
  `tools/build-dev.ps1` 校验哈希后复制到 exe 旁边；许可证名称记进 notes（M10 的第三方声明要用）。
- 翻译不调用任何在线翻译服务或外部网络。

### 汇报与人工检查

- 每步结束：`m9.N-notes.md`（结果：命令 / 退出码 / 数字；偏差；自选决定；`PR-M9-n` 候选；after-main / 未来方向候选；
  给 M9.17 的 spec 后续事项；本步改动的文件清单）+ `D:\codex\m9-manualN\demo.cmd`（Dev 构建、独立的 scope / 数据 /
  索引根、需要的样例）+ 中文的人工检查步骤（做什么、应该看到什么）。notes 可以写英文，给用户的清单写中文。
- 只报告真正跑过的东西（命令、退出码、数字）；没跑的写"没跑"和原因；人工项写"等用户检查"。
