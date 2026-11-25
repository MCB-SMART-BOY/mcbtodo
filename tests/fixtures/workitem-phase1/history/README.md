# Published workflow history fixture

This fixture captures the output of the unmodified CLI and Daemon built with
`cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker` at
`a429008d03c11e425aaf3b9b6039a5a93baa5244`. The graph uses the Sv39 mapping
WorkUnit `30000000-0000-4000-8000-000000000002` in a temporary copy of
`tests/fixtures/vault`. These inputs were copied from
`tests/fixtures/workflow-history` at `cf7c89cf11ed30da95a7db3260cf841f3da0489b`
for use by the mixed WorkItem fixture.

- `graph.yaml` is the original draft. The file named after the publication
  SHA-256 is the exact snapshot written by the baseline CLI.
- `observed.json` records the waiting approval with one step already
  committed, the terminal run and all six indexed trace responses, one
  completion journal record, and a pending MCP deadline proposal for the
  same WorkUnit. The capture omits the generated event UUID, device UUID
  and event timestamp. The regression compares the full generated journal
  across backup and restore, including those three fields.
- `artifact.txt` contains the exact report bytes used as Evidence at step
  index 5. The mapping WorkUnit points to the workflow revision and the
  Evidence refers to its run UUID and that index.

Run on Linux from the historical candidate (or a combined candidate that has
integrated its runner), with locally built binaries.

```sh
cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker
cargo xtask smoke-workflow-history --bin-dir target/debug
```

To exercise an upgrade, build the baseline binaries separately and pass
their directory.

```sh
cargo xtask smoke-workflow-history --bin-dir target/debug \
  --baseline-bin-dir /path/to/a429008/target/debug
```

The runner installs the captured snapshot in a temporary home, verifies
repeat publication and corruption rejection, binds the fixture UUID and
removes the draft. It queues the revision with the fixed run UUID and
stops the Daemon at the recorded approval. The checked binary resumes
the run, compares its state and output, and invokes the regular CLI
completion and MCP proposal paths. A second temporary home verifies the
restored revision, Markdown, full event, pending proposal and run output.
The existing Linux smoke includes this scenario with the checked binaries.

When capturing another historical case, generate the snapshot and observe
the outputs with the binary under study in a new temporary home. Preserve
the original fixture and record the source commit of the new capture.
This fixture covers the approved branch and its skipped nodes. Coverage
of other historical graphs and external Worker or Agent outcomes requires
their own evidence.
