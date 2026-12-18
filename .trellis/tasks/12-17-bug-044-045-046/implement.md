# 实施计划 — BUG-044 / BUG-045 / BUG-046

## 前置门禁（进入 Phase 2 前）

- [ ] 用户审阅并批准本规划（特别确认两项决策）：
  1. **BUG-045**：是否批准在 `App::paint()` 直接渲染路径同步 `ValidateRect` 以消除冗余 `WM_PAINT` + `Present(1)`（属呈现/消息循环底层改动）？
  2. **BUG-046**：微信点「在文件夹中显示」当前实际弹出了什么（Windows 资源管理器 / RustyFiles / 无反应）？是否同时把 `explore` 动词纳入默认文件管理器管理（覆盖旧的 RustyFiles `explore` 并同步更新卸载清理）？
- [ ] 执行 `task.py start 12-17-bug-044-045-046`。
- [ ] 在 `.trellis/bugs.md` 中将 BUG-044、BUG-045、BUG-046 标记为 `修复中（Antigravity + Codex Work, 2026-12-17）` 并在「变更记录」顶部留痕。

## 实施步骤（全部代码修改派发 Codex Work `-Sandbox workspace-write`）

### 第 1 批：BUG-044（开机启动说明身份格式化）
1. 修改 `crates/oriel-core/locales/*.txt` 全部 10 个语言文件中的 `Settings_AutostartDescription`，将 `OrielFolder Dev` 替换为 `{0}`。
2. 修改 `crates/oriel-ui/src/window/settings_window/pages.rs` 与 `actions.rs`，通过 `autostart_base_description` 格式化 `CURRENT.display_name`。
3. 更新现有测试并补充 10 语 × Dev/Release 回归测试。
4. 定向验证：
   - `cargo test -p oriel-core catalogue`
   - `cargo test -p oriel-ui --lib settings_window`
   - `cargo check -p oriel-app --features release`

### 第 2 批：BUG-045（详细信息列头双击 + 响应性优化）
1. 修改 `crates/oriel-ui/src/pane/client.rs`：保留 `divider_hit` 自动列宽，将 Details 列头上的 `WM_LBUTTONDBLCLK` 路由回 `press(..., false)`，同时保持复选框与不可排序列语义。
2. 修改 `crates/oriel-ui/src/views/details/header.rs`：增加静止按下态视觉反馈。
3. 修改 `crates/oriel-ui/src/pane/model.rs` 与 `crates/oriel-ui/src/views/details/rows.rs`：区分纯重排与内容失效，纯排序复用未变更行的 DirectWrite `CachedRow`，仅刷新列头排序箭头与行位置。
4. （若用户批准）修改 `crates/oriel-ui/src/window/render.rs`：直接绘制路径补 `ValidateRect`，消除同一次脏标记引起的重复 `WM_PAINT` + `Present(1)`。
5. 补充回归测试：注入 `Down → Up → DoubleClick → Up` 连续点击验证两次切换、分隔线双击自动列宽、复选框、拖拽/捕获丢失、纯排序缓存复用断言。
6. 定向验证：
   - `cargo test -p oriel-ui --test details_header --test details --test browse_interaction --test details_tree --test views`
   - `cargo test -p oriel-ui --lib`

### 第 3 批：BUG-046（Explorer 风格参数 + UTF-8 切片修复 + 默认文件管理器加固）
1. 修改 `crates/oriel-core/src/launch.rs` 与 `crates/oriel-core/src/cli.rs`：
   - 修复 `is_shell_prefix` 的 UTF-8 切片安全问题。
   - 支持 `/select,"..."`、`/select,...`、`/e,/select,"..."`、`/e,"..."` 等常见 Explorer 风格参数并归一化到 `Launch::Select` / `Launch::Folder`。
   - 补齐含空格/逗号/中文路径/驱动器根/UNC 单元测试。
2. 修改 `crates/oriel-shell/src/default_fm.rs`、`default_fm_tests.rs` 及（按用户确认决定）`tools/installer/OrielFolder.iss`：
   - 强化 `is_default_at` 状态校验与运行时所有权保护。
   - 若用户批准纳入 `explore` 动词，同步支持 `explore` 的启用、恢复、`.reg` 导出及卸载清理，并补充私有注册表生命周期测试（含外置 RustyFiles 冲突与 `ddeexec` 保留）。
3. 定向验证：
   - `cargo test -p oriel-core launch cli`
   - `cargo test -p oriel-core --features release`
   - `cargo test -p oriel-shell default_fm`

### 汇总检查与收尾
1. 审查全部 `git diff`，确认无无关改动、无 `unsafe` 违规、无警告：
   - `cargo fmt --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`（或针对改动 crate 的严格检查）
   - Dev 构建（`powershell -ExecutionPolicy Bypass -File tools\build-dev.ps1`）确认可正常编译出 Dev 产物供用户实机复测。
2. 按 `.trellis/bugs.md#修复记忆` 在 BUG-044、BUG-045、BUG-046 明细补齐原因、修复说明、验证结果、复测步骤与 GitHub 更新说明草稿，状态改为 `待验收（未提交）`（若 BUG-046 受平台限制只能部分修复，则如实说明并在用户确认后再定状态）。
3. 更新本任务 `handoff.md` 与 `add_session.py`，向用户交付验收（不自动 commit / push）。

## 回滚点

- 未提交任何变更前，各批次改动集中在不同 crate/模块，出现问题可精确按文件回退对应批次，不影响既有未提交文件。
