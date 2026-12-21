use super::*;

const PHASE: &str = "MCB_TEST_INTERRUPT_RESOURCE";
const DEMO: &str = "MCB_TEST_RESOURCE_PATH";

pub(super) fn interrupt(phase: &str) {
    if std::env::var(PHASE).as_deref() == Ok(phase) {
        std::process::exit(74)
    }
}

fn request(ws: &Workspace) -> Request {
    Request {
        request_id: Id::from_u128(100),
        base: ws.head().clone(),
        actions: ["a", "b", "b"]
            .into_iter()
            .enumerate()
            .map(|(i, text)| Action::Put {
                id: Id::from_u128(20 + i as u128),
                home: ws.head().root,
                media: "text/plain".into(),
                text: text.into(),
            })
            .collect(),
    }
}

#[test]
fn unpublished_content_does_not_create_a_partial_decision() -> Result<()> {
    if let Some(path) = std::env::var_os(DEMO) {
        let mut ws = Workspace::open(Path::new(&path))?;
        ws.submit(&request(&ws))?;
        anyhow::bail!("interruption not reached");
    }
    for phase in ["file", "rename", "directory"] {
        let tmp = tempfile::tempdir()?;
        let ws = Workspace::create(tmp.path(), "demo")?;
        let req = request(&ws);
        drop(ws);
        let process = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "workspace::tests::unpublished_content_does_not_create_a_partial_decision",
            ])
            .env(PHASE, phase)
            .env(DEMO, tmp.path())
            .output()?;
        assert_eq!(process.status.code(), Some(74), "{process:?}");
        let mut ws = Workspace::open(tmp.path())?;
        assert_eq!(*ws.head(), req.base);
        assert!(ws.snapshot()?.resources.is_empty());
        assert!(ws.receipt(req.request_id)?.is_none());
        let reply = ws.submit(&req)?;
        assert_eq!(reply.cursor.seq, 1);
        drop(ws);
        let mut ws = Workspace::open(tmp.path())?;
        assert_eq!(ws.submit(&req)?, reply);
        assert_eq!(ws.snapshot()?.resources.len(), 3);
        assert_eq!(ws.read(Id::from_u128(22), None)?, b"b");
    }
    Ok(())
}

#[test]
fn execution_capacity_uses_encoded_history_including_escaped_outcomes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut ws = Workspace::create(dir.path(), "capacity")?;
    let home = ws.head().root;
    let id = Id::new_v4();
    let mut perform = |action| {
        ws.submit(&Request {
            request_id: Id::new_v4(),
            base: ws.head().clone(),
            actions: vec![action],
        })
    };
    perform(Action::Add {
        id,
        home,
        title: "record".into(),
        requires: vec![],
    })?;
    perform(Action::Assign {
        id,
        assignment: Assignment {
            executor: Some(Performer::Me),
            ..Default::default()
        },
    })?;
    let at = chrono::Utc::now();
    let run = Id::new_v4();
    perform(Action::Run {
        update: RunUpdate::Start {
            item: id,
            run,
            executor: Performer::Me,
            at,
        },
    })?;
    perform(Action::Run {
        update: RunUpdate::Finish {
            item: id,
            run,
            at,
            success: false,
            result: "\u{1}".repeat(8192),
        },
    })?;
    let mut history = ws.current()?.item(id).unwrap().execution.clone();
    check_execution_capacity(&history)?;
    history.runs.resize(24, history.runs[0].clone());
    assert!(check_execution_capacity(&history).is_err());
    Ok(())
}
