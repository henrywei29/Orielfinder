# 技术设计 — BUG-044 / BUG-045 / BUG-046

## 1. BUG-044 设计：按身份格式化开机启动说明

- **数据流**：
  - `crates/oriel-core/locales/{zh-Hans,zh-Hant,en,de,es,fr,ja,ko,pl,pt-BR}.txt`：将 `Settings_AutostartDescription` 中的字面 `OrielFolder Dev` 替换为 `{0}`（遵循 `catalogue.rs:98-127` 唯一支持的数字占位符规则）。
  - `crates/oriel-ui/src/window/settings_window/pages.rs`：新增辅助函数 `autostart_base_description_for(strings, display_name)` 与 `autostart_base_description(strings)`（传入 `oriel_core::identity::CURRENT.display_name`）。
  - 接入全部 4 处消费点：
    1. `pages.rs:275-280` 常规页初始控件创建（直接写入格式化后的描述文本，避免通用 `text()` 输出 `{0}`）。
    2. `pages.rs:553-563` 加载完成后描述更新（第一行用格式化结果，第二行附加状态说明不变）。
    3. `actions.rs:16-20` 加载中状态描述。
    4. `actions.rs:21-33` 正常态 tooltip 回退。
- **兼容性与测试**：
  - 更新 `pages.rs:636-656` 现有 6 状态测试断言。
  - 新增单元测试，遍历全部 10 种语言 × `DEV.display_name` / `RELEASE.display_name`，断言无 `{0}` 残留、Release 不含 `Dev`、Dev 包含 `OrielFolder Dev`。
  - 验证 `cargo test -p oriel-core --features release` 与 `cargo check -p oriel-app --features release`。

## 2. BUG-045 设计：列头双击修复 + 小目录跟手性优化

### 2.1 输入路由：修复快速第二次点击被丢弃
- **根因**：`crates/oriel-ui/src/pane/client.rs:111-127` 在 `double == true` 时，仅处理了 `divider_hit`（自动列宽），随后对 `!self.view().in_body(x, y)` 一律 `return None`，把普通列头双击丢回 `DefWindowProc`。
- **方案**：
  - 在 `divider_hit` 之后、`!in_body` 拦截之前，检测 Details 列头点击（`header_contains(x, y)` 且不在菜单打开态）：
    - 保持分隔线双击 → `request_autofit`。
    - 保持全选复选框区域原有语义（不触发排序，可按普通点击切换全选）。
    - 普通列头单元格（含空白/不可排序列经 `press(..., false)` 走与首次单击一致的逻辑）→ 转为普通按下 `Some(self.press(ctx, point, keys, false))`，由随后到来的 `WM_LBUTTONUP` 正常触发第二次排序切换。
  - 不改 `CS_DBLCLKS`，不改系统双击阈值，不在 `WM_LBUTTONDBLCLK` 内直接排序，保留 500 ms 拖拽后抑制与 `details_header.rs` 既有行为。

### 2.2 响应性优化（所有目录均受益）
1. **即时按下视觉反馈**（`crates/oriel-ui/src/views/details/header.rs`）：
   - 当 `HeaderDrag::Press { column, moving: false, .. }` 且该列可排序时，在列头绘制中给予轻微按下底色/反馈（复用现有 theme 令牌），让用户按下瞬间看到响应，松手立刻切换排序。
2. **纯排序复用 DirectWrite 行文本缓存**（`crates/oriel-ui/src/pane/model.rs` & `crates/oriel-ui/src/views/details/rows.rs`）：
   - 现状：`resort_items()` 自增 `text_generation`，导致 `rows.rs:232-278` 执行 `invalidate_text()` 清空 `cache` / `headers` / `group_layouts`。
   - 方案：区分“内容/字体/语言/宽度失效（`text_generation`）”与“纯排列顺序变更（新增 `order_generation` 或细粒度标记）”：
     - 纯排序变更时：更新 `order_generation`（用于驱动视图重新计算可见行位置、焦点位置、列头排序箭头、图标/缩略图/文件夹大小计划），**但保留 `self.cache` 中未发生内容/深度/树状态变化的行 `CachedRow`**，仅清 `self.headers`（以刷新排序箭头）与必要的分组布局，并同步每条复用缓存的 `position`。
     - 列出替换、过滤变化、分组切换、树节点展开/收起、字体/语言/列宽/类型名/大小变化时，仍按原逻辑失效对应文本缓存，绝不残留脏文本。
3. **消除重复 `WM_PAINT` + `Present(1)`（底层呈现/消息循环改动，需用户明确批准）**：
   - 现状：`ctx.changed(true)` 调 `InvalidateRect`；随后 `scheduling::finish_turn()` 直接调用 `App::paint()` + `Present(1)` 清除 `dirty`，但未调用 `ValidateRect(hwnd, None)`，导致队列里残留的 `WM_PAINT` 随后再画一次整窗并再等一次 `Present(1)`。
   - 方案：在直接绘制路径（`App::paint()` 实际完成并清 `dirty` 后，且非 `WM_PAINT` 内部）调用 `ValidateRect(hwnd, None)` 清除本次已被满足的整窗无效区域；同时保证若绘制过程中或之后又有新 `dirty`/`InvalidateRect`，不会误吞新的重绘请求（在 `paint()` 入口清 `dirty` 并 `ValidateRect` 之后，若 paint 期间再产生脏标记，由新的 `InvalidateRect` 生效）。
   - **风险控制**：须验证窗口 resize、系统遮挡重绘、最小化还原、设备恢复、动画帧泵等路径不丢帧。此项属渲染/呈现层改动，先在规划确认阶段向用户说明并征求批准。
4. **轻量排序优化（低风险附带）**：
   - `Git` 列排序避免多余的一次完整排序（如改动小且语义等价）；纯置换场景不额外重建不必要的临时结构。不做后台线程排序（过度复杂且非小目录卡顿根因）。

## 3. BUG-046 设计：默认文件管理器与「在文件夹中显示」

### 3.1 必须先区分的两层问题
1. **确定可修的通用代码缺陷（不依赖微信猜测）**：
   - **Explorer 风格命令行参数解析**（`crates/oriel-core/src/cli.rs`、`crates/oriel-core/src/launch.rs`）：
     - 在空白分词前或解析层支持 `/select,"<path>"`、`/select,<path>`、`/e,/select,"<path>"`、`/e,"<path>"`、`/n,/select,"<path>"`（大小写不敏感），归一化到现有 `Launch::Select` / `Launch::Folder` 语义，复用现有冷启动与单实例 `WM_COPYDATA` 转发管线。
     - 修复 `launch.rs:99` `is_shell_prefix` 的 UTF-8 切片 panic：改为 `text.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("shell:"))`。
   - **更严谨的默认管理器状态检测与所有权保护**（`crates/oriel-shell/src/default_fm.rs`）：
     - `is_default_at` 检查所有受管类与动词（`Folder`、`Directory`、`Drive` 的命令路径、精确可执行名/路径、`DelegateExecute == ""`），避免“部分注册/被第三方半劫持”时仍误报已开启。
     - 运行时恢复/关闭逻辑增加与安装器 `OwnedCommand()` 对齐的所有权校验，不误删第三方文件管理器的命令或 `ddeexec` 子键。

2. **与本机微信直接相关的动词/机制决策（待用户确认实机现象）**：
   - 本机 `HKCU\Software\Classes\Folder\shell\explore\command` 当前指向 **`rustyfiles.exe`**，而 OrielFolder 仅注册了 `open`。
   - **情形 1（如果点微信「在文件夹中显示」实际弹出了 RustyFiles 或报错/无反应）**：极可能是微信/Shell 走了 `explore` 动词 → 将 `Folder\shell\explore\command`（及视需要 `Directory`/`Drive` 的 `explore`）纳入 OrielFolder 默认管理器管理，并同步更新 `.reg` 导出、`default_fm.rs` 所有权恢复与 `tools/installer/OrielFolder.iss` 卸载清理（R2 仅清理归属 OrielFolder 的命令）。
   - **情形 2（如果点微信「在文件夹中显示」直接弹出了 Windows 资源管理器并高亮选中了该文件）**：说明微信调用了 `explorer.exe /select,"..."` 或原生 `SHOpenFolderAndSelectItems`（由系统 Explorer 接管）→ 普通 HKCU 静态命令无法拦截显式 `explorer.exe`；需先确认微信实际激活路径（可做无侵入只读观察），若为显式 `explorer.exe` 则明确记录平台限制，不做 IFEO/替换系统 Explorer/进程注入；若为可接管的 `explore`/Shell 路由再按需实现。

## 4. 边界、兼容与回滚

- 全程保持 Dev-only：不构建 Release 安装包、不运行 `build-release.ps1`、不修改真实 `%LOCALAPPDATA%\OrielFolder`、不修改本机真实 `HKCU\Software\Classes`（所有注册表测试走私有测试根）。
- 三个 Bug 彼此解耦，按 `BUG-044 → BUG-045 → BUG-046` 独立分组改动与验证，任意一条需要回退或调整时不影响其余两条。
