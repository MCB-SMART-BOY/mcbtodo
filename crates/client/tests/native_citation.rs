//! Two real, private workspaces. Build mcbtodo first and set MCB_RUNTIME_DIR
//! to its absolute directory. No existing service or home participates.
#![cfg(all(target_os = "linux", feature = "host", feature = "interactive"))]

use anyhow::{Context, Result, ensure};
use mcbtodo_client::{
    Credentials, Session, TimeZone,
    desk::{Desk, environment::ResourceEdit},
    host::{self, InstalledCore, WorkspacePaths},
    vault::{Address, Page, Resolution, TargetKind, Vault},
    workspace::{Action, Id, Request},
};
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Home {
    _dir: tempfile::TempDir,
    paths: WorkspacePaths,
    root: PathBuf,
}

struct Resident(Child);

impl Drop for Resident {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if self.0.try_wait().ok().flatten().is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Running {
    desk: Desk,
    sdk: Session,
    _resident: Resident,
}

impl Home {
    fn empty() -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(dir.path().canonicalize()?);
        let root = paths.home_dir().join("workspace");
        Ok(Self {
            _dir: dir,
            paths,
            root,
        })
    }

    fn create(core: &InstalledCore, name: &str) -> Result<Self> {
        let home = Self::empty()?;
        ensure!(
            home.command(core)
                .args(["workspace", "init", name])
                .status()?
                .success()
        );
        Ok(home)
    }

    fn cli(&self, core: &InstalledCore) -> Command {
        let mut command = Command::new(core.path());
        command
            .env_clear()
            .env("HOME", self.paths.home_dir())
            .stdout(Stdio::null());
        command
    }

    fn command(&self, core: &InstalledCore) -> Command {
        let mut command = self.cli(core);
        command.arg("--vault").arg(&self.root);
        command
    }

    fn restore_on_new_device(&self, core: &InstalledCore) -> Result<Self> {
        let backup = self.paths.home_dir().join("backup");
        ensure!(
            self.command(core)
                .arg("backup")
                .arg(&backup)
                .status()?
                .success()
        );
        let destination = Self::empty()?;
        ensure!(
            destination
                .cli(core)
                .args(["backup", "--verify"])
                .arg(&backup)
                .status()?
                .success()
        );
        ensure!(
            destination
                .cli(core)
                .arg("restore")
                .arg(&backup)
                .arg(&destination.root)
                .status()?
                .success()
        );
        Ok(destination)
    }

    fn start(&self, core: &InstalledCore) -> Result<Running> {
        let mut resident = Resident(
            self.command(core)
                .args(["serve", "--attached"])
                .stdin(Stdio::piped())
                .spawn()?,
        );
        let deadline = Instant::now() + Duration::from_secs(8);
        let client = loop {
            ensure!(resident.0.try_wait()?.is_none(), "test resident exited");
            match host::connect(&self.paths, Some(&self.root), Credentials::from_env()?) {
                Ok(client) => break client,
                Err(e) if Instant::now() >= deadline => return Err(e.into()),
                Err(_) => thread::sleep(Duration::from_millis(20)),
            }
        };
        let sdk = client.session(None)?;
        let desk = Desk::open(&self.paths, self.root.clone(), TimeZone::UTC, None)?;
        Ok(Running {
            desk,
            sdk,
            _resident: resident,
        })
    }
}

impl Running {
    fn work(&mut self, action: Action) -> Result<()> {
        self.sdk.workspace().work(Request {
            request_id: Id::new_v4(),
            base: self.desk.view.cursor.clone(),
            actions: vec![action],
        })?;
        self.desk.refresh()?;
        Ok(())
    }

    fn cite(&mut self, item: Id, address: &Address, replace: Option<Id>) -> Result<Id> {
        self.desk.edit_resource(
            self.desk.view.cursor.clone(),
            ResourceEdit::Cite {
                item,
                address: address.clone(),
                replace,
            },
        )?;
        self.desk
            .environment()?
            .relations
            .iter()
            .find(|r| r.source == item && Address::from_relation(r).as_ref() == Some(address))
            .map(|r| r.id)
            .context("missing citation after commit")
    }
}

fn check_target(vault: &dyn Vault, address: &Address, text: &str) -> Result<()> {
    match (address.binding.kind, vault.resolve(address)?) {
        (TargetKind::Resource, Resolution::Resource(doc)) => {
            assert_eq!(doc.follow()?.target, address.target);
            assert_eq!(doc.read_text()?, text);
        }
        (TargetKind::WorkItem, Resolution::WorkItem(item)) => {
            assert_eq!(item.id, address.target);
            assert_eq!(item.title, text);
        }
        (TargetKind::Scope, Resolution::Scope(scope)) => {
            assert_eq!(scope.id, address.target);
            assert_eq!(scope.name, text);
        }
        _ => anyhow::bail!("failed to resolve {:?}", address.binding.kind),
    }
    Ok(())
}

#[test]
#[ignore = "requires MCB_RUNTIME_DIR containing the matching workspace core"]
fn two_native_vaults_reopen_resolve_and_replace_qualified_relations() -> Result<()> {
    ensure!(std::env::var_os("MCB_RUNTIME_DIR").is_some());
    ensure!(std::env::var_os("MCB_SESSION").is_none() && std::env::var_os("MCB_VAULT").is_none());
    let core = host::installed()?;
    let author = Home::create(&core, "Author")?;
    let reviewer = Home::create(&core, "Review")?;
    let mut remote = author.start(&core)?;
    let mut local = reviewer.start(&core)?;
    let home = remote.desk.scope;
    let root = local.desk.scope;
    assert_ne!(home, root);
    let [work, scope, document] = [0; 3].map(|_| Id::new_v4());
    let add = |home, title: &str| Action::Add {
        id: work,
        home,
        title: title.into(),
        requires: vec![],
    };
    // Same object UUID, different workspaces. Even an identical local key
    // must never satisfy an address belonging to the other authority.
    local.work(add(root, "local"))?;
    remote.work(add(home, "original"))?;
    let put = |text: &str| Action::Put {
        id: document,
        home,
        media: "text/markdown".into(),
        text: text.into(),
    };
    remote.desk.manage(vec![
        put("original"),
        Action::Scope {
            id: scope,
            home,
            name: "original".into(),
            project: None,
        },
    ])?;
    let env = remote.desk.environment()?;
    let operations = remote.sdk.operations()?;
    let origin = operations
        .workspace_cursor
        .context("expected native cursor")?;
    assert_eq!(origin.sequence(), env.cursor.seq);
    let page = operations.catalog.require()?.resources(Page::default())?;
    let resource = &page.resources[0];
    assert!(resource.pinned("not the reviewed text").is_err());
    let item = env.items.iter().find(|row| row.id == work).unwrap();
    let child = env.scopes.iter().find(|row| row.id == scope).unwrap();
    let pins = [
        resource.pinned("original")?,
        Address::pin_work(&origin, item)?,
        Address::pin_scope(&origin, child)?,
    ];
    let follows = [
        resource.follow()?,
        Address::follow(&origin, work, TargetKind::WorkItem),
        Address::follow(&origin, scope, TargetKind::Scope),
    ];
    for (pin, follow) in pins.iter().zip(&follows) {
        check_target(&remote.sdk, pin, "original")?;
        check_target(&remote.sdk, follow, "original")?;
        assert!(matches!(
            Vault::resolve(&local.sdk, pin)?,
            Resolution::OtherVault
        ));
        local.cite(root, pin, None)?;
        local.cite(work, follow, None)?;
    }
    let saved = local.desk.environment()?;
    assert_eq!(saved.relations.len(), 6);
    assert!(saved.resources.is_empty());
    assert_eq!(saved.items.len(), 1);
    assert_eq!(saved.scopes.len(), 1);
    assert_eq!(saved.items[0].title, "local");
    assert_eq!(remote.desk.environment()?, env);
    drop(remote);
    assert_eq!(local.desk.environment()?, saved);
    drop(local);

    let mut remote = author.start(&core)?;
    remote.desk.manage(vec![put("updated")])?;
    remote.work(Action::Edit {
        id: work,
        title: "updated".into(),
    })?;
    remote
        .desk
        .rename_scope(remote.desk.view.cursor.clone(), scope, "updated".into())?;
    let mut local = reviewer.start(&core)?;
    let reopened = local.desk.environment()?;
    assert_eq!(reopened, saved);
    for row in &reopened.relations {
        let address = Address::from_relation(row).context("missing endpoint")?;
        if row.source == root {
            assert!(pins.contains(&address));
            assert!(matches!(
                Vault::resolve(&remote.sdk, &address)?,
                Resolution::Changed
            ));
        } else {
            assert_eq!(row.source, work);
            assert!(follows.contains(&address));
            check_target(&remote.sdk, &address, "updated")?;
        }
    }
    let previous = reopened
        .relations
        .iter()
        .find(|r| r.source == root && r.target == document)
        .unwrap()
        .id;
    let Resolution::Resource(latest) = Vault::resolve(&remote.sdk, &follows[0])? else {
        anyhow::bail!("missing revised resource");
    };
    let reviewed = latest.pinned("updated")?;
    assert!(local.cite(work, &reviewed, Some(previous)).is_err());
    assert_eq!(local.desk.environment()?, reopened);
    let replacement = local.cite(root, &reviewed, Some(previous))?;
    assert_ne!(replacement, previous);
    assert_eq!(local.desk.view.cursor.seq, saved.cursor.seq + 1);
    let removed = reopened
        .relations
        .iter()
        .find(|r| r.source == work && r.target == scope)
        .unwrap()
        .id;
    local.desk.unlink(local.desk.view.cursor.clone(), removed)?;
    drop(local);

    let mut local = reviewer.start(&core)?;
    let final_view = local.desk.environment()?;
    assert_eq!(final_view.relations.len(), 5);
    assert!(final_view.resources.is_empty());
    assert!(
        final_view
            .relations
            .iter()
            .all(|r| r.id != previous && r.id != removed)
    );
    let row = final_view
        .relations
        .iter()
        .find(|r| r.id == replacement)
        .unwrap();
    let current = Address::from_relation(row).unwrap();
    assert_eq!(current, reviewed);
    check_target(&remote.sdk, &current, "updated")?;

    // The original writer stays closed. Restoring preserves business IDs
    // and content, but a remote epoch change invalidates even live follows.
    let before_restore = remote.desk.environment()?.cursor;
    drop(remote);
    let destination = author.restore_on_new_device(&core)?;
    let restored = destination.start(&core)?;
    let after_restore = restored.desk.environment()?.cursor;
    assert_eq!(after_restore.root, before_restore.root);
    assert_ne!(after_restore.epoch, before_restore.epoch);
    assert_eq!(after_restore.seq, before_restore.seq + 1);
    for row in &final_view.relations {
        let old = Address::from_relation(row).context("missing saved endpoint")?;
        assert_eq!(old.binding.epoch, before_restore.epoch);
        assert!(matches!(
            Vault::resolve(&restored.sdk, &old)?,
            Resolution::EpochChanged
        ));
    }
    assert_eq!(local.desk.environment()?, final_view);
    let available = restored
        .sdk
        .operations()?
        .catalog
        .require()?
        .resources(Page::default())?;
    let fresh = available.resources[0].pinned("updated")?;
    assert_eq!(fresh.target, current.target);
    assert_eq!(fresh.binding.pin, current.binding.pin);
    assert_eq!(fresh.binding.epoch, after_restore.epoch);
    let rebound = local.cite(root, &fresh, Some(replacement))?;
    assert_ne!(rebound, replacement);
    drop(local);
    let local = reviewer.start(&core)?;
    let renewed = local.desk.environment()?;
    assert_eq!(renewed.cursor.seq, final_view.cursor.seq + 1);
    assert_eq!(renewed.relations.len(), 5);
    assert!(renewed.resources.is_empty());
    let mut resolved = 0;
    for row in &renewed.relations {
        let address = Address::from_relation(row).context("missing endpoint after restore")?;
        if row.id == rebound {
            assert_eq!(address, fresh);
            check_target(&restored.sdk, &address, "updated")?;
            resolved += 1;
        } else {
            assert!(final_view.relations.contains(row));
            assert!(matches!(
                Vault::resolve(&restored.sdk, &address)?,
                Resolution::EpochChanged
            ));
        }
    }
    assert_eq!(resolved, 1);
    Ok(())
}
