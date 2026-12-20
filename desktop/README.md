# mcbtodo-desktop

Linux 桌面程序 `mcbtodo-desktop` 有独立的 Cargo 工作区、锁文件和 CI。桌面只直接依赖一个业务包 `mcbtodo-client`，通过它访问工作区、刷新视图、管理会话和提交操作。保留日程、工作项、关系图、画布、手账、计划、权限、Agent 和 Markdown 工作台。

按钮、快捷键、拖放排期和计划审阅通过 SDK 的类型化操作执行。输入框仍接受原有斜杠命令。界面状态由各窗口独立维护，设备偏好按读取时的内容保存，遇到其他窗口先行修改时请重新读取再决定。助手在等待工具确认时仍可取消，结束本轮后可以切换对话或范围。

## 下载与安装

[Linux 发行页](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.7.0)提供独立桌面 `mcbtodo-desktop-linux-<arch>.tar.gz` 和带核心的组合包 `mcbtodo-suite-linux-<arch>.tar.gz`。请选 `aarch64` 或 `x86_64`，核对同名 `.sha256` 后解压。自行编译可下载[独立桌面源码](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.7.0/mcbtodo-desktop-0.7.0-source.tar.gz)。

## 独立构建与启动

在本目录使用 stable Rust 1.100 或更新版本、C 编译工具链及 Linux 桌面开发库。Ubuntu 的依赖列表见[桌面 CI](.github/workflows/ci.yml)。运行需要可用的图形会话、Vulkan 驱动和中文字体，推荐 Noto Sans CJK SC。

```sh
cargo build --locked
cargo test --locked
cargo tree --locked -e normal --depth 1
./target/debug/mcbtodo-desktop --help
```

独立源码包可整体移动。0.7.0 桌面搭配 0.7.0 核心和 SDK，共享 IPC v3。源码包的 `sdk/` 目录包含 Cargo 打包的 SDK 及其五个内部依赖，由相对路径补丁绑定。请连同清单和锁文件一起保留。首次构建仍需从 crates.io 下载第三方依赖或使用已填充的 Cargo 缓存。0.6.0 服务使用 IPC v2，升级时请先停用旧服务。

**连接服务。** 已有工作区和同版运行中服务时，直接启动 `./target/debug/mcbtodo-desktop`，无需在桌面旁另放核心程序。受限用户可通过 `MCB_SESSION` 指定私有会话票据。服务离线时，具名会话不会代替设备所有者启动服务。桌面不直接打开工作区数据库。

**首次建库或启动服务。** 准备同版本的核心可执行文件 `mcbtodo`，可以放在桌面程序旁边。分目录安装时，把下面的示例目录换成实际的绝对路径。

```sh
MCB_RUNTIME_DIR=/opt/mcbtodo/bin ./target/debug/mcbtodo-desktop --setup
```

选择位置并确认后才会建库。创建、升级、从备份恢复或按需启动服务前，桌面会运行所选核心的 `--version`。版本不符时会在写入目标前停止。请核对提示中的程序路径和版本后重试。设置 `MCB_RUNTIME_DIR` 后只检查该目录，桌面不会改用旁边或 PATH 中的另一份程序。无需安装独立的 Daemon 或 Worker 程序。

**日程与审阅快捷入口。** 新设备上使用 `--agenda`、`--review`、`--date` 或 `--timezone` 也会先进入首次启动页。确认后会保留指定的视图、日期与时区。已有初始化完成的默认 Markdown 工作区时，这些快捷入口可以继续打开它。使用 `--markdown` 可明确选择默认 Markdown 工作区并初始化缺失配置。

## 从核心开发树导出

已有独立源码包可跳过这一步。在核心开发树中，`desktop/` 使用开发路径联调。以下命令在核心仓库根目录运行一次，目标目录必须尚不存在。

```sh
cargo xtask desktop-checkout ../mcbtodo-desktop
cd ../mcbtodo-desktop
cargo build --locked
```

默认从同一棵开发树打包 SDK。可用 `--client PATH` 从另一份完整工作区的 `crates/client` 打包。使用 `--registry-version 0.7.0` 可直接从 [crates.io](https://crates.io/crates/mcbtodo-client/0.7.0) 解析 SDK，无需随附 `sdk/`。两个选项互斥。导出失败时不会覆盖已有项目。

## 从第一项工作开始

首次打开时，核对位置后点「创建本地工作区」。已有数据可选「打开已有工作区或备份」，也可以用 `mcbtodo-desktop --choose` 重新选择。以下操作适用于单根 SQLite 工作台。

**先认位置。** 左上角的 mcbtodo 标志打开根范围的今日手账。点旁边的范围名或按 `Ctrl+Shift+S` 切换范围。顶栏中央选择视图，放不下的入口在「…」里。左下角收放范围树，右下角收放工作详情或编辑面板。收起面板会保留正在编辑的工作。

1. 点「日程」里的「新建第一项工作」或按 `A`，写下标题并创建。新工作出现在时间轴下方的「待处理」。拖到时间轴安排，拖动已有时段改期。点「安排时间」或按 `T` 可以指定日期和时长。
2. 单击标题看详情，双击清单标题改名。右击工作行或点「…」可设截止日、取消排期或查看依赖。点圆圈完成工作。误操作可按 `Ctrl+Z` 撤销，`Ctrl+Shift+Z` 重做。编辑文字时快捷键由输入框处理。
3. 按 `F8` 打开工作项，点「全部」按状态筛选。`F9` 看关系图，`F10` 打开画布。在空白处拖动平移，按住 `Ctrl` 滚动或用触控板捏合缩放。「适配」查看全图，「定位」回到选中工作。画布试排只改变当前视图。
4. 按 `Ctrl+L` 打开当前范围的独立会话，`Ctrl+N` 开新会话。左下角收放会话列表，右下角收放上下文。输入框下方选择「本机记录」、OpenCode 或 Codex。点旁边的模型名或按 `Ctrl+Shift+M` 筛选并切换当前会话的模型。「原始记录」可复查命令和回执。按 `Ctrl+P` 审阅共享计划，核对差异后再确认提交。

## 从手账开始

点顶栏「手账」阅读当前范围。点标题旁的日期或用 `4`、`5`、`6`、`7` 切换日、周、月、年。记录、计划、工作、资料和回顾在同一页。点正文编辑，或按 `I` 写记录、`P` 写计划、`R` 写复盘，`Ctrl+Enter` 保存。

点「工作」旁的「从手账提取」，选取已保存的记录、计划或复盘，核对标题后确认。新工作关联整篇原文，这个操作尚不支持整笔撤销。工作行可以直接安排时间或勾选完成。点「全部文档与资源」或按 `Ctrl+S` 打开当前范围的目录。

手账是工作区的 Markdown 资源。手写计划不会直接变成待提交的变更，手账也不会自动作为范围说明分享给会话。

## 桌面设置

按 `Ctrl+,` 打开，`Ctrl+F` 搜索功能、快捷键、服务与模型。Esc 返回原处。

- 「外观」是本机主题。「会话」逐项解析设备、用户、工作区世代、父子范围和当前对话的偏好。覆盖可单独清除。
- 「模型与连接」检测已有配置，管理具名本机服务。保存、设为默认、切换会话连接和发送分别执行。
- 「能力与权限」区分本机限制和工作区授权。工作区所有者在核对成员、范围和权限后另行确认变更。终端沿用同一套授权规则。

## 窗口、历史与外观

| 操作 | 影响范围 |
| --- | --- |
| `Ctrl+Shift+N` 新建窗口 | 从当前范围、日期和工作位置打开。窗口共享工作区服务和用户身份，各自追踪最新提交。新窗口不继承多选、草稿、待确认操作或正在进行的 Agent 请求 |
| `Ctrl+W` 关闭当前窗口 | 若本窗口正在接收回复，先请求停止。其他窗口继续使用服务。最后一个窗口关闭后桌面退出，桌面临时拉起的服务随最后一个持有者退出，系统管理的后台服务继续运行 |
| `Alt+←` / `Alt+→` 后退与前进 | 只恢复本窗口的浏览位置，不会重发命令。`Ctrl+H` 查看本窗口在当前范围的操作历史。已提交的工作和计划保存在工作区，已保存的对话可在本机重新打开 |
| `Ctrl+Shift+T` 切换外观 | 顶栏「…」里可选「跟随系统」「浅色」「深色」。同一桌面进程的窗口一起切换。首次启动默认跟随系统。后续启动沿用保存的外观，可用 `--appearance system`、`--appearance light` 或 `--appearance dark` 指定本次外观 |

按 `Ctrl+Shift+P` 搜索命令，`F1` 查看指南。若连接中断，按 `F5` 尝试重连，检查工作状态后再决定是否重试。

勾选工作、按 `X` 和输入 `/done` 使用同一条 SDK 提交路径。如果显示「已保存」，只需等待视图更新。若显示「正在核对」，桌面会用原请求标识查询回执。退出重开后，同一身份进入原范围可继续核对。待核对记录仅保存在设备私有目录，不含会话密钥、工作正文或可重新提交的动作。

## 开发入口

- [窗口请求](src/workspace_client.rs)绑定选择、会话和所见版本。[后台调度](src/desk/session.rs)区分写入、刷新和断线核对。
- [窗口](src/windows.rs)管理事件循环和窗口生命周期。[外观](src/appearance.rs)和[组件](src/components.rs)统一颜色、排版和控件。
- [工作台](src/desk.rs)协调界面和客户端请求。[窗口布局](src/desk/ui/shell.rs)负责范围树和面板开关，[顶栏](src/desk/ui/chrome.rs)负责视图切换。[导航](src/desk/navigation.rs)记录选区和视图，[浏览记录](src/desk/travel.rs)负责位置恢复。[设置](src/desk/ui/settings.rs)管理窗口内的设置页。[会话](src/desk/ui/chat.rs)与[计划审阅](src/desk/ui/plans.rs)通过 `mcbtodo-client` 访问业务能力。
- [启动页](src/setup.rs)处理工作区选择。[Markdown 工作区](src/markdown.rs)通过 `--markdown` 独立打开，使用自己的视图和快捷键。

在桌面目录运行 `cargo test --locked` 和 `cargo clippy --locked --all-targets -- -D warnings`。需要联动后台服务复测时，回到主仓库运行 `cargo xtask smoke gui --gui-binary /absolute/path/to/mcbtodo-desktop`。
