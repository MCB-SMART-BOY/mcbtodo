# 配置、路径与键位

## 单根工作区与桌面设置

在桌面按 `Ctrl+,` 打开[设置](gui-daily.md#打开桌面设置)，按 `Ctrl+F` 搜索。以下内容在设备上独立保存，不随单根备份迁移。

| 本机 `~/.mcbtodo/state/` 下的文件 | 用途 |
| --- | --- |
| `desktop-preferences` | 主题和会话的设备默认值 |
| `prefs-*.json` | 当前用户、工作区世代、父子范围和对话对个别偏好的覆盖。恢复继承不会改变上级 |
| `services-*.json` | 每个用户、工作区世代和原生程序的具名本机服务与默认选择。个人凭据留在原程序 |
| `agent-access-*.json` | 当前用户在当前工作区世代和范围下的本机限制。工作区授权由工作区另行保存 |
| `chats-*.json` | 对话记录、模型提示和原生上下文标识 |

切换工作区、恢复备份或更换设备后，请先核对[连接和权限](scope-shell.md#限制本机-agent)。仅在需要时重新连接。记录设置或查找模型不会提交日程变更。

## Markdown 工作台偏好

在 TUI 输入 `:settings`，按 `Tab` 切换字段，`Enter` 保存，`Esc` 放弃。先设时区再核对日程。默认 UTC 与本地日期可能不同。下例是 `~/.config/mcbtodo/config.toml` 的最小配置。

```toml
timezone = "Asia/Shanghai"
home_view = "restore_last_view"
```

| 修改项 | 生效时间 |
| --- | --- |
| 主题和单键绑定 | 保存后立即生效。非空 `NO_COLOR` 会让当前会话保持单色 |
| 时区和首页 | 下次打开。`--timezone` 仅覆盖当次会话 |
| Worker 槽位 | 重启 Daemon 后生效。命令行 `--worker-slots` 优先 |

选择恢复上次视图时，正常退出会记录位置。记录不可读时回到月历。终端空间不足时，月历用日期列表保持选中日期可见。

## Markdown 工作台的数据位置

| 位置 | 用途 |
| --- | --- |
| `~/.config/mcbtodo/config.toml` | 用户偏好。`timezone` 默认 `UTC`，`home_view` 可设为 `month`（默认）或 `restore_last_view`，`tui_theme` 可设为 `default`、`high-contrast` 或 `monochrome`。Linux 上的 `worker_slots` 是 1 到 4 之间的整数，默认 1。 |
| `~/.config/mcbtodo/agents.toml` | 可选的工作流 Agent 策略。每条授权绑定能力和发布摘要。 |
| `~/.config/mcbtodo/codex.toml` | 可选 Codex Provider 配置。包含受保护的可执行路径、能力、指令和输出 schema。 |
| `~/.config/mcbtodo/keymap.toml` | 可选 TUI 键位配置（支持旧版 `[keys]` 单键覆盖、新版 `[keys.normal]`/`[keys.select]` 模态与上下文键序列及 `palette` 开关）。未创建时使用内置默认键位。 |
| `~/.config/mcbtodo/saved-views.toml` | 保存的 WorkItem 查询视图，见[视图操作](workitem-query.md#saved-views) |
| `~/.mcbtodo/vault/` | 默认 Vault，存放可直接编辑的 Markdown。 |
| `~/.mcbtodo/vault/.mcbtodo-vault.json` | 显式初始化并持久化的 Vault 身份，供只读投影快照导出使用。不根据目录路径生成。 |
| `~/.mcbtodo/state/` | 计时和工作流 SQLite 状态、提案队列、工作流 revision 快照、进程锁与 Unix socket。工作流产物保存在工作流 SQLite 状态中。 |
| `~/.mcbtodo/cache/agents/` | 由 `xtask` 生成的 AI 上下文与固定摘要的下载缓存。 |

`init` 可重复运行，现有配置文件会保留。
这些路径固定相对于用户 home。当前版本不读取 `XDG_CONFIG_HOME` 或 `XDG_DATA_HOME` 进行重定位。

在 Unix 上，配置读取逐层打开 `.config`、`mcbtodo` 和配置文件，拒绝符号链接、非当前用户属主以及允许组或其他用户写入的权限。普通偏好和键位文件有 1 MiB 上限，Agent 策略和 Codex 配置有 64 KiB 上限。普通偏好还要求应用配置目录为私有目录。

## Markdown 工作台的保存冲突与错误配置

- 每次打开设置都会读取磁盘。若原文连注释都没变，未调整的偏好会保留原文件。修改字段后保存会重写 TOML，可能丢失注释和排版。
- 其他编辑器写过文件时，先复制仍需要的草稿，再按 `F5` 放弃草稿、读取新版本。显式 `--vault` 也使用本用户的配置。
- 启动时如果文件可读但无效，设置页会显示默认草稿。按 `Esc` 退出并保留原文，或核对后按 `Enter` 替换整份文件。运行中读取失败可以先排查权限再按 `F5`。

## 工作流 Agent 端点和路由

在 Markdown 工作台的设置中按 `F3` 打开 Agents，查看已配置的 Provider、默认路由和授权条数。在 Linux 上，如果已配置多个 Provider，用 `↑` / `↓` 选择，按 `Enter` 保存为默认路由。页面会提示此操作将重定向的授权条数。没有指定 Provider 的授权会跟随默认路由，带有 Provider 的授权继续使用指定路由。

选中已配置的 Provider 后按 `F6` 可编辑其端点。路径相对于 `~/.mcbtodo/`，例如 Unix socket 的 `state/agent.sock` 或 stdio Agent 插件的 `bin/my-agent`。`Delete` 清空，`Enter` 保存，`F5` 重读，`Esc` 取消。在 `agents.toml` 中增删 Provider 和 revision 授权。参见 [Agent 适配器](agent-adapter.md)。

在 Linux 上，从 Agents 页按 `F4` 可编辑 `codex.toml` 中的可执行路径、能力名、指令和输出字段。用 `Tab` 或方向键切换字段，`Delete` 清空当前字段，`Enter` 保存，`F5` 重读当前页，`Esc` 取消编辑。输出字段可写成 `title=string, count=integer`。新路由、端点和 Codex 参数在下一次执行尝试中读取。本地安装诊断由 `mcbtodo doctor --json` 提供。

## 自定义键位

设置中按 `F2` 打开键位页。旧版 `[keys]` 单键配置可直接在页内编辑，用方向键或 `Tab` 选择动作，直接按下要绑定的字符键，`Delete` 恢复该动作的默认键位，`Enter` 保存并即时应用，`Esc` 放弃键位草稿并返回设置。当 `keymap.toml` 使用新版模态表（`[keys.normal]`、`[keys.select]` 或上下文子表）时，键位页会显示只读提示并禁止覆盖写回，避免丢失多键序列和上下文覆盖。手工编辑 `keymap.toml` 后可在键位页按 `F5` 原地重读并即时生效。

如果手工修改的 `keymap.toml` 无效或存在冲突（例如前缀冲突、重复绑定、占用保留键、配置受保护的 `keys.insert`/`keys.command` 或未知命令 ID），TUI 会拒绝整份文件、提示并使用默认键位启动。进入设置 `F2` 键位页会显示具体诊断信息，并从默认键位开始草稿。按 `Esc` 保留原文件不变，按 `Enter` 可显式替换为默认配置。文件无法读取时，键位页会显示错误，恢复访问后可按 `F5` 重试。

### 单键绑定

编辑 `~/.config/mcbtodo/keymap.toml`。以下两种格式任选其一。要关闭命令面板时把 `palette` 设置为 `false`。

```toml
palette = true

[keys]
quit = "Q"
move_left = "H"
move_down = "J"
move_up = "K"
move_right = "L"
view_month = "1"
view_week = "2"
view_day = "3"
view_agenda = "4"
view_outline = "5"
view_graph = "6"
view_workflow = "7"
```

旧版每个动作接受单个可打印字符，大小写分别绑定。视图键的作用域为 `Space u` 菜单，未分配给其他动作的原默认键仍保留为别名。

### 模态序列

使用 `[keys.normal]`、`[keys.select]` 及其上下文子表（`month`、`week`、`day`、`agenda`、`outline`、`graph`、`timeline`、`workflow`、`inbox`、`space`、`views`、`create`、`time`、`proposal-list`、`proposal-detail`、`work-query`、`saved-views`），值为共享 Command Registry 的稳定 `CommandId`。每个绑定支持 1 至 8 个以空格分隔的按键（空格写 `Space`，亦支持 `Enter`、`Tab`、方向键、`Home`、`End`、`PageUp`、`PageDown`、`F1`–`F12` 及单个 Unicode 可打印字符）。

```toml
palette = true

[keys.normal]
"z w" = "view.week"
"z d" = "view.day"
"z m" = "view.month"
"帮" = "help.open"

[keys.normal.space]
o = "menu.views"

[keys.normal.outline]
C = "work.complete"

[keys.select.month]
"z w" = "view.agenda"
```

### 作用域与冲突

- **Normal / Select** `Select`（日历日期区间选择或 Graph 节点多选）先继承同一作用域的 `Normal` 有效映射，再叠加 `[keys.select]` 与 `[keys.select.<上下文>]`。同层支持互换任意两个命令的键位（例如互换 `q` 与 `r`）。按下多键序列前缀时底栏实时提示可用后续键，按 `Esc` 取消当前序列，输入未绑定后续键则提示 `Unbound sequence ...` 且不误触发其他命令。
- **Insert / Command** 表单（创建表单、Deadline、TimeBlock、Settings、WorkItem 编辑）、搜索挑选器（`/`、Inbox Project 挑选器）、确认对话（Graph/Workflow/Batch 确认、提案确认）以及 `:` 命令行各自保留局部输入状态。配置 `[keys.insert]` 或 `[keys.command]` 会被拒绝并提示由文本输入组件独占。
- **保留键与冲突诊断** `Ctrl+C` 始终退出，`Esc`、`F4`、`F5`、方向键及各视图固定操作键（如 Day/Agenda/Outline 的 `g`、Graph 的 `x`/`a`/`d`、Inbox 的 `t`、Workflow 的 `n`/`w`/`H`/`L`、提案面板导航键）受保护。前缀冲突、同层重复键或重复命令、未知模式/上下文/命令及越界序列都会在加载时给出明确诊断并回退到默认键位。
- **命令 Palette 与上下文菜单** 按 `F5` 打开可搜索的 Command Palette（可在 `keymap.toml` 顶层设 `palette = false` 关闭），按 `F4` 打开当前上下文动作菜单（提案列表/详情及 Outline 选中 WorkItem）。两者与 Space 菜单、快捷键、`:` 命令行及动态帮助（`?`）共用同一份命令描述符、可用性判断和实时键位投影，并在执行前复验焦点与显示快照。

### 从单键表换到模态表

| 旧版 `[keys]` 键名 | 新版目标表 | 稳定 `CommandId` |
| --- | --- | --- |
| `quit` / `reload` / `edit` / `help` | `[keys.normal]` | `app.quit` / `workspace.reload` / `document.edit` / `help.open` |
| `move_left` / `move_down` / `move_up` / `move_right` | `[keys.normal]` | `navigation.left` / `navigation.down` / `navigation.up` / `navigation.right` |
| `select` / `space` / `command` / `picker` | `[keys.normal]` | `mode.select` / `menu.space` / `command.open` / `picker.search` |
| `view_month` / `view_week` / `view_day` / `view_agenda` | `[keys.normal.views]`（或 `[keys.normal]`） | `view.month` / `view.week` / `view.day` / `view.agenda` |
| `view_outline` / `view_graph` / `view_timeline` / `view_workflow` | `[keys.normal.views]`（或 `[keys.normal]`） | `view.outline` / `view.graph` / `view.timeline` / `view.workflow` |

[返回文档目录](README.md)
