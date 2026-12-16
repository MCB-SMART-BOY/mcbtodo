use std::path::{Path, PathBuf};

use chrono_tz::UTC;
use mcbtodo_application::{VaultQueries, project_work_unit_graph};
use mcbtodo_vault::Vault;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture_vault() -> PathBuf {
    repo_root().join("tests/fixtures/projection-vault")
}

#[test]
fn vault_queries_graph_fallback_remains_available() {
    let root = fixture_vault();
    let vault = Vault::load(&root, UTC).unwrap();
    let expected = project_work_unit_graph(&vault);
    let actual = VaultQueries::new(&root, UTC).work_unit_graph().unwrap();
    assert_eq!(actual, expected);
}

#[cfg(feature = "meros-graph")]
mod meros_enabled {
    use std::{fs, path::Path};

    use super::*;
    use mcbtodo_application::meros_graph::query_work_unit_graph_once;
    use mcbtodo_application::{MerosWorkUnitGraph, WorkUnitGraphSource};
    use mcbtodo_domain::Id;

    fn copy_tree(source: &Path, destination: &Path) {
        fs::create_dir_all(destination).unwrap();
        for entry in fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let target = destination.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    #[test]
    fn meros_path_is_used_and_matches_vault_after_markdown_edits() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("vault");
        copy_tree(&fixture_vault(), &root);
        let queries = VaultQueries::new(&root, UTC);

        let (meros, source) = queries.work_unit_graph_with_source().unwrap();
        assert_eq!(source, WorkUnitGraphSource::Meros);
        let expected = project_work_unit_graph(&Vault::load(&root, UTC).unwrap());
        assert_eq!(meros, expected);
        assert_eq!(
            query_work_unit_graph_once(&root, UTC).unwrap(),
            expected,
            "strict Meros path must succeed on an initialized Vault"
        );

        // Editing Markdown titles and dependency edges is reflected on the
        // next query without retrying a stale projection.
        let implement = root.join("projects/demo/units/implement.md");
        let edited = fs::read_to_string(&implement)
            .unwrap()
            .replace("# Implement Projection", "# Implement Projection Edited")
            .replace(
                "depends_on: [30000000-0000-4000-8000-000000000001]",
                "depends_on: []",
            );
        fs::write(&implement, edited).unwrap();

        let (meros, source) = queries.work_unit_graph_with_source().unwrap();
        assert_eq!(source, WorkUnitGraphSource::Meros);
        let vault = Vault::load(&root, UTC).unwrap();
        let expected = project_work_unit_graph(&vault);
        assert_eq!(meros, expected);
        let implement_id = Id::parse_str("30000000-0000-4000-8000-000000000002").unwrap();
        let node = meros
            .nodes
            .iter()
            .find(|node| node.id == implement_id)
            .unwrap();
        assert_eq!(node.title, "Implement Projection Edited");
        assert!(node.prerequisites.is_empty());
        assert!(!node.blocked);
    }

    #[test]
    fn missing_vault_id_falls_back_to_the_vault_path() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("vault");
        copy_tree(&fixture_vault(), &root);
        fs::remove_file(root.join(".mcbtodo-vault.json")).unwrap();
        let queries = VaultQueries::new(&root, UTC);

        let error = query_work_unit_graph_once(&root, UTC).unwrap_err();
        assert_eq!(error.code(), Some("missing_vault_id"));

        let (graph, source) = queries.work_unit_graph_with_source().unwrap();
        assert_eq!(source, WorkUnitGraphSource::VaultFallback);
        let expected = project_work_unit_graph(&Vault::load(&root, UTC).unwrap());
        assert_eq!(graph, expected);
    }
    #[test]
    fn long_lived_service_reuses_generation_and_updates_incrementally() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("vault");
        copy_tree(&fixture_vault(), &root);
        let service = MerosWorkUnitGraph::new().unwrap();

        let first = service.query(&root, UTC).unwrap();
        assert_eq!(first.source, WorkUnitGraphSource::Meros);
        assert_eq!(first.generation, Some(1));
        assert!(!first.updated);
        assert!(!first.rebuilt);
        let expected = project_work_unit_graph(&Vault::load(&root, UTC).unwrap());
        assert_eq!(first.graph, expected);

        // A title-only edit does not change projection records, so the
        // existing Meros store generation is reused while the fresh title from
        // the captured Vault observation is returned.
        let read_spec = root.join("projects/demo/units/read-spec.md");
        let title_edit = fs::read_to_string(&read_spec)
            .unwrap()
            .replace("# Read Specification", "# Read Specification Edited");
        fs::write(&read_spec, title_edit).unwrap();
        let second = service.query(&root, UTC).unwrap();
        assert_eq!(second.source, WorkUnitGraphSource::Meros);
        assert_eq!(second.generation, Some(1));
        assert!(!second.updated);
        assert!(!second.rebuilt);
        assert!(
            second
                .graph
                .nodes
                .iter()
                .any(|node| node.title == "Read Specification Edited")
        );

        // A status/dependency change triggers one transactional incremental
        // update in the same long-lived store generation chain.
        let implement = root.join("projects/demo/units/implement.md");
        let edited = fs::read_to_string(&implement)
            .unwrap()
            .replace("status: in_progress", "status: completed")
            .replace(
                "depends_on: [30000000-0000-4000-8000-000000000001]",
                "depends_on: []",
            );
        fs::write(&implement, edited).unwrap();
        let third = service.query(&root, UTC).unwrap();
        assert_eq!(third.source, WorkUnitGraphSource::Meros);
        assert_eq!(third.generation, Some(2));
        assert!(third.updated);
        assert!(!third.rebuilt);
        let expected = project_work_unit_graph(&Vault::load(&root, UTC).unwrap());
        assert_eq!(third.graph, expected);
        let implement_id = Id::parse_str("30000000-0000-4000-8000-000000000002").unwrap();
        let implement_node = third
            .graph
            .nodes
            .iter()
            .find(|node| node.id == implement_id)
            .unwrap();
        assert!(!implement_node.blocked);
        assert!(implement_node.prerequisites.is_empty());

        // Adding a WorkUnit updates the same store incrementally again.
        fs::write(
            root.join("projects/demo/units/verify.md"),
            "---\nschema: mcbtodo.work-unit/v1\n\
             id: 30000000-0000-4000-8000-000000000003\n\
             project_id: 10000000-0000-4000-8000-000000000001\n\
             parent_task_id: 02051d37-d7d9-4331-88f5-ce38a1a36f05\n\
             status: todo\n\
             priority: normal\n\
             estimated_minutes: 30\n\
             depends_on: [30000000-0000-4000-8000-000000000002]\n\
             tags: [verify]\n---\n\n# Verify Projection\n",
        )
        .unwrap();
        let fourth = service.query(&root, UTC).unwrap();
        assert_eq!(fourth.source, WorkUnitGraphSource::Meros);
        assert_eq!(fourth.generation, Some(3));
        assert!(fourth.updated);
        assert!(!fourth.rebuilt);
        let expected = project_work_unit_graph(&Vault::load(&root, UTC).unwrap());
        assert_eq!(fourth.graph, expected);
        let verify_id = Id::parse_str("30000000-0000-4000-8000-000000000003").unwrap();
        assert!(
            fourth
                .graph
                .nodes
                .iter()
                .find(|node| node.id == verify_id)
                .is_some()
        );

        // Removing an entity also updates incrementally and keeps parity.
        fs::remove_file(root.join("projects/demo/units/verify.md")).unwrap();
        let fifth = service.query(&root, UTC).unwrap();
        assert_eq!(fifth.source, WorkUnitGraphSource::Meros);
        assert_eq!(fifth.generation, Some(4));
        assert!(fifth.updated);
        assert!(fifth.graph.nodes.iter().all(|node| node.id != verify_id));
        assert_eq!(
            fifth.graph,
            project_work_unit_graph(&Vault::load(&root, UTC).unwrap())
        );
    }

    #[test]
    fn service_isolates_vault_roots_and_falls_back_without_identity() {
        let temp = tempfile::tempdir().unwrap();
        let root_a = temp.path().join("vault-a");
        let root_b = temp.path().join("vault-b");
        copy_tree(&fixture_vault(), &root_a);
        copy_tree(&fixture_vault(), &root_b);
        fs::write(
            root_b.join(".mcbtodo-vault.json"),
            "{\"schema\":\"mcbtodo.vault/v1\",\"vault_id\":\"22222222-2222-4222-8222-222222222222\"}\n",
        )
        .unwrap();
        let service = MerosWorkUnitGraph::new().unwrap();

        let a = service.query(&root_a, UTC).unwrap();
        assert_eq!(a.source, WorkUnitGraphSource::Meros);
        assert_eq!(a.generation, Some(1));
        let b = service.query(&root_b, UTC).unwrap();
        assert_eq!(b.source, WorkUnitGraphSource::Meros);
        assert_eq!(b.generation, Some(1));
        let a_again = service.query(&root_a, UTC).unwrap();
        assert_eq!(a_again.source, WorkUnitGraphSource::Meros);
        assert_eq!(a_again.generation, Some(1));
        assert_eq!(a_again.graph, a.graph);

        let root_no_id = temp.path().join("vault-no-id");
        copy_tree(&fixture_vault(), &root_no_id);
        fs::remove_file(root_no_id.join(".mcbtodo-vault.json")).unwrap();
        let fallback = service.query(&root_no_id, UTC).unwrap();
        assert_eq!(fallback.source, WorkUnitGraphSource::VaultFallback);
        assert_eq!(fallback.generation, None);
        assert!(!fallback.updated);
        assert!(!fallback.rebuilt);
        assert_eq!(
            fallback.graph,
            project_work_unit_graph(&Vault::load(&root_no_id, UTC).unwrap())
        );
    }
}
