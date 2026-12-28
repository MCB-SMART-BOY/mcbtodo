# mcbtodo-application · 把请求变成一次可核对的工作区操作

写一个新的工作区宿主时，从 `workspace` 服务查看身份、授权、游标和请求编号如何进入同一次决定。要预览 Markdown 项目中的新增依赖图，可用 `graph_diff::Draft::preview` 查看差异。预览不会替人决定是否采用。

例如，一个成员只受派核对字幕。查询单项执行回执时必须能核对本人和原执行，不能从这项工作的最后一次执行猜测结果。下面的测试覆盖成员资格和原提交的匹配。

在 Linux 完整检出的 [mcbtodo v0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0) 仓库根目录验证，应看到此用例通过。

```sh
cargo +stable test --locked -p mcbtodo-application --lib assigned_channel_checks_member_and_returns_only_the_original_commit
```

[提交、读取和重启](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/docs/workspace-commit.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/crates/application/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.13.0)
