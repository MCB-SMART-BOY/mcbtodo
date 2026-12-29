use super::*;
use crate::desk::EarlierChange;

#[test]
fn older_pages_limit_encoded_json_and_cut_only_between_messages() -> Result<()> {
    let home = tempfile::tempdir()?;
    let key = cursor();
    let who = Id::new_v4();
    let mut d = open(home.path(), key.clone(), who, key.root);
    d.change_earlier(&d.earlier_text()?, EarlierChange::Enable)?;
    add_rounds(&mut d, 0, 1100);
    let h = d.earlier_text()?;
    assert_eq!(h.skipped(), 52);
    assert_eq!(h.lines().len(), 2048);
    assert_eq!(h.lines()[0].text, "画面 26");
    let plain = Message {
        user: true,
        text: "\tA\n".repeat(20000),
        actor: None,
        model: None,
        plan: None,
        tools: vec![],
    };
    let mut huge = plain.clone();
    huge.text = "🙂".repeat(18000);
    let mut batch = vec![huge];
    batch.extend(std::iter::repeat_n(plain, 64));
    batch.extend(std::iter::repeat_n(d.messages[0].clone(), 100));
    d.record(d.chats.entries[0].clone(), None, batch, None, false);
    let h = d.earlier_text()?;
    assert!(h.skipped() > 1000 && (30..45).contains(&h.lines().len()));
    assert!(h.lines().iter().all(|l| l.text.len() == 59998));
    assert!(serde_json::to_vec(&h)?.len() <= 4 * 1024 * 1024);
    Ok(())
}

#[cfg(unix)]
#[test]
fn history_files_are_private_and_reject_links_and_substituted_principals() -> Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let home = tempfile::tempdir()?;
    let key = cursor();
    let d = open(home.path(), key.clone(), Id::new_v4(), key.root);
    d.change_earlier(&d.earlier_text()?, EarlierChange::Enable)?;
    let path = d.storage()?.unwrap().earlier_path(d.conversation_id())?;
    assert_eq!(path.metadata()?.permissions().mode() & 0o077, 0);
    let other = home.path().join("other");
    fs::rename(&path, &other)?;
    symlink(&other, &path)?;
    assert!(d.earlier_text().is_err());
    fs::remove_file(&path)?;
    let mut tamper = serde_json::from_slice::<serde_json::Value>(&fs::read(&other)?)?;
    tamper["key"]["user"] = serde_json::json!(Id::new_v4());
    fs::write(&other, serde_json::to_vec(&tamper)?)?;
    fs::rename(&other, &path)?;
    assert!(d.earlier_text().is_err());
    Ok(())
}

fn add_rounds(desk: &mut Desk, start: usize, count: usize) {
    let mut more = vec![];
    for i in start..start + count {
        let id = Id::new_v4();
        more.push(Message {
            user: true,
            text: format!("/ask 画面 {i}\n\n【资料 · 片尾】\n不扩散材料"),
            actor: None,
            model: None,
            plan: None,
            tools: vec![],
        });
        more.push(Message {
            user: false,
            text: format!("codex · 答复 {i}"),
            actor: Some("codex".into()),
            model: None,
            plan: Some(id),
            tools: vec![Tool {
                id: "42".into(),
                name: "test".into(),
                status: "ok".into(),
                detail: "不扩散参数".into(),
            }],
        });
    }
    desk.record(desk.chats.entries[0].clone(), None, more, None, false);
}

#[test]
fn opt_in_tail_never_grows_the_release_file_or_expands_sensitive_fields() -> Result<()> {
    let home = tempfile::tempdir()?;
    let key = cursor();
    let who = Id::new_v4();
    let mut d = open(home.path(), key.clone(), who, key.root);
    add_rounds(&mut d, 0, 51);
    let blank = d.earlier_text()?;
    assert!(blank.lines().is_empty() && !blank.enabled());
    let active = d.change_earlier(&blank, EarlierChange::Enable)?;
    assert!(active.enabled());
    add_rounds(&mut d, 51, 8);
    let reopened = open(home.path(), key.clone(), who, key.root);
    let h = reopened.earlier_text()?;
    assert_eq!(h.lines().len(), 16);
    assert!(h.lines()[0].user);
    assert_eq!(h.lines()[0].text, "画面 1");
    assert_eq!(h.lines()[15].text, "答复 8");
    assert_eq!(reopened.messages.len(), 100);
    assert_eq!(reopened.storage()?.unwrap().read()?[0].messages.len(), 100);
    assert!(reopened.messages[0].text.starts_with("/ask 画面 9\n"));
    let raw = serde_json::to_string(&h)?;
    for secret in ["不扩散", "tools", "plan", "model", "/ask"] {
        assert!(!raw.contains(secret));
    }
    let mut replacement = key.clone();
    replacement.epoch = Id::new_v4();
    for other in [
        open(home.path(), key.clone(), Id::new_v4(), key.root),
        open(home.path(), key.clone(), who, Id::new_v4()),
        open(home.path(), replacement, who, key.root),
    ] {
        assert!(other.earlier_text()?.lines().is_empty());
        assert!(other.change_earlier(&h, EarlierChange::Enable).is_err());
    }
    d.fork_conversation(2, "新片")?;
    assert!(d.earlier_text()?.lines().is_empty());
    assert!(!d.earlier_text()?.enabled());
    assert!(d.change_earlier(&h, EarlierChange::Clear).is_err());
    assert_eq!(reopened.earlier_text()?.lines().len(), 16);
    Ok(())
}

#[test]
fn stale_clear_or_opting_out_never_discards_a_siblings_new_history() -> Result<()> {
    let home = tempfile::tempdir()?;
    let key = cursor();
    let who = Id::new_v4();
    let mut d = open(home.path(), key.clone(), who, key.root);
    add_rounds(&mut d, 0, 50);
    let other = open(home.path(), key.clone(), who, key.root);
    let h = d.change_earlier(&d.earlier_text()?, EarlierChange::Enable)?;
    add_rounds(&mut d, 50, 2);
    assert!(other.change_earlier(&h, EarlierChange::Clear).is_err());
    let inactive = other.change_earlier(&other.earlier_text()?, EarlierChange::Pause)?;
    assert!(!inactive.enabled());
    add_rounds(&mut d, 52, 2);
    assert_eq!(d.earlier_text()?.lines().len(), 4);
    let new = d.change_earlier(&inactive, EarlierChange::Clear)?;
    assert!(new.lines().is_empty() && !new.enabled());
    assert!(
        other
            .change_earlier(&inactive, EarlierChange::Enable)
            .is_err()
    );
    assert_eq!(d.messages.len(), 100);
    Ok(())
}

#[test]
fn broken_optional_tail_does_not_poison_dispatch_or_get_overwritten() -> Result<()> {
    let home = tempfile::tempdir()?;
    let key = cursor();
    let who = Id::new_v4();
    let mut d = open(home.path(), key.clone(), who, key.root);
    add_rounds(&mut d, 0, 50);
    let previous = d.change_earlier(&d.earlier_text()?, EarlierChange::Enable)?;
    let path = d.storage()?.unwrap().earlier_path(d.conversation_id())?;
    fs::write(&path, b"foreign")?;
    add_rounds(&mut d, 50, 1);
    assert!(d.conversation_warning().is_none());
    assert!(d.earlier_warning());
    assert!(d.earlier_text().is_err());
    assert!(d.change_earlier(&previous, EarlierChange::Clear).is_err());
    assert_eq!(fs::read(path)?, b"foreign");
    assert_eq!(
        open(home.path(), key, who, d.scope)
            .messages
            .last()
            .unwrap()
            .text,
        "codex · 答复 50"
    );
    Ok(())
}
