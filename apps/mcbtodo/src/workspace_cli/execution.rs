//! Construct an ordinary request. The resident owns admission and the decision.
use super::{Action, Client, Cursor, Id, Result, Subcommand, ensure, input};
use chrono::Utc;
use mcbtodo_domain::workspace::{Assignment, Performer, RunUpdate};

#[derive(Subcommand)]
pub(crate) enum Edit {
    /// Replace all assignment roles. This grants no access.
    Assign {
        item: Id,
        /// User UUID of the assigned member.
        member: Id,
        /// User UUID. The assigning user reviews by default.
        #[arg(long)]
        reviewer: Option<Id>,
        /// User UUID. Repeat to keep multiple observers.
        #[arg(long)]
        observer: Vec<Id>,
    },
    /// Record an attempt or review. Does not launch a program or complete the work.
    Run {
        #[command(subcommand)]
        command: Run,
    },
}

#[derive(Subcommand)]
pub(crate) enum Run {
    /// Record a start as the authenticated member. Supply a fresh run UUID.
    Start { item: Id, run: Id },
    /// Read a result from stdin (1–8192 UTF-8 bytes). Success awaits review.
    Finish { item: Id, run: Id, outcome: Outcome },
    /// Read the reason from stdin (1–8192 UTF-8 bytes).
    Stop { item: Id, run: Id },
    /// Read feedback from stdin (up to 4096 UTF-8 bytes, required for return).
    Review {
        item: Id,
        run: Id,
        decision: Decision,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub(crate) enum Outcome {
    Success,
    Failure,
}
#[derive(Clone, Copy, clap::ValueEnum)]
pub(crate) enum Decision {
    Approve,
    Return,
}

fn message(limit: u64, required: bool) -> Result<String> {
    let text = String::from_utf8(input(limit)?)?;
    ensure!(!text.contains('\0'), "NUL is not allowed");
    ensure!(
        !required || !text.trim().is_empty(),
        "expected nonblank text on stdin"
    );
    Ok(text)
}

impl Edit {
    // Read the whole pipe before acquiring an offline workspace lock.
    pub(super) fn body(&self) -> Result<String> {
        match self {
            Self::Run {
                command: Run::Finish { .. } | Run::Stop { .. },
            } => message(8192, true),
            Self::Run {
                command: Run::Review { decision, .. },
            } => message(4096, matches!(decision, Decision::Return)),
            _ => Ok(String::new()),
        }
    }

    pub(super) fn request(
        self,
        client: &mut Client,
        scope: Id,
        body: String,
    ) -> Result<(Cursor, Action)> {
        let identity = client.whoami()?;
        ensure!(identity.scope == scope, "check the selected scope");
        let (item, action) = match self {
            Self::Assign {
                item,
                member,
                reviewer,
                observer,
            } => {
                let assignment = Assignment {
                    executor: Some(Performer::Member(member)),
                    reviewer: Some(reviewer.map_or(Performer::Me, Performer::Member)),
                    observers: observer.into_iter().map(Performer::Member).collect(),
                };
                (
                    item,
                    Action::Assign {
                        id: item,
                        assignment,
                    },
                )
            }
            Self::Run { command } => {
                let at = Utc::now();
                let update = match command {
                    Run::Start { item, run } => RunUpdate::Start {
                        item,
                        run,
                        at,
                        executor: Performer::Member(identity.user.id),
                    },
                    Run::Finish { item, run, outcome } => RunUpdate::Finish {
                        item,
                        run,
                        at,
                        success: matches!(outcome, Outcome::Success),
                        result: body,
                    },
                    Run::Stop { item, run } => RunUpdate::Stop {
                        item,
                        run,
                        at,
                        reason: body,
                    },
                    Run::Review {
                        item,
                        run,
                        decision,
                    } => RunUpdate::Review {
                        item,
                        run,
                        approve: matches!(decision, Decision::Approve),
                        feedback: body,
                    },
                };
                (update.item(), Action::Run { update })
            }
        };
        let (base, work) = client.resolve(vec![item.to_string()])?;
        ensure!(
            matches!(work.as_slice(), [w] if w.id == item && w.home == scope),
            "choose the work item's home scope"
        );
        ensure!(
            identity.cursor == base,
            "workspace changed, review the assignment again"
        );
        Ok((base, action))
    }
}
