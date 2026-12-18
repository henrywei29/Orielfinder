# 技术设计 — BUG-047 设置窗口滚动与外观页性能/防假死优化

## 1. Stage 1：消除滚轮无效重绘与遵守系统减弱动画

- **`crates/oriel-ui/src/window/settings_window.rs`**：
  - `request_tooltip(None)`：仅当原本存在可见 tooltip（或确实改变了待显示状态需要视觉更新）时才设 `self.dirty = true`。
  - `State::wheel()`：
    - 使用现有组合动画判断 `appearance::animations_enabled(&self.settings)`（同时尊重应用设置与 Windows `SPI_GETCLIENTAREAANIMATION`）。
    - 记录变化前的 `old_offset` 与 `old_target`。
    - 若目标未变化（如触顶/触底或页面不可滚动），直接返回，不设 `dirty`、不设 `edit_sync`、不起定时器。
    - 若关闭动画：直接落地 `offset = target`，仅当 `offset != old_offset` 时设 `dirty = true` 与 `edit_sync = true`。
    - 若开启动画：更新 `target`，**不因未变的 `offset` 立刻设 `dirty = true` 或 `edit_sync = true`**；启动/保持 `TIMER_SCROLL`，且记录时间戳用于按 `dt` 推进。若 `SetTimer` 返回 0（创建失败），兜底立即 `offset = target` 并标记 `dirty`/`edit_sync`，防止目标永久悬空。
    - 组合框打开时的 `combo.scroll.wheel` 同步采用相同不空画与边界早退逻辑。

## 2. Stage 2：彻底修掉原生 EDIT 滚动风暴（外观页 7 个标签 EDIT）

- **`crates/oriel-ui/src/window/settings_window/native_edit.rs`** & **`crates/oriel-ui/src/window/edit.rs`**：
  - 将“字体/字号/DPI 更新”与“几何定位 `SetWindowPos`”分离：
    - 当 `(dpi, level, family)` 未变时，直接复用缓存的 `line_height` 计算最终 `content_rect`，**绝不再先用 `initial` 调一次 `SetWindowPos` 再用 `content_rect` 调第二次**。
    - 即使字体/DPI 变化，也先应用字体、测出最终 `content_rect` 后，只做一次最终 `SetWindowPos`。
  - **视口外跳过定位**：
    - 当 `visible == false` 且该原生 EDIT 当前已经处于隐藏态时，直接跳过所有 `SetWindowPos` 与 `InvalidateRect`（0 次 Win32 窗口移动）。
    - 仅在从可见变为不可见时隐藏一次（并按既有规则处理失焦回退）；从不可见变为可见前先一次性更新到正确的最终矩形再显示。
  - **批量定位与克制重绘**：
    - 多个同时需要移动/显隐的可见 EDIT 使用 `BeginDeferWindowPos` / `DeferWindowPos` / `EndDeferWindowPos` 单次原子提交（保留 `SWP_NOZORDER | SWP_NOACTIVATE`），减少 DWM/Win32 级联重排。
    - 移除 `native_edit.rs:265-267` 对所有可见子窗口的无条件 `InvalidateRect(hwnd, None, true)`：仅当文本、主题颜色、字体或几何确实变化时按需重绘（保留光标/选区/IME 正常显示）。

## 3. Stage 3：设置窗口消息循环合并滚轮 + 直接绘制 `ValidateRect`（需用户批准）

- **`crates/oriel-ui/src/window/settings_window.rs`**：
  - **直接绘制验证**：为设置窗口自身提供独立的 `validate_direct_paint(hwnd)`（不耦合主窗口未提交的 `window/render.rs`），在直接渲染 `paint()` 前调用 `ValidateRect(hwnd, None)`，而 `WM_PAINT` 在 `BeginPaint`/`EndPaint` 后调用 `paint_validated()`，彻底消除直接绘制后的冗余 `WM_PAINT` + `Present(1)`。
  - **滚轮输入合并与防 `WM_TIMER` 饥饿**：
    - 在消息循环中，当刚分发了一条 `WM_MOUSEWHEEL` 时，用 `PeekMessageW(..., WM_MOUSEWHEEL, WM_MOUSEWHEEL, PM_REMOVE)` 把队列中积压的同窗口滚轮消息一次性合并消费后再进入绘制/同步，避免连续滚轮把每个增量都串行卡在 `Present(1)` 后面。
    - 当动画处于运行态且自上次动画步进已满帧间隔（如 ≥ 8 ms）时，允许在本轮合并后直接执行一次 `tick_scroll()` 并同步绘制一帧（不必苦等低优先级的 `WM_TIMER` 在输入洪峰里排队），彻底根治持续滚轮时 `WM_TIMER` 被饿死导致的“假死”现象！
    - 保留 `TIMER_SCROLL` 作为无新输入时的常规惯性收尾驱动，滚动收敛后立刻 `KillTimer`。
  - **防止绘制恢复失败无限重绘**：`settings_window.rs:1468-1479` 中仅当 `self.g.recover(monitor)` 返回 `Ok(_)` 时才 `invalidate(self.hwnd)` 补画，恢复失败则清 `dirty` 并记错误日志，遵守 `.trellis/spec/rust/error-handling.md:55`。

## 4. Stage 4：基于真实经过时间 $\Delta t$ 的流畅滚动动画

- **`crates/oriel-ui/src/controls/mod.rs`** & **`crates/oriel-ui/src/window/settings_window.rs`**：
  - 保留原有 `Scroll::tick(&mut self)`（或默认 16 ms 兼容既有单测），新增 `Scroll::tick_dt(&mut self, dt_ms: f32) -> bool`：
    - 衰减公式：`factor = 1.0 - 0.65_f32.powf((dt_ms.clamp(1.0, 100.0)) / 16.0)`，向 `target` 推进 `remaining * factor`，剩余 `< 0.25` 时精确吸附到 `target`。
    - 无论定时器 8 ms、16 ms 还是偶发延迟 50 ms，都能在恒定的 ~200 ms 物理时间内顺滑收敛，不因帧耗时拉长动画时长。
  - 滚动定时器间隔调整为 `10` ms（或保持 `10–16` ms 配合 `dt` 推进），静止即停，零空闲开销。

## 5. Stage 5：外观页定向减负

- **`crates/oriel-ui/src/controls/paint.rs`**：
  - 在主题预览画廊循环（`517-584`）中传入视口纵向可见区间（或 clip 范围），对单张 `card` 做 `card[3] <= clip_top || card[1] >= clip_bottom` 裁剪，跳过完全在视口外的主题卡片。
- **`crates/oriel-ui/src/window/settings_window.rs`**：
  - 仅当当前页包含需要显示 accent 对比的控件（外观页且自定义强调色可见）时才解析 `base_accent` 与 `custom_accent`，消除其他页面与常规滚动时每帧两次无谓的全局锁与调色板解析。

## 6. 边界与回滚

- 严格不改动 `Present(1)`、交换链参数、GPU 设备生命周期、线程模型，不替换原生 `EDIT` 为自绘文本框，不触碰 BUG-044/045/046 已改动的任何逻辑。
- 全部改动集中在 `settings_window.rs`、`native_edit.rs`、`edit.rs`、`controls/mod.rs`、`controls/paint.rs` 及对应测试文件。
