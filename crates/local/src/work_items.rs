//! Adapt the terminal's local work item models to named SDK operations.
//! The service and the host both validate the selected targets.
use anyhow::{Context, Result, bail};
use chrono_tz::Tz;
use mcbtodo_application::{
    ProjectPlan,
    work_item_batch::{BatchCommit, Confirmation, Preview, Selection},
    work_query::{MAX_RESULT_BYTES, QueryResult},
};
use mcbtodo_client::daemon_client::{
    self, DependencyDetails, ProjectDates, WorkspacePaths, WriteFailure,
};
use mcbtodo_domain::Id;
use mcbtodo_vault::Vault;

pub fn query_work_items(
    paths: &WorkspacePaths,
    timezone: Tz,
    as_of: chrono::DateTime<chrono::Utc>,
    preset: Option<&str>,
    query_json: Option<&str>,
) -> Result<QueryResult> {
    let page = daemon_client::query_work_items(paths, timezone, as_of, preset, query_json)?;
    if serde_json::to_vec(&page)?.len() > MAX_RESULT_BYTES {
        bail!("daemon WorkItem query response exceeds the size limit");
    }
    let result: QueryResult = serde_json::from_value(page)?;
    if result.timezone != timezone || result.as_of != as_of {
        bail!("daemon WorkItem query response does not match the requested clock");
    }
    Ok(result)
}

pub fn create_planned_project(
    paths: &WorkspacePaths,
    id: Id,
    title: String,
    plan: ProjectPlan,
) -> Result<bool, WriteFailure> {
    let dates = match plan {
        ProjectPlan::ActivePeriod(span) => ProjectDates::ActivePeriod {
            start: span.start(),
            through: span.through(),
        },
        ProjectPlan::Deadline(due) => ProjectDates::Deadline { due },
    };
    daemon_client::create_planned_project(paths, id, title, dates)
}

pub fn preview_work_item_batch(paths: &WorkspacePaths, selection: Selection) -> Result<Preview> {
    let expected: Vec<_> = selection.ids().collect();
    let preview = daemon_client::preview_work_item_batch(paths, serde_json::to_value(&selection)?)?;
    let preview: Preview = serde_json::from_value(preview)?;
    anyhow::ensure!(
        preview.selection == selection && preview.review.rows.iter().map(|row| row.id).eq(expected),
        "Batch preview did not match the selection"
    );
    Ok(preview)
}

pub fn commit_work_item_batch(
    paths: &WorkspacePaths,
    approval: Confirmation,
) -> Result<BatchCommit> {
    let expected: Vec<_> = approval.selection.ids().collect();
    let confirmation = serde_json::to_value(approval)?;
    daemon_client::commit_work_item_batch(paths, confirmation, |receipt| {
        let receipt: BatchCommit = serde_json::from_value(receipt).ok()?;
        let matched = match &receipt {
            BatchCommit::Rejected { review, .. } => review
                .rows
                .iter()
                .map(|row| row.id)
                .eq(expected.iter().copied()),
            BatchCommit::Finished { outcomes } => outcomes
                .iter()
                .map(|(id, _)| *id)
                .eq(expected.iter().copied()),
        };
        matched.then_some(receipt)
    })
    .with_context(|| {
        format!(
            "Confirming WorkItems {}",
            expected
                .iter()
                .map(Id::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

pub fn dependency_details(vault: &Vault, id: Id) -> Result<DependencyDetails> {
    let graph = vault.task_graph();
    let Some(incoming) = graph.prerequisites(id) else {
        bail!("Select a work unit to inspect dependencies");
    };
    let summary = |id: &Id| mcbtodo_application::work_summary(vault, *id);
    DependencyDetails {
        item: summary(&id),
        revision: vault.revision(id).unwrap().digest(),
        blocks: vault.work_unit(id).unwrap().data.time_blocks.clone(),
        prerequisites: incoming.iter().map(summary).collect(),
        dependents: graph.dependents(id).iter().map(summary).collect(),
    }
    .finish()
}
