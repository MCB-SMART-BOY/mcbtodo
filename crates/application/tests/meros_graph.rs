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
    use mcbtodo_application::WorkUnitGraphSource;
    use mcbtodo_application::meros_graph::query_work_unit_graph_once;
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
}
