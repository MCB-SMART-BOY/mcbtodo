# mcbtodo-storage-sqlite · 保存提交、回执与执行状态

`workspace::Store` 在持有根锁的前提下打开 SQLite，按请求编号查回执、按游标读变化。业务权限和预览确认由上层服务检查。外部应用请经 SDK 读写，直接修改表会破坏后续重放所依据的记录。

工作流的 `run_store` 还要解决另一件事。服务重启后，旧进程迟到的尝试不能覆盖新的处理结果。下例检查旧尝试失效和回执提交的原子性。

在 Linux 完整检出的 [mcbtodo v0.12.5](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.5) 仓库根目录验证，应看到此用例通过。

```sh
cargo +stable test --locked -p mcbtodo-storage-sqlite --lib restart_fences_stale_attempt_and_receipt_commit_is_atomic
```

[备份范围和存储位置](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.5/docs/storage-and-sync.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.5/crates/storage-sqlite/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.17.1)
