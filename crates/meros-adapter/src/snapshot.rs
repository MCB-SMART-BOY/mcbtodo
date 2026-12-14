//! Minimal read-only reader for mcbtodo projection v1 snapshot directories.
//!
//! The prototype validates manifest contract/version, record structure,
//! canonical UUIDs, global ID uniqueness, reference endpoints/kinds and the
//! snapshot digest. Domain-level attribute validation remains the exporter's
//! responsibility.

use std::{collections::BTreeMap, fs, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    error::{AdapterError, Result, codes},
    model::{EntityKind, RefRel},
};

pub const CONTRACT: &str = "mcbtodo.projection";
pub const CONTRACT_VERSION: u32 = 1;
pub const MANIFEST_FILE: &str = "manifest.json";
pub const RECORDS_FILE: &str = "records.ndjson";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Exporter {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub path: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub contract: String,
    pub contract_version: u32,
    pub vault_id: String,
    pub snapshot_id: String,
    pub observed_at: String,
    pub exporter: Exporter,
    pub sources: Vec<Source>,
}

#[derive(Serialize)]
struct DigestView<'a> {
    contract: &'a str,
    contract_version: u32,
    vault_id: &'a str,
    observed_at: &'a str,
    exporter: &'a Exporter,
    sources: &'a [Source],
}

impl Manifest {
    pub fn compute_snapshot_id(&self, records_bytes: &[u8]) -> Result<String> {
        let view = DigestView {
            contract: &self.contract,
            contract_version: self.contract_version,
            vault_id: &self.vault_id,
            observed_at: &self.observed_at,
            exporter: &self.exporter,
            sources: &self.sources,
        };
        let digest_bytes = serde_json::to_vec(&view)
            .map_err(|error| AdapterError::contract(codes::INVALID_MANIFEST, error.to_string()))?;
        let mut hasher = Sha256::new();
        hasher.update(&digest_bytes);
        hasher.update(b"\n");
        hasher.update(records_bytes);
        Ok(format!("sha256:{:x}", hasher.finalize()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotRef {
    pub rel: RefRel,
    pub target_kind: EntityKind,
    pub target_id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SnapshotRecord {
    pub kind: EntityKind,
    pub id: String,
    pub attributes: Value,
    pub refs: Vec<SnapshotRef>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub manifest: Manifest,
    pub records: Vec<SnapshotRecord>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRecord {
    kind: String,
    id: String,
    attributes: Value,
    refs: Vec<RawRef>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRef {
    rel: String,
    target_kind: String,
    target_id: String,
}

/// Read and validate one snapshot directory without modifying it.
pub fn read_snapshot_dir(dir: &Path) -> Result<Snapshot> {
    let manifest_bytes = fs::read(dir.join(MANIFEST_FILE)).map_err(|error| {
        AdapterError::contract(
            codes::INVALID_MANIFEST,
            format!("reading {}: {error}", dir.join(MANIFEST_FILE).display()),
        )
    })?;
    let records_bytes = fs::read(dir.join(RECORDS_FILE)).map_err(|error| {
        AdapterError::contract(
            codes::INVALID_RECORD,
            format!("reading {}: {error}", dir.join(RECORDS_FILE).display()),
        )
    })?;
    validate_snapshot_bytes(&manifest_bytes, &records_bytes)
}

/// Validate manifest and records bytes and return a typed snapshot.
pub fn validate_snapshot_bytes(manifest_bytes: &[u8], records_bytes: &[u8]) -> Result<Snapshot> {
    let manifest: Manifest = serde_json::from_slice(manifest_bytes)
        .map_err(|error| AdapterError::contract(codes::INVALID_MANIFEST, error.to_string()))?;
    if manifest.contract != CONTRACT || manifest.contract_version != CONTRACT_VERSION {
        return Err(AdapterError::contract(
            codes::UNSUPPORTED_CONTRACT_VERSION,
            format!(
                "unsupported contract {} version {}",
                manifest.contract, manifest.contract_version
            ),
        ));
    }
    if !is_canonical_uuid(&manifest.vault_id) {
        return Err(AdapterError::contract(
            codes::INVALID_MANIFEST,
            format!("vault_id {} is not a canonical UUID", manifest.vault_id),
        ));
    }
    if !is_prefixed_sha256(&manifest.snapshot_id) {
        return Err(AdapterError::contract(
            codes::INVALID_MANIFEST,
            "snapshot_id must be sha256:<64 lowercase hex>",
        ));
    }

    let records_text = std::str::from_utf8(records_bytes)
        .map_err(|error| AdapterError::contract(codes::INVALID_RECORD, error.to_string()))?;
    if !records_text.is_empty() && !records_text.ends_with('\n') {
        return Err(AdapterError::contract(
            codes::INVALID_RECORD,
            "records.ndjson must end with a newline",
        ));
    }
    let mut records = Vec::new();
    for (index, line) in records_text.lines().enumerate() {
        if line.is_empty() {
            return Err(AdapterError::contract(
                codes::INVALID_RECORD,
                format!("empty record line {}", index + 1),
            ));
        }
        let raw: RawRecord = serde_json::from_str(line).map_err(|error| {
            AdapterError::contract(
                codes::INVALID_RECORD,
                format!("record line {}: {error}", index + 1),
            )
        })?;
        let kind = EntityKind::from_contract(&raw.kind).ok_or_else(|| {
            AdapterError::contract(
                codes::UNSUPPORTED_KIND,
                format!("unsupported record kind {}", raw.kind),
            )
        })?;
        if !is_canonical_uuid(&raw.id) {
            return Err(AdapterError::contract(
                codes::INVALID_RECORD,
                format!("record id {} is not a canonical UUID", raw.id),
            ));
        }
        if !raw.attributes.is_object() {
            return Err(AdapterError::contract(
                codes::INVALID_RECORD,
                format!("record {} attributes must be an object", raw.id),
            ));
        }
        let mut refs = Vec::with_capacity(raw.refs.len());
        for raw_ref in raw.refs {
            let rel = RefRel::from_contract(&raw_ref.rel).ok_or_else(|| {
                AdapterError::contract(
                    codes::INVALID_REFERENCE,
                    format!("unknown relation {}", raw_ref.rel),
                )
            })?;
            let target_kind = EntityKind::from_contract(&raw_ref.target_kind).ok_or_else(|| {
                AdapterError::contract(
                    codes::INVALID_REFERENCE,
                    format!("unknown target kind {}", raw_ref.target_kind),
                )
            })?;
            if !is_canonical_uuid(&raw_ref.target_id) {
                return Err(AdapterError::contract(
                    codes::INVALID_REFERENCE,
                    format!("reference target id {} is not canonical", raw_ref.target_id),
                ));
            }
            if !ref_shape_allowed(kind, rel, target_kind) {
                return Err(AdapterError::contract(
                    codes::INVALID_REFERENCE,
                    format!(
                        "relation {} from {} to {} is not allowed",
                        rel.as_str(),
                        kind.as_str(),
                        target_kind.as_str()
                    ),
                ));
            }
            refs.push(SnapshotRef {
                rel,
                target_kind,
                target_id: raw_ref.target_id,
            });
        }
        records.push(SnapshotRecord {
            kind,
            id: raw.id,
            attributes: raw.attributes,
            refs,
        });
    }

    let mut kinds_by_id: BTreeMap<String, EntityKind> = BTreeMap::new();
    for record in &records {
        if kinds_by_id.insert(record.id.clone(), record.kind).is_some() {
            return Err(AdapterError::contract(
                codes::DUPLICATE_EXTERNAL_ID,
                format!("duplicate external UUID {}", record.id),
            ));
        }
    }
    for record in &records {
        for reference in &record.refs {
            let actual_kind = kinds_by_id.get(&reference.target_id).ok_or_else(|| {
                AdapterError::contract(
                    codes::DANGLING_REF,
                    format!(
                        "{} {} references missing {} {}",
                        record.kind.as_str(),
                        record.id,
                        reference.target_kind.as_str(),
                        reference.target_id
                    ),
                )
            })?;
            if *actual_kind != reference.target_kind {
                return Err(AdapterError::contract(
                    codes::INVALID_REFERENCE,
                    format!(
                        "reference target {} has kind {}, expected {}",
                        reference.target_id,
                        actual_kind.as_str(),
                        reference.target_kind.as_str()
                    ),
                ));
            }
        }
    }

    let expected = manifest.compute_snapshot_id(records_bytes)?;
    if expected != manifest.snapshot_id {
        return Err(AdapterError::contract(
            codes::SNAPSHOT_DIGEST_MISMATCH,
            format!(
                "manifest snapshot_id {} does not match computed {}",
                manifest.snapshot_id, expected
            ),
        ));
    }

    Ok(Snapshot { manifest, records })
}

fn ref_shape_allowed(source: EntityKind, rel: RefRel, target: EntityKind) -> bool {
    match rel {
        RefRel::Project => {
            matches!(
                source,
                EntityKind::Task | EntityKind::WorkUnit | EntityKind::InboxEntry
            ) && target == EntityKind::Project
        }
        RefRel::ParentTask => source == EntityKind::WorkUnit && target == EntityKind::Task,
        RefRel::DependsOn => source == EntityKind::WorkUnit && target == EntityKind::WorkUnit,
        RefRel::Template => source == EntityKind::Task && target == EntityKind::Task,
        RefRel::Target => {
            source == EntityKind::Reminder
                && matches!(target, EntityKind::Task | EntityKind::WorkUnit)
        }
    }
}

pub fn is_canonical_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        match index {
            8 | 13 | 18 | 23 => {
                if *byte != b'-' {
                    return false;
                }
            }
            _ => {
                if !matches!(byte, b'0'..=b'9' | b'a'..=b'f') {
                    return false;
                }
            }
        }
    }
    true
}

pub fn is_prefixed_sha256(value: &str) -> bool {
    value.len() == 7 + 64
        && value.starts_with("sha256:")
        && value[7..]
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}
