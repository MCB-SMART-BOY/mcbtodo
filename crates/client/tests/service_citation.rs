//! Private demo fixtures only. See docs/vault-sources.md.
#![cfg(all(
    feature = "vault-service",
    feature = "host",
    feature = "native-agent",
    target_os = "linux"
))]
use anyhow::{Result, ensure};
use mcbtodo_client::{
    Credentials,
    desk::{AgentSelection, Desk, DeskAction, environment::ResourceEdit},
    host::{self, WorkspacePaths},
    vault::{Address, Page, Resolution},
};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

fn put(path: &Path, data: &str) -> Result<()> {
    fs::write(path, data)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

fn configure(paths: &WorkspacePaths, ticket: &Path) -> Result<()> {
    put(
        &paths.config_path().with_file_name("sources.toml"),
        &format!(
            "[[source]]\nname='Synthetic'\nticket={}\n",
            toml::Value::String(ticket.to_string_lossy().into_owned())
        ),
    )
}

#[test]
#[ignore = "requires synthetic MCB_VAULT_TICKET and MCB_READ_TICKET, MCB_RUNTIME_DIR and bubblewrap"]
fn real_archive_workbench_and_one_turn() -> Result<()> {
    let dir = PathBuf::from(std::env::var("MCB_VAULT_TICKET")?);
    let other = PathBuf::from(std::env::var("MCB_READ_TICKET")?);
    ensure!(std::env::var_os("MCB_RUNTIME_DIR").is_some());
    ensure!(std::env::var_os("MCB_SESSION").is_none() && std::env::var_os("MCB_VAULT").is_none());
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().canonicalize()?);
    let root = paths.home_dir().join("workspace");
    // Own the child explicitly so a pre-installed systemd user unit is
    // never started or modified, even on a developer's machine.
    use std::{
        process::{Child, Command, Stdio},
        time::{Duration, Instant},
    };
    struct Resident(Child);
    impl Drop for Resident {
        fn drop(&mut self) {
            drop(self.0.stdin.take());
            let _ = self.0.wait();
        }
    }
    let core = host::installed()?;
    let cli = || {
        let mut command = Command::new(core.path());
        command
            .env_clear()
            .env("HOME", paths.home_dir())
            .arg("--vault")
            .arg(&root);
        command
    };
    ensure!(
        cli()
            .args(["workspace", "init", "Team"])
            .stdout(Stdio::null())
            .status()?
            .success()
    );
    let mut resident = Resident(
        cli()
            .args(["serve", "--attached"])
            .stdin(Stdio::piped())
            .spawn()?,
    );
    let until = Instant::now() + Duration::from_secs(8);
    let _owner = loop {
        ensure!(resident.0.try_wait()?.is_none(), "test resident exited");
        match host::connect(&paths, Some(&root), Credentials::from_env()?) {
            Ok(owner) => break owner,
            Err(e) if Instant::now() >= until => return Err(e.into()),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    };

    let config = paths.config_path().with_file_name("shell-agents.toml");
    fs::create_dir_all(config.parent().unwrap())?;
    fs::set_permissions(config.parent().unwrap(), fs::Permissions::from_mode(0o700))?;
    let agent = if let Some(example) = std::env::var_os("MCB_TEST_ACP") {
        let program = PathBuf::from(example).canonicalize()?;
        let profile = serde_json::json!({
            "agents": { "peer": {
                "program": program, "protocol": "acp", "tools": true, "model": "echo"
            }}
        });
        put(&config, &toml::to_string(&profile)?)?;
        "peer"
    } else if let Ok(port) = std::env::var("MCB_DEMO_PI_PORT") {
        let port = port.parse::<u16>()?;
        put(
            &config,
            &format!(
                "[agents.pi]\nprogram='/usr/bin/pi'\nprotocol='pi'\nmodel='demo-qwen'\nendpoint='http://127.0.0.1:{port}/v1'\ntimeout_ms=120000\n"
            ),
        )?;
        "pi"
    } else {
        put(
            &config,
            "[agents.echo]\nprogram='/usr/bin/cat'\nprotocol='text'\n",
        )?;
        "echo"
    };
    configure(&paths, &dir)?;
    let window = || Desk::calendar(&paths, root.clone(), chrono_tz::UTC, None, None);
    let mut desk = window()?;
    let sources = desk.sources()?;
    assert_eq!(sources.len(), 2);
    assert!(
        sources[0]
            .open(&desk)?
            .operations()?
            .daily
            .require()
            .is_ok()
    );
    let vault = sources[1].open(&desk)?;
    assert!(vault.operations()?.daily.require().is_err());
    let page = vault
        .operations()?
        .catalog
        .require()?
        .resources(Page::default())?;
    assert_eq!(page.resources.len(), 2);
    let chosen = &page.resources[0];
    let text = chosen.read_text()?;
    ensure!(
        text.contains("three room labels"),
        "expected two synthetic emails only"
    );
    let address = chosen.pinned(&text)?;
    let initial = desk.environment()?;
    let item = desk.scope;
    let link = ResourceEdit::Cite {
        item,
        address: address.clone(),
        replace: None,
    };
    desk.edit_resource(initial.cursor.clone(), link.clone())?;
    assert!(desk.edit_resource(initial.cursor, link).is_err());
    drop(desk);
    drop(vault);
    let mut desk = window()?;
    let current = desk.environment()?;
    assert_eq!(current.resources, initial.resources);
    assert_eq!(current.relations.len(), 1);
    let old = current.relations[0].id;
    assert_eq!(
        Address::from_relation(&current.relations[0]),
        Some(address.clone())
    );
    let encoded = serde_json::to_string(&current)?;
    assert!(
        !encoded.contains("room labels")
            && !encoded.contains("checklist")
            && !encoded.contains("@example.test")
    );
    configure(&paths, &other)?;
    assert!(sources[1].open(&desk).is_err());
    assert!(
        chosen.read_text().is_err(),
        "old selection must not outlive its device grant"
    );
    let another = desk.sources()?[1].open(&desk)?;
    let Resolution::Resource(reopened) = another.resolve(&address)? else {
        anyhow::bail!("same source under different grant")
    };
    assert_eq!(reopened.read_text()?, text);
    assert!(!reopened.can_pin() && !reopened.can_ask());
    assert!(reopened.pinned(&text).is_err());
    assert_eq!(desk.environment()?.relations, current.relations);
    configure(&paths, &dir)?;
    let vault = desk.sources()?[1].open(&desk)?;
    let Resolution::Resource(found) = vault.resolve(&address)? else {
        anyhow::bail!("lost reference")
    };
    assert_eq!(found.read_text()?, text);
    let mut changed = address.clone();
    changed.binding.pin = Some("0".repeat(64));
    assert!(matches!(vault.resolve(&changed)?, Resolution::Changed));
    desk.execute(DeskAction::Agent(AgentSelection::Select(agent.into())))?;
    if agent == "peer" {
        assert!(desk.accepts_focus_edits());
        desk.ask_with_skills("hello", false, &[])?;
        assert!(desk.messages.last().unwrap().text.contains("新会话"));
    }
    let refused = desk.review_for_agent(&found)?;
    configure(&paths, &other)?;
    assert!(refused.ask("must not send").is_err());
    assert!(desk.review_for_agent(&reopened).is_err());
    configure(&paths, &dir)?;
    let count = desk.messages.len();
    let turn = desk.review_for_agent(&found)?;
    assert_eq!(turn.text(), text);
    let answer = turn.ask("How many room labels must be confirmed? Reply with the number only.")?;
    ensure!(!answer.trim().is_empty() && !answer.contains("sample agenda"));
    if matches!(agent, "echo" | "peer") {
        assert!(answer.contains("three room labels") && !answer.contains(&chosen.label));
    } else {
        println!("Local demo model reply: {}", answer.trim());
    }
    assert_eq!(desk.messages.len(), count);
    if agent == "peer" {
        assert!(answer.contains("新会话"));
        desk.ask_with_skills("again", false, &[])?;
        let continuation = &desk.messages.last().unwrap().text;
        assert!(continuation.contains("已恢复历史") && !continuation.contains("room labels"));
    }
    let next = &page.resources[1];
    let replacement = next.pinned(&next.read_text()?)?;
    desk.edit_resource(
        current.cursor,
        ResourceEdit::Cite {
            item,
            address: replacement.clone(),
            replace: Some(old),
        },
    )?;
    let env = window()?.environment()?;
    assert_eq!(env.relations.len(), 1);
    assert_ne!(env.relations[0].id, old);
    assert_eq!(Address::from_relation(&env.relations[0]), Some(replacement));
    desk.edit_resource(
        env.cursor,
        ResourceEdit::Unlink {
            id: env.relations[0].id,
        },
    )?;
    let after = window()?.environment()?;
    assert!(after.relations.is_empty() && after.resources.is_empty());
    Ok(())
}
