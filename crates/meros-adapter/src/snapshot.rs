//! Minimal read-only reader for mcbtodo projection v1 snapshot directories.
//!
//! The prototype validates manifest contract/version, record structure,
//! canonical UUIDs, global ID uniqueness, reference endpoints/kinds, temporal
//! date/clock/offset ranges in manifest and record attributes, and the
//! snapshot digest. Other domain-level attribute validation remains the
//! exporter's responsibility.

use std::{cmp::Ordering, collections::BTreeMap, fs, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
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
    pub fn canonical_bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = serde_json::to_vec(self)
            .map_err(|error| AdapterError::contract(codes::INVALID_MANIFEST, error.to_string()))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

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

impl Snapshot {
    /// Count records by contract kind, including kinds with zero records.
    pub fn counts_by_kind(&self) -> BTreeMap<&'static str, usize> {
        let mut counts = BTreeMap::new();
        for key in crate::model::TYPE_KEYS {
            counts.insert(key, 0usize);
        }
        for record in &self.records {
            *counts.entry(record.kind.as_str()).or_insert(0) += 1;
        }
        counts
    }

    /// SHA-256 of the canonical sorted NDJSON record bytes, independent of
    /// manifest fields such as `observed_at`.
    pub fn content_digest(&self) -> Result<String> {
        let mut ordered: Vec<&SnapshotRecord> = self.records.iter().collect();
        ordered.sort_by(|left, right| {
            (left.kind.as_str(), left.id.as_str()).cmp(&(right.kind.as_str(), right.id.as_str()))
        });
        let mut hasher = Sha256::new();
        for record in ordered {
            let line =
                canonical_record_json(record.kind, &record.id, &record.attributes, &record.refs)?;
            hasher.update(line.as_bytes());
            hasher.update(b"\n");
        }
        Ok(format!("sha256:{:x}", hasher.finalize()))
    }
}

impl SnapshotRecord {
    /// SHA-256 of this record's exact canonical NDJSON line bytes
    /// (excluding the trailing newline), matching contract digest semantics.
    pub fn record_digest(&self) -> Result<String> {
        let line = canonical_record_json(self.kind, &self.id, &self.attributes, &self.refs)?;
        Ok(format!("sha256:{:x}", Sha256::digest(line.as_bytes())))
    }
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

fn validate_manifest_fields(manifest: &Manifest) -> Result<()> {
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
    if !is_utc_timestamp(&manifest.observed_at) {
        return Err(AdapterError::contract(
            codes::INVALID_MANIFEST,
            format!(
                "manifest.observed_at must be an RFC 3339 UTC timestamp: {:?}",
                manifest.observed_at
            ),
        ));
    }
    if manifest.exporter.name.is_empty() || manifest.exporter.version.is_empty() {
        return Err(AdapterError::contract(
            codes::INVALID_MANIFEST,
            "manifest.exporter name and version must be non-empty",
        ));
    }
    validate_sources(&manifest.sources).map_err(|message| {
        AdapterError::contract(
            codes::INVALID_MANIFEST,
            format!("manifest.sources {message}"),
        )
    })?;
    Ok(())
}

/// Validate a caller-supplied structured snapshot before staging.
///
/// This validates manifest fields, IDs, attributes, reference shapes and
/// targets, and recomputes the `snapshot_id` over the canonical digest view
/// and canonical sorted record bytes. Byte-level canonical manifest/record
/// serialization is checked by `validate_snapshot_bytes` and
/// `read_snapshot_dir`.
pub fn validate_snapshot(snapshot: &Snapshot) -> Result<()> {
    validate_manifest_fields(&snapshot.manifest)?;
    let mut kinds_by_id: BTreeMap<&str, EntityKind> = BTreeMap::new();
    for record in &snapshot.records {
        if !is_canonical_uuid(&record.id) {
            return Err(AdapterError::contract(
                codes::INVALID_RECORD,
                format!("record id {} is not a canonical UUID", record.id),
            ));
        }
        if !record.attributes.is_object() {
            return Err(AdapterError::contract(
                codes::INVALID_RECORD,
                format!("record {} attributes must be an object", record.id),
            ));
        }
        validate_record_attributes(record.kind, &record.attributes).map_err(|message| {
            AdapterError::contract(
                codes::INVALID_RECORD,
                format!("record {} ({}): {message}", record.id, record.kind.as_str()),
            )
        })?;
        let mut seen_refs = std::collections::BTreeSet::new();
        for reference in &record.refs {
            if !is_canonical_uuid(&reference.target_id) {
                return Err(AdapterError::contract(
                    codes::INVALID_REFERENCE,
                    format!(
                        "reference target id {} is not canonical",
                        reference.target_id
                    ),
                ));
            }
            if !ref_shape_allowed(record.kind, reference.rel, reference.target_kind) {
                return Err(AdapterError::contract(
                    codes::INVALID_REFERENCE,
                    format!(
                        "relation {} from {} to {} is not allowed",
                        reference.rel.as_str(),
                        record.kind.as_str(),
                        reference.target_kind.as_str()
                    ),
                ));
            }
            if !seen_refs.insert((reference.rel, reference.target_id.as_str())) {
                return Err(AdapterError::contract(
                    codes::INVALID_REFERENCE,
                    format!(
                        "record {} ({}): duplicate {} reference to {}",
                        record.id,
                        record.kind.as_str(),
                        reference.rel.as_str(),
                        reference.target_id
                    ),
                ));
            }
        }
        validate_ref_shape(record.kind, &record.refs).map_err(|message| {
            AdapterError::contract(
                codes::INVALID_REFERENCE,
                format!("record {} ({}): {message}", record.id, record.kind.as_str()),
            )
        })?;
        if kinds_by_id
            .insert(record.id.as_str(), record.kind)
            .is_some()
        {
            return Err(AdapterError::contract(
                codes::DUPLICATE_EXTERNAL_ID,
                format!("duplicate external UUID {}", record.id),
            ));
        }
    }
    for record in &snapshot.records {
        for reference in &record.refs {
            let actual_kind = kinds_by_id
                .get(reference.target_id.as_str())
                .ok_or_else(|| {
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

    let mut ordered_records: Vec<&SnapshotRecord> = snapshot.records.iter().collect();
    ordered_records.sort_by(|left, right| {
        (left.kind.as_str(), left.id.as_str()).cmp(&(right.kind.as_str(), right.id.as_str()))
    });
    let mut records_bytes = Vec::new();
    for record in ordered_records {
        let line =
            canonical_record_json(record.kind, &record.id, &record.attributes, &record.refs)?;
        records_bytes.extend_from_slice(line.as_bytes());
        records_bytes.push(b'\n');
    }
    let expected = snapshot.manifest.compute_snapshot_id(&records_bytes)?;
    if snapshot.manifest.snapshot_id != expected {
        return Err(AdapterError::contract(
            codes::SNAPSHOT_DIGEST_MISMATCH,
            format!(
                "manifest snapshot_id {} does not match computed {}",
                snapshot.manifest.snapshot_id, expected
            ),
        ));
    }
    Ok(())
}

/// Validate manifest and records bytes and return a typed snapshot.
pub fn validate_snapshot_bytes(manifest_bytes: &[u8], records_bytes: &[u8]) -> Result<Snapshot> {
    let manifest: Manifest = serde_json::from_slice(manifest_bytes)
        .map_err(|error| AdapterError::contract(codes::INVALID_MANIFEST, error.to_string()))?;
    validate_manifest_fields(&manifest)?;
    let canonical_manifest = manifest.canonical_bytes()?;
    if manifest_bytes != canonical_manifest.as_slice() {
        return Err(AdapterError::contract(
            codes::INVALID_MANIFEST,
            "manifest.json must use canonical compact serialization with fixed field order and exactly one trailing LF",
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
    if records_bytes.contains(&b'\r') {
        return Err(AdapterError::contract(
            codes::INVALID_RECORD,
            "records.ndjson must use LF line endings",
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
        validate_record_attributes(kind, &raw.attributes).map_err(|message| {
            AdapterError::contract(
                codes::INVALID_RECORD,
                format!("record {} ({}): {message}", raw.id, kind.as_str()),
            )
        })?;
        let mut refs = Vec::with_capacity(raw.refs.len());
        let mut seen_refs = std::collections::BTreeSet::new();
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
            if !seen_refs.insert((rel, raw_ref.target_id.clone())) {
                return Err(AdapterError::contract(
                    codes::INVALID_REFERENCE,
                    format!(
                        "record {} ({}): duplicate {} reference to {}",
                        raw.id,
                        kind.as_str(),
                        rel.as_str(),
                        raw_ref.target_id
                    ),
                ));
            }
            refs.push(SnapshotRef {
                rel,
                target_kind,
                target_id: raw_ref.target_id,
            });
        }
        validate_ref_shape(kind, &refs).map_err(|message| {
            AdapterError::contract(
                codes::INVALID_REFERENCE,
                format!("record {} ({}): {message}", raw.id, kind.as_str()),
            )
        })?;
        let canonical_record = canonical_record_json(kind, &raw.id, &raw.attributes, &refs)?;
        if line != canonical_record {
            return Err(AdapterError::contract(
                codes::INVALID_RECORD,
                format!(
                    "record line {} is not the contract's canonical compact record serialization",
                    index + 1
                ),
            ));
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
    let mut previous_key: Option<(&str, &str)> = None;
    for (index, record) in records.iter().enumerate() {
        let key = (record.kind.as_str(), record.id.as_str());
        if let Some(previous) = previous_key
            && key <= previous
        {
            return Err(AdapterError::contract(
                codes::INVALID_RECORD,
                format!(
                    "records.ndjson line {} is not strictly sorted by (kind, id): {} {} follows {} {}",
                    index + 1,
                    key.0,
                    key.1,
                    previous.0,
                    previous.1
                ),
            ));
        }
        previous_key = Some(key);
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

/// Render the contract's canonical compact JSON line for a record.
///
/// Known attribute fields are emitted in the v1 whitelist order and nested
/// structures use their schema field order. Unknown optional top-level
/// attributes are preserved after the known fields in lexicographic key order.
pub fn canonical_record_json(
    kind: EntityKind,
    id: &str,
    attributes: &Value,
    refs: &[SnapshotRef],
) -> Result<String> {
    let attributes = attributes.as_object().ok_or_else(|| {
        AdapterError::contract(codes::INVALID_RECORD, "attributes must be an object")
    })?;
    let attributes = canonical_attributes(kind, attributes)?;
    let mut refs_json = String::from("[");
    for (index, reference) in refs.iter().enumerate() {
        if index > 0 {
            refs_json.push(',');
        }
        let rel = json_string(reference.rel.as_str()).ok_or_else(encode_error)?;
        let target_kind = json_string(reference.target_kind.as_str()).ok_or_else(encode_error)?;
        let target_id = json_string(&reference.target_id).ok_or_else(encode_error)?;
        let object = ordered_object(&[
            ("rel", rel),
            ("target_kind", target_kind),
            ("target_id", target_id),
        ])
        .ok_or_else(encode_error)?;
        refs_json.push_str(&object);
    }
    refs_json.push(']');
    let kind = json_string(kind.as_str()).ok_or_else(encode_error)?;
    let id = json_string(id).ok_or_else(encode_error)?;
    ordered_object(&[
        ("kind", kind),
        ("id", id),
        ("attributes", attributes),
        ("refs", refs_json),
    ])
    .ok_or_else(encode_error)
}

fn encode_error() -> AdapterError {
    AdapterError::contract(
        codes::INVALID_RECORD,
        "failed to encode canonical record JSON",
    )
}

fn json_string(value: &str) -> Option<String> {
    serde_json::to_string(value).ok()
}

fn ordered_object(fields: &[(&str, String)]) -> Option<String> {
    let mut out = String::from("{");
    for (index, (key, value)) in fields.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&json_string(key)?);
        out.push(':');
        out.push_str(value);
    }
    out.push('}');
    Some(out)
}

fn canonical_generic_json(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned())
}

fn attribute_order(kind: EntityKind) -> &'static [&'static str] {
    match kind {
        EntityKind::Project => &["status", "active_period", "deadline", "tags"],
        EntityKind::Task => &["status", "priority", "active_period", "deadline", "tags"],
        EntityKind::WorkUnit => &[
            "status",
            "priority",
            "estimated_minutes",
            "deadline",
            "time_blocks",
            "workflow_revision",
            "tags",
        ],
        EntityKind::CalendarEvent => &["when", "availability", "tags"],
        EntityKind::Reminder => &["schedule"],
        EntityKind::InboxEntry => &["captured_at", "tags"],
    }
}

fn canonical_attributes(kind: EntityKind, attributes: &Map<String, Value>) -> Result<String> {
    let order = attribute_order(kind);
    let mut out = String::from("{");
    let mut first = true;
    for key in order {
        let Some(value) = attributes.get(*key) else {
            continue;
        };
        if !first {
            out.push(',');
        }
        first = false;
        out.push_str(&json_string(key).ok_or_else(encode_error)?);
        out.push(':');
        out.push_str(&canonical_known_attribute(key, value));
    }
    let mut unknown: Vec<&str> = attributes
        .keys()
        .map(String::as_str)
        .filter(|key| !order.contains(key))
        .collect();
    unknown.sort_unstable();
    for key in unknown {
        let Some(value) = attributes.get(key) else {
            continue;
        };
        if !first {
            out.push(',');
        }
        first = false;
        out.push_str(&json_string(key).ok_or_else(encode_error)?);
        out.push(':');
        out.push_str(&canonical_generic_json(value));
    }
    out.push('}');
    Ok(out)
}

fn canonical_known_attribute(key: &str, value: &Value) -> String {
    match key {
        "active_period" | "deadline" => {
            if value.is_null() {
                "null".to_owned()
            } else if key == "active_period" {
                canonical_span(value).unwrap_or_else(|| canonical_generic_json(value))
            } else {
                canonical_deadline(value).unwrap_or_else(|| canonical_generic_json(value))
            }
        }
        "when" => canonical_span(value).unwrap_or_else(|| canonical_generic_json(value)),
        "time_blocks" => {
            canonical_time_blocks(value).unwrap_or_else(|| canonical_generic_json(value))
        }
        "schedule" => canonical_schedule(value).unwrap_or_else(|| canonical_generic_json(value)),
        _ => canonical_generic_json(value),
    }
}

fn object_str<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key)?.as_str()
}

fn canonical_span(value: &Value) -> Option<String> {
    let map = value.as_object()?;
    match object_str(map, "kind")? {
        "date_span" if map.len() == 3 => ordered_object(&[
            ("kind", json_string("date_span")?),
            ("start", json_string(object_str(map, "start")?)?),
            ("through", json_string(object_str(map, "through")?)?),
        ]),
        "date_time_span" if map.len() == 4 => ordered_object(&[
            ("kind", json_string("date_time_span")?),
            ("start", json_string(object_str(map, "start")?)?),
            ("end", json_string(object_str(map, "end")?)?),
            ("timezone", json_string(object_str(map, "timezone")?)?),
        ]),
        _ => None,
    }
}

fn canonical_deadline(value: &Value) -> Option<String> {
    let map = value.as_object()?;
    match object_str(map, "kind")? {
        "date" if map.len() == 2 => ordered_object(&[
            ("kind", json_string("date")?),
            ("value", json_string(object_str(map, "value")?)?),
        ]),
        "date_time" if map.len() == 3 => ordered_object(&[
            ("kind", json_string("date_time")?),
            ("value", json_string(object_str(map, "value")?)?),
            ("timezone", json_string(object_str(map, "timezone")?)?),
        ]),
        _ => None,
    }
}

fn canonical_time_blocks(value: &Value) -> Option<String> {
    let blocks = value.as_array()?;
    let mut items = Vec::with_capacity(blocks.len());
    for block in blocks {
        let map = block.as_object()?;
        if map.len() != 2 {
            return None;
        }
        let when = map.get("when")?.as_object()?;
        if when.len() != 3 {
            return None;
        }
        let when_json = ordered_object(&[
            ("start", json_string(object_str(when, "start")?)?),
            ("end", json_string(object_str(when, "end")?)?),
            ("timezone", json_string(object_str(when, "timezone")?)?),
        ])?;
        let availability = json_string(object_str(map, "availability")?)?;
        items.push(ordered_object(&[
            ("when", when_json),
            ("availability", availability),
        ])?);
    }
    Some(format!("[{}]", items.join(",")))
}

fn canonical_schedule(value: &Value) -> Option<String> {
    let map = value.as_object()?;
    match object_str(map, "kind")? {
        "once" if map.len() == 2 => {
            let at = map.get("at")?.as_object()?;
            if at.len() != 2 {
                return None;
            }
            let at_json = ordered_object(&[
                ("value", json_string(object_str(at, "value")?)?),
                ("timezone", json_string(object_str(at, "timezone")?)?),
            ])?;
            ordered_object(&[("kind", json_string("once")?), ("at", at_json)])
        }
        "recurring" if map.len() == 2 => {
            let rule = map.get("rule")?.as_object()?;
            if rule.len() != 7 {
                return None;
            }
            let through = match rule.get("through")? {
                Value::Null => "null".to_owned(),
                Value::String(value) => json_string(value)?,
                _ => return None,
            };
            let dst = rule.get("dst")?.as_object()?;
            if dst.len() != 2 {
                return None;
            }
            let dst_json = ordered_object(&[
                ("gap", json_string(object_str(dst, "gap")?)?),
                ("fold", json_string(object_str(dst, "fold")?)?),
            ])?;
            let interval = rule.get("interval")?.as_u64()?.to_string();
            let rule_json = ordered_object(&[
                ("start", json_string(object_str(rule, "start")?)?),
                ("through", through),
                ("time", json_string(object_str(rule, "time")?)?),
                ("timezone", json_string(object_str(rule, "timezone")?)?),
                ("frequency", json_string(object_str(rule, "frequency")?)?),
                ("interval", interval),
                ("dst", dst_json),
            ])?;
            ordered_object(&[("kind", json_string("recurring")?), ("rule", rule_json)])
        }
        _ => None,
    }
}

fn validate_record_attributes(
    kind: EntityKind,
    attributes: &Value,
) -> std::result::Result<(), String> {
    let map = attributes
        .as_object()
        .ok_or_else(|| "attributes must be an object".to_owned())?;
    let ctx = kind.as_str();
    match kind {
        EntityKind::Project => {
            require_attrs(map, &["status", "active_period", "deadline", "tags"], ctx)?;
            validate_enum_attr(
                map,
                "status",
                &["planned", "active", "completed", "cancelled", "archived"],
                ctx,
            )?;
            validate_optional_span_attr(map, "active_period", ctx)?;
            validate_optional_deadline_attr(map, "deadline", ctx)?;
            validate_tags(map, "tags", ctx)?;
        }
        EntityKind::Task => {
            require_attrs(
                map,
                &["status", "priority", "active_period", "deadline", "tags"],
                ctx,
            )?;
            validate_enum_attr(
                map,
                "status",
                &[
                    "todo",
                    "in_progress",
                    "waiting_review",
                    "completed",
                    "cancelled",
                    "archived",
                ],
                ctx,
            )?;
            validate_enum_attr(map, "priority", &["low", "normal", "high", "urgent"], ctx)?;
            validate_optional_span_attr(map, "active_period", ctx)?;
            validate_optional_deadline_attr(map, "deadline", ctx)?;
            validate_tags(map, "tags", ctx)?;
        }
        EntityKind::WorkUnit => {
            require_attrs(
                map,
                &[
                    "status",
                    "priority",
                    "estimated_minutes",
                    "deadline",
                    "time_blocks",
                    "workflow_revision",
                    "tags",
                ],
                ctx,
            )?;
            validate_enum_attr(
                map,
                "status",
                &[
                    "todo",
                    "in_progress",
                    "waiting_review",
                    "completed",
                    "cancelled",
                ],
                ctx,
            )?;
            validate_enum_attr(map, "priority", &["low", "normal", "high", "urgent"], ctx)?;
            validate_estimated_minutes(map, ctx)?;
            validate_optional_deadline_attr(map, "deadline", ctx)?;
            validate_time_blocks(map, ctx)?;
            validate_workflow_revision(map, ctx)?;
            validate_tags(map, "tags", ctx)?;
        }
        EntityKind::CalendarEvent => {
            require_attrs(map, &["when", "availability", "tags"], ctx)?;
            let when = map
                .get("when")
                .ok_or_else(|| format!("{ctx}.when missing"))?;
            validate_span(when, &format!("{ctx}.when"))?;
            validate_enum_attr(map, "availability", &["busy", "free"], ctx)?;
            validate_tags(map, "tags", ctx)?;
        }
        EntityKind::Reminder => {
            require_attrs(map, &["schedule"], ctx)?;
            validate_schedule(map, ctx)?;
        }
        EntityKind::InboxEntry => {
            require_attrs(map, &["captured_at", "tags"], ctx)?;
            let captured_at = attr_str(map, "captured_at", ctx)?;
            if !is_timestamp(captured_at) {
                return Err(format!(
                    "{ctx}.captured_at must be an RFC 3339 timestamp: {captured_at:?}"
                ));
            }
            validate_tags(map, "tags", ctx)?;
        }
    }
    Ok(())
}

fn require_attrs(
    attrs: &Map<String, Value>,
    required: &[&str],
    ctx: &str,
) -> std::result::Result<(), String> {
    for key in required {
        if !attrs.contains_key(*key) {
            return Err(format!("{ctx}.{key} missing"));
        }
    }
    Ok(())
}

fn attr_str<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    ctx: &str,
) -> std::result::Result<&'a str, String> {
    map.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{ctx}.{key} must be a string"))
}

fn require_object<'a>(
    value: &'a Value,
    ctx: &str,
) -> std::result::Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{ctx} must be an object"))
}

fn expect_exact_keys(
    map: &Map<String, Value>,
    expected: &[&str],
    ctx: &str,
) -> std::result::Result<(), String> {
    for key in expected {
        if !map.contains_key(*key) {
            return Err(format!("{ctx} is missing required field {key:?}"));
        }
    }
    for key in map.keys() {
        if !expected.contains(&key.as_str()) {
            return Err(format!("{ctx} contains unknown field {key:?}"));
        }
    }
    Ok(())
}

fn validate_enum_attr(
    attrs: &Map<String, Value>,
    key: &str,
    allowed: &[&str],
    ctx: &str,
) -> std::result::Result<(), String> {
    let value = attr_str(attrs, key, ctx)?;
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(format!("{ctx}.{key} has unsupported value {value:?}"))
    }
}

fn validate_tags(
    attrs: &Map<String, Value>,
    key: &str,
    ctx: &str,
) -> std::result::Result<(), String> {
    let value = attrs
        .get(key)
        .ok_or_else(|| format!("{ctx}.{key} missing"))?;
    let tags = value
        .as_array()
        .ok_or_else(|| format!("{ctx}.{key} must be an array"))?;
    for (index, tag) in tags.iter().enumerate() {
        if !tag.is_string() {
            return Err(format!("{ctx}.{key}[{index}] must be a string"));
        }
    }
    Ok(())
}

fn validate_estimated_minutes(
    attrs: &Map<String, Value>,
    ctx: &str,
) -> std::result::Result<(), String> {
    let value = attrs
        .get("estimated_minutes")
        .ok_or_else(|| format!("{ctx}.estimated_minutes missing"))?;
    if value.is_null() || value.as_u64().is_some() {
        Ok(())
    } else {
        Err(format!(
            "{ctx}.estimated_minutes must be null or a non-negative integer"
        ))
    }
}

fn validate_workflow_revision(
    attrs: &Map<String, Value>,
    ctx: &str,
) -> std::result::Result<(), String> {
    let value = attrs
        .get("workflow_revision")
        .ok_or_else(|| format!("{ctx}.workflow_revision missing"))?;
    if value.is_null() || value.is_string() {
        Ok(())
    } else {
        Err(format!("{ctx}.workflow_revision must be null or a string"))
    }
}

fn validate_optional_span_attr(
    attrs: &Map<String, Value>,
    key: &str,
    ctx: &str,
) -> std::result::Result<(), String> {
    let value = attrs
        .get(key)
        .ok_or_else(|| format!("{ctx}.{key} missing"))?;
    if !value.is_null() {
        validate_span(value, &format!("{ctx}.{key}"))?;
    }
    Ok(())
}

fn validate_span(value: &Value, ctx: &str) -> std::result::Result<(), String> {
    let map = require_object(value, ctx)?;
    let kind = attr_str(map, "kind", ctx)?;
    match kind {
        "date_span" => {
            expect_exact_keys(map, &["kind", "start", "through"], ctx)?;
            let start = attr_str(map, "start", ctx)?;
            let through = attr_str(map, "through", ctx)?;
            if !is_date(start) || !is_date(through) {
                return Err(format!(
                    "{ctx}: date_span start/through must be valid YYYY-MM-DD dates"
                ));
            }
            if start > through {
                return Err(format!(
                    "{ctx}: date_span start {start} must not be after through {through}"
                ));
            }
        }
        "date_time_span" => {
            expect_exact_keys(map, &["kind", "start", "end", "timezone"], ctx)?;
            let start = attr_str(map, "start", ctx)?;
            let end = attr_str(map, "end", ctx)?;
            let timezone = attr_str(map, "timezone", ctx)?;
            if !is_timestamp(start) || !is_timestamp(end) {
                return Err(format!(
                    "{ctx}: date_time_span start/end must be RFC 3339 timestamps"
                ));
            }
            match compare_timestamps(start, end) {
                Some(Ordering::Greater) => {
                    return Err(format!(
                        "{ctx}: date_time_span start {start} must not be after end {end}"
                    ));
                }
                Some(_) => {}
                None => {
                    return Err(format!(
                        "{ctx}: date_time_span start/end must be comparable RFC 3339 timestamps"
                    ));
                }
            }
            if timezone.is_empty() {
                return Err(format!("{ctx}.timezone must be non-empty"));
            }
        }
        other => return Err(format!("{ctx}: invalid span kind {other:?}")),
    }
    Ok(())
}

fn validate_optional_deadline_attr(
    attrs: &Map<String, Value>,
    key: &str,
    ctx: &str,
) -> std::result::Result<(), String> {
    let value = attrs
        .get(key)
        .ok_or_else(|| format!("{ctx}.{key} missing"))?;
    if !value.is_null() {
        validate_deadline(value, &format!("{ctx}.{key}"))?;
    }
    Ok(())
}

fn validate_deadline(value: &Value, ctx: &str) -> std::result::Result<(), String> {
    let map = require_object(value, ctx)?;
    let kind = attr_str(map, "kind", ctx)?;
    match kind {
        "date" => {
            expect_exact_keys(map, &["kind", "value"], ctx)?;
            let value = attr_str(map, "value", ctx)?;
            if !is_date(value) {
                return Err(format!("{ctx}.value must be a valid YYYY-MM-DD date"));
            }
        }
        "date_time" => {
            expect_exact_keys(map, &["kind", "value", "timezone"], ctx)?;
            let value = attr_str(map, "value", ctx)?;
            let timezone = attr_str(map, "timezone", ctx)?;
            if !is_timestamp(value) {
                return Err(format!("{ctx}.value must be an RFC 3339 timestamp"));
            }
            if timezone.is_empty() {
                return Err(format!("{ctx}.timezone must be non-empty"));
            }
        }
        other => return Err(format!("{ctx}: invalid deadline kind {other:?}")),
    }
    Ok(())
}

fn validate_time_blocks(attrs: &Map<String, Value>, ctx: &str) -> std::result::Result<(), String> {
    let time_blocks = attrs
        .get("time_blocks")
        .ok_or_else(|| format!("{ctx}.time_blocks missing"))?;
    let blocks = time_blocks
        .as_array()
        .ok_or_else(|| format!("{ctx}.time_blocks must be an array"))?;
    for (index, block) in blocks.iter().enumerate() {
        let block_ctx = format!("{ctx}.time_blocks[{index}]");
        let map = require_object(block, &block_ctx)?;
        expect_exact_keys(map, &["when", "availability"], &block_ctx)?;
        let when_ctx = format!("{block_ctx}.when");
        let when = map
            .get("when")
            .ok_or_else(|| format!("{when_ctx} missing"))?;
        let when_map = require_object(when, &when_ctx)?;
        expect_exact_keys(when_map, &["start", "end", "timezone"], &when_ctx)?;
        let start = attr_str(when_map, "start", &when_ctx)?;
        let end = attr_str(when_map, "end", &when_ctx)?;
        let timezone = attr_str(when_map, "timezone", &when_ctx)?;
        if !is_timestamp(start) || !is_timestamp(end) {
            return Err(format!("{when_ctx} start/end must be RFC 3339 timestamps"));
        }
        match compare_timestamps(start, end) {
            Some(Ordering::Greater) => {
                return Err(format!(
                    "{when_ctx}: start {start} must not be after end {end}"
                ));
            }
            Some(_) => {}
            None => {
                return Err(format!(
                    "{when_ctx}: start/end must be comparable RFC 3339 timestamps"
                ));
            }
        }
        if timezone.is_empty() {
            return Err(format!("{when_ctx}.timezone must be non-empty"));
        }
        validate_enum_attr(map, "availability", &["busy", "free"], &block_ctx)?;
    }
    Ok(())
}

fn validate_schedule(attrs: &Map<String, Value>, ctx: &str) -> std::result::Result<(), String> {
    let schedule_ctx = format!("{ctx}.schedule");
    let schedule = attrs
        .get("schedule")
        .ok_or_else(|| format!("{schedule_ctx} missing"))?;
    let map = require_object(schedule, &schedule_ctx)?;
    let kind = attr_str(map, "kind", &schedule_ctx)?;
    match kind {
        "once" => {
            expect_exact_keys(map, &["kind", "at"], &schedule_ctx)?;
            let at_ctx = format!("{schedule_ctx}.at");
            let at = map.get("at").ok_or_else(|| format!("{at_ctx} missing"))?;
            let at_map = require_object(at, &at_ctx)?;
            expect_exact_keys(at_map, &["value", "timezone"], &at_ctx)?;
            let value = attr_str(at_map, "value", &at_ctx)?;
            let timezone = attr_str(at_map, "timezone", &at_ctx)?;
            if !is_timestamp(value) {
                return Err(format!("{at_ctx}.value must be an RFC 3339 timestamp"));
            }
            if timezone.is_empty() {
                return Err(format!("{at_ctx}.timezone must be non-empty"));
            }
        }
        "recurring" => {
            expect_exact_keys(map, &["kind", "rule"], &schedule_ctx)?;
            let rule_ctx = format!("{schedule_ctx}.rule");
            let rule = map
                .get("rule")
                .ok_or_else(|| format!("{rule_ctx} missing"))?;
            let rule_map = require_object(rule, &rule_ctx)?;
            expect_exact_keys(
                rule_map,
                &[
                    "start",
                    "through",
                    "time",
                    "timezone",
                    "frequency",
                    "interval",
                    "dst",
                ],
                &rule_ctx,
            )?;
            let start = attr_str(rule_map, "start", &rule_ctx)?;
            if !is_date(start) {
                return Err(format!("{rule_ctx}.start must be a valid YYYY-MM-DD date"));
            }
            match rule_map.get("through") {
                Some(Value::Null) => {}
                Some(Value::String(through)) if is_date(through) => {
                    if start > through {
                        return Err(format!(
                            "{rule_ctx}: start {start} must not be after through {through}"
                        ));
                    }
                }
                _ => {
                    return Err(format!(
                        "{rule_ctx}.through must be null or a valid YYYY-MM-DD date"
                    ));
                }
            }
            let time = attr_str(rule_map, "time", &rule_ctx)?;
            if !is_clock_time(time) {
                return Err(format!("{rule_ctx}.time must be HH:MM:SS"));
            }
            let timezone = attr_str(rule_map, "timezone", &rule_ctx)?;
            if timezone.is_empty() {
                return Err(format!("{rule_ctx}.timezone must be non-empty"));
            }
            validate_enum_attr(rule_map, "frequency", &["daily", "weekly"], &rule_ctx)?;
            rule_map
                .get("interval")
                .and_then(Value::as_u64)
                .filter(|value| *value >= 1)
                .ok_or_else(|| format!("{rule_ctx}.interval must be an integer >= 1"))?;
            let dst_ctx = format!("{rule_ctx}.dst");
            let dst = rule_map
                .get("dst")
                .ok_or_else(|| format!("{dst_ctx} missing"))?;
            let dst_map = require_object(dst, &dst_ctx)?;
            expect_exact_keys(dst_map, &["gap", "fold"], &dst_ctx)?;
            validate_enum_attr(dst_map, "gap", &["skip", "next_valid"], &dst_ctx)?;
            validate_enum_attr(dst_map, "fold", &["earlier", "later"], &dst_ctx)?;
        }
        other => return Err(format!("{schedule_ctx}: invalid schedule kind {other:?}")),
    }
    Ok(())
}

fn compare_timestamps(left: &str, right: &str) -> Option<Ordering> {
    let (left_seconds, left_fraction) = timestamp_instant(left)?;
    let (right_seconds, right_fraction) = timestamp_instant(right)?;
    Some(
        left_seconds
            .cmp(&right_seconds)
            .then_with(|| compare_fractional_seconds(left_fraction, right_fraction)),
    )
}

fn compare_fractional_seconds(left: &str, right: &str) -> Ordering {
    for index in 0..left.len().max(right.len()) {
        let left_digit = left.as_bytes().get(index).copied().unwrap_or(b'0');
        let right_digit = right.as_bytes().get(index).copied().unwrap_or(b'0');
        if left_digit != right_digit {
            return left_digit.cmp(&right_digit);
        }
    }
    Ordering::Equal
}

fn timestamp_instant(value: &str) -> Option<(i64, &str)> {
    let bytes = value.as_bytes();
    if bytes.len() < 20 {
        return None;
    }
    let year = i64::from(parse_digits(bytes, 0, 4)?);
    let month = i64::from(parse_digits(bytes, 5, 2)?);
    let day = i64::from(parse_digits(bytes, 8, 2)?);
    let hour = i64::from(parse_digits(bytes, 11, 2)?);
    let minute = i64::from(parse_digits(bytes, 14, 2)?);
    let second = i64::from(parse_digits(bytes, 17, 2)?);

    let mut position = 19;
    let fraction = if position < bytes.len() && bytes[position] == b'.' {
        position += 1;
        let start = position;
        while position < bytes.len() && bytes[position].is_ascii_digit() {
            position += 1;
        }
        &value[start..position]
    } else {
        ""
    };
    let rest = &value[position..];
    let offset_seconds = if rest == "Z" {
        0
    } else {
        let offset = rest.as_bytes();
        if offset.len() != 6 || !matches!(offset[0], b'+' | b'-') || offset[3] != b':' {
            return None;
        }
        let offset_hour = i64::from(parse_digits(offset, 1, 2)?);
        let offset_minute = i64::from(parse_digits(offset, 4, 2)?);
        let magnitude = offset_hour * 3600 + offset_minute * 60;
        if offset[0] == b'+' {
            magnitude
        } else {
            -magnitude
        }
    };

    let local_seconds =
        days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
    Some((local_seconds - offset_seconds, fraction))
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = (month + 9) % 12;
    let day_of_year = (153 * month_prime + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn parse_digits(bytes: &[u8], start: usize, len: usize) -> Option<u32> {
    let slice = bytes.get(start..start + len)?;
    if !slice.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(
        slice
            .iter()
            .fold(0u32, |value, byte| value * 10 + u32::from(byte - b'0')),
    )
}

fn is_leap_year(year: u32) -> bool {
    (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn is_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let Some(year) = parse_digits(bytes, 0, 4) else {
        return false;
    };
    let Some(month) = parse_digits(bytes, 5, 2) else {
        return false;
    };
    let Some(day) = parse_digits(bytes, 8, 2) else {
        return false;
    };
    (1..=12).contains(&month) && day >= 1 && day <= days_in_month(year, month)
}

fn is_clock_time(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 8 || bytes[2] != b':' || bytes[5] != b':' {
        return false;
    }
    let Some(hour) = parse_digits(bytes, 0, 2) else {
        return false;
    };
    let Some(minute) = parse_digits(bytes, 3, 2) else {
        return false;
    };
    let Some(second) = parse_digits(bytes, 6, 2) else {
        return false;
    };
    // Contract v1 declares no leap-second semantics; accept 00..=59 only.
    hour <= 23 && minute <= 59 && second <= 59
}

fn is_timestamp(value: &str) -> bool {
    if !value.is_ascii() {
        return false;
    }
    let bytes = value.as_bytes();
    if bytes.len() < 20 {
        return false;
    }
    if !is_date(&value[..10]) || bytes[10] != b'T' || !is_clock_time(&value[11..19]) {
        return false;
    }
    let mut position = 19;
    if position < bytes.len() && bytes[position] == b'.' {
        position += 1;
        let start = position;
        while position < bytes.len() && bytes[position].is_ascii_digit() {
            position += 1;
        }
        if position == start {
            return false;
        }
    }
    let rest = &value[position..];
    if rest == "Z" {
        return true;
    }
    let offset = rest.as_bytes();
    if offset.len() != 6 || !matches!(offset[0], b'+' | b'-') || offset[3] != b':' {
        return false;
    }
    let Some(offset_hour) = parse_digits(offset, 1, 2) else {
        return false;
    };
    let Some(offset_minute) = parse_digits(offset, 4, 2) else {
        return false;
    };
    // RFC 3339 numeric offsets are two-digit hours and minutes; reject values
    // outside 00..=23 and 00..=59 such as +24:00, +99:99, -25:00 and +12:60.
    offset_hour <= 23 && offset_minute <= 59
}

fn is_utc_timestamp(value: &str) -> bool {
    is_timestamp(value) && value.ends_with('Z')
}

fn validate_sources(sources: &[Source]) -> std::result::Result<(), String> {
    let mut seen_entries = std::collections::BTreeSet::new();
    let mut previous_path: Option<&str> = None;
    for (index, source) in sources.iter().enumerate() {
        let ctx = format!("[{index}]");
        if !is_valid_source_path(&source.path) {
            return Err(format!(
                "{ctx}.path must be a non-empty normalized relative POSIX path: {:?}",
                source.path
            ));
        }
        if !is_sha256_hex(&source.sha256) {
            return Err(format!(
                "{ctx}.sha256 must be 64 lowercase hex digits: {:?}",
                source.sha256
            ));
        }
        if !seen_entries.insert((source.path.as_str(), source.sha256.as_str())) {
            return Err(format!("{ctx} duplicates an earlier source entry"));
        }
        if let Some(previous) = previous_path
            && source.path.as_bytes() <= previous.as_bytes()
        {
            return Err(format!(
                "{ctx}.path is not strictly ascending in byte order: {:?}",
                source.path
            ));
        }
        previous_path = Some(source.path.as_str());
    }
    Ok(())
}

fn is_valid_source_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.contains('\0') || path.contains('\\') {
        return false;
    }
    path.split('/')
        .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn validate_ref_shape(kind: EntityKind, refs: &[SnapshotRef]) -> std::result::Result<(), String> {
    let wrong = |index: usize, expected: &str| format!("refs[{index}] must be {expected}");
    match kind {
        EntityKind::Project | EntityKind::CalendarEvent => {
            if !refs.is_empty() {
                return Err(format!("{} records must have no refs", kind.as_str()));
            }
        }
        EntityKind::Task => {
            if refs.is_empty() || refs.len() > 2 {
                return Err("task refs must contain project and optional template".to_owned());
            }
            if refs[0].rel != RefRel::Project || refs[0].target_kind != EntityKind::Project {
                return Err(wrong(0, "project -> mcbtodo.project/v1"));
            }
            if let Some(second) = refs.get(1)
                && (second.rel != RefRel::Template || second.target_kind != EntityKind::Task)
            {
                return Err(wrong(1, "template -> mcbtodo.task/v1"));
            }
        }
        EntityKind::WorkUnit => {
            if refs.len() < 2 {
                return Err("work-unit refs need project and parent_task".to_owned());
            }
            if refs[0].rel != RefRel::Project || refs[0].target_kind != EntityKind::Project {
                return Err(wrong(0, "project -> mcbtodo.project/v1"));
            }
            if refs[1].rel != RefRel::ParentTask || refs[1].target_kind != EntityKind::Task {
                return Err(wrong(1, "parent_task -> mcbtodo.task/v1"));
            }
            for (index, reference) in refs.iter().enumerate().skip(2) {
                if reference.rel != RefRel::DependsOn
                    || reference.target_kind != EntityKind::WorkUnit
                {
                    return Err(wrong(index, "depends_on -> mcbtodo.work-unit/v1"));
                }
            }
        }
        EntityKind::Reminder => {
            if refs.len() > 1 {
                return Err("reminder refs allow at most one target".to_owned());
            }
            if let Some(reference) = refs.first()
                && (reference.rel != RefRel::Target
                    || !matches!(
                        reference.target_kind,
                        EntityKind::Task | EntityKind::WorkUnit
                    ))
            {
                return Err(wrong(
                    0,
                    "target -> mcbtodo.task/v1 or mcbtodo.work-unit/v1",
                ));
            }
        }
        EntityKind::InboxEntry => {
            if refs.len() > 1 {
                return Err("inbox-entry refs allow at most one project".to_owned());
            }
            if let Some(reference) = refs.first()
                && (reference.rel != RefRel::Project
                    || reference.target_kind != EntityKind::Project)
            {
                return Err(wrong(0, "project -> mcbtodo.project/v1"));
            }
        }
    }
    Ok(())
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

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn is_prefixed_sha256(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(is_sha256_hex)
}
