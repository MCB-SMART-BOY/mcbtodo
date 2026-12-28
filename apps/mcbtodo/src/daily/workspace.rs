//! Single-root CLI. Each named mutation resolves all inputs together and
//! submits against that exact cursor. The application computes the views.
use super::{Action, Format, Output, Target, clean, done, edit};
use crate::workspace_cli::{Client, FollowUp, delivery_error, timezone, work_home};
use anyhow::{Context, Result, bail, ensure};
use chrono::NaiveDate;
use chrono_tz::Tz;
use mcbtodo_client::workspace::Submission;
use mcbtodo_domain::{
    Id,
    edit::{parse_block, parse_start},
    workspace::{
        Action as Change, Cursor, Request, TimeBlock, WorkItem,
        service::{Query, Row, View},
    },
};
use mcbtodo_platform::WorkspacePaths;
use std::io::{self, Write};

pub(crate) fn execute(
    paths: &WorkspacePaths,
    (target, route): (crate::workspace_cli::Target, FollowUp),
    zone: Option<Tz>,
    scope: Option<Id>,
    action: Action,
    prepare: bool,
    out: &mut impl Write,
) -> Result<()> {
    if prepare {
        ensure!(
            matches!(&action, Action::Done(_) | Action::Edit(_))
                && !matches!(
                    &action,
                    Action::Edit(edit::Command::Inbox {
                        command: None,
                        title: None,
                        ..
                    })
                ),
            "--prepare requires a business change"
        );
    }
    let mut session = Session {
        route,
        prepare,
        preview: false,
        confirm: None,
        client: crate::workspace_cli::client(paths, target, false, scope)?,
        zone: timezone(paths, zone)?,
    };
    let (query, date, options) = match action {
        Action::Today { date, output } => (Query::Today, date, output),
        Action::Review { date, output } => (Query::Review, date, output),
        Action::Next(output) => (Query::Next, None, output),
        Action::Workbench { date, format } => (Query::Workbench, date, all(format)),
        Action::Show { source, summary } => return session.targets(source, false, summary, out),
        Action::Why(source) => return session.targets(source, true, false, out),
        Action::Edit(edit) => return session.edit(edit, out),
        Action::Done(done::Completion {
            target,
            revision,
            format,
            preview,
            confirm,
            ..
        }) => {
            session.preview = preview;
            session.confirm = confirm;
            let targets = inputs(target)?;
            if targets.is_empty() {
                return Ok(());
            }
            let (base, ids) = session.ids(targets, revision.as_deref())?;
            return session.save(base, vec![Change::Done { items: ids }], None, format, out);
        }
        Action::Plan { .. } => bail!("plans require review, --prepare is unavailable"),
    };
    session.list(query, date, options, out)
}

pub(crate) fn calendar(
    client: Client,
    zone: Tz,
    start: NaiveDate,
    through: NaiveDate,
    json: bool,
) -> Result<()> {
    Session {
        route: FollowUp::Default, // Calendar queries cannot submit or produce receipt hints.
        client,
        zone,
        prepare: false,
        preview: false,
        confirm: None,
    }
    .list(
        Query::Calendar { through },
        Some(start),
        all(Format {
            json,
            ..Format::default()
        }),
        &mut io::stdout().lock(),
    )
}

fn all(format: Format) -> Output {
    Output {
        format,
        offset: None,
        limit: None,
        version: None,
    }
}

pub(crate) fn inputs(target: Option<String>) -> Result<Vec<String>> {
    if let Some(target) = target {
        return Ok(vec![target]);
    }
    done::inputs()
        .map(|(targets, _)| targets)
        .map_err(|super::Failure { message, .. }| anyhow::anyhow!(message))
}

struct Session {
    route: FollowUp,
    prepare: bool,
    preview: bool,
    confirm: Option<String>,
    client: Client,
    zone: Tz,
}

impl Session {
    // ID-only requests need the cursor, never the full objects. Apply
    // validates existence and prerequisites under the same commit decision.
    fn ids(&mut self, targets: Vec<String>, revision: Option<&str>) -> Result<(Cursor, Vec<Id>)> {
        if self.client.scope().is_none()
            && let Ok(ids) = targets
                .iter()
                .map(|s| s.parse())
                .collect::<Result<Vec<Id>, _>>()
        {
            let (base, _) = self.resolve(vec![], revision)?;
            return Ok((base, ids));
        }
        let (base, items) = self.resolve(targets, revision)?;
        Ok((base, items.into_iter().map(|w| w.id).collect()))
    }

    fn resolve(
        &mut self,
        targets: Vec<String>,
        revision: Option<&str>,
    ) -> Result<(Cursor, Vec<WorkItem>)> {
        let (base, items) = self.client.resolve(targets)?;
        ensure!(
            revision.is_none_or(|s| s.eq_ignore_ascii_case(&base.digest)),
            "workspace changed. Check cursor.digest in show --json"
        );
        Ok((base, items))
    }

    fn view(&mut self, query: Query, date: Option<NaiveDate>, limit: Option<u16>) -> Result<View> {
        self.client
            .query(self.zone, query, date, limit.map(usize::from))
    }

    fn targets(
        mut self,
        source: Target,
        why: bool,
        summary: bool,
        out: &mut impl Write,
    ) -> Result<()> {
        let targets = inputs(source.target)?;
        if targets.is_empty() {
            return Ok(());
        }
        let options = source.output;
        if summary || (!why && options.format.ids && options.limit.is_none()) {
            ensure!(
                options.version.is_none() && options.offset.is_none(),
                "SQLite views use complete cursors. Omit --version and --offset"
            );
            let (cursor, items) = self.resolve(targets, None)?;
            drop(self);
            if options.format.json {
                return json(out, &serde_json::json!({"cursor":cursor,"items":items}));
            }
            for item in items {
                if !options.format.ids {
                    write!(out, "{}  [{}]  ", clean(&item.title), item.status.as_str())?
                }
                writeln!(out, "{}", item.id)?;
            }
            return Ok(());
        }
        let query = if why {
            Query::Why { targets }
        } else {
            Query::Show { targets }
        };
        self.list(query, None, options, out)
    }

    fn list(
        mut self,
        query: Query,
        date: Option<NaiveDate>,
        options: Output,
        out: &mut impl Write,
    ) -> Result<()> {
        ensure!(
            options.version.is_none() && options.offset.is_none(),
            "SQLite views use complete cursors. Omit --version and --offset"
        );
        let why = matches!(query, Query::Why { .. });
        let detail = matches!(query, Query::Show { .. });
        let board = matches!(query, Query::Workbench);
        let zone = self.zone;
        let view = self.view(query, date, options.limit)?;
        drop(self);
        if options.format.json {
            return json(out, &view);
        }
        if options.format.ids {
            for row in view.rows {
                if why {
                    for id in row.blocked_by {
                        writeln!(out, "{id}")?
                    }
                } else {
                    writeln!(out, "{}", row.item.id)?
                }
            }
            return Ok(());
        }
        writeln!(out, "{} · {} · #{}", view.date, zone, view.cursor.seq)?;
        if board {
            return workbench(&view, zone, out);
        }
        if view.rows.is_empty() {
            writeln!(out, "No matching work.")?
        }
        for row in view.rows {
            headline(&row, zone, out)?;
            if let Some(count) = row.outside_blockers {
                writeln!(out, "  blocked by {count} outside this scope")?;
            }
            if why {
                for id in row.blocked_by {
                    writeln!(out, "  blocked by {id}")?
                }
            } else if detail {
                let mut unmet = row.blocked_by.into_iter().peekable();
                for id in row.requires {
                    let label = if unmet.next_if_eq(&id).is_some() {
                        "blocked by"
                    } else {
                        "requires"
                    };
                    writeln!(out, "  {label} {id}")?;
                }
                for id in row.dependents {
                    writeln!(out, "  required by {id}")?
                }
            }
        }
        Ok(())
    }

    fn save(
        self,
        base: Cursor,
        actions: Vec<Change>,
        target: Option<Id>,
        format: Format,
        out: &mut impl Write,
    ) -> Result<()> {
        let done = matches!(actions.as_slice(), [Change::Done { .. }]);
        let request = Request {
            request_id: self
                .confirm
                .as_deref()
                .and_then(mcbtodo_domain::workspace::service::DailyReview::request_id_from_proof)
                .unwrap_or_else(Id::new_v4),
            base,
            actions,
        };
        if self.prepare {
            ensure!(
                !self.preview && self.confirm.is_none(),
                "choose --prepare or --preview/--confirm"
            );
            drop(self);
            ensure!(
                !format.ids && !format.plain,
                "--prepare emits a JSON request. Omit --ids and --plain"
            );
            return json(out, &request);
        }
        let scope = self.client.scope();
        let receipt = match self
            .client
            .daily(request, self.zone, self.preview, self.confirm)?
        {
            Submission::Receipt(receipt) => *receipt,
            Submission::Review(review) => {
                if format.json {
                    json(out, &review)?;
                } else if !format.ids {
                    writeln!(out, "Review · no changes saved")?;
                    for change in &review.changes {
                        writeln!(out, "  {change}")?;
                    }
                    for conflict in &review.conflicts {
                        writeln!(out, "  Overlap: {conflict}")?;
                    }
                    writeln!(
                        out,
                        "Repeat the same command without --preview and add --confirm {}",
                        review.proof
                    )?;
                }
                out.flush()?;
                ensure!(
                    !format.ids,
                    "review required. Omit --ids to see the changes"
                );
                ensure!(
                    self.preview,
                    "review required. No changes saved. Repeat with --confirm after checking the preview"
                );
                return Ok(());
            }
        };
        let key = receipt.request_id;
        let deliver = || -> Result<()> {
            if format.json {
                json(out, &receipt)?
            } else if format.ids {
                if let Some(id) = target {
                    writeln!(out, "{id}")?
                } else if done {
                    for id in receipt.unlocked {
                        writeln!(out, "{id}")?
                    }
                } else {
                    for id in receipt.reopened {
                        writeln!(out, "{id}")?
                    }
                }
            } else {
                match receipt.commit {
                    Some(commit) => writeln!(out, "Saved #{}  {commit}", receipt.cursor.seq)?,
                    None => writeln!(out, "Unchanged #{}", receipt.cursor.seq)?,
                }
                if let Some(id) = target {
                    writeln!(out, "  {id}")?
                }
                for id in receipt.completed {
                    writeln!(out, "Completed  {id}")?
                }
                if target.is_none() {
                    for id in receipt.reopened {
                        writeln!(out, "Reopened  {id}")?
                    }
                }
                for id in receipt.unlocked {
                    writeln!(out, "Newly unlocked  {id}")?
                }
            }
            out.flush()?;
            Ok(())
        };
        deliver().with_context(|| delivery_error(key, scope, self.route))
    }
}

fn headline(row: &Row, zone: Tz, out: &mut impl Write) -> Result<()> {
    let item = &row.item;
    let status = if item.inbox {
        "inbox"
    } else if row.ready {
        "ready"
    } else if item.status.is_active() {
        "blocked"
    } else {
        item.status.as_str()
    };
    write!(out, "{}  [{status}]", clean(&item.title))?;
    if let Some(date) = item.due {
        write!(out, "  due {date}")?
    }
    for (flag, label) in [
        (row.overdue, "overdue"),
        (row.yesterday, "yesterday"),
        (row.unscheduled, "unscheduled"),
    ] {
        if flag {
            write!(out, "  {label}")?
        }
    }
    writeln!(out, "\n  {}", item.id)?;
    for block in item.blocks() {
        writeln!(
            out,
            "  {} → {}",
            block.start.with_timezone(&zone).format("%F %R %:z"),
            block.end.with_timezone(&zone).format("%F %R %:z")
        )?;
    }
    Ok(())
}

/// Group a single observed view. The same row may be both ready and overdue.
fn workbench(view: &View, zone: Tz, out: &mut impl Write) -> Result<()> {
    for (label, indices) in ["Pending", "Ready", "Timeline"]
        .into_iter()
        .zip(view.group_indices(zone))
    {
        writeln!(out, "\n{label}  {}", indices.len())?;
        for index in indices {
            headline(&view.rows[index], zone, out)?
        }
    }
    Ok(())
}

fn json(out: &mut impl Write, data: &impl serde::Serialize) -> Result<()> {
    serde_json::to_writer(&mut *out, data)?;
    writeln!(out)?;
    Ok(())
}

impl Session {
    fn edit(mut self, command: edit::Command, out: &mut impl Write) -> Result<()> {
        use edit::Command::*;
        let (base, action, target, format) = match command {
            Add {
                title,
                to,
                after,
                format,
            } => {
                let (base, requires) = self.ids(after, None)?;
                let home = to
                    .map(|s| s.parse::<Id>())
                    .transpose()
                    .context("expected --to SCOPE_UUID")?;
                let home = work_home(&self.client, base.root, home)?;
                let id = Id::new_v4();
                let action = Change::Add {
                    id,
                    home,
                    title,
                    requires,
                };
                (base, action, Some(id), format)
            }
            Inbox {
                command,
                title,
                format,
            } => {
                ensure!(
                    [format.ids, format.json, format.plain]
                        .into_iter()
                        .filter(|b| *b)
                        .count()
                        <= 1,
                    "choose only one of --json, --plain or --ids"
                );
                match (command, title) {
                    (None, None) => return self.list(Query::Inbox, None, all(format), out),
                    (None, Some(title)) => {
                        let base = self.client.head()?;
                        let id = Id::new_v4();
                        let add = Change::Add {
                            id,
                            home: self.client.scope().unwrap_or(base.root),
                            title,
                            requires: vec![],
                        };
                        return self.save(
                            base,
                            vec![add, Change::Inbox { id, present: true }],
                            Some(id),
                            format,
                            out,
                        );
                    }
                    (Some(edit::Inbox::File(work)), None) => {
                        let (base, item) = self.one(work)?;
                        ensure!(item.inbox, "work is not in the inbox");
                        (
                            base,
                            Change::Inbox {
                                id: item.id,
                                present: false,
                            },
                            Some(item.id),
                            format,
                        )
                    }
                    _ => bail!("use inbox TITLE or inbox file TARGET"),
                }
            }
            Due {
                work, date, format, ..
            } => {
                let (base, item) = self.one(work)?;
                (
                    base,
                    Change::Due {
                        id: item.id,
                        due: date,
                    },
                    Some(item.id),
                    format,
                )
            }
            Edit {
                work,
                title,
                format,
            } => {
                let (base, item) = self.one(work)?;
                (
                    base,
                    Change::Edit { id: item.id, title },
                    Some(item.id),
                    format,
                )
            }
            Reopen(edit::One { work, format }) => {
                let (base, item) = self.one(work)?;
                (
                    base,
                    Change::Reopen {
                        items: vec![item.id],
                    },
                    Some(item.id),
                    format,
                )
            }
            Undo {
                work,
                preview,
                proof,
                confirm,
                format,
            } => {
                ensure!(
                    proof.is_none(),
                    "SQLite undo uses --confirm with the proof from --preview"
                );
                self.preview = preview;
                self.confirm = confirm;
                let commit = work
                    .target
                    .parse()
                    .context("expected a commit UUID from the saved work receipt")?;
                let (base, _) = self.resolve(vec![], work.revision.as_deref())?;
                (base, Change::Undo { commit }, None, format)
            }
            Depend(edge) => return self.edge(edge, true, out),
            Undepend(edge) => return self.edge(edge, false, out),
            Schedule(block) => return self.schedule(block, None, out),
            Move { block, from, until } => return self.schedule(block, Some((from, until)), out),
            Unschedule {
                work,
                from,
                until,
                format,
            } => {
                let (base, item) = self.one(work)?;
                let index = self.select(&item, from, until)?;
                let action = if item.extra_blocks.is_empty() {
                    Change::Schedule {
                        id: item.id,
                        block: None,
                    }
                } else {
                    let mut blocks: Vec<_> = item.blocks().collect();
                    blocks.remove(index);
                    Change::Segments {
                        id: item.id,
                        blocks,
                    }
                };
                (base, action, Some(item.id), format)
            }
        };
        self.save(base, vec![action], target, format, out)
    }

    fn one(&mut self, work: edit::Existing) -> Result<(Cursor, WorkItem)> {
        let (cursor, mut items) = self.resolve(vec![work.target], work.revision.as_deref())?;
        Ok((cursor, items.pop().context("missing work item")?))
    }

    fn edge(mut self, edge: edit::Edge, present: bool, out: &mut impl Write) -> Result<()> {
        let (base, items) = self.resolve(
            vec![edge.work.target, edge.prerequisite],
            edge.work.revision.as_deref(),
        )?;
        let id = items[0].id;
        self.save(
            base,
            vec![Change::Require {
                id,
                prerequisite: items[1].id,
                present,
            }],
            Some(id),
            edge.format,
            out,
        )
    }

    fn select(
        &self,
        item: &WorkItem,
        from: Option<String>,
        until: Option<String>,
    ) -> Result<usize> {
        ensure!(
            item.block.is_some(),
            "no time block. Use schedule to create one"
        );
        let Some(start) = from else {
            ensure!(
                item.extra_blocks.is_empty(),
                "several time blocks. Select one with --from and optionally --until"
            );
            return Ok(0);
        };
        let (start, end) = if let Some(end) = until {
            let span = parse_block(&start, &end, self.zone).map_err(anyhow::Error::msg)?;
            (span.start_utc(), Some(span.end_utc()))
        } else {
            (
                parse_start(&start, self.zone)
                    .map_err(anyhow::Error::msg)?
                    .to_utc(),
                None,
            )
        };
        item.blocks()
            .position(|b| b.start == start && end.is_none_or(|e| e == b.end))
            .context("time block changed. Check show before editing")
    }

    fn schedule(
        mut self,
        block: edit::Block,
        original: Option<(Option<String>, Option<String>)>,
        out: &mut impl Write,
    ) -> Result<()> {
        let span = parse_block(&block.start, &block.end, self.zone).map_err(anyhow::Error::msg)?;
        let (base, item) = self.one(block.work)?;
        let next = TimeBlock {
            start: span.start_utc(),
            end: span.end_utc(),
        };
        let index = if let Some((from, until)) = original {
            ensure!(!block.append, "--append applies to schedule only, not move");
            Some(self.select(&item, from, until)?)
        } else {
            ensure!(
                block.append || item.block.is_none(),
                "a time block exists. Use --append to add a segment or move to change it"
            );
            None
        };
        let action = if item.block.is_some() && (block.append || !item.extra_blocks.is_empty()) {
            let mut blocks: Vec<_> = item.blocks().collect();
            if let Some(index) = index {
                blocks[index] = next;
            } else {
                blocks.push(next);
            }
            Change::Segments {
                id: item.id,
                blocks,
            }
        } else {
            Change::Schedule {
                id: item.id,
                block: Some(next),
            }
        };
        self.preview = block.preview;
        self.confirm = block.confirm;
        self.save(base, vec![action], Some(item.id), block.format, out)
    }
}
