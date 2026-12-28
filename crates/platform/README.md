# mcbtodo-platform · 选择工作区路径并取得本机锁

核心和宿主通过这里的 `workspace` 识别根与清单，`local_transport` 负责本机连接。诊断“明明是同一台电脑却看不到工作”时，先查本次连接实际使用的根目录、程序和会话。

管理已有目录时要区分打开与创建。`OwnerLock::acquire_existing` 用于已有锁。锁冲突时核对当前占用者，切勿直接删除锁文件。下面的 Linux 测试验证离线加锁前会拒绝路径别名及不安全的权限。

在 Linux 完整检出的 [mcbtodo v0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0) 仓库根目录验证，应看到此用例通过。

```sh
cargo +stable test --locked -p mcbtodo-platform --lib offline_lock_rejects_aliases_and_unsafe_permissions_before_locking
```

[确认服务路径和工作区](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/deploy/systemd/README.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/crates/platform/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.13.0)
