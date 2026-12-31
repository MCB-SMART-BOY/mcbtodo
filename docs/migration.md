# 备份、迁移和恢复 Vault

**先[核对程序与工作区格式](compatibility.md#已有工作区)。** 下文使用 [mcbtodo 0.12.6](release-0.12.6.md)。核心 0.11.0 的正常 SQLite 工作区可以在停写备份后直接打开。更早格式先核对下表，仅对支持的旧库离线转换到新目录。客户端和服务统一使用 IPC 13，旧程序与旧库成套保留。Bash 演练以 Linux 为例。

Linux 和 Windows 均支持通过桌面和配套核心离线升级、备份及恢复单根 SQLite 工作区。先关闭所有使用该根的窗口，等私有核心子进程退出。Linux 上另停常驻服务。Windows 仅支持本机 NTFS 卷，源根、备份和新根都要选用本地路径。Markdown 备份和私有提案限 Unix。

| 目标 | 使用什么 | 能恢复什么 |
| --- | --- | --- |
| [升级旧 SQLite 工作区](#升级旧-sqlite-工作区) | `mcbtodo upgrade 源根 新根` | 一次性转换[支持的旧契约](release-0.12.md#可转换的-sqlite-工作区)，保留原库，在新目录接管 |
| [单根 SQLite 换机或恢复](#单根-sqlite-换机演练) | 默认根或 `--vault 路径` 创建备份，恢复到**新根目录** | 当前业务状态、历史、回执、所有引用的资源修订及未接纳的普通文件 |
| [Markdown 完成日志升级](exchange.md#离线升级-markdown-完成日志) | `mcbtodo --vault 目录 vault upgrade-completions` | 先在副本校验，再显式加 `--apply` 转换 v1、v2 和没有日志身份的早期 v3 |
| [默认 Markdown 工作区换机](#默认-markdown-工作区) | 默认库创建备份，恢复到**新 HOME** | 默认 Vault、日计划与撤回依据、视图、偏好、历史和工作流。设备授权单独处理 |
| 将一批 Task、WorkUnit 转成原生 WorkItem | 审阅迁移计划，再按 UUID 应用 | 事务保留原始字节。回退要先检查当前内容和引用 |
| 交给图工具分析或在两库之间转移工作 | [导出与交换](exchange.md) | 只包含所选格式明确支持的数据 |

## 升级旧 SQLite 工作区

先查[可转换的 SQLite 工作区](release-0.12.md#可转换的-sqlite-工作区)。程序依据清单、数据库的完整契约和持久历史判断。当前格式直接打开，未知格式停止处理。不要修改 `.mcb/manifest.toml` 来绕过检查。

`upgrade` 只接收工作区目录。持有 0.4.0 起受支持的单根 SQLite 备份时，可先用 `mcbtodo backup --verify 备份目录` 试恢复，再用 `mcbtodo restore 备份目录 新根` 在新目录转换和恢复。0.3.0、0.3.1 没有单根 SQLite 备份入口，需保留完整旧根和配套 WAL。Markdown 目录另按下方专节处理。

**升级前。** 用旧程序核对未决请求，记下已知回执、用户和授权名单。退出客户端，停掉旧 Daemon，暂停外部编辑、同步和数据库工具。用 systemd 管理时运行 `systemctl --user stop mcbtodo-daemon.service`，检查[用户服务的启动路径](../deploy/systemd/README.md)。在私有位置另存整个源根，包括隐藏的 `.mcb/`、主数据库、确认记录（如有）、仍存在的 WAL 和 `-shm`、资源和草稿。另存设备配置、状态和原程序。源根是包含 `.mcb/` 的那层目录。先保留原件，不要在原库上运行 SQLite 检查点、重建索引或修改清单。

**在桌面接管。** 先核对来源、新根和旧库冷备份路径。首次确认后才创建副本，冷备份未加密。核对转换报告、管理者和新世代后，再次确认切换。已存在的目标不会被覆盖。若其他窗口或 `workspace use` 已变更默认工作区，先核对当前选择和已生成的副本。连接失败可以保留副本供重试。

在 Linux 上，若关闭核对窗口后发现用户服务仍指向不兼容的旧库，先退出所有窗口并停服。用同版核心执行 `mcbtodo --vault 新副本 workspace head`，核对报告中的根和世代，再检查已知回执和接管人。确认后执行 `mcbtodo --vault 新副本 workspace use`，检查服务是否另有显式路径，再启动服务。不要重复升级或覆盖已经准备好的副本。

Windows 的 0.10.1 及更早版本没有单根 SQLite 备份命令。升级时保留原库中私有的 `.mcb` 及其 `owner.lock`。缺失锁文件时请核对原始目录和备份，不要手建空文件。跨平台迁移使用程序生成并验证过的 SQLite 备份，避免复制操作改变文件名或访问权限。

**命令行操作。** 以源目录所属的系统账号运行新版 CLI，不带 `MCB_SESSION`、`--scope`、`--vault` 或 `--timezone`。下面假设源根位于默认位置。请替换为实际路径，选择位于所有工作区之外、父目录已存在且目标尚不存在的新目录。命令只安装新根，保留本机原先的选择。若要指定新根的本机接管者，在 `upgrade` 命令后加 `--manager USER_ID`，目标必须是已有的有效根管理者。省略时沿用原本机绑定。没有绑定时，唯一的管理者自动接管，有多位管理者则须明确指定。

```bash
src="$HOME/.mcbtodo/vault"
dst="$HOME/.mcbtodo/upgraded-workspace"
mcbtodo upgrade "$src" "$dst" &&
  mcbtodo --vault "$dst" workspace head &&
  mcbtodo --vault "$dst" whoami &&
  mcbtodo --vault "$dst" user list &&
  mcbtodo --vault "$dst" grants &&
  mcbtodo --vault "$dst" session list
```

在 Windows PowerShell 中，进入存放配套核心的目录。以下命令假设源根在当前账户下的 `work-old`，执行前按实际情况替换。已有备份时直接使用第二组命令，核验成功才恢复。两个示例的目标都必须尚不存在。

```powershell
$dst = "$HOME\work-upgraded"
.\mcbtodo.exe upgrade "$HOME\work-old" $dst
if ($LASTEXITCODE -eq 0) {
    .\mcbtodo.exe --vault $dst workspace head
    .\mcbtodo.exe --vault $dst whoami
    .\mcbtodo.exe --vault $dst user list
    .\mcbtodo.exe --vault $dst grants
    .\mcbtodo.exe --vault $dst session list
}
```

```powershell
.\mcbtodo.exe backup --verify "$HOME\work-backup"
if ($LASTEXITCODE -eq 0) {
    .\mcbtodo.exe restore "$HOME\work-backup" "$HOME\work-restored"
}
```

**接管前核对。** 升级报告中的 `source` 是旧游标，`head` 是新游标，`revisions` 是已核对的资源修订数。根 UUID 不变，世代改变，序号增加一。原请求、提交、对象和事件的 UUID 保留。用已知 ID 核对工作、依赖、附件、事件和回执，尤其是最后一次完成和撤回。历史摘要会重新计算，旧回执中的游标摘要可能变化。

**权限和切换。** 原计划需要重新预览。旧会话关闭，普通授权撤销，根管理资格由转换后的[个人或团队授权](scope-authorization.md#旧工作区转换)推导。核对本机绑定与管理者名单后，可在桌面选择新根。Linux 上运行 `mcbtodo --vault "$dst" workspace use` 选中新根。检查显式指定的服务路径，再启动新服务。按需重新授权、按设备签发票据，票据文件放到工作区外。切换后做一次[新格式的可验证备份](#单根-sqlite-换机演练)。

**遇到错误时。**

- 0.3.0、0.3.1 的旧格式没有独立确认记录，转换要求配套 WAL。其余支持的旧格式须保留 `confirmed`，正常检查点后可以没有 WAL。若共享内存索引记录的尾部与副本重建的尾部不同，或无法确认最后一次提交，停止转换并保留原件。不要删掉索引或拼接其他副本的文件重试。所有文件共同回退到自洽旧状态时，转换器无法证明还有更晚的提交，需用已知回执或独立副本核对。
- 转换在持锁期间复制数据，并在私有暂存区校验历史、业务表和资源，重新打开成功后再发布。中断后目标尚不存在时可重试。若目标已经出现，先核对新根和回执，禁止覆盖。
- 保持旧写入端停用。新世代无法阻止另一台机器继续写入旧库。新根尚无后续写入时可停用新版，用配套旧程序和原库回退。已有新增提交时请保留两边，先核对差异。没有自动合并或反向转换。

## 先做一次可恢复的备份

在源机退出客户端、暂停外部编辑和同步，停止前台 Daemon 或运行 `systemctl --user stop mcbtodo-daemon.service`。使用工作区目录所属账号的本地环境，不带 `MCB_SESSION`、`--scope` 或 `--timezone`。备份未加密。选择自己控制的私有位置，目标父目录须存在，备份放在工作区外。传输整个备份目录，确保新机当前用户拥有副本且其他用户无权访问。核对来源后再运行 `mcbtodo backup --verify 路径`。如果清单和内容同时被替换，包内校验和无法证实来源。

### 单根 SQLite 换机演练

换机前记下当前服务名称、连接配置与本机限制。服务目录、设备侧限制、对话和界面偏好保存在工作区外。恢复到新世代后，首次向 Agent 发送前请重新核对本地配置。

以下用同一版本的 `mcbtodo` 和两个临时 HOME 模拟停服换机。需要 Bash 和 jq。只想备份实际的默认 SQLite 根时，停服后运行 `mcbtodo backup 新备份目录`。指定其他根时运行 `mcbtodo --vault 源根 backup 新备份目录`。`--verify` 与 `restore` 按备份清单识别格式，都不带 `--vault`。SQLite 备份和恢复的目的路径都必须**尚不存在**。无本机绑定且有多位管理者时，实际恢复须用 `mcbtodo restore 备份目录 新根 --manager USER_ID` 指定接管人。`backup --verify` 不改变本机绑定。

```bash
(
  set -eu
  umask 077
  unset MCB_SESSION
  trial=$(mktemp -d)
  printf '演练目录 %s\n' "$trial"
  mkdir "$trial/old" "$trial/new"
  export HOME="$trial/old" XDG_CONFIG_HOME="$trial/old/.config"
  src="$HOME/library"
  mcbtodo --vault "$src" workspace init 研发
  mcbtodo --vault "$src" workspace add 起草 > "$HOME/receipt.json"
  request=$(jq -er '.request_id' "$HOME/receipt.json")
  printf '仍在编辑\n' > "$src/草稿.md"
  mcbtodo --vault "$src" backup "$trial/backup" > "$HOME/snapshot.json"

  export HOME="$trial/new" XDG_CONFIG_HOME="$trial/new/.config"
  dst="$HOME/library"
  mcbtodo backup --verify "$trial/backup" > "$HOME/verified.json"
  cmp "$trial/old/snapshot.json" "$HOME/verified.json"
  mcbtodo restore "$trial/backup" "$dst" > "$HOME/installed.json"
  mcbtodo --vault "$dst" workspace head > "$HOME/head.json"
  jq -e --slurpfile verified "$HOME/verified.json" --slurpfile head "$HOME/head.json" '
    .snapshot == $verified[0] and .head == $head[0] and
    .head.root == .snapshot.cursor.root and .head.epoch != .snapshot.cursor.epoch and
    .head.seq == (.snapshot.cursor.seq + 1)' "$HOME/installed.json"
  mcbtodo --vault "$dst" workspace receipt "$request" > "$HOME/receipt.json"
  cmp "$trial/old/receipt.json" "$HOME/receipt.json"
  cmp "$src/草稿.md" "$dst/草稿.md"
  mcbtodo --vault "$dst" audit
)
```

**检查结果。** `--verify` 在临时区试恢复，核验 SQLite、历史决议、资源和工作文件，不安装可写根，输出源快照。`restore` 返回 `snapshot` 和 `head`。根和业务 ID 保留，恢复在原历史后追加一次决定，开启新世代。无变化请求也有原始回执，可用 `workspace receipt` 核对。旧请求不可重交，旧订阅需从新基线开始，旧计划重新预览。工作文件仍是草稿，不会修改任务或执行脚本。[备份清单与设备边界](storage-and-sync.md#工作区备份的范围)列出收录和排除项。

**实际接管。** 保留源机只读副本，确保原写入服务已停且不会随登录重新启动。新世代只能使旧请求在目标端失效，无法隔离另一台仍在运行的机器。核对备份时间之后的新增事实和外部效果，禁止旧端与新端同时工作。在新机选择目标根。Linux 上可运行 `mcbtodo serve --vault 目标根`，客户端选择同一路径。Windows 和历史 Mac 安装请先完成下列离线核对再打开桌面。用 `mcbtodo --vault 目标根 session list` 和 `mcbtodo --vault 目标根 grants` 核对旧会话已关闭、普通授权已撤销，检查根管理授权与成员，补做备份后发生的撤权，再按设备[重新签发](scope-authorization.md#同机跨账号与跨设备)。完成一项新工作后停服，再备份并试恢复一次。

**中断后。** 备份和恢复先写同级私有暂存区，再一次发布目录。目标不存在时可以原路径重试。若输出断开、同步报错或目标已出现，先对备份执行 `backup --verify`，或对恢复的根核对 `workspace head`、`audit` 和已知回执。禁止覆盖已有目标。保留原件，核实进程退出和正式副本有效后再处理遗留的 `.mcb-transfer-*` 目录。运行中 WAL 故障见[提交与重启](workspace-commit.md#怎样判断是否丢失提交)。

### 默认 Markdown 工作区

先处理[未完成的发布](recovery-daily.md)。当前[恢复入口](../apps/mcbtodo/src/backup.rs)只接受 `mcbtodo-backup-v2.json` 和 `data/` 这一组 Markdown 备份文件。[0.2.3](release-0.2.md) 生成的 `mcbtodo-backup-v1.json` 需要配套程序在隔离位置恢复，缺失的日计划、单项撤回、键位、保存的视图和 Codex 设置无法从旧包重建。原机还在时，先保留原件，再从完整工作区重新备份。

以下命令针对默认 Markdown 库，不指定 `--vault`。`trial` 下的目录用于演练，请把正式备份另存到可信介质。

```sh
umask 077
trial=$(mktemp -d "$HOME/mcb-check.XXXXXXXX")
mcbtodo backup "$trial/backup"
mcbtodo backup --verify "$trial/backup"
mcbtodo restore "$trial/backup" "$trial/restored"
HOME="$trial/restored" mcbtodo validate
HOME="$trial/restored" mcbtodo doctor
```

`--verify` 在系统临时目录执行完整恢复后清理，需要能容纳一份工作区。它检查文件清单、内容和导入流程，无法验证备份来源、桌面环境或远端服务。请保护整个备份目录，里面有原文、历史、脚本和配置，未加密。跨机复制后再核验一次。切勿把备份的 `data/` 当作 HOME 直接启动。

`restore` 第二个参数是新 HOME 的**最终路径**，父目录须存在，目标须为空或尚未创建。用该 HOME 启动同一构建的程序。日计划和撤回记录会绑定这里的库路径，事后另移目录需重新从备份恢复。现有非空用户目录不能原地合并。Linux 上请选短路径，路径过长会导致 Daemon 无法创建 Unix socket。正式启动还应检查 [已发布的 Workflow 快照如何校验](storage-and-sync.md#published-workflow-compatibility)。

### 恢复后核对什么

1. 查看 [迁移范围](storage-and-sync.md#工作区备份的范围)。`doctor` 应提示自动化暂停。Linux 上在独立终端用恢复后的 HOME 启动新版 `mcbtodo serve`，其他终端也使用同一 HOME。检查 `mcbtodo today`、`mcbtodo plan list`、`mcbtodo workflow runs` 和 `mcbtodo workflow revisions`。日常操作可用，重新查看计划才能获取新的确认凭据。
2. 核实旧机器已停止执行。按已知调度 ID 用 `mcbtodo workflow schedule inspect ID` 核对错过的运行和触发条件。需要时停用规则、取消排队的运行，查清结果未知的外部操作。启动自动化后，积压的事件和到期工作可能立即执行。检查 `worker_slots`、时区和端点。需要脚本时按[工作流说明](workflows.md)逐项重新授权。按[提供方设置](agent-adapter.md)审阅旧配置后再配置本机。
3. 确认接管时，停止恢复副本的 Daemon，在该 HOME 内运行 `mcbtodo resume-automation --confirm`，再启动服务。做演练可以一直保持暂停。旧版 Daemon 不识别暂停标记，请勿用它启动恢复后的目录。

### 中断和失败

备份与恢复先在目标同级的私有临时目录写入并同步，再发布整个目录。中断后目标仍空或不存在时可重试。目标已有内容时先核验或检查该副本，保留源目录和原包。强制终止可能留下 `.mcbtodo-backup-*`、`.mcbtodo-restore-*` 或临时区的 `.mcbtodo-verify-*`。只有确认对应进程已退出、正式副本可用后再清理遗留目录。请勿把残留文件混入新工作区。

未决日计划、库身份初始化前残留的旧作用域、损坏的工作流产物或缺失的待执行版本都会阻止备份。先保留原库和私有状态，核对归属与缺失文件。不要通过删除历史、修改清单来强行过检。若要退回旧程序，请还原升级前的独立副本。

## 判断能否迁移

下面的转换只适用于 Markdown 文件之间的迁移。导入单根 SQLite 仍是[目标架构](vault-architecture.md#现有-vault-的一次性迁移)。旧 Markdown 库可以同时包含 Task、WorkUnit 和原生 WorkItem。从仓库根目录复制[固定回归输入](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/tests/fixtures/vault)到临时目录后演练。检查自己的数据时，把 `vault` 设为上面的恢复副本，并使用实际时区。报告可能含完整正文和事件，按原库权限保管。

```sh
scratch=$(mktemp -d)
vault="$scratch/vault"
cp -R tests/fixtures/vault "$vault"
mcbtodo --vault "$vault" --timezone Asia/Shanghai vault coverage --json
mcbtodo --vault "$vault" --timezone Asia/Shanghai vault work-item migration-preview --json
mcbtodo --vault "$vault" --timezone Asia/Shanghai vault work-item migration-rehearsal --json
```

| 命令 | 看哪里 | 何时停下 |
| --- | --- | --- |
| `coverage` | 根身份、业务路径、忽略项、未支持项和错误 | 不通过时输出报告并返回 1。先查错位文档、链接和根声明 |
| `migration-preview` | 逐项映射、`blocked`、`workspace_checks_required` | 生成报告即可返回 0，仍须逐项排除阻塞 |
| `migration-rehearsal` | 临时副本切换、重读、回退结果 `switched` 和 `rolled_back` | 阻塞时返回 1。未核对的设备状态仍须检查，可配合同次备份的 `--workspace-snapshot` |

演练验证一次全库转换，不会切换原库或重放工作流。具体映射、周期模板和历史事件见 [Markdown 转换演练](vault-markdown.md)。

## 按 UUID 迁移选中的文档

先在恢复副本走完一轮。正式切换时，在真正的目标库上**重新生成并审阅**计划。选定同一 Vault、同一时区，计划放在库外。下面继续用 `trial` 下的副本。

```sh
vault="$trial/restored/.mcbtodo/vault"
mcbtodo --vault "$vault" --timezone Asia/Shanghai vault work-item reviewed-migration-preview --json > "$trial/reviewed.json"
```

按 UUID 核对源路径、修订、正文、目标字段和引用。`previewable` 只说明单项可预览。即使有 `blocked`，生成报告也可以返回 0。此处生成的 `reviewed.json` 才能交给 `migration-apply`。把占位符替换为审核过的编号，多项就重复传入 `--id`。

```sh
mcbtodo --vault "$vault" --timezone Asia/Shanghai vault work-item migration-apply \
  --plan "$trial/reviewed.json" --id WORK_ITEM_UUID
mcbtodo --vault "$vault" --timezone Asia/Shanghai validate
```

写入前会在锁内重新核对。保存返回的事务 UUID 和库内 `.mcbtodo-work-item-migrations/`。发现版本变化时重新审阅，勿手改计划绕过校验。

## 中断后选择一个方向

保持停写，先保留现场。以下两条命令**二选一**。第一条续跑，第二条请求回到原文。已编辑目标或回退后引用无效时需要人工核对。

```sh
mcbtodo --vault "$vault" --timezone Asia/Shanghai vault work-item migration-recover --transaction TRANSACTION_UUID
```

```sh
mcbtodo --vault "$vault" --timezone Asia/Shanghai vault work-item migration-recover --transaction TRANSACTION_UUID --rollback
```

恢复后重新运行 `validate` 和 `vault coverage --json`。核对完成再启动服务和外部同步。其他中断请按写入来源分流。

- [日常完成与撤回](recovery-daily.md)按业务回执核对。
- [`vault apply-plan`](vault-plans.md) 未完成时使用 `vault recover-plan`。
- [存储与同步](storage-and-sync.md#explicit-workitem-migration)记录正式迁移的批次约束与历史检查。

[返回文档目录](README.md)
