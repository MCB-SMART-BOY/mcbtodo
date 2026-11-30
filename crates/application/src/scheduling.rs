//! Shared scheduling queries and explicit reviewed writes.

use anyhow::Result;
use mcbtodo_domain::{
    Id,
    scheduling::{
        AvailabilityQuery, AvailabilityReport, ExpandedTimeBlock, NonBusyTemporalMarker,
        StandaloneTimeBlock, WorkSchedule,
    },
};
use mcbtodo_vault::{PersistedDocument, Vault, VaultStore, WriteError};
use serde::Serialize;

use crate::{VaultCommands, VaultQueries};

pub use mcbtodo_vault::{ScheduleBlockChange, ScheduleDraft, ScheduleReview, WorkScheduleRecord};

#[derive(Debug, Serialize)]
pub struct SchedulingAvailability {
    pub work_schedule: Option<WorkScheduleView>,
    pub availability: AvailabilityReport,
    pub total_available_minutes: i64,
    pub non_busy_markers: Vec<NonBusyTemporalMarker>,
}

#[derive(Debug, Serialize)]
pub struct WorkScheduleView {
    pub id: Id,
    pub revision: String,
    pub schedule: WorkSchedule,
}

#[derive(Debug, Serialize)]
pub struct TimeBlockView {
    pub block: StandaloneTimeBlock,
    pub title: String,
    pub revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occurrences: Option<Vec<ExpandedTimeBlock>>,
}

/// Reuse a validated snapshot supplied by the Runtime or read it locally via
/// `VaultQueries`. Both routes project the same occupancy inputs.
pub fn availability_in_snapshot(
    vault: &Vault,
    query: &AvailabilityQuery,
) -> Result<SchedulingAvailability> {
    let snapshot = vault.schedule_snapshot();
    let availability = snapshot.availability(query)?;
    Ok(SchedulingAvailability {
        work_schedule: work_schedule_in_snapshot(vault),
        total_available_minutes: availability.total_available_minutes(),
        availability,
        non_busy_markers: snapshot.non_busy_markers,
    })
}

pub fn work_schedule_in_snapshot(vault: &Vault) -> Option<WorkScheduleView> {
    let doc = vault.work_schedule()?;
    let id = doc.data.id;
    Some(WorkScheduleView {
        id,
        revision: crate::revision_digest(vault, id),
        schedule: doc.data.schedule.clone(),
    })
}

pub fn time_blocks_in_snapshot(
    vault: &Vault,
    target: Option<Id>,
    window: Option<&AvailabilityQuery>,
) -> Result<Vec<TimeBlockView>> {
    if let Some(id) = target {
        anyhow::ensure!(
            vault.work_item_row(id).is_some(),
            "WorkItem {id} was not found"
        );
    }
    vault
        .standalone_time_blocks()
        .filter(|doc| target.is_none_or(|id| doc.data.target() == Some(id)))
        .map(|doc| {
            let occurrences = window
                .map(|query| doc.data.expand_in_window(query.window()))
                .transpose()?;
            Ok(TimeBlockView {
                block: doc.data.clone(),
                title: doc.title.clone(),
                revision: crate::revision_digest(vault, doc.data.id()),
                occurrences,
            })
        })
        .collect()
}

impl VaultQueries {
    pub fn scheduling_availability(
        &self,
        query: &AvailabilityQuery,
    ) -> Result<SchedulingAvailability> {
        availability_in_snapshot(&self.snapshot()?, query)
    }

    pub fn work_schedule(&self) -> Result<Option<WorkScheduleView>> {
        Ok(work_schedule_in_snapshot(&self.snapshot()?))
    }

    pub fn time_blocks(
        &self,
        target: Option<Id>,
        window: Option<&AvailabilityQuery>,
    ) -> Result<Vec<TimeBlockView>> {
        time_blocks_in_snapshot(&self.snapshot()?, target, window)
    }
}

impl VaultCommands {
    pub fn set_work_schedule(
        &self,
        record: &WorkScheduleRecord,
        expected_revision: Option<&str>,
    ) -> Result<PersistedDocument, WriteError> {
        VaultStore::new(&self.root, self.timezone).set_work_schedule(record, expected_revision)
    }

    pub fn review_schedule(&self, draft: ScheduleDraft) -> Result<ScheduleReview, WriteError> {
        VaultStore::new(&self.root, self.timezone).review_schedule(draft)
    }

    /// Invoke after an operator's approval. The reviewed request and its exact
    /// UUIDs are rechecked and published together under the Vault writer lock.
    pub fn commit_approved_schedule(
        &self,
        review: ScheduleReview,
        nonblocking: bool,
    ) -> Result<Vec<PersistedDocument>, WriteError> {
        VaultStore::new(&self.root, self.timezone).commit_schedule(review, nonblocking)
    }
}
