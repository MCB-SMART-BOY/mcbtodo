use super::*;
use crate::persistence::daily::block_index;
use mcbtodo_domain::{
    Availability, CalendarKind, Occurrence,
    edit::parse_block,
    time::{DateSpan, Span},
};

fn interval(s: DateTimeSpan) -> String {
    let start = s.start();
    let end = s.end();
    if start.timestamp_subsec_nanos() != 0
        || end.timestamp_subsec_nanos() != 0
        || start.timestamp().rem_euclid(60) != 0
        || end.timestamp().rem_euclid(60) != 0
    {
        return format!("{}–{}", start.to_rfc3339(), end.to_rfc3339());
    }
    let short = start.date_naive() == end.date_naive() && start.offset() == end.offset();
    format!(
        "{}–{}",
        start.format("%F %R %:z"),
        end.format(if short { "%R" } else { "%F %R %:z" })
    )
}
fn due(d: Option<Deadline>) -> String {
    match d {
        Some(Deadline::Date { value }) => value.to_string(),
        Some(Deadline::DateTime(t)) => t.fixed_offset().to_string(),
        None => "—".into(),
    }
}
pub(super) fn target(edit: &mut Edit) -> Result<(&mut String, &mut Option<String>)> {
    match edit {
        Edit::Schedule {
            target, revision, ..
        }
        | Edit::Unschedule {
            target, revision, ..
        }
        | Edit::Due {
            target, revision, ..
        }
        | Edit::Rename {
            target, revision, ..
        }
        | Edit::Dependency {
            target, revision, ..
        } => Ok((target, revision)),
        _ => anyhow::bail!(
            "Expected a schedule, move, unschedule, deadline, title or dependency change"
        ),
    }
}
pub(super) fn canonical(
    vault: &Vault,
    choices: Vec<PlanChoice>,
    prior: &[PlanRow],
    select: Select,
    validate: Validate,
) -> Result<Vec<PlanRow>> {
    ensure!(
        (1..=MAX_PLAN_ROWS).contains(&choices.len()),
        "Expected 1–{MAX_PLAN_ROWS} plan rows"
    );
    choices
        .into_iter()
        .map(|PlanChoice { selected, mut edit }| {
            // A stale row can still be explicitly excluded without rereading a deleted target.
            if let Some(old) = prior.iter().find(|r| r.edit == edit) {
                return Ok(PlanRow {
                    selected,
                    ..old.clone()
                });
            }
            let (name, revision) = target(&mut edit)?;
            let id = select(vault, name)?;
            *name = id.to_string();
            let current = vault.revisions[&id].digest();
            ensure!(
                revision
                    .as_ref()
                    .is_none_or(|r| r.eq_ignore_ascii_case(&current)),
                "Stale revision for {id}"
            );
            *revision = Some(current);
            let doc = &vault.units[&id];
            let work = &doc.data;
            let (before, after) = match &mut edit {
                Edit::Rename { title, .. } => {
                    validate(title)?;
                    *title = title.trim().to_owned();
                    (doc.title.clone(), title.clone())
                }
                Edit::Due { date, .. } => (
                    due(work.deadline),
                    due(date.map(|value| Deadline::Date { value })),
                ),
                Edit::Schedule {
                    start,
                    end,
                    replace,
                    preview,
                    ..
                } => {
                    *preview = false;
                    let next =
                        parse_block(start, end, vault.timezone()).map_err(anyhow::Error::msg)?;
                    if let Some(old) = *replace {
                        block_index(id, &work.time_blocks, old)?;
                    }
                    (
                        replace.map(interval).unwrap_or_else(|| "—".into()),
                        interval(next),
                    )
                }
                Edit::Unschedule { remove, .. } => {
                    block_index(id, &work.time_blocks, *remove)?;
                    (interval(*remove), "—".into())
                }
                Edit::Dependency { prerequisite, .. } => {
                    *prerequisite = select(vault, prerequisite)?.to_string();
                    // Dependency names are resolved again on every preview.
                    (String::new(), String::new())
                }
                _ => unreachable!(),
            };
            Ok(PlanRow {
                id,
                title: doc.title.clone(),
                selected,
                edit,
                before,
                after,
            })
        })
        .collect()
}

#[derive(Default)]
pub(super) struct Preview {
    pub candidates: BTreeMap<Id, Candidate>,
    pub guards: BTreeSet<Id>,
    pub graph: Option<mcbtodo_domain::DependencyPlan>,
    pub graph_ns: u64,
    pub(super) overlaps: Vec<(Id, Id, Option<DateTimeSpan>, DateTimeSpan)>,
    pub signature: BTreeMap<Id, String>,
}
impl Preview {
    pub fn make(record: &mut Record, vault: &Vault) -> Result<Self> {
        let plan = &mut record.plan;
        let mut next = Self::default();
        if plan.status == PlanStatus::Undone {
            return Ok(next);
        }
        if plan.status == PlanStatus::Draft
            && record.timezone != vault.timezone()
            && plan
                .rows
                .iter()
                .any(|r| r.selected && matches!(r.edit, Edit::Schedule { .. }))
        {
            plan.issues.push(PlanIssueReason::TimezoneChanged.into());
        }
        let mut groups = BTreeMap::<Id, Vec<(usize, &PlanRow)>>::new();
        for (index, row) in plan.rows.iter().enumerate().filter(|(_, r)| r.selected) {
            let id = row.id;
            if plan.status == PlanStatus::Draft {
                let mut edit = row.edit.clone();
                let (_, rev) = target(&mut edit)?;
                if !vault.is_work_unit(id)
                    || rev.as_ref() != vault.revision(id).map(Revision::digest).as_ref()
                {
                    plan.issues
                        .push(PlanIssueReason::RevisionChanged.at(index + 1));
                    continue;
                }
                groups.entry(id).or_default().push((index + 1, row));
            }
        }
        let mut edges = DependencyEdits::default();
        if plan.status == PlanStatus::Applied {
            for (&id, original) in &record.originals {
                if !vault.is_work_unit(id) || vault.revisions[&id].digest() != original.after {
                    plan.issues.push(PlanIssueReason::RevisionChanged.into());
                    continue;
                }
                let source = original.source.clone();
                let parsed = document::parse(&source)?;
                next.add(vault, id, (source, parsed))?;
            }
        } else {
            for (id, rows) in groups {
                match render(vault, id, &rows, &mut next.guards, &mut edges) {
                    Ok(rendered) => next.add(vault, id, rendered)?,
                    Err(e) => {
                        let row = match rows.as_slice() {
                            [(number, _)] => Some(*number),
                            _ => None,
                        };
                        plan.issues
                            .push(e.downcast_ref::<PlanIssue>().copied().unwrap_or(PlanIssue {
                                reason: PlanIssueReason::Invalid,
                                row,
                            }));
                    }
                }
            }
        }
        for row in &mut plan.rows {
            let Edit::Dependency {
                prerequisite, add, ..
            } = &row.edit
            else {
                continue;
            };
            let dep = prerequisite.parse::<Id>()?;
            // During undo the candidate restores the original dependency set.
            let before = if plan.status == PlanStatus::Draft {
                vault.units.get(&row.id).map(|doc| &doc.data)
            } else if row.selected && next.guards.contains(&dep) {
                next.candidates.get(&row.id).map(unit)
            } else {
                None
            };
            if let (Some(prereq), Some(target)) = (vault.units.get(&dep), before) {
                let label = |on| {
                    if on {
                        format!("{} · {dep}", prereq.title)
                    } else {
                        "—".into()
                    }
                };
                row.before = label(target.depends_on.contains(&dep));
                row.after = label(*add);
            }
        }
        if next.candidates.is_empty() && plan.issues.is_empty() {
            plan.issues.push(PlanIssueReason::EmptySelection.into());
        }
        let start = Instant::now();
        let graph = if plan.status == PlanStatus::Applied {
            // Undo restores exact historical documents. The selected UI rows
            // are not evidence of what those bytes declared.
            let mut rows = next
                .candidates
                .iter()
                .filter_map(|(&id, c)| {
                    let deps = &unit(c).depends_on;
                    (*deps != vault.units[&id].data.depends_on).then_some((id, deps.as_slice()))
                })
                .peekable();
            rows.peek()
                .is_some()
                .then(|| vault.graph.plan_dependencies(rows))
        } else if plan.issues.is_empty() && (!edges.removed.is_empty() || !edges.added.is_empty()) {
            Some(
                vault
                    .graph
                    .plan_dependency_changes(edges.removed, edges.added),
            )
        } else {
            None
        };
        if let Some(outcome) = graph {
            next.graph_ns = ns(start);
            match outcome {
                Ok(graph) => next.graph = Some(graph),
                Err(mcbtodo_domain::GraphError::Cycle { .. }) => {
                    plan.issues.push(PlanIssueReason::Cycle.into())
                }
                Err(_) => plan.issues.push(PlanIssueReason::Invalid.into()),
            }
        }
        if plan.issues.is_empty() {
            plan.conflicts = next.conflicts(vault)?;
        }
        for &id in &next.guards {
            if let Some(rev) = vault.revision(id) {
                next.signature.insert(id, rev.digest());
            } else {
                plan.issues.push(PlanIssueReason::RevisionChanged.into());
            }
        }
        Ok(next)
    }

    fn add(&mut self, vault: &Vault, id: Id, (source, parsed): document::Rendered) -> Result<()> {
        let Metadata::Unit(work) = &parsed.1 else {
            anyhow::bail!("Expected a work item")
        };
        ensure!(work.id == id, "Changed work identity");
        let prior = &vault.units[&id].data.depends_on;
        if work.depends_on != *prior {
            // The inverse can remove the only reference to its prerequisite.
            self.guards.extend(prior);
            self.guards.extend(&work.depends_on);
        }
        self.guards.insert(id);
        let doc = PersistedDocument {
            id,
            path: vault.units[&id].path.clone(),
            revision: Revision::from_source(source),
        };
        if doc.revision != vault.revisions[&id] {
            self.candidates.insert(
                id,
                Candidate {
                    doc,
                    parsed,
                    patch: Patch {
                        day: true,
                        ..Default::default()
                    },
                },
            );
        }
        Ok(())
    }

    // Project the final state. Ignore vacated intervals and include new work
    // from the same batch even when both blocks were previously unscheduled.
    fn conflicts(&mut self, vault: &Vault) -> Result<Vec<PlanConflict>> {
        let tz = vault.timezone();
        let mut windows = BTreeMap::new();
        let mut warnings = BTreeSet::new();
        for (&id, c) in &self.candidates {
            let old = &vault.units[&id].data.time_blocks;
            for b in &unit(c).time_blocks {
                if b.availability == Availability::Free || old.contains(b) {
                    continue;
                }
                let span = b.when;
                let from = span.start().with_timezone(&tz).date_naive();
                let through = (span.end() - chrono::Duration::nanoseconds(1))
                    .with_timezone(&tz)
                    .date_naive();
                let entries = match windows.entry((from, through)) {
                    std::collections::btree_map::Entry::Occupied(o) => o.into_mut(),
                    std::collections::btree_map::Entry::Vacant(v) => {
                        v.insert(vault.calendar_between(DateSpan::new(from, through)?)?)
                    }
                };
                let mut conflict = |other_id: Id, title: &str, other: Option<DateTimeSpan>| {
                    if let Some(s) = other
                        && (id == other_id && s == span
                            || s.end() <= span.start()
                            || s.start() >= span.end())
                    {
                        return;
                    }
                    self.overlaps.push((id, other_id, other, span));
                    if let Some(rev) = vault.revision(other_id) {
                        self.signature.insert(other_id, rev.digest());
                    }
                    let mut pair = [
                        format!("{} {} · {:.8}", c.parsed.0, interval(span), id.to_string()),
                        format!(
                            "{} {} · {:.8}",
                            title,
                            other.map(interval).unwrap_or_else(|| "all day".into()),
                            other_id.to_string()
                        ),
                    ];
                    pair.sort();
                    warnings.insert(pair.join(" × "));
                };
                for e in entries.iter() {
                    if !e.busy
                        || (e.kind == CalendarKind::TimeBlock
                            && self.candidates.contains_key(&e.id))
                    {
                        continue;
                    }
                    match e.occurrence {
                        Occurrence::Span(Span::DateTimeSpan(s)) => conflict(e.id, e.title, Some(s)),
                        Occurrence::Span(Span::DateSpan(days)) if span.overlaps_dates(days, tz) => {
                            conflict(e.id, e.title, None)
                        }
                        _ => {}
                    }
                }
                for (&other, d) in &self.candidates {
                    for block in &unit(d).time_blocks {
                        if block.availability == Availability::Busy {
                            conflict(other, &d.parsed.0, Some(block.when));
                        }
                    }
                }
            }
        }
        self.overlaps.sort_by_key(|(a, b, peer, span)| {
            (
                *a,
                *b,
                peer.map(|p| (p.start(), p.end())),
                span.start(),
                span.end(),
            )
        });
        Ok(warnings
            .into_iter()
            .map(|detail| PlanConflict {
                row: None,
                work: None,
                hidden: false,
                detail,
            })
            .collect())
    }
}
fn unit(c: &Candidate) -> &WorkUnit {
    let Metadata::Unit(unit) = &c.parsed.1 else {
        unreachable!()
    };
    unit
}

#[derive(Default)]
struct DependencyEdits {
    added: Vec<(Id, Id)>,
    removed: Vec<(Id, Id)>,
}

fn render(
    vault: &Vault,
    id: Id,
    rows: &[(usize, &PlanRow)],
    guards: &mut BTreeSet<Id>,
    edges: &mut DependencyEdits,
) -> Result<document::Rendered> {
    let doc = &vault.units[&id];
    let mut expected = doc.data.clone();
    let mut title = doc.title.clone();
    let mut source = vault.revisions[&id].source_bytes().to_owned();
    let mut changed = BTreeSet::new();
    let mut blocks = vec![];
    let mut edited_deadline = false;
    let mut remove = BTreeSet::new();
    let mut edited_dependencies = false;
    let closed = matches!(
        expected.status,
        WorkUnitStatus::Completed | WorkUnitStatus::Cancelled
    );
    for &(number, row) in rows {
        match &row.edit {
            Edit::Due { date, .. } => {
                ensure!(
                    changed.insert("due".into()),
                    PlanIssueReason::DuplicateField.at(number)
                );
                expected.deadline = date.map(|value| Deadline::Date { value });
                edited_deadline = expected.deadline != doc.data.deadline;
            }
            Edit::Rename { title: t, .. } => {
                ensure!(
                    changed.insert("title".into()),
                    PlanIssueReason::DuplicateField.at(number)
                );
                title = t.clone();
            }
            Edit::Dependency {
                prerequisite, add, ..
            } => {
                let dep = prerequisite.parse::<Id>()?;
                ensure!(
                    !closed && dep != id && vault.is_work_unit(dep),
                    "Invalid dependency or closed work"
                );
                ensure!(
                    changed.insert(prerequisite.clone()),
                    PlanIssueReason::DuplicateField.at(number)
                );
                guards.insert(dep);
                if vault
                    .graph
                    .prerequisites(id)
                    .expect("known work")
                    .contains(&dep)
                    != *add
                {
                    if *add {
                        expected.depends_on.push(dep);
                        edges.added.push((id, dep));
                    } else {
                        remove.insert(dep);
                        edges.removed.push((id, dep));
                    }
                    edited_dependencies = true;
                }
            }
            Edit::Schedule {
                start,
                end,
                replace,
                ..
            } => {
                let next = parse_block(start, end, vault.timezone()).map_err(anyhow::Error::msg)?;
                blocks.push((number, *replace, Some(next)));
            }
            Edit::Unschedule { remove, .. } => blocks.push((number, Some(*remove), None)),
            _ => anyhow::bail!("Unsupported plan row"),
        }
    }
    ensure!(
        !closed || blocks.is_empty(),
        "Reopen the work before adjusting its schedule"
    );
    let mut parsed = (title.clone(), Metadata::Unit(doc.data.clone()));
    if title != doc.title {
        (source, parsed) = document::rename_unit(&source, &title)?;
    }
    if !remove.is_empty() {
        expected.depends_on.retain(|dep| !remove.contains(dep));
    }
    if edited_dependencies || edited_deadline {
        (source, parsed) = document::edit_plan(
            &source,
            edited_deadline.then_some(expected.deadline),
            edited_dependencies.then_some(expected.depends_on.as_slice()),
            None,
        )?;
    }
    // Address the original indices, descending, so deletion cannot shift later changes.
    let mut indexed = BTreeMap::new();
    let mut append = vec![];
    for (number, old, new) in blocks {
        if let Some(span) = old {
            let i = block_index(id, &doc.data.time_blocks, span)
                .context(PlanIssueReason::IntervalChanged.at(number))?;
            ensure!(
                indexed.insert(i, new).is_none(),
                PlanIssueReason::DuplicateInterval.at(number)
            );
        } else if let Some(next) = new {
            append.push(next);
        }
    }
    for (i, change) in indexed.into_iter().rev() {
        if let Some(next) = change {
            if expected.time_blocks[i].when == next {
                continue;
            }
            expected.time_blocks[i].when = next;
            (source, parsed) = document::move_block(&source, i, next)?;
        } else {
            expected.time_blocks.remove(i);
            (source, parsed) = document::remove_block(&source, i)?;
        }
    }
    for when in append {
        let block = TimeBlock {
            when,
            availability: Availability::Busy,
        };
        (source, parsed) = document::append_time_block(&source, &expected, &block)?;
        expected.time_blocks.push(block);
    }
    let mut times = BTreeSet::new();
    ensure!(
        expected
            .time_blocks
            .iter()
            .all(|b| times.insert((b.when.start(), b.when.end()))),
        "Duplicate time block"
    );
    ensure!(
        parsed.0 == title && matches!(&parsed.1,Metadata::Unit(u) if *u==expected),
        "Plan changed unrelated data"
    );
    Ok((source, parsed))
}
