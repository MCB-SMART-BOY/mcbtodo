//! Android's local owner uses the same daily decisions and SQLite receipts as
//! the desktop's private workspace owner. It does not accept a caller identity
//! or an arbitrary core command.

pub mod handoff;
mod transfer;

use std::{fs, path::Path, sync::Mutex};

use chrono::NaiveDate;
use chrono_tz::Tz;
use mcbtodo_application::workspace::{Resident, Workspace};
use mcbtodo_domain::{
    Id, WorkItemStatus,
    time::{DateSpan, date_window},
    workspace::{
        Action, Cursor, Request,
        access::Caller,
        service::{Command, FailureCode, Reply},
    },
};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Operation {
    List,
    Add,
    Edit,
    Complete,
    Reopen,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    op: Operation,
    title: Option<String>,
    id: Option<Id>,
    cursor: Option<String>,
    request_id: Option<Id>,
    timezone: Option<Tz>,
    date: Option<NaiveDate>,
}

#[derive(Serialize)]
struct Item {
    id: Id,
    title: String,
    done: bool,
    ready: bool,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Failure {
    Invalid,
    Conflict,
    Unknown,
    Unavailable,
    Upgrade,
}

impl Failure {
    fn response(self) -> String {
        json!({"ok":false, "code":self, "items":[]}).to_string()
    }
}

impl Input {
    fn request(self) -> Result<Option<Request>, Failure> {
        use Failure::Invalid;
        let Self {
            op,
            id,
            title,
            cursor,
            request_id,
            ..
        } = self;
        if let Operation::List = op {
            return if id.is_none() && title.is_none() && cursor.is_none() && request_id.is_none() {
                Ok(None)
            } else {
                Err(Invalid)
            };
        }
        let request_id = request_id.filter(|id| !id.is_nil()).ok_or(Invalid)?;
        let base: Cursor = serde_json::from_str(&cursor.ok_or(Invalid)?).map_err(|_| Invalid)?;
        if id.is_some_and(|id| id.is_nil()) {
            return Err(Invalid);
        }
        let action = match (op, id, title) {
            (Operation::Add, None, Some(title)) => Action::Add {
                // Reconstruct exactly the same command after a lost JNI result.
                id: Id::new_v5(&request_id, b"mcbtodo-mobile/add"),
                home: base.root,
                title,
                requires: vec![],
            },
            (Operation::Edit, Some(id), Some(title)) => Action::Edit { id, title },
            (Operation::Complete, Some(id), None) => Action::Done { items: vec![id] },
            (Operation::Reopen, Some(id), None) => Action::Reopen { items: vec![id] },
            _ => return Err(Invalid),
        };
        Ok(Some(Request {
            request_id,
            base,
            actions: vec![action],
        }))
    }
}

fn open(root: &Path, initialize: bool) -> anyhow::Result<Resident> {
    // Never turn a failed open, a staged creation or an interrupted write into
    // a new workspace. Only the first list may initialize an absent/empty root.
    let empty = initialize && (!root.try_exists()? || fs::read_dir(root)?.next().is_none());
    if empty {
        anyhow::ensure!(
            !handoff::has_selection_data(root)?,
            "missing selected workspace"
        );
        // A process kill during creation must not strand .mcb-init at the
        // live path. Build the empty store next to it and publish in one
        // rename. The app never accepts user writes in a staging directory.
        let parent = root
            .parent()
            .ok_or_else(|| anyhow::anyhow!("missing app files directory"))?;
        let stage = tempfile::Builder::new()
            .prefix(".mcb-first-open-")
            .tempdir_in(parent)?;
        drop(Workspace::create(stage.path(), "我的工作")?);
        fs::rename(stage.path(), root)?;
        let _ = stage.keep();
        fs::File::open(parent)?.sync_all()?;
    }
    Resident::new(Workspace::open(root)?, 1)
}

fn submit(owner: &mut Resident, request: Request, zone: Tz) -> Result<(), Failure> {
    let request_id = request.request_id;
    let command = Command::Daily {
        request,
        timezone: zone.name().into(),
        preview: false,
        confirm: None,
    };
    // The application looks up the UUID and checks the original content
    // before rejecting a stale cursor. A retry must not add another item.
    let reply = owner.handle_as(Caller::local("android"), command);
    if owner.uncertain() {
        return Err(Failure::Unknown);
    }
    match reply {
        Ok(Reply::Receipt(receipt)) if receipt.request_id == request_id => Ok(()),
        Err(e) => Err(match e.downcast_ref::<FailureCode>() {
            Some(FailureCode::Conflict | FailureCode::RootChanged) => Failure::Conflict,
            Some(FailureCode::InvalidRequest | FailureCode::PermissionDenied) => Failure::Invalid,
            _ => Failure::Unknown,
        }),
        _ => Err(Failure::Unknown),
    }
}

fn run(root: &Path, request: &str) -> Result<String, Failure> {
    if !root.is_absolute() || root.is_symlink() {
        return Err(Failure::Invalid);
    }
    // Calls from successive activities can overlap. Release the SQLite owner
    // between calls, including after a panic or an uncertain commit.
    static GATE: Mutex<()> = Mutex::new(());
    let _guard = GATE.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Ok(operation) = serde_json::from_str::<transfer::Transfer>(request) {
        return transfer::run(root, operation).map_err(|_| Failure::Unavailable);
    }
    let input: Input = serde_json::from_str(request).map_err(|_| Failure::Invalid)?;
    let zone = input.timezone.unwrap_or(chrono_tz::UTC);
    let date = input.date;
    if let Some(day) = date {
        let span = DateSpan::new(day, day).map_err(|_| Failure::Invalid)?;
        date_window(span, zone).ok_or(Failure::Invalid)?;
    }
    let write = input.request()?;
    // A write may already be a replay after process death. If we cannot open
    // the owner or read back its state, the UI must retain the pending UUID.
    let unavailable = if write.is_some() {
        Failure::Unknown
    } else {
        Failure::Unavailable
    };

    let selected = transfer::selection(root)
        .and_then(|s| s.root(root))
        .map_err(|_| unavailable)?;
    let root = selected.as_path();
    if write.is_none()
        && matches!(
            mcbtodo_platform::workspace::manifest::requires_upgrade(root),
            Ok(true)
        )
    {
        return Err(Failure::Upgrade);
    }
    let mut owner = open(root, write.is_none()).map_err(|_| unavailable)?;
    let submitted = write.is_some();
    if let Some(request) = write {
        submit(&mut owner, request, zone)?;
    }
    // Full projection includes completed tasks and work outside the current
    // day. Readiness is determined by the domain's dependency graph.
    let command = Command::Board {
        calendar: true,
        timezone: zone.name().into(),
        date,
        since: None,
    };
    refresh(
        owner.handle_as(Caller::local("android"), command),
        submitted,
    )
}

// submit has already checked the receipt. A missing projection cannot
// change a confirmed write into an uncertain one or an empty board.
fn refresh(reply: anyhow::Result<Reply>, confirmed: bool) -> Result<String, Failure> {
    let unavailable = || {
        if confirmed {
            Ok(json!({"ok":true,"warning":"refresh_failed"}).to_string())
        } else {
            Err(Failure::Unavailable)
        }
    };
    let Ok(Reply::Board(board)) = reply else {
        return unavailable();
    };
    let Ok(cursor) = serde_json::to_string(&board.view.cursor) else {
        return unavailable();
    };
    let items: Vec<_> = board
        .view
        .rows
        .into_iter()
        .map(|row| Item {
            id: row.item.id,
            title: row.item.title,
            done: row.item.status == WorkItemStatus::Completed,
            ready: row.ready,
        })
        .collect();
    Ok(json!({"ok":true, "cursor":cursor, "items":items}).to_string())
}

#[test]
fn failed_projection_cannot_erase_a_confirmed_decision() {
    let failed = || Err(anyhow::anyhow!("private workspace"));
    assert!(matches!(
        refresh(failed(), false),
        Err(Failure::Unavailable)
    ));
    assert_eq!(
        refresh(failed(), true).ok(),
        Some(json!({"ok":true,"warning":"refresh_failed"}).to_string())
    );
}

/// Dispatch one request for the private workspace in the app's files directory.
pub fn dispatch(root: &Path, request: &str) -> String {
    std::panic::catch_unwind(|| run(root, request))
        .unwrap_or(Err(Failure::Unknown))
        .unwrap_or_else(Failure::response)
}
