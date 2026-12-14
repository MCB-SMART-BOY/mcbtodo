use std::path::{Path, PathBuf};

use mcbtodo_meros_adapter::snapshot::read_snapshot_dir;
use mcbtodo_meros_adapter::{ProjectionIndex, codes};

fn vectors() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/contracts/vectors")
}

#[test]
fn valid_vectors_import_into_read_only_generations() {
    for name in ["complete-snapshot", "empty-snapshot"] {
        let dir = vectors().join("valid").join(name);
        let snapshot = read_snapshot_dir(&dir).unwrap();
        let index = ProjectionIndex::from_snapshot_dir(&dir).unwrap();
        assert_eq!(index.directory().len(), snapshot.records.len());
        let graph = index.work_unit_graph().unwrap();
        assert_eq!(
            graph.order.len(),
            snapshot
                .records
                .iter()
                .filter(|record| record.kind.as_str() == "mcbtodo.work-unit/v1")
                .count()
        );
    }
    let empty =
        ProjectionIndex::from_snapshot_dir(&vectors().join("valid/empty-snapshot")).unwrap();
    assert!(empty.directory().is_empty());
    assert_eq!(empty.relation_count(), 0);
    let graph = empty.work_unit_graph().unwrap();
    assert!(graph.order.is_empty());
}

#[test]
fn invalid_vectors_report_contract_diagnostic_codes() {
    for (name, expected) in [
        ("duplicate_uuid", codes::DUPLICATE_EXTERNAL_ID),
        ("dangling_ref", codes::DANGLING_REF),
        (
            "unsupported_contract_version",
            codes::UNSUPPORTED_CONTRACT_VERSION,
        ),
        ("snapshot_digest_mismatch", codes::SNAPSHOT_DIGEST_MISMATCH),
        ("unknown_kind", codes::UNSUPPORTED_KIND),
    ] {
        let dir = vectors().join("invalid").join(name);
        let error = read_snapshot_dir(&dir).err().unwrap();
        assert_eq!(error.code(), expected, "vector {name}: {error}");
    }
}
