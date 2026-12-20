# mcbtodo-client

Blocking Rust SDK for a running mcbtodo single-root workspace on Linux.
The default build connects to an explicit endpoint. It never starts the service,
creates a workspace, opens SQLite, launches an agent or retries a write.
Run calls on a background thread in an interactive application.

Use mcbtodo-client 0.7.3 with the matching 0.7.3 service (workspace IPC v3).
If you already use SDK 0.8.1, keep core 0.7.2. SDK 0.8.0 requires core 0.7.1.
Both SDKs check the exact service version before connecting.
The 0.6.0 release uses IPC v2 and does not provide this API.

## Install

Add the [published SDK](https://crates.io/crates/mcbtodo-client/0.7.3) to your Cargo manifest.

```toml
[dependencies]
mcbtodo-client = "=0.7.3"
```

Install the matching Linux service with `cargo install --locked --version '=0.7.3' mcbtodo`.
The [standalone sample](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.7.3/mcbtodo-client-0.7.3.tar.gz)
includes the SDK sources, workspace dependencies and a lockfile. Extract it and run
`cargo build --locked`. Third-party crates need a populated cache or registry access.

## Connect and read

```no_run
use mcbtodo_client::{Client, ClientError, Credentials, Endpoint, TimeZone};
use std::{path::Path, time::Duration};

fn read_board(socket: &Path, root: &Path) -> Result<usize, ClientError> {
    let endpoint = Endpoint::new(socket, root).with_timeout(Duration::from_secs(5));
    let client = Client::connect(endpoint, Credentials::from_env()?)?;
    let session = client.session(None)?;
    let identity = session.identity()?;
    let board = session.board(None, TimeZone::UTC)?;
    assert_eq!(identity.scope(), board.cursor().scope());
    Ok(board.rows().len())
}
```

Supply absolute socket and root paths. To require a named session, use
`Credentials::from_file` with a private ticket. `Credentials::from_env` uses
`MCB_SESSION` when set and the local owner cookie otherwise. A bad named
credential fails closed. Capabilities describe the service. Rights are checked
again on the owner's queue for each operation.

## Submit one intention

```no_run
use mcbtodo_client::{BoardSnapshot, ClientError, DailyAction, ItemId, Session, SubmitOutcome};

fn complete(session: &Session, board: &BoardSnapshot, item: ItemId)
    -> Result<SubmitOutcome, ClientError>
{
    let operation = session.prepare_daily(
        board.cursor(), board.timezone(), [DailyAction::Complete(item)],
    )?;
    // A host can save operation.pending().to_string() privately before sending.
    Ok(session.submit(&operation))
}
```

* `Acknowledged` is final, including a receipt with no net change. Refresh the
  board separately. A failed refresh does not change the decision.
* `Review` holds a private proof. Show its changes and conflicts and use
  `session.confirm(&review)` only after explicit user confirmation.
* `NotSent` indicates the service did not receive this attempt.
  `Rejected` records a definite service rejection.
* `OutcomeUnknown` carries a `Pending` marker. Use `session.reconcile(&pending)`
  with the original scope and credentials. No visible receipt is inconclusive.
  Do not invent another request or switch to a local writer.

Keep a separate board per window. Apply a delta only to the exact observation
used to request it. Clear cached data on lost access. Plans and grants have
their own review objects and outcomes. Re-read them after uncertainty.
A grant ID or plan ID cannot be used as a daily request ID.

## Optional features

* `host` provides device discovery and read-only manifest checks on Unix.
  `host::connect` connects to a running service without a local executable.
  For local operations, `host::installed()` runs `mcbtodo --version` and
  requires the exact SDK version. It returns an `InstalledCore` whose
  `path()` identifies the selected program. An absolute `MCB_RUNTIME_DIR`
  overrides the application directory. Discovery never searches PATH.
* `interactive` includes the Unix workbench, rich terminal and tool operations
  and device preferences. Use `Desk::execute` for a typed control,
  `Desk::execute_recorded` for an archived turn, and the text entry points for
  actual user input. The host supplies any permitted offline owner to
  `workspace::Workspace::cli`. MCP uses `workspace::ToolSession` and cannot
  fall back to local execution. The service projects sessions into public
  `SessionInfo` records before returning snapshots or change pages. Neither
  response contains a `verifier` field.
* `native-agent` enables optional interactive model adapters.
* `markdown` adds the Markdown service client, workflow runtime and calendar
  formatting. Create asynchronous calendar requests with `view_request` and
  use `fetch_view_update` or its cancellable variant. Use typed operations and the workflow
  runtime. The SDK accepts only the current IPC version.
* `markdown-local` adds local Markdown operations, proposals and saved views,
  including application and storage dependencies. Use `LocalMarkdown::new`
  with the selected root and time zone. Named operations cover queries,
  revision-checked edits, logical sync, completion events and offline migration.
  The default SDK and desktop do not enable this feature.

With `interactive` and `host` on Linux, inspect a workspace using
`desk::workspace::Target::discover`. Ask the owner before creating, upgrading
or restoring a workspace. Then call `target.connect(&paths, timezone, date)`
with optional view overrides. The SDK checks the local core before those
writes and uses the same open executable for the check and the operation.
Keep the returned target even on a connection failure so a retry can open
an already prepared workspace without repeating the import.

The standalone consumer in `examples/sdk-daily` uses only the default SDK.
Run `cargo xtask smoke sdk` from the source checkout to exercise it against
an isolated service, including a deliberately lost write reply.
