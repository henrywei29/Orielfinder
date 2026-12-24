# 性能预算（唯一权威表）

> 2026-12-18 统一。来源：用户 2026-11-11 采纳的 `docs/development-plan.md` §4.2，2026-12-04 调整冷启动；之后各里程碑
> 由用户定下的预算一并收在这里。`docs/` 只读、不受 git 管理，**与 docs 不一致时以本文件为准**。
> 以前写在 `project/rewrite-target-architecture.md`、`rust/logging-and-perf.md`、`rust/testing-and-verification.md`
> 里的 ≤ 150 ms 冷启动预算已作废。没达到预算的里程碑不算验收通过；超预算项登记进 `.trellis/bugs.md`。

## 主要指标

| 指标 | 预算 | 怎么测（Dev `--out` 事件 / 脚本） | 从哪个阶段开始 |
|---|---|---|---|
| 冷启动到看到文件列表 | **日常 ≤ 200 ms**（中位数）；**开机后第一次 ≤ 1 s** | `first_frame.t_ms` / 首列表帧；`tools/perf/startup.ps1`；配对时 6 轮 × 10 次交替 | M1（空窗口）、M2（有列表） |
| 窗口可以接收键盘 | ≤ 250 ms | 激活事件（M1.2）；`startup.ps1` | M1 |
| 关闭到进程退出 | ≤ 200 ms，退出码 0 | `process_exit − close_requested` + 退出码 | M1 |
| 窗口拖动 | 每次移动不做额外工作；移动次数不低于同一会话中的资源管理器 | 拖动采样 `D:\project\Orielfolder\oriel-tests\tools\drag-sampler\` | M1 |
| 打开 5,000 项文件夹 | ≤ 16 ms（暖导航帧 p95） | `tools/perf/nav.ps1`（`build/fs-bench/5000`） | M2 |
| 打开 25,000 项文件夹 | ≤ 80 ms | 同上（`build/fs-bench/25000`） | M2 |
| 滚动每帧 CPU | p99 ≤ 4 ms，常规滚动不掉帧 | `tools/perf/scroll.ps1`；240 Hz 屏上 "missed 200" 是基准节拍问题，不算 | M2、M3 |
| 可见缩略图全部显示（1080p，图块 96） | 冷 ≤ 150 ms；内存热 / 磁盘热 ≤ 60 ms | `tools/perf/thumbs-visible.ps1`、`thumb-bench.ps1` | M3 |
| 内存（工作集，未加载缩略图） | ≤ 150 MB | 首帧工作集 | M2 |
| 右键菜单 | 弹出期间界面不卡；应用菜单 ≤ 50 ms；Shell 菜单热启动 ≤ 300 ms | `tools/perf/context-menu.ps1` | M4 |
| 搜索首批结果 | ≤ 200 ms | `search_first_batch.ms` | M7 |
| 搜索时每次按键到结果更新 | 中位数 ≤ 30 ms | `search_keystroke.total_ms` | M7 |

## 后加的预算（各里程碑由用户定）

| 指标 | 预算 | 定于 |
|---|---|---|
| Ctrl+N 新窗口 / `--new-window` | ≤ 150 ms | M5 |
| 单实例转发：第二个进程退出 / 新标签画出 | ≤ 100 ms / ≤ 200 ms | M5 |
| 当前文件夹查询回复（原「Listary 回复」；Listary 已移除，IMP-010，2.0.3） | 尾部 ≤ 1 ms | M8（PR-M8-15） |
| 设置窗口热激活（已打开过再打开） | ≤ 50 ms | M9（PR-M9-29） |
| 设置窗口切换页面 / 回访页面 | ≤ 16 ms | M9（PR-M9-12、PR-M9-29） |
| 多窗口切换主题 / 语言 | ≤ 100 ms / ≤ 150 ms | M9（PR-M9-35） |
| 首次引导窗口打开 | ≤ 300 ms | M9（PR-M9-28） |
| 侧栏折叠 / 展开动画、磁盘使用扫描时的界面 | 每帧 ≤ 16 ms | 正式版后功能（规划已写） |

## 判读规则

- 一律用**配对方法**（与基线同一时间、同一台机器交替运行）下结论，见 [测试规则 → 配对性能](./testing-rules.md#配对性能测试)。
- 两边都超预算 → 不是回归，登记 / 沿用已有问题；只有新版本超 → 回归。
- 增加依赖、crate feature、大模块，或者改动启动 / 退出 / 每帧路径时，**必须重测冷启动**（配对、交替），并分开看
  `main_entered`（进入 `main` 之前的加载时间）和 `main → 首列表帧`。
- 不为首帧路径以外的功能新增静态 DLL 导入（放进 `crates/oriel-app/build.rs` 的 `/DELAYLOAD:` 或首次使用时加载）；
  发布配置保持 `opt-level = "s"`。详见 `rust/logging-and-perf.md` → Startup rule。
