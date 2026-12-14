//! Minimal read-only reader for mcbtodo projection v1 snapshot directories.
//!
//! The prototype validates manifest contract/version, record structure,
//! canonical UUIDs, global ID uniqueness, reference endpoints/kinds, temporal
//! date/clock/offset ranges in manifest and record attributes, and the
//! snapshot digest. Other domain-level attribute validation remains the
//! exporter's responsibility.

use std::{collections::BTreeMap, fs, path::Path};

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
    if !is_utc_timestamp(&manifest.observed_at) {
        return Err(AdapterError::contract(
            codes::INVALID_MANIFEST,
            format!(
                "manifest.observed_at must be an RFC 3339 UTC timestamp: {:?}",
                manifest.observed_at
            ),
        ));
    }
    validate_sources(&manifest.sources).map_err(|message| {
        AdapterError::contract(
            codes::INVALID_MANIFEST,
            format!("manifest.sources {message}"),
        )
    })?;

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
        validate_record_temporal_fields(kind, &raw.attributes).map_err(|message| {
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

fn validate_record_temporal_fields(
    kind: EntityKind,
    attributes: &Value,
) -> std::result::Result<(), String> {
    let map = attributes
        .as_object()
        .ok_or_else(|| "attributes must be an object".to_owned())?;
    let ctx = kind.as_str();
    match kind {
        EntityKind::Project | EntityKind::Task => {
            validate_optional_span_attr(map, "active_period", ctx)?;
            validate_optional_deadline_attr(map, "deadline", ctx)?;
        }
        EntityKind::WorkUnit => {
            validate_optional_deadline_attr(map, "deadline", ctx)?;
            validate_time_blocks(map, ctx)?;
        }
        EntityKind::CalendarEvent => {
            let when = map
                .get("when")
                .ok_or_else(|| format!("{ctx}.when missing"))?;
            validate_span(when, &format!("{ctx}.when"))?;
        }
        EntityKind::Reminder => validate_schedule(map, ctx)?,
        EntityKind::InboxEntry => {
            let captured_at = attr_str(map, "captured_at", ctx)?;
            if !is_timestamp(captured_at) {
                return Err(format!(
                    "{ctx}.captured_at must be an RFC 3339 timestamp: {captured_at:?}"
                ));
            }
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
            let start = attr_str(map, "start", ctx)?;
            let through = attr_str(map, "through", ctx)?;
            if !is_date(start) || !is_date(through) {
                return Err(format!(
                    "{ctx}: date_span start/through must be valid YYYY-MM-DD dates"
                ));
            }
        }
        "date_time_span" => {
            let start = attr_str(map, "start", ctx)?;
            let end = attr_str(map, "end", ctx)?;
            let timezone = attr_str(map, "timezone", ctx)?;
            if !is_timestamp(start) || !is_timestamp(end) {
                return Err(format!(
                    "{ctx}: date_time_span start/end must be RFC 3339 timestamps"
                ));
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
            let value = attr_str(map, "value", ctx)?;
            if !is_date(value) {
                return Err(format!("{ctx}.value must be a valid YYYY-MM-DD date"));
            }
        }
        "date_time" => {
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
        let when_ctx = format!("{block_ctx}.when");
        let when = map
            .get("when")
            .ok_or_else(|| format!("{when_ctx} missing"))?;
        let when_map = require_object(when, &when_ctx)?;
        let start = attr_str(when_map, "start", &when_ctx)?;
        let end = attr_str(when_map, "end", &when_ctx)?;
        let timezone = attr_str(when_map, "timezone", &when_ctx)?;
        if !is_timestamp(start) || !is_timestamp(end) {
            return Err(format!("{when_ctx} start/end must be RFC 3339 timestamps"));
        }
        if timezone.is_empty() {
            return Err(format!("{when_ctx}.timezone must be non-empty"));
        }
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
            let at_ctx = format!("{schedule_ctx}.at");
            let at = map.get("at").ok_or_else(|| format!("{at_ctx} missing"))?;
            let at_map = require_object(at, &at_ctx)?;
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
            let rule_ctx = format!("{schedule_ctx}.rule");
            let rule = map
                .get("rule")
                .ok_or_else(|| format!("{rule_ctx} missing"))?;
            let rule_map = require_object(rule, &rule_ctx)?;
            let start = attr_str(rule_map, "start", &rule_ctx)?;
            if !is_date(start) {
                return Err(format!("{rule_ctx}.start must be a valid YYYY-MM-DD date"));
            }
            match rule_map.get("through") {
                Some(Value::Null) => {}
                Some(Value::String(through)) if is_date(through) => {}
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
        }
        other => return Err(format!("{schedule_ctx}: invalid schedule kind {other:?}")),
    }
    Ok(())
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
