use anyhow::{Context, Result, ensure};
use mcbtodo_domain::recurrence::Reminder;
use mcbtodo_domain::{
    CalendarEvent, EvidenceRef, InboxEntry, Project, Task, TimeBlock, WorkUnit, WorkUnitStatus,
    WorkflowRevisionHash, time::Deadline,
};
use serde::{Deserialize, Serialize};
use serde_saphyr::granit_parser::{Event, Parser, ScalarStyle, Span, StructureStyle};

#[derive(Debug, Deserialize)]
#[serde(tag = "schema")]
pub(crate) enum Metadata {
    #[serde(rename = "mcbtodo.project/v1")]
    Project(Project),
    #[serde(rename = "mcbtodo.task/v1")]
    Task(Task),
    #[serde(rename = "mcbtodo.work-unit/v1")]
    Unit(WorkUnit),
    #[serde(rename = "mcbtodo.calendar-event/v1")]
    Event(CalendarEvent),
    #[serde(rename = "mcbtodo.reminder/v1")]
    Reminder(Reminder),
    #[serde(rename = "mcbtodo.inbox-entry/v1")]
    Inbox(InboxEntry),
}

pub(super) fn split(source: &str) -> Result<(&str, &str, &str, &str)> {
    let mut lines = source.split_inclusive('\n');
    let opening = lines
        .next()
        .filter(|line| is_delimiter(line))
        .context("expected opening --- on line 1")?;
    let (header_end, closing_len) = lines
        .scan(opening.len(), |offset, line| {
            let start = *offset;
            *offset += line.len();
            Some((start, line))
        })
        .find(|(_, line)| is_delimiter(line))
        .map(|(offset, line)| (offset, line.len()))
        .context("missing closing --- for YAML front matter")?;
    Ok((
        opening,
        &source[opening.len()..header_end],
        &source[header_end..header_end + closing_len],
        &source[header_end + closing_len..],
    ))
}

pub(crate) fn parse(source: &str) -> Result<Parsed> {
    let (_, header, _, body) = split(source)?;
    let title = body
        .lines()
        .find(|line| !line.trim().is_empty())
        .and_then(|line| line.strip_prefix("# "))
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.chars().any(char::is_control))
        .context(
            "the Markdown body must begin with a non-empty # title without control characters",
        )?;
    let header = serde_saphyr::from_str(header).context("invalid YAML front matter")?;
    Ok((title.to_owned(), header))
}

pub(crate) type Parsed = (String, Metadata);
pub(crate) type Rendered = (String, Parsed);

pub(crate) fn render(
    schema: &'static str,
    data: &impl Serialize,
    title: &str,
    body: &str,
) -> Result<Rendered> {
    ensure!(
        !title.trim().is_empty() && !title.chars().any(char::is_control),
        "a title must be non-empty and contain no control characters"
    );
    #[derive(Serialize)]
    struct Header<'a, T> {
        schema: &'static str,
        #[serde(flatten)]
        data: &'a T,
    }
    let header =
        serde_saphyr::to_string(&Header { schema, data }).context("serializing front matter")?;
    let source = format!("---\n{header}---\n\n# {title}\n\n{body}");
    let parsed = parse(&source)?;
    Ok((source, parsed))
}

pub(crate) fn complete_unit(
    source: &str,
    unit: &WorkUnit,
    evidence: &[EvidenceRef],
) -> Result<Rendered> {
    let (opening, header, closing, body) = split(source)?;
    let newline = newline(opening);
    let mut header = if unit.status == WorkUnitStatus::Completed {
        header.to_owned()
    } else {
        set_scalar(header, newline, "status", "completed", false)?
    };
    if !evidence.is_empty() {
        let items = evidence.iter().map(flow_item).collect::<Result<Vec<_>>>()?;
        header = append_items(&header, newline, "evidence", &items)?;
    }
    let updated = format!("{opening}{header}{closing}{body}");
    let (title, Metadata::Unit(updated_unit)) = parse(&updated)? else {
        anyhow::bail!("expected a work unit after completing it");
    };
    ensure!(
        updated_unit.status == WorkUnitStatus::Completed,
        "status edit did not produce a completed work unit"
    );
    ensure!(
        updated_unit
            .evidence
            .iter()
            .eq(unit.evidence.iter().chain(evidence)),
        "edit did not preserve and append the requested evidence"
    );
    Ok((updated, (title, Metadata::Unit(updated_unit))))
}

pub(crate) fn bind_workflow(source: &str, revision: &WorkflowRevisionHash) -> Result<Rendered> {
    let (opening, header, closing, body) = split(source)?;
    let header = set_scalar(
        header,
        newline(opening),
        "workflow_revision",
        revision.as_str(),
        true,
    )?;
    let updated = format!("{opening}{header}{closing}{body}");
    let (title, Metadata::Unit(unit)) = parse(&updated)? else {
        anyhow::bail!("expected a work unit after binding its workflow");
    };
    ensure!(
        unit.workflow_revision.as_ref() == Some(revision),
        "edit did not bind the requested workflow revision"
    );
    Ok((updated, (title, Metadata::Unit(unit))))
}

pub(crate) fn set_inbox_project(
    source: &str,
    project_id: mcbtodo_domain::Id,
    work: Option<mcbtodo_domain::Id>,
) -> Result<Rendered> {
    let (opening, header, closing, body) = split(source)?;
    let header = set_scalar(
        header,
        newline(opening),
        "project_id",
        &project_id.to_string(),
        false,
    )?;
    let header = if let Some(id) = work {
        set_scalar(
            &header,
            newline(opening),
            "filed_work_id",
            &id.to_string(),
            false,
        )?
    } else {
        header
    };
    let updated = format!("{opening}{header}{closing}{body}");
    let (title, Metadata::Inbox(entry)) = parse(&updated)? else {
        anyhow::bail!("expected an Inbox entry after triage");
    };
    ensure!(
        entry.project_id == Some(project_id) && entry.filed_work_id == work,
        "edit did not assign the requested Project"
    );
    Ok((updated, (title, Metadata::Inbox(entry))))
}

pub(crate) fn inbox_task_content(source: &str) -> Result<(String, String)> {
    let (title, metadata) = parse(source)?;
    ensure!(
        matches!(metadata, Metadata::Inbox(_)),
        "expected an Inbox entry"
    );
    let (_, _, _, markdown) = split(source)?;
    let content = markdown
        .lines()
        .skip_while(|line| line.trim().is_empty())
        .skip(1)
        .skip_while(|line| line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    Ok((title, content))
}

/// Edit all requested fields in one candidate. Only the final YAML is decoded.
pub(crate) fn edit_plan(
    source: &str,
    deadline: Option<Option<Deadline>>,
    dependencies: Option<&[mcbtodo_domain::Id]>,
    parent: Option<mcbtodo_domain::Id>,
) -> Result<Rendered> {
    let (opening, header, closing, body) = split(source)?;
    let nl = newline(opening);
    let mut header = header.to_owned();
    if let Some(deadline) = deadline {
        let value = match deadline {
            Some(deadline) => flow_item(&deadline)?,
            None => "null".to_owned(),
        };
        replace_field(&mut header, "deadline", value, nl)?;
    }
    if let Some(ids) = dependencies {
        let value = serde_saphyr::to_string(&serde_saphyr::FlowSeq(ids))?;
        replace_field(&mut header, "depends_on", value.trim().to_owned(), nl)?;
    }
    if let Some(task) = parent {
        header = set_scalar(&header, nl, "parent_task_id", &task.to_string(), false)?;
    }
    let updated = format!("{opening}{header}{closing}{body}");
    let parsed = parse(&updated)?;
    Ok((updated, parsed))
}

fn replace_field(header: &mut String, key: &str, mut value: String, nl: &str) -> Result<()> {
    let mapping = mapping_field(header, key)?;
    if let Some(field) = mapping.field {
        let mut start = field
            .start
            .1
            .start
            .byte_offset()
            .context("missing field offset")?;
        let end = field.end.end.byte_offset().context("missing field end")?;
        if let Event::SequenceStart(StructureStyle::Block, ..) = field.start.0 {
            let (line, indent) = block_indent(header, start)?;
            start = line + indent.len();
            if indent.is_empty() {
                value.insert_str(0, "  ");
            }
        }
        if matches!(
            field.start.0,
            Event::MappingStart(StructureStyle::Block, ..)
                | Event::SequenceStart(StructureStyle::Block, ..)
        ) {
            value.push_str(nl);
        }
        ensure!(header.get(start..end).is_some(), "invalid {key} offsets");
        header.replace_range(start..end, &value);
    } else {
        insert_field(header, mapping.root, &format!("{key}: {value}"), nl)?;
    }
    Ok(())
}

pub(crate) fn rename_unit(source: &str, title: &str) -> Result<Rendered> {
    let (_, _, _, body) = split(source)?;
    let mut start = source.len() - body.len();
    for line in body.split_inclusive('\n') {
        if line.trim().is_empty() {
            start += line.len();
            continue;
        }
        ensure!(line.starts_with("# "), "expected work heading");
        let end = start + line.trim_end_matches(['\r', '\n']).len();
        let mut text = source.to_owned();
        text.replace_range(start + 2..end, title);
        let parsed = parse(&text)?;
        return Ok((text, parsed));
    }
    anyhow::bail!("Missing work title")
}

pub(crate) fn reopen(source: &str) -> Result<Rendered> {
    let (opening, header, closing, body) = split(source)?;
    let header = set_scalar(header, newline(opening), "status", "todo", false)?;
    let text = format!("{opening}{header}{closing}{body}");
    let parsed = parse(&text)?;
    Ok((text, parsed))
}

/// Remove one direct mapping, preserving opaque data on every other block.
pub(crate) fn remove_block(source: &str, index: usize) -> Result<Rendered> {
    let (opening, header, closing, body) = split(source)?;
    let field = mapping_field(header, "time_blocks")?
        .field
        .context("missing time blocks")?;
    let (Event::SequenceStart(style, 0, _), span) = field.start else {
        anyhow::bail!("expected an unanchored time block sequence")
    };
    let offset = span
        .start
        .byte_offset()
        .context("missing sequence offset")?;
    let mut depth = 0;
    let mut ranges = Vec::new();
    let mut from = 0;
    for entry in Parser::new_from_str(header) {
        let (event, span) = entry?;
        if depth == 0
            && !(matches!(event, Event::SequenceStart(..))
                && span.start.byte_offset() == Some(offset))
        {
            continue;
        }
        if depth == 1 && event.is_node() {
            ensure!(
                matches!(event, Event::MappingStart(_, 0, _)),
                "cannot remove aliased blocks"
            );
            from = span.start.byte_offset().context("missing block start")?;
        }
        match event {
            Event::MappingStart(..) | Event::SequenceStart(..) => depth += 1,
            Event::MappingEnd | Event::SequenceEnd => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
                if depth == 1 {
                    ranges.push(from..span.end.byte_offset().context("missing block end")?);
                }
            }
            _ => (),
        }
    }
    let mut edited = header.to_owned();
    let selected = ranges.get(index).context("missing time block")?;
    if ranges.len() == 1 {
        replace_field(&mut edited, "time_blocks", "[]".into(), newline(opening))?;
    } else {
        match style {
            StructureStyle::Flow => {
                let range = if index == 0 {
                    selected.start..ranges[1].start
                } else {
                    ranges[index - 1].end..selected.end
                };
                edited.replace_range(range, "");
            }
            StructureStyle::Block => {
                let (_, indent) = block_indent(header, offset)?;
                let marker = |at: usize| -> Result<usize> {
                    header[..at]
                        .rmatch_indices(&format!("\n{indent}-"))
                        .next()
                        .map(|(pos, _)| pos + 1)
                        .or_else(|| header.starts_with(&format!("{indent}-")).then_some(0))
                        .context("cannot identify the selected time block")
                };
                let start = marker(selected.start)?;
                let end = if let Some(next) = ranges.get(index + 1) {
                    marker(next.start)?
                } else {
                    line_indent(
                        header,
                        field
                            .end
                            .start
                            .byte_offset()
                            .context("missing sequence end")?,
                    )?
                    .0
                };
                ensure!(start < end, "overlapping time block offsets");
                edited.replace_range(start..end, "");
            }
        }
    }
    let text = format!("{opening}{edited}{closing}{body}");
    let parsed = parse(&text)?;
    Ok((text, parsed))
}

/// Touch only the three scalar values in time_blocks[index].when. Replacing
/// the sequence would also rewrite comments, unknown fields and other blocks.
pub(crate) fn move_block(
    source: &str,
    index: usize,
    next: mcbtodo_domain::time::DateTimeSpan,
) -> Result<Rendered> {
    let (opening, header, closing, body) = split(source)?;
    let field = mapping_field(header, "time_blocks")?
        .field
        .context("missing time_blocks")?;
    ensure!(
        matches!(field.start.0, Event::SequenceStart(_, 0, _)),
        "expected an unanchored block sequence"
    );
    let offset = field
        .start
        .1
        .start
        .byte_offset()
        .context("missing time_blocks span")?;
    let mut depth = 0;
    let mut count = 0;
    let mut key = None;
    let mut when = false;
    let mut edits = Vec::new();
    let mut started = false;
    for event in Parser::new_from_str(header) {
        let (event, span) = event.context("reading time block")?;
        if !started {
            if !matches!(event, Event::SequenceStart(..))
                || span.start.byte_offset() != Some(offset)
            {
                continue;
            }
            started = true;
        }
        if depth == 1 && event.is_node() {
            count += 1;
            if count == index + 1 {
                ensure!(
                    matches!(event, Event::MappingStart(_, 0, _)),
                    "expected an unanchored time block"
                );
            }
            when = false;
            key = None;
        }
        if count == index + 1 {
            if depth == 2 && event.is_node() {
                if let Some(name) = key.take() {
                    when = name == "when";
                    if when {
                        ensure!(
                            matches!(event, Event::MappingStart(_, 0, _)),
                            "expected a direct time mapping"
                        )
                    }
                } else if let Event::Scalar(ref name, ..) = event {
                    key = Some(name.to_string())
                }
            } else if depth == 3 && when && event.is_node() {
                if let Some(name) = key.take() {
                    let value = match name.as_str() {
                        "start" => Some(next.start().to_rfc3339()),
                        "end" => Some(next.end().to_rfc3339()),
                        "timezone" => Some(next.timezone().to_string()),
                        _ => None,
                    };
                    if let Some(value) = value {
                        ensure!(
                            matches!(
                                event,
                                Event::Scalar(
                                    _,
                                    ScalarStyle::Plain
                                        | ScalarStyle::DoubleQuoted
                                        | ScalarStyle::SingleQuoted,
                                    0,
                                    _
                                )
                            ),
                            "expected an unanchored timestamp"
                        );
                        let start = span.start.byte_offset().context("missing timestamp")?;
                        let end = span.end.byte_offset().context("missing timestamp end")?;
                        ensure!(
                            header.get(start..end).is_some(),
                            "invalid timestamp offsets"
                        );
                        edits.push((start..end, format!("'{value}'")));
                    }
                } else if let Event::Scalar(ref name, ..) = event {
                    key = Some(name.to_string())
                }
            }
        }
        match event {
            Event::MappingStart(..) | Event::SequenceStart(..) => depth += 1,
            Event::MappingEnd | Event::SequenceEnd => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => (),
        }
    }
    ensure!(
        edits.len() == 3,
        "cannot safely move this block. Use direct start, end and timezone fields"
    );
    let mut updated = header.to_owned();
    for (range, value) in edits.into_iter().rev() {
        updated.replace_range(range, &value)
    }
    let source = format!("{opening}{updated}{closing}{body}");
    let parsed = parse(&source)?;
    Ok((source, parsed))
}

pub(crate) fn append_time_block(
    source: &str,
    unit: &WorkUnit,
    block: &TimeBlock,
) -> Result<Rendered> {
    let (opening, header, closing, body) = split(source)?;
    let header = append_items(
        header,
        newline(opening),
        "time_blocks",
        &[flow_item(block)?],
    )?;
    let updated = format!("{opening}{header}{closing}{body}");
    let (title, Metadata::Unit(updated_unit)) = parse(&updated)? else {
        anyhow::bail!("expected a work unit after the time-block edit");
    };
    let expected = unit.time_blocks.iter().chain([block]);
    ensure!(
        updated_unit.time_blocks.len() == unit.time_blocks.len() + 1
            && updated_unit
                .time_blocks
                .iter()
                .zip(expected)
                .all(|(left, right)| {
                    left.when == right.when && left.availability == right.availability
                }),
        "edit did not append exactly one time block"
    );
    Ok((updated, (title, Metadata::Unit(updated_unit))))
}

struct Field<'a> {
    start: (Event<'a>, Span),
    end: Span,
    node_depth: Option<usize>,
    sequence_end: Option<Span>,
    last_item: Option<Span>,
}

struct MappingField<'a> {
    root: (StructureStyle, Span),
    key_span: Option<Span>,
    field: Option<Field<'a>>,
    used_anchors: std::collections::BTreeSet<usize>,
}

fn mapping_field<'a>(header: &'a str, key: &str) -> Result<MappingField<'a>> {
    let mut depth = 0;
    let mut root = None;
    let mut expecting_key = true;
    let mut matches_key = false;
    let mut key_span = None;
    let mut field = None::<Field<'_>>;
    let mut in_sequence = false;
    let mut used_anchors = std::collections::BTreeSet::new();
    let mut scalar_anchors = std::collections::BTreeMap::new();
    for event in Parser::new_from_str(header) {
        let (event, span) = event.context("scanning work-unit front matter")?;
        if let Event::Alias(anchor) = &event {
            used_anchors.insert(*anchor);
        }
        if depth == 0
            && let Event::MappingStart(style, ..) = event
        {
            root = Some((style, span));
            depth = 1;
            continue;
        }
        if depth == 1 && event.is_node() {
            if expecting_key {
                matches_key = match &event {
                    Event::Scalar(value, ..) => value == key,
                    Event::Alias(anchor) => scalar_anchors.get(anchor) == Some(&true),
                    _ => false,
                };
                if matches_key {
                    key_span = Some(span);
                }
            } else if matches_key {
                in_sequence = matches!(event, Event::SequenceStart(..));
                field = Some(Field {
                    start: (event.clone(), span),
                    end: span,
                    node_depth: match event {
                        Event::MappingStart(..) | Event::SequenceStart(..) => Some(depth + 1),
                        _ => None,
                    },
                    sequence_end: None,
                    last_item: None,
                });
            }
            expecting_key = !expecting_key;
        } else if in_sequence {
            let field = field.as_mut().expect("sequence field was found");
            match (&event, depth) {
                (Event::SequenceEnd, 2) => {
                    field.sequence_end = Some(span);
                    in_sequence = false;
                }
                (Event::MappingEnd | Event::SequenceEnd, 3)
                | (Event::Scalar(..) | Event::Alias(_), 2) => field.last_item = Some(span),
                _ => (),
            }
        }
        if let Some(field) = field.as_mut()
            && let Some(node_depth) = field.node_depth
            && depth == node_depth
            && matches!(event, Event::MappingEnd | Event::SequenceEnd)
        {
            field.end = span;
            field.node_depth = None;
        }
        match event {
            Event::MappingStart(..) | Event::SequenceStart(..) => depth += 1,
            Event::MappingEnd | Event::SequenceEnd => depth -= 1,
            Event::Scalar(value, _, anchor, _) if anchor != 0 => {
                scalar_anchors.insert(anchor, value == key);
            }
            _ => (),
        }
    }
    Ok(MappingField {
        root: root.context("expected a front matter mapping")?,
        key_span,
        field,
        used_anchors,
    })
}

/// Patch only the schema and, for a WorkUnit, its top-level parent key. Leave
/// all scalar values, comments, line endings and Markdown bytes in place.
pub(super) fn migrate_header(source: &str, schema: &str, unit: bool) -> Result<String> {
    let (opening, header, closing, body) = split(source)?;
    let mut header = set_scalar(header, newline(opening), "schema", schema, false)?;
    if unit {
        let key = mapping_field(&header, "parent_task_id")?
            .key_span
            .context("missing WorkUnit parent key")?;
        let start = key.start.byte_offset().context("missing key offset")?;
        let end = key.end.byte_offset().context("missing key end")?;
        let token = header.get(start..end).context("invalid YAML key span")?;
        let offset = token
            .find("parent_task_id")
            .context("uneditable parent key")?;
        header.replace_range(
            start + offset..start + offset + "parent_task_id".len(),
            "parent_id",
        );
    }
    Ok(format!("{opening}{header}{closing}{body}"))
}

// Callers supply values that are safe as single- and double-quoted YAML scalars.
fn set_scalar(header: &str, newline: &str, key: &str, value: &str, quote: bool) -> Result<String> {
    let mapping = mapping_field(header, key)?;
    let mut updated = header.to_owned();
    let literal = if quote {
        format!("'{value}'")
    } else {
        value.to_owned()
    };
    if let Some(Field {
        start: (event, span),
        ..
    }) = mapping.field
    {
        let start = span.start.byte_offset().context("missing scalar offset")?;
        let end = span.end.byte_offset().context("missing scalar end")?;
        let token = header
            .get(start..end)
            .context("invalid scalar byte range")?;
        match event {
            Event::Scalar(existing, style, anchor, _) => {
                ensure!(
                    !mapping.used_anchors.contains(&anchor),
                    "cannot change a {key} anchor referenced by another YAML field"
                );
                if token.is_empty() {
                    // The parser locates an implicit null at the mapping's colon.
                    let offset = start + usize::from(header.as_bytes().get(start) == Some(&b':'));
                    updated.insert_str(offset, &format!(" {literal}"));
                    return Ok(updated);
                }
                let replacement = match style {
                    ScalarStyle::SingleQuoted => format!("'{value}'"),
                    ScalarStyle::DoubleQuoted => format!("\"{value}\""),
                    ScalarStyle::Literal | ScalarStyle::Folded => {
                        // The parser's block scalar span covers the content,
                        // leaving the indicator and its comment outside the edit.
                        ensure!(
                            !existing.is_empty(),
                            "cannot edit an empty block scalar for {key}"
                        );
                        let offset = token
                            .find(existing.as_ref())
                            .with_context(|| format!("cannot locate block scalar for {key}"))?;
                        updated
                            .replace_range(start + offset..start + offset + existing.len(), value);
                        return Ok(updated);
                    }
                    _ => literal,
                };
                updated.replace_range(start..end, &replacement);
            }
            Event::Alias(_) => updated.replace_range(start..end, &literal),
            _ => anyhow::bail!("expected a scalar value for {key}"),
        }
    } else {
        insert_field(
            &mut updated,
            mapping.root,
            &format!("{key}: {literal}"),
            newline,
        )?;
    }
    Ok(updated)
}

fn flow_item(item: &impl Serialize) -> Result<String> {
    let item = serde_saphyr::to_string(&serde_saphyr::FlowMap(item))
        .context("serializing a work-unit sequence item")?;
    Ok(item.trim_end().to_owned())
}

fn append_items(header: &str, newline: &str, key: &str, items: &[String]) -> Result<String> {
    let mapping = mapping_field(header, key)?;
    let mut updated = header.to_owned();
    let Some(field) = mapping.field else {
        insert_field(
            &mut updated,
            mapping.root,
            &format!("{key}: [{}]", items.join(", ")),
            newline,
        )?;
        return Ok(updated);
    };

    let (Event::SequenceStart(style, anchor, _), start) = field.start else {
        anyhow::bail!("cannot append to {key} defined by a YAML alias");
    };
    ensure!(
        !mapping.used_anchors.contains(&anchor),
        "cannot append to a {key} anchor referenced by another YAML field"
    );
    let end = field
        .sequence_end
        .with_context(|| format!("missing {key} sequence end"))?;
    match style {
        StructureStyle::Flow => {
            if let Some(last) = field.last_item {
                let offset = last
                    .end
                    .byte_offset()
                    .context("missing last sequence item end")?;
                updated.insert_str(offset, &format!(", {}", items.join(", ")));
            } else {
                let offset = start
                    .end
                    .byte_offset()
                    .context("missing sequence opening offset")?;
                updated.insert_str(offset, &items.join(", "));
            }
        }
        StructureStyle::Block => {
            let start = start
                .start
                .byte_offset()
                .context("missing sequence offset")?;
            let end = end
                .start
                .byte_offset()
                .context("missing sequence end offset")?;
            let (_, indent) = line_indent(header, start)?;
            let (line, _) = line_indent(header, end)?;
            let appended: String = items
                .iter()
                .map(|item| format!("{indent}- {item}{newline}"))
                .collect();
            updated.insert_str(line, &appended);
        }
    }
    Ok(updated)
}

fn insert_field(
    header: &mut String,
    (style, span): (StructureStyle, Span),
    field: &str,
    newline: &str,
) -> Result<()> {
    let offset = span.start.byte_offset().context("missing mapping offset")?;
    match style {
        StructureStyle::Flow => header.insert_str(offset + 1, &format!("{field}, ")),
        StructureStyle::Block => {
            let (line_start, indent) = line_indent(header, offset)?;
            let field = format!("{indent}{field}{newline}");
            header.insert_str(line_start, &field);
        }
    }
    Ok(())
}

// An indentless sequence may start its parser span just after the
// first dash. Normalise both legal forms to the actual sequence marker.
fn block_indent(header: &str, offset: usize) -> Result<(usize, &str)> {
    let line = header
        .get(..offset)
        .context("invalid YAML offset")?
        .rfind('\n')
        .map_or(0, |i| i + 1);
    let indent = header[line..].bytes().take_while(|b| *b == b' ').count();
    ensure!(
        header[line + indent..].starts_with('-'),
        "Expected a YAML sequence marker at {line} (span {offset})"
    );
    Ok((line, &header[line..line + indent]))
}

fn line_indent(source: &str, offset: usize) -> Result<(usize, &str)> {
    let prefix = source.get(..offset).context("invalid YAML offset")?;
    let line_start = prefix.rfind('\n').map_or(0, |position| position + 1);
    let indent = &prefix[line_start..];
    ensure!(
        indent.bytes().all(|byte| byte == b' '),
        "cannot locate the indentation of the YAML node"
    );
    Ok((line_start, indent))
}

fn newline(opening: &str) -> &str {
    if opening.ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

fn is_delimiter(line: &str) -> bool {
    line.trim_end_matches(['\r', '\n']) == "---"
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn accepts_crlf_and_ignores_unknown_fields() {
        let source = "---\r\nschema: mcbtodo.project/v1\r\nid: 00000000-0000-4000-8000-000000000001\r\ncustom: [one, two] # comment\r\n---\r\n\r\n# Rust OS\r\n```\r\n---\r\n```\r\n";
        assert_eq!(parse(source).unwrap().0, "Rust OS");
    }

    #[test]
    fn migration_only_rewrites_schema_and_top_level_parent_key() {
        let source = "---\r\n'schema': 'mcbtodo.work-unit/v1' # parent_task_id\r\n\"parent_task_id\": 123 # parent_task_id\r\ntags: [parent_task_id]\r\n---\r\n# mcbtodo.work-unit/v1\r\n";
        let expected = source
            .replacen("mcbtodo.work-unit/v1", "mcbtodo.work-item/v2", 1)
            .replace("\"parent_task_id\"", "\"parent_id\"");
        assert_eq!(
            migrate_header(source, "mcbtodo.work-item/v2", true).unwrap(),
            expected
        );
    }

    #[test]
    fn rejects_invalid_known_fields_and_missing_delimiter() {
        assert!(parse("---\nschema: mcbtodo.project/v1\n# Project").is_err());
        let source = "---\nschema: mcbtodo.project/v1\nid: invalid\n---\n# Project";
        assert!(parse(source).is_err());
    }

    #[test]
    fn move_edits_only_the_selected_block_and_preserves_unknown_metadata() {
        let source = "---
schema: mcbtodo.work-unit/v1
id: 00000000-0000-4000-8000-000000000001
project_id: 00000000-0000-4000-8000-000000000002
parent_task_id: 00000000-0000-4000-8000-000000000003
tags: [中文]
time_blocks:
  - when: {start: '2026-12-18T07:00:00+00:00', end: '2026-12-18T08:00:00+00:00', timezone: UTC}
  - when:
      start: '2026-12-18T09:00:00+00:00' # 备注
      end: '2026-12-18T10:00:00+00:00'
      timezone: 'UTC'
      extra: {start: literal}
    availability: free
    custom: keep
---
# 我的一天

正文 start: 09:00
"
        .replace('\n', "\r\n");
        let next =
            mcbtodo_domain::edit::parse_block("2026-12-18 11:00", "12:00", chrono_tz::UTC).unwrap();
        let (remaining, _) = remove_block(&source, 0).unwrap();
        assert!(remaining.contains("custom: keep\r\n") && remaining.contains("# 备注\r\n"));
        assert!(!remaining.contains("07:00"));
        let (first, _) = remove_block(&source, 1).unwrap();
        assert!(!first.contains("custom: keep") && first.contains("T07:00"));
        let (_, (_, Metadata::Unit(empty))) = remove_block(&first, 0).unwrap() else {
            panic!()
        };
        assert!(empty.time_blocks.is_empty());
        let (moved, _) = move_block(&source, 1, next).unwrap();
        assert_eq!(
            moved,
            source
                .replace("T09:00", "T11:00")
                .replace("T10:00", "T12:00")
        );
        assert!(
            move_block(
                &source.replace("  - when:\r\n", "  - when: &shared\r\n"),
                1,
                next
            )
            .is_err()
        );
    }

    #[test]
    fn deadline_edit_preserves_document_content_and_crlf() {
        let source = "---\r\nschema: mcbtodo.project/v1\r\nid: 00000000-0000-4000-8000-000000000001\r\ncustom: keep # comment\r\ndeadline:\r\n  kind: date\r\n  value: 2026-11-25\r\ntags: [one]\r\n---\r\n\r\n# Project\r\n\r\nBody stays.\r\n";
        let deadline = Deadline::Date {
            value: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
        };
        let (updated, _) = edit_plan(source, Some(Some(deadline)), None, None).unwrap();
        assert!(updated.contains("custom: keep # comment\r\n"));
        assert!(
            updated.contains("deadline:\r\n  {kind: date, value: \"2026-12-01\"}\r\n"),
            "{updated:?}"
        );
        assert!(updated.ends_with("# Project\r\n\r\nBody stays.\r\n"));

        let (cleared, _) = edit_plan(&updated, Some(None), None, None).unwrap();
        assert!(cleared.contains("deadline:\r\n  null\r\n"));
        assert!(cleared.ends_with("# Project\r\n\r\nBody stays.\r\n"));
        let (_, Metadata::Project(project)) = parse(&cleared).unwrap() else {
            panic!("expected Project");
        };
        assert_eq!(project.deadline, None);
    }
}
