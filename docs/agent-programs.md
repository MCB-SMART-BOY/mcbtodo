# 接入本机 Agent

先确定这次要让程序看到什么。以工作区所有者身份在 Linux Desktop 中提问，可以直接使用自己的项目。给受托者下发任务时，先看[独立身份与单项委派](human-led-work.md)。这两种用法的权限不同。

## 以本人身份在项目里提问

1. 在自己的本机工作区打开会话，按 `Ctrl+L`，选择 Codex 或 OpenCode 和项目目录。核对程序、目录及当前会话。只选你信任的项目，程序可能读取其中的规则，使用现有配置、登录状态和工具。
2. 写清希望它做什么、哪些操作需要先问你。用「附上工作」、`@` 或技能入口逐项选取材料。检查要交给哪个程序、实际正文和目标，确认后手动发送。只想讨论时，先说明不要更改文件。
3. 根据项目和程序自身的配置核对工具请求。允许一次工具调用、采纳一份计划、确认一项工作完成分别决定。中途失联时先查看原会话和实际改动，保留未决请求号，避免把同一轮再发一次。
4. 切换接收方、工作区、项目目录或会话后重新核对。需要隔离连接时，点「改用受限连接…」，在设置中确认程序、模型和「受限模式」。

项目模式使用本机的工作目录、HOME 和 PATH，mcbtodo 不给这次启动加应用沙箱。Agent 自身的权限、审批及系统访问限制继续生效。发送时选了哪几项附件，不能限制程序通过账号原有权限另行读取的文件。勿把其他人的会话票据放进项目。程序可能联网或产生费用。

资料页 `Q` 和私人摘录中的单次正文问答需要受限连接。它们禁用工具，发送前后复核材料可见性，结果不写入会话。普通提问里显式选择材料，仍按该会话所选的程序处理。详见[资料来源](vault-sources.md)。

## 选择其他程序与入口

Linux 的 CLI、TUI 和 Desktop 可共享本机程序配置。上述项目选择不适用于独立终端、后台执行、`mcbtodo shell` 的 `/ask` 或自定义程序。

| 要做的事 | 选择 | 能力和限制 |
|---|---|---|
| 直接使用厂商原生终端或自己的交互程序 | `tui` | 使用真实终端，原程序负责登录、会话、模型、快捷键、文件操作和审批。退出后回到工作台。终端不会接收指派 |
| 在工作台连续提问、看流式回答、停止或审阅工具请求 | `acp` | [ACP v1](https://agentclientprotocol.com/protocol/v1/session-setup) 标准输入输出。续聊、模型选择、审批取决于对方声明和实际实现 |
| 连接支持非交互输入的模型命令 | `cli` | 每轮独立，接收 UTF-8 提问，附上工作后可按约定返回草稿。没有会话恢复和工具审批 |
| 写一个能读 stdin、写 stdout 的小程序 | `text` | 纯文字。回答中的 JSON 和命令都只展示为文字 |
| 自己实现工作摘要、进度和结构化编辑 | `json` | [逐行 JSON 契约](scope-shell.md#自定义逐行接入程序)，可起草修改。省略协议时自定义程序走此模式 |
| 复用已有设置 | `codex`、`opencode`、`pi`、`omp` | 保留 [Codex、OpenCode 的原生连接](scope-shell.md#连接-opencode-和-codex)和 [Pi、OMP 本机服务](scope-shell.md#pi纯文本和逐行-json-程序) |

上表除 `tui` 外都可用作会话接收方和桌面后台执行程序。程序名是本机配置名。要让外部 Agent 以独立 User 操作任务，请给它单独的范围权限，使用 [MCP 或 CLI](mcp-daily.md)。Markdown 工作流使用 [Worker 插件](agent-workflow-bridge.md)，单独授权和审批。

## 直接打开原生终端

```sh
mcbtodo agents
mcbtodo agents --json
mcbtodo agent-tui claude-tui
```

最后一行的名称要换成列表里协议为 `tui` 的一项。以上命令无需初始化 Vault。发现程序不会运行它、读取登录或测试付费服务。查找目录依次是 `/usr/bin`、`/usr/local/bin`、`~/.local/bin`、`~/.cargo/bin`。自动生成的名字为程序名加 `-tui`，显式配置优先。

内置 24 个终端入口，按可执行文件名匹配。包括 `codex`、`opencode`、`claude`、`gemini`、`copilot`、`cursor-agent`、`qwen`、`kimi`、`pi`、`crush`、`kiro-cli`、`goose`、`aider`、`amp`、`agy`、`grok`、`kilo`、`droid`、`vibe`、`auggie`、`cline`、`hermes`、`openhands` 和 `codebuddy`。同名文件可能来自其他软件。启动前核对实际路径、版本和启动参数。不同文件名、不同启动方式或其他程序都可手动配置。

- 在 `mcbtodo tui --chat` 按 F2，选择终端。工作台交还键盘和画面，程序退出后恢复未发输入。
- Desktop 按 Ctrl+L，打开接收方菜单里的「全部程序与独立终端…」，点「打开终端」。也可用「设置 → 模型与连接 → 全部程序」。会话中用 `/agent-tui` 列出终端，`/agent-tui qwen-tui` 请求打开新窗口。缺少可用终端模拟器时在终端直接运行上面的命令。
- 独立终端以**当前系统账号**在 `~/.mcbtodo/state/terminal-名称` 工作。它可读取个人登录和账号有权读取的文件，可能联网、执行操作或计费。工作台只传固定参数及必要的终端、显示、语言和用户环境，不自动传提问、工作、技能、会话票据或模型密钥。其他程序仍可能自行读取配置或启动服务。它不受工作台设备开关约束。
- 工作台不会模拟按键、抓屏或解析终端输出。指派、后台交付、确认写入要通过有明确结果的程序接口进行。仅提供交互界面的 Agent 可继续使用原生功能。

## 从原生终端使用 mcbtodo 工具

如果你的 Agent 支持 MCP stdio，可让它从自己的 TUI 查询工作、查找阻塞项和起草计划。先在[测试库中签发独立 User 的范围票据](scope-shell.md#十分钟演练)，例如只授予 `read,draft`。在 Agent 自己的 MCP 设置中指定以下内容。不同程序的配置外层名称可能不同。

```json
{
  "mcpServers": {
    "mcbtodo": {
      "command": "/absolute/path/to/mcbtodo",
      "args": ["mcp", "serve"],
      "env": { "MCB_SESSION": "/absolute/path/to/agent.ticket" }
    }
  }
}
```

`MCB_SESSION` 放在该 MCP 服务的启动环境里，值为票据文件路径。请不要把它填到 `shell-agents.toml` 的 `env`。在 TUI 里先要求调用 `daily_whoami`，核对用户、范围和权限。若返回所有者，先停下并重新设置票据。可以这样试用。

> 用 daily_next 找出下一项可做的工作。检查前置和时间冲突，用 daily_plan_draft 起草明天的安排，给我计划编号，等我复核。

回到 Desktop 或 mcbtodo TUI 按 Ctrl+P 查看共享计划。MCP 的直接提交、批准、撤回和范围说明都需要额外开放对应工具和权限。详见 [MCP 授权与工具表](mcp-daily.md)。票据限制该 MCP 连接，个人终端仍可能独立访问本机文件或命令。

## 使用已有 Agent 进行会话

```sh
mcbtodo agents --templates
mcbtodo agents --template qwen
mcbtodo agents --template claude
```

模板只打印待核对的 TOML 片段。当前提供 `claude` 单轮 CLI 和 `gemini`、`copilot`、`qwen`、`cursor`、`kimi`、`kiro`、`goose`、`kilo`、`crush`、`agy` 的 ACP 起点。先确认所装版本支持对应模式，也可以自行配置 [ACP 目录](https://agentclientprotocol.com/get-started/registry)中的兼容程序。模板不安装依赖，发现程序也不保证它能在隔离环境里完成鉴权。

1. 把需要的片段合并进 `~/.config/mcbtodo/shell-agents.toml`。目录使用 0700，文件使用 0600。保留原有段落，同一名称只能定义一次。使用程序的绝对路径。参数逐个传递，不展开 `~`、变量、管道或重定向。程序和父目录必须通过所有权和写权限检查。
2. Qwen 模板默认连接 `http://127.0.0.1:1234/v1`，模型 ID 为 `local-model`，使用占位字符串 `local`。请改成你已启动的本机兼容服务和模型。这个模板不会转发个人的 OpenAI 密钥。模型服务本身可能继续向外转发。
3. 仅 `acp` 和 `cli` 支持 `env = ["GEMINI_API_KEY"]` 一类的显式转交。填写变量名，启动工作台的进程必须已有对应值。允许最多 8 个大写的 `*_API_KEY`、`GH_TOKEN`、`COPILOT_GITHUB_TOKEN`、`ANTHROPIC_AUTH_TOKEN`，禁止 `MCB` 前缀。缺值时停止启动。不要把真实密钥放在配置、参数或问题中。只把凭据交给你信任的程序。
4. 用 `mcbtodo agents` 核对，Desktop 点「重新检测」。使用已启动服务的工作区，在 `mcbtodo shell` 或会话页输入 `/agent qwen` 再输入 `/ask 你好`。切换程序本身不会发送草稿。用 `/agent local` 返回本机记录。

## 写自己的 Agent

一次调用回答一个问题，最简单的程序只需读到 EOF，在标准输出写 UTF-8 答案，成功时以 0 退出。下面先在 Linux 完整检出的根目录试运行。用 Bash、jq 和 Rust stable，按本机默认目标构建。先让 Cargo 报告输出目录，路径里有空格也请保留引号。

```bash
bin=$(cargo +stable metadata --locked --no-deps --format-version 1 |
  jq -er '.target_directory + "/debug"') &&
  cargo +stable build --locked -p mcbtodo --bin mcbtodo &&
  cargo +stable build --locked -p mcbtodo-plugin --example local_brief &&
  cargo +stable build --locked -p mcbtodo-client --example agent_acp &&
  printf '%s\n' "$bin/examples/local_brief" "$bin/examples/agent_acp" &&
  printf '%s\n' '- [ ] 校对报告' | "$bin/examples/local_brief" --text
```

应看到两个程序的绝对路径，最后是「校对报告」。如果没看到答复，先检查构建结果和路径。下方是手动配置示意，只在要接入时使用。把 `program` 改成刚打印的绝对路径，TOML 不会展开 `$bin`。如目录可被其他用户写入，接入前先把程序放到本人独占且可信的位置。仅想核验示例可以直接跳至[离线回归](#离线回归)，无需修改个人配置。

```toml
[agents.brief]
program = "/home/you/bin/local_brief"
protocol = "text"
args = ["--text"]

[agents.brief-tui]
program = "/home/you/bin/local_brief"
protocol = "tui"
args = ["--tui"]

[agents.demo]
program = "/home/you/bin/agent_acp"
protocol = "acp"
tools = true
```

- **纯文字与终端**。运行 `mcbtodo agent-tui brief-tui`，输入任意一行，最后输入 `/exit`。在工作台用 `/agent brief`、`/ask - [ ] 校对报告` 得到「校对报告」。换掉 [local_brief 的 brief 函数](../crates/plugin/examples/local_brief.rs)即可使用自己的处理逻辑。若还需要 Worker，按[静态构建与授权步骤](agent-workflow-bridge.md)操作。
- **多轮与审批**。选择 `/agent demo`，依次发送 `/ask hello`、`/ask again`，再试 `/ask ask-tool` 和 `/ask slow`。前者请求一次演示审批，后者等你停止。示例只保存空的会话标记，返回固定文字，不保存提问，也不执行真实命令。见 [agent_acp.rs](../crates/client/examples/agent_acp.rs)。
- **草稿**。先在测试库创建「校对报告」，在 demo 会话输入 `/focus 校对报告`、`/ask --focus 明天截止`、`/review`。核对建议后可 `/confirm` 或 `/cancel`。生成草稿不会直接改变截止日期。自己的 CLI 或 ACP 在获准附上工作时可返回一个完整对象，例如 `{"message":"建议改名","edits":[{"action":"edit","title":"复核报告"}]}`。想直接读取结构化工作数据，可改用 [scope_due](../crates/client/examples/scope_due.rs) 和 `json`。
- **后台交付**。Desktop 在工作详情选择「执行与复核 → 指派 → Agent」，保存后另行核对并启动。后台仅接收文字成果，独立于会话历史，关闭工具和草稿。成功后仍需复核。

## 权限与兼容性

- `acp`、`cli`、`text`、Pi、OMP 和后台执行需要 Linux 用户命名空间及 `/usr/bin/bwrap`。它们可联网，只读挂载 `/usr`，从空的 `/work` 启动。位于 `/usr` 之外的程序只额外挂入该文件。依赖同目录脚本、用户目录中的运行时或浏览器登录的程序可能无法启动。优先使用系统安装、独立可执行文件或个人终端。旧版无技能的前台 JSON 程序按[原有信任约定](scope-shell.md#pi纯文本和逐行-json-程序)运行。
- 通用 ACP 使用与工作区、身份、范围、对话、程序和访问设置关联的独立 HOME。不会自动借用终端登录、挂载 Vault 或打开原生 CLI。每轮启动一次进程，按声明使用 `session/resume` 或 `session/load`。不支持恢复时按单轮使用。恢复失败不会自动重发原问题。可选的 `model` 需要当前模型匹配或程序能通过 `configOptions` 切换并确认。
- `tools = true` 只开放 ACP 的[单次审批请求](https://agentclientprotocol.com/protocol/v1/tool-calls)，还要有 `tool` 权限并允许本机工具。只接受可核对的实际参数和单次允许、拒绝选项。工作台无法替代外部程序自己的执行策略，请关闭程序自身的自动批准。TUI 按 y 或 n，桌面点「仅允许这次」或「拒绝」。脚本用 `mcbtodo shell --events` 核对编号并发 `/allow 编号` 或 `/deny 编号`。普通管道不自动批准。
- 发送前用 `/agent-access` 核对范围。发送、附加工作、起草、工具分别受限。可用 `/stop`、Esc 或停止按钮中断。停止不会撤销已发生的操作。修改配置需重新选择。更多细节见[会话与撤权](scope-shell.md#限制本机-agent)。
- Desktop 需要编译时链接含新协议的 SDK。联调时在相邻的桌面仓库运行 `cargo xtask local-sdk ../mcbtodo/crates/client --test`，使用命令末尾输出的程序。普通发行构建继续使用锁定的 crates.io 依赖。

## 离线回归

在刚完成[示例构建](#写自己的-agent)的同一个 Bash 和仓库根目录操作，确认 `bin` 已设置。此检查需要 Linux 用户命名空间和 Bubblewrap。它在临时 HOME 建立测试库，验证真实终端交接、保留草稿、单轮调用、会话恢复、审批、拒绝、撤权、中止和建议复核。

```bash
test -n "$bin" && env -u MCB_SESSION TMPDIR=/tmp cargo +stable xtask smoke --bin-dir "$bin" agents \
  --acp "$bin/examples/agent_acp" --brief "$bin/examples/local_brief"
```
