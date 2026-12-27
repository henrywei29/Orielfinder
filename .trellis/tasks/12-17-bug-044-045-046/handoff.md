# Handoff — 12-17-bug-044-045-046

## Current State
- **TASK_ID:** 12-17-bug-044-045-046　**Updated:** 2026-12-17 11:30 (local)
- **Agent:** Antigravity（规划与审查） + Codex Work（代码排查与实施）
- **Task & phase:** 修复 BUG-044 / BUG-045 / BUG-046；BUG-045 已由用户实机验收通过（已修，未提交），BUG-044 / BUG-046 待正式版更新后复测（未提交）
- **Git at handoff:** `rewrite/v2` HEAD `fa3fd1f`；25 个产品/测试/脚本文件已改，暂存区为空，未提交、未推送。

### Completed work
1. **BUG-044**：10 种语言 `Settings_AutostartDescription` 改为 `{0}`，设置页常规页初始化、加载中、6 种加载后状态与普通 tooltip 统一按 `identity::CURRENT.display_name` 格式化，补充 10 语 × Dev/Release 单测。
2. **BUG-045**：修复 Details 列头 `WM_LBUTTONDBLCLK` 丢第二次点击（保留分隔线双击自动列宽与复选框）；增加列头静止按下态反馈；区分 `order_generation` / `text_generation` 使纯排序复用 DirectWrite `CachedRow` 并消除 Git 多余排序；在直接渲染路径 `App::paint()` 补 `ValidateRect(hwnd, None)` 消除冗余 `WM_PAINT` + `Present(1)`（用户已批准）。
3. **BUG-046**：修复 `launch.rs:99` `is_shell_prefix` UTF-8 切片 panic；新增 Explorer 风格 `/select,` / `/e,/select,` / `/e,` 命令行解析；`default_fm.rs` 扩展至 5 项 HKCU 关联（`Folder/Directory/Drive\shell\open`、`Folder\shell\explore`、`CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow`），补齐完整状态校验、所有权保护、合规还原 `.reg` 导出（审查中补修避免遗留空 `open` 键引发 1155 错误）与 `OrielFolder.iss` R2 卸载清理同步。
4. 已更新共享登记表 `.trellis/bugs.md` 变更记录、汇总状态与 3 条修复记忆（含 GitHub Release 草稿）。

### Files modified by this task (25 tracked files + shared docs)
- **BUG-044 (12)**：`crates/oriel-core/locales/{zh-Hans,zh-Hant,en,de,es,fr,ja,ko,pl,pt-BR}.txt`、`crates/oriel-ui/src/window/settings_window/{pages,actions}.rs`
- **BUG-045 (8)**：`crates/oriel-ui/src/pane/{client,model}.rs`、`crates/oriel-ui/src/views/details/{header,rows}.rs`、`crates/oriel-ui/src/window/{render,marquee_tests}.rs`、`crates/oriel-ui/src/window.rs`、`crates/oriel-ui/tests/details_header.rs`
- **BUG-046 (5)**：`crates/oriel-core/src/{cli,launch}.rs`、`crates/oriel-shell/src/{default_fm,default_fm_tests}.rs`、`tools/installer/OrielFolder.iss`
- **共享文档**：`.trellis/bugs.md`、`.trellis/tasks/12-17-bug-044-045-046/*`

### Uncommitted changes & ownership
- This task: 上述 25 个文件 + `.trellis/bugs.md` + `.trellis/tasks/12-17-bug-044-045-046/` + 本次 journal 记录。
- Pre-existing / untouched: `.trellis/spec/project/{index,release-process}.md`、`.trellis/tasks/12-05-m9-settings-appearance/task.json`、`.trellis/tasks/12-16-post-release-bugs/`、`skills-lock.json`、既有 `journal-2.md` / `workspace/developer/index.md` 改动。

### Tests actually executed
- `cargo fmt --check` → exit 0
- `cargo test -p oriel-core --lib` → 82/83 沙箱通过，剩余 1 项 `autostart::tests::isolated_registry_state_and_run_value_round_trip` 在沙箱外 Dev 与 `--features release` 均 1/1 通过
- `cargo test -p oriel-core --test catalogue` → 13 passed, 0 failed
- `cargo test -p oriel-shell --lib default_fm`（沙箱外私有测试根）→ 9 passed, 0 failed
- `cargo test -p oriel-ui --lib` → 663 passed, 0 failed, 2 ignored
- `cargo test -p oriel-ui --test details_header --test details --test browse_interaction --test details_tree --test views` → 40 passed, 0 failed
- `cargo clippy -p oriel-core -p oriel-shell -p oriel-ui --all-targets -- -D warnings` → exit 0（0 warnings）
- `cargo check -p oriel-app --features release` → exit 0（仅未改动的 `updater.rs` 5 条既有 `dead_code` 警告）
- `powershell -ExecutionPolicy Bypass -File tools\build-dev.ps1` → exit 0，产出 `build\oriel-target\release\OrielFolderDev.exe`（11,166,720 bytes）及全部 worker/DLL

### Known risks / platform boundaries
- BUG-046：若微信「在文件夹中显示」在 Windows 11 上直接调用 `explorer.exe /select,...` 或走绕过文件夹关联的 `SHOpenFolderAndSelectItems` COM 服务，普通 HKCU 关联无法拦截；正式版实机验证需等用户决定发布或专门授权正式版测试。
- BUG-045：`ValidateRect` 改动已通过 Win32 单元测试与 Dev 构建，但桌面实机下的排序手感、窗口缩放与遮挡重绘仍需用户手测验收。

### Next step
- 用户用刚构建的 Dev 版（`D:\project\Orielfolder\oriel-v2\build\oriel-target\release\OrielFolderDev.exe`）复测 BUG-044 / BUG-045 / BUG-046 命令行部分；验收确认后再决定是否按路径提交到 `rewrite/v2` 及如何处理 BUG-046 的正式版验证。

### Needs user approval
- Git 提交（暂存前按精确路径拆分，不含无关未提交文件）。
- 如需在正式版上实机验证 BUG-044（正式身份文案）和 BUG-046（真实 HKCU 默认管理器 + 微信），须用户明确下达正式版/输出 exe 授权。

## Checkpoint Log
- 2026-12-17 10:32 [Antigravity] 创建任务 `12-17-bug-044-045-046`，Codex Work 只读排查完成，已写 `prd.md` / `design.md` / `implement.md`，等待用户确认方案后开工。
- 2026-12-17 10:53 [Antigravity + Codex Work] 用户批准全套规划（含 `ValidateRect`）并反馈微信弹资源管理器；启动任务、认领 3 条 Bug，Codex Work 完成第 1 批（BUG-044 + BUG-045）并通过 8 项定向验证与 Diff 审查。
- 2026-12-17 11:15 [Antigravity + Codex Work] Codex Work 完成第 2 批（BUG-046）；Diff 审查发现还原 `.reg` 仅删 `command` 可能残留空 `open` 键（1155 风险），派 Codex Work 完成定点修补。
- 2026-12-17 11:29 [Antigravity] 沙箱外复跑 `default_fm` 9/9、autostart Dev/Release、oriel-ui 663+40、Clippy、release check 及 `build-dev.ps1` Dev 构建全绿；更新 `.trellis/bugs.md` 修复记忆与本交接记录，交付用户验收。
- 2026-12-17 14:15 [Antigravity] 用户确认“045过了”，BUG-045 标记为 `已修（未提交）`；BUG-044 / BUG-046 待正式版更新后复测。
- 2026-12-19 [Codex Work / S2] BUG-046 补充 /select, 未加引号路径及分隔空格处理，启动参数 7 项通过。微信是否绕开关联仍待实测。 详见 12-19-s2-dev/handoff.md 和共享登记表。未提交、未发布。
- 2026-12-19 [Codex Work / S2] BUG-046 第二阶段新增独立接管开关、事件监听、托盘复用及加载选中回执。隔离和模拟检查及桌面复测步骤见 ../12-19-s2-dev/handoff.md。未操作用户窗口、未提交、未发布。
- 2026-12-19 [Codex Work / S2] BUG-046 第三轮根据父会话双入口实测修改 SHOW 先到与预热窗首次显示处理。离线定向 48 通过，真实桌面交父会话。固定探针及独立 Dev 路径见 [当前交接](../12-19-s2-dev/handoff.md)。未提交、未发布。
