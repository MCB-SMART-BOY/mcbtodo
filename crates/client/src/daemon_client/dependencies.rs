//! One direct neighborhood from a single observation. Only load it on demand.
use anyhow::{Result, bail, ensure};
use mcbtodo_domain::{DailyQuery, DailyResult, Id, WorkSummary, WorkUnitStatus};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::{Request, Response};
#[cfg(feature = "markdown-local")]
use mcbtodo_vault::Vault;

/// Resolve a typed selector once before presenting a confirmation.
pub fn resolve_work(paths: &WorkspacePaths, target: &str) -> Result<WorkSummary> {
    let Response::Daily(page) = super::send_command(
        paths,
        Request::Daily {
            query: DailyQuery::Summary {
                target: target.into(),
            },
            offset: 0,
            version: None,
            limit: 1,
        },
    )?
    else {
        bail!("Unexpected work lookup")
    };
    let DailyResult::Summary { item } = page.data else {
        bail!("Unexpected work details")
    };
    ensure!(
        target
            .parse::<Id>()
            .map_or_else(|_| item.title == target, |id| item.id == id),
        "Unexpected work target"
    );
    Ok(item)
}

/// Never mix dates or source versions as the user scrolls across pages.
pub fn review(
    paths: &WorkspacePaths,
    date: chrono::NaiveDate,
) -> Result<Vec<mcbtodo_domain::ReviewItem>> {
    let mut result = Vec::new();
    let mut observed = None;
    loop {
        let offset = u32::try_from(result.len())?;
        let Response::Daily(page) = super::send_command(
            paths,
            Request::Daily {
                query: DailyQuery::Review { date: Some(date) },
                offset,
                version: observed.map(|(v, _)| v),
                limit: 50,
            },
        )?
        else {
            bail!("Unexpected review response")
        };
        let DailyResult::Review { date: day, items } = page.data else {
            bail!("Unexpected review page")
        };
        let key = (page.version, page.total);
        ensure!(
            day == date && observed.get_or_insert(key) == &key && items.len() <= 50,
            "Review changed, reload"
        );
        let end = offset
            .checked_add(items.len() as u32)
            .ok_or_else(|| anyhow::anyhow!("Invalid review length"))?;
        ensure!(
            end <= page.total
                && page.next_offset == (end < page.total).then_some(end)
                && (end == page.total || end > offset),
            "Incomplete review"
        );
        result.extend(items);
        if end == page.total {
            return Ok(result);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyDetails {
    pub item: WorkSummary,
    pub revision: String,
    pub blocks: Vec<mcbtodo_domain::TimeBlock>,
    /// Unfinished first, stable UUID order within either group.
    pub prerequisites: Vec<WorkSummary>,
    pub dependents: Vec<WorkSummary>,
}

impl DependencyDetails {
    #[cfg(feature = "markdown-local")]
    pub fn local(vault: &Vault, id: Id) -> Result<Self> {
        let graph = vault.task_graph();
        let Some(incoming) = graph.prerequisites(id) else {
            bail!("Select a work unit to inspect dependencies");
        };
        let summary = |id: &Id| mcbtodo_application::work_summary(vault, *id);
        Self {
            item: summary(&id),
            revision: vault.revision(id).unwrap().digest(),
            blocks: vault.work_unit(id).unwrap().data.time_blocks.clone(),
            prerequisites: incoming.iter().map(summary).collect(),
            dependents: graph.dependents(id).iter().map(summary).collect(),
        }
        .finish()
    }

    fn finish(mut self) -> Result<Self> {
        self.prerequisites
            .sort_by_key(|p| p.status == WorkUnitStatus::Completed);
        ensure!(
            self.item.blocked == (self.blockers() > 0),
            "Inconsistent dependency state"
        );
        Ok(self)
    }

    pub fn blockers(&self) -> usize {
        self.prerequisites
            .partition_point(|p| p.status != WorkUnitStatus::Completed)
    }
}

/// The first two rows suffice to distinguish no block, one, and many.
/// Never traverse a large dependency neighborhood to obtain a write token.
pub fn edit_target(
    paths: &WorkspacePaths,
    id: Id,
) -> Result<(WorkSummary, String, Vec<mcbtodo_domain::TimeBlock>)> {
    let Response::Daily(page) = super::send_command(
        paths,
        Request::Daily {
            query: DailyQuery::Show {
                target: id.to_string(),
            },
            version: None,
            offset: 0,
            limit: 2,
        },
    )?
    else {
        bail!("Unexpected edit lookup")
    };
    let DailyResult::Show {
        item,
        revision,
        blocks,
        ..
    } = page.data
    else {
        bail!("Unexpected edit page")
    };
    ensure!(item.id == id && blocks.len() <= 2, "Invalid edit lookup");
    Ok((item, revision, blocks))
}

/// Fetch every direct edge, including those outside the current calendar window.
/// The daily observation and the graph display version are independent. Never
/// graft these summaries onto a previously cached list of edges.
pub fn dependency_details(paths: &WorkspacePaths, id: Id) -> Result<DependencyDetails> {
    const LIMIT: u16 = 100;
    let mut result: Option<DependencyDetails> = None;
    let mut cursor = None;
    let mut offset = 0;
    loop {
        let Response::Daily(page) = super::send_command(
            paths,
            Request::Daily {
                query: DailyQuery::Show {
                    target: id.to_string(),
                },
                version: cursor.as_ref().map(|(version, _, _)| *version),
                offset,
                limit: LIMIT,
            },
        )?
        else {
            bail!("Unexpected response to dependency query");
        };
        let rows = page.data.rows();
        let DailyResult::Show {
            item,
            revision,
            blocks,
            prerequisites,
            dependents,
            ..
        } = page.data
        else {
            bail!("Unexpected dependency page");
        };
        ensure!(
            item.id == id
                && rows <= usize::from(LIMIT)
                && offset.checked_add(rows as u32) == Some(page.next_offset.unwrap_or(page.total))
                && page
                    .next_offset
                    .is_none_or(|next| next > offset && next < page.total),
            "Invalid dependency page"
        );
        let identity = (page.version, page.total, revision.clone());
        if let Some(previous) = &cursor {
            ensure!(*previous == identity, "Dependencies changed during lookup");
        }
        cursor = Some(identity);
        let details = result.get_or_insert_with(|| DependencyDetails {
            item: item.clone(),
            revision,
            blocks: Vec::new(),
            prerequisites: Vec::new(),
            dependents: Vec::new(),
        });
        ensure!(item == details.item, "Work item changed during lookup");
        details.blocks.extend(blocks);
        details.prerequisites.extend(prerequisites);
        details.dependents.extend(dependents);
        let Some(next) = page.next_offset else {
            return result.unwrap().finish();
        };
        offset = next;
    }
}
