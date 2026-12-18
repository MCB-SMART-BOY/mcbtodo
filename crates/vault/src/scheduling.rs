#[cfg(unix)]
use std::{fs, io, path::Path};

#[cfg(unix)]
use anyhow::{Context, Result};
use mcbtodo_domain::{
    Id,
    scheduling::{NonBusyTemporalMarker, ScheduleSnapshot, StandaloneTimeBlock, WorkSchedule},
    time::{Deadline, Span},
};
use serde::{Deserialize, Serialize};

use crate::{Document, Vault};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkScheduleRecord {
    pub id: Id,
    pub schedule: WorkSchedule,
}

#[cfg(unix)]
pub(super) fn block_directory_identity(root: &Path) -> Result<Option<(u64, u64)>> {
    use std::os::unix::fs::MetadataExt;
    let path = root.join("time-blocks");
    match fs::symlink_metadata(&path) {
        Ok(metadata) => Ok(Some((metadata.dev(), metadata.ino()))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("inspecting {}", path.display())),
    }
}

impl Vault {
    pub fn work_schedule(&self) -> Option<&Document<WorkScheduleRecord>> {
        self.work_schedule.as_ref()
    }

    pub fn standalone_time_blocks(&self) -> impl Iterator<Item = &Document<StandaloneTimeBlock>> {
        self.time_blocks.values()
    }

    /// Projects native and historical scheduling sources from one validated read.
    /// Without a configured schedule there are no declared working windows.
    pub fn schedule_snapshot(&self) -> ScheduleSnapshot {
        let mut snapshot = ScheduleSnapshot::new(
            self.work_schedule
                .as_ref()
                .map(|doc| doc.data.schedule.clone())
                .unwrap_or_else(|| WorkSchedule::new(self.timezone)),
        );
        snapshot.calendar_events = self.events.values().map(|doc| (&doc.data).into()).collect();
        snapshot.standalone_blocks = self
            .time_blocks
            .values()
            .map(|doc| doc.data.clone())
            .collect();
        for doc in self.projects.values() {
            append_markers(
                &mut snapshot,
                doc.data.id,
                doc.data.active_period,
                doc.data.deadline,
            );
        }
        for doc in self.tasks.values() {
            let task = &doc.data;
            append_markers(&mut snapshot, task.id, task.active_period, task.deadline);
            if let Some(occurrence) = task.occurrence {
                snapshot
                    .non_busy_markers
                    .push(NonBusyTemporalMarker::ScheduledDate {
                        owner_id: task.id,
                        date: occurrence.date,
                    });
            }
        }
        for doc in self.units.values() {
            let unit = &doc.data;
            append_markers(&mut snapshot, unit.id, None, unit.deadline);
            for (index, block) in unit.time_blocks.iter().enumerate() {
                snapshot = snapshot.with_embedded_block(unit.id, index, block.clone());
            }
        }
        for doc in self.work_items.values() {
            let item = &doc.data;
            append_markers(&mut snapshot, item.id, item.active_period, item.deadline);
            if let Some(span) = item.planned_time {
                snapshot = snapshot.with_planned_time(item.id, span);
            }
            for (index, block) in item.time_blocks.iter().enumerate() {
                snapshot = snapshot.with_embedded_block(item.id, index, block.clone());
            }
        }
        snapshot
    }
}

fn append_markers(
    snapshot: &mut ScheduleSnapshot,
    owner_id: Id,
    active_period: Option<Span>,
    deadline: Option<Deadline>,
) {
    if let Some(span) = active_period {
        snapshot
            .non_busy_markers
            .push(NonBusyTemporalMarker::ActivePeriod { owner_id, span });
    }
    if let Some(deadline) = deadline {
        snapshot
            .non_busy_markers
            .push(NonBusyTemporalMarker::Deadline { owner_id, deadline });
    }
}
