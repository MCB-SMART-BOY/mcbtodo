# 在一处发布核心、桌面和 Android

准备好两个仓库的版本提交后，在核心仓库的 [Release mcbtodo](https://github.com/MCB-SMART-BOY/mcbtodo/actions/workflows/ship.yml) 选择 `main` 和 `publish`，点一次 **Run workflow**。同一次运行会生成计划、等待 `release` 环境审批，再由 GitHub 托管运行器执行 `cargo xtask ship` 直至公开回读完成。日常发布无需在本机打标签、运行命令或保持电脑在线。

## 从 GitHub Actions 操作

1. 在核心仓库的 `main` 和配套桌面检出中准备新版本。更新核心工作区、单独定版的 crate、SDK 与投影样例。桌面 `Cargo.toml` 必须精确指定这版 SDK。同步 Android 版本、递增的版本码、签名身份检查及第三方通知。检查[发行准备](../.agents/workflows/release.md)，提前评审所有第三方依赖变化。
   桌面通常使用 `main`。若新 SDK 尚未上架，把版本、Android 和文档的改动合成桌面 `main` 上的一个提交，推到 `release/v0.17.2` 这样的分支。保留上次真实的注册表摘要和核心样例。工具会在操作前核对分支尖端、唯一父提交和主线。SDK 发布后，桌面候选与自动生成的锁、样例一起快进主线，再执行完整 CI。
2. 选择 `publish`。两边都从 `main` 发布时，其他输入可留空。使用上述候选分支时勾选 `staged_desktop` 并填 `desktop_version`，如 `0.17.2`。版本框只核对版本，省略 `v`。首次发布留空 `confirm` 和 `coordinator`。
3. 等 `inspect` 完成，在本次运行的摘要核对核心和桌面提交链接、版本、包顺序与四个标签。确认后选择 **Review deployments**，批准 `release`。发布任务按计划锁定的提交号检出，重新核对远端。只有锁文件和核心样例等指定的配套变化可以由工具生成。计划缺失、冲突或已有同名标签时，普通新发布会在申请审批前停止。
4. 在运行摘要查看各平台任务与公开回执。`ship-plan-运行号-尝试次数` 保存本次新发布的计划，`ship-运行号-尝试次数` 中的 `receipt.jsonl` 保存发布回执。只有最终 `complete` 回执和成功的发布作业共同表示完成。

单独选择 `plan` 可以预览，选择 `audit` 可以按已发布标签核对当前公开件。两者都不需要发布审批。`audit` 覆盖当前 AUR 头与 Android 签名检查所支持的组合，历史版本请查当时的回执。

## 首次配置

在核心仓库创建 `release` 环境，只允许受信任的 `main` 部署，按项目需要设置审批人。`plan` 和 `audit` 不读取此环境。发布任务在构建并测试协调程序后才将下列配置传给发布步骤。密钥不可放入工作流输入、命令参数或仓库文件。

| 环境中的名称 | 配置 |
| --- | --- |
| `RELEASE_TOKEN` | Secret。限核心和桌面两仓，Contents 与 Actions 读写。用于快进主线、创建标签、管理发行件、派发并读取工作流。发布步骤映射到 `GH_TOKEN`，以便标签推送能[触发下游构建](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/trigger-a-workflow)。日常发布无需 Workflows 写权限或个人 SSH 密钥。 |
| `CARGO_REGISTRY_TOKEN` | Secret。可向 crates.io 发布清单内各包的令牌，发布前检查所有者和有效期。 |
| `ANDROID_KEYSTORE_B64`、`ANDROID_KEY_ALIAS`、`ANDROID_STORE_PASSWORD`、`ANDROID_KEY_PASSWORD` | 四个 Secret。原生产签名库的 Base64、别名及两个口令。签名证书必须匹配已审核的发行身份。 |
| `AUR_SSH_KEY` | Secret。可非交互推送四个 AUR 包的专用 SSH 私钥，保留换行。 |
| `AUR_KNOWN_HOSTS` | 环境变量。用独立可信渠道核对过的 `aur.archlinux.org` 主机公钥行，按 OpenSSH known_hosts 格式填写。 |

## 自动处理的顺序

- **核心和 crates.io**　核对源码、授权、签名身份和已有版本。核心 CI 通过后，一次推送 `v<核心版本>` 和 `android-v<桌面版本>` 两个注释标签。等两个标签的 Android 检查和发行准备通过，校验源码归档、Linux、Windows 和 SDK。按依赖顺序核对已发布包，逐个预演、上传新包并回读。通过后公开核心发行页。
- **桌面**　根据真实核心归档和 SDK 生成 `tests/core-release.json` 与五份 Cargo 锁的必要更新。出现额外第三方变更就停止。桌面主线 CI 通过后，同样一次推送 `v<桌面版本>` 和 `android-v<桌面版本>`，等待构建、核对归档、发布桌面 crate 与发行页。
- **Linux 和 Windows**　组合验证 x86_64、ARM64 的 DEB 和 RPM。由 Windows 工作流生成核心与桌面的双架构 MSIX、签名证书和来源记录，分别附加到两仓，再从公开地址进行安装验收。当前使用自签名证书。保留旧版 MSI 附件，新流程不再生成 MSI。
- **Android**　确认两仓 Android 标签、七份锁、生产签名和双 ABI。把签名 APK 放到临时草稿，交给 GitHub 托管的 API 35 设备执行安装与恢复检查。通过后向桌面发行页追加同一 APK、来源和校验表，再清理已核对的临时草稿。
- **AUR 和收尾**　从公开发行件生成 `mcbtodo`、`mcbtodo-bin`、`mcbtodo-desktop` 和 `mcbtodo-desktop-bin` 的配方。核对后逐仓快进并匿名回读。公开审计通过后，仅把核心两份 `PKGBUILD` 和两份 `.SRCINFO` 的必要变化同步回核心主线并等待 CI，原有标签保持不动。

## 下载与校验

每个发行页只有一张「平台 / 下载」表。Windows 用户选 MSIX。Linux 安装桌面时，按架构和包格式选择同一行的核心和桌面包。旧版 0.12.4 与 0.17.0 仍保留已有的 MSI。点页末的「SHA-256 校验清单」，按文件名查找摘要。

每个仓库、每个版本只保留一个 `SHA256SUMS.json` 作为校验附件。`sha256` 将下载文件名映射到摘要，`records` 通过原文件名保存各平台的构建来源及已有的 WinGet 清单。记录中的 `data`、`ending` 和 `sha256` 用于还原并核对构建时的精确字节。查看单条记录时可用 `jq '.records["provenance-windows-msix.json"].data' SHA256SUMS.json`，请勿将重新排版的输出当作原始构建文件。

`ship publish` 在两仓公开检查通过后生成清单，再下载比对，更新发行说明，按原 ID 移除已收录的散件。若网站返回的文件、摘要或正文不一致，先停止写入核对。`ship audit` 读取公开文件，独立核对程序、包和来源，不依赖维护者本机的备份。

## 中断后继续

各仓库的写入独立生效。已上传的 crate 无法用新文件覆盖。先查看最后一条回执和对应远端状态，遇到托管作业失败先在原运行中重跑失败作业。若上传结果不明，先从远端读取同一版本、附件或提交。在原发布运行里选择 **Re-run failed jobs**，沿用已通过的计划。确需另起一次恢复时，保留原版本和分支选项，在 `confirm` 填入原计划 `Confirmation` 中完整的 `CORE_SHA:DESKTOP_SHA`。不要为了重试新建标签或改用新提交号。

每个仓库都在源码仍是主线时用 [`git push --atomic`](https://git-scm.com/docs/git-push#Documentation/git-push.txt---atomic) 提交一对标签。推送即使中断，也先回读两枚注释标签的对象和目标提交。只有两枚都匹配才继续。缺一枚、来源不明或提交不符时停止核对。Android 签名阶段只复查标签，后续修复 `ship.yml` 也无需向含旧工作流的提交补推标签。

只有核心版本标签已建立、且原发布工具本身必须修复时，才填写 `coordinator`。确认原任务已结束，逐笔审阅从标签到核心 `main` 的改动，等待修复的 CI 通过。用修复后的 `main` 重新发起一次 `publish`，保留原 `confirm`、版本和桌面分支选项，把修复后的完整提交号填入 `coordinator`。本机对应参数为 `--coordinator`。常规发布和网络中断重跑均留空。

修复历史必须是线性的，只可新增或修改 `xtask/src/ship.rs`、`xtask/src/ship/` 下的 Rust 文件、`.github/workflows/ship.yml` 和本说明。工具会检查每次提交、原注释标签和两次主线 CI。发布内容与 Android 标签继续使用已确认的源码。已有的同输入平台任务会复用，新增任务在修复后的主线上运行，最后的配方提交也接在这条主线上。

创建发行草稿时只引用已存在的标签，并在请求前后核对它指向已确认的提交。不要再传 `target_commitish`。修复发布工作流后，旧提交与主线的工作流文件不同，给已有标签重复指定旧提交会触发 [GitHub 的工作流写权限检查](https://docs.github.com/en/rest/releases/releases#create-a-release)。

工具重新读取包索引、下载内容、Git 引用和工作流记录。已有内容相符就继续，发现不同字节、意外提交、重复运行或无法确认的来源就停止。此时保留证据处理冲突。

## 本机使用

两个完整检出默认并排放在 `mcbtodo` 和 `mcbtodo-desktop`，也可以用 `--desktop` 指定桌面目录。在核心仓库运行以下命令。

```sh
cargo xtask ship plan
cargo xtask ship audit --core-version 0.12.6 --desktop-version 0.17.2
```

正式执行使用 `cargo xtask ship publish --confirm "$CONFIRM"`。本机把 `RELEASE_TOKEN` 映射到 `GH_TOKEN`，其余变量同表。`--report` 可指定两仓以外尚不存在的 JSON Lines 文件，父目录须存在。计划和发布要求干净检出。工具在临时副本中生成配套提交，完成后本机检出可能落后于远端。

本机完整流程使用 Linux、最新 Rust stable、Git、已认证的 GitHub CLI、Linux 归档及打包工具、makepkg、JDK、Android SDK 和 NDK。工具版本与安装命令见[工作流](../.github/workflows/ship.yml)。建议使用 GitHub 托管环境完成跨平台发布。
