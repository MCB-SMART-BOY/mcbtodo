//! Deterministic canonical encoding and strict bounded decoding for Workflow v2 values.

use std::{collections::BTreeMap, fmt, io, str::FromStr};

use chrono::{DateTime, Datelike, NaiveDate, SecondsFormat, Utc};
use serde::{
    Serialize,
    de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor},
    ser::{SerializeMap, SerializeSeq},
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::v2::types::{
    ArtifactRef, DurationValue, EntityKind, EntityRef, MAX_YEAR, MIN_YEAR, RecordValue, SchemaId,
    SchemaRegistry, Type, TypeError, Value, ValueBudget, validate_value,
};

pub const V2_CODEC_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CodecError {
    #[error("encoded payload size {len} exceeds byte budget {limit}")]
    ByteBudgetExceeded { len: usize, limit: usize },
    #[error("canonical payload is not valid UTF-8: {0}")]
    InvalidUtf8(String),
    #[error("canonical payload syntax error: {0}")]
    Syntax(String),
    #[error("invalid canonical encoding: {0}")]
    InvalidEncoding(String),
    #[error(transparent)]
    Type(#[from] TypeError),
}

/// Encodes a typed v2 value into deterministic canonical UTF-8 JSON bytes after
/// full schema, type, and budget validation.
pub fn encode_canonical(
    value: &Value,
    expected_type: &Type,
    registry: &SchemaRegistry,
    budget: &ValueBudget,
) -> Result<Vec<u8>, CodecError> {
    validate_value(value, expected_type, registry, budget)?;
    let mut writer = CappedWriter {
        buf: Vec::new(),
        limit: budget.max_encoded_bytes,
    };
    let canonical = CanonicalValue(value);
    serde_json::to_writer(&mut writer, &canonical).map_err(|err| {
        if writer.buf.len() >= budget.max_encoded_bytes || err.to_string().contains("byte budget") {
            CodecError::ByteBudgetExceeded {
                len: budget.max_encoded_bytes + 1,
                limit: budget.max_encoded_bytes,
            }
        } else {
            CodecError::InvalidEncoding(err.to_string())
        }
    })?;
    Ok(writer.buf)
}

/// Lowercase SHA-256 hex digest of the canonical encoded bytes.
pub fn canonical_digest(
    value: &Value,
    expected_type: &Type,
    registry: &SchemaRegistry,
    budget: &ValueBudget,
) -> Result<String, CodecError> {
    let bytes = encode_canonical(value, expected_type, registry, budget)?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}

/// Strictly decodes canonical UTF-8 bytes into a validated v2 value.
///
/// Rejects invalid UTF-8, oversized payloads, duplicate keys, unknown fields,
/// numeric overflow/floats, depth/collection/string bounds, and schema/type mismatches.
pub fn decode_canonical(
    bytes: &[u8],
    expected_type: &Type,
    registry: &SchemaRegistry,
    budget: &ValueBudget,
) -> Result<Value, CodecError> {
    if bytes.len() > budget.max_encoded_bytes {
        return Err(CodecError::ByteBudgetExceeded {
            len: bytes.len(),
            limit: budget.max_encoded_bytes,
        });
    }
    let text =
        std::str::from_utf8(bytes).map_err(|err| CodecError::InvalidUtf8(err.to_string()))?;
    let mut de = serde_json::Deserializer::from_str(text);
    // Allow small structural headroom for wrapper objects (`{"kind":"record","fields":{...}}`)
    // while strictly bounding recursion before value validation.
    let mut state = ParseState {
        max_json_depth: budget.max_depth.saturating_mul(2).saturating_add(4),
        max_json_nodes: budget.max_nodes.saturating_mul(8).saturating_add(64),
        max_string_bytes: budget.max_string_bytes,
        max_array_len: budget.max_list_len,
        nodes: 0,
    };
    let raw = StrictJsonSeed {
        state: &mut state,
        depth: 1,
    }
    .deserialize(&mut de)
    .map_err(|err| CodecError::Syntax(err.to_string()))?;
    de.end()
        .map_err(|err| CodecError::Syntax(err.to_string()))?;
    let value = decode_value(raw, budget)?;
    validate_value(&value, expected_type, registry, budget)?;
    Ok(value)
}

struct CappedWriter {
    buf: Vec<u8>,
    limit: usize,
}

impl io::Write for CappedWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > self.limit.saturating_sub(self.buf.len()) {
            return Err(io::Error::other("byte budget exceeded"));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct CanonicalValue<'a>(&'a Value);

impl Serialize for CanonicalValue<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Value::Bool(v) => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("kind", "bool")?;
                map.serialize_entry("value", v)?;
                map.end()
            }
            Value::I64(v) => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("kind", "i64")?;
                map.serialize_entry("value", v)?;
                map.end()
            }
            Value::String(v) => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("kind", "string")?;
                map.serialize_entry("value", v)?;
                map.end()
            }
            Value::Uuid(v) => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("kind", "uuid")?;
                map.serialize_entry("value", &v.hyphenated().to_string())?;
                map.end()
            }
            Value::Date(v) => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("kind", "date")?;
                map.serialize_entry("value", &v.format("%Y-%m-%d").to_string())?;
                map.end()
            }
            Value::Instant(v) => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("kind", "instant")?;
                map.serialize_entry("value", &v.to_rfc3339_opts(SecondsFormat::AutoSi, true))?;
                map.end()
            }
            Value::Duration(v) => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("kind", "duration")?;
                map.serialize_entry("milliseconds", &v.as_millis())?;
                map.end()
            }
            Value::Option(None) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("kind", "none")?;
                map.end()
            }
            Value::Option(Some(inner)) => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("kind", "some")?;
                map.serialize_entry("value", &CanonicalValue(inner))?;
                map.end()
            }
            Value::List(items) => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("kind", "list")?;
                map.serialize_entry("items", &CanonicalList(items))?;
                map.end()
            }
            Value::Record(record) => {
                let mut map = serializer.serialize_map(Some(4))?;
                map.serialize_entry("kind", "record")?;
                map.serialize_entry("schema", &record.schema.name)?;
                map.serialize_entry("version", &record.schema.version)?;
                map.serialize_entry("fields", &CanonicalFields(&record.fields))?;
                map.end()
            }
            Value::EntityRef(eref) => {
                let mut map = serializer.serialize_map(Some(4))?;
                map.serialize_entry("kind", "entity_ref")?;
                map.serialize_entry("entity_kind", eref.kind.as_str())?;
                map.serialize_entry("id", &eref.id.hyphenated().to_string())?;
                map.serialize_entry("revision", &eref.revision)?;
                map.end()
            }
            Value::ArtifactRef(aref) => {
                let mut map = serializer.serialize_map(Some(4))?;
                map.serialize_entry("kind", "artifact_ref")?;
                map.serialize_entry("digest", &aref.digest)?;
                map.serialize_entry("media_type", &aref.media_type)?;
                map.serialize_entry("size_bytes", &aref.size_bytes)?;
                map.end()
            }
        }
    }
}

struct CanonicalList<'a>(&'a [Value]);

impl Serialize for CanonicalList<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for item in self.0 {
            seq.serialize_element(&CanonicalValue(item))?;
        }
        seq.end()
    }
}

struct CanonicalFields<'a>(&'a BTreeMap<String, Value>);

impl Serialize for CanonicalFields<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        // BTreeMap guarantees strictly ascending UTF-8 key order.
        for (key, value) in self.0 {
            map.serialize_entry(key, &CanonicalValue(value))?;
        }
        map.end()
    }
}

enum StrictJson {
    Null,
    Bool(bool),
    I64(i64),
    U64(u64),
    String(String),
    Array(Vec<StrictJson>),
    Object(BTreeMap<String, StrictJson>),
}

struct ParseState {
    max_json_depth: usize,
    max_json_nodes: usize,
    max_string_bytes: usize,
    max_array_len: usize,
    nodes: usize,
}

impl ParseState {
    fn bump_node<E: de::Error>(&mut self) -> Result<(), E> {
        self.nodes += 1;
        if self.nodes > self.max_json_nodes {
            return Err(E::custom("payload exceeds maximum node budget"));
        }
        Ok(())
    }
}

struct StrictJsonSeed<'a> {
    state: &'a mut ParseState,
    depth: usize,
}

impl<'de> DeserializeSeed<'de> for StrictJsonSeed<'_> {
    type Value = StrictJson;

    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        if self.depth > self.state.max_json_depth {
            return Err(de::Error::custom("payload exceeds maximum nesting depth"));
        }
        self.state.bump_node()?;
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for StrictJsonSeed<'_> {
    type Value = StrictJson;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a canonical v2 JSON value without floats or duplicate keys")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(StrictJson::Null)
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
        Ok(StrictJson::Bool(v))
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
        Ok(StrictJson::I64(v))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
        Ok(StrictJson::U64(v))
    }

    fn visit_f64<E: de::Error>(self, _v: f64) -> Result<Self::Value, E> {
        Err(E::custom(
            "floating-point numbers are not permitted in canonical v2 values",
        ))
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
        if v.len() > self.state.max_string_bytes {
            return Err(E::custom(format!(
                "string byte length {} exceeds limit {}",
                v.len(),
                self.state.max_string_bytes
            )));
        }
        Ok(StrictJson::String(v.to_owned()))
    }

    fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
        if v.len() > self.state.max_string_bytes {
            return Err(E::custom(format!(
                "string byte length {} exceeds limit {}",
                v.len(),
                self.state.max_string_bytes
            )));
        }
        Ok(StrictJson::String(v))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(StrictJsonSeed {
            state: self.state,
            depth: self.depth + 1,
        })? {
            if items.len() >= self.state.max_array_len {
                return Err(de::Error::custom(format!(
                    "list length exceeds limit {}",
                    self.state.max_array_len
                )));
            }
            items.push(item);
        }
        Ok(StrictJson::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut entries = BTreeMap::new();
        while let Some(key) = map.next_key::<String>()? {
            if entries.contains_key(&key) {
                return Err(de::Error::custom(format!("duplicate key `{key}`")));
            }
            let value = map.next_value_seed(StrictJsonSeed {
                state: self.state,
                depth: self.depth + 1,
            })?;
            entries.insert(key, value);
        }
        Ok(StrictJson::Object(entries))
    }
}

fn decode_value(raw: StrictJson, budget: &ValueBudget) -> Result<Value, CodecError> {
    let mut obj = expect_object(raw, "tagged value")?;
    let kind = take_string(&mut obj, "kind")?;
    let value = match kind.as_str() {
        "bool" => {
            let v = take_bool(&mut obj, "value")?;
            ensure_no_extra_keys(&obj, "bool")?;
            Value::Bool(v)
        }
        "i64" => {
            let v = take_i64(&mut obj, "value")?;
            ensure_no_extra_keys(&obj, "i64")?;
            Value::I64(v)
        }
        "string" => {
            let v = take_string(&mut obj, "value")?;
            ensure_no_extra_keys(&obj, "string")?;
            Value::String(v)
        }
        "uuid" => {
            let raw_uuid = take_string(&mut obj, "value")?;
            ensure_no_extra_keys(&obj, "uuid")?;
            let uuid = parse_canonical_uuid(&raw_uuid)?;
            Value::Uuid(uuid)
        }
        "date" => {
            let raw_date = take_string(&mut obj, "value")?;
            ensure_no_extra_keys(&obj, "date")?;
            let date = parse_canonical_date(&raw_date)?;
            Value::Date(date)
        }
        "instant" => {
            let raw_instant = take_string(&mut obj, "value")?;
            ensure_no_extra_keys(&obj, "instant")?;
            let instant = parse_canonical_instant(&raw_instant)?;
            Value::Instant(instant)
        }
        "duration" => {
            let ms = take_i64(&mut obj, "milliseconds")?;
            ensure_no_extra_keys(&obj, "duration")?;
            let duration = DurationValue::from_millis(ms)?;
            Value::Duration(duration)
        }
        "none" => {
            ensure_no_extra_keys(&obj, "none")?;
            Value::Option(None)
        }
        "some" => {
            let inner = take_key(&mut obj, "value", "some")?;
            ensure_no_extra_keys(&obj, "some")?;
            Value::Option(Some(Box::new(decode_value(inner, budget)?)))
        }
        "list" => {
            let raw_items = take_array(&mut obj, "items")?;
            ensure_no_extra_keys(&obj, "list")?;
            if raw_items.len() > budget.max_list_len {
                return Err(TypeError::ListLengthExceeded {
                    path: "<list>".to_owned(),
                    len: raw_items.len(),
                    limit: budget.max_list_len,
                }
                .into());
            }
            let mut items = Vec::with_capacity(raw_items.len());
            for item in raw_items {
                items.push(decode_value(item, budget)?);
            }
            Value::List(items)
        }
        "record" => {
            let schema_name = take_string(&mut obj, "schema")?;
            let version = take_u32(&mut obj, "version")?;
            let raw_fields = take_object(&mut obj, "fields")?;
            ensure_no_extra_keys(&obj, "record")?;
            if raw_fields.len() > budget.max_record_fields {
                return Err(TypeError::RecordFieldLimitExceeded {
                    path: format!("{schema_name}@{version}"),
                    len: raw_fields.len(),
                    limit: budget.max_record_fields,
                }
                .into());
            }
            let mut fields = BTreeMap::new();
            for (k, v) in raw_fields {
                fields.insert(k, decode_value(v, budget)?);
            }
            Value::Record(RecordValue {
                schema: SchemaId::new(schema_name, version),
                fields,
            })
        }
        "entity_ref" => {
            let raw_kind = take_string(&mut obj, "entity_kind")?;
            let raw_id = take_string(&mut obj, "id")?;
            let raw_rev = take_key(&mut obj, "revision", "entity_ref")?;
            ensure_no_extra_keys(&obj, "entity_ref")?;
            let entity_kind = parse_entity_kind(&raw_kind)?;
            let id = parse_canonical_uuid(&raw_id)?;
            let revision = match raw_rev {
                StrictJson::Null => None,
                StrictJson::String(rev) => Some(rev),
                _ => {
                    return Err(CodecError::InvalidEncoding(
                        "entity_ref `revision` must be string or null".to_owned(),
                    ));
                }
            };
            Value::EntityRef(EntityRef {
                kind: entity_kind,
                id,
                revision,
            })
        }
        "artifact_ref" => {
            let digest = take_string(&mut obj, "digest")?;
            let media_type = take_string(&mut obj, "media_type")?;
            let size_bytes = take_u64(&mut obj, "size_bytes")?;
            ensure_no_extra_keys(&obj, "artifact_ref")?;
            Value::ArtifactRef(ArtifactRef {
                digest,
                media_type,
                size_bytes,
            })
        }
        other => {
            return Err(CodecError::InvalidEncoding(format!(
                "unknown v2 value tag `{other}`"
            )));
        }
    };
    Ok(value)
}

fn expect_object(raw: StrictJson, ctx: &str) -> Result<BTreeMap<String, StrictJson>, CodecError> {
    match raw {
        StrictJson::Object(map) => Ok(map),
        _ => Err(CodecError::InvalidEncoding(format!(
            "expected JSON object for {ctx}"
        ))),
    }
}

fn take_key(
    obj: &mut BTreeMap<String, StrictJson>,
    key: &str,
    ctx: &str,
) -> Result<StrictJson, CodecError> {
    obj.remove(key).ok_or_else(|| {
        CodecError::InvalidEncoding(format!("missing required key `{key}` in `{ctx}`"))
    })
}

fn take_string(obj: &mut BTreeMap<String, StrictJson>, key: &str) -> Result<String, CodecError> {
    match take_key(obj, key, key)? {
        StrictJson::String(s) => Ok(s),
        _ => Err(CodecError::InvalidEncoding(format!(
            "expected string for `{key}`"
        ))),
    }
}

fn take_bool(obj: &mut BTreeMap<String, StrictJson>, key: &str) -> Result<bool, CodecError> {
    match take_key(obj, key, key)? {
        StrictJson::Bool(b) => Ok(b),
        _ => Err(CodecError::InvalidEncoding(format!(
            "expected boolean for `{key}`"
        ))),
    }
}

fn take_i64(obj: &mut BTreeMap<String, StrictJson>, key: &str) -> Result<i64, CodecError> {
    match take_key(obj, key, key)? {
        StrictJson::I64(n) => Ok(n),
        StrictJson::U64(n) => i64::try_from(n).map_err(|_| {
            CodecError::InvalidEncoding(format!("integer overflow for i64 `{key}`: {n}"))
        }),
        _ => Err(CodecError::InvalidEncoding(format!(
            "expected i64 integer for `{key}`"
        ))),
    }
}

fn take_u32(obj: &mut BTreeMap<String, StrictJson>, key: &str) -> Result<u32, CodecError> {
    match take_key(obj, key, key)? {
        StrictJson::U64(n) => u32::try_from(n).map_err(|_| {
            CodecError::InvalidEncoding(format!("integer overflow for u32 `{key}`: {n}"))
        }),
        StrictJson::I64(n) => u32::try_from(n)
            .map_err(|_| CodecError::InvalidEncoding(format!("invalid u32 `{key}`: {n}"))),
        _ => Err(CodecError::InvalidEncoding(format!(
            "expected u32 integer for `{key}`"
        ))),
    }
}

fn take_u64(obj: &mut BTreeMap<String, StrictJson>, key: &str) -> Result<u64, CodecError> {
    match take_key(obj, key, key)? {
        StrictJson::U64(n) => Ok(n),
        StrictJson::I64(n) => u64::try_from(n)
            .map_err(|_| CodecError::InvalidEncoding(format!("negative u64 `{key}`: {n}"))),
        _ => Err(CodecError::InvalidEncoding(format!(
            "expected u64 integer for `{key}`"
        ))),
    }
}

fn take_array(
    obj: &mut BTreeMap<String, StrictJson>,
    key: &str,
) -> Result<Vec<StrictJson>, CodecError> {
    match take_key(obj, key, key)? {
        StrictJson::Array(items) => Ok(items),
        _ => Err(CodecError::InvalidEncoding(format!(
            "expected array for `{key}`"
        ))),
    }
}

fn take_object(
    obj: &mut BTreeMap<String, StrictJson>,
    key: &str,
) -> Result<BTreeMap<String, StrictJson>, CodecError> {
    match take_key(obj, key, key)? {
        StrictJson::Object(map) => Ok(map),
        _ => Err(CodecError::InvalidEncoding(format!(
            "expected object for `{key}`"
        ))),
    }
}

fn ensure_no_extra_keys(obj: &BTreeMap<String, StrictJson>, kind: &str) -> Result<(), CodecError> {
    if let Some(extra) = obj.keys().next() {
        return Err(CodecError::InvalidEncoding(format!(
            "unknown field `{extra}` in canonical `{kind}`"
        )));
    }
    Ok(())
}

fn parse_canonical_uuid(raw: &str) -> Result<Uuid, CodecError> {
    let parsed = Uuid::from_str(raw)
        .map_err(|_| CodecError::InvalidEncoding(format!("invalid UUID `{raw}`")))?;
    if parsed.hyphenated().to_string() != raw {
        return Err(CodecError::InvalidEncoding(format!(
            "UUID `{raw}` must use canonical lowercase hyphenated form"
        )));
    }
    Ok(parsed)
}

fn parse_canonical_date(raw: &str) -> Result<NaiveDate, CodecError> {
    if raw.len() != 10
        || raw.as_bytes().iter().enumerate().any(|(i, b)| {
            if matches!(i, 4 | 7) {
                *b != b'-'
            } else {
                !b.is_ascii_digit()
            }
        })
    {
        return Err(CodecError::InvalidEncoding(format!(
            "date `{raw}` must use canonical YYYY-MM-DD format"
        )));
    }
    let parsed = NaiveDate::parse_from_str(raw, "%Y-%m-%d")
        .map_err(|_| CodecError::InvalidEncoding(format!("invalid calendar date `{raw}`")))?;
    if !(MIN_YEAR..=MAX_YEAR).contains(&parsed.year()) {
        return Err(CodecError::InvalidEncoding(format!(
            "date year outside {MIN_YEAR}..={MAX_YEAR}: `{raw}`"
        )));
    }
    Ok(parsed)
}

fn parse_canonical_instant(raw: &str) -> Result<DateTime<Utc>, CodecError> {
    if !raw.ends_with('Z') {
        return Err(CodecError::InvalidEncoding(format!(
            "instant `{raw}` must use UTC RFC 3339 ending with `Z`"
        )));
    }
    let parsed = DateTime::parse_from_rfc3339(raw)
        .map_err(|_| CodecError::InvalidEncoding(format!("invalid RFC 3339 instant `{raw}`")))?
        .to_utc();
    if !(MIN_YEAR..=MAX_YEAR).contains(&parsed.year()) {
        return Err(CodecError::InvalidEncoding(format!(
            "instant year outside {MIN_YEAR}..={MAX_YEAR}: `{raw}`"
        )));
    }
    Ok(parsed)
}

fn parse_entity_kind(raw: &str) -> Result<EntityKind, CodecError> {
    match raw {
        "project" => Ok(EntityKind::Project),
        "task" => Ok(EntityKind::Task),
        "work_unit" => Ok(EntityKind::WorkUnit),
        "work_item" => Ok(EntityKind::WorkItem),
        "inbox_entry" => Ok(EntityKind::InboxEntry),
        "calendar_event" => Ok(EntityKind::CalendarEvent),
        "reminder" => Ok(EntityKind::Reminder),
        _ => Err(CodecError::InvalidEncoding(format!(
            "unknown entity_kind `{raw}`"
        ))),
    }
}
