# mcbtodo-client

A blocking Rust SDK for reading an mcbtodo workspace, previewing changes and
checking what the service actually saved.

[API](https://docs.rs/mcbtodo-client/0.15.0/mcbtodo_client/) ·
[First read](#install) · [Lost reply](#dispatch-and-recovery) ·
[Local conversation build](#conversation-apis-in-a-local-build) ·
[SDK guide in Chinese](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/docs/client-sdk.md) ·
[Downloads](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.2)

Can the projectionist start the full screening? The board can show **two**
items while only the subtitle check is ready. Read `Row::ready()` for the
answer and `Row::blocked_by()` for visible prerequisites. After someone
confirms the subtitle check, a receipt identifies the work it unlocked.
If the connection drops, look up the same request before making another decision.

Use the default SDK with a running service. It leaves SQLite, service startup
and authorization decisions to the core. Use the [host adapters](#optional-features)
for desktop windows on Linux and Windows. On macOS, build and test the matching core yourself.
Make blocking calls off the UI thread.
For a command-line workflow without Rust, start with the
[core CLI](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/README.md).

## Install

Pair SDK **0.15.0** and Desktop **0.15.0** with core **0.12.2**.
Check `mcbtodo --build-info` for `workspace_ipc` **13** and
`workspace_contract` `segments-v2.plan-set-v2.vault-v1.errors-v1`.
Compare these fields with `WORKSPACE_IPC` and `WORKSPACE_CONTRACT`.
Stop older services before switching. For existing data, read the
[upgrade and rollback instructions](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/docs/release-0.12.2.md#升级和回退)
and back up the workspace first.

For this Linux example, install stable Rust and put the matching `mcbtodo`
executable on PATH. Choose one starting point.

* **New Rust project.** In an empty directory run the following, then replace
  `src/main.rs` with the Rust code below.

```bash
cargo new --bin film-board
cd film-board
cargo add mcbtodo-client@=0.15.0
```

* **Portable SDK.** Extract `mcbtodo-client-0.15.0.tar.gz` from the
  [same release](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.2).
  In the extracted directory containing `Cargo.toml`, keep the supplied
  `src/main.rs` and skip to the Bash block below. It builds `sdk-daily`
  from six bundled mcbtodo packages. The bundle needs a native build
  toolchain and access to third-party dependencies or their Cargo cache.

For an existing Rust application, use `mcbtodo-client = "=0.15.0"` under
`[dependencies]` and keep the application's lockfile.

## Connect and read

This program takes two absolute paths in order, the service socket and
the SQLite workspace directory. It reads the current session's default
scope. A board includes completed work, so count ready rows separately.

```no_run
use mcbtodo_client::{Client, Credentials, Endpoint, TimeZone};
use std::env;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut paths = env::args_os().skip(1);
    let socket = paths.next().ok_or("missing socket")?;
    let root = paths.next().ok_or("missing workspace directory")?;
    let client = Client::connect(Endpoint::new(socket, root), Credentials::from_env()?)?;
    let session = client.session(None)?;
    let board = session.board(None, TimeZone::UTC)?;
    assert_eq!(board.cursor().scope(), session.identity()?.scope());
    println!("{} visible items at sequence {}", board.rows().len(), board.cursor().sequence());
    println!("{} ready", board.rows().iter().filter(|row| row.ready()).count());
    Ok(())
}
```

**Run this in Bash on Linux** in the directory you chose above. The example
starts a private service with a temporary home. It creates a subtitle check
(核对字幕) and a screening (全片试放) that depends on it. Both programs run as
the same OS user. The first line prints the private test directory. It
contains the sample workspace and build output.

```bash
(
  set -eu
  core=$(command -v mcbtodo)
  [[ "$core" = /* ]]
  demo=$(mktemp -d /tmp/film.XXXXXXXX)
  echo "$demo"
  cargo build --locked --target-dir "$demo/build"
  reader="$demo/build/debug/film-board"
  if [[ -f sdk/mcbtodo-client-0.15.0/Cargo.toml ]]; then
    reader="$demo/build/debug/sdk-daily"
  fi

  film() { env -i HOME="$demo" PATH=/usr/bin:/bin "$core" "$@"; }
  film workspace init 影展
  subtitles=$(film add 核对字幕 --ids)
  screening=$(film add 全片试放 --after "$subtitles" --ids)
  socket="$demo/.mcbtodo/state/mcbtodo-daemon.sock"
  env -i HOME="$demo" PATH=/usr/bin:/bin "$core" serve >"$demo/service.log" 2>&1 &
  pid=$!
  trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
  for i in {1..100}; do [[ -S "$socket" ]] && break; sleep 0.05; done
  [[ -S "$socket" ]] || { echo "Check $demo/service.log"; exit 1; }
  env -i HOME="$demo" PATH=/usr/bin:/bin "$reader" "$socket" "$demo/.mcbtodo/vault"
  film why "$screening"
)
```

Expect `2 visible items at sequence 2` and `全片试放  [blocked]` with the
subtitle check's ID. The new Rust program also prints `1 ready`. The portable
example prints just the count and sequence. **The final `)` stops the service.**
The shell variables go out of scope. You can delete the printed test directory
once you have checked the result.

To try a write, keep the extracted SDK directory and start the
[two-terminal exercise in Chinese](https://github.com/MCB-SMART-BOY/mcbtodo/blob/main/examples/sdk-daily/README.md)
from the beginning. Terminal A creates a **fresh workspace** and keeps its
service running. In terminal B, use the extracted `mcbtodo-client-0.15.0/`
directory and the new path from A. Check for `0 visible items at sequence 0`
before adding work. The exercise uses `preview`, then `complete`. Press Enter
to cancel or type the exact request ID to confirm. After a lost reply, use
`receipt` with that same ID. Do not repeat `complete`.

A connection failure calls for checking the service log, paths and contract.
`Credentials::from_env()` reads `MCB_SESSION` if set, otherwise it tries the
local owner cookie. An invalid ticket fails closed. For a named session,
pass `Credentials::from_file(ticket)?`. For a
[Linux TLS ticket](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/docs/scope-authorization.md#同机跨账号与跨设备),
use `Endpoint::remote()` with that ticket. Its address and trust anchor
stay together. A remote failure never redirects a write to a local workspace.

## Create and edit without a workbench

Use `DailyAction::Add { title }` for the current scope. The title must be
nonempty, free of NUL and at most 4096 UTF-8 bytes. Prepare from the displayed
board and request a preview before showing an approval control.

```no_run
use mcbtodo_client::{BoardSnapshot, ClientError, DailyAction, DailyReview, Session};

fn preview_add(session: &Session, board: &BoardSnapshot, title: String)
    -> Result<DailyReview, ClientError>
{
    let request = session.prepare_daily(
        board.cursor(), board.timezone(), [DailyAction::Add { title }],
    )?;
    session.preview(&request)
}
```

Show `changes()` and `conflicts()`. If preview fails, stop. Get the new ID
from `Receipt::created()` after confirmation. Refresh before preparing
`Rename`, `Inbox` or `Require`. Use `Item::segments()` for all appointments
and `Session::week` for one entry per visible work ID in the selected scope.

## Submit one intention

Replace the add action with `DailyAction::Complete(item)` for the subtitle
check. Retain the same review while the person decides. Save its marker
privately before sending. In this example the callback must durably save
the marker or return an error.

```no_run
use mcbtodo_client::{DailyReview, Session, SubmitOutcome};

fn decide(
    session: &Session,
    review: &DailyReview,
    approved: bool,
    save: impl FnOnce(&str) -> std::io::Result<()>,
) -> std::io::Result<Option<SubmitOutcome>> {
    if !approved {
        return Ok(None);
    }
    save(&review.pending().to_string())?;
    Ok(Some(session.confirm(review)))
}
```

| `SubmitOutcome` | Next step |
|---|---|
| `Acknowledged(receipt)` | Record the decision. `commit() == None` means no net change. Refresh separately, even if the first refresh fails. |
| `Review(review)` | Show this review and get a fresh decision. |
| `NotSent(reason)` | This attempt never reached the service. Correct the local problem. |
| `Rejected(reason)` | The service refused this attempt. Recheck access and refresh a stale board before a new decision. |
| `OutcomeUnknown { pending, .. }` | Retain the marker and look up the original request. Never retry the write automatically. |

## Dispatch and recovery

After a restart reconnect to the original workspace, generation, user,
session and scope. The marker can identify a request but cannot replay it.

```no_run
use mcbtodo_client::{ClientError, Pending, Receipt, Session};

fn recover(session: &Session, saved: &str) -> Result<Receipt, ClientError> {
    let pending: Pending = saved.parse()?;
    session.reconcile(&pending)
}
```

A missing or inaccessible receipt leaves the outcome unresolved. If all
you have is the request ID, use `Session::receipt` in the same context.
A receipt tells you what happened then. Read the current board to see
whether a later commit undid the completion. Clear protected views on loss
of access. Never log tickets or private markers.

With `interactive`, inspect `workspace::WorkspaceError` using `phase`,
`cause.as_str()`, `reason` and `recovery()`. A plan or grant has its own
outcome. Reopen the plan or check access and audit records after uncertainty.
`Desk::pending_write()` tracks a daily lookup. A cleanup warning or
`SavedAwaitingRefresh` leaves the saved decision intact.

## Reviewing scope material

With `interactive`, `Workspace::notes()` binds subsequent drafts in the
session to the latest successful read. Show the ordered material and
revisions from `PlanReview::basis()` and report any omissions. When the
material changes, read it again and draft anew. `issues()` lists blockers,
including unknown reasons. `conflicts()` lists advisory overlaps. Respect
redactions. Publish matches from `Desk::scan_materials` only after its
final authorization check succeeds. Use the original `expected_revision`
when editing a document.

## A local project chosen by the user

On Linux, a local desktop owner can use `host,native-agent` with
`Desk::calendar`. Check `can_select_project_agent()`, then use
`review_agent_project("codex", path)` or the `"opencode"` variant.
Show `program()` and `path()` before calling `select_project_agent`.
Selection sends nothing. Bind reviewed input to `agent_project().cloned()`.
Even selecting the same directory again creates a new destination.

Only send locally initiated, reviewed input through `ask_checked`. The SDK
starts `codex app-server` or `opencode acp` with the original settings and
approvals. It removes `MCB_SESSION` from the child environment. The project
is a starting directory. The program can use the OS account’s files, tools
and logins.
Show each `agent_approval()` and call `answer_agent(id, allow)` once.
`cancel_agent()` cannot undo earlier effects. Inspect `question_progress()`
and `question_reply()` for this attempt. Never automatically relay inbox
content or replay an uncertain question. For a one-shot resource question,
explicitly choose a restricted connection instead.

## Conversation APIs in a local build

**These additions require the local source tree.** The published
`mcbtodo-client 0.15.0` and the portable SDK from core 0.12.2 lack these
additions. The installation example and `ask_checked` above still apply
to the release. For development, point the dependency at the local
`crates/client` and check the resolved package's `[package.metadata.mcbtodo]`
for `conversation-api = 1`. Both builds report the same package version.

### Keep a different version of the conversation

Enable `interactive`. Save `Desk::conversation_id()` and use
`archived_messages(chat)` to read the current window's snapshot. For two
question and answer pairs, `fork_conversation(2, "Shorter subtitles")`
keeps the first pair in a new active chat and leaves the original intact.
Choose the number of messages before a user question or after the last
complete reply. Branch before any unresolved turn. On a concurrent change,
refresh and choose again.

Pass only the original user input to `Conversation::suggested_title(message)`.
Keep expanded material and tool output out of sidebar titles.

The branch copies display text and attribution. Select the recipient again.
No native session, tool records, plan links or approvals transfer. Review
any excerpt before explicitly sharing it. Drop stale views on a change of
identity, scope, workspace generation or access.

The recent history holds 100 messages per chat. With local storage,
read `earlier_text()` and pass that snapshot to
`change_earlier(&snapshot, EarlierChange::Enable)` to retain eligible
prose as it leaves recent history. This is off by default. `Pause` keeps
existing text. `Clear` erases the earlier text and count and stops retention.
A stale snapshot requires another read and review. `lines()` returns up to
2,048 entries oldest first, limited to 64 KiB each and 4 MiB encoded in
total. `skipped()` counts capacity omissions. This private reading history
never feeds model input automatically. An `earlier_warning()` can mean a gap
in that history. Never resend a question to repair one.

### Send a reviewed question

Use Linux with `native-agent`, adding `host` for `Desk::calendar`. Run
`ask_interactive(action, &skills, before)` or
`ask_with_attachments(action, &skills, &parts, before)` on a worker.
Use `DeskAction::Ask { prompt, focus }` and `|_| Ok(())` if there is no
pre-send step. Handle incoming requests on a clone of the same window's
`Desk`. The SDK rechecks the recipient, permission and content before
sending. A different temporary endpoint or a reselected project requires
fresh review even if the model name matches.

* Preview immutable `TurnAttachment::text(name, body)` or
  `TurnAttachment::png(raw)` content with `as_text()` or `as_png()`.
  Run `check_attachments(&parts)`. Both `send` and `focus` permissions are
  required. For a local project, keep lookups beneath the directory handle
  from `project_picker_root()` and discard it when the selection changes.
* Send at most four parts. Use plain filenames and up to 48 KiB of UTF-8
  text combined. The encoded question including text, work and skills must
  fit in 64 KiB. Static PNGs accept up to 8 MiB each before re-encoding
  and 5 MiB total afterwards. Codex accepts image blocks. ACP must also
  advertise image input at startup. On `ImageUnsupported`, ask the user
  how to proceed. Chat history records attachment counts. The recipient
  may retain the content.

### Handle a foreground Codex turn

* Read `agent_questions()` and show the non-secret questions in order.
  Use the literal option label unless `allow_text()` permits free text.
  Call `answer_questions(group.id, Some(answers))` once, or pass `None`
  to decline the group. A local acceptance grants no tool permission.
* Read `agent_turn_info()` for the current or most recent turn. If a
  question fails before the turn starts, you may still see the previous
  report. Check the turn ID and skip usage for `QuestionProgress::NotSent`.
  Only when `info.can_steer` is true, call
  `steer_agent(info.id, text)` with up to 4,096 bytes of non-command text.
  Match the returned local ID against `info.supplement` on the same turn.
  `Queued` and `Sending` are pending. `Accepted` and `Rejected` describe
  the program's response to that supplement. `NotSent` and `Unconfirmed`
  distinguish unsent input from missing confirmation. Never replay it
  automatically.
* Show only reported measurements. `info.metrics.duration_ms` covers the
  turn. `tool_ms` sums the `timed_tools` durations, which may overlap.
  `retries` counts retry notices. For `info.tokens`, `last_input` already
  includes `last_cached`. Use a positive `window` for context share.
  `last_total` covers the latest report. Never sum the cumulative `total`.
  Keep rerouted turns separate by original selection and connection.
  After `metrics.rerouted`, wait for fresh usage and leave the actual
  model unconfirmed. Account limits in `primary` and `secondary` report
  percent used. Keep missing periods, reset times and usage distinct from
  zero. None of these figures establish charges.

An `AgentProcessExit` identifies an early disconnect in `Project` or
`Restricted` mode. Inspect the worker's `question_progress()` for delivery.
On `Unknown`, check the original program, tools and receipts before
acting. On `Received`, inspect `question_reply()` even if publishing a
draft failed. Keep `interrupted_prompt()` read-only. It can include
private material.

## A delegated member run

Enable `interactive` and open a `workspace::ToolSession` for a named,
non-admin member in the assigned item's home scope. The trusted host keeps
the member's read/write ticket and exposes only the
[single-work MCP stream](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/docs/mcp-daily.md#allow-run).
The ticket still grants ordinary read/write access. Processes under the
same OS account share that account's access to files.

Keep the original `ToolSession`. Call `session.workspace()` for each operation.
`submit_run` consumes its `Workspace`, leaving the session available for checks.

1. Read `session.workspace().run_status(item)?`. Check the member, scope and
   `can_start`, or check `can_finish` and the active run ID for a finish or stop.
   In Codex, keep per-call approval enabled and show the complete request.
2. Save the work ID, a fresh request ID, the run ID and the operation before
   calling `session.workspace().submit_run(item, status.base, request_id, run, action)`
   once. A successful finish awaits human review.
3. If the reply is lost, call
   `session.workspace().run_receipt(item, request_id, run, operation)` with
   those original values in the same workspace generation and session.
   `Ok(None)` leaves the result unresolved. Never infer success from the
   latest status or replay the write. Revoke dedicated access after use.

## Optional features

| Need | Enable |
|---|---|
| Discover an installed core and inspect manifests | `host`. `host::installed()` verifies build info. Use an absolute `MCB_RUNTIME_DIR` to override the application directory. Discovery does not search PATH. |
| Open a workbench | `host,interactive`. On macOS and Windows `Desk::calendar` or `Target::connect` can launch a matching local core over private pipes. On Android the app host first opens its in-process workspace. |
| Use typed controls, plans, access snapshots or Vault operations | `interactive`. Inspect `Desk::write_status()` after a write. A lost plan reply requires a new read and review. |
| Use Linux model adapters | `native-agent`. Other systems reject native program dispatch. |
| Read external resources on Linux | `msgvault` for delegated loopback email or `vault-service` for ticketed TLS resources. Each enables `interactive`. |
| Connect to a Linux Markdown service | `markdown`. Import `daily` and `WorkspacePaths` from `daemon_client::markdown`. |
| Provide the core CLI's local executor callback | `terminal`. Ordinary SDK consumers only need the running service. |

## Sharing a local model service

On Linux with `native-agent`, call `Desk::service_options` for `codex`, `opencode` or `pi`.
Show the loopback URL and other programs using that address before an edit.
Use `Desk::save_service_binding` with the original entry, the edited model
and the reviewed list of programs. Each program keeps its own model and
default. If the entry changed, read it again and ask the user to review it.
Pi supports restricted single-turn text requests. Other platforms reject
these calls.

## Selecting a resource from a Vault

Use `Vault::operations()` to distinguish denied access from an unsupported
operation. Clear old data if access is lost. Check the original source,
session and revision again before sharing. The loopback email adapter
supports browsing and text retrieval without persistent citation identity.
For a TLS resource, check the root and epoch before resolving a citation.
Reading a citation grants no access to the referenced material.

Show the actual text and destination returned by `Desk::review_for_agent`.
Dropping the review cancels the operation. An explicit `ask` sends a single
question without tools or chat history. Encoded material and question together
must fit within 64 KiB. The model provider may retain input. See the
[resource lifecycle and fixtures](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/docs/vault-sources.md).

## Development

From a source checkout with stable Rust, run
`cargo test --locked -p mcbtodo-client --doc`. On Linux,
`cargo xtask smoke sdk` exercises two windows, a lost write reply, plan
review and revoked grants against a temporary service. Include both
versions and a minimal synthetic example when reporting a bug. For
vulnerabilities, follow the security policy and keep details private.

[Contributing](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/CONTRIBUTING.md) ·
[Report a problem](https://github.com/MCB-SMART-BOY/mcbtodo/issues) ·
[Security](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/SECURITY.md) ·
[Apache-2.0](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/LICENSE)
