use super::*;
use crate::{Client, Endpoint, desk::AgentCapability};
use mcbtodo_domain::workspace::{
    Cursor,
    access::{Identity, Right, UserView as User},
    service::{Capabilities, Capability, Command, Reply, View, WorkspaceKind},
};
use mcbtodo_platform::{
    WorkspacePaths,
    workspace::manifest::{CURRENT_CONTRACT, manifest_for},
};
use mcbtodo_protocol::workspace::{read_authorized, write_result};
use std::{
    fs::{self, File},
    os::unix::{
        fs::{PermissionsExt, symlink},
        net::{UnixListener, UnixStream},
    },
    path::Path,
    thread,
};

#[test]
fn discover_reads_only_bounded_unlinked_skill_markdown() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = File::open(dir.path())?;
    assert!(local::discover(&root)?.is_empty());
    let skills = dir.path().join(".agents/skills");
    let names = [
        "mcbtodo-daily-review",
        "mcbtodo-dependencies",
        "mcbtodo-inbox",
        "mcbtodo-replan",
        "mcbtodo-weekly-plan",
        "extra",
    ];
    for name in names {
        let folder = skills.join(name);
        fs::create_dir_all(&folder)?;
        fs::write(
            folder.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: 说明\n---\n示例"),
        )?;
        fs::write(folder.join("notes.md"), "private")?;
    }
    fs::write(dir.path().join("AGENTS.md"), "private")?;
    let files = local::discover(&root)?;
    assert_eq!(files.len(), 6);
    assert!(
        files
            .values()
            .all(|f| local::description(f) == "说明" && !f.contains("private"))
    );
    let alias = skills.join("extra/SKILL.md");
    let hidden = dir.path().join("AGENTS.md");
    fs::remove_file(&alias)?;
    symlink(&hidden, &alias)?;
    assert!(local::discover(&root).is_err());
    fs::remove_file(&alias)?;
    fs::hard_link(&hidden, &alias)?;
    assert!(local::discover(&root).is_err());
    fs::remove_file(&alias)?;
    fs::write(&alias, r#"{"secret":"private","scope":"s"}"#)?;
    assert!(local::discover(&root).is_err());
    File::create(&alias)?.set_len(LIMIT as u64 + 1)?;
    assert!(local::discover(&root).is_err());
    Ok(())
}

// An authenticated SDK connection. The fake resident accepts only identity
// lookups and polling the current, unchanged cursor.
pub(in crate::desk::agent) fn with_owner(
    test: impl FnOnce(&mut Desk, &Path) -> Result<()>,
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().to_owned());
    paths.prepare_state()?;
    let root = paths.vault_root();
    let socket = paths.socket_path();
    let cookie = socket.with_extension("owner");
    let cursor = Cursor {
        root: Id::new_v4(),
        epoch: Id::new_v4(),
        seq: 1,
        digest: "test".into(),
    };
    let info = Identity {
        cursor: cursor.clone(),
        scope: cursor.root,
        session: None,
        user: User {
            id: Id::new_v4(),
            name: "test".into(),
            owner: true,
        },
        rights: Right::ALL.into(),
    };
    fs::create_dir_all(root.join(".mcb"))?;
    fs::write(
        root.join(".mcb/manifest.toml"),
        manifest_for(cursor.root, CURRENT_CONTRACT),
    )?;
    fs::write(&cookie, "test")?;
    fs::set_permissions(&cookie, fs::Permissions::from_mode(0o600))?;
    let config = paths.config_path().with_file_name(FILE);
    let parent = config.parent().unwrap();
    fs::create_dir_all(parent)?;
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
    fs::write(
        &config,
        "[agents.echo]\nprogram='/usr/bin/cat'\nprotocol='text'\n[agents.old]\nprogram='/usr/bin/cat'\n",
    )?;
    let mut desk = Desk::from_view(
        socket.clone(),
        root.clone(),
        chrono_tz::UTC,
        None,
        View {
            cursor: cursor.clone(),
            timezone: "UTC".into(),
            date: "2026-12-20".parse()?,
            rows: vec![],
        },
    );
    desk.paths = Some(paths);
    desk.user = Some(info.user.clone());
    desk.sdk = Some(Client::from_capabilities(
        Endpoint::new(socket.clone(), root.clone()),
        desk.access.clone(),
        "sdk",
        Capabilities {
            identity: info.clone(),
            build: "1.0.0".into(),
            workspace: WorkspaceKind::SingleRoot,
            operations: vec![Capability::Board, Capability::Daily, Capability::Receipt],
        },
    )?);
    let listener = UnixListener::bind(&socket)?;
    let server_root = root.canonicalize()?;
    let server = thread::spawn(move || -> Result<()> {
        for accepted in listener.incoming() {
            let mut stream = accepted?;
            let Ok((_, cmd)) = read_authorized(
                &mut stream,
                &server_root,
                (cursor.root, cursor.epoch),
                "test",
            ) else {
                break;
            };
            let Command::Scoped { scope, operation } = cmd else {
                panic!("unexpected caller");
            };
            assert_eq!(scope, cursor.root);
            let reply = match *operation {
                Command::Whoami => Reply::Identity(info.clone()),
                Command::Board {
                    since: Some((since, date)),
                    timezone,
                    ..
                } => {
                    assert_eq!(since, cursor);
                    Reply::Board(Box::new(mcbtodo_domain::workspace::service::BoardUpdate {
                        view: View {
                            cursor: cursor.clone(),
                            date,
                            timezone,
                            rows: vec![],
                        },
                        reset: false,
                        removed: vec![],
                        scopes: None,
                        plans: None,
                    }))
                }
                _ => panic!("unexpected workspace request"),
            };
            write_result(&mut stream, Ok(reply))?;
        }
        Ok(())
    });
    let result = test(&mut desk, &root);
    drop(UnixStream::connect(&socket)?);
    server.join().unwrap()?;
    result
}

#[test]
fn approval_tracks_the_reviewed_content_scope_owner_and_rules() -> Result<()> {
    with_owner(|desk, root| {
        let folder = root.join(".agents/skills/example");
        fs::create_dir_all(&folder)?;
        let file = folder.join("SKILL.md");
        fs::write(&file, "# reviewed text")?;
        let skills = desk.vault_skills()?;
        assert_eq!(skills.len(), 1);
        let programs = desk.agent_programs()?;
        assert!(
            programs
                .iter()
                .any(|entry| entry.name == "echo" && entry.protocol == "text")
        );
        assert!(
            programs
                .iter()
                .any(|entry| entry.name == "old" && entry.protocol == "json")
        );
        let mut foreign = skills.clone();
        foreign[0].scope = Id::new_v4();
        assert!(desk.check_skills(&foreign).is_err());
        let mut other = desk.clone();
        other.user.as_mut().unwrap().owner = false;
        assert!(other.vault_skills().is_err());
        assert!(
            desk.check_skills(&[skills[0].clone(), skills[0].clone()])
                .is_err()
        );
        fs::write(&file, "# replaced text")?;
        assert!(desk.check_skills(&skills).is_err());
        fs::write(&file, "# reviewed text")?;
        desk.set_agent_capability(AgentCapability::Focus, false)?;
        assert!(desk.check_skills(&skills).is_err());
        desk.set_agent_capability(AgentCapability::Focus, true)?;
        assert!(desk.check_skills(&skills).is_err());
        assert_eq!(desk.vault_skills()?.len(), 1);
        Ok(())
    })
}

#[test]
#[ignore = "requires Linux bubblewrap with unprivileged user namespaces"]
fn reviewed_skills_are_sent_for_one_recorded_question_only() -> Result<()> {
    with_owner(|desk, root| {
        for which in ["one", "two"] {
            let folder = root.join(".agents/skills").join(which);
            fs::create_dir_all(&folder)?;
            fs::write(folder.join("SKILL.md"), format!("# marker-{which}"))?;
        }
        desk.select_agent("echo")?;
        let skills = desk.vault_skills()?;
        desk.ask_with_skills("本轮", false, &skills[..1])?;
        let reply = desk.messages.last().unwrap();
        assert_eq!(reply.actor.as_deref(), Some("echo"));
        assert!(reply.text.contains("marker-one") && !reply.text.contains("marker-two"));
        assert!(desk.agent.as_ref().unwrap().skills.is_empty());
        desk.ask_with_skills("下一轮", false, &[])?;
        assert_eq!(desk.messages.last().unwrap().text, "echo · 下一轮");
        Ok(())
    })
}
