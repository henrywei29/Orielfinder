# 技术设计 — BUG-048 持久化索引与内存/写盘治理

1. **落盘冷却与状态分离（`crates/oriel-fs/src/index/service.rs`）**：
   - `Config` / 服务内部支持默认 60 秒 `save_cooldown`（测试可注入短冷却）。
   - 启动加载有效索引且 USN 追赶无脏目录时 `save = false`，不重写 `name-index.bin`。
   - 正常脏批仅在确实变更时置 `checkpoint_pending = true`；工作循环用 `Condvar::wait_timeout` 等满 60 秒冷却后执行一次落盘，失败则保留待落盘标记并做有界退避重试；首次建库或手动 `Rebuild` 完成后立即落盘。
   - 保持 USN 游标与持久化快照一致，不超前；退出时响应 `stop` 立即中止，不拖慢关窗。
2. **未改动文件行复用与无变更预检（`crates/oriel-fs/src/index/{service,mod}.rs`）**：
   - 先并行枚举脏目录并与只读 `&IndexSnapshot` 比对（目录优先按 `FileId`，普通文件按父目录内 Windows 大小写不敏感文件名匹配，核对精确显示名、`flags`、`size`、`modified_ticks`、`extra_attrs`）。
   - 若完全一致且无消失项，直接返回 `mutated = false`，跳过 `Arc::make_mut` 克隆、跳过 `compact()`/`reindex()`、跳过落盘。
   - 有实质变更时，单遍构建本批脏父目录子项表，保留未改动行、原地更新修改行、仅追加新行与标死真正消失项；仅在目录结构变更时调用 `reindex()`；先替换 `shared.snapshot` 并显式 `drop(old)` 再流式落盘。
3. **有界去重待处理状态与排除加固（`service.rs`, `window/index.rs`）**：
   - 以 `Mutex<PendingState> + Condvar` 替换无界 `mpsc::channel`，`dirty: HashSet<PathBuf>` 设上限（`16_384`），超限清空并升级为单次 `rebuild = true`；合并重复 `Reload` 溢出重建。
   - 规范化 `config.file`、`tmp` 与可选 `--out` 诊断输出路径排除。
4. **流式 ORIX v1 序列化（`crates/oriel-fs/src/index/disk.rs`）**：
   - 用固定 ≤1 MiB `BufWriter<File>` 顺序写出 16 字节头（校验和占位 0）及各段，同步增量计算 FNV-1a 64 位校验和，flush 后 `SeekFrom::Start(8)` 回写校验和，再 flush + `sync_all()` + 原子 `MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH` 替换。
5. **释放已完成搜索快照（`crates/oriel-ui/src/window/search/worker.rs`）**：
   - 提取完成后将 `Input::Index` 转为不持有 `Arc<IndexSnapshot>` 与 `Subtree` 的已完成状态，后续按键过滤继续走 `Corpus`。
6. **文件夹大小缓存上限（`crates/oriel-fs/src/folder_size.rs`）**：
   - `state.cache` 增加 `MAX_CACHE_ENTRIES = 8_192` 容量上限，超限时按访问序淘汰至 ~75%。
