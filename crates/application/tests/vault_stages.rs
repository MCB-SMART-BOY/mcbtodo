#![cfg(feature = "meros-graph")]

use std::{fs, path::Path};

use anyhow::Result;
use chrono_tz::{Asia::Shanghai, Tz, UTC};
use mcbtodo_application::{
    MerosWorkUnitGraph, VaultQueries, WorkUnitGraphQuery, WorkUnitGraphSource,
    meros_graph::GraphTimings, project_work_unit_graph, work_unit_completion_context,
};
use mcbtodo_vault::{Vault, projection::VAULT_METADATA_FILE};
use tempfile::{TempDir, tempdir};

const READ: &str = "projects/demo/units/read-spec.md";
const IMPLEMENT: &str = "projects/demo/units/implement.md";
const READ_ID: &str = "30000000-0000-4000-8000-000000000001";
const EXTRA_ID: &str = "30000000-0000-4000-8000-000000000003";
const DOCUMENTS: [&str; 4] = [
    "projects/demo/project.md",
    "projects/demo/tasks/template.md",
    READ,
    IMPLEMENT,
];

fn fixture() -> Result<TempDir> {
    let temp = tempdir()?;
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/projection-vault");
    for name in DOCUMENTS.into_iter().chain([VAULT_METADATA_FILE]) {
        let target = temp.path().join(name);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::copy(source.join(name), target)?;
    }
    Ok(temp)
}

// Compare each service response to a fresh parse and the independent domain graph.
fn observe(
    service: &MerosWorkUnitGraph,
    root: &Path,
    timezone: Tz,
) -> Result<(WorkUnitGraphQuery, GraphTimings)> {
    let (query, timings) = service.query_profiled(root, timezone)?;
    assert_eq!(query.source, WorkUnitGraphSource::Meros);
    let timings = timings.expect("missing Meros timings");
    assert!((1..=2).contains(&timings.vault.scans));
    assert_eq!(
        query.graph,
        project_work_unit_graph(&Vault::load(root, timezone)?)
    );
    Ok((query, timings))
}

fn expect_parsed(
    service: &MerosWorkUnitGraph,
    root: &Path,
    count: usize,
) -> Result<WorkUnitGraphQuery> {
    let (query, timings) = observe(service, root, UTC)?;
    assert_eq!(timings.vault.parsed, count);
    Ok(query)
}

fn expect_reuse(
    service: &MerosWorkUnitGraph,
    root: &Path,
    previous: &WorkUnitGraphQuery,
) -> Result<()> {
    let (query, timings) = observe(service, root, UTC)?;
    assert_eq!(query.generation, previous.generation);
    assert_eq!(query.graph, previous.graph);
    assert!(!query.updated && !query.rebuilt);
    assert_eq!(timings.vault.parsed, 0);
    assert_eq!(timings.vault.encoded, 0);
    Ok(())
}

fn rewrite_with_same_metadata(path: &Path, from: &str, to: &str) -> Result<()> {
    let before = fs::metadata(path)?;
    let source = fs::read_to_string(path)?;
    let edited = source.replace(from, to);
    assert_ne!(source, edited);
    fs::write(path, edited)?;
    fs::File::options()
        .write(true)
        .open(path)?
        .set_modified(before.modified()?)?;
    let after = fs::metadata(path)?;
    assert_eq!(before.len(), after.len());
    assert_eq!(before.modified()?, after.modified()?);
    Ok(())
}

#[test]
fn native_title_edits_patch_one_row_but_reparenting_and_status_changes_rebuild() -> Result<()> {
    use mcbtodo_application::{project_calendar, project_outline};
    use mcbtodo_domain::{Id, time::DateSpan};
    use mcbtodo_vault::CaptureMode;

    let temp = fixture()?;
    let root = temp.path();
    let dir = root.join("work-items");
    fs::create_dir(&dir)?;
    let first = Id::from_u128(10);
    let second = Id::from_u128(11);
    let child = Id::from_u128(12);
    for id in [first, second] {
        fs::write(
            dir.join(format!("{id}.md")),
            format!(
                "---\nschema: mcbtodo.work-item/v2\nid: {id}\nstatus: todo\n---\n# Root {id}\n"
            ),
        )?;
    }
    let path = dir.join(format!("{child}.md"));
    let source = format!(
        "---\nschema: mcbtodo.work-item/v2\nid: {child}\nparent_id: {first}\nstatus: todo\ndepends_on: [{READ_ID}]\ndeadline: {{kind: date, value: 2026-11-25}}\n---\n# Child\nBody\n"
    );
    fs::write(&path, &source)?;
    let service = MerosWorkUnitGraph::new()?;
    let window = DateSpan::new("2026-11-01".parse()?, "2026-11-30".parse()?)?;
    let views = |base| service.views(root, UTC, window, base, CaptureMode::Verify);
    let first_view = views(None)?;
    let mut rows = first_view.outline;
    let mut calendar = first_view.calendar.unwrap();
    let mut version = first_view.version;
    for (from, to, visible) in [("Child", "Youth", 1), ("Body", "Text", 0)] {
        rewrite_with_same_metadata(&path, from, to)?;
        let delta = views(Some(version))?;
        assert_eq!(delta.base, Some(version));
        assert_eq!(delta.timings.vault.patched_documents, 1);
        assert_eq!(delta.timings.vault.graph_builds, 0);
        assert_eq!(delta.outline.len(), 1);
        assert_eq!(delta.outline[0].1.id, child);
        assert!(delta.calendar.is_none());
        assert_eq!(delta.calendar_rows.len(), visible);
        for (i, row) in delta.outline {
            rows[i].1 = row;
        }
        for (i, row) in delta.calendar_rows {
            calendar[i] = row;
        }
        let fresh = Vault::load(root, UTC)?;
        assert!(fresh.outline_entry(child).unwrap().project_id.is_none());
        assert_eq!(
            rows,
            project_outline(&fresh)
                .into_iter()
                .enumerate()
                .collect::<Vec<_>>()
        );
        assert_eq!(calendar, project_calendar(&fresh, window)?);
        version = delta.version;
    }
    // The two roots have the same depth and project. A parent change still
    // requires a different order, and legacy status changes can block a native item.
    for (file, from, to) in [
        (path, first.to_string(), second.to_string()),
        (
            root.join(READ),
            "status: completed".into(),
            "status: todo".into(),
        ),
    ] {
        fs::write(&file, fs::read_to_string(&file)?.replace(&from, &to))?;
        let reset = views(Some(version))?;
        assert_eq!(reset.base, None);
        let fresh = Vault::load(root, UTC)?;
        assert_eq!(
            reset.outline,
            project_outline(&fresh)
                .into_iter()
                .enumerate()
                .collect::<Vec<_>>()
        );
        assert_eq!(reset.calendar, Some(project_calendar(&fresh, window)?));
        assert!(reset.calendar_rows.is_empty());
        version = reset.version;
    }
    assert!(
        Vault::load(root, UTC)?
            .outline_entry(child)
            .unwrap()
            .blocked
    );
    Ok(())
}

#[test]
fn title_and_status_edits_with_unchanged_size_and_mtime_refresh_the_response() -> Result<()> {
    let temp = fixture()?;
    let root = temp.path();
    let service = MerosWorkUnitGraph::new()?;
    let first = expect_parsed(&service, root, DOCUMENTS.len())?;
    expect_reuse(&service, root, &first)?;

    rewrite_with_same_metadata(&root.join(READ), "Read Specification", "Edit Specification")?;
    let renamed = expect_parsed(&service, root, 1)?;
    assert_eq!(renamed.generation, first.generation);
    assert!(!renamed.updated);
    assert!(
        renamed
            .graph
            .nodes
            .iter()
            .any(|node| node.title == "Edit Specification")
    );
    expect_reuse(&service, root, &renamed)?;

    rewrite_with_same_metadata(&root.join(READ), "status: completed", "status: cancelled")?;
    let changed = expect_parsed(&service, root, 1)?;
    assert!(changed.updated);
    assert!(
        changed
            .graph
            .nodes
            .iter()
            .any(|node| node.title == "Implement Projection" && node.blocked)
    );
    expect_reuse(&service, root, &changed)
}

#[test]
fn insert_move_rewire_and_delete_only_parse_new_or_changed_paths() -> Result<()> {
    let temp = fixture()?;
    let root = temp.path();
    let service = MerosWorkUnitGraph::new()?;
    expect_parsed(&service, root, DOCUMENTS.len())?;

    let extra = root.join("projects/demo/units/extra.md");
    fs::write(
        &extra,
        fs::read_to_string(root.join(READ))?.replace(READ_ID, EXTRA_ID),
    )?;
    let added = expect_parsed(&service, root, 1)?;
    assert_eq!(added.graph.nodes.len(), 3);
    let moved = root.join("projects/demo/units/moved.md");
    fs::rename(extra, &moved)?;
    // Moving exactly the old bytes reuses the typed document under its new path.
    let renamed = expect_parsed(&service, root, 0)?;
    assert_eq!(renamed.graph, added.graph);

    rewrite_with_same_metadata(&root.join(IMPLEMENT), READ_ID, EXTRA_ID)?;
    let rewired = expect_parsed(&service, root, 1)?;
    assert!(rewired.updated);
    assert_ne!(rewired.graph, renamed.graph);
    fs::remove_file(root.join(READ))?;
    let deleted = expect_parsed(&service, root, 0)?;
    assert_eq!(deleted.graph.nodes.len(), 2);
    expect_reuse(&service, root, &deleted)
}

#[test]
fn incomplete_or_invalid_inputs_cannot_return_cached_or_fallback_graphs() -> Result<()> {
    let temp = fixture()?;
    let root = temp.path();
    let service = MerosWorkUnitGraph::new()?;
    let first = expect_parsed(&service, root, DOCUMENTS.len())?;
    let reserved = root.join("work-items/standalone.md");
    fs::create_dir(root.join("work-items"))?;
    fs::write(
        &reserved,
        "---\nschema: mcbtodo.work-item/v2\n---\n# Standalone\n",
    )?;
    assert!(service.query_profiled(root, UTC).is_err());
    assert!(VaultQueries::new(root, UTC).work_unit_graph().is_err());
    fs::remove_file(&reserved)?;
    let recovered = expect_parsed(&service, root, DOCUMENTS.len())?;
    assert_eq!(recovered.graph, first.graph);

    let original = fs::read_to_string(root.join(READ))?;
    let cycle = original.replace(
        "depends_on: []",
        "depends_on: [30000000-0000-4000-8000-000000000002]",
    );
    fs::write(root.join(READ), cycle)?;
    assert!(service.query_profiled(root, UTC).is_err());
    fs::write(root.join(READ), original)?;
    let recovered = expect_parsed(&service, root, DOCUMENTS.len())?;
    assert_eq!(recovered.graph, first.graph);
    expect_reuse(&service, root, &recovered)?;

    fs::remove_file(root.join(VAULT_METADATA_FILE))?;
    let (fallback, timings) = service.query_profiled(root, UTC)?;
    assert_eq!(fallback.source, WorkUnitGraphSource::VaultFallback);
    assert!(timings.is_none());
    assert_eq!(fallback.graph, first.graph);
    fs::write(&reserved, "# Reserved even in an uninitialized Vault\n")?;
    assert!(service.query_profiled(root, UTC).is_err());
    Ok(())
}

#[test]
fn timezone_and_identity_are_observed_even_when_all_documents_match() -> Result<()> {
    let temp = fixture()?;
    let root = temp.path();
    let service = MerosWorkUnitGraph::new()?;
    let first = expect_parsed(&service, root, DOCUMENTS.len())?;
    let (other_zone, timings) = observe(&service, root, Shanghai)?;
    assert_eq!(timings.vault.graph_builds, 1);
    assert_eq!(other_zone.graph, first.graph);
    let (_, timings) = observe(&service, root, UTC)?;
    assert_eq!(timings.vault.graph_builds, 1);

    rewrite_with_same_metadata(&root.join(READ), "status: completed", "status: cancelled")?;
    let before = expect_parsed(&service, root, 1)?;
    assert_eq!(before.generation, Some(2));
    rewrite_with_same_metadata(
        &root.join(VAULT_METADATA_FILE),
        "11111111-1111-4111-8111-111111111111",
        "22222222-2222-4222-8222-222222222222",
    )?;
    let (after, _) = observe(&service, root, UTC)?;
    assert_eq!(after.generation, Some(1));
    assert!(!after.updated);
    assert_eq!(after.graph, before.graph);
    expect_reuse(&service, root, &after)
}
#[test]
fn a_failed_projection_lock_is_not_bypassed_by_a_single_read() -> Result<()> {
    let temp = fixture()?;
    let root = temp.path();
    let service = MerosWorkUnitGraph::new()?;
    expect_parsed(&service, root, DOCUMENTS.len())?;
    fs::create_dir(root.join(".mcbtodo-vault.lock"))?;
    // Native and Meros readers share the same publication lock.
    assert!(Vault::load(root, UTC).is_err());
    let err = service.query(root, UTC).unwrap_err();
    assert_eq!(err.code(), Some("vault_lock_failed"));
    assert!(VaultQueries::new(root, UTC).work_unit_graph().is_err());
    Ok(())
}

#[cfg(unix)]
#[test]
fn retargeting_a_root_alias_to_a_copy_starts_a_new_generation() -> Result<()> {
    use std::os::unix::fs::symlink;
    let a = fixture()?;
    let b = fixture()?;
    let temp = tempdir()?;
    let alias = temp.path().join("current");
    symlink(a.path(), &alias)?;
    let service = MerosWorkUnitGraph::new()?;
    expect_parsed(&service, &alias, DOCUMENTS.len())?;
    rewrite_with_same_metadata(&a.path().join(READ), "completed", "cancelled")?;
    assert_eq!(expect_parsed(&service, &alias, 1)?.generation, Some(2));
    fs::remove_file(&alias)?;
    symlink(b.path(), &alias)?;
    assert_eq!(
        expect_parsed(&service, &alias, DOCUMENTS.len())?.generation,
        Some(1)
    );
    Ok(())
}

#[test]
fn status_batch_rechecks_a_shared_dependent_once_and_refreshes_unrelated_titles() -> Result<()> {
    let temp = fixture()?;
    let root = temp.path();
    let first = root.join(READ);
    let second = root.join("projects/demo/units/extra.md");
    let dependent = root.join(IMPLEMENT);
    let original = fs::read_to_string(&first)?;
    let child = fs::read_to_string(&dependent)?.replace(READ_ID, &format!("{READ_ID}, {EXTRA_ID}"));
    fs::write(&dependent, &child)?;
    fs::write(&second, original.replace(READ_ID, EXTRA_ID))?;
    let service = MerosWorkUnitGraph::new()?;
    let (_, cold) = observe(&service, root, UTC)?;
    assert!(cold.topology_rebuilt);
    fs::write(&first, original.replace("completed", "todo"))?;
    fs::write(
        &second,
        original
            .replace(READ_ID, EXTRA_ID)
            .replace("completed", "cancelled"),
    )?;
    fs::write(
        &dependent,
        child.replace("Implement Projection", "Batch title"),
    )?;
    let (batch, timing) = observe(&service, root, UTC)?;
    assert_eq!(timing.vault.parsed, 3);
    assert_eq!(timing.validated_records, 0);
    assert_eq!(timing.mapped, 2);
    assert_eq!(timing.blocked_rechecks, 1);
    assert!(!timing.topology_rebuilt);
    assert!(
        batch
            .graph
            .nodes
            .iter()
            .any(|node| node.title == "Batch title" && node.blocked)
    );
    fs::write(
        &first,
        original
            .replace("priority: normal", "priority: urgent")
            .replace("completed", "todo"),
    )?;
    let (_, priority) = observe(&service, root, UTC)?;
    assert_eq!(priority.blocked_rechecks, 0);
    assert!(!priority.topology_rebuilt);
    fs::write(&dependent, child.replace(&format!(", {EXTRA_ID}"), ""))?;
    let (_, edge) = observe(&service, root, UTC)?;
    assert!(!edge.topology_rebuilt);
    Ok(())
}

#[test]
fn unordered_prerequisites_keep_topology_and_two_completions_unblock_once() -> Result<()> {
    for live in [true, false] {
        let temp = fixture()?;
        let root = temp.path();
        let todo = fs::read_to_string(root.join(READ))?.replace("completed", "todo");
        fs::write(root.join(READ), &todo)?;
        fs::write(
            root.join("projects/demo/units/extra.md"),
            todo.replace(READ_ID, EXTRA_ID),
        )?;
        let path = root.join(IMPLEMENT);
        let unsorted =
            fs::read_to_string(&path)?.replace(READ_ID, &format!("{EXTRA_ID}, {READ_ID}"));
        fs::write(&path, &unsorted)?;
        let service = if live {
            MerosWorkUnitGraph::new()?
        } else {
            MerosWorkUnitGraph::snapshot()?
        };
        let (first, cold) = observe(&service, root, UTC)?;
        assert!(cold.topology_rebuilt);
        fs::write(&path, unsorted.replace("Implement Projection", "Waiting"))?;
        let (renamed, timing) = observe(&service, root, UTC)?;
        assert!(!timing.topology_rebuilt && !renamed.updated);
        assert_eq!(renamed.generation, first.generation);
        assert!(
            renamed
                .graph
                .nodes
                .iter()
                .any(|node| node.title == "Waiting" && node.blocked)
        );

        let commands = service.commands(root, UTC);
        let vault = Vault::load(root, UTC)?;
        for id in [READ_ID, EXTRA_ID] {
            let context = work_unit_completion_context(&vault, id.parse()?).unwrap();
            commands.complete_work_unit(context, &[], |_, _| Ok(()))?;
        }
        let (done, timing) = observe(&service, root, UTC)?;
        assert!(done.updated && !timing.topology_rebuilt);
        assert_eq!(timing.blocked_rechecks, 1);
        if live {
            assert_eq!(
                (timing.committed, timing.external, timing.mapped),
                (2, 0, 2)
            );
        }
        assert!(done.graph.nodes.iter().all(|node| !node.blocked));
    }
    Ok(())
}

#[test]
fn blocked_changes_replay_as_flags_until_a_title_or_edge_changes() -> Result<()> {
    use mcbtodo_domain::time::DateSpan;
    use mcbtodo_vault::CaptureMode;

    let temp = fixture()?;
    let root = temp.path();
    let service = MerosWorkUnitGraph::new()?;
    let day = "2026-11-20".parse()?;
    let window = DateSpan::new(day, day)?;
    let views = |base| service.views(root, UTC, window, base, CaptureMode::Verify);
    let initial = views(None)?;
    assert!(initial.graph_state.is_empty());
    let base = Some(initial.version);
    let path = root.join(READ);
    let original = fs::read_to_string(&path)?;
    fs::write(&path, original.replace("status: completed", "status: todo"))?;
    let update = views(base)?;
    assert_eq!(update.base, base);
    assert!(update.graph.is_empty());
    let dependent = initial.graph[1].1.id;
    assert_eq!(
        update.graph_state,
        [
            (0, initial.graph[0].1.id, Default::default(), false),
            (1, dependent, initial.graph[1].1.status, true)
        ]
    );
    let quiet = views(Some(update.version))?;
    assert!(quiet.graph.is_empty() && quiet.graph_state.is_empty());
    let replay = views(base)?;
    assert_eq!(replay.version, update.version);
    assert_eq!(replay.graph_state, update.graph_state);
    assert!(replay.graph.is_empty());
    let reset = views(None)?;
    assert!(reset.graph_state.is_empty());
    assert_eq!(reset.graph[1].1.id, dependent);
    assert!(reset.graph[1].1.blocked);

    // A concurrent rename disqualifies the entire graph patch, even if the
    // renamed work is distinct from the dependent whose flag changed.
    fs::write(&path, original.replace("Read Specification", "Renamed"))?;
    let mixed = views(Some(update.version))?;
    assert!(mixed.graph_state.is_empty());
    assert_eq!(mixed.graph.len(), 2);
    assert_eq!(mixed.graph[0].1.title, "Renamed");
    assert!(!mixed.graph[1].1.blocked);
    assert_eq!(mixed.graph, views(None)?.graph);
    Ok(())
}

#[test]
fn views_replay_order_changes_but_reset_after_intervening_queries() -> Result<()> {
    use mcbtodo_domain::time::DateSpan;
    use mcbtodo_vault::CaptureMode;
    let temp = fixture()?;
    let root = temp.path();
    let service = MerosWorkUnitGraph::new()?;
    let window = DateSpan::new("2026-11-01".parse()?, "2026-11-30".parse()?)?;
    let views = |base| service.views(root, UTC, window, base, CaptureMode::Verify);
    let initial = views(None)?;
    let base = Some(initial.version);
    let file = root.join(IMPLEMENT);
    let source = fs::read_to_string(&file)?;
    fs::write(&file, source.replace(&format!("[{READ_ID}]"), "[]"))?;
    let edge = views(base)?;
    assert_eq!(edge.base, base);
    assert!(edge.graph_state.is_empty());
    assert_eq!(edge.graph.len(), 2);
    assert_eq!(edge.outline.len(), 1);
    assert!(edge.calendar.is_none());
    assert!(!edge.timings.topology_rebuilt);
    let replay = views(base)?;
    assert_eq!(edge.graph, replay.graph);
    assert_eq!(edge.outline, replay.outline);
    assert_eq!(edge.version, replay.version);
    let quiet = views(Some(edge.version))?;
    assert!(quiet.graph.is_empty() && quiet.outline.is_empty() && quiet.calendar.is_none());
    let first = root.join(READ);
    let before = fs::read_to_string(&first)?;
    fs::write(
        &first,
        before.replace(
            "depends_on: []",
            "depends_on: [30000000-0000-4000-8000-000000000002]",
        ),
    )?;
    let reordered = views(Some(edge.version))?;
    assert_eq!(reordered.base, Some(edge.version));
    assert!(!reordered.timings.topology_rebuilt);
    assert_eq!(reordered.graph_removed.len(), 1);
    assert_eq!(reordered.graph_inserted.len(), 1);
    assert!(reordered.outline_inserted.is_empty());
    assert!(reordered.outline_removed.is_empty());
    assert_ne!(reordered.graph[0].1.id, initial.graph[0].1.id);
    fs::write(&first, before.replace("Read Specification", "Renamed"))?;
    service.query(root, UTC)?;
    let latest = views(Some(reordered.version))?;
    assert!(latest.base.is_none());
    assert_eq!(latest.graph[0].1.title, "Renamed");
    assert!(
        latest
            .outline
            .iter()
            .any(|(_, item)| item.title == "Renamed")
    );
    Ok(())
}

#[test]
fn structural_batches_replay_against_full_vault_views_including_empty_graphs() -> Result<()> {
    use mcbtodo_application::{project_calendar, project_outline};
    use mcbtodo_domain::{Id, time::DateSpan};
    use mcbtodo_vault::CaptureMode;

    fn replay<T: std::fmt::Debug + PartialEq>(
        mut rows: Vec<T>,
        removed: &[(usize, Id)],
        inserted: &[usize],
        changes: Vec<(usize, T)>,
        id: impl Fn(&T) -> Id,
    ) -> Vec<T> {
        assert!(removed.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert!(inserted.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(changes.windows(2).all(|pair| pair[0].0 < pair[1].0));
        for &(i, old) in removed.iter().rev() {
            assert_eq!(id(&rows.remove(i)), old);
        }
        let mut inserts = inserted.iter().copied().peekable();
        for (i, row) in changes {
            if inserts.next_if_eq(&i).is_some() {
                rows.insert(i, row);
            } else {
                assert_eq!(id(&rows[i]), id(&row));
                rows[i] = row;
            }
        }
        assert_eq!(inserts.next(), None);
        rows
    }

    let temp = fixture()?;
    let root = temp.path();
    fs::remove_file(root.join(VAULT_METADATA_FILE))?;
    let template = fs::read_to_string(root.join(READ))?;
    fs::remove_file(root.join(READ))?;
    fs::remove_file(root.join(IMPLEMENT))?;
    let task = "projects/demo/tasks/occurrence.md";
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/projection-vault")
            .join(task),
        root.join(task),
    )?;
    let service = MerosWorkUnitGraph::new()?;
    let window = DateSpan::new("2026-11-01".parse()?, "2026-11-30".parse()?)?;
    let views = |base| service.views(root, UTC, window, base, CaptureMode::Verify);
    let initial = views(None)?;
    assert!(initial.graph.is_empty());
    let mut base = initial.version;
    let mut old = Vault::load(root, UTC)?;
    let path = |i| root.join(format!("projects/demo/units/{i}.md"));
    // Each list specifies a valid prerequisite chain. These transitions cover
    // mixed membership, reverse order, moves between tasks and a remove-only patch.
    let chains: &[&[u128]] = &[
        &[1],
        &[1, 2, 3, 4, 5, 6],
        &[6, 4, 2, 5, 1, 3],
        &[6, 2, 5, 7],
        &[8, 6, 2, 5, 7],
        &[5, 2, 6, 8],
        &[5],
        &[],
        &[1, 3],
        &[1],
        &[],
    ];
    for (round, &chain) in chains.iter().enumerate() {
        for i in 1..=8 {
            if !chain.contains(&i) && path(i).exists() {
                fs::remove_file(path(i))?;
            }
        }
        for (j, &i) in chain.iter().enumerate() {
            let mut content = template.replace(READ_ID, &Id::from_u128(i).to_string());
            if j > 0 {
                content = content.replace(
                    "depends_on: []",
                    &format!("depends_on: [{}]", Id::from_u128(chain[j - 1])),
                );
            }
            if (round + j) % 3 == 1 {
                content = content.replace("status: completed", "status: todo");
            }
            if (round + j) % 3 == 2 {
                content = content.replace(
                    "02051d37-d7d9-4331-88f5-ce38a1a36f05",
                    "f9ecb4cd-b6d7-5f33-b4fa-c7a9d22d066a",
                );
            }
            if i == 5 {
                content = content.replace(
                    "tags: [read]",
                    "deadline:\n  kind: date\n  value: 2026-11-23",
                );
            }
            fs::write(path(i), content)?;
        }
        let delta = views(Some(base))?;
        assert_eq!(delta.base, Some(base));
        assert_ne!(delta.version, base);
        assert!(!delta.timings.topology_rebuilt);
        let repeated = views(Some(base))?;
        assert_eq!(delta.version, repeated.version);
        assert_eq!(delta.graph_removed, repeated.graph_removed);
        assert_eq!(delta.graph_inserted, repeated.graph_inserted);
        assert_eq!(delta.outline_removed, repeated.outline_removed);
        assert_eq!(delta.outline_inserted, repeated.outline_inserted);
        let new = Vault::load(root, UTC)?;
        let graph = replay(
            project_work_unit_graph(&old).nodes,
            &delta.graph_removed,
            &delta.graph_inserted,
            delta.graph,
            |row| row.id,
        );
        let outline = replay(
            project_outline(&old),
            &delta.outline_removed,
            &delta.outline_inserted,
            delta.outline,
            |row| row.id,
        );
        assert_eq!(graph, project_work_unit_graph(&new).nodes);
        assert_eq!(outline, project_outline(&new));
        assert_eq!(delta.calendar_rows, repeated.calendar_rows);
        let mut calendar = delta.calendar.unwrap_or(project_calendar(&old, window)?);
        for (i, row) in delta.calendar_rows {
            assert_eq!(calendar[i].id, row.id);
            assert_eq!(calendar[i].occurrence_key, row.occurrence_key);
            calendar[i] = row;
        }
        assert_eq!(calendar, project_calendar(&new, window)?);
        assert!(delta.reminders.is_none());
        base = delta.version;
        old = new;
    }
    Ok(())
}
