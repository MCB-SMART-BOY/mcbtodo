//! Device tickets remain separate from the portable workspace.
use crate::workspace_cli::{Target, client, emit, timezone};
#[cfg(unix)]
use anyhow::Context;
use anyhow::Result;
use clap::Subcommand;
#[cfg(unix)]
use mcbtodo_client::desk::{Desk, QuestionProgress, UnconfirmedPlan, WriteStatus};
use mcbtodo_domain::Id;
#[cfg(unix)]
use mcbtodo_domain::workspace::access::Right;
use mcbtodo_platform::WorkspacePaths;
#[cfg(unix)]
use serde_json::json;
#[cfg(unix)]
use std::{
    collections::BTreeSet,
    io::{self, IsTerminal, Write},
    net::SocketAddr,
    path::PathBuf,
};

#[cfg(unix)]
mod stream;

#[derive(Subcommand)]
pub(super) enum Commands {
    /// Show the active User, session, Scope and current grants.
    Whoami,
    /// Show the current Scope's directly linked Markdown descriptions as JSON.
    Notes,
    /// Monday to Sunday, plus carry-over and unplanned work, grouped by work ID.
    Week {
        #[arg(long)]
        date: Option<chrono::NaiveDate>,
        #[arg(long)]
        json: bool,
    },
    /// Inspect workspace identities. A User may work through any input.
    User {
        #[command(subcommand)]
        command: Users,
    },
    /// Inspect exact-Scope sessions. Select a ticket with MCB_SESSION.
    Session {
        #[command(subcommand)]
        command: Sessions,
    },
    /// Manage the direct User members of an existing subject Scope.
    #[cfg(unix)]
    Team {
        #[command(subcommand)]
        command: Teams,
    },
    /// Issue one grant. Delegation requires one covering --via grant.
    #[cfg(unix)]
    Grant {
        user: Id,
        /// Use read plus optional notes,citations,draft,decide,tool,write,delegate.
        /// For root management use manage or manage,delegate separately.
        #[arg(long, value_name = "RIGHTS")]
        rights: String,
        #[arg(long)]
        via: Option<Id>,
    },
    /// List my active grants and delegations. Management credentials see all grants.
    Grants,
    /// Revoke this path and all grants delegated through it.
    #[cfg(unix)]
    Revoke { id: Id },
    /// Inspect committed receipts after a sequence number, oldest first.
    Audit {
        #[arg(long, default_value_t = 0)]
        after: u64,
        #[arg(long, default_value_t = 100)]
        limit: usize,
    },
    /// Enter a Scope Shell. One JSON result per line when piped. /exit to close.
    #[cfg(unix)]
    Shell {
        #[arg(long,value_parser=mcbtodo_client::parse_day)]
        date: Option<chrono::NaiveDate>,
        /// Stream JSON lines. Wait for approval before /allow ID or /deny ID. /stop interrupts the reply.
        #[arg(long)]
        events: bool,
    },
}
#[cfg(unix)]
#[derive(Subcommand)]
pub(super) enum Teams {
    List {
        team: Id,
    },
    Add {
        team: Id,
        user: Id,
    },
    Remove {
        team: Id,
        user: Id,
    },
    /// Replace one member atomically, retaining the team grants.
    Replace {
        team: Id,
        from: Id,
        to: Id,
    },
    /// Grant to the roster. Use manage or manage,delegate only at the root.
    Grant {
        team: Id,
        #[arg(long)]
        rights: String,
    },
}
#[derive(Subcommand)]
pub(super) enum Users {
    #[cfg(unix)]
    Add {
        name: String,
    },
    List,
}
#[derive(Subcommand)]
pub(super) enum Sessions {
    /// See issued sessions, including closed credentials.
    List,
    #[cfg(unix)]
    Open {
        user: Id,
        #[arg(long)]
        out: PathBuf,
        /// Bind the issued ticket to this TLS service (IP:PORT).
        #[arg(long, requires = "ca", value_name = "IP:PORT")]
        connect: Option<SocketAddr>,
        /// Embed the trusted CA certificate for --connect.
        #[arg(long, requires = "connect", value_name = "PEM")]
        ca: Option<PathBuf>,
        /// Issue a root management ticket. Ordinary tickets never gain management rights.
        #[arg(long)]
        management: bool,
    },
    #[cfg(unix)]
    Close { id: Id },
}

#[cfg(unix)]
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
#[cfg(unix)]
pub(super) fn desk(
    paths: &WorkspacePaths,
    target: Target,
    zone: chrono_tz::Tz,
    date: Option<chrono::NaiveDate>,
    scope: Option<Id>,
) -> Result<Desk> {
    #[cfg(target_os = "linux")]
    if !target.is_named()
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && let Some(root) = target.local_path()
    {
        return Desk::interactive(paths, root.to_owned(), zone, date, scope);
    }
    Desk::open_target(paths, target, zone, date, scope)
}

pub(super) fn run(
    paths: &WorkspacePaths,
    target: Target,
    zone: Option<chrono_tz::Tz>,
    scope: Option<Id>,
    cmd: Commands,
) -> Result<()> {
    #[cfg(unix)]
    if let Commands::Shell { date, events } = cmd {
        return interact(
            desk(paths, target, timezone(paths, zone)?, date, scope)?,
            events,
        );
    }
    let mut client = client(paths, target, false, scope)?;
    match cmd {
        Commands::Whoami => emit(client.whoami()?),
        Commands::Week { date, .. } => emit(client.week(timezone(paths, zone)?, date)?),
        Commands::Notes => emit(client.notes()?),
        #[cfg(unix)]
        Commands::Session {
            command:
                Sessions::Open {
                    user,
                    out,
                    connect,
                    ca,
                    management,
                },
        } => emit(client.issue_ticket_at(user, &out, management, connect.zip(ca.as_deref()))?),
        #[cfg(unix)]
        Commands::User {
            command: Users::Add { name },
        } => emit(client.add_user(name)?),
        Commands::User {
            command: Users::List,
        } => emit(client.users()?),
        #[cfg(unix)]
        Commands::Session {
            command: Sessions::Close { id },
        } => emit(client.close_session(id)?),
        Commands::Session {
            command: Sessions::List,
        } => emit(client.sessions()?),
        #[cfg(unix)]
        Commands::Grant {
            user,
            rights: spec,
            via,
        } => emit(client.grant(user, rights(&spec)?, via)?),
        #[cfg(unix)]
        Commands::Team { command } => match command {
            Teams::List { team } => emit(client.roster(team)?),
            Teams::Add { team, user } => emit(client.edit_roster(team, None, Some(user))?),
            Teams::Remove { team, user } => emit(client.edit_roster(team, Some(user), None)?),
            Teams::Replace { team, from, to } => {
                emit(client.edit_roster(team, Some(from), Some(to))?)
            }
            Teams::Grant { team, rights: spec } => emit(client.grant_team(team, rights(&spec)?)?),
        },
        Commands::Grants => emit(client.grants()?),
        #[cfg(unix)]
        Commands::Revoke { id } => emit(client.revoke(id)?),
        Commands::Audit { after, limit } => emit(client.audit(after, limit)?),
        #[cfg(unix)]
        Commands::Shell { .. } => unreachable!(),
    }
}

#[cfg(unix)]
fn interact(mut desk: Desk, events: bool) -> Result<()> {
    let tty = !events && io::stdin().is_terminal() && io::stdout().is_terminal();
    let lines = stream::input();
    if tty {
        println!("Scope Shell   /help 查看命令   /stop 停止回复   /exit 离开");
    }
    loop {
        if tty {
            if let Some(pending) = desk.pending_write() {
                println!("正在核对请求 {} · /write-status 查看状态", pending.id());
            }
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
        let asking = line.split_whitespace().next() == Some("/ask");
        let result = if asking {
            // send_line can fail in the preflight before it enters the agent.
            desk.reset_turn_progress();
            output.ask(&mut desk, &line, &lines)
        } else {
            desk.send_line(&line)
        };
        let question = asking.then(|| desk.question_progress());
        let question_status = question.map(|progress| match progress {
            QuestionProgress::NotSent => "not_sent",
            QuestionProgress::Unknown => "unknown",
            QuestionProgress::Received => "received",
        });
        let (status, pending) = match desk.write_status() {
            WriteStatus::Ready => ("ready", None),
            WriteStatus::SavedAwaitingRefresh => ("saved_awaiting_refresh", None),
            WriteStatus::Pending(p) => ("pending", Some(p.id().to_string())),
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
                        json!({"ok":pending.is_none().then_some(true),"write_status":status,"question_status":question_status,"pending_request":pending,"code":desk.pending_reason().map(|e|e.as_str()),"cleanup_failed":desk.write_cleanup_failed(),"message":message,"agent":desk.agent_name(),"scope":desk.scope,"user":desk.user_id(),"cursor":desk.view.cursor,"plan":desk.plan.as_ref().map(|p|p.id)}),
                    )?
                }
            }
            Err(e) if e.is::<UnconfirmedPlan>() => {
                if tty {
                    output.finish(&e.to_string());
                } else {
                    let plan = e
                        .downcast_ref::<UnconfirmedPlan>()
                        .and_then(|unknown| unknown.id);
                    emit(
                        json!({"ok":null,"write_status":"plan_unconfirmed","question_status":question_status,"plan":plan,"message":e.to_string()}),
                    )?;
                }
            }
            Err(e) => {
                let workspace = e.downcast_ref::<mcbtodo_client::workspace::WorkspaceError>();
                let cause = workspace
                    .map(|error| error.cause)
                    .or_else(|| e.downcast_ref::<mcbtodo_client::ClientError>().copied());
                let message = match question {
                    Some(QuestionProgress::Unknown) => {
                        "本轮回复未确认，请先核对工具和共享计划，切勿重复发送。".into()
                    }
                    Some(QuestionProgress::Received) => {
                        "已收到本轮回复，后续操作失败，请核对共享计划。".into()
                    }
                    _ => cause.map_or_else(|| e.to_string(), |error| error.to_string()),
                };
                if tty {
                    output.error(&message);
                    continue;
                }
                emit(
                    json!({"ok":false,"write_status":status,"question_status":question_status,"pending_request":pending,
                    "phase":workspace.map(|error|error.phase.as_str()),"code":cause.map(|error|error.as_str()),
                    "reason":cause.and_then(|error|error.reason()),"error":message}),
                )?;
            }
        }
    }
    Ok(())
}
