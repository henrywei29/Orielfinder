# IMP-002–004
## Current State

- 2026-12-20 发布更新优先于下方历史状态。[v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2) 已按用户要求纳入 BUG-004–011、046 后续、051–054 和 IMP-001–004。发布提交 f4a5a97，双语正文、安装附件及更新清单已核对。发布不代表未实测场景已验收。

2026-12-20 10:06 Codex。最新验证为 53 项定向测试通过，双架构 Dev 组件已补齐。rewrite/v2 HEAD 46f92ee。Dev 已实施，待用户验收，暂存为空，未提交。需求、确认、截图和验证在 ../work/improve-zone/improvements.md 的 IMP-002–004 明细。
- 标签、导航、托盘、会话、云盘和设置涉及 oriel-ui 的 pane/{address,home_view,navigate,special}、workspace/tabs、window.rs、window/{cloud,forwarding,nav_popup,session,settings_window/pages,tab_strip,tabs}，oriel-fs/src/cloud.rs，oriel-core/src/session.rs、十语言 locales、tests/m59a，oriel-app/src/main.rs、tests/nav_completion 和 tests/settings_pages。
- 开工状态 ../work/improve-zone/imp234-before.txt。对比增加 16 个已跟踪源码修改和本任务目录。原有 window.rs、tabs.rs、forwarding.rs、十语言文件和 Trellis 工作日志叠加本次修改，保留原有其他工作。提交前需按块分离。
- 复用 Tab1StartupBehavior，下拉框 0 默认清空、1 保留、2 仍允许显式自定义路径。普通新窗口显示主页。保留时复用或补一个主页，后台延迟加载。关闭到托盘重置当前窗口，冷启动沿用已有会话所有者规则。命名工作区独立。
- 命令与结果（日志均在 ../work/improve-zone/imp234-*.log） cargo test --offline --locked -p oriel-core --test m59a -- startup_respects reopening_starts records_keep 3 通过。cargo test --offline --locked -p oriel-ui --lib -- pane::address:: pane::special:: pane::navigation:: window::tab_strip:: window::tabs:: window::session:: window::cloud:: window::settings_window::pages:: workspace::tabs:: 41 通过。cargo test --locked --offline -p oriel-app --test nav_completion --test settings_pages -- home_back_returns main_close_to_tray history_jump_preserves split_histories_are_owned general_missing_startup_folder general_disabling_tray_restores --test-threads=1 隔离 Dev 窗口测试 6 通过。cargo fmt --all --check，四个涉及包的 lib/bins 和两组集成目标 clippy -D warnings、git diff --check 通过。
- tools/build-dev.ps1 成功，x64 Dev 11476480 字节，链接器原有代理 LNK4104，首次默认工具链未配置 i686，已用项目本地标准库补建 32 位代理。cargo 增量缓存硬链接失败自动复制。优化 Dev 使用 imp234-check.ps1 两轮，两种模式各自冷启动及保存内容通过，PrintWindow 截取测试窗口。实际鼠标、真实云盘、全部图标包和主题未逐项测试。无待续代码，下一步用户复核，未经授权不提交。
## Checkpoint Log
- 12-20 核对需求，用户确认关闭主窗口含托盘，保留时主页在前。
- 00:13 实施三项改进。旧版标签对齐、主页返回、地址栏宽度三项红测及两项启动红测确认。核心 3 项与隔离 Dev 窗口 2 项通过，含托盘两种模式。
- 00:17 两轮冷启动通过，已看普通和模拟悬停截图。共 50 项定向测试通过，改进区原条目已更新。
- 10:03 继续补测。新增 crates/oriel-app/tests/settings_pages.rs 两个用例。首次误假定窗口编号 2，改为按 window_created 定位副窗。cargo test --locked --offline -p oriel-app --test settings_pages -- general_main_window_choice new_window_starts_on_home general_layout_is_live --test-threads=1 三项通过，含设置控件切换、Ctrl+N 新窗与双窗口布局。累计 53 项定向测试，cargo fmt --all --check、settings_pages 严格 Clippy 通过。日志 imp234-settings.log。
- 10:06 pwsh -NoProfile -File ../work/s2-1219/build-dev.ps1 返回 0。PE 主程序及 64 位代理 8664、32 位代理 014c。最终优化版再运行 ../work/improve-zone/imp234-check.ps1，保留模式启动及退出 2 标签，清空模式 1 标签，均显示主页。暂存为空，git diff --check 通过。

- 2026-12-20 Codex 发布 [v2.0.2](https://github.com/henrywei29/Orielfinder/releases/tag/v2.0.2)，核对 GitHub Latest、标签、附件和正文后已回填原登记表。未覆盖已安装的正式版。详细验证见项目 work/releases/release-2.0.2/scope.md。
