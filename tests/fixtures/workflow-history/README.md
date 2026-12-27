# Published workflow history fixture

This fixture captures the output of the unmodified CLI and Daemon built with
`cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker` at
`a429008d03c11e425aaf3b9b6039a5a93baa5244`. The graph uses the Sv39 mapping
WorkUnit `30000000-0000-4000-8000-000000000002` in a temporary copy of the
[repository Vault fixture](../vault). All inputs and outputs originate in
this repository and its disposable test workspace.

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

Run the current build on Linux.

```sh
cargo xtask smoke-workflow-history
```

The runner installs the captured snapshot in a temporary home, verifies
repeat publication and corruption rejection, binds the fixture UUID and
removes the draft. It queues the revision with the fixed run UUID and
stops the Daemon at the recorded approval. The checked binary resumes
the run, compares its state and output, and invokes the regular CLI
completion and MCP proposal paths. A second temporary home verifies the
restored revision, Markdown, full event, pending proposal and run output.
The existing Linux smoke includes this scenario with the checked binaries.

This fixture covers the approved branch and its skipped nodes. Coverage
of other historical graphs and external Worker or Agent outcomes requires
their own evidence.
