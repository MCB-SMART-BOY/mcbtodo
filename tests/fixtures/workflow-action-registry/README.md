<a name="versioned-action-execution-fixture"></a>
# 项目存在时，工作流应生成哪份报告

[工作流](graph.yaml)先在 [Markdown 样本库](../vault/)里查找 Rust OS。项目存在时，`project.exists@1` 输出布尔值 `true`，`text.concat@1` 拼出两行文字，最后由 `report.create` 保存报告。把项目编号换成库中不存在的 UUID，应改走 `missing` 分支。

在 Linux 上用完整 Git 检出，从仓库根目录运行。需要 [Rust stable 和构建工具](../../../CONTRIBUTING.md#在本地运行)。命令自行构建当前检出的核心，在临时 HOME 中启动服务并操作样本副本，无需安装或连接个人工作区。

```sh
env -u MCB_SESSION TMPDIR=/tmp cargo xtask smoke-action-registry
```

看最后一行的 `Action extensions passed` 和 `including replay after restart`。只看到前面的 `Action Registry CLI smoke passed`，还没验完这张图。可在 [observed.json](observed.json) 对照运行状态、五条步骤记录和报告内容，报告第二行是 `Found Rust OS ✓`，末尾有换行。

[进程测试](../../../xtask/src/smoke/action_registry.rs)还验证了发布与重启。

- 这张图中，两个动作显式选版本，报告动作使用隐式版本。同一草稿发布两次得到同一修订。另有一张图验证未知版本和被篡改的动作契约会被拒绝。
- 草稿删除、服务重启后，用同一个运行编号再次发起请求，步骤和报告保持不变。查找与拼接两个动作只输出值，不生成附件。

若自定义构建目录，保留上面的命令即可。显式传入 `--bin-dir` 会跳过构建，请先核对该目录内的 `mcbtodo`。误选旧程序时去掉这个选项，在新临时库重测。

若五条记录不符，先用[发布测试](../../../crates/workflow/tests/publication.rs)核对每个历史前缀在加载修订前后是否产生相同进度。应有一项通过。旧版修订在等待审核时重启的情形另见[历史运行](../workflow-history/README.md)。

```sh
cargo test --locked -p mcbtodo-workflow --test publication registered_action_revision_replays_the_captured_history -- --exact
```
