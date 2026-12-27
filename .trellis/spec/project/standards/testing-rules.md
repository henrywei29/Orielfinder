# 测试规则（v2 / Rust）

> 2026-12-18 统一。合并了原来散在 `rust/testing-and-verification.md`、`docs/development-plan.md` §1.3 / §4.4、
> m8 / m9 规则文件和 Claude 记忆里的测试规则。Claude Code、Codex、agy 都按这份做。
> 预算数字见 [性能预算](./performance-budgets.md)；各里程碑的 Dev 测试钩子（`--test-hook` 动词表、`ORIEL_DEV_*`
> 开关）属于代码文档，留在 [`rust/testing-and-verification.md`](../../rust/testing-and-verification.md)。
> 测试做了什么、结果如何，见 [测试总结](../testing-summary.md)。

## 完整检查：`tools/check.ps1`

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\check.ps1
```

按顺序跑 6 步，遇到第一个失败就停（Windows PowerShell 5.1，每步检查 `$LASTEXITCODE`），全部通过时打印
`All workspace checks passed.`：

1. `cargo fmt --all --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`（**没有** `--no-fail-fast`：一个测试二进制失败，后面的二进制都不跑）
4. `cargo check -p oriel-app --features release`（只编译正式身份，不出 exe）
5. 三个宿主（`oriel-thumbhost`、`oriel-pdfhost`、`oriel-officehost`）的 `--features release` 检查，`--locked --offline`
6. `cargo test -p oriel-core --features release --lib`

- 0 警告：rustc 和 clippy 都不留警告。不随手加 `#[allow(...)]`；确实是误报时，只加在最小的条目上并写明原因。
- 一次完整检查约 14 分钟，放后台跑。
- Dev exe：`tools\build-dev.ps1` 构建，`tools\run-dev.ps1 <参数>` 运行。

## 测哪些：只测这次改动相关的

- **每一步 / 每一轮修复只测它改动的东西。** 例：调滚动顺滑度只跑滚动相关的测试和手测，不把设置页再查一遍。
  每轮用针对性的 `cargo test` + clippy 即可，不必每轮跑 `check.ps1`。
- **同一个里程碑里，已经测过的不重测。** 子步骤和主区都不重复上一步的检查；主区按子会话的报告验收，
  只有证据缺失或自相矛盾时才自己复查。
- 全部复测（`check.ps1`、所有性能指标的配对测试、手动回归基线、验收清单）**只在里程碑最后一步做一次**。
- **例外：冷启动。** 新增依赖、crate feature、大模块，或者改动启动 / 退出 / 每帧路径时，必须当步重测冷启动
  （配对、交替）。
- 报告里写清楚这轮跑了哪些测试、为什么只跑这些。

## 偶发失败：只重跑那一项

完整检查碰到偶发失败（GUI 测试在桌面负载下超时、焦点、刷新竞争等）时：

1. 只单独重跑失败的那个测试；
2. 再把因为第 3 步中止而没跑到的测试二进制补跑完（只跑被跳过的那些，或对它们加 `--no-fail-fast`）；
3. 拿不准是不是回归时，对这一个测试做 A/B：基线提交和当前 HEAD 各跑一次。

**不要**为了"连续两次全绿"重跑整个检查。偶发项记进 [测试总结 → 偶发测试](../testing-summary.md)，不在功能步骤里
顺手放宽它的阈值。

## 测试文件和数据放哪里

- **新写的测试、脚本、样本、截图、日志一律放 `D:\project\Orielfolder\oriel-tests\`**：
  - `runs\<日期或步骤>-<名称>\`：每次运行的输出（jsonl、截图、采样、报告）；
  - `fixtures\`：可以重复使用的测试数据；
  - `tools\`：测试工具（拖动采样、照片 / 方向样本生成、截图、手测文件夹生成、配对性能脚本、发布冒烟脚本）。
- 用户手测用的文件夹是 `D:\project\Orielfolder\测试文件夹`（只读，用 `D:\project\Orielfolder\oriel-tests\tools\test-folder-gen\`
  重建）。
- 不放 C 盘、不放进仓库（测试根在仓库 `oriel-v2` 旁边，不进 git；`D:\project\Orielfolder\.ignore` 让 rg 跳过它）；
  `build\` 只放 cargo 产物和下面的性能工作区。
- **代码里的测试路径（2026-12-18 迁移完成）**：
  - 公用入口 `oriel_core::test_root`（只在非 `release` 构建里编译）：`ROOT`、`runs(<名称>)` →
    `<测试根>\runs\cargo\<名称>`、`TestDir`（`pid + 纳秒 + 原子计数` 命名，Drop 时删除）、`is_test_path()`。
  - 自动化测试数据统一放 `<测试根>\runs\cargo\<旧目录名>`（例如 `m4-tests`、`m87-tmp`、`picker-tests`），
    `ORIEL_TEST_TMP` 只能指向 `<测试根>\runs\` 下的目录。
  - 生成器：`gen_search_tree` 和 `gen_test_zips` 只能输出到 `<测试根>\fixtures\` 或 `<测试根>\runs\` 下（`gen_test_zips` 默认输出 `fixtures\m8-zip`）。
  - 安装包脚本 `tools/build-installer.ps1` 默认的 DataRoot / TempRoot 是 `<测试根>\runs\installer\{lad,tmp}`，`OrielFolder.iss` 的 Dev 白名单同步。
  - Dev 测试钩子（文件操作、拖放、侧栏、架子、分栏、多窗口、远程）的路径白名单用 `is_test_path()`，
    只接受测试根下的子路径。配置备份在解析真实路径前后用 `is_run_path()` 限定在 `runs\` 下。
  - 还留着的：注册表 `HKCU\Software\OrielFolderDevTest\m10-2\Classes`（`OrielFolder.iss` 的 Dev ClassesRoot，没迁）。
- **保留在 `build\` 的性能工作区**（配对性能基准靠仓库相对路径，基线副本里也是同样的路径，所以不迁）：
  `build\m1-localappdata`、`build\m23-localappdata`、`build\fs-bench`、`build\m74\bench-100k`（`#[ignore]` 的
  搜索性能测试）、OfficeHost 输入样本 `build\m6-d4-run\docs`。

- 测试结束要清理自己的临时目录；测试代码新建临时目录用 `pid + 纳秒 + 进程内原子计数` 命名并用 `create_dir`
  （不是 `create_dir_all`），避免同一二进制里的并行测试撞目录。

## 隔离：测试绝不碰用户的真实数据

- 自动启动的 app 进程都要设：隔离的 `LOCALAPPDATA`（或 `AppPaths::from_local_app_data(tmp)`）、私有的
  `ORIEL_INSTANCE_SCOPE`、指向小目录的 `ORIEL_INDEX_ROOTS`（不设会在真实磁盘上建后台索引）。
- 不碰用户已安装的正式版 OrielFolder，也不拿它跑基准（单实例，会在用户的窗口里开标签）。
- 不碰真实的 `%LOCALAPPDATA%\OrielFolder`、`%LOCALAPPDATA%\OrielFolderDev`、`D:\project\Orielfolder\dev-data\scratch\OrielFolderDev`、真实回收站。
- 测试里不弹真实的系统对话框；Quick Access 只通过 app 自己的钩子（`fav:add` / `fav:remove`）改自己建的文件夹；
  Windows Search 只做只读查询。
- **本机不在真机上安装正式版**（用户每天在用，卸载会清数据）。安装相关只做两种隔离冒烟：正式版载荷 + 隔离
  `LOCALAPPDATA`；Dev 身份安装包 + `ORIEL_INSTANCE_SCOPE`。真装验证放到别的机器 / 虚拟机。

## 本机禁区

- **永远不在本机触发显卡 TDR / 重置**（包括 `dxcap -forcetdr` 之类）。设备丢失只用 Dev 的 Ctrl+F9 注入测。
- 不移动用户的鼠标；不用脚本改系统设置。
- 截图只用 `PrintWindow` 截 app 自己的 HWND（`D:\project\Orielfolder\oriel-tests\tools\capture\capture.ps1`），不截屏幕区域。
- 只结束自己启动的进程。

## 配对性能测试

单独看一个数字没有意义（机器负载、显示器刷新率都会让它浮动）。所有性能结论都用配对方法：

1. **准备基线副本**：`git archive <基线提交>` 解到 `build\<步骤>-base\src`（或 `D:\project\Orielfolder\oriel-tests\runs\…`）。
2. **对齐设置**：把当前工作区的 `build\m1-localappdata\OrielFolderDev\settings.json` 复制到基线副本的同一位置
   （`lastFolder`、`viewMode` 不同会造成假的几毫秒差距）。
3. **共享测试数据**：基线副本的 `build\fs-bench` 用 `New-Item -ItemType Junction` 联到主工作区的 `build\fs-bench`。
4. **两边都构建**（`D:\project\Orielfolder\oriel-tests\tools\paired-perf\build-both.ps1`），同一时间段内交替运行：
   冷启动 **6 轮 × 10 次** 交替，其他指标每边至少 5 次，报中位数（加最小 / 最大）。
5. 汇总：`aggregate.ps1`。区分 `main_entered`（进 `main` 之前）和 `main → 首列表帧`。
6. 判读：两边都超 → 不是回归；只有新版超 → 回归。240 Hz 屏上滚动基准的 "missed 200" 是基准节拍问题，不算回归。

- Codex 沙箱里测出的启动 / 文字渲染时间会慢 2–3 倍（拿不到字体缓存服务），**性能一律在正常桌面上复测**。

## 手动回归基线

代理没法可靠地验证这些（M0 时探针报告 Snap Layouts 和 Shift+F10 正常，实际两个都坏了；Codex 沙箱读不到光标；
未经允许不能移动用户鼠标）。每个里程碑最后一步把**受影响的项**列给用户手测，记录结果。

| # | 操作 | 预期 |
|---|---|---|
| 1 | 鼠标在最大化按钮上停 1–2 秒 | 出现 Win11 贴靠布局；关闭按钮悬停变红 |
| 2 | 右键空白标题栏 | 系统菜单（还原 / 最小化 / 关闭） |
| 3 | 拖动窗口 20 秒（拖动采样器） | 每秒移动次数 ≥ 资源管理器，0 卡顿 |
| 4 | 在 150 % 和 200 % 显示器之间拖动 | 清晰、尺寸正确、不闪 |
| 5 | 微软拼音在 F2 重命名 / Ctrl+L 中输入 | 候选窗在输入框旁边；Esc 清掉组字 |
| 6 | 右键文件、Shift+F10、菜单键 | 原生菜单只出现一次，子菜单有图标，命令能用 |
| 7 | 和资源管理器双向拖放、复制粘贴 | 有拖动图像；直接放 = 复制；源文件保留 |
| 8 | 设备丢失（Dev 专用 Ctrl+F9 注入） | 能恢复，不黑屏 |
| 9 | 点关闭 | 窗口立即消失，退出 ≤ 200 ms，退出码 0 |
| 10 | 冷启动 × 5 | 日常 ≤ 200 ms；开机后第一次 ≤ 1 s |

各里程碑后加的手测清单在各自任务目录里（例：`tasks/archive/2026-12/12-14-m10-packaging-release/m10-7-manual-checks.md`）。

## 汇报

- 只报告**实际跑了的**：确切命令、退出码 / 汇总行、测到的数字。"应该能过"、"因为……没跑"、"等用户手测"要明说。
- 失败的测试、超出的预算连同输出一起报，不四舍五入掉。
- 代理跑的检查不能代替用户的手动基线，这些项标"等用户"。
