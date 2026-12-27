# OrielFolder v2 测试总结（M0–M10 与 2.0.0 / 2.0.1）

> 2026-12-18 M1–M10 收尾整理时汇总。各里程碑的原始记录在 `.trellis/tasks/archive/` 下对应任务的
> `prd.md`、`handoff.md`、`m*-notes.md`、`m*-checklist.md`；规划原文在 `docs/development-plan.md` §1.2、§3、§4
> （`docs/` 是指向主 checkout 的 junction，git 忽略，只读）。测试规则和性能预算以
> [标准文件夹](./standards/index.md) 为准，本文只记录结果、方法和去向。

## 1. 测试分层

| 层 | 测什么 | 怎么跑 | 什么时候跑 |
|---|---|---|---|
| 单元测试 | 不依赖窗口的纯逻辑：排序、路径解析、搜索语法、冲突命名、布局 / 命中 / 焦点、设置读写与迁移、命令行 | `cargo test`（模块内 `#[cfg(test)]` 与 `crates/*/tests`） | 每次改动 |
| 集成测试 | 文件操作、监视器、压缩包、单实例、更新、安装器路径；可以启动真实的 Dev exe（`CARGO_BIN_EXE_OrielFolderDev`） | `cargo test`（集成测试目录） | 每次改动（M4 起） |
| 界面自动化 | 通过 Dev 专用的 `--test-hook "ops=…"` 和 UIA 树驱动真实窗口 | `cargo test -p oriel-app` 等 | M5 起逐步增加，M9 起有 UIA |
| 性能回归 | 冷启动、导航、滚动、缩略图、右键菜单、搜索、退出 | `tools/perf/*.ps1`，按配对方法与上一版对比 | 每个里程碑最后一步；有性能影响的改动后 |
| 手动验收 | 用户能看到、摸到的行为 | 用户按清单手测并记录 | **每个里程碑结束必做** |
| 功能验收 | 对照 `docs/spec/90-checklist.md`（701 项）逐项打勾 | 手动 + 自动 | 每个里程碑结束；M10.6 全部打勾 |

规模：M8 验收 1,254 个测试通过；M9.17 1,704 通过 / 19 忽略；M9.18 1,717 通过；M10.7 **1,859 通过 / 17 忽略 / 0 失败**
（120 个结果段，单遍约 6–8 分钟，`CARGO_BUILD_JOBS=6`）。2.0.1 发布时完整检查单遍约 14 分钟。

## 2. 工具

### 2.1 完整检查 `tools/check.ps1`

依次运行，任何一步失败即停（Windows PowerShell 5.1，每步检查 `$LASTEXITCODE`）：

1. `cargo fmt --all --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`
4. `cargo check -p oriel-app --features release`（编译正式身份，不出 exe）
5. `cargo check --locked --offline -p oriel-thumbhost -p oriel-pdfhost -p oriel-officehost --features release`
6. `cargo test --locked --offline -p oriel-core --features release --lib`

成功时输出 `All workspace checks passed.`。注意 `cargo test --workspace` 没有加 `--no-fail-fast`，一个测试失败会让后面的
测试二进制全部跳过，见第 6 节。

### 2.2 构建与运行

- `tools/build-dev.ps1`：检查 MSVC，`cargo build --release --locked -p oriel-app`，输出 Dev exe 路径和大小
  （`build\oriel-target\release\OrielFolderDev.exe`）。
- `tools/run-dev.ps1 <参数>`：转发参数并返回 exe 的退出码。
- Dev exe 自带计时：`--out <file.jsonl>`、`--exit-after-first-frame`、`--exit-after-ms N`、`--test-hook "ops=…"`、
  `--scroll-bench`、`--hold-bench <folder>`、`--thumb-bench-ui`（正式身份会拒绝这些开关）。

### 2.3 性能脚本 `tools/perf/`

| 脚本 | 测什么 |
|---|---|
| `startup.ps1` | 冷启动：等到列表 / 错误页出现且 GPU 首帧画出（或报告软件回退），5 s 上限，正常关闭；用隔离的 `build/m1-localappdata` |
| `nav.ps1` | 导航：`build/fs-bench/5000`、`25000` 两个夹具的冷 / 暖导航帧 |
| `fs-bench.ps1` | 生成并测量 `build/fs-bench` 夹具（`oriel-fs` 的 `fs-bench` 示例） |
| `scroll.ps1` | 各视图滚动每帧 CPU p99；可加 `--test-hook expand_all` 测内联树 |
| `hold.ps1` | 按住 ↓ 穿过大文件夹时的每帧耗时与加载行为 |
| `context-menu.ps1` | 应用右键菜单（按键抬起 → 菜单可见）与 Shell 菜单冷 / 热；不执行任何菜单项，夹具在 `build/perf` |
| `thumb-bench.ps1` | 可见缩略图批量解码（无界面），`-Profile` 输出每项分阶段耗时；夹具 `build/thumb-bench/photos-1080p`、`photos-12mp` |
| `thumbs-visible.ps1` | 真实界面下的可见缩略图冷 / 热（冷 = 空内存缓存 + 空 ThumbCacheV2；不清系统文件缓存） |

### 2.4 生成器与辅助工具

- `cargo run -p oriel-fs --example gen_search_tree -- <out> <n> [--sample]`：搜索测试树（只允许 `D:\project\Orielfolder\oriel-tests\fixtures\` 或 `D:\project\Orielfolder\oriel-tests\runs\`）。
- `cargo run -p oriel-archive --example gen_test_zips`：压缩包夹具，输出到 `D:\project\Orielfolder\oriel-tests\fixtures\m8-zip`（编码 936 / 949 / 混合、加密、ZIP64、损坏、嵌套、7z）。
- `cargo run -p oriel-shell --example fileops-smoke`：文件操作冒烟（只清理 `D:\project\Orielfolder\oriel-tests\runs\cargo\m4-tests` 下本次创建的目录）。
- `cargo run --release -p oriel-search --example bench`；所有者基准 `cargo test --release -p oriel-ui --lib bench --offline -- --ignored --nocapture --test-threads=1`
  （`build/m74/bench-100k`）。
- 拖动采样：`D:\project\Orielfolder\oriel-tests\tools\drag-sampler\drag-sampler.ps1` + `rate.py`（回归基线第 3 项）。
- 测试照片：`D:\project\Orielfolder\oriel-tests\tools\photos\make-photos.ps1`、`make-orient.ps1`；截图只用 `PrintWindow`：`D:\project\Orielfolder\oriel-tests\tools\capture\capture.ps1`。
- 配对性能脚本（M10.7 / M10.5 用过的 `build-both.ps1`、`run-perf.ps1`、`aggregate.ps1`、`vhd-cold.ps1`、`cross-gpu.ps1` 等）：
  `D:\project\Orielfolder\oriel-tests\tools\paired-perf\`（2026-12-23 起输出默认写到 `oriel-tests\runs\paired-perf\`，基线源码要先放到其中的 `base-src\`）。
- 发布冒烟脚本：`D:\project\Orielfolder\oriel-tests\tools\release-smoke\`；界面截图脚本：`D:\project\Orielfolder\oriel-tests\tools\screenshots\`。
- 用户手测文件夹：`D:\project\Orielfolder\测试文件夹`（13 个分类子文件夹，`README.md` 列明内容）。被弄乱后删掉整个文件夹，
  运行 `python -I D:\project\Orielfolder\oriel-tests\tools\test-folder-gen\gen.py` 和 `powershell -ExecutionPolicy Bypass -File D:\project\Orielfolder\oriel-tests\tools\test-folder-gen\gen.ps1`
  重建（`gen.ps1` 必须保持 UTF-8 带 BOM；不用 Office COM）。

## 3. 配对性能测试方法（M3.7 起，M9.17 定型，M10.7 / 2.0.1 沿用）

绝对数字受本机后台负载影响很大（空闲 CPU 常在 26–57%：动态壁纸、浏览器、OneDrive、RazerCortex 等），所以性能结论一律
来自**与基线版本在同一时间、同一台机器上交替运行**的对比，而不是和历史数字比。

1. **准备基线**：`git archive <基线提交>` 解到单独目录（例如 `build/m3x-base/src`；以后放 `D:\project\Orielfolder\oriel-tests\runs\<名称>\base-src`），
   用自己的 target 目录构建，不覆盖 `build\oriel-target`。
2. **对齐设置**：两边的 `tools/perf/startup.ps1` 各用各的 `build/m1-localappdata/OrielFolderDev/settings.json`，
   它会漂移（lastFolder、viewMode），M3.7 因此测出过假的 +4 ms。测之前把当前工作区的 `settings.json` 复制到基线副本里。
3. **夹具共用**：基线副本里的 `nav.ps1` 也要 `build/fs-bench`，用 `New-Item -ItemType Junction` 指向主工作区的
   `build/fs-bench`（Git Bash 的 `mklink` 不行）。
4. **交替运行**：冷启动 6 轮 × 10 次，B / H 交替；其余脚本各 3 轮交替。记录中位数、最大值和 p95 / p99。
5. **记录环境**：后台 CPU、电源 / 电量、提交内存；电量下降或不充电时整机会降频（M10.5 曾从 99% 掉到 15%）。
6. **判读**：两边都超预算 → 不是回归，登记已有问题；只有 H 超 → 回归。240 Hz 屏幕上滚动脚本总会报告 "missed 200 / tiny CPU"，
   这是基准的节拍问题，不是回归。
7. **exe 与导入表**：每次总验收顺带记录主程序和宿主进程大小、静态 / 延迟导入数（杀毒软件按文件大小扫描 exe，
   exe 变大会推高进入 `main` 之前的时间）。

单个测试是否回归：对基线提交和 HEAD **只跑那一个测试**，交替各 6–8 次比较（2.0.1 发布时用这个方法排除了 3 个偶发失败）。

## 4. 各里程碑的测试与验收结果

预算以 [性能预算](./standards/performance-budgets.md) 为准；下表数字为当时的中位数（除非注明）。

| 阶段 | 自动测试 / 检查 | 关键性能数据 | 手动验收 |
|---|---|---|---|
| 原型 rust-fastlist | — | 冷启动 67–80 ms（旧版 2.2–2.9 s）；滚动 240 fps、每帧 CPU p99 1.4 ms；24,611 项排序 102 → 13 ms；可见缩略图冷 94 / 热约 50 ms | — |
| M0 风险验证 | — | 拖动 417 次/秒（资源管理器 244）；退出 3.5–4.5 s → 约 0.1 s | 自绘标题栏、贴靠布局、跨屏缩放、输入法、右键、拖放、剪贴板、设备丢失、退出全部手测通过 |
| M1 骨架 | 测试全过、0 警告 | 首帧 75.4 ms；关闭 → 退出 44.5 ms，退出码 0 | M1.2–M1.4 手测通过（Listary 留待以后） |
| M2 浏览核心 | 测试全过 | 冷启动到列表 85–93 ms；暖导航 p95 5k 7.6 / 25k 4.4 ms；滚动 p99 ≤ 1.5 ms；内存 67–81 MB；退出约 40 ms | 用户手测全部通过 |
| M3 其余视图 | 测试全过 | 各视图滚动 p99 ≤ 2.3 ms；缩略图参考负载冷 56.5 / 热 11.3 ms；冷启动约 80 ms；首帧内存约 30 MB；真实 HEIC 热 28–35 ms，冷 1.6 s 记为跟踪指标 | 清单 03、04 逐项记录（`m3-checklist.md`），手测通过 |
| M4 文件操作 | 测试全过 | 冷启动 85–95 ms；应用右键菜单 9.6 ms；Shell 菜单热 137 ms；2 GB 复制与资源管理器持平、1 万小文件快 8 倍；同卷移动 1 万文件 35 ms（资源管理器 169 ms）；复制 / 删除期间界面线程最长 16 ms | `m4-checklist.md`、`m4.7-notes.md`，手测通过 |
| M5 多窗口与工作区 | 测试全过 | 与 M4 配对：冷启动 129–136 ms（M4 125–130）；退出 69–73 ms；Ctrl+N 49–58 ms；转发启动 53 ms 退出 / 49 ms 后新标签画出；每多一个窗口 +25–29 MB | `m5-checklist.md`、`m5.10-notes.md`，手测通过 |
| M6 预览 | 测试全过 | 与 M5 配对；选中 → 预览 8–30 ms；Quick Look 打开 53–132 ms；PDF 首页 18 ms；Office 首次 2.5–4.3 s、热实例 0.44–0.67 s；正式版后修复把冷启动降到 130–134 ms | `m6-checklist.md`、`m6.10-notes.md`；正式版后 bug 任务 `11-26-m6-post-release-bugs` |
| M7 搜索与组织 | 测试全过 | 与 M6 配对：冷启动 121 ms（修复后差距约 +3 ms）；键盘 217 ms；搜索首批 10 万项 22 ms、约 92 万项 108 ms；按键中位 22–25 ms；索引首建 10 万项 0.37 s；USN 追赶 0.4 ms | `m7-checklist.md`（72 项：68 完成、2 部分、2 延后）、`m7.10-notes.md` |
| M8 压缩包与外部集成 | check 连续 2 遍 79 组 / 1,254 通过 / 0 失败 / 0 警告 | 首屏 130.54 ms；键盘 176.44 ms；首屏工作集 29.76 MB | 用户确认通过；开机首次与严格计时未测，预算问题保留（PR-M8-14 等） |
| M9 设置与外观 | M9.17：check 连续 2 遍 1,704 通过 / 19 忽略；M9.18：1,717 通过 | M9.17 对 M8 配对 6×10：首列表 203.2 → 218.3 ms、键盘 316.6 → 348.7 ms（当日后台 31–39%）；M9.18 修复：首次引导 508–556 → 99–151 ms、设置热激活 83–95 → 1–4 ms、关闭 → 退出 52–194 ms；冷启动对 e32e6a1 首列表仍 +15 ms（约 +9 ms 在 `main` 之前） | `m9-checklist.md`、`m9.17-manual-checks.md`、`m9.18-manual-checks.md`；用户 2026-12-14 手测全部通过 |
| M10 打包与发布准备 | M10.7：check 连续 2 遍 1,859 通过 / 17 忽略 / 0 失败；到全绿前修了 10 个测试侧问题，产品代码未动 | 对 M9 基线 7fd5d1b 配对：首列表 130.1 → 126.8 ms；键盘 181.6 → 175.2 ms；工作集 29.4 → 29.9 MiB；关闭 → 退出 46.1 → 43.0 ms；5k / 25k 导航、滚动、1080p 缩略图、右键菜单、搜索达标；12 MP 冷缩略图两边都超（PR-M10-2） | `m10-checklist.md`（90 号清单 701 项）、M10.3 / M10.7 手测清单；06-008 当场修复，06-052、10-026 推迟 |
| 2.0.0 发布 | 发布前完整检查 | — | 未在本机实装冒烟（见第 8 节）；§9 干净环境验证未做 |
| 2.0.1 发布 | 完整检查有 3 个偶发失败，用单测 A/B（基线 4951985 对 HEAD）确认都不是回归 | — | 正式版载荷隔离冒烟 + Dev 身份安装包冒烟 |

### M10.5 补测（只有一台机器）

本机：ASUS TUF F16 FX607JV，Intel UHD + RTX 4060 混合显卡，i7-13650HX（6P+8E），32 GB，两块 NVMe，Win11 专业版 26300。
"第二台机器"按用户决定用同机 4 个小核（LP12–15）近似。

| 指标（预算） | 本机全核 | 近似第二台（4 小核） |
|---|---|---|
| 冷启动到列表（≤ 200） | 179.6 ✅ | 226.0 ❌ |
| 键盘就绪（≤ 250） | 261.5 ❌ | 316.1 ❌ |
| 关闭到退出（≤ 200）中位 / 最大 | 68.5 / 99.9 ✅ | 70.7 / 196.3 ✅ |
| 工作集（≤ 150 MB） | 29.8 ✅ | 29.6 ✅ |
| 5k 暖导航 p95（≤ 16） | 17.0 ❌ | 34.8 ❌ |
| 25k 暖导航 p95（≤ 80） | 22.1 ✅ | 24.3 ✅ |
| 滚动 p99（≤ 4） | 3.88 ✅ | 4.91 ❌ |
| 1080p 合成缩略图 冷 / 热 | 139.8 / 27.7 ✅ | 422.7 ❌ / 29.2 ✅ |
| 真实照片（`D:\project\09`）冷 / 热 | 1,258.9 ❌ / 29.9 ✅ | 3,028.7 ❌ / 32.4 ✅ |
| 右键菜单 应用（≤ 50）/ Shell 热（≤ 300） | 40.7–44.8 ✅ / 326.5–359.3 ❌ | 45.2–50.9 / 400.9–466.2 ❌ |
| 10 万项搜索首批（≤ 200）/ 按键中位（≤ 30） | 12.9 / 15.0 ✅ | 20.2 / 20.2 ✅ |

- 跨显卡：外接屏改接集显口，窗口往返 12 次，每次在目标显卡上重建设备，无设备丢失 / 黑屏；切屏时界面卡 0.13–0.87 s（BUG-012）。
- 机械硬盘用 VHD 冷缓存近似：真实照片缩略图冷 / 热 804 / 761 ms，5k / 25k 导航帧 13.8 / 12.9 ms；寻道延迟模拟不了。
- 超预算项都已登记进 `.trellis/bugs.md`（BUG-012 … BUG-017 等）。

## 5. 手测清单在哪里

| 阶段 | 清单 |
|---|---|
| 回归基线（每个里程碑结束都重跑） | [测试规则 → 手动回归基线](./standards/testing-rules.md#手动回归基线) |
| M1 / M2 | 任务 `handoff.md`、`m2.*-notes.md` |
| M3 – M7 | 各任务的 `m3-checklist.md` … `m7-checklist.md` 与最后一步的 notes（`m4.7`、`m5.10`、`m6.10`、`m7.10`） |
| M8 | `m8.11-notes.md`、`m8-checklist.md`（原 `D:\codex\m8-acc`，已在 `D:\project\Orielfolder\work\archive\M8-evidence.zip`） |
| M9 | `m9-checklist.md`、`m9.17-manual-checks.md`、`m9.18-manual-checks.md` |
| M10 | `m10-checklist.md`（90 号清单逐项）、`m10-3-manual-checks.md`（安装 / 升级 / 卸载弹窗）、`m10-7-manual-checks.md`（总验收：安装 → 一键更新 → 卸载 + 回归基线） |
| 发布 | `release-process.md` §9 发布后验证、§11 检查表 |

任务目录都在 `.trellis/tasks/archive/2026-11/` 与 `2026-12/` 下。

## 6. 已知不稳定的测试与处理原则

### 6.1 清单

| 测试 | 现象 | 登记 |
|---|---|---|
| `oriel-shell/tests/thumbs.rs::idle_shutdown_under_shared_app_budget` | 桌面负载下 45 ms 关停断言偶发超时 | PR-M7-1 |
| `archive::staging::tests::preview_policy_cache_reuse_and_eviction` | 同进程测试切换全局 ZIP 代码页 | BUG-036 |
| `dropping_an_active_session_never_waits_for_a_completion_reply` | FTP 握手 80 ms 夹具超时 | BUG-037 |
| `appearance::fonts_scale_density_width_icons_and_product_switch_live_in_two_windows` | 关窗后立即读 `settings.json` 得到 NotFound | BUG-038（与 BUG-002 同源） |
| `nav_completion` 两例 | 钩子早于面包屑就绪；多窗格时前台焦点被抢（`WM_EDIT_BLUR`）读出 0 行 | BUG-039 |
| `settings_window::gallery_controls_are_keyboard_driven_and_never_write_settings` | 600 ms tooltip 计时器 5 s 内没触发 | BUG-040 |
| `settings_appearance::custom_accent_drags_save_apply_everywhere_and_reset_keeps_the_last_colour` | 35 s 等不到主题事件 | BUG-041 |
| `onboarding::reduced_motion_is_instant_and_dev_default_fm_is_disabled` | 读不到过渡事件 | BUG-042 |
| `theme::all_themes_and_custom_accent_repaint_open_quick_look_in_order` | 每步 1500 ms 计时器，正常 107 s，上限 115 s，余量只有 8 s，负载下偶发超时 | 2.0.1 发布核实，非回归 |
| `settings_pages::page_commands_flip_the_key_and_refresh_the_settings_window` | 读取状态早于页面重建（已知竞态，测试没轮询） | 2.0.1 发布核实，非回归 |
| 同一测试二进制里并行启动两个 Dev 进程 | 抢 CPU / GPU，计时预算超 | M10.7 用 Mutex / RwLock 串行化 theme、single_instance |

环境问题：`os error 1455`（提交内存顶到上限，后台约 40 GB 时出现）→ 把 `CARGO_BUILD_JOBS` 降到 6。
真实 FTP / FTPS / SFTP 服务器的用例因测试服务器已清理一直 SKIP（BUG-043，重建需下载，先问用户）。

### 6.2 处理原则（用户 2026-12-18 定："碰到偶发失败就只测那一项不要全测"）

1. 完整检查里有一项偶发失败：**只重跑失败的那一项**，再补跑被它中断而跳过的测试二进制（或用 `--no-fail-fast`）；
   不要从头再跑整个 `check.ps1`（单遍约 14 分钟）。
2. 拿不准是不是回归：对上一版（基线提交）和 HEAD **只跑这一个测试**，交替各 6–8 次比较；两边一致就不是回归。
3. 不要在功能步骤里放宽断言或加长超时来"修好"偶发测试；登记进 `.trellis/bugs.md`，单独修。
4. 汇报写清楚：哪一项失败、重跑了什么、A/B 结果。

## 7. 推迟的补测项

| 项目 | 状态 | 原因 / 条件 |
|---|---|---|
| 真实显卡驱动超时（TDR） | **本机永远不做** | 2026-12-16 本机 `dxcap -forcetdr` 后整机挂起、只能强制重启（无蓝屏、无"驱动已恢复"记录、程序未收到设备丢失）。只在别的机器或虚拟机上测，事先说明可能需要强制重启。设备丢失恢复由 Dev 的调试注入（Ctrl+F9）覆盖 |
| 网络共享 | 推迟到正式版后 | M10.5 用户决定 |
| 真实机械硬盘 | 推迟 | 本机没有机械硬盘；VHD 只能近似冷缓存，模拟不了寻道 |
| Windows N / KN | 推迟 | 需要没有媒体功能包的系统；BUG-001 修复只做了模拟缺库验证 |
| 真实低配机器 / 第二台机器 | 推迟 | M10.5 用同机 4 小核近似，多项超预算（BUG-014）；内存、硬盘、显卡仍是本机的 |
| WSL（90 号清单 10-026） | 推迟 | 本机没装 WSL |
| Outlook 虚拟文件粘贴（06-052） | 推迟 | M10.7 不能运行（BUG-004） |
| 真实 FTP / FTPS / SFTP 服务器 | 推迟 | BUG-043 |
| 默认文件管理器等正式身份项（10-052 / 053 / 054、11-034、14-015） | 在正式版上实机验证 | Dev 版禁止接管系统关联 |

## 8. 冒烟测试为什么不在本机真装正式版

- 本机装着用户日常在用的正式版 OrielFolder，它的 `%LOCALAPPDATA%\OrielFolder` 数据（旧的 `action_log.json`、`ThumbCache\`、
  日志等）是真实数据。规则：**永远不改动用户已装的正式版，也不碰它的数据**。
- 在本机装正式版安装包会覆盖这份安装；卸载默认会清空 `%LOCALAPPDATA%\OrielFolder`；正式版是单实例，测试启动的进程
  会把参数转发进用户正在用的窗口、在用户会话里开标签。
- 因此本机只做两种隔离冒烟（2.0.1 的"方案 A"）：
  1. **正式版载荷冒烟**：直接运行 `build\installer\release\payload\OrielFolder.exe`，`LOCALAPPDATA` / `TEMP` 指向
     `D:\project\Orielfolder\work\releases\release-X.Y.Z\` 下的隔离目录；运行前如果发现正式版进程在跑就中止；前后对比真实数据目录最新文件，确认未被写入。
  2. **Dev 身份安装包冒烟**：用发布提交构建 Dev 身份的 Inno 安装包，装到 `D:\project\Orielfolder\work\releases\release-X.Y.Z\install`，只碰 Dev 的卸载键、
     开始菜单项、App Paths 和测试注册根 `HKCU\Software\OrielFolderDevTest\m10-2\Classes`，程序以 `ORIEL_INSTANCE_SCOPE=m10test` 运行。
- 真正的"全新安装 → 一键更新 → 默认文件管理器 → 卸载"放在干净环境（别的机器或虚拟机）里做，见 `release-process.md` §9、§11。
  2.0.0 与 2.0.1 的干净环境验证尚未做。
- 脚本：`D:\project\Orielfolder\oriel-tests\tools\release-smoke\` 下的 `smoke-release.ps1`、`smoke-devinstaller.ps1`、`winhelp.ps1`、`ab-compare.ps1`（`D:\project\Orielfolder\work\releases\release-2.0.1\` 里有存档副本）。

## 9. 证据存放位置（2026-12-18 整理后）

| 内容 | 位置 |
|---|---|
| 各里程碑 prd / handoff / brief / notes / 清单 | `.trellis/tasks/archive/2026-11/`、`2026-12/` |
| M0–M8 staging 与 docs 备份、M7 / M8 / M9.1–M9.8 证据 | `D:\project\Orielfolder\work\archive\*.zip`（2026-12-08 打包） |
| M10.0–M10.7 的 Codex / agy 任务书与报告、计划、汇总表、手测清单、性能汇总 | `D:\project\Orielfolder\work\archive\M10-evidence.zip`（本次打包；原目录 `D:\codex\m10-N\` 已删，当时保留了 `m10-3\lad`、`m10-3\tmp`、`m10-4\ui-tests`、`m10-4\test-tmp`、`m10-4\lad`） |
| M8–M9 写在 `build\` 根目录的 Codex 日志、脚本和笔记 | `D:\project\Orielfolder\work\archive\M8-M9-build-logs.zip`（本次打包） |
| 2.0.0 / 2.0.1 发布存档（安装包、`.sha256`、`update.json`、发布说明、冒烟脚本） | `D:\project\Orielfolder\work\releases\release-2.0.0\`、`D:\project\Orielfolder\work\releases\release-2.0.1\` |
| v1（C# 版）时期的文字证据（任务书、报告、日志、截图） | `D:\project\Orielfolder\work\archive\v1-evidence.zip`（本次打包） |
| 测试工具、以后的测试运行输出与夹具 | `D:\project\Orielfolder\oriel-tests\`（`tools\`、`runs\`、`fixtures\`，见其 `README.md`） |
| 本次收尾的盘点、删除清单与删除日志 | `D:\project\Orielfolder\work\closeout\m1-m10\` |
| 会话交接笔记 | Claude 会话笔记目录（不在仓库） |
