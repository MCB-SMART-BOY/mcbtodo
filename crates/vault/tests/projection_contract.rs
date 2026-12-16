use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

fn contracts_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/contracts")
}

#[derive(Debug, Clone)]
enum Regex {
    Empty,
    Literal(char),
    Any,
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
    Seq(Vec<Regex>),
    Alt(Vec<Regex>),
    Repeat {
        node: Box<Regex>,
        min: usize,
        max: Option<usize>,
    },
}

struct RegexParser {
    chars: Vec<char>,
    pos: usize,
}

impl RegexParser {
    fn parse(pattern: &str) -> Result<Regex, String> {
        let mut parser = Self {
            chars: pattern.chars().collect(),
            pos: 0,
        };
        if parser.peek() == Some('^') {
            parser.pos += 1;
        }
        let regex = parser.parse_alt()?;
        if parser.peek() == Some('$') {
            parser.pos += 1;
        }
        if parser.pos != parser.chars.len() {
            return Err(format!("unexpected regex tail in {pattern:?}"));
        }
        Ok(regex)
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let value = self.peek()?;
        self.pos += 1;
        Some(value)
    }

    fn parse_alt(&mut self) -> Result<Regex, String> {
        let mut branches = vec![self.parse_seq()?];
        while self.peek() == Some('|') {
            self.pos += 1;
            branches.push(self.parse_seq()?);
        }
        Ok(if branches.len() == 1 {
            branches.pop().unwrap()
        } else {
            Regex::Alt(branches)
        })
    }

    fn parse_seq(&mut self) -> Result<Regex, String> {
        let mut items = Vec::new();
        while let Some(character) = self.peek() {
            if matches!(character, '|' | ')' | '$') {
                break;
            }
            let atom = self.parse_atom()?;
            let atom = self.parse_quantifier(atom)?;
            items.push(atom);
        }
        Ok(match items.len() {
            0 => Regex::Empty,
            1 => items.pop().unwrap(),
            _ => Regex::Seq(items),
        })
    }

    fn parse_atom(&mut self) -> Result<Regex, String> {
        let Some(character) = self.next() else {
            return Err("unexpected end of regex".to_owned());
        };
        match character {
            '(' => {
                let inner = self.parse_alt()?;
                if self.next() != Some(')') {
                    return Err("unclosed regex group".to_owned());
                }
                Ok(inner)
            }
            '[' => self.parse_class(),
            '.' => Ok(Regex::Any),
            '\\' => {
                let escaped = self
                    .next()
                    .ok_or_else(|| "dangling regex escape".to_owned())?;
                Ok(Regex::Literal(escaped))
            }
            other => Ok(Regex::Literal(other)),
        }
    }

    fn parse_class(&mut self) -> Result<Regex, String> {
        let mut negated = false;
        if self.peek() == Some('^') {
            negated = true;
            self.pos += 1;
        }
        let mut ranges = Vec::new();
        loop {
            let Some(character) = self.next() else {
                return Err("unclosed regex class".to_owned());
            };
            if character == ']' {
                break;
            }
            let start = if character == '\\' {
                self.next()
                    .ok_or_else(|| "dangling class escape".to_owned())?
            } else {
                character
            };
            if self.peek() == Some('-') && self.chars.get(self.pos + 1) != Some(&']') {
                self.pos += 1;
                let end = self
                    .next()
                    .ok_or_else(|| "missing class range end".to_owned())?;
                ranges.push((start, end));
            } else {
                ranges.push((start, start));
            }
        }
        Ok(Regex::Class { negated, ranges })
    }

    fn parse_quantifier(&mut self, atom: Regex) -> Result<Regex, String> {
        match self.peek() {
            Some('?') => {
                self.pos += 1;
                Ok(Regex::Repeat {
                    node: Box::new(atom),
                    min: 0,
                    max: Some(1),
                })
            }
            Some('*') => {
                self.pos += 1;
                Ok(Regex::Repeat {
                    node: Box::new(atom),
                    min: 0,
                    max: None,
                })
            }
            Some('+') => {
                self.pos += 1;
                Ok(Regex::Repeat {
                    node: Box::new(atom),
                    min: 1,
                    max: None,
                })
            }
            Some('{') => {
                self.pos += 1;
                let min = self.parse_number()?;
                let max = if self.peek() == Some(',') {
                    self.pos += 1;
                    if self.peek() == Some('}') {
                        None
                    } else {
                        Some(self.parse_number()?)
                    }
                } else {
                    Some(min)
                };
                if self.next() != Some('}') {
                    return Err("unclosed regex repetition".to_owned());
                }
                Ok(Regex::Repeat {
                    node: Box::new(atom),
                    min,
                    max,
                })
            }
            _ => Ok(atom),
        }
    }

    fn parse_number(&mut self) -> Result<usize, String> {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|character| character.is_ascii_digit())
        {
            self.pos += 1;
        }
        if start == self.pos {
            return Err("missing regex repetition count".to_owned());
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        text.parse()
            .map_err(|_| "invalid regex repetition count".to_owned())
    }
}

fn regex_matches(pattern: &str, input: &str) -> bool {
    let Ok(regex) = RegexParser::parse(pattern) else {
        return false;
    };
    let chars: Vec<char> = input.chars().collect();
    let ends = match_regex(&regex, &chars, 0);
    ends.contains(&chars.len())
}

fn match_regex(node: &Regex, chars: &[char], pos: usize) -> Vec<usize> {
    match node {
        Regex::Empty => vec![pos],
        Regex::Literal(expected) => {
            if chars.get(pos) == Some(expected) {
                vec![pos + 1]
            } else {
                Vec::new()
            }
        }
        Regex::Any => {
            if pos < chars.len() {
                vec![pos + 1]
            } else {
                Vec::new()
            }
        }
        Regex::Class { negated, ranges } => {
            let Some(&character) = chars.get(pos) else {
                return Vec::new();
            };
            let contained = ranges
                .iter()
                .any(|&(start, end)| start <= character && character <= end);
            if contained != *negated {
                vec![pos + 1]
            } else {
                Vec::new()
            }
        }
        Regex::Seq(items) => {
            let mut positions = vec![pos];
            for item in items {
                let mut next = Vec::new();
                for position in positions {
                    for end in match_regex(item, chars, position) {
                        if !next.contains(&end) {
                            next.push(end);
                        }
                    }
                }
                positions = next;
                if positions.is_empty() {
                    break;
                }
            }
            positions
        }
        Regex::Alt(branches) => {
            let mut ends = Vec::new();
            for branch in branches {
                for end in match_regex(branch, chars, pos) {
                    if !ends.contains(&end) {
                        ends.push(end);
                    }
                }
            }
            ends
        }
        Regex::Repeat { node, min, max } => {
            let mut ends = Vec::new();
            let limit = max.unwrap_or(chars.len() + 1);
            repeat_match(node, chars, pos, 0, *min, limit, &mut ends);
            ends
        }
    }
}

fn repeat_match(
    node: &Regex,
    chars: &[char],
    pos: usize,
    count: usize,
    min: usize,
    max: usize,
    ends: &mut Vec<usize>,
) {
    if count >= min && !ends.contains(&pos) {
        ends.push(pos);
    }
    if count >= max {
        return;
    }
    for next in match_regex(node, chars, pos) {
        if next == pos {
            continue;
        }
        repeat_match(node, chars, next, count + 1, min, max, ends);
    }
}

struct SchemaValidator<'a> {
    root: &'a Value,
}

impl SchemaValidator<'_> {
    fn validate(&self, value: &Value, schema: &Value, path: &str) -> Result<(), String> {
        if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
            let name = reference
                .strip_prefix("#/$defs/")
                .ok_or_else(|| format!("{path}: unsupported $ref {reference}"))?;
            let target = self
                .root
                .get("$defs")
                .and_then(|defs| defs.get(name))
                .ok_or_else(|| format!("{path}: missing $defs/{name}"))?;
            return self.validate(value, target, path);
        }

        if let Some(branches) = schema.get("oneOf").and_then(Value::as_array) {
            let mut matches = Vec::new();
            for (index, branch) in branches.iter().enumerate() {
                if self.validate(value, branch, path).is_ok() {
                    matches.push(index);
                }
            }
            if matches.len() != 1 {
                return Err(format!(
                    "{path}: expected exactly one oneOf branch, matched {matches:?}"
                ));
            }
            return Ok(());
        }

        if let Some(expected_type) = schema.get("type").and_then(Value::as_str) {
            let valid = match expected_type {
                "object" => value.is_object(),
                "array" => value.is_array(),
                "string" => value.is_string(),
                "integer" => value.is_i64() || value.is_u64(),
                "number" => value.is_number(),
                "boolean" => value.is_boolean(),
                "null" => value.is_null(),
                other => return Err(format!("{path}: unsupported type {other}")),
            };
            if !valid {
                return Err(format!("{path}: expected {expected_type}"));
            }
        }

        if let Some(expected) = schema.get("const")
            && value != expected
        {
            return Err(format!("{path}: expected const {expected}"));
        }
        if let Some(allowed) = schema.get("enum").and_then(Value::as_array)
            && !allowed.contains(value)
        {
            return Err(format!("{path}: value {value} not in enum"));
        }

        if let Some(text) = value.as_str() {
            if let Some(min_length) = schema.get("minLength").and_then(Value::as_u64)
                && (text.chars().count() as u64) < min_length
            {
                return Err(format!("{path}: shorter than minLength {min_length}"));
            }
            if let Some(pattern) = schema.get("pattern").and_then(Value::as_str)
                && !regex_matches(pattern, text)
            {
                return Err(format!("{path}: {text:?} does not match {pattern:?}"));
            }
        }

        if let Some(number) = value.as_i64()
            && let Some(minimum) = schema.get("minimum").and_then(Value::as_i64)
            && number < minimum
        {
            return Err(format!("{path}: {number} is below minimum {minimum}"));
        }

        if let Some(array) = value.as_array() {
            if let Some(min_items) = schema.get("minItems").and_then(Value::as_u64)
                && (array.len() as u64) < min_items
            {
                return Err(format!("{path}: fewer than minItems {min_items}"));
            }
            if let Some(max_items) = schema.get("maxItems").and_then(Value::as_u64)
                && (array.len() as u64) > max_items
            {
                return Err(format!("{path}: more than maxItems {max_items}"));
            }
            if schema.get("uniqueItems").and_then(Value::as_bool) == Some(true) {
                for (index, item) in array.iter().enumerate() {
                    if array[..index].iter().any(|other| other == item) {
                        return Err(format!("{path}[{index}]: duplicate array item"));
                    }
                }
            }
            if let Some(items_schema) = schema.get("items") {
                for (index, item) in array.iter().enumerate() {
                    self.validate(item, items_schema, &format!("{path}[{index}]"))?;
                }
            }
        }

        if let Some(object) = value.as_object() {
            if let Some(required) = schema.get("required").and_then(Value::as_array) {
                for field in required {
                    let field = field
                        .as_str()
                        .ok_or_else(|| format!("{path}: non-string required field"))?;
                    if !object.contains_key(field) {
                        return Err(format!("{path}: missing required field {field}"));
                    }
                }
            }
            let properties = schema.get("properties").and_then(Value::as_object);
            if let Some(properties) = properties {
                for (key, item) in object {
                    if let Some(field_schema) = properties.get(key) {
                        self.validate(item, field_schema, &format!("{path}.{key}"))?;
                    } else if schema.get("additionalProperties").and_then(Value::as_bool)
                        == Some(false)
                    {
                        return Err(format!("{path}: unknown field {key}"));
                    }
                }
            } else if schema.get("additionalProperties").and_then(Value::as_bool) == Some(false)
                && !object.is_empty()
            {
                return Err(format!("{path}: object does not allow properties"));
            }
        }

        Ok(())
    }
}

fn validate_schema(snapshot: &Path) -> Result<(), String> {
    let manifest_schema: Value = serde_json::from_slice(
        &fs::read(contracts_root().join("schema/manifest-v1.schema.json"))
            .map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let record_schema: Value = serde_json::from_slice(
        &fs::read(contracts_root().join("schema/record-v1.schema.json"))
            .map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let manifest: Value = serde_json::from_slice(
        &fs::read(snapshot.join("manifest.json")).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    SchemaValidator {
        root: &manifest_schema,
    }
    .validate(&manifest, &manifest_schema, "manifest")?;
    let records_text =
        fs::read_to_string(snapshot.join("records.ndjson")).map_err(|error| error.to_string())?;
    let validator = SchemaValidator {
        root: &record_schema,
    };
    for (index, line) in records_text.lines().enumerate() {
        let record: Value =
            serde_json::from_str(line).map_err(|error| format!("record {index}: {error}"))?;
        validator.validate(&record, &record_schema, &format!("record[{index}]"))?;
    }
    Ok(())
}

#[derive(Serialize)]
struct DigestManifest {
    contract: String,
    contract_version: u64,
    vault_id: String,
    observed_at: String,
    exporter: DigestExporter,
    sources: Vec<DigestSource>,
}

#[derive(Serialize)]
struct DigestExporter {
    name: String,
    version: String,
}

#[derive(Serialize)]
struct DigestSource {
    path: String,
    sha256: String,
}

const SUPPORTED_KINDS: [&str; 6] = [
    "mcbtodo.project/v1",
    "mcbtodo.task/v1",
    "mcbtodo.work-unit/v1",
    "mcbtodo.calendar-event/v1",
    "mcbtodo.reminder/v1",
    "mcbtodo.inbox-entry/v1",
];

fn semantic_validate(snapshot: &Path) -> Result<(), &'static str> {
    let manifest_bytes =
        fs::read(snapshot.join("manifest.json")).map_err(|_| "invalid_manifest")?;
    let manifest: Value =
        serde_json::from_slice(&manifest_bytes).map_err(|_| "invalid_manifest")?;
    let contract = manifest["contract"].as_str().ok_or("invalid_manifest")?;
    let contract_version = manifest["contract_version"]
        .as_u64()
        .ok_or("invalid_manifest")?;
    if contract != "mcbtodo.projection" || contract_version != 1 {
        return Err("unsupported_contract_version");
    }
    let vault_id = manifest["vault_id"]
        .as_str()
        .ok_or("invalid_manifest")?
        .to_owned();
    let observed_at = manifest["observed_at"]
        .as_str()
        .ok_or("invalid_manifest")?
        .to_owned();
    let snapshot_id = manifest["snapshot_id"].as_str().ok_or("invalid_manifest")?;
    let exporter = manifest["exporter"].as_object().ok_or("invalid_manifest")?;
    let exporter = DigestExporter {
        name: exporter
            .get("name")
            .and_then(Value::as_str)
            .ok_or("invalid_manifest")?
            .to_owned(),
        version: exporter
            .get("version")
            .and_then(Value::as_str)
            .ok_or("invalid_manifest")?
            .to_owned(),
    };
    let mut sources = Vec::new();
    for source in manifest["sources"].as_array().ok_or("invalid_manifest")? {
        sources.push(DigestSource {
            path: source["path"]
                .as_str()
                .ok_or("invalid_manifest")?
                .to_owned(),
            sha256: source["sha256"]
                .as_str()
                .ok_or("invalid_manifest")?
                .to_owned(),
        });
    }

    let records_bytes = fs::read(snapshot.join("records.ndjson")).map_err(|_| "invalid_record")?;
    let records_text = String::from_utf8(records_bytes.clone()).map_err(|_| "invalid_record")?;
    let mut records = Vec::new();
    for line in records_text.lines() {
        let record: Value = serde_json::from_str(line).map_err(|_| "invalid_record")?;
        let kind = record["kind"].as_str().ok_or("invalid_record")?;
        if !SUPPORTED_KINDS.contains(&kind) {
            return Err("unsupported_kind");
        }
        let id = record["id"].as_str().ok_or("invalid_record")?;
        let refs = record["refs"].as_array().ok_or("invalid_record")?;
        let mut targets = Vec::new();
        for reference in refs {
            targets.push((
                reference["rel"]
                    .as_str()
                    .ok_or("invalid_reference")?
                    .to_owned(),
                reference["target_kind"]
                    .as_str()
                    .ok_or("invalid_reference")?
                    .to_owned(),
                reference["target_id"]
                    .as_str()
                    .ok_or("invalid_reference")?
                    .to_owned(),
            ));
        }
        records.push((kind.to_owned(), id.to_owned(), targets));
    }

    let mut kinds_by_id = BTreeMap::new();
    for (kind, id, _) in &records {
        if kinds_by_id.insert(id.clone(), kind.clone()).is_some() {
            return Err("duplicate_external_id");
        }
    }
    for (_, _, targets) in &records {
        for (_, target_kind, target_id) in targets {
            match kinds_by_id.get(target_id) {
                None => return Err("dangling_ref"),
                Some(actual) if actual != target_kind => return Err("invalid_reference"),
                Some(_) => {}
            }
        }
    }

    let digest_view = DigestManifest {
        contract: contract.to_owned(),
        contract_version,
        vault_id,
        observed_at,
        exporter,
        sources,
    };
    let digest_bytes = serde_json::to_vec(&digest_view).map_err(|_| "invalid_manifest")?;
    let mut hasher = Sha256::new();
    hasher.update(&digest_bytes);
    hasher.update(b"\n");
    hasher.update(&records_bytes);
    let expected = format!("sha256:{}", hex::encode(hasher.finalize()));
    if snapshot_id != expected {
        return Err("snapshot_digest_mismatch");
    }
    Ok(())
}

#[test]
fn valid_example_and_vectors_pass_json_schema_and_contract_validation() {
    let root = contracts_root();
    let snapshots = [
        root.join("examples/complete-snapshot"),
        root.join("vectors/valid/complete-snapshot"),
        root.join("vectors/valid/empty-snapshot"),
    ];
    for snapshot in snapshots {
        validate_schema(&snapshot)
            .unwrap_or_else(|error| panic!("{} failed JSON Schema: {error}", snapshot.display()));
        semantic_validate(&snapshot)
            .unwrap_or_else(|code| panic!("{} failed contract: {code}", snapshot.display()));
    }
    assert_eq!(
        fs::read(root.join("examples/complete-snapshot/manifest.json")).unwrap(),
        fs::read(root.join("vectors/valid/complete-snapshot/manifest.json")).unwrap()
    );
    assert_eq!(
        fs::read(root.join("examples/complete-snapshot/records.ndjson")).unwrap(),
        fs::read(root.join("vectors/valid/complete-snapshot/records.ndjson")).unwrap()
    );
}

#[test]
fn invalid_vectors_fail_with_the_documented_diagnostics() {
    let root = contracts_root().join("vectors/invalid");
    let cases = [
        ("duplicate_uuid", "duplicate_external_id", true),
        ("dangling_ref", "dangling_ref", true),
        (
            "unsupported_contract_version",
            "unsupported_contract_version",
            false,
        ),
        ("snapshot_digest_mismatch", "snapshot_digest_mismatch", true),
        ("unknown_kind", "unsupported_kind", false),
    ];
    for (directory, expected, schema_passes) in cases {
        let snapshot = root.join(directory);
        let schema = validate_schema(&snapshot);
        assert_eq!(
            schema.is_ok(),
            schema_passes,
            "{directory} JSON Schema result: {schema:?}"
        );
        let error = semantic_validate(&snapshot).unwrap_err();
        assert_eq!(error, expected, "{directory}");
    }
}

#[test]
fn json_schema_rejects_unknown_envelope_fields_and_bad_uuid_formats() {
    let schema_root = contracts_root().join("schema");
    let manifest_schema: Value =
        serde_json::from_slice(&fs::read(schema_root.join("manifest-v1.schema.json")).unwrap())
            .unwrap();
    let record_schema: Value =
        serde_json::from_slice(&fs::read(schema_root.join("record-v1.schema.json")).unwrap())
            .unwrap();
    let manifest: Value = serde_json::from_slice(
        &fs::read(contracts_root().join("examples/complete-snapshot/manifest.json")).unwrap(),
    )
    .unwrap();

    let mut with_extra = manifest.clone();
    with_extra["unexpected"] = Value::Bool(true);
    assert!(
        SchemaValidator {
            root: &manifest_schema
        }
        .validate(&with_extra, &manifest_schema, "manifest")
        .is_err()
    );
    let mut with_uppercase = manifest;
    with_uppercase["vault_id"] = Value::String("11111111-1111-4111-8111-11111111111A".into());
    assert!(
        SchemaValidator {
            root: &manifest_schema
        }
        .validate(&with_uppercase, &manifest_schema, "manifest")
        .is_err()
    );

    let first_record: Value = serde_json::from_str(
        fs::read_to_string(contracts_root().join("examples/complete-snapshot/records.ndjson"))
            .unwrap()
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    let mut with_extra = first_record;
    with_extra["extra"] = Value::Bool(true);
    assert!(
        SchemaValidator {
            root: &record_schema
        }
        .validate(&with_extra, &record_schema, "record")
        .is_err()
    );
}
