use std::{fs, time::Instant};

use anyhow::Result;
use chrono_tz::UTC;
use mcbtodo_application::{
    MerosWorkUnitGraph, meros_graph::ViewUpdate, project_calendar, project_outline,
    project_reminders, project_work_unit_graph,
};
use mcbtodo_domain::{Id, time::DateSpan};
use mcbtodo_vault::{
    CaptureMode, Vault, VaultWatcher, WatchChange, projection::initialize_vault_id,
};
use tempfile::TempDir;

pub(crate) struct Partition {
    pub(crate) dir: TempDir,
    pub(crate) graph: MerosWorkUnitGraph,
    pub(crate) window: DateSpan,
    pub(crate) watcher: VaultWatcher,
}

impl Partition {
    pub(crate) fn fixture(index: usize, units: usize, graph: MerosWorkUnitGraph) -> Result<Self> {
        Self::with_dependencies(index, units, graph, |i| {
            if i > 2 {
                Id::from_u128(i / 2).to_string()
            } else {
                String::new()
            }
        })
    }

    pub(crate) fn with_dependencies(
        index: usize,
        units: usize,
        graph: MerosWorkUnitGraph,
        dependencies: impl Fn(u128) -> String,
    ) -> Result<Self> {
        let dir = tempfile::tempdir()?;
        initialize_vault_id(dir.path())?;
        let docs = dir.path().join("projects/test");
        fs::create_dir_all(docs.join("tasks"))?;
        fs::create_dir_all(docs.join("units"))?;
        let project = Id::from_u128(100_000);
        let task = Id::from_u128(100_001);
        fs::write(
            docs.join("project.md"),
            format!("---\nschema: mcbtodo.project/v1\nid: {project}\n---\n# Project {index}\n"),
        )?;
        fs::write(
            docs.join("tasks/test.md"),
            format!(
                "---\nschema: mcbtodo.task/v1\nid: {task}\nproject_id: {project}\n---\n# Task {index}\n"
            ),
        )?;
        for i in 1..=units as u128 {
            let id = Id::from_u128(i);
            let dep = dependencies(i);
            fs::write(
                docs.join(format!("units/{i}.md")),
                format!(
                    "---\nschema: mcbtodo.work-unit/v1\nid: {id}\nproject_id: {project}\nparent_task_id: {task}\nstatus: todo\ndeadline: null\ndepends_on: [{dep}]\n---\n# Unit {index}/{id}\n"
                ),
            )?;
        }
        let day = "2026-12-18".parse()?;
        Ok(Self {
            window: DateSpan::new(day, day)?,
            watcher: VaultWatcher::new(dir.path())?,
            dir,
            graph,
        })
    }

    pub(crate) fn read(&self, base: Option<Id>, mode: CaptureMode) -> Result<ViewUpdate> {
        Ok(self
            .graph
            .views(self.dir.path(), UTC, self.window, base, mode)?)
    }

    pub(crate) fn check(&self) -> Result<Id> {
        let full = self.read(None, CaptureMode::Verify)?;
        let vault = Vault::load(self.dir.path(), UTC)?;
        assert_eq!(full.base, None);
        assert!(
            full.graph.into_iter().eq(project_work_unit_graph(&vault)
                .nodes
                .into_iter()
                .enumerate())
        );
        assert!(
            full.outline
                .into_iter()
                .eq(project_outline(&vault).into_iter().enumerate())
        );
        assert_eq!(full.calendar, Some(project_calendar(&vault, self.window)?));
        assert_eq!(full.reminders, Some(project_reminders(&vault)));
        Ok(full.version)
    }
}
mod completion_stages;
mod many;
pub(crate) use completion_stages::run_case;
pub(crate) use many::case;
