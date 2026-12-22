# Handoff — 12-22-s3-dev

## Current State
- **TASK_ID:** `12-22-s3-dev`            - **Updated:** 2026-12-22 15:50 (local)
- **Agent:** Claude「2.0.3 · S3 批修区」（规划 / 审查 / 登记，用户 2026-12-22 指示开新分区）+ Codex（`workspace-write` 写代码）；此前为 Antigravity
- **Task & phase:** 按 `.trellis/bugs.md` 逐条修复开放 S3（`BUG-012`–`BUG-035`）；Trellis phase 2 implement；status `in progress`（前 15 条已提交 `e1d04fd`；032 / 034 / 018 / 013 / 059 / 060 / 062 / 063 和 Dev 不留后台已提交 `79bd0e5`，连同 `e1d04fd` 的 15 条，用户 2026-12-22 已全部验收）
- **Git at handoff:** branch `rewrite/v2`, HEAD `e1d04fd`（本地，未推送）; staged `0`/ untracked `16`（含本任务 `.trellis/tasks/12-22-s3-dev/` 5 个文件）

### Completed work（9 条已修 `待验收（未提交）` + 1 条只读核清待最后汇总请示）
1. **BUG-035**（远程错误状态图标码点与规格不符）：远程 / 网络错误统一映射 `0xE871`，`Panel` 增加 `remote_error` 区分 FTP/SFTP 共用的 `AccessDenied` / `FolderNotFound`，分栏同步，本地不变。
2. **BUG-031**（网络路径错误文字与标签标题末尾多分隔符）：新增 `pane::navigation::path_label` 仅对 UNC / `\\?\UNC` 显示去末尾分隔符，网络错误文案与标签标题回退复用，导航路径值与 `C:\` 显示不变。
3. **BUG-032**（压缩包面包屑盘符 `D:` vs 本地 `D:\`）：只读查明 `docs/spec/03-views-miller-details-list.md:66`（`C:\`）与 `07-archives.md:163`、`90-checklist.md:459`（`D:`）规格写法冲突，未改代码，**用户指示保留到最后汇总询问**。
4. **BUG-025**（空目录 / 过滤为空 / 错误页切字体提示不更新）：`Panel::prepare` 缓存键加入 `TextEngine::font_generation`，普通视图与 Miller 列共用即时重排。
5. **BUG-027**（危险按钮对比度 < 4.5:1）：新增 `danger_button`（`#C42B1C`）、`danger_button_hover`（`#D1342A`）、`danger_button_pressed`（`#A4261B`）与白字 `#FFFFFF` 令牌，11 套内置主题三态对比度最低 `4.96:1`，系统高对比度仍走系统色。
6. **BUG-033**（超大 / 大图标视图云徽标偏离图片）：缩略图与系统图标绘制返回实际位图矩形，大图标 / 超大图标视图云徽标锚到实际位图右下角，无位图退回原锚点。
7. **BUG-028**（信息条获焦时 tooltip 重复显示说明）：键盘聚焦 InfoBar 时若说明未截断则跳过重复同文提示，截断全文提示、独立提示与无障碍信息保留。
8. **BUG-029 & BUG-030**（设置项说明单行截断 & 配置备份长路径截断文件名）：说明文字与 `general.backupStatus` 统一改走 DirectWrite 自动换行并复用 `ControlText` 缓存，卡片与分组子行高度、滚动高度、命中及焦点框随内容扩展；顺带确认英文下 `\` 字形回退正常。
9. **BUG-023**（冷启动直接进 Git 仓库时徽标出现慢）：`oriel-fs::git` 拆开 `git.exe` 路径查找（`OnceLock`）与 `--version` 按需探测缓存（`Mutex`），首次 `git status` 找到路径即执行且 `try_lock` 不等版本探测，「设置 → 高级」仍按需探测并缓存版本。

### 2.0.3 · S3 批修区接手后的进度（2026-12-22，以 `.trellis/bugs.md` 明细为准）
- **BUG-022** 已验收：转圈在软件画图阶段 20 → 90 ms；用户决定不改底层。改 `pane/navigate.rs`、`pane/state.rs`。
- **BUG-024 / BUG-017** 已验收：Git 状态按可见行惰性求值，25k 暖导航帧中位 49.1 → 15.3 ms。改 `pane/model.rs`、`views/miller.rs`，测试在 `window/git.rs`。
- **BUG-021** 已验收：侧边栏菜单里出现「连接服务器」时才分步预建对话框，启动不预建（启动预建的第一版经实测否定）。菜单停 0.8 s 后打开首次 335 → 145 ms，仍高于 16 ms，彻底解决要自绘对话框。改 `window.rs`、`window/popup.rs`、`window/dialogs.rs`、`window/remote.rs`、`window/remote/hooks.rs`。
- **BUG-026** 已验收：设置窗口文本框改用与界面一致的内置字体（后台按需私有注册）；截图、首开配对通过。改 `oriel-core/src/fonts.rs`、`window/{appearance_assets,edit,host,settings_window}.rs`、`settings_window/{edit_faces,native_edit}.rs`、`opensource_page/text_view.rs`（只改测试）、`oriel-app/tests/settings_appearance.rs`。
- **BUG-016** 已验收：首次进入先画页面、再显示正文文本框，去掉重复摆放；桌面配对首次进入中位 8.9 → 2.4 ms。改 `opensource_page/text_view.rs`、`settings_window.rs`、`edit.rs`、`oriel-app/tests/settings_window.rs`。
- **BUG-020** 复测 12 轮 p99 全部低于 4 ms，建议关闭。**BUG-015** 复测仍超（键盘就绪约 311 ms、文件 Shell 菜单约 403 ms），但与 12-19 / 12-21 旧版配对没有变慢；后台约 20% 负载，要在安静桌面再测。**BUG-014** 需真实低配机。三条都没改代码。
- **BUG-019** 已分析、未改代码，建议关闭，待用户决定。**BUG-013** 见下。
- **提交（用户 2026-12-22 同意）**：`e1d04fd` 含 016、017、021–031、033、035 共 15 条。之后的改动提交前要再问。
- **用户决定（2026-12-22）**：012 单独立项；019、020 关闭；021 不再改；032 统一成 `D:\`；034 非云盘文件夹隐藏「状态」列；013 按「先显示有内嵌图的」调整缩略图顺序。
- **BUG-032** 已验收（79bd0e5）：标签函数 `path_label` 移到 `oriel-core/src/location.rs`，两处面包屑共用。改 `location.rs`、`location/provider.rs`、`pane/breadcrumb.rs`、`pane/navigation.rs`。
- **BUG-018** 已验收（79bd0e5）：鼠标滚轮不动，触控板改用 Windows Direct Manipulation（和 RustyFiles 一样，像素 1:1 + 系统惯性，无倍率）。新文件 `window/touchpad.rs`，接口在窗口出现 1 秒后才创建；改 `oriel-ui/Cargo.toml`、`window.rs`、`window/{startup,frame_pump}.rs`、`views/{mod,list}.rs`、`views/details/rows.rs`、`views/icon/mod.rs`、`views/miller/{input,tests}.rs`、`pane/recycle_page.rs`。参考源码 `work\s3-fixes\ref\` 只读、不复制代码。计时器编号 58 / 59 还没写进 `.trellis/spec/rust/windows-and-workspaces.md`（别人正在改的文件）。
- **BUG-034** 已验收（79bd0e5）：不在云盘文件夹时不排「状态」列。改 `views/details/{columns,rows}.rs`、`pane/model.rs`、`window/uia/{model,monitor}.rs`，测试在 `window/cloud.rs`、`window/marquee_tests.rs`、`tests/details_header.rs`。
- **BUG-013** 已验收（79bd0e5）：可见的 HEIC 没有可用内嵌图时让其他可见项先做一次（`Queue::defer`）。改 `oriel-shell/src/thumbs/{logic,mod,wic,host}.rs`；改前 exe `build\s3\base-exe\dev-e1d04fd.exe`，脚本 `tools\thumb013.py`。
- **第二批检查（12-22 下午）**：oriel-core / oriel-shell / oriel-ui 的 clippy `-D warnings`、fmt、`cargo check -p oriel-app`（含 `--features release`，剩 5 条警告都在未改动的 `window/updater.rs`）通过；启动 30 轮配对无变化；013 照片配对见 `bugs.md`。Dev 重建日志 `work\s3-fixes\build-dev.log`。提交说明草稿 `work\s3-fixes\commit-msg.txt`（只含 032 / 034 / 018 / 013）。
- **BUG-060** 已验收（79bd0e5）：HEIC / HEIF 加入可预览名单，优先用自带读取器。改 `oriel-preview/src/lib.rs`、`oriel-shell/src/thumbs/{wic,logic}.rs`。用 PrintWindow 截图时画面里的小白点是截图函数造成的（它固定把颜色 13/11/12 变成透明，任何窗口都一样，脚本 `tools\printkey.ps1`），不是解码错。
- **BUG-059** 用户 2026-12-22 已验收（79bd0e5）：7z / 单文件 RAR 可浏览。改 `oriel-archive/src/{lib,index,native}.rs`、`oriel-fs/src/archive.rs`、`oriel-fs/src/archive/{native,staging,unpacked}.rs`（`unpacked.rs`、`native_tests.rs`、`oriel-archive/src/native.rs` 是新文件，还有 `oriel-fs/tests/fixtures/7z/`）、`oriel-core/src/location/provider.rs`、10 种语言文件、`oriel-ui/src/window/preview/payload.rs`、`window/startup.rs`。解压库只加载一次、不卸载；分卷 RAR 见 BUG-062。
- **BUG-062** 用户 2026-12-22 已验收（79bd0e5）：用户选「下载并重新编译」。`vendor/otterzip/x64/otterzip_ffi.dll` 换成 v1.2.3.0 源码 + `vendor/otterzip/patches/unrar-0.5.8-next-volume-name.patch` 的自编译版，`VERSION.txt`、`README.md`、`SHA256SUMS`、`assets/SHA256SUMS`、`assets/licenses/third-party.json` 和两份 texts、`LICENSE.md` 同步。编译目录 `work\otterzip-build\`（`build.sh`，旧 DLL 备份 `otterzip_ffi.original-1b13da90.dll`），压测 `work\s3-fixes\tools\rarstress\volrun.py`。代码放开分卷浏览、缺卷提示（Codex 写）。
- **BUG-063** 用户 2026-12-22 已验收（79bd0e5）：嵌套压缩包可浏览，解析函数 `staging::Sources::resolve`（Codex 写，任务说明和报告 `work\s3-fixes\{bug-062,bug-062b,bug-063}.md`、`reports\`）。改动文件见 `bugs.md`。
- **第四批检查（12-22 16:35）**：fmt、8 个 crate 的 clippy `-D warnings`、`cargo check -p oriel-app`（含 `--features release`）通过；oriel-archive 13、oriel-fs 压缩包 34（连跑 4 轮）、oriel-preview 91、oriel-ops 全部、oriel-ui 相关 138 项通过。压缩包测试加了读写锁 `CODE_PAGE_LOCK`，避免改全局编码的测试干扰别的测试。Dev 16:31 已重建并在真实程序里确认。规格 07 / 90 已更新（本地，不进 Git）。样本 `oriel-tests\runs\20261222-bug063\`。
- **Dev 不留后台**（用户 2026-12-22 要求，79bd0e5）：`identity.closes_to_tray`（Dev false / 正式版 true）作为 `MinimizeToTray` 的默认值。改 `oriel-core/src/{identity,settings}.rs`、`settings/schema.rs`、`oriel-ui/src/command/{registry,tests}.rs`、`oriel-app/tests/startup.rs`。
- **IMP-012 加密压缩包输入密码**（f758160，用户 2026-12-22 同意提交）：读取层和界面都已完成，Dev 20:18 已重建并在真实程序里确认。新文件 `oriel-archive/src/encryption.rs`、`oriel-fs/src/archive/{cng,passwords}.rs`、`oriel-ui/src/pane/password.rs`、`oriel-ui/src/window/password.rs` 和样本 `crates/oriel-fs/tests/fixtures/encrypted/`。内容、验证和未验证项见 `work\improve-zone\improvements.md` 的 IMP-012；复测步骤在 `work\s3-fixes\复测步骤.md` G 节；提交说明 `work\s3-fixes\commit-msg-imp012.txt`。真实程序场景脚本 `work\s3-fixes\tools\{run012,type012}.ps1`。计时器 / 消息号：密码页用 `WM_APP+98`～`+102`、控件 ID 109，还没写进 `.trellis/spec/rust/windows-and-workspaces.md`（别人正在改的文件）。
- **BUG-064 / 065**（3b1c307，用户 2026-12-22 验收）：分栏里压缩包内的上级列补上图标；Enter / 右方向键能进入压缩包那一列。Codex 写，任务说明和报告 `work\s3-fixes\{bug-064-065.md,reports\bug-064-065.md}`；真实程序脚本 `tools\run065.ps1`，红绿脚本 `tools\redgreen065.sh`。
- **代码由谁写**：用户 2026-12-22 晚决定继续用 Codex（gpt-6.3-astra，high），Claude 派工和审查。
- **第三批检查（12-22 15:34）**：8 个 crate 的 clippy `-D warnings`、fmt、`cargo check -p oriel-app`（含 `--features release`，警告都在未改动的 `window/updater.rs`）通过；oriel-archive 13、oriel-fs 120、oriel-preview 91、oriel-ops 39、`command::` 23 项通过；oriel-ui 全量是在改 `command/registry.rs` 之前跑的。Dev 15:34 已重建并在真实程序里看过 HEIC 和 7z。没有普通 RAR 样本，RAR 界面要用户用自己的文件确认。
- **Codex 额度**：12-22 中午 Work 和 personal 都用完（personal 16:43 恢复），018 的延后启动和 013 由 Claude 自己写。
- **未做**：用户复测（步骤在 `work\s3-fixes\复测步骤.md`）、推送（本地领先远端 9 个提交，要用户同意）。Dev 用 `tools\build-dev.ps1` 构建，日志 `work\s3-fixes\build-dev.log`。
- 测量脚本在 `work\s3-fixes\tools\`，隔离副本 `build\s3\bug022\`（用前先镜像 `crates`），基线 exe 在 `build\s3\base-exe\`。

### Files modified by this task
- `crates/oriel-fs/src/git/mod.rs` — modified（BUG-023：分离 Git 路径查找与按需版本探测）
- `crates/oriel-fs/src/git/tests.rs` — modified（BUG-023：假 Git 运行器顺序与缓存回归测试）
- `crates/oriel-ui/src/controls/layout.rs` — modified（BUG-029/030：`PageLayout::with_text` 按文字高度扩展卡片与分组行）
- `crates/oriel-ui/src/controls/paint.rs` — modified（BUG-027 危险按钮三态取色；BUG-028 InfoBar 截断判断；BUG-029/030 说明与备份状态自动换行及 `content_height`）
- `crates/oriel-ui/src/controls/tests.rs` — modified（BUG-029/030：ZIP 长说明撑高与配置备份长路径保留文件名回归测试）
- `crates/oriel-ui/src/pane/model.rs` — modified（BUG-035：设置错误时记录远程路径来源）
- `crates/oriel-ui/src/pane/navigation.rs` — modified（BUG-031：`path_label` 去除 UNC 尾部分隔符）
- `crates/oriel-ui/src/pane/state.rs` — modified（BUG-035 远程错误图标映射与测试；BUG-025 面板缓存键加入 `font_generation` 与测试）
- `crates/oriel-ui/src/strings.rs` — modified（BUG-031：网络错误文案使用 `path_label` 及测试）
- `crates/oriel-ui/src/theme.rs` — modified（BUG-027：危险按钮三态专用令牌）
- `crates/oriel-ui/src/views/icon/mod.rs` — modified（BUG-033：大图标 / 超大图标按实际绘制位图矩形定位云徽标）
- `crates/oriel-ui/src/views/image.rs` — modified（BUG-033：返回实际位图矩形与云徽标定位纯函数及测试）
- `crates/oriel-ui/src/views/miller/column.rs` — modified（BUG-035：分栏同步远程错误来源）
- `crates/oriel-ui/src/window/settings_window.rs` — modified（BUG-028 InfoBar 键盘聚焦跳过未截断同文 tooltip；BUG-029/030 按槽位宽度重排后更新行高）
- `crates/oriel-ui/src/window/settings_window/advanced_page.rs` — modified（BUG-029/030：移除固定宽度单行路径覆盖）
- `crates/oriel-ui/src/window/tabs.rs` — modified（BUG-031：标签标题回退使用 `path_label` 及测试）
- `crates/oriel-ui/tests/theme_tokens.rs` — modified（BUG-027：11 套内置主题三态对比度 ≥ 4.5:1 与高对比度系统色测试）
- 2.0.3 · S3 批修区新增 / 续改：`crates/oriel-ui/src/pane/navigate.rs`、`pane/state.rs`（022）；`pane/model.rs`、`views/miller.rs`、`window/git.rs`（024，后者只加测试）；021、026、016 的文件见上一节。
- `.trellis/bugs.md` — modified（逐条认领、填写修复记忆与变更记录）
- 仓库外工作目录 `D:\project\Orielfolder\work\s3-fixes\` — created（`common-rules.md`、各条任务说明 `bug-*.md` 与执行日志 `bug-*.log`，其中 `bug-022.md`、`bug-024.md`、`bug-021.md` 已备好待执行）

### Unfinished modifications
- 无半成品代码；全部 `crates/` 改动通过定向测试、格式、Clippy 与 `oriel-app` 编译检查（含 `--features release`）。
- 合并后的 Dev 已于 2026-12-22 11:40 前后用 `tools/build-dev.ps1` 构建（见 `work\s3-fixes\build-dev.log`）。

### Uncommitted changes & ownership
- **This task (`crates/` + S3 task):** `git status -- crates` 里的全部文件（34 个，都属本任务）、`.trellis/bugs.md` 中 2026-12-21/22 的 `Antigravity（S3 批修）` 记录、`.trellis/tasks/12-22-s3-dev/`、以及本次 `add_session.py` 写入的 `.trellis/workspace/developer/` 记录。
- **Pre-existing / other agents / user (untouched):** `.trellis/spec/**`（14 个已修改文件）、`.trellis/tasks/12-16-post-release-bugs/handoff.md`、`12-17-bug-044-045-046/handoff.md`、`12-17-compact-file-dialog/handoff.md`、`12-19-s2-dev/`、`12-20-imp-002-004/`、`archive/2026-12/12-05-m9-settings-appearance/task.json`、`skills-lock.json`——均未触碰。

### Tests actually executed
- **BUG-035:** `remote_and_network_errors_use_the_network_glyph` 旧代码先红；修后错误图标 2/2、Miller 18/18、导航加载重试 3/3 通过。
- **BUG-031:** `cargo test -p oriel-ui --lib unc_display` 旧代码 2 项先红、修后 2/2；标签与 `--test navigation` 共 30 项通过。
- **BUG-025:** `stable_panel_rebuilds_message_and_retry_on_font_change` 旧代码先红；修后 `pane::state::` + `views::miller::` 21/21 通过。
- **BUG-027:** `cargo test --offline -p oriel-ui --test theme_tokens` 旧代码先红（4.44:1）、修后 16/16；`controls::` 40/40 通过。
- **BUG-033:** `views::image::tests::cloud_badge` 旧算法 3 项先红；修后 `views::image::` + `pane::cloud_badge::` 10/10、`--test icon` 8/8 通过。
- **BUG-028:** `info_focus_skips_only_visible_duplicate_descriptions` 旧代码先红；修后 `controls::` + 设置窗口 tooltip/gallery/accessibility 47/47 通过。
- **BUG-029 & BUG-030:** `settings_wrap_` 旧代码 2 项先红、修后 2/2；`oriel-ui` 定向 83 项、`oriel-render` `text::settings_path::tests` 2/2 通过。
- **BUG-023:** `first_status_precedes_the_optional_version_probe` 旧代码先红；修后指定 `TEMP=D:\project\Orielfolder\oriel-tests\runs\bug-023-tmp` 跑完 `cargo test --offline -p oriel-fs --lib git:: -- --test-threads=1` 真实仓库 19/19 全部通过（无跳过）。
- **BUG-022:** `pane::state::` 5/5、`--test refresh` 7/7；**BUG-024:** `window::git::` 12/12、定向 35/35、集成 17/17；**BUG-021:** `window::dialogs:: window::remote:: window::network::` 10/10；**BUG-026:** `edit_faces` 等 12/12、`oriel-app --test settings_appearance` 1/1、`oriel-core --test appearance` 5/5；**BUG-016:** 真实窗口 1/1、`settings_about` 3/3、相关单元 14/14。五条都是旧代码先失败。
- **静态与编译汇总:** 各轮 `cargo fmt --all -- --check`、`cargo clippy -p oriel-ui --all-targets -- -D warnings`、`cargo clippy -p oriel-fs --all-targets -- -D warnings` 通过；收尾执行 `cargo check --offline -p oriel-app` 与 `cargo check --offline -p oriel-app --features release` 退出码均为 0。
- **未运行:** 用户手测；全量测试（按规则只跑相关测试）。

### Failed approaches
- Codex 沙箱内跑 `oriel-fs` 真实 Git 仓库夹具时因默认 `%TEMP%` 写入受阻跳过了 8 个真实仓库用例；将 `TEMP`/`TMP` 指到 `D:\project\Orielfolder\oriel-tests\runs\<subdir>` 后 19/19 全部真实执行通过（清理时需先清除 `.git` 只读属性再删目录）。

### Known risks
- 多条 UI 修复集中叠在 `crates/oriel-ui/` 未提交工作树上（尤其 `pane/state.rs`、`controls/paint.rs`、`window/settings_window.rs`），接手 agent 修改同文件时务必在当前工作树基础上增量编辑，切勿 `git checkout` / `restore`。
- 性能类 S3（`BUG-022`、`BUG-024`、`BUG-017`、`BUG-021`、`BUG-013`、`BUG-016`、`BUG-019`）按 `.trellis/spec/project/testing-summary.md` 第 3 节要求，不能单凭历史绝对数字宣称达标，需配对或可重复基准对比。

### Next step
0. **2026-12-22 08:41 起由「2.0.3 · S3 批修区」会话接手。** 2.0.3 区派出的 BUG-022 Codex 只做到剖析，已停止，`crates/` 与派工前一致。可复用：隔离副本与剖析脚本 `build/s3/bug022/`（被忽略），日志 `work\s3-fixes\bug-022.log`；剩余各条任务书 `bug-{022,024,021,026,013,016,019}.md`、派工脚本 `run-codex.sh`、登记脚本 `reg.py` 都在 `D:\project\Orielfolder\work\s3-fixes\`。
1. 接手 agent 先运行 `python ./.trellis/scripts/task.py start 12-22-s3-dev`，读取本文件与 `.trellis/bugs.md` 最新状态。
2. **（11:10 起以「2.0.3 · S3 批修区接手后的进度」为准，下一步是用户复测、决策和提交；本条及以下为接手前的原计划。）** 按顺序认领并修复下一条可直接推进的 S3：**`BUG-022`**（文件夹加载中遮罩每次重绘 8–19 ms，任务参考 `D:\project\Orielfolder\work\s3-fixes\bug-022.md`），随后依次推进：
   - 可直接剖析 / 修复：`BUG-024`（25k 项 Git 暖导航按可见行懒解析，关联 `BUG-017`；参考 `bug-024.md`）→ `BUG-021`（连接服务器对话框首次打开预热 / 懒建；参考 `bug-021.md`）→ `BUG-026`（设置窗口原生 EDIT `AddFontMemResourceEx` 私有注册内置字体）→ `BUG-013`（剖析 HEIC 首屏缩略图，不动线程模型才直接改）→ `BUG-016`（剖析开源许可页首次进入耗时）→ `BUG-019`（评估 exe 体积压缩空间）。
   - 需先复测条目：`BUG-015`、`BUG-020`（安静充电环境配对复测）、`BUG-014`（需真实低配机）。
   - 保留到最后集中请示用户：`BUG-032`（面包屑盘符 `D:` vs `D:\` 规格冲突）、`BUG-034`（状态列默认宽度 72→40 还是非云目录隐藏）、`BUG-012`（跨显卡后台建设备，属渲染 / 线程层）、`BUG-018`（滚动顺滑度 / waitable swap chain 呈现路径）。

### Needs user approval
- 代码提交（`git add` / `git commit`）——目前全部保持未提交。
- 最后汇总需用户拍板的产品 / 规格 / 底层问题：`BUG-032`、`BUG-034`、`BUG-012`、`BUG-018`、`BUG-013`（缩略图调度）、`BUG-019`（建议关闭）、`BUG-021` 是否自绘对话框。`BUG-022` 用户已定不改底层，不再问。

## Checkpoint Log
- 2026-12-21 16:21 [Antigravity + Codex] 完成 BUG-035（远程错误状态图标 `0xE871`），23 项定向测试通过，登记待验收。
- 2026-12-21 16:31 [Antigravity + Codex] 完成 BUG-031（UNC 网络错误与标签标题去末尾分隔符），30 项定向测试通过，登记待验收。
- 2026-12-21 16:35 [Antigravity + Codex] 只读排查 BUG-032 发现规格 03 章与 07/90 章冲突，未改代码，按用户指示留待最后汇总请示。
- 2026-12-21 21:11 [Antigravity + Codex] 完成 BUG-025（`Panel::prepare` 缓存键加入 `font_generation`），21 项定向测试通过，登记待验收。
- 2026-12-21 21:17 [Antigravity + Codex] 完成 BUG-027（危险按钮三态专用令牌，11 主题对比度 ≥ 4.96:1），56 项定向测试通过，登记待验收。
- 2026-12-21 21:24 [Antigravity + Codex] 完成 BUG-033（大 / 超大图标云徽标锚定实际绘制位图矩形），18 项定向测试通过，登记待验收。
- 2026-12-21 21:30 [Antigravity + Codex] 完成 BUG-028（InfoBar 键盘聚焦跳过完整可见同文 tooltip），47 项定向测试通过，登记待验收。
- 2026-12-22 08:16 [Antigravity + Codex] 完成 BUG-029 & BUG-030（设置说明与备份状态长路径 DirectWrite 自动换行及行高扩展），85 项定向测试通过，登记待验收。
- 2026-12-22 08:26 [Antigravity + Codex] 完成 BUG-023（Git 路径查找与 `--version` 按需探测分离），真实仓库 19/19 与 `oriel-app`（含 `--features release`）编译检查通过，登记待验收并按用户要求暂停交接。
- 2026-12-22 08:41 [Claude 2.0.3 区] 认领 BUG-022，写好其余 S3 任务书；按用户指示停掉剖析中的 Codex（无代码改动），移交新开的「2.0.3 · S3 批修区」。
- 2026-12-22 10:45 [Claude 2.0.3 · S3 批修区 + Codex] 完成 BUG-022、024、017（待验收）；BUG-019、013 只分析并登记待决定；BUG-021 第一版实测否定，返工中。
- 2026-12-22 11:10 [Claude 2.0.3 · S3 批修区 + Codex] 完成 BUG-021 返工和 BUG-026（待验收）；BUG-014 标明需真实低配机；BUG-016 已派 Codex。
- 2026-12-22 11:40 [Claude 2.0.3 · S3 批修区 + Codex] 完成 BUG-016（待验收）；复测 BUG-020（达标）、BUG-015（没有变慢，仍需安静桌面）；构建 Dev，等用户复测、决策和提交许可。
