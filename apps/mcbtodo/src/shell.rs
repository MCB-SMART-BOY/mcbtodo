//! Device tickets remain separate from the portable workspace.
use crate::workspace_cli::{Client, emit, timezone};
use anyhow::{Context, Result, bail, ensure};
use clap::Subcommand;
use mcbtodo_client::desk::Desk;
use mcbtodo_domain::{
    Id,
    workspace::{
        access::{Admin, Right},
        service::{Command, Reply},
    },
};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::workspace::Access;
use serde_json::json;
use std::{
    collections::BTreeSet,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
};

mod stream;

#[derive(Subcommand)]
pub(super) enum Commands {
    /// Show the active User, session, Scope and current grants.
    Whoami,
    /// Show the current Scope's directly linked Markdown descriptions as JSON.
    Notes,
    /// Manage workspace identities. A User may work through any input.
    User {
        #[command(subcommand)]
        command: Users,
    },
    /// Issue or close an exact-Scope session. Select a ticket with MCB_SESSION.
    Session {
        #[command(subcommand)]
        command: Sessions,
    },
    /// Issue one grant. Delegation requires one covering --via grant.
    Grant {
        user: Id,
        /// Comma-separated. "tool" permits one-off approvals, "decide" permits shared plan decisions.
        #[arg(long, value_name = "read,notes,draft,decide,tool,write,delegate")]
        rights: String,
        #[arg(long)]
        via: Option<Id>,
    },
    /// List my active grants and delegations. The owner sees all grants.
    Grants,
    /// Revoke this path and all grants delegated through it.
    Revoke { id: Id },
    /// Inspect committed receipts after a sequence number, oldest first.
    Audit {
        #[arg(long, default_value_t = 0)]
        after: u64,
        #[arg(long, default_value_t = 100)]
        limit: usize,
    },
    /// Enter a Scope Shell. One JSON result per line when piped. /exit to close.
    Shell {
        #[arg(long,value_parser=mcbtodo_client::parse_day)]
        date: Option<chrono::NaiveDate>,
        /// Stream JSON lines. Wait for approval before /allow ID or /deny ID. /stop interrupts the reply.
        #[arg(long)]
        events: bool,
    },
}
#[derive(Subcommand)]
pub(super) enum Users {
    Add { name: String },
    List,
}
#[derive(Subcommand)]
pub(super) enum Sessions {
    /// See issued sessions and close lost credentials by ID.
    List,
    Open {
        user: Id,
        #[arg(long)]
        out: PathBuf,
    },
    Close {
        id: Id,
    },
}

fn open(client: &mut Client, root: &Path, user: Id, out: &Path) -> Result<Reply> {
    let Reply::Identity(info) = client.call(Command::Whoami)? else {
        bail!("expected identity")
    };
    ensure!(info.user.owner, "workspace owner required");
    let dir = out
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    ensure!(
        !dir.starts_with(root.canonicalize()?),
        "keep session files outside the workspace"
    );
    let id = Id::new_v4();
    let (bytes, verifier) = Access::issue(&info.cursor, id, info.scope);
    let mut file = tempfile::NamedTempFile::new_in(&dir)?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    // Publish first. Even if the answer is lost, the owner knows which
    // credential to verify or close. Never overwrite another session.
    file.persist_noclobber(dir.join(out.file_name().context("expected ticket file")?))?;
    std::fs::File::open(&dir)?.sync_all()?;
    client
        .call(Command::Admin(Admin::Open { id, user, verifier }))
        .with_context(|| {
            format!(
                "check session {id} before discarding the ticket at {}",
                out.display()
            )
        })
}
fn rights(s: &str) -> Result<BTreeSet<Right>> {
    s.split(',')
        .map(|s| {
            Right::ALL
                .into_iter()
                .find(|r| r.to_string() == s.trim())
                .with_context(|| format!("unknown right {s}"))
        })
        .collect()
}
pub(super) fn run(
    paths: &WorkspacePaths,
    root: PathBuf,
    zone: Option<chrono_tz::Tz>,
    scope: Option<Id>,
    cmd: Commands,
) -> Result<()> {
    if let Commands::Shell { date, events } = cmd {
        let open = Desk::open_in;
        #[cfg(target_os = "linux")]
        let open = if io::stdin().is_terminal() && io::stdout().is_terminal() {
            Desk::interactive
        } else {
            open
        };
        return interact(
            open(paths, root, timezone(paths, zone)?, date, scope)?,
            events,
        );
    }
    let mut client = Client::new(paths, root.clone(), false).in_scope(scope);
    let answer = match cmd {
        Commands::Whoami => client.call(Command::Whoami)?,
        Commands::Notes => client.call(Command::ScopeNotes)?,
        Commands::Session {
            command: Sessions::Open { user, out },
        } => open(&mut client, &root, user, &out)?,
        _ => client.call(Command::Admin(match cmd {
            Commands::User {
                command: Users::Add { name },
            } => Admin::AddUser { name },
            Commands::User {
                command: Users::List,
            } => Admin::Users,
            Commands::Session {
                command: Sessions::Close { id },
            } => Admin::Close { id },
            Commands::Session {
                command: Sessions::List,
            } => Admin::Sessions,
            Commands::Grant {
                user,
                rights: spec,
                via,
            } => Admin::Grant {
                user,
                rights: rights(&spec)?,
                via,
            },
            Commands::Grants => Admin::Grants,
            Commands::Revoke { id } => Admin::Revoke { id },
            Commands::Audit { after, limit } => Admin::Audit { after, limit },
            _ => unreachable!(),
        }))?,
    };
    match answer {
        Reply::Identity(i) => emit(i),
        Reply::ScopeNotes(n) => emit(n),
        Reply::User(u) => emit(u),
        Reply::Users(u) => emit(u),
        Reply::Grant(g) => emit(g),
        Reply::Grants(g) => emit(g),
        Reply::Audit(rows) => emit(rows),
        Reply::Session(s) => emit(s),
        Reply::Sessions(rows) => emit(rows),
        _ => bail!("unexpected identity response"),
    }
}

fn interact(mut desk: Desk, events: bool) -> Result<()> {
    let tty = !events && io::stdin().is_terminal() && io::stdout().is_terminal();
    let lines = stream::input();
    if tty {
        println!("Scope Shell   /help 查看命令   /stop 停止回复   /exit 离开");
    }
    loop {
        if tty {
            print!(
                "{} · {} · {} · {} > ",
                desk.user_name().escape_debug(),
                desk.scope_label().escape_debug(),
                desk.agent_name(),
                desk.focus_title().unwrap_or("未选中工作").escape_debug()
            );
            io::stdout().flush()?;
        }
        let Ok((_, line)) = lines.recv() else { break };
        let line = line?;
        if line.trim() == "/exit" {
            break;
        }
        let mut output = stream::Output::new(tty, events);
        let result = if line.split_whitespace().next() == Some("/ask") {
            output.ask(&mut desk, &line, &lines)
        } else {
            desk.send_line(&line)
        };
        match result {
            Ok(()) => {
                let message = desk
                    .messages
                    .last()
                    .map(|m| m.text.as_str())
                    .unwrap_or_default();
                if tty {
                    output.finish(message);
                } else {
                    emit(
                        json!({"ok":true,"message":message,"agent":desk.agent_name(),"scope":desk.scope,"user":desk.user_id(),"cursor":desk.view.cursor,"plan":desk.plan.as_ref().map(|p|p.id)}),
                    )?
                }
            }
            Err(e) if tty => output.error(&format!("{e:#}")),
            Err(e) => emit(json!({"ok":false,"error":format!("{e:#}")}))?,
        }
    }
    Ok(())
}
