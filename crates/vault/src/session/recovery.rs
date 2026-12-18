use super::*;
use crate::cache::{Cache, Policy};
use anyhow::Result;
use chrono_tz::UTC;
use std::{
    env, fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
};

fn cache_dir() -> Result<tempfile::TempDir> {
    let dir = tempfile::tempdir()?;
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;
    Ok(dir)
}

fn load(root: &Path, tz: Tz, dir: &Path, mode: Option<Policy>) -> Result<VaultObservation> {
    let session = VaultSession::local_incremental();
    if let Some(policy) = mode {
        let mut cache = Cache::new(dir.to_owned(), [17; 32]);
        cache.policy = policy;
        session.state.lock().unwrap().cache = Some(cache);
    }
    Ok(session.observe_local(root, tz, CaptureMode::Verify)?)
}

fn verify(root: &Path, v: &Vault) -> Result<()> {
    let fresh = Vault::load(root, v.timezone())?;
    ensure!(v.has_same_documents(&fresh));
    ensure!(v.task_graph().order() == fresh.task_graph().order());
    ensure!(v.task_graph().edges().eq(fresh.task_graph().edges()));
    for unit in v.work_units() {
        let actual = fresh.work_unit(unit.data.id).unwrap();
        assert_eq!(actual.data, unit.data);
        assert_eq!(actual.title, unit.title);
    }
    Ok(())
}

fn unit(root: &Path, n: usize) -> PathBuf {
    root.join(format!("projects/p0/units/{n}.md"))
}

#[test]
#[ignore = "release experiment with isolated synthetic Vaults"]
fn restart_cost() -> Result<()> {
    let rounds: usize = env::var("MCB_RECOVERY_ROUNDS")
        .unwrap_or("3".into())
        .parse()?;
    let sizes = env::var("MCB_RECOVERY_SIZES").unwrap_or("128,1024,10000".into());
    for size in sizes.split(',') {
        let units: usize = size.parse()?;
        ensure!(units >= 2);
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        experiments::fixture(&root, units, units)?;
        let mut modes = [
            ("full", None),
            ("parsed", Some(Policy::ByContent)),
            ("snapshot", Some(Policy::Snapshot)),
            ("incremental", Some(Policy::Incremental)),
        ];
        for round in 0..rounds {
            if round > 0 {
                modes.reverse();
            }
            for (mode, policy) in modes {
                let state = cache_dir()?;
                let dir = state.path().canonicalize()?;
                for (scenario, changes) in [
                    ("seed", 0),
                    ("unchanged", 0),
                    ("one", 1),
                    ("batch", units.div_ceil(100)),
                    ("repeat", 0),
                ] {
                    // Keep the single edit in place. Reverting it would
                    // legitimately hit the saved base and bias the batch.
                    let offset = usize::from(scenario == "batch");
                    for index in 1 + offset..=changes + offset {
                        let path = unit(&root, index);
                        let before = fs::read_to_string(&path)?;
                        let after = if before.contains("# Edit") {
                            before.replace("# Edit", "# Unit")
                        } else {
                            before.replace("# Unit", "# Edit")
                        };
                        ensure!(before != after && before.len() == after.len());
                        fs::write(&path, after)?;
                    }
                    let result = load(&root, UTC, &dir, policy)?;
                    let t = &result.timings;
                    let parsed = match policy {
                        None => units + 2,
                        Some(_) if scenario == "seed" => units + 2,
                        Some(Policy::Snapshot) if changes > 0 => units + 2,
                        _ => changes,
                    };
                    assert_eq!(t.parsed, parsed, "{mode} {scenario}");
                    assert_eq!(t.graph_builds, 1);
                    if let Some(c) = &t.cache {
                        assert_eq!(c.hits + t.parsed, units + 2);
                        assert!(!c.rejected && !c.write_failed);
                    }
                    println!(
                        "{}",
                        serde_json::json!({"units":units,"round":round,"mode":mode,"scenario":scenario,"changes":changes,"ns":result.capture_ns,"stages":t})
                    );
                    for i in 1 + offset..=changes + offset {
                        let doc = result.vault.work_unit(Id::from_u128(i as u128)).unwrap();
                        ensure!(
                            fs::read_to_string(unit(&root, i))?
                                .ends_with(&format!("# {}\n", doc.title))
                        );
                    }
                    if scenario == "repeat" || scenario == "one" && units <= 10000 {
                        verify(&root, &result.vault)?;
                    }
                }
            }
        }
    }
    Ok(())
}

fn restart(root: &Path, dir: &Path) -> Result<VaultObservation> {
    Ok(VaultSession::local_incremental()
        .with_parse_cache(dir.to_owned(), [17; 32])
        .observe_local(root, UTC, CaptureMode::Verify)?)
}

#[test]
fn recover_every_document_kind_and_ignore_untrusted_or_obsolete_state() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/projection-vault")
        .canonicalize()?;
    let tmp = cache_dir()?;
    let dir = tmp.path();
    let path = dir.join("documents.bin");
    let fresh = Vault::load(&root, UTC)?;
    let all = fresh.revisions.len();
    let seed = restart(&root, dir)?;
    assert_eq!(seed.timings.parsed, all);
    let warm = restart(&root, dir)?;
    assert_eq!(warm.timings.parsed, 0);
    assert_eq!(warm.timings.cache.unwrap().hits, all);
    assert_eq!(warm.timings.scan_reads, all * warm.timings.scans);
    assert!(warm.vault.has_same_documents(&fresh));
    macro_rules! same {
        ($($group:ident),+) => {$(
            assert!(!fresh.$group.is_empty());
            for (id,doc) in &fresh.$group {
                let cached=&warm.vault.$group[id];
                assert_eq!(serde_json::to_value(&cached.data)?,serde_json::to_value(&doc.data)?);
                assert_eq!(cached.title,doc.title);
            }
        )+}
    }
    same!(projects, tasks, units, events, reminders, inbox);

    let bytes = fs::read(&path)?;
    let mut flipped = bytes.clone();
    // Mutating the title in an otherwise well-formed document must fail authentication.
    let pos = flipped
        .windows(15)
        .position(|w| w == b"Review Reminder")
        .unwrap();
    flipped[pos] = b'X';
    for bad in [&flipped[..], &bytes[..63], &bytes[..bytes.len() - 1]] {
        fs::write(&path, bad)?;
        let result = restart(&root, dir)?;
        assert!(result.timings.cache.unwrap().rejected);
        assert_eq!(result.timings.parsed, all);
        assert_eq!(fs::read(&path)?, bytes);
    }
    let mut old = Cache::new(dir.into(), [17; 32]);
    old.format = b"mcbtodo/retired-parser";
    let session = VaultSession::local_incremental();
    session.state.lock().unwrap().cache = Some(old);
    let outdated = session.observe_local(&root, UTC, CaptureMode::Verify)?;
    assert!(outdated.timings.cache.unwrap().rejected);
    assert_eq!(restart(&root, dir)?.timings.parsed, all);
    let rotated = VaultSession::local_incremental()
        .with_parse_cache(dir.into(), [18; 32])
        .observe_local(&root, UTC, CaptureMode::Verify)?;
    assert!(rotated.timings.cache.unwrap().rejected);
    assert_eq!(restart(&root, dir)?.timings.parsed, all);
    let zone = load(
        &root,
        chrono_tz::Asia::Shanghai,
        dir,
        Some(Policy::Incremental),
    )?;
    assert!(zone.timings.cache.unwrap().rejected);
    verify(&root, &zone.vault)?;
    // Without continuous local evidence, retain the independent second read.
    let cold = VaultSession::default()
        .with_parse_cache(dir.into(), [17; 32])
        .observe_local(&root, chrono_tz::Asia::Shanghai, CaptureMode::Verify)?;
    assert_eq!((cold.timings.scans, cold.timings.parsed), (2, 0));
    Ok(())
}

#[test]
fn offline_changes_and_corrupt_delta_never_override_markdown() -> Result<()> {
    let source = tempfile::tempdir()?;
    let root = source.path();
    let tmp = cache_dir()?;
    let dir = tmp.path();
    experiments::fixture(root, 24, 24)?;
    let base = dir.join("documents.bin");
    let changes = dir.join("changes.bin");
    let old = restart(root, dir)?;
    let bytes = fs::read(&base)?;
    let path = unit(root, 1);
    let before = fs::read_to_string(&path)?;
    let stamp = fs::metadata(&path)?.modified()?;
    let edit = before.replace("# Unit", "# Edit");
    fs::write(&path, &edit)?;
    fs::File::open(&path)?.set_modified(stamp)?;
    let new = restart(root, dir)?;
    assert_eq!((new.timings.scans, new.timings.parsed), (2, 1));
    assert_eq!(old.vault.units[&Id::from_u128(1)].title, "Unit 1");
    assert_eq!(new.vault.units[&Id::from_u128(1)].title, "Edit 1");
    assert_eq!(fs::read(&base)?, bytes);
    let delta = fs::read(&changes)?;
    assert!(delta.len() < bytes.len() / 8);
    let warm = restart(root, dir)?;
    assert_eq!(warm.timings.parsed, 0);
    assert_eq!(warm.timings.cache.unwrap().written, 0);
    fs::write(&changes, b"torn")?;
    let recovered = restart(root, dir)?;
    assert!(recovered.timings.cache.unwrap().rejected);
    assert_eq!(recovered.timings.parsed, 1);
    verify(root, &recovered.vault)?;
    assert_eq!(fs::read(&changes)?, delta);

    for invalid in [
        String::from("---\nschema: ["),
        edit.replace(
            "depends_on: []",
            &format!("depends_on: [{}]", Id::from_u128(2)),
        ),
        edit.replace(
            "depends_on: []",
            &format!("depends_on: [{}]", Id::from_u128(25)),
        ),
    ] {
        fs::write(&path, invalid)?;
        assert!(restart(root, dir).is_err());
        assert_eq!(fs::read(&changes)?, delta);
    }
    fs::write(&path, &before)?;
    let dup = unit(root, 25);
    fs::copy(&path, &dup)?;
    assert!(restart(root, dir).is_err());
    fs::remove_file(&dup)?;
    let wrong = root.join("projects/p0/tasks/wrong.md");
    fs::rename(&path, &wrong)?;
    assert!(restart(root, dir).is_err());
    fs::rename(&wrong, &dup)?;
    fs::remove_file(unit(root, 24))?;
    let moved = restart(root, dir)?;
    assert_eq!(moved.timings.parsed, 0);
    verify(root, &moved.vault)?;
    for i in 2..=6 {
        let path = unit(root, i);
        fs::write(
            &path,
            fs::read_to_string(&path)?.replace("# Unit", "# Edit"),
        )?;
    }
    // More than 1/8 missing. Compact instead of growing an unbounded log.
    let compact = restart(root, dir)?;
    assert_eq!(compact.timings.parsed, 5);
    assert_ne!(fs::read(&base)?, bytes);
    assert!(!changes.exists());
    verify(root, &compact.vault)?;
    fs::write(&base, bytes)?;
    fs::write(&changes, delta)?;
    verify(root, &restart(root, dir)?.vault)?;
    Ok(())
}

#[test]
fn replacing_cache_directory_cannot_redirect_publication() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("vault");
    fs::create_dir(&root)?;
    experiments::fixture(&root, 8, 8)?;
    let dir = tmp.path().join("parsed");
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let session = VaultSession::managed().with_parse_cache(dir.clone(), [9; 32]);
    fs::rename(&dir, tmp.path().join("moved"))?;
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let seen = session.observe_local(&root, UTC, CaptureMode::Verify)?;
    verify(&root, &seen.vault)?;
    assert!(seen.timings.cache.is_none());
    assert!(!dir.join("documents.bin").exists());
    fs::remove_dir(&dir)?;
    symlink(&root, &dir)?;
    assert!(restart(&root, &dir)?.timings.cache.is_none());
    assert!(!root.join("documents.bin").exists());
    Ok(())
}

#[test]
fn vault_identity_and_cache_publication_failure_are_independent() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("cache");
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let root = tmp.path().join("data");
    fs::create_dir(&root)?;
    experiments::fixture(&root, 8, 8)?;
    restart(&root, &dir)?;
    fs::remove_file(root.join(projection::VAULT_METADATA_FILE))?;
    projection::initialize_vault_id(&root)?;
    assert!(restart(&root, &dir)?.timings.cache.unwrap().rejected);
    let moved = tmp.path().join("moved");
    fs::rename(&root, &moved)?;
    assert!(restart(&moved, &dir)?.timings.cache.unwrap().rejected);
    let base = dir.join("documents.bin");
    fs::remove_file(&base)?;
    fs::create_dir(&base)?;
    let failed = restart(&moved, &dir)?;
    assert!(failed.timings.cache.unwrap().write_failed);
    verify(&moved, &failed.vault)?;
    let uncached = restart(&moved, &moved)?;
    assert!(uncached.timings.cache.is_none());
    assert!(!moved.join("documents.bin").exists());
    Ok(())
}
