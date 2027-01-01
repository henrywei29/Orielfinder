# v2 发布流程（OrielFolder 2.x）

> 适用：`rewrite/v2` 上的 Rust 版 OrielFolder（Inno Setup 普通安装程序 + GitHub Releases 一键更新）。
> 旧版 MSIX 流程（`package-oriel.ps1`、makeappx）只属于 `legacy/v1/`，v2 不用。
> 本文只写操作说明。第一次按它发布的是 2.0.0（2026-12-16，未签名，见第 8 节"空指纹模式"）。
> 最后核对代码：2026-12-16，2.0.0 发布（`tools/build-release.ps1` 首次加入）。

---

## 0. 先决条件：Dev / 正式版边界（必读）

- 默认一切只做 Dev（`OrielFolderDev`，详见 [dev-release-boundary.md](./dev-release-boundary.md)）。
  只有用户**当前这条消息**明说"放进正式版本"或"输出exe"时，才允许做本文第 3 步及以后的步骤。
  这句授权只对当次发布有效，不能沿用到下一次。
- 两个身份完全分开，互不覆盖（`tools/build-support/identity-map.ps1`，`crates/oriel-core/src/identity.rs`）：

  | | Dev | 正式版 |
  |---|---|---|
  | 主程序 | `OrielFolderDev.exe` | `OrielFolder.exe` |
  | 附带程序 | `OrielFolderDev.Thumbs/PdfHost/OfficeHost.exe` | `OrielFolder.Thumbs/PdfHost/OfficeHost.exe` |
  | 数据目录 | `%LOCALAPPDATA%\OrielFolderDev` | `%LOCALAPPDATA%\OrielFolder` |
  | Inno AppId（永远不能改） | `0CB0E605-C65B-4C45-B4CC-30759391575C` | `C0DC1E62-1BE8-43CD-AE5D-4ACAC85F009F` |
  | 编译开关 | 默认 | `--features release`（`oriel-app` 的 `release` feature 会传给 core/ui/render） |
  | 更新地址 | 只接受环境变量 `ORIEL_TEST_UPDATE_URL=http://127.0.0.1:<端口>/…` | 写死的 `build_info::RELEASE_UPDATE_URL`，不读环境变量 |

- Agent 绝不做的事（即使用户授权了"输出exe"）：
  - 碰签名证书、私钥或签名命令。签名由用户本人完成。
  - 推送 `main`。
  - 修改或卸载用户机器上已经装好的正式版。
  - 读写真实的 `%LOCALAPPDATA%\OrielFolder`。
- 当前代码状态：`tools/build-installer.ps1 -Identity Release` 仍然直接报错
  （"正式版安装包须用户明说'输出exe'"）；`tools/build-dev.ps1` 不接受参数，也禁止 release feature。
  正式版只用 `tools/build-release.ps1`（2.0.0 发布时加入，第 3、4 步）。

---

## 1. 改版本号

1. 只改一处：根目录 `Cargo.toml` 的 `[workspace.package] version = "X.Y.Z"`。
   各 crate 都继承这个版本；VERSIONINFO 和 `build_info::VERSION` 都从这里来。
   - 格式是 `major.minor.patch`，每段在 0..65535 之间（Inno 和 `make-update-manifest.ps1` 都会检查）。
   - 版本只能往上走。安装程序在静默模式下默认拒绝降级，只有加 `/ALLOWDOWNGRADE` 才放行，
     而且应用内更新拼出的命令行里会剔除这个开关。
2. 运行 `cargo update -w --offline` 刷新 `Cargo.lock` 里本仓库各 crate 的版本，
   再运行 `powershell -File tools\print-version.ps1`，确认输出就是 `X.Y.Z`。
3. 写更新说明：一个 JSON 文件，至少要有非空的 `"en"`，可以加 `"zh-CN"` 等。每种语言最多 4000 个字符，
   控制字符和双向文字控制符会被去掉。建议放在 `D:\project\Orielfolder\work\releases\release-X.Y.Z\notes.json`。
4. 版本号改动按正常流程提交到 `rewrite/v2`（或发布分支），不提交到 `main`。

## 2. 完整检查

```powershell
powershell -ExecutionPolicy Bypass -File D:\project\Orielfolder\oriel-v2\tools\check.ps1
```

`tools/check.ps1` 依次跑这些，必须全部通过：

- `cargo fmt --check`
- `clippy -D warnings`
- `cargo test --workspace`
- `cargo check -p oriel-app --features release`
- 三个附带程序的 release feature 检查
- `oriel-core --features release` 的单元测试

另外，对照里程碑验收清单（M10.7 总验收、`m10-checklist.md`），确认人工清单上没有未关闭的阻断项。

## 3. 正式身份构建（需要"输出exe"授权）

脚本：`tools/build-release.ps1`（只构建正式身份，从不运行产物；第 3、4 步都由它完成）。

```powershell
powershell -ExecutionPolicy Bypass -File D:\project\Orielfolder\oriel-v2\tools\build-release.ps1
```

- 默认输出 `D:\project\Orielfolder\work\releases\release-<版本>\out\`；`-OutputDir` 只接受 `D:\project\Orielfolder\work\releases\` 下的目录。
- `-Rehearsal`：构建输入不干净时也能出包，但只写到同级的 `rehearsal\`，首尾打印"演练包，不可发布"，
  嵌入的 git 哈希不强制等于 HEAD。演练包**绝不上传**。
- Cargo 产物放在 `D:\project\Orielfolder\work\releases\release-<版本>\tmp\release-target`，不覆盖 `build\oriel-target` 下同名的 Dev 文件。

它依次做下面这些：

1. 检查构建输入干净：`git status --porcelain --untracked-files=all -- Cargo.toml Cargo.lock .cargo
   rust-toolchain.toml crates tools assets vendor build.rs` 必须为空（`.trellis/`、`docs/`、`skills-lock.json`
   不是构建输入，不算）；版本号和 `print-version.ps1` 一致；`RELEASE_SIGNER_FINGERPRINTS` 为空时打印提示
   "本版本不签名；一键更新只靠 GitHub HTTPS + update.json 的 SHA-256"（见第 8 节）。打包前再查一次，
   HEAD 在构建过程中变了就报错；主程序里嵌入的 9 位 git 哈希必须等于 HEAD。
2. 构建：
   `cargo build --release --locked --offline -p oriel-app -p oriel-thumbhost -p oriel-pdfhost -p oriel-officehost --features release`
   （注意各 crate 的 feature 名，参照 `check.ps1` 里的写法）。
   - `.cargo/config.toml` 已经开启 `+crt-static`，产物不依赖 VC++ 运行库。
3. 按 `identity-map.ps1` 的 `Release` 列重命名四个可执行文件，并检查 VERSIONINFO：
   - FileVersion 和 ProductVersion 都是 `X.Y.Z.0`；
   - ProductName 是 `OrielFolder`；
   - OriginalFilename 等于正式版文件名。
   照抄 `build-installer.ps1` 里现成的检查即可。
4. 把载荷暂存到专门的目录（例如 `build\installer\release\payload`）：
   - 四个可执行文件；
   - `pdfium.dll`、`otterzip_ffi.dll`；
   - `assets\SHA256SUMS` 里列出的 fonts / iconpacks / product-icons / licenses，以及
     `Licenses\UNRAR-LICENSE.txt`；
   - 生成的 `install-manifest.txt`。
   清理暂存目录前，同样要拒绝重解析点（与 Dev 脚本一致）。

## 4. 生成正式版 Inno 安装程序（需要"输出exe"授权）

- 安装脚本已经有正式身份分支：`tools/installer/OrielFolder.iss` 里的 `#elif Identity == "Release"`。
  这个分支使用真实的互斥体和 Hub 类名、`Software\Classes`，以及正式 AppId。
  它**从未实际编译过**，第一次使用要连同第 9 节的冒烟测试一起验证。
- 编译时传入的参数与 `build-installer.ps1` 相同，只是值换成 `identity-map.ps1` 的 Release 列，并且：
  - 传 `/DIdentity=Release`；
  - **不要**传 `DataRoot` / `TempRoot`（它们只用于 Dev 测试）。
- ISCC 位置：`D:\project\Orielfolder\.tools\InnoSetup\ISCC.exe`。脚本里保留 `--no-signing`，
  签名放在下一步由用户单独完成。
- 产物：`OrielFolder-X.Y.Z-x64-Setup.exe`，外加一个 `.sha256` 文件，放在 `D:\project\Orielfolder\work\releases\release-X.Y.Z\out\`。
  不放 `dist/`，也不放 C 盘。
- 安装程序的行为（M10.2 / M10.3 已经实现，发布时不需要改）：
  - 按用户安装，`PrivilegesRequired=lowest`，默认目录 `{autopf}\OrielFolder`。
  - `/CLOSEAPP`：确认后自动关闭主程序和所有附带程序。
  - `/UPDATE`：先把 `{app}` 备份到 `{app}.update-backup`，安装失败时自动还原。
  - 降级默认是"否"；静默模式下只有 `/ALLOWDOWNGRADE` 才放行。
  - 卸载默认清空全部数据，包括 v1 旧文件和 marked-files；加 `/KEEPUSERDATA` 时保留。

## 5. 签名（用户本人操作；2.0.0 起默认跳过）

- 用户 2026-12-16 决定（原话）："签名就不管了，让他显示非验证程序就好"。所以 `RELEASE_SIGNER_FINGERPRINTS`
  保持为空、不签名时，**跳过本节**，直接用第 4 步的产物做第 6 步（安全取舍见第 8 节"空指纹模式"）。
  以后如果改为签名，按本节和第 8 节操作。
- Agent 不碰证书、私钥和签名命令，只把要签的文件路径告诉用户。
- 用户用自己的代码签名证书，对**最终安装程序** `OrielFolder-X.Y.Z-x64-Setup.exe` 做 Authenticode 签名。
  建议四个 exe 也在打包前先签好。最好用 SHA-256 摘要，加时间戳。
- 签完以后，用户自己运行下面的命令核对签名，并算出叶证书指纹（第 8 节要用）：

  ```powershell
  $sig = Get-AuthenticodeSignature 'D:\project\Orielfolder\work\releases\release-X.Y.Z\out\OrielFolder-X.Y.Z-x64-Setup.exe'
  $sig.Status
  ([BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($sig.SignerCertificate.RawData)) -replace '-','').ToLowerInvariant()
  ```

- 自签证书也可以用：更新程序对 `CERT_E_UNTRUSTEDROOT` 不报失败，靠"证书指纹必须在名单里"兜底
  （`crates/oriel-shell/src/update/verify.rs`）。代价是用户手动安装时 SmartScreen 会提示未知发布者。
- **签名会改变文件内容。签完必须重新计算 SHA-256，第 6 步只能用签名后的文件。**

## 6. 生成更新清单 update.json

```powershell
powershell -ExecutionPolicy Bypass -File D:\project\Orielfolder\oriel-v2\tools\make-update-manifest.ps1 `
  -InstallerPath D:\project\Orielfolder\work\releases\release-X.Y.Z\out\OrielFolder-X.Y.Z-x64-Setup.exe `
  -Version X.Y.Z `
  -Url https://github.com/henrywei29/Orielfinder/releases/download/vX.Y.Z/OrielFolder-X.Y.Z-x64-Setup.exe `
  -NotesPath D:\project\Orielfolder\work\releases\release-X.Y.Z\notes.json `
  -OutputPath D:\project\Orielfolder\work\releases\release-X.Y.Z\out\update.json
```

- 脚本会检查：
  - URL 必须是 https，主机只能是 `github.com`、`objects.githubusercontent.com` 或
    `release-assets.githubusercontent.com`，端口只能是 443，不能带用户名。
  - 安装程序大小在 1 B 到 200 MB 之间；清单不超过 64 KB；更新说明必须有 `en`。
  - 生成后会把清单读回来自检，再原子写入。
- `-DevLoopback` 只用于 Dev 本地测试（`http://127.0.0.1:<端口>`），正式发布不要加。
- 清单里的 `version` 必须等于第 1 步的版本号，`sha256` 必须是**签名后**安装程序的哈希。

## 7. 发布到 GitHub Releases（需要用户批准，属于公开发布）

- **撰写版本介绍**。对照上一正式版到本次发布提交的实际改动和[共享登记表](../../bugs.md#修复记忆)，将本版包含、已验收且尚未在正式版发布的修复逐条写入 GitHub Release 正文的「问题修复」。用草稿说明用户遇到的现象、原因和解决方法，合并重复描述。待验收、已回退或未包含的改动不列为已修复。
- **不放全部代码变更链接**（用户规则，2026-12-31）。更新说明不放「查看全部代码变更 / Full changelog」这一行。所有版本都一样。
- **发布后回填**。核对线上正文后，在对应 BUG 明细的「已发布」字段记录版本号和 Release 链接，在变更记录中注明本版涉及的编号。
- 仓库：`henrywei29/Orielfinder`。tag 用 `vX.Y.Z`，打在发布用的那个提交上，不推 `main`。
- release 要附三个文件，文件名必须与第 6 步 URL 里的完全一致：
  1. `OrielFolder-X.Y.Z-x64-Setup.exe`（签名后的）；
  2. `update.json`；
  3. （可选）`OrielFolder-X.Y.Z-x64-Setup.exe.sha256`。
- 应用固定从 `https://github.com/henrywei29/Orielfinder/releases/latest/download/update.json` 取清单
  （`crates/oriel-core/src/build_info.rs` 里的 `RELEASE_UPDATE_URL`）。只有标成 **Latest**、
  并且**不是 pre-release** 的那个 release 会被老用户检测到。
  - 想先小范围试用：先发成 pre-release，或者先不附 `update.json`。
- 发布命令由用户执行，或者用户明确批准后由 agent 用 `gh release create` 执行。不要先发再问。

## 8. 怎样填写 `RELEASE_SIGNER_FINGERPRINTS`

- 位置：`crates/oriel-core/src/build_info.rs`

  ```rust
  pub const RELEASE_SIGNER_FINGERPRINTS: &[&str] = &[
      "<64 位小写十六进制：叶证书 DER 编码的 SHA-256>",
  ];
  ```

- 指纹就是第 5 节命令算出来的值，即签名证书本身（叶证书）DER 编码的 SHA-256。
  它**不是** `Thumbprint` 属性（那个是 SHA-1）。必须是 64 位十六进制，小写或大写都会被规范化。
  格式不对的指纹会让校验直接失败，任何证书都匹配不上。
- **这个值要在构建 X.Y.Z 之前填好、编译进去。** 正在运行的 X.Y.Z 用它去校验**下一个**版本的安装程序。
- **空指纹模式（2.0.0 起的默认，用户决定不签名）**：列表为空时，正式版的一键更新**不做 Authenticode
  签名者校验**（`signer_policy_for(true, &[], _) == Skip`，`crates/oriel-shell/src/update/verify.rs`），
  其余检查一项不少：
  - 清单只从写死的 `RELEASE_UPDATE_URL` 取（HTTPS、443、主机白名单 `github.com` /
    `objects.githubusercontent.com` / `release-assets.githubusercontent.com`），每一跳重定向都重新检查，
    不能降到 HTTP；正式版忽略所有 `ORIEL_TEST_*` 环境变量。
  - 下载时核对 Content-Length、实际字节数和 SHA-256；启动安装程序前，在只允许读共享的句柄上**再核对一次**
    大小和 SHA-256，一直持有到安装程序启动。
  - 只在清单版本严格大于当前版本时提供更新；应用内拼的命令行不含 `/ALLOWDOWNGRADE`。
  - "上次更新未完成"时点重试，不再直接用本地 `pending.json` 里记的路径和哈希，而是重新读 GitHub 清单
    （`update::can_reuse_pending_installer`）：没有签名兜底时，本地可写文件不能代替 HTTPS 清单。
  - **安全取舍**：安装包的完整性只靠 GitHub 的 HTTPS 和清单里的 SHA-256。谁能改这个仓库的 Release
    （拿到发布权限或 GitHub 账户），谁就能同时换掉安装包和 `update.json`，已安装的用户会照装不误；
    签名模式下还需要私钥，这一层在空指纹模式里没有。手动下载时 SmartScreen 会提示"未知发布者"。
    因此：GitHub 账户必须开两步验证、发布权限只给本人；发现异常立刻按第 10 节撤下 release。
  - 以后改为签名：只给安装包签名、指纹仍为空是不够的。要把指纹写进某个版本 X 并发布，装了 X 的用户
    才会对 X 之后的版本要求签名。从空指纹版本升到 X 的那一次，仍然只靠 HTTPS + SHA-256。
- 更换证书时，分两步走：
  1. 用旧证书签一个版本，指纹列表里**同时放新旧两个**；
  2. 下一个版本再换成新证书签名，并移除旧指纹。
  如果一步到位直接换证书，已安装的用户会因为签名者不受信任而一键更新失败，只能手动安装。
- 指纹是公开信息，可以提交到仓库。证书文件、私钥和密码绝不能进仓库。
- Dev 测试签名校验时，用环境变量 `ORIEL_TEST_UPDATE_SIGNERS=<指纹,指纹>`。正式版忽略这个环境变量。

## 9. 发布后验证

在**另一台机器或干净的测试账户**上做，不要在开发机上覆盖用户自己装的正式版。

1. 全新安装：从 Releases 下载 X.Y.Z 安装程序，手动安装。依次确认：
   - 程序能启动；
   - 关于页显示 `X.Y.Z (hash)`，并且**没有** `· Dev` 字样；
   - 数据写在 `%LOCALAPPDATA%\OrielFolder`。
2. 一键更新（第一次走这条路时一定要做）：
   - 装上一个旧的正式版（填了指纹的）；
   - 在关于页点"检查更新"，应当发现 X.Y.Z；
   - 点"安装"，应当依次完成下载、SHA-256 校验、签名者校验（空指纹模式跳过这一项），然后以 `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /CLOSEAPP /UPDATE /LOG=…` 启动安装程序；
   - 安装完成后自动重启到 X.Y.Z，用户设置、工作区和标记都保留。
   - 再检查一次 `{app}.update-backup` 已被清除。
3. 默认文件管理器（90 清单 10-052/053/054、11-034、14-015，用户 2026-12-16 决定在正式版上实机验证）：
   - 在设置里打开"设为默认文件管理器"；
   - 按 Win+E、双击桌面"此电脑"、从其他程序"在文件夹中显示"，都应打开 OrielFolder；
   - 关闭这个选项，或者卸载程序之后，资源管理器恢复正常，注册表不留残留。
   结果记入当次发布的检查记录。
4. 卸载：
   - 默认卸载会清空 `%LOCALAPPDATA%\OrielFolder`；
   - 用 `/KEEPUSERDATA` 卸载时数据保留；
   - 开始菜单项、关联项和跳转列表都被清理。
5. 崩溃信息（D5 / ADR-017）：只保存在本地数据目录 `%LOCALAPPDATA%\OrielFolder` 下的日志里，不接入 WER，
   不上传任何东西。发布说明里不要承诺自动收集崩溃。

## 10. 回滚

按影响从小到大：

1. **单台机器更新失败**：`/UPDATE` 模式下，安装程序会自动把 `{app}.update-backup` 还原回去，
   安装日志在 `/LOG=` 指定的位置。还原也失败时，让用户重新运行上一个版本的安装程序。
   上一版安装程序要保留在 Releases 上，不要删除；静默模式下需要加 `/ALLOWDOWNGRADE`。
2. **新版本有严重问题，要阻止更多人升级**：
   - 在 GitHub 上把出问题的 release 改成 pre-release，或者删掉它的 `update.json`，
     让 `releases/latest` 重新指向上一个好版本。
   - 已经升级的用户不会被自动降级（应用内更新拿掉了 `/ALLOWDOWNGRADE`）。他们只能手动用旧安装程序降级，
     或者等修复版 X.Y.(Z+1)。
   - **推荐做法是尽快发修复版**，版本号继续往上加，不要复用版本号。
3. **证书泄露或签错**：
   - 立刻撤下受影响的 release；
   - 换新证书，并发一个新版本，指纹列表里移除被泄露的指纹。
   - 在此之前已经安装、只认旧指纹的版本，仍会相信旧证书签的文件，所以要在发布说明里提醒用户手动更新。
4. 不要强推、改写已经发布的 tag。tag 和安装程序一旦公开，就视为不可变。

## 11. 每次发布的检查表

- [ ] 用户当前这条消息里有"放进正式版本"或"输出exe"
- [ ] `Cargo.toml` 版本号已改，`print-version.ps1` 输出一致，更新说明已写
- [ ] 按第 7 节核对本版修复清单，GitHub Release 正文已写明原因和解决方法，正式发布后回填[共享登记表](../../bugs.md)
- [ ] `tools/check.ps1` 全部通过；M10.7（或当次）的人工清单没有阻断项
- [ ] `RELEASE_SIGNER_FINGERPRINTS` 已填写，或者按用户决定保持为空（空指纹模式，见第 8 节）
- [ ] 正式身份构建通过，VERSIONINFO 检查通过
- [ ] Inno 正式安装程序已生成（在 `D:\project\Orielfolder\work\releases\release-X.Y.Z\out\`）
- [ ] 用户已签名，`Get-AuthenticodeSignature` 核对通过（不签名时跳过）
- [ ] 用最终上传的那个文件（签名的话用签名后的）生成 `update.json`
- [ ] 用户批准后发布到 GitHub Releases（Latest、非 pre-release），文件名与 URL 一致
- [ ] 在干净环境完成：全新安装、一键更新、默认文件管理器、卸载
- [ ] 上一版安装程序仍然留在 Releases 上，可以用来回滚
