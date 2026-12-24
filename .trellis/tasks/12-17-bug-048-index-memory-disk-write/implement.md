# 实施计划 — BUG-048

1. 已获用户批准全套 6 项修复与 60 秒落盘冷却，启动任务 `12-17-bug-048-index-memory-disk-write` 并在 `.trellis/bugs.md` 认领 BUG-048。
2. 派发 **Codex Work（`-Sandbox workspace-write`）** 实施 6 项改动及 9 项定向回归测试。
3. 审查全部 Diff（核对 ORIX v1 字节兼容、USN 安全性、无死锁、无 `unsafe` 缺失注释、不破坏 BUG-044/045/046/047）。
4. 运行验证：`cargo fmt --check`、`cargo test -p oriel-fs index`、`cargo test -p oriel-fs folder_size`、`cargo test -p oriel-ui --lib window::search`、`cargo test -p oriel-ui --lib window::index`、`cargo clippy -p oriel-fs -p oriel-ui -p oriel-app --all-targets -- -D warnings`、`cargo check -p oriel-app --features release`、`tools/build-dev.ps1`。
5. 更新 `.trellis/bugs.md` 修复记忆、`handoff.md`、`journal-2.md`，汇报最新 `OrielFolderDev.exe` 路径交付验收。
