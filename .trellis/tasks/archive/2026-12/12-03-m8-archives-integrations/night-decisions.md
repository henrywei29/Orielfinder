# M8 夜间待定问题（底层，需用户决定）

## Q1（M8.5）远程库让 exe 变大，冷启动慢约 20 ms

**问题：** M8.5 加入 suppaftp（FTP/FTPS，native-tls）和 russh + russh-sftp + tokio（SFTP）后，Dev exe 从 5.38 MB 涨到 8.41 MB。首帧中位数慢了约 20 ms，超出 150 ms 预算。

**数据**（成对、交替运行，各 2 轮 × 5 次。base 是 M8.8 的 Dev exe（`5d49dbb`），head 是 M8.5）：

| 指标 | base | head |
|---|---|---|
| exe 大小 | 5 382 144 B | 8 413 184 B（只加第 1 轮的 ssh2/suppaftp 时为 6 751 744 B） |
| 首帧中位数 | 150.1 / 149.4 ms | 167.9 / 174.2 ms |
| `main_entered` | 50.2 ms | 71.1 ms |
| 工作集 | 28.9 MB | 29.2 MB |

差值几乎全部出现在 `main` 之前：`main_entered` 慢 21 ms，首帧慢约 20 ms。所以慢的是 exe 变大带来的加载器、页面映射和杀软扫描，不是启动时执行的代码。

已确认空闲时没有 tokio，也没有 TLS 初始化：base 和 head 加载的网络/加密模块相同（没有 secur32、schannel），线程数相同。tokio 运行时只在第一次 SFTP 连接时创建。静态导入仍是 27 个 DLL；新增的 crypt32、secur32、ws2_32、combase 都是延迟加载。

**选项：**
- **A. 独立宿主（推荐）：** 把远程协议放进单独的 `OrielFolderDev.Remote.exe`（对应 Release 的 `OrielFolder.Remote.exe`），主 exe 用管道和它通信。
  - 优点：主 exe 回到约 5.4 MB，冷启动回到约 150 ms；远程崩溃不会拖垮主程序。
  - 代价：要做一层进程间协议；宿主第一次启动约多 50–100 ms，只在第一次连接时发生；打包时多一个文件。
- **B. SFTP 退回 ssh2（WinCNG）：** exe 约 6.75 MB，冷启动大约慢 8–10 ms（按体积比例估算，未单独测）。
  - 代价：不支持带口令的私钥，也不支持 ed25519 / ECDSA 密钥（这正是当初改用 russh 的原因）。
- **C. 接受现状：** 把冷启动预算放宽到约 170 ms，或者等 M10 再统一优化体积（如 `opt-level="z"`、LTO/codegen-units 的设置、去掉 native-tls 换成 SChannel 直调）。

**推荐：** A。若 M8 内不想加进程，就先 C，把 A 放进 M10 / 正式版前。

**被阻塞的事：** 不阻塞后续步骤。M8.5 按 C（现状）完成并记录数字。今晚不做 A 或 B。

**已决定（用户，2026-12-04）：** 选 C——远程代码留在主 exe 里。冷启动预算改为热启动 ≤ 200 ms（中位数），开机后第一次打开 ≤ 1 秒。以后哪一步把热启动推过 200 ms，就改用方案 D：把远程代码挪进 `oriel_remote.dll`，首帧后几秒在后台静默加载。
