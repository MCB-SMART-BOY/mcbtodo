use std::io::Read;

use super::*;

/// Workspace-relative, so a stopped workspace can be restored into another home.
#[derive(PartialEq, Eq)]
pub struct TaskEffectTarget {
    pub project_path: String,
    pub project_sha256: String,
    pub document_sha256: String,
}

pub enum TaskEffectEvent {
    /// The stage is durable, or the armed intent is being reconciled.
    Fence,
    BeforeVisible,
    AfterVisible,
}

pub enum TaskEffectObservation {
    Published,
    Reconciled,
}

impl VaultStore {
    pub fn plan_task_effect(&self, task: &Task, title: &str) -> Result<TaskEffectTarget> {
        let root = self.root.canonicalize()?;
        let vault = Vault::load(&root, self.timezone)?;
        let (project_path, revision) = project(&root, &vault, task.project_id)?;
        check_new_id(&vault, task.id)?;
        let source = task_source(task, title)?;
        Ok(TaskEffectTarget {
            project_path,
            project_sha256: revision.digest(),
            document_sha256: source.digest(),
        })
    }

    /// The callback must commit the attempt's publication fence before returning
    /// from `Fence`. The stage-to-task rename both consumes that witness and
    /// publishes the Task. The two names must never coexist after that rename.
    pub fn apply_task_effect(
        &self,
        task: &Task,
        title: &str,
        target: &TaskEffectTarget,
        armed: bool,
        mut checkpoint: impl FnMut(TaskEffectEvent) -> Result<()>,
    ) -> Result<TaskEffectObservation> {
        let (lock, vault) = self.locked_snapshot_with(try_lock)?;
        let (project_path, revision) = project(&lock.root, &vault, task.project_id)?;
        let project_file = lock.root.join(&project_path);
        let source = task_source(task, title)?;
        ensure!(
            project_path == target.project_path && source.digest() == target.document_sha256,
            "Task effect target or original document changed"
        );
        let parent = project_file
            .parent()
            .context("Task effect project has no directory")?;
        let directory = parent.join("tasks");
        if !armed {
            ensure!(
                revision.digest() == target.project_sha256,
                "Task effect project changed"
            );
            ensure_subdirectory(parent, &directory)?;
        }
        check_directory(&directory)?;
        let directory_fd = open_directory(&directory)?;
        let staged = directory.join(format!(".mcbtodo-effect-{}.stage", task.id));
        let destination = directory.join(format!("{}.md", task.id));
        let staged_present = exact_file(&staged, &source)?;
        let destination_present = exact_file(&destination, &source)?;

        if destination_present {
            ensure!(
                armed
                    && !staged_present
                    && vault
                        .tasks
                        .get(&task.id)
                        .is_some_and(|doc| doc.path == destination),
                "Task effect destination is not proven to be this publication"
            );
            checkpoint(TaskEffectEvent::Fence)?;
            // An interrupted rename might not have reached directory fsync.
            sync_directory(directory_fd)?;
            return Ok(TaskEffectObservation::Reconciled);
        }

        check_new_id(&vault, task.id)?;
        ensure!(
            !armed || staged_present,
            "Task effect stage and destination are both missing"
        );
        ensure!(
            revision.digest() == target.project_sha256,
            "Task effect project changed"
        );
        if !staged_present {
            let temp = stage(&directory, &source.0, None)?;
            rename_directory_noclobber(temp.path(), &staged)?;
        }
        // This also covers a crash after the stage rename and before fsync.
        sync_directory(open_directory(&directory)?)?;
        checkpoint(TaskEffectEvent::Fence)?;
        check_on_disk(&project_file, task.project_id, revision)?;
        ensure!(
            exact_file(&staged, &source)?,
            "Task effect stage disappeared"
        );
        checkpoint(TaskEffectEvent::BeforeVisible)?;
        rename_directory_noclobber(&staged, &destination)?;
        checkpoint(TaskEffectEvent::AfterVisible)?;
        sync_directory(directory_fd)?;
        ensure!(
            exact_file(&destination, &source)?,
            "Task effect destination disappeared"
        );
        Ok(TaskEffectObservation::Published)
    }
}

fn project<'a>(root: &Path, vault: &'a Vault, id: Id) -> Result<(String, &'a Revision)> {
    let doc = vault
        .projects
        .get(&id)
        .context("Task effect project is missing")?;
    let relative = doc
        .path
        .strip_prefix(root)?
        .to_str()
        .context("Task effect project path is not UTF-8")?;
    Ok((
        relative.to_owned(),
        vault
            .revision(id)
            .context("Task effect project has no revision")?,
    ))
}

fn task_source(task: &Task, title: &str) -> Result<Revision> {
    Ok(Revision::from_source(document::render(
        "mcbtodo.task/v1",
        task,
        title,
        "",
    )?))
}

/// Missing and conflicting are separate outcomes. Bound the comparison to the
/// exact source length, and refuse a symlink or a shared inode.
fn exact_file(path: &Path, expected: &Revision) -> Result<bool> {
    #[cfg(unix)]
    let opened = {
        use rustix::fs::{Mode, OFlags, open};
        open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .map(File::from)
        .map_err(io::Error::from)
    };
    #[cfg(not(unix))]
    let opened = File::open(path);
    let file = match opened {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err.into()),
    };
    let metadata = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            metadata.nlink() == 1,
            "Task effect path has additional links"
        );
    }
    let len = expected.0.len() as u64;
    ensure!(
        metadata.is_file() && metadata.len() == len,
        "Task effect file does not match its original size"
    );
    let mut actual = Vec::new();
    file.take(len + 1).read_to_end(&mut actual)?;
    ensure!(
        actual == expected.0.as_bytes(),
        "Task effect file differs from the original intent"
    );
    Ok(true)
}
