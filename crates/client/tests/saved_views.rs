use std::{fs, sync::Barrier, thread};

use anyhow::Result;
use mcbtodo_application::work_query::{Preset, ValidatedQuery};
use mcbtodo_client::saved_views::{Catalog, Layout};
use mcbtodo_platform::{ConfigConflict, WorkspacePaths};

const ALL: &str = r#"{"version":1}"#;

#[test]
fn read_and_edit_named_queries_by_stable_id() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let catalog = Catalog::read(&paths)?;
    assert_eq!(catalog.definitions().count(), 0);
    assert!(
        catalog
            .get("missing")
            .err()
            .unwrap()
            .to_string()
            .contains("Unknown")
    );
    assert!(!home.path().join(".config").exists());
    for id in Preset::NAMES.into_iter().chain(["Bad", "a/b", "a-"]) {
        assert!(catalog.create(&paths, id, "My views", ALL).is_err());
    }
    assert!(catalog.create(&paths, "mine", "bad\nname", ALL).is_err());
    assert!(!home.path().join(".config").exists());

    catalog.create(&paths, "mine", "研究 Inbox", ALL)?;
    let catalog = Catalog::read(&paths)?;
    let definition = catalog.get("mine")?;
    assert_eq!(definition.layout(), Layout::List);
    assert_eq!(definition.name(), "研究 Inbox");
    assert_eq!(definition.query_json(), ALL);
    assert!(catalog.create(&paths, "mine", "Other name", ALL).is_err());

    catalog.update(&paths, "mine", Some("Renamed"), None)?;
    let catalog = Catalog::read(&paths)?;
    assert_eq!(catalog.get("mine")?.name(), "Renamed");
    assert_eq!(catalog.get("mine")?.query_json(), ALL);
    catalog.remove(&paths, "mine")?;
    assert_eq!(Catalog::read(&paths)?.definitions().count(), 0);
    assert!(!paths.data_dir().exists());
    Ok(())
}

#[test]
fn rejects_invalid_file_and_ast_without_replacing_any_bytes() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let path = paths.saved_views_path();
    Catalog::read(&paths)?.create(&paths, "mine", "Mine", ALL)?;
    let valid = fs::read_to_string(&path)?;
    for (bad, reason) in [
        (valid.replace("version = 1", "version = 2"), "Unsupported"),
        (format!("unexpected = 7\n{valid}"), "unknown field"),
        (format!("{valid}\nunexpected = 7\n"), "unknown field"),
        (format!("{valid}\n[views.mine]\n"), "duplicate"),
        (valid.replace("layout = \"list\"", "layout = \"board\""), "expected `list`"),
        (valid.replace("[views.mine]", "[views.today]"), "reserved"),
        (valid.replace("query_json =", "spec ="), "unknown field"),
        (valid.replace(ALL, r#"{"version":1,"surprise":true}"#), "Invalid query AST"),
        (valid.replace(ALL, r#"{"version":1,"filter":{"op":"due","test":{"op":"between_inclusive","from":"2026-11-28","through":"2026-11-27"}}}"#), "Invalid query AST"),
    ] {
        assert_ne!(valid, bad);
        fs::write(&path, &bad)?;
        let error = Catalog::read(&paths).err().unwrap();
        assert!(format!("{error:#}").to_lowercase().contains(&reason.to_lowercase()), "{error:#}");
        assert_eq!(fs::read_to_string(&path)?, bad);
    }
    fs::write(&path, &valid)?;
    let catalog = Catalog::read(&paths)?;
    assert!(
        catalog
            .update(
                &paths,
                "mine",
                Some("New"),
                Some(r#"{"version":1,"limit":0}"#)
            )
            .is_err()
    );
    assert_eq!(fs::read_to_string(&path)?, valid);
    Ok(())
}

#[test]
fn stale_snapshot_and_busy_lock_keep_the_complete_winning_edit() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let path = paths.saved_views_path();
    let absent = Catalog::read(&paths)?;
    Catalog::read(&paths)?.create(&paths, "mine", "Original", ALL)?;
    assert!(
        absent
            .create(&paths, "other", "Other", ALL)
            .unwrap_err()
            .is::<ConfigConflict>()
    );
    let stale = Catalog::read(&paths)?;
    let with_comment = format!("# Manual edit\n{}", fs::read_to_string(&path)?);
    fs::write(&path, &with_comment)?;
    assert!(
        stale
            .remove(&paths, "mine")
            .unwrap_err()
            .is::<ConfigConflict>()
    );
    assert_eq!(fs::read_to_string(&path)?, with_comment);

    let barrier = Barrier::new(3);
    thread::scope(|scope| -> Result<()> {
        let writer = |name| -> Result<()> {
            let catalog = Catalog::read(&paths);
            barrier.wait();
            catalog?.update(&paths, "mine", Some(name), None)
        };
        let first = scope.spawn(move || writer("First writer"));
        let second = scope.spawn(move || writer("Second writer"));
        barrier.wait();
        // Readers use the production decoder while the two writers compete.
        // Each read must see an entire previous or replacement file.
        for _ in 0..128 {
            let snapshot = Catalog::read(&paths)?;
            let definition = snapshot.get("mine")?;
            assert!(["Original", "First writer", "Second writer"].contains(&definition.name()));
            assert_eq!(definition.query_json(), ALL);
        }
        let results = [first.join().unwrap(), second.join().unwrap()];
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        let error = results.into_iter().find_map(Result::err).unwrap();
        assert!(
            error.is::<ConfigConflict>() || error.to_string().contains("Config save busy"),
            "{error:#}"
        );
        Ok(())
    })?;
    Ok(())
}

#[test]
fn built_in_ast_round_trips_as_configurable_specification() -> Result<()> {
    for id in Preset::NAMES {
        let json = ValidatedQuery::preset(id.parse().unwrap()).to_json()?;
        assert!(!json.contains("null"));
        assert_eq!(ValidatedQuery::from_json(&json)?.to_json()?, json);
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn config_reads_refuse_unsafe_ancestors_unsuitable_files_and_oversize() -> Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let path = paths.saved_views_path();
    Catalog::read(&paths)?.create(&paths, "mine", "Mine", ALL)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o662))?;
    assert!(Catalog::read(&paths).is_err());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;

    let alternate = home.path().join("copied.toml");
    fs::hard_link(&path, &alternate)?;
    assert!(Catalog::read(&paths).is_err());
    fs::remove_file(&alternate)?;
    fs::rename(&path, &alternate)?;
    symlink(&alternate, &path)?;
    assert!(Catalog::read(&paths).is_err());
    fs::remove_file(&path)?;
    fs::rename(&alternate, &path)?;

    let parent = home.path().join(".config");
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o777))?;
    assert!(Catalog::read(&paths).is_err());
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o755))?;
    fs::write(&path, " ".repeat(1024 * 1024 + 1))?;
    let error = Catalog::read(&paths).err().unwrap();
    assert!(format!("{error:#}").contains("size limit"), "{error:#}");
    Ok(())
}
