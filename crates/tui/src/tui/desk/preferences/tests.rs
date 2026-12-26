use super::*;
use crate::tui::desk::tests::{board, key, screen};
use mcbtodo_client::preferences::Preference;
use mcbtodo_domain::{Id, workspace::Scope};
use mcbtodo_platform::WorkspacePaths;
use serde_json::{Value, json};

const DEVICE: Preference = Preference::Device("desktop-preferences");
const OLD: &str = "appearance=light\nctrl_enter=false\nexpand_tools=true\nshow_context=false\n";

fn fixture() -> (Identity, Vec<Scope>) {
    let id = Identity {
        root: Id::from_u128(1),
        epoch: Id::new_v4(),
        user: Id::new_v4(),
        scope: Id::from_u128(3),
        chat: Id::new_v4(),
        session: None,
        owner: true,
    };
    let scopes = [
        (1, None, "库"),
        (2, Some(1), "课程"),
        (3, Some(2), "评审"),
        (4, Some(1), "同名"),
    ]
    .into_iter()
    .map(|(n, p, name)| Scope {
        id: Id::from_u128(n),
        home: p.map(Id::from_u128),
        name: name.into(),
        rev: 1,
        project: None,
    })
    .collect();
    (id, scopes)
}

fn vault(id: Identity) -> Preference {
    Preference::Vault {
        root: id.root,
        epoch: id.epoch,
        user: id.user,
    }
}

#[test]
fn desktop_format_and_independent_schedule_fields_are_preserved() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let (id, scopes) = fixture();
    let original = format!("{OLD}week_hours=10\n").replace('\n', "\r\n");
    DEVICE.save(&paths, None, &original)?;
    let schedule = json!({"ctrl_enter":null,"show_context":false,"expand_tools":null,"schedule_hours":{"start":615,"end":1440}});
    vault(id).save(&paths, None, &schedule.to_string())?;
    let mut store = Store::read(paths.clone(), id, &scopes);
    assert_eq!(store.light(), Some(true));
    store.edit(id, &scopes, Level::Device, 0, false, false)?;
    assert_eq!(
        DEVICE.read(&paths)?.unwrap(),
        original.replace("light", "dark")
    );
    store.edit(id, &scopes, Level::Vault, 1, true, false)?;
    let saved: Value = serde_json::from_str(&vault(id).read(&paths)?.unwrap())?;
    assert_eq!(saved["schedule_hours"], schedule["schedule_hours"]);
    assert_eq!(saved["ctrl_enter"], true);
    assert_eq!(saved["show_context"], false);
    assert_eq!(saved["expand_tools"], Value::Null);
    let reopened = Store::read(paths, id, &scopes);
    assert_eq!(reopened.light(), Some(false));
    assert_eq!(reopened.resolve(Level::Chat).0, [true, true, false]);
    Ok(())
}

#[test]
fn hierarchy_uses_containment_and_clears_only_the_selected_override() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let (id, scopes) = fixture();
    let Identity {
        root, epoch, user, ..
    } = id;
    let scope = |n| Preference::Scope {
        root,
        epoch,
        user,
        scope: Id::from_u128(n),
    };
    DEVICE.save(&paths, None, OLD)?;
    Preference::User { root, user }.save(&paths, None, r#"{"ctrl_enter":true}"#)?;
    vault(id).save(&paths, None, r#"{"expand_tools":false}"#)?;
    scope(2).save(&paths, None, r#"{"show_context":true}"#)?;
    scope(4).save(&paths, None, r#"{"show_context":false}"#)?;
    let mut store = Store::read(paths.clone(), id, &scopes);
    assert_eq!(
        store.resolve(Level::Chat),
        ([true, false, true], ["用户", "工作区", "上级范围 · 课程"])
    );
    store.edit(id, &scopes, Level::Scope, 1, true, false)?;
    assert_eq!(store.resolve(Level::Chat).0, [false, false, true]);
    store.edit(id, &scopes, Level::Chat, 1, true, false)?;
    store.edit(id, &scopes, Level::Chat, 2, true, false)?;
    store.edit(id, &scopes, Level::Chat, 1, true, true)?;
    assert_eq!(
        store.resolve(Level::Chat),
        ([false, true, true], ["范围", "此会话", "上级范围 · 课程"])
    );
    assert_eq!(
        Store::read(
            paths.clone(),
            Identity {
                chat: Id::new_v4(),
                ..id
            },
            &scopes
        )
        .resolve(Level::Chat)
        .0,
        [false, false, true]
    );
    assert_eq!(
        Store::read(
            paths.clone(),
            Identity {
                epoch: Id::new_v4(),
                ..id
            },
            &scopes
        )
        .resolve(Level::Chat)
        .0,
        [true, true, false]
    );
    assert_eq!(
        Store::read(
            paths.clone(),
            Identity {
                user: Id::new_v4(),
                ..id
            },
            &scopes
        )
        .resolve(Level::Chat)
        .0,
        [false, true, false]
    );
    assert_eq!(DEVICE.read(&paths)?.as_deref(), Some(OLD));
    Ok(())
}

#[test]
fn stale_malformed_and_foreign_preference_writes_fail_closed() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let (id, mut scopes) = fixture();
    let mut stale = Store::read(paths.clone(), id, &scopes);
    assert!(DEVICE.read(&paths)?.is_none());
    assert!(vault(id).read(&paths)?.is_none());
    let mut current = Store::read(paths.clone(), id, &scopes);
    current.edit(id, &scopes, Level::Device, 1, true, false)?;
    let committed = DEVICE.read(&paths)?.unwrap();
    assert!(committed.ends_with("week_hours=standard\n"));
    assert!(
        stale
            .edit(id, &scopes, Level::Device, 0, true, false)
            .is_err()
    );
    assert_eq!(DEVICE.read(&paths)?.unwrap(), committed);

    let invalid = r#"{"schedule_hours":{"start":800,"end":700},"ctrl_enter":false}"#;
    vault(id).save(&paths, None, invalid)?;
    assert!(
        current
            .edit(id, &scopes, Level::Vault, 3, true, false)
            .is_err()
    );
    let mut broken = Store::read(paths.clone(), id, &scopes);
    assert!(broken.warning().is_some());
    assert!(
        broken
            .edit(id, &scopes, Level::Vault, 1, true, false)
            .is_err()
    );
    assert_eq!(vault(id).read(&paths)?.as_deref(), Some(invalid));
    assert_eq!(broken.resolve(Level::Chat).0, [true, false, true]);
    let member = Identity { owner: false, ..id };
    assert!(
        Store::read(paths.clone(), member, &scopes)
            .edit(member, &scopes, Level::Device, 1, true, false)
            .is_err()
    );
    let other = Identity {
        chat: Id::new_v4(),
        ..id
    };
    assert!(
        current
            .edit(other, &scopes, Level::Chat, 1, true, false)
            .is_err()
    );
    scopes[1].home = Some(id.scope);
    assert!(
        current
            .edit(id, &scopes, Level::Scope, 2, true, false)
            .is_err()
    );
    assert!(Store::read(paths.clone(), id, &scopes).warning().is_some());

    let unknown = format!("{OLD}week_hours=standard\nfuture_key=true\n");
    DEVICE.save(&paths, Some(&committed), &unknown)?;
    let mut invalid = Store::read(paths.clone(), id, &scopes);
    assert!(
        invalid
            .edit(id, &scopes, Level::Device, 1, true, false)
            .is_err()
    );
    assert_eq!(DEVICE.read(&paths)?.unwrap(), unknown);
    Ok(())
}

#[test]
fn panel_keeps_the_previous_surface_and_temporary_theme() {
    use KeyCode::*;
    let mut ui = board();
    ui.light = !ui.light;
    let temporary = ui.light;
    reload(&mut ui);
    assert_eq!(ui.light, temporary);
    ui.accounts.show = true;
    open(&mut ui);
    assert!(ui.preferences.open() && ui.accounts.show);
    key(&mut ui, Char('4'));
    assert_eq!(ui.preferences.level, Level::Scope);
    for (width, height) in [(24, 5), (40, 8), (95, 24)] {
        let output = screen(&ui, width, height);
        assert!(
            output.contains("范围") && output.contains("发送消息"),
            "{output}"
        );
    }
    key(&mut ui, Esc);
    assert!(!ui.preferences.open() && ui.accounts.show);
    ui.accounts.show = false;
    ui.open_chat();
    key(&mut ui, F(7));
    assert!(ui.preferences.open() && ui.chat);
    assert_eq!(ui.preferences.level, Level::Chat);
    key(&mut ui, Esc);
    assert!(!ui.preferences.open() && ui.chat && ui.light == temporary);
}
