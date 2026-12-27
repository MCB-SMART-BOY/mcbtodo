use mcbtodo_domain::Id;
use mcbtodo_mobile::dispatch;
use serde_json::{Value, json};
use std::{fs, path::Path};

fn send(root: &Path, request: Value) -> Value {
    serde_json::from_str(&dispatch(root, &request.to_string())).unwrap()
}
fn ok(root: &Path, request: Value) -> Value {
    let v = send(root, request);
    assert_eq!(v["ok"], true, "{v}");
    v
}
fn list(root: &Path) -> Value {
    ok(root, json!({"op":"list"}))
}
fn add(root: &Path, title: &str) -> Value {
    let v = list(root);
    ok(
        root,
        json!({"op":"add","cursor":v["cursor"],"title":title,"request_id":Id::new_v4()}),
    )
}
fn confirm(token: &Value) -> Value {
    json!({"op":"activate","token":token["token"]})
}
#[test]
fn transfer_is_reviewed_restartable_and_old_root_is_available() {
    let temp = tempfile::tempdir().unwrap();
    let a = temp.path().join("a");
    let b = temp.path().join("b");
    let first = add(&a, "带出一份任务");
    let export = ok(&a, json!({"op":"export","cursor":first["cursor"]}));
    assert_eq!(export["count"], 1);
    assert_eq!(list(&a), first);
    let original = add(&b, "仍在原工作区");
    fs::copy(
        a.with_added_extension("out.tar"),
        b.with_added_extension("in.tar"),
    )
    .unwrap();
    let preview = ok(&b, json!({"op":"restore","cursor":original["cursor"]}));
    assert_eq!(preview["count"], 1);
    assert_eq!(preview["sha256"], export["sha256"]);
    assert_eq!(list(&b), original);
    let edited = add(&b, "预览期间修改");
    assert_eq!(send(&b, confirm(&preview))["ok"], false);
    assert_eq!(list(&b), edited);
    let next = ok(&b, json!({"op":"restore","cursor":edited["cursor"]}));
    assert_eq!(send(&b, confirm(&preview))["ok"], false);
    assert_eq!(ok(&b, json!({"op":"resume"})), next);
    let activated = ok(&b, confirm(&next));
    assert_eq!(ok(&b, confirm(&next)), activated);
    let fresh = list(&b);
    assert_eq!(fresh["items"], first["items"]);
    assert_ne!(fresh["cursor"], first["cursor"]);
    assert_eq!(
        send(
            &b,
            json!({"op":"add","title":"错库","cursor":original["cursor"],"request_id":Id::new_v4()})
        )["code"],
        "conflict"
    );
    let more = add(&b, "再写");
    let prior = ok(&b, json!({"op":"previous","cursor":more["cursor"]}));
    assert_eq!(prior["count"], 2);
    ok(&b, confirm(&prior));
    assert_eq!(list(&b), edited);
    let last = ok(&b, json!({"op":"previous","cursor":edited["cursor"]}));
    ok(&b, confirm(&last));
    assert_eq!(list(&b), more);
}

#[test]
fn all_previous_workspaces_remain_reachable_and_missing_copy_is_not_recreated() {
    let tmp = tempfile::tempdir().unwrap();
    let b = tmp.path().join("board");
    let first = add(&b, "最早的记录");
    ok(&b, json!({"op":"export","cursor":first["cursor"]}));
    fs::rename(
        b.with_added_extension("out.tar"),
        b.with_added_extension("in.tar"),
    )
    .unwrap();
    let restore = || {
        let cursor = list(&b)["cursor"].clone();
        let next = ok(&b, json!({"op":"restore","cursor":cursor}));
        ok(&b, confirm(&next));
        next
    };
    restore();
    let second = add(&b, "第二份");
    let last = restore();
    let third = add(&b, "第三份");
    for target in [second, first, third] {
        let cursor = list(&b)["cursor"].clone();
        let prior = ok(&b, json!({"op":"previous","cursor":cursor}));
        assert_eq!(ok(&b, json!({"op":"resume"})), prior);
        ok(&b, confirm(&prior));
        assert_eq!(list(&b), target);
    }
    let current = b.with_added_extension(format!("copy-{}", last["token"].as_str().unwrap()));
    fs::rename(&current, tmp.path().join("relocated")).unwrap();
    assert_eq!(send(&b, json!({"op":"list"}))["ok"], false);
    assert!(!current.exists());
}

#[test]
fn broken_transfer_and_wrong_choice_cannot_replace_live_tasks() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("workspace");
    let before = add(&root, "不可覆盖");
    let input = root.with_added_extension("in.tar");
    let restore = json!({"op":"restore","cursor":before["cursor"]});
    for bad in [vec![0u8; 4096], vec![5; 903]] {
        fs::write(&input, bad).unwrap();
        assert_eq!(send(&root, restore.clone())["ok"], false);
    }
    ok(&root, json!({"op":"export","cursor":before["cursor"]}));
    let mut archive = fs::read(root.with_added_extension("out.tar")).unwrap();
    let first = archive
        .windows(16)
        .position(|w| w == b"SQLite format 3\0")
        .unwrap();
    fs::write(&input, &archive[..archive.len() - 512]).unwrap();
    assert_eq!(send(&root, restore.clone())["ok"], false);
    let header = tar::Header::from_byte_slice(&archive[..512]);
    let mut link = header.clone();
    link.set_entry_type(tar::EntryType::Symlink);
    link.set_link_name("../not-allowed").unwrap();
    link.set_cksum();
    let mut invalid = archive.clone();
    invalid[..512].copy_from_slice(link.as_bytes());
    fs::write(&input, &invalid).unwrap();
    assert_eq!(send(&root, restore.clone())["ok"], false);
    let mut malformed = header.clone();
    malformed.as_mut_bytes()[..100].fill(0);
    malformed.as_mut_bytes()[..7].copy_from_slice(b"../file");
    malformed.set_cksum();
    invalid[..512].copy_from_slice(malformed.as_bytes());
    fs::write(&input, &invalid).unwrap();
    assert_eq!(send(&root, restore.clone())["ok"], false);
    assert!(!tmp.path().join("file").exists());
    fs::File::create(&input)
        .unwrap()
        .set_len(256 * 1024 * 1024 + 512)
        .unwrap();
    assert_eq!(send(&root, restore.clone())["ok"], false);
    archive[first] ^= 0x02;
    fs::write(&input, &archive).unwrap();
    assert_eq!(send(&root, restore.clone())["ok"], false);
    assert_eq!(
        send(&root, json!({"op":"activate","token":Id::new_v4()}))["ok"],
        false
    );
    assert_eq!(
        send(
            &root,
            json!({"op":"restore","cursor":before["cursor"],"path":"/tmp"})
        )["ok"],
        false
    );
    assert_eq!(list(&root), before);
}
