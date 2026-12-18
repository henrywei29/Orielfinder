# 实施计划 — BUG-047

## 前置门禁

- [ ] 用户审阅并批准本规划（特别确认：批准 Stage 3 的设置窗口消息循环滚轮合并、防 `WM_TIMER` 饥饿步进与 `ValidateRect` 直接绘制验证，以及 Stage 4 的基于真实 `dt` 滚动推进）。
- [ ] 配置 `implement.jsonl` / `check.jsonl` 并执行 `task.py start 12-17-bug-047-settings-scroll-freeze`。
- [ ] 在 `.trellis/bugs.md` 中将 BUG-047 标记为 `修复中（Antigravity + Codex Work, 2026-12-17）` 并在变更记录顶部留痕。

## 实施步骤（派发 Codex Work `-Sandbox workspace-write`）

1. **Stage 1 & 4（滚动状态与动画）**：
   - `crates/oriel-ui/src/controls/mod.rs`：新增 `Scroll::tick_dt(dt_ms)` 时间驱动指数衰减并保留兼容测试接口。
   - `crates/oriel-ui/src/window/settings_window.rs`：修复 `wheel()` 不因旧偏移空画与空同步、`request_tooltip(None)` 无变化不置脏、改用组合动画偏好 `appearance::animations_enabled`、`SetTimer` 失败兜底、记录滚动动画时间戳并用 `tick_dt` 推进。
2. **Stage 2（原生 EDIT 零冗余定位）**：
   - `crates/oriel-ui/src/window/settings_window/native_edit.rs` & `crates/oriel-ui/src/window/edit.rs`：分离字体更新与几何移动，每个变化中的可见 EDIT 最多 1 次定位；已隐藏的视口外 EDIT 0 次 `SetWindowPos`；使用 `DeferWindowPos` 批量移动；取消无条件的子窗口 `InvalidateRect`。
3. **Stage 3（消息循环合并与直接绘制验证）**：
   - `crates/oriel-ui/src/window/settings_window.rs`：新增设置窗口独立的 `validate_direct_paint` 并在直接 `paint()` 前调用（`WM_PAINT` 走 `paint_validated()`）；在消息循环中合并积压的 `WM_MOUSEWHEEL` 并在输入洪峰下按时间片步进动画，避免 `WM_TIMER` 饥饿假死；修复绘制恢复失败后的重绘循环隐患。
4. **Stage 5（外观页裁剪与减锁）**：
   - `crates/oriel-ui/src/controls/paint.rs`：主题预览 11 张卡片逐卡视口裁剪。
   - `crates/oriel-ui/src/window/settings_window.rs`：按需解析 `base_accent` / `custom_accent`。
5. **自动化测试**：
   - 补充单测覆盖：滚轮不空画/边界不置脏、时间驱动 `tick_dt` 收敛、tooltip 取消不无故置脏、视口外隐藏 EDIT 0 移动 & 可见 EDIT 单次移动、主题卡片逐卡视口裁剪、直接绘制 `ValidateRect` 与恢复失败不循环。

## 验证命令

1. `cargo fmt --check`
2. `cargo test -p oriel-ui --lib controls::tests`
3. `cargo test -p oriel-ui --lib window::settings_window`
4. `cargo test -p oriel-app --test settings_window --test settings_appearance`（沙箱外如涉真实窗口/桌面）
5. `cargo clippy -p oriel-ui -p oriel-app --all-targets -- -D warnings`
6. `cargo check -p oriel-app --features release`
7. `powershell -ExecutionPolicy Bypass -File tools\build-dev.ps1`

## 收尾

- 审查全部新增 Diff，确认 BUG-044/045/046 未提交改动完好无损。
- 更新 `.trellis/bugs.md` 中 BUG-047 的修复记忆、状态（`待验收（未提交）`）与变更记录。
- 更新本任务 `handoff.md` 与 `add_session.py`（不自动 commit / push）。
