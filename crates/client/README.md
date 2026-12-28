# mcbtodo-client

Blocking Rust SDK for mcbtodo single-root workspaces on Linux, macOS and Windows.
The default build connects to an explicit endpoint. It never starts the service,
creates a workspace, opens SQLite, launches an agent or retries a write.
Run calls on a background thread in an interactive application.

SDK 0.13.0 targets core 0.12.0. Compare `WORKSPACE_IPC` and
`WORKSPACE_CONTRACT` with `workspace_ipc` and `workspace_contract` in
`mcbtodo --build-info`. Requests and replies require IPC 13 with the
`segments-v2.plan-set-v2.vault-v1.errors-v1` contract. IPC 12 and
earlier releases are incompatible. Back up the original workspace before
migration. Restoring that backup discards any changes made after the backup.

`Session::week(date, zone)` returns one entry per visible work ID within
the authenticated scope. Each row exposes its home, target scopes, grant hints,
deadline, first day and in-week segments. Read `Item::segments()` for all
appointments. An interactive owner's `Desk::my_week` can aggregate scopes.
`Desk::draft_week_deadlines` saves only the reviewed target group, using the
observed cursor. Refresh before the next group. `Desk::team_duties_at` lists
responsibilities alongside an administrator's reviewed access snapshot.

When upgrading from SDK 0.10, update callers of `Grant` and `GrantReview`
to match `subject()` on both `GrantSubject::User` and `GrantSubject::Team`.
The same team grant can cover a different set of users after a roster edit.
Refresh access after a change and use the identity of the current session
when checking administrative privileges.

## Install

```toml
[dependencies]
mcbtodo-client = "=0.13.0"
```

On Linux, run the matching `mcbtodo serve` on an initialized workspace.
On macOS and Windows install the matching core separately.
An interactive owner opens a single-root SQLite workspace with
`desk::Desk::calendar` or `desk::workspace::Target::connect` using the `host`
and `interactive` features. The SDK starts the installed core over private
anonymous pipes. All workbench windows in the same process and device home
share the owner for that root. Closing the last workbench releases it.
Other processes cannot connect to these pipes. The endpoint example below
uses Linux's shared service.

On Android the application host opens the private workspace first. The
`host` and `interactive` features attach to that in-process service using
`Desk::calendar` or `desk::workspace::Target::connect`. The SDK verifies the
root and only opens a current workspace. Creation and import belong to the
application host.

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

Local sockets require the same operating system account as the Linux service.
Supply absolute socket and root paths. To share a scope across accounts on
the same machine or across devices, explicitly enable the
[Linux TLS listener](https://github.com/MCB-SMART-BOY/mcbtodo/blob/main/docs/scope-authorization.md#同机跨账号与跨设备).
For a TLS workspace ticket issued with `session open --connect ... --ca ...`, use
`Client::connect(Endpoint::remote(), Credentials::from_file(ticket)?)`.
The service address and trust anchor travel with the private ticket.
A failed remote connection never selects a local workspace.
To require a named session, use
`Credentials::from_file` with a private ticket. `Credentials::from_env` uses
`MCB_SESSION` when set and the local owner cookie otherwise. A bad named
credential fails closed. Capabilities describe the service. Rights are checked
again on the owner's queue for each operation.

## Create and edit without a workbench

```no_run
use mcbtodo_client::{BoardSnapshot, ClientError, DailyAction, Session, SubmitOutcome};

fn create(session: &Session, board: &BoardSnapshot, title: String)
    -> Result<SubmitOutcome, ClientError>
{
    let request = session.prepare_daily(
        board.cursor(), board.timezone(), [DailyAction::Add { title }],
    )?;
    Ok(session.submit(&request))
}
```

Creation uses the current scope. Read the new ID from `receipt.created()`.
Use `DailyAction::Rename { item, title }`, `Inbox` or `Require` to change a title,
inbox membership or a prerequisite. Titles are nonempty, contain no NUL and
are limited to 4096 UTF-8 bytes. Prepare the next edit from a fresh cursor.
The SDK rejects empty previews of task creation and prerequisite edits.
A preview failure never authorizes a direct submission.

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
  with the original scope and credentials. Before submission, persist
  `request.pending().to_string()` privately. After a restart, parse that string
  as `Pending` and reconcile it in the original workspace generation and session.
  No visible receipt is inconclusive.
  Do not invent another request or switch to a local writer.

Keep a separate board per window. Apply a delta only to the exact observation
used to request it. Clear cached data on lost access. Plans and grants have
their own review objects and outcomes. Re-read them after uncertainty.
A grant ID or plan ID cannot be used as a daily request ID.

## Dispatch and recovery

For CLI and tool operations, downcast the error to `workspace::WorkspaceError`.
Use `phase` to distinguish a request that never left the client, a definite
rejection, an unverified write and a failed read. `cause.as_str()` is a stable
category. Use `reason` for a specific business decision such as
`FailureReason::StalePlanProof`. Review the current plan before deciding again.

Only an unknown write returns a recovery action from `recovery()`. Query a
receipt for the original request, inspect the plan or list drafts, or review
the affected accounts and audit log. Keep the original identity and scope.
Do not print the private marker or ticket. The workbench exposes the current
marker via `Desk::pending_write()`. Its `pending_reason()` may be absent after
restart. A local cleanup warning or a view awaiting refresh leaves the
acknowledged write intact.

`PlanReview::issues()` returns blockers with optional one-based row numbers.
An unknown reason still blocks confirmation. `PlanReview::conflicts()` returns
advisory overlaps, including redacted notices from other scopes.

## Reviewing scope material

With the interactive feature, `Workspace::notes()` binds subsequent drafts
from the same session, including its clones, to the latest successful read.
`PlanReview::basis()` exposes the ordered link, resource and revision IDs.
Report `omitted_count()` whenever it is nonzero. A missing basis identifies
a plan without a recorded scope read, including older plans. Refreshing a
proof cannot make a draft based on changed material eligible for approval.
Read the notes again and create a new draft.

`Desk::scan_materials` streams the current authorized revisions and plan
details. Only use the collected matches if the final check succeeds.
`ResourceEdit::Revise` now requires `expected_revision`. Pass the original
revision for an update or `None` for an unused address. The client rechecks
the document before submission, so unrelated work can advance the cursor
without replacing a concurrent author's update.

## A local project chosen by the user

With `host,native-agent` on Linux, open a local owner's desktop window with
`Desk::calendar`. Show the executable and working directory before enabling
the project. Launching a trusted local program gives it access to the normal
tools, files and logins of that operating system account. The project directory
is its starting point. The user should check its rules and model provider.

```no_run
# #[cfg(all(target_os = "linux", feature = "native-agent", feature = "host"))]
fn choose(
    desk: &mut mcbtodo_client::desk::Desk,
    path: &std::path::Path,
    confirm: impl FnOnce(&mcbtodo_client::desk::AgentProject) -> bool,
) -> anyhow::Result<()> {
    if desk.can_select_project_agent() {
        let project = desk.review_agent_project("codex", path)?;
        // Show project.agent(), project.program() and project.path().
        if confirm(&project) {
            desk.select_project_agent(project)?;
        }
    }
    Ok(())
}
```

Selection alone sends nothing. Capture the active `desk.agent_project().cloned()`
after selection. Bind drafts and reviewed attachments to this value. Even
selecting the same project again creates a new destination. Only route
locally initiated, reviewed input through `ask_checked`. The SDK runs
`codex app-server` or `opencode acp` with the program's own settings. It
does not create another home directory, copy credentials, pass through
`MCB_SESSION`, or change the program's approval policy.

Present each `agent_approval()` in the same window. Call
`answer_agent(id, allow)` once with the user's decision. The program may
already have permission for other operations. Use `cancel_agent()` to stop
the turn. It cannot undo actions already taken. Check `question_progress()`
and `question_reply()` for that exact attempt. Never retry an unknown turn.

Use an explicitly selected restricted connection for `review_for_agent`.
That single resource question disables tools, rechecks the authorized text
and keeps the exchange out of chat history. A user can instead review
permitted materials individually in a project chat. Never forward inbox
content, a remote request or a background job automatically to the host.

## A delegated member run

With `interactive`, a trusted host can use `workspace::ToolSession` for the
[one-work MCP channel](https://github.com/MCB-SMART-BOY/mcbtodo/blob/main/docs/mcp-daily.md#allow-run).
Pin the named member, explicit scope and assigned work. Keep the underlying
read/write ticket at the host. Expose only the tool stream to the delegate.
This boundary does not isolate processes running under the same account.

Read `run_status(item)` on the bound workspace. For one allowed transition,
save the original workspace, epoch, scope, session, work, run, operation and
request ID before `submit_run`. Use the exact observed base. A successful
finish awaits human review. After an unknown result, query
`run_receipt(item, request_id, run, operation)` with the same session.
An unavailable or mismatched receipt leaves the attempt unresolved. Never
infer its outcome from the latest run status or repeat the write.

For a local Codex project, select the work’s home scope in the owner
window. Configure only a trusted, single-work stream in that project and
keep individual native approvals enabled. In the same turn, read
`run_status` immediately before each `run_start`, `run_finish` or
`run_stop`. Present the complete approval to the user. The SDK checks
the live assignment, version and exact arguments, binds the decision to
one pending tool, and never requests a persistent approval. Stop on
ambiguous calls or unexpected forms. Disconnect and revoke the member’s
dedicated access when finished.

## Optional features

* `host` provides device discovery and read-only manifest checks.
  `host::connect` connects to a running service without a local executable.
  For local operations, `host::installed()` checks `mcbtodo --build-info` for program
  identity and the current workspace contract. It returns an `InstalledCore` whose
  `path()` identifies the selected program. An absolute `MCB_RUNTIME_DIR`
  overrides the application directory. On Windows place `mcbtodo.exe` next
  to the desktop executable. On macOS place `mcbtodo` next to the `.app`.
  Discovery never searches PATH.
* `interactive` includes the workbench, rich terminal and tool operations
  and device preferences. Use `Desk::execute` for a typed control,
  `Desk::execute_recorded` for an archived turn, and the text entry points for
  actual user input. Use `session.workspace()` for full query results.
  MCP uses `workspace::ToolSession` and cannot
  fall back to local execution. The service projects sessions into public
  `SessionInfo` records before returning snapshots or change pages. Neither
  response contains a `verifier` field.
* `interactive` also exposes `vault::Vault` for operation discovery on a
  bound `Session`. On Linux, `msgvault` adds loopback email access with a
  delegated token. `vault-service` enables TLS resource connections using
  resource protocol v1. Either feature enables `interactive` independently.
* `native-agent` enables optional Linux model adapters. Other systems retain
  local conversations and reject native program dispatch. On Linux a
  configured ACP program can resume a conversation when the provider
  supports it. A resource question starts a separate, disposable session.
  The standalone terminal launched by `/agent-tui` receives no question.
  Inspect `Desk::question_progress` after a chat failure. An `Unknown` result
  means that prompt bytes were sent and automatic replay is unsafe.
* `markdown` adds the Linux Markdown service client, workflow runtime and calendar
  formatting. Create asynchronous calendar requests with `view_request` and
  use `fetch_view_update` or its cancellable variant. Use typed operations and the workflow
  runtime. The SDK accepts only the current IPC version.
* `terminal` adds the CLI host callback in `workspace::terminal`. Only the
  first probe of an owner connection may select an exclusive local executor.
  Offline Markdown, proposals and saved views live in the core project.
  No SDK feature links the application, Vault or workspace storage.

With `markdown`, import `daily`, `DailyQuery`, `DailyResult` and `WorkspacePaths`
from `mcbtodo_client::daemon_client::markdown`. No domain crate is needed.

For interactive writes, check `desk.write_status()` after each action.
`SavedAwaitingRefresh` needs a read only. `Pending` holds the original lookup
marker. Poll with `Desk::poll_snapshot` on a shared snapshot or
`desk.poll_workspace()` on a mutable workbench. `desk.write_notice()` is
display text. Always use the typed outcome for control flow. Use
`desk.edit_resource(cursor, edit)` for document and scope operations.

With `interactive` and `host`, inspect a workspace using
`desk::workspace::Target::discover`. For a current workspace or an empty directory
approved by the owner, call `target.connect(&paths, timezone, date, initial_name)`.
Keep the returned target so a failed connection can be retried after creation.

On Linux, macOS and Windows, use `desk::workspace::Migration::plan` for an older
SQLite workspace or a backup. Stop all writers. Show the owner the source,
`plan.destination()` and any unencrypted cold copy at `plan.backup()`. The plan
chooses unused names, including when the selected root is already named
`upgraded-workspace`. Windows requires local NTFS. After approval call
`plan.prepare(&paths, manager)` to run the matching local core. If a name becomes
occupied, show a new plan and ask again. The old selection stays in effect.

Present `Prepared::review` and obtain a second confirmation before calling
`Prepared::connect`. Retain the prepared copy for a connection retry. On macOS
and Windows the workbench opens the reviewed root through the private attached
owner before saving the selection. Keep the original workspace offline.
Ordinary grants and sessions need to be issued again. Use `Desk::edit_team_at`
to apply a roster change against the reviewed access snapshot. Refresh and review
again on conflict. A team change never transfers current assignments.

## Selecting a resource from a Vault

Call `source.operations()` on a `&dyn vault::Vault` for the current grant.
Catalog, text, daily edits and reconciliation have independent availability.
`Denied` means the caller lacks a grant. `Unsupported` means the provider
has no such operation. Propagate discovery failures and discard previously
visible content on access loss. Operations always check access again.

For native edits use an explicitly selected `workspace_cursor` as the initial
base. Keep the prepared request through preview, confirmation and recovery.
Daily publication can be unavailable while receipt lookup remains possible.
Catalog pages carry a workspace position or a live observation. Check
`omitted` and `next` and keep the selected resource with its original source.

On Linux use `vault::msgvault::MsgVault::connect` with a loopback socket address,
a delegated token from a trusted caller, and the source type and identifier.
The caller must trust the local listener. Never pass an owner key. The adapter
only issues GET requests, disables proxies and redirects, and limits each
response to 8 MiB and each request to ten seconds. Each mount selects one source.
Browsing email uses `search.read` and opening text requires `message.read`.
A row with no source message identifier cannot be reopened safely. There is
no common snapshot across HTTP requests. Discard live selections when switching
sources or reconnecting. Avoid saving provider-local keys as lasting links.

The HTTP adapter has no persistent Vault identity. `identity` and `resolve`
return `ClientError::Incompatible` and selections cannot be pinned.

On Linux use `vault::Service::connect` with an absolute private ticket path
or select a source using `Desk::sources` and `Source::open`. The current
session is the first entry. All configured sources use the same TLS protocol.
Match `Vault::identity` to the saved root and epoch before resolving a citation.
The credential and resource permissions are checked again on each operation.
When selecting a resource via `Source::open`, keep the original workspace,
generation, user, session and scope for Agent review. Changing any of them
requires selecting the resource again.
Use `resource.pinned(reviewed_text)` for a reviewed representation and
`Desk::review_for_agent` for a separate, explicit one-shot dispatch.
Authority to read a citation never grants access to its target.
See the [lifecycle and fixtures](../../docs/vault-sources.md).

With `native-agent`, present the actual text and destination from
`desk.review_for_agent(&resource)` before seeking approval. Drop the review
to cancel. Only an explicit `ask` sends the text. The response is transient
and the provider may retain input. Native documents must match the current
session, cursor and home scope. The workbench does not enable tools, attach
the focused task, or publish a plan for this operation. The encoded question
and material together must fit within 64 KiB.

## Development

Use the latest stable Rust channel and the repository's Cargo workspace.
Run `cargo test --locked -p mcbtodo-client --all-features` from the repository
root. On Linux, `cargo xtask smoke sdk` runs the standalone
`examples/sdk-daily` consumer against an isolated service with only the default
SDK features, including a deliberately lost write reply.

With `MCB_RUNTIME_DIR` pointing to the matching local core, run
`cargo test --locked -p mcbtodo-client --features host,interactive --test desktop_host -- --ignored --test-threads=1`
to exercise owner windows, backup, reviewed restore and reopening on the native
desktop platform. Use a test environment without an existing managed service.
