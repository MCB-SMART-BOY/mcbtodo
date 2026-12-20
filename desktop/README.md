# mcbtodo 桌面客户端

`mcbtodo-desktop` 是独立的 Rust 工作区，生成 Linux 桌面程序 `mcbtodo-gui`。在同一个工作范围（Scope）里，用手账记下想法，在日程和工作项里安排、完成工作，用关系图和画布查看依赖与集合。根范围和子范围使用同一套导航。

## 独立构建与启动

开发树使用 [Rust SDK](../docs/client-sdk.md) 的 `host`、`interactive`、`native-agent` 和 `markdown` 特性。桌面仍通过 Desk 处理交互，运行时需使用共享 IPC v3 的核心。桌面锁文件不再引入工作区存储、Vault 和应用层。当前构建仍引用同一源码树的 SDK，独立发布留待下一阶段。

使用最新 stable Rust。运行图形界面需要可用的 Linux 桌面、Vulkan 驱动和中文字体，推荐 Noto Sans CJK SC。已有同版核心程序 `mcbtodo` 时，可跳过第一条构建命令，把 `runtime` 设为它所在目录的绝对路径。

在 **mcbtodo 主仓库根目录** 执行下列命令。示例把桌面源码导出到主仓库旁边的新目录，并分别构建核心和桌面。

```sh
cargo build --locked --bin mcbtodo --target-dir target -p mcbtodo
runtime="$PWD/target/debug"
cargo xtask desktop-checkout ../mcbtodo-desktop
cd ../mcbtodo-desktop
cargo build --locked --target-dir target
MCB_RUNTIME_DIR="$runtime" ./target/debug/mcbtodo-gui --setup
```

- 导出命令要求目标父目录已存在，目标本身尚不存在且位于 `desktop/` 之外。相对路径从主仓库根目录算起。导出包含源码、清单、锁文件、README、`.gitignore` 和许可证，遇到源码符号链接会停止。
- 桌面只直接依赖一个 mcbtodo 库。导出时，[Cargo.toml](Cargo.toml) 中的 `mcbtodo-client` 路径会指向原仓库的 `crates/client` 绝对路径，**编译时仍需要这份源码及其工作区依赖**。也可在导出命令后加 `--client /path/to/mcbtodo/crates/client` 选择另一份源码。换机后重新导出或更新这一路径。
- 安装时将同版 `mcbtodo-gui` 和 `mcbtodo` 放在同一目录即可。分开安装时，像示例一样用 `MCB_RUNTIME_DIR` 指定核心程序所在的绝对目录。桌面在建库、升级、恢复或启动服务时使用这份核心。指定路径有误时会报错，不会改用 `PATH` 中的其他程序。此运行时设置与编译时的 `--client` 各自独立。

## 从第一项工作开始

首次打开时，核对位置后点「创建本地工作区」。已有数据可选「打开已有工作区或备份」，也可以用 `mcbtodo-gui --choose` 重新选择。以下操作适用于单根 SQLite 工作台。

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

按 `Ctrl+,` 打开，`Ctrl+F` 搜索功能、快捷键、服务与模型。Esc 返回原处。分工和操作见[设置手册](../docs/gui-daily.md#打开桌面设置)。

- 「外观」是本机主题。「会话」逐项解析设备、用户、工作区世代、父子范围和当前对话的偏好。覆盖可单独清除。
- 「模型与连接」检测已有配置，管理具名本机服务。保存、设为默认、切换会话连接和发送分别执行。
- 「能力与权限」区分本机限制和工作区授权。工作区所有者在核对成员、范围和权限后另行确认变更。[授权与工具边界](../docs/scope-shell.md#在桌面核对成员授权)也适用于终端。

## 窗口、历史与外观

| 操作 | 影响范围 |
| --- | --- |
| `Ctrl+Shift+N` 新建窗口 | 从当前范围、日期和工作位置打开。窗口共享工作区服务和用户身份，各自追踪最新提交。新窗口不继承多选、草稿、待确认操作或正在进行的 Agent 请求 |
| `Ctrl+W` 关闭当前窗口 | 若本窗口正在接收回复，先请求停止。其他窗口继续使用服务。最后一个窗口关闭后桌面退出，桌面临时拉起的服务随最后一个持有者退出，系统管理的后台服务继续运行 |
| `Alt+←` / `Alt+→` 后退与前进 | 只恢复本窗口的浏览位置，不会重发命令。`Ctrl+H` 查看本窗口在当前范围的操作历史。已提交的工作和计划保存在工作区，已保存的对话可在本机重新打开 |
| `Ctrl+Shift+T` 切换外观 | 顶栏「…」里可选「跟随系统」「浅色」「深色」。同一桌面进程的窗口一起切换。首次启动默认跟随系统。后续启动沿用保存的外观，可用 `--appearance system`、`--appearance light` 或 `--appearance dark` 指定本次外观 |

按 `Ctrl+Shift+P` 搜索命令，`F1` 查看指南。若连接中断，按 `F5` 尝试重连，检查工作状态后再决定是否重试。

## 开发入口

- [窗口](src/windows.rs)管理事件循环和窗口生命周期。[外观](src/appearance.rs)和[组件](src/components.rs)统一颜色、排版和控件。
- [工作台](src/desk.rs)协调界面和客户端请求。[窗口布局](src/desk/ui/shell.rs)负责范围树和面板开关，[顶栏](src/desk/ui/chrome.rs)负责视图切换。[导航](src/desk/navigation.rs)记录选区和视图，[浏览记录](src/desk/travel.rs)负责位置恢复。[设置](src/desk/ui/settings.rs)管理窗口内的设置页。[会话](src/desk/ui/chat.rs)与[计划审阅](src/desk/ui/plans.rs)通过 `mcbtodo-client` 访问业务能力。
- [启动页](src/setup.rs)处理工作区选择。[Markdown 工作区](src/markdown.rs)通过 `--markdown` 独立打开，使用自己的视图和快捷键。

在桌面目录运行 `cargo test --locked` 和 `cargo clippy --locked --all-targets -- -D warnings`。需要联动后台服务复测时，回到主仓库运行 `cargo xtask smoke gui --gui-binary /absolute/path/to/mcbtodo-gui`。
