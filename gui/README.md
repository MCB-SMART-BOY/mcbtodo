# mcbtodo 桌面客户端

用 [GPUI 工作台](src/desk.rs) 浏览一个 Scope。日程、工作项、关系图和画布共享工作身份。审阅时原视图仍可定位工作，会话拥有独立输入与消息历史。[操作手册与实拍](../docs/gui-daily.md)覆盖首次启动到撤回。

## 代码归属

| 问题 | 修改入口 | 边界 |
| --- | --- | --- |
| 在哪里，正看哪项工作 | [导航](src/desk/navigation.rs)、[浏览记录](src/desk/travel.rs) | 记录范围、工作、计划和会话身份及显示状态。回退不能重新发送操作或恢复过期确认 |
| 四种视图如何切换 | [窗口](src/desk/ui/chrome.rs)、[关系图](src/desk/ui/graph.rs)、[画布](src/desk/ui/canvas.rs) | 只布局当前可见的工作。分组高亮与试排留在窗口中 |
| 怎样采纳一份建议 | [审阅栏](src/desk/ui/plans.rs)、[会话](src/desk/ui/chat.rs) | 消费工作区返回的差异和确认依据。会话引用原计划，提交前再验证 |
| 内容如何随范围变更 | [客户端 Desk](../crates/client/src/desk.rs)、[启动](../crates/client/src/desk/startup.rs) | 桌面和终端共享范围、权限、提案与变更回执。桌面不直接读写 SQLite |

浏览轨迹属于窗口。已保存的工作和计划属于工作区。对话记录和程序连接属于设备。不要用本地组件状态判断某个 User 是否有权提交。

## 独立开发和交付

这个目录有自己的 [Cargo 工作区](Cargo.toml)、锁文件和窗口测试。使用最新 stable Rust，在仓库根目录执行以下命令。

```sh
cargo xtask gui-check
cargo clippy --locked --manifest-path gui/Cargo.toml --all-targets -- -D warnings
cargo xtask smoke gui
```

[首次运行和原生程序演练](../docs/gui-daily.md#linux-窗口复测)使用隔离的 HOME。改动布局时比较宽窗和窄窗，交互测试回读 CLI，确认被选中、修改或撤回的工作身份。示例见[桌面演练](../xtask/src/journeys/gui/desktop.rs)。

当前桌面通过相对路径使用 client、domain、platform 和 protocol，并与同次构建的服务协作。若要独立建仓，先验证从独立检出构建客户端、连接指定版本的服务、独立安装和回退。保留跨客户端的窗口演练。接口可随开发同步变更，避免为拆仓复制业务逻辑。
