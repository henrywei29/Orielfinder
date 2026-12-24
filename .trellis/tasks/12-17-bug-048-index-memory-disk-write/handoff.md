# Handoff — 12-17-bug-048-index-memory-disk-write

## Current State
- **TASK_ID:** 12-17-bug-048-index-memory-disk-write　**Updated:** 2026-12-17 14:44 (local)
- **Agent:** Antigravity（第 1 轮规划/审查/收尾 + 第 2 轮独立排查/实施/验证/Dev 构建） + Codex Work（第 1 轮排查与实施，后额度耗尽）
- **Task & phase:** 修复 BUG-048（用户已确认验收通过，状态 `已修（未提交）`）
- **Git at handoff:** `rewrite/v2` HEAD `fa3fd1f`；本任务累计修改 9 个产品/测试文件，BUG-044/045/046/047 未提交改动完整保留，暂存区为空。

### Completed work
1. **60 秒落盘冷却与状态分离**（`crates/oriel-fs/src/index/service.rs`）：启动加载有效索引无变动不再重写；内存刷新保持 ~1 秒批处理，常规落盘合并冷却 ≥60 秒；失败有界退避不空转。
2. **未改动普通文件行复用与无变更预检**（`index/service.rs`, `index/mod.rs`）：刷新前对照只读快照预检，无变更零克隆/零落盘；有变更复用未改动兄弟文件行、先发布新快照释放旧快照再落盘。
3. **有界去重待处理状态与自写排除加固**（`index/service.rs`, `oriel-core/src/perf.rs`, `oriel-ui/src/window/index.rs`）：`Mutex<PendingState> + Condvar` 替换无界通道，限制待处理脏目录上限并合并溢出重建，排除规范化的索引/临时/诊断输出路径；最终退出走非阻塞 `shutdown()`。
4. **流式 ORIX v1 写入**（`index/disk.rs`）：256 KiB `BufWriter` 流式写盘 + 增量 FNV-1a 校验和 + 块级取消检查，消除整库 `Vec<u8>` 峰值。
5. **释放已完成搜索快照**（`window/search/worker.rs`）：提取完成后转为 `Input::IndexDone` 立即释放 `Arc<IndexSnapshot>`。
6. **文件夹大小缓存上限**（`oriel-fs/src/folder_size.rs`）：`MAX_CACHE_ENTRIES = 8_192`，超限按访问序淘汰至 75%。

### Files modified by this task
- `crates/oriel-core/src/perf.rs`
- `crates/oriel-fs/src/folder_size.rs`
- `crates/oriel-fs/src/index/{disk,journal,mod,service,tests}.rs`
- `crates/oriel-ui/src/window/index.rs`
- `crates/oriel-ui/src/window/search/worker.rs`
- `.trellis/bugs.md`、`.trellis/tasks/12-17-bug-048-index-memory-disk-write/*`

### Tests actually executed (Round 2)
- `cargo fmt --check` → exit 0
- `cargo test -p oriel-fs index`（沙箱外支持 junction）→ 23 passed, 0 failed, 1 ignored
- `cargo test -p oriel-fs folder_size` → 1 passed, 0 failed
- `cargo test -p oriel-ui --lib window::search` → 10 passed, 0 failed, 1 ignored
- `cargo test -p oriel-ui --lib window::index` → 1 passed, 0 failed
- `cargo clippy -p oriel-fs -p oriel-ui -p oriel-app --all-targets -- -D warnings` → exit 0（0 warnings）
- `cargo check -p oriel-app --features release` → exit 0（仅未改动 `updater.rs` 5 条既有 `dead_code` 警告）
- `powershell -ExecutionPolicy Bypass -File tools\build-dev.ps1` → exit 0，产出 `D:\project\Orielfolder\oriel-v2\build\oriel-target\release\OrielFolderDev.exe`（11,221,504 bytes）

### Next step
- 用户用最新 `OrielFolderDev.exe` 复测 BUG-048（启动磁盘读写、日常静默内存、搜索按需加载与闲置回落）；BUG-045/047 已验收通过，BUG-044/046 待正式版更新后复测。

## Checkpoint Log
- 2026-12-17 13:08 [Antigravity + Codex Work] 完成 BUG-048 只读深挖，确认持久化索引资源放大主因与 2 项次要内存滞留点。
- 2026-12-17 13:34 [Antigravity] 用户批准全套 6 项修复与 60 秒落盘冷却，创建启动任务并派发 Codex Work。
- 2026-12-17 13:51 [Codex Work] 完成 8 个文件实现与回归测试，最后验证步工作区额度耗尽退出。
- 2026-12-17 14:05 [Antigravity] 接手完成 Diff 审查、全套 7 项定向验证与 `build-dev.ps1` Dev 构建（11,190,784 bytes）全绿，更新 `.trellis/bugs.md` 修复记忆与交接记录，交付验收。
- 2026-12-17 14:44 [Antigravity] 第 2 轮修复完成（Codex Work 额度耗尽，Antigravity 直接实施）：启动头部快速校验 + 信任已有索引（无 USN 不再全扫重存）、按需加载与 120s 闲置内存释放 + `name-index.dirty` 轻量旁路、ORIX v2/v1 流式解码与紧凑内存结构、USN/监听大小写重复目录去重；全套测试（23+1+10+1）、Clippy 0 警告、`--features release` 与 `build-dev.ps1`（`OrielFolderDev.exe` 11,221,504 bytes）全绿，交付复测。
- 2026-12-17 15:05 [Antigravity] 用户实机复测确认“内存好很多了，算通过吧”，状态更新为 `已修（未提交）`。
