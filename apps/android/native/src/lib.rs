//! Android's local owner uses the same daily decisions and SQLite receipts as
//! the desktop's private workspace owner. Only the app's own Java bridge calls
//! this API. It never accepts a caller identity or an arbitrary core command.

pub mod handoff;
mod transfer;

use std::{fs, path::Path, sync::Mutex};

use chrono::NaiveDate;
use chrono_tz::Tz;
#[cfg(feature = "native-ui")]
use jni::{
    EnvUnowned,
    errors::LogErrorAndDefault,
    objects::{JClass, JString},
};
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
        let message = match self {
            Self::Invalid => "无法执行这项操作。请检查任务、标题和前置条件。",
            Self::Conflict => "工作区或请求已变化。请刷新后重新核对。",
            Self::Unknown => "暂时无法确认结果。请保留原请求并重试。",
            Self::Upgrade => "旧工作区需要先转换副本，原始数据将保留。",
            Self::Unavailable => "暂时无法打开工作区。请保留数据并重试。",
        };
        json!({"ok":false, "code":self, "error":message, "items":[]}).to_string()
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

    if write.is_none()
        && !root.try_exists().map_err(|_| unavailable)?
        && !root
            .with_added_extension("selected")
            .try_exists()
            .map_err(|_| unavailable)?
        && handoff::legacy_exists(root).map_err(|_| unavailable)?
    {
        return Err(unavailable);
    }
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
    let Reply::Board(board) = owner
        .handle_as(Caller::local("android"), command)
        .map_err(|_| unavailable)?
    else {
        return Err(unavailable);
    };
    let cursor = serde_json::to_string(&board.view.cursor).map_err(|_| unavailable)?;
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

/// Dispatch one request for the private workspace in the app's files directory.
pub fn dispatch(root: &Path, request: &str) -> String {
    std::panic::catch_unwind(|| run(root, request))
        .unwrap_or(Err(Failure::Unknown))
        .unwrap_or_else(Failure::response)
}

// SAFETY: This is the only export with the name and signature declared by
// NativeBridge.dispatch(String, String). with_env also catches JNI panics.
#[cfg(feature = "native-ui")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_mcbsmartboy_mcbtodo_NativeBridge_dispatch<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    root: JString<'local>,
    request: JString<'local>,
) -> JString<'local> {
    env.with_env(|env| {
        let result = match (root.try_to_string(env), request.try_to_string(env)) {
            (Ok(root), Ok(request)) => dispatch(Path::new(&root), &request),
            _ => Failure::Invalid.response(),
        };
        JString::from_str(env, result)
    })
    .resolve::<LogErrorAndDefault>()
}
