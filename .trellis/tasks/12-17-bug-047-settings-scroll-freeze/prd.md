# 修复 BUG-047：设置界面滚动帧率低、严重卡顿与「外观」页卡死

## 背景与现象

- **共享登记表**：`.trellis/bugs.md` BUG-047（S2，用户 2026-12-17 报告）。
- **用户补充确认**：
  - 具体场景为**滚轮上下滚动设置页面时掉帧严重、非常卡**，「外观」页面更是卡死/无响应。
  - **正式版 2.0.0 与刚编译的 Dev 版均复现**，属设置窗口既有调度与原生控件渲染问题（与 BUG-044/045/046 无关）。

## 根因摘要（Codex Work 只读排查确认）

1. **滚轮重绘旧位置**：`settings_window.rs:1890-1910` 在开启动画时 `wheel()` 只改 `scroll.target` 未改 `scroll.offset`，却立刻置 `dirty = true` 和 `edit_sync = true`（且 `request_tooltip(None)` 无条件置 `dirty = true`），导致每次滚轮消息都同步画一整帧**未移动的旧画面**并执行 `Present(1)`。
2. **输入饥饿 + 固定步长动画**：设置窗口在独立线程上用单消息 `GetMessageW → DispatchMessageW → paint() + Present(1)`，没有输入合并/排空；Win32 硬件滚轮消息优先级高于 `WM_TIMER`（ID 46），持续滚轮时 `WM_TIMER` 被饿死，而 `Scroll::tick()` 按固定 35%/tick（14 次才停）无 `dt` 补偿，一格滚轮可拉长到 350ms–1.4s，持续滚动即表现假死。
3. **直接绘制未调用 `ValidateRect`**：`settings_window.rs` 直接 `State::paint()` 未验证父窗口无效区，子控件移动暴露的无效区会触发额外 `WM_PAINT` + `Present(1)`。
4. **「外观」页放大器**：
   - 开启文件夹标签时，7 个原生 `EDIT` 子窗口在视口外也继续参与定位，且每个 EDIT 通过 `update_family_sized` + `update` 触发最多 2 次 `SetWindowPos`（每移动帧最多 **14 次同步 `SetWindowPos`**）+ 无条件 `InvalidateRect(hwnd, None, true)`。
   - 11 张主题预览卡在行部分可见时无单卡视口裁剪（每次提交 93 个绘制原语）。
   - 每帧 `paint()` 重复两次加锁解析 accent；且绘制恢复失败仍继续 `invalidate` 存在循环隐患。

## 需求与约束

- 修复全部 5 个层面的根因，使设置窗口所有页面（含「外观」开启文件夹标签与自定义强调色）在持续滚轮滚动时顺滑跟手、不掉帧不卡死。
- 严格保留 BUG-044/045/046 的全部未提交改动，不混改、不覆盖。
- 全程 Dev-only，由 Codex Work（`~/.codex-agents` work 账号）实施代码编辑，不碰正式版、不提交、不触发 TDR。
- 保留键盘导航、组合框弹出层滚动、原生 EDIT 光标/选区/IME/未提交草稿/失焦提交、Narrator/UIA 可访问性以及 `Present(1)` 呈现策略。

## 验收标准

- 单元测试验证：
  - 开启动画时单次 `wheel()` 不因旧偏移触发无意义重绘或 `edit_sync`，边界/无变化滚轮不置脏，`request_tooltip(None)` 无旧提示时不置脏。
  - `Scroll::tick` 支持真实 `dt` 时间衰减且在掉帧时按时间追赶、静止时自动停表，遵循应用设置 + Windows 系统减弱动画开关。
  - 视口外已隐藏的原生 `EDIT` 滚动时 0 次定位，可见位置变化的 `EDIT` 每帧最多 1 次定位且不遮挡组合框弹出层。
  - 直接绘制补 `ValidateRect` 后不再引发冗余 `WM_PAINT`；绘制恢复失败不再无限 `invalidate`。
  - 主题预览卡按视口逐卡裁剪。
- 既有 `oriel-ui` / `oriel-app` 设置与外观测试全绿、`clippy -D warnings` 0 警告、`cargo check -p oriel-app --features release` 通过、`tools/build-dev.ps1` 构建成功。
- 交付 Dev 版供用户实机验证设置窗口各页与「外观」页滚轮滚动流畅度。
