# 修复正式版后新报的 3 个 Bug（BUG-044、BUG-045、BUG-046）

## 背景与目标

基于共享登记表 `.trellis/bugs.md` 与用户 2026-12-17 指示，规划并修复正式版 2.0.0 后用户新报的 3 条问题，全部代码修改由 Codex Work（`~/.codex-agents` work 账号）在 `D:\project\Orielfolder\oriel-v2`（`rewrite/v2`）的 Dev 身份下执行。

## 范围与需求

### 1. BUG-044（S3）：正式版设置「开机启动」说明写着 `OrielFolder Dev`
- **需求**：设置 → 常规 →「开机启动」说明文字与普通状态 tooltip 按当前编译身份显示产品名：正式版显示 `OrielFolder`，Dev 版显示 `OrielFolder Dev`，覆盖全部 10 种语言。
- **约束**：
  - 复用现有 `oriel-core` 数字占位符格式化机制（`{0}`）与 `identity::CURRENT.display_name`。
  - 保留加载中、不可用、策略禁用时的第二行提示与错误/忙碌 tooltip 行为。
  - 不修改与本条无关的 6 个其他产品名语言键和渲染占位测试字符串。

### 2. BUG-045（S2）：详细信息视图点列头切换升降序卡顿/不跟手，快速点第二次有时不变
- **用户补充复现**：任何目录（含小目录）都存在不跟手现象，Dev 版与正式版均有。
- **需求**：
  1. 修复快速连续点击同一可排序列头时，第二次点击（`WM_LBUTTONDBLCLK`）被丢弃导致排序不变的问题。
  2. 保留列分隔线双击自动列宽、全选复选框点击/双击、不可排序列（云状态/颜色标签）行为、拖拽调整列宽与列重排以及 500 ms 拖后抑制逻辑。
  3. 消除小目录排序时也存在的“不跟手/卡顿”因素：
     - 纯排序时保留可复用的 DirectWrite 行文本缓存，仅更新行位置与列头排序箭头，避免全量清空并重建文本布局。
     - 提供即时静止按下反馈（点击列头瞬间可见按下状态，松开提交排序）。
     - 消除直接绘制后残留无效区导致的重复 `WM_PAINT` + `Present(1)` 帧（需经用户批准渲染/调度层改动后再做，或先验证实测收益）。
  4. 不弱化或改动 BUG-002 已验收的 `settings.rs` 原子写入逻辑（普通列头排序不走同步写盘）。

### 3. BUG-046（S2）：已设为默认文件管理器，微信「在文件夹中显示」仍无法打开 OrielFolder
- **本机只读排查发现**：
  - 本机 `HKCU\Software\Classes\{Folder,Directory,Drive}\shell\open\command` 均正确指向 `OrielFolder.exe` 且 `DelegateExecute=""`。
  - **本机 `HKCU\Software\Classes\Folder\shell\explore\command` 仍残留指向 `rustyfiles.exe`！**
  - `oriel-core` 命令行解析不支持 Explorer 风格参数（`/select,"..."`、`/e,/select,"..."`、`/e,"..."`），且 `launch.rs:99` 存在中文路径第 6 字节 UTF-8 边界切片 panic 隐患。
  - `default_fm.rs` 的 `is_default_at` 仅校验 `Folder\shell\open` 文件名，未校验三类完整状态、`DelegateExecute` 及 `explore` 冲突。
- **需求**：
  1. 先与用户确认微信点击「在文件夹中显示」时当前实际打开的程序/现象（Explorer / RustyFiles / 无反应），判断激活路径。
  2. 补齐 Explorer 风格命令行解析（`/select,`、`/e,/select,`、`/e,` 等）并修复 `is_shell_prefix` UTF-8 切片安全问题。
  3. 增强 `default_fm.rs` 状态检测与所有权感知（检查全部管理类与 `DelegateExecute`，保护外部程序关联不被误删）。
  4. 若确认需要覆盖 `explore` 动词（或按用户授权扩大覆盖范围），同步更新 `default_fm.rs`（注册/恢复/导出 `.reg`）与 `tools/installer/OrielFolder.iss` 卸载清理逻辑，且严格维持 Dev/Release 边界（Dev 不碰真实用户注册表）。
  5. 若微信硬编码直接调用 `explorer.exe /select,...` 或不可拦截的原生 `SHOpenFolderAndSelectItems` 路径，明确向用户说明 Windows 平台边界（不替换系统 `explorer.exe`、不做 IFEO/进程注入）。

## 硬性约束

- 单一写入者，全程 Dev-only（未明说「放进正式版本」或「输出exe」不构建/不运行正式版、不碰已安装正式版、不碰真实 HKCU Classes）。
- 仅由 Codex Work（`~/.codex-agents`）执行代码编辑，Antigravity 负责规划、审查与定向验收汇总。
- 未经用户明确批准不 commit、不 push；不触碰无关未提交文件（`skills-lock.json`、`12-05/task.json` 等）。
- 本机绝不触发 TDR 显卡重置；测试文件放在项目允许目录或 `D:\codex\bug-044-045-046\`。

## 验收标准

- **BUG-044**：全部 10 种语言在 Dev 渲染 `OrielFolder Dev`、在 Release 渲染 `OrielFolder`，初始构建/加载中/加载后/普通 tooltip 均无字面 `{0}`，定向单元测试与 `--features release` 编译检查通过。
- **BUG-045**：
  - 自动化注入 `Down → Up → DoubleClick → Up` 连续点击可排序列头触发两次升降序切换；分隔线双击仍自动列宽；复选框/不可排序列/拖拽重排/捕获丢失回归全绿。
  - 纯排序复用未变更行的 DirectWrite 文本布局，列头按下即时有视觉反馈；Dev 实机/测试验证排序跟手无重复帧卡顿。
- **BUG-046**：
  - CLI 单元测试覆盖 `/select,`、`/e,/select,`、`/e,`、含空格/逗号/中文路径及 `D:\ab中文\file.txt` 边界不 panic。
  - 私有注册表夹具测试覆盖 `default_fm` 完整校验、所有权保护、恢复与 `.reg` 导出一致；Dev 对真实 HKCU Classes 的隔离防护保持有效。
  - 明确结论并验证微信「在文件夹中显示」的可达路径与边界。
- 同步更新 `.trellis/bugs.md` 中对应条目的状态、修复记忆与变更记录。
