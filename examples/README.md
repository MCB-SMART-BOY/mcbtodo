# 在副本里试一次任务解锁

[发布检查 Vault](vault/projects/mcbtodo-release/project.md) 有两项工作。只有完成“检查工作区”，才能开始“检查 crate 归档”。从仓库根目录操作，用副本练习，保留仓库里的初始状态。

<a id="用-vault-跟踪一次发布候选"></a>

## 1. 复制并检查

安装 `mcb` 后在同一终端执行。下列命令直接读取指定目录，无需启动日常服务。

```sh
demo_home=$(mktemp -d)
cp -R examples/vault "$demo_home/vault"
demo_vault="$demo_home/vault"
mcb --vault "$demo_vault" --timezone Asia/Shanghai validate
mcb --vault "$demo_vault" --timezone Asia/Shanghai outline
mcb --vault "$demo_vault" --timezone Asia/Shanghai graph
```

大纲展示项目、任务和工作单元。`graph` 输出 Mermaid 依赖图。留意最后一行的阻塞标记。

```text
准备 mcbtodo 发布
  验证发布候选
    检查工作区
    检查 crate 归档 [blocked]
```

## 2. 完成前置，再看大纲

实际准备发布时，先在仓库根目录运行 `cargo xtask check`，通过后再记录完成。以下演练只修改副本。

```sh
mcb --vault "$demo_vault" --timezone Asia/Shanghai vault complete \
  --unit bb50ab51-4a8b-4545-8550-a1884a7347a9
mcb --vault "$demo_vault" --timezone Asia/Shanghai outline
```

“检查 crate 归档”仍在原位，`[blocked]` 已消失。依赖关系保留，前置已经满足。打开 `"$demo_vault/projects/mcbtodo-release/units"` 下的 Markdown 看两项工作的具体命令。

<a id="用-workflow-路由测试结果"></a>

## 3. 选一个场景继续

- 要在自己的默认库里从头安排一天，按[日常指南](../docs/daily-loop.md)启动服务。`mcb add` 和 `mcb done` 面向默认工作区，示例副本不会自动成为默认库。
- 要在 Linux 终端里看这份副本，用 `mcb --vault "$demo_vault" --timezone Asia/Shanghai tui`，再输入 `:view outline` 或 `:view graph`。另见[终端操作](../docs/tui-daily.md)。
- 要试自动化，从[页表检查工作流](workflow/README.md)开始。它用 Rust 程序演示报告、人工审批和脚本错误分支。
