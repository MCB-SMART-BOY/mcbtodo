use std::path::Path;

use mcbtodo_application::workspace::{Resident, Workspace};
use mcbtodo_domain::{
    Id,
    workspace::{
        Action, Cursor, Request,
        service::{Command, Reply},
    },
};
use mcbtodo_mobile::dispatch;
use serde_json::{Value, json};

fn send(root: &Path, payload: &Value) -> Value {
    serde_json::from_str(&dispatch(root, &payload.to_string())).unwrap()
}

fn success(root: &Path, payload: &Value) -> Value {
    let result = send(root, payload);
    assert_eq!(result["ok"], true, "{result}");
    result
}

fn reject(root: &Path, payload: &Value, code: &str) {
    let error = send(root, payload);
    assert_eq!(error["ok"], false, "{error}");
    assert_eq!(error["code"], code, "{error}");
    assert!(!error["error"].as_str().unwrap().is_empty());
    assert_eq!(error["items"], json!([]));
    assert!(error.get("cursor").is_none());
}

fn list(root: &Path) -> Value {
    success(root, &json!({"op":"list"}))
}

fn write(board: &Value, mut action: Value) -> Value {
    action["cursor"] = board["cursor"].clone();
    action["request_id"] = json!(Id::new_v4());
    action
}

fn cursor(board: &Value) -> Cursor {
    serde_json::from_str(board["cursor"].as_str().unwrap()).unwrap()
}

#[test]
fn work_survives_restart_and_is_visible_to_the_regular_core() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let start = list(&root);
    assert_eq!(start["items"], json!([]));
    assert_eq!(cursor(&start).seq, 0);

    let add = write(&start, json!({"op":"add","title":"整理收据 🗂️"}));
    let added = success(&root, &add);
    let id = &added["items"][0]["id"];
    assert_eq!(
        added["items"],
        json!([{
            "id":id, "title":"整理收据 🗂️", "done":false, "ready":true
        }])
    );
    let edit = write(&added, json!({"op":"edit","id":id,"title":"核对报销单"}));
    let edited = success(&root, &edit);
    let done = write(&edited, json!({"op":"complete","id":id}));
    let complete = success(&root, &done);
    assert_eq!(
        complete["items"],
        json!([{
            "id":id, "title":"核对报销单", "done":true, "ready":false
        }])
    );
    let future = success(
        &root,
        &json!({"op":"list","date":"2030-01-01","timezone":"Asia/Shanghai"}),
    );
    assert_eq!(future, complete);
    let reopen = write(&complete, json!({"op":"reopen","id":id}));
    let reopened = success(&root, &reopen);
    assert_eq!(reopened["items"], edited["items"]);
    assert_eq!(list(&root), reopened);
    let db = Workspace::open(&root)?;
    assert_eq!(db.head(), &cursor(&reopened));
    assert_eq!(db.head().seq, 4);
    for operation in [add, edit, done, reopen] {
        let key = serde_json::from_value(operation["request_id"].clone())?;
        let receipt = db.receipt(key)?.expect("missing native receipt");
        assert_eq!(receipt.actor.unwrap().input, "android");
    }
    Ok(())
}

#[test]
fn lost_result_reuses_the_same_decision_even_after_later_writes() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let start = list(&root);
    let add = write(&start, json!({"op":"add","title":"备份"}));
    let first = success(&root, &add);
    assert_eq!(success(&root, &add), first);

    let done = write(
        &first,
        json!({"op":"complete","id":first["items"][0]["id"]}),
    );
    let current = success(&root, &done);
    assert_eq!(success(&root, &add), current);
    assert_eq!(success(&root, &done), current);
    let mut collision = add.clone();
    collision["title"] = json!("不同内容");
    reject(&root, &collision, "conflict");

    let stale = write(
        &first,
        json!({"op":"edit","id":first["items"][0]["id"],"title":"过时修改"}),
    );
    reject(&root, &stale, "conflict");
    let another = temp.path().join("another");
    let _ = list(&another);
    reject(&another, &add, "conflict");
    assert_eq!(list(&root), current);
    assert_eq!(cursor(&current).seq, 2);
    Ok(())
}

#[test]
fn domain_controls_readiness_and_rejects_out_of_order_completion() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let start = list(&root);
    let before = cursor(&start);
    let (a, b) = (Id::new_v4(), Id::new_v4());
    {
        let mut owner = Resident::new(Workspace::open(&root)?, 1)?;
        let action = |id, title: &str, requires| Action::Add {
            id,
            home: before.root,
            title: title.into(),
            requires,
        };
        let request = Request {
            request_id: Id::new_v4(),
            actions: vec![action(a, "草稿", vec![]), action(b, "复核", vec![a])],
            base: before,
        };
        assert!(matches!(
            owner.handle(Command::Apply(request))?,
            Reply::Receipt(_)
        ));
    }
    let board = list(&root);
    let ready = |board: &Value, id| {
        board["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == json!(id))
            .unwrap()["ready"]
            .as_bool()
            .unwrap()
    };
    assert!(ready(&board, a));
    assert!(!ready(&board, b));
    reject(
        &root,
        &write(&board, json!({"op":"complete","id":b})),
        "invalid",
    );
    let after = success(&root, &write(&board, json!({"op":"complete","id":a})));
    assert!(ready(&after, b));
    Ok(())
}

#[test]
fn mobile_projection_and_daily_writes_keep_execution_records_private_and_intact()
-> anyhow::Result<()> {
    use mcbtodo_domain::workspace::{Assignment, Performer, RunUpdate};

    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let add = write(&list(&root), json!({"op":"add","title":"核对行程"}));
    let first = success(&root, &add);
    let id: Id = serde_json::from_value(first["items"][0]["id"].clone())?;
    let run = Id::new_v4();
    let at = chrono::Utc::now() - chrono::Duration::minutes(1);
    let execution = {
        let mut db = Workspace::open(&root)?;
        let executor = Performer::Agent("private-agent".into());
        for action in [
            Action::Assign {
                id,
                assignment: Assignment {
                    executor: Some(executor.clone()),
                    reviewer: Some(Performer::Me),
                    observers: vec![Performer::Person("private-observer".into())],
                },
            },
            Action::Run {
                update: RunUpdate::Start {
                    item: id,
                    run,
                    executor,
                    at,
                },
            },
            Action::Run {
                update: RunUpdate::Finish {
                    item: id,
                    run,
                    at,
                    success: true,
                    result: "private-result".into(),
                },
            },
        ] {
            db.submit(&Request {
                request_id: Id::new_v4(),
                base: db.head().clone(),
                actions: vec![action],
            })?;
        }
        db.current()?.item(id).unwrap().execution.clone()
    };
    let board = list(&root);
    assert_eq!(board["items"], first["items"]);
    assert_eq!(board.as_object().unwrap().len(), 3);
    for input in [
        json!({"op":"assign","id":id}),
        json!({"op":"run","id":id,"run":run}),
        json!({"op":"edit","id":id,"title":"替换","execution":{}}),
    ] {
        reject(&root, &write(&board, input), "invalid");
    }
    assert_eq!(list(&root), board);
    let edit = write(&board, json!({"op":"edit","id":id,"title":"确认行程"}));
    let edited = success(&root, &edit);
    let done = success(&root, &write(&edited, json!({"op":"complete","id":id})));
    assert_eq!(
        done["items"],
        json!([{
            "id":id, "title":"确认行程", "done":true, "ready":false
        }])
    );
    assert_eq!(success(&root, &edit), done);
    let db = Workspace::open(&root)?;
    assert_eq!(db.current()?.item(id).unwrap().execution, execution);
    Ok(())
}

#[test]
fn invalid_inputs_never_change_the_root() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    for input in [
        "",
        "{",
        "null",
        r#"{"op":"add","title":"no cursor"}"#,
        r#"{"op":"list","path":"elsewhere"}"#,
    ] {
        let reply: Value = serde_json::from_str(&dispatch(&root, input))?;
        assert_eq!(reply["code"], "invalid");
    }
    assert!(!root.exists());
    let initial = list(&root);
    for op in [
        json!({"op":"add","title":"  "}),
        json!({"op":"add","title":"界".repeat(1400)}),
        json!({"op":"edit","id":Id::nil(),"title":"空 ID"}),
        json!({"op":"complete","id":"bad id"}),
        json!({"op":"reopen"}),
        json!({"op":"delete","id":Id::new_v4()}),
        json!({"op":"add","title":"无法表示的一天","date":"2011-12-30","timezone":"Pacific/Apia"}),
    ] {
        reject(&root, &write(&initial, op), "invalid");
    }
    assert_eq!(list(&root), initial);
    Ok(())
}

#[test]
fn interrupted_first_open_does_not_block_the_live_workspace() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let interrupted = temp.path().join(".mcb-first-open-interrupted/.mcb-init");
    std::fs::create_dir_all(&interrupted)?;
    let root = temp.path().join("workspace");
    std::fs::create_dir(&root)?;
    let first = list(&root);
    assert_eq!(cursor(&first).seq, 0);
    assert_eq!(list(&root), first);
    assert!(interrupted.is_dir());
    assert!(root.join(".mcb").is_dir());
    Ok(())
}

#[test]
fn failed_open_does_not_replace_data_or_discard_pending_write() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let initial = list(&root);
    let add = write(&initial, json!({"op":"add","title":"核对材料"}));
    let first = success(&root, &add);
    let lock = Workspace::open(&root)?;
    reject(&root, &json!({"op":"list"}), "unavailable");
    reject(&root, &add, "unknown");
    drop(lock);
    assert_eq!(success(&root, &add), first);

    let path = temp.path().join("interrupted");
    std::fs::create_dir_all(path.join(".mcb-init"))?;
    reject(&path, &json!({"op":"list"}), "unavailable");
    reject(&path, &add, "unknown");
    assert!(!path.join(".mcb").exists());
    assert!(path.join(".mcb-init").is_dir());
    Ok(())
}

#[test]
fn concurrent_edits_commit_once_and_identical_retries_are_safe() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let initial = list(&root);
    let add = write(&initial, json!({"op":"add","title":"原始标题"}));
    let race = |left: &Value, right: &Value| {
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|threads| {
            let submit = |input: &Value| {
                start.wait();
                send(&root, input)
            };
            let a = threads.spawn(move || submit(left));
            let b = submit(right);
            [a.join().unwrap(), b]
        })
    };
    let [first, retry] = race(&add, &add);
    assert_eq!(first["ok"], true);
    assert_eq!(first, retry);
    let rename = |title: &str| {
        write(
            &first,
            json!({
                "op":"edit", "id":first["items"][0]["id"], "title":title
            }),
        )
    };
    let responses = race(&rename("新的标题"), &rename("另一标题"));
    let winner = responses.iter().find(|v| v["ok"] == true).unwrap();
    let other = responses.iter().find(|v| v["ok"] == false).unwrap();
    assert_eq!(other["code"], "conflict");
    assert_eq!(list(&root), *winner);
    assert_eq!(cursor(winner).seq, 2);
    Ok(())
}
