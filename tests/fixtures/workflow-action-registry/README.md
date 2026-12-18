# Versioned Action execution fixture

`graph.yaml` runs `project.exists@1` against the Rust OS project from the
[fixture Vault](../vault). Its Boolean output activates `text.concat@1`, whose
string output becomes the bytes of the `report.create` artifact. The graph binds
the existing `report.create` nodes implicitly so the v2 publication also
exercises mixed implicit and explicit versions.

`observed.json` contains the actual run and five trace responses read over
Daemon IPC, and the report text read through `workflow artifact`. `lookup`
emits `exists: true`. `render` emits the concatenated Markdown, including its
line endings and UTF-8 check mark. Neither of the new Actions emits an
artifact.

```sh
cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker
env -u DBUS_SESSION_BUS_ADDRESS cargo xtask smoke-action-registry --bin-dir target/debug
```

The smoke runs the CLI and Daemon in a temporary home with a disposable
fixture Vault. It republishes the same draft, deletes it and compares the
durable run to `observed.json`. It repeats the run request after restarting the
Daemon and compares the stored run, every trace, and the artifact. A second
revision uses an absent project UUID and takes the false branch. The workflow
publication test also checks that each captured history prefix produces the same
progress before and after loading the revision.

The [published v1 history fixture](../workflow-history/README.md) covers
resuming an older Daemon's committed prefix and waiting approval.
