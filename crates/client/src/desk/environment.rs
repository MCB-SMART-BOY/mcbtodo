//! Inventory and structural edits live on the same resident as the desk.
use super::*;
use mcbtodo_domain::workspace::Cursor;
pub use mcbtodo_domain::workspace::service::Environment;

pub fn new_id() -> Id {
    Id::new_v4()
}

/// One change to the inventory observed at the specified cursor. Creation
/// of a Markdown description and its link is a single transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResourceEdit {
    Child {
        home: Id,
        name: String,
    },
    Rename {
        id: Id,
        name: String,
    },
    Create {
        home: Id,
        markdown: bool,
        text: String,
    },
    Revise {
        home: Id,
        id: Id,
        media: String,
        text: String,
    },
    Link {
        item: Id,
        resource: Id,
    },
    Unlink {
        id: Id,
    },
    Extract {
        id: Id,
        revision: Id,
        title: String,
    },
    Collect {
        scope: Id,
        item: Id,
    },
    Remove {
        scope: Id,
        item: Id,
    },
    Move {
        id: Id,
        home: Id,
    },
}

impl Desk {
    pub fn edit_resource(&mut self, base: Cursor, edit: ResourceEdit) -> Result<()> {
        use ResourceEdit::*;
        let action = match edit {
            Child { home, name } => Action::Scope {
                id: new_id(),
                home,
                name,
                project: None,
            },
            Rename { id, name } => return self.rename_scope(base, id, name),
            Create {
                home,
                markdown,
                text,
            } => {
                let id = new_id();
                let media = if markdown {
                    "text/markdown"
                } else {
                    "text/plain"
                }
                .into();
                let mut actions = vec![Action::Put {
                    id,
                    home,
                    media,
                    text,
                }];
                if markdown {
                    actions.push(Action::Link {
                        id: new_id(),
                        item: home,
                        resource: id,
                    });
                }
                return self.manage_at(base, actions);
            }
            Revise {
                id,
                home,
                media,
                text,
            } => Action::Put {
                id,
                home,
                media,
                text,
            },
            Link { item, resource } => Action::Link {
                id: new_id(),
                item,
                resource,
            },
            Unlink { id } => return self.unlink(base, id),
            Extract {
                id,
                revision,
                title,
            } => return self.work_from_note(base, id, revision, title),
            Collect { scope, item } => Action::Collect { scope, item },
            Remove { scope, item } => Action::Remove { scope, item },
            Move { id, home } => Action::Move { id, home },
        };
        self.manage_at(base, vec![action])
    }

    /// One self-consistent metadata view. Bodies are read by exact revision.
    pub fn environment(&self) -> Result<Environment> {
        self.environment_if_current()?
            .context("工作区已更新，请刷新后重试")
    }

    /// A concurrent commit can reach the inventory before the board poll.
    /// Return no inventory in that case. Never suppress a failed request.
    pub fn environment_if_current(&self) -> Result<Option<Environment>> {
        let view = self.sdk_session()?.inventory(self.zone, self.view.date)?;
        let shown = &self.view.cursor;
        if view.cursor.seq > shown.seq
            && view.cursor.root == shown.root
            && view.cursor.epoch == shown.epoch
        {
            return Ok(None);
        }
        ensure!(
            view.cursor == *shown && view.date == self.view.date,
            "工作区版本或日期不一致，请重新打开"
        );
        Ok(Some(view))
    }

    pub fn read_resource(&self, id: Id, revision: Id) -> Result<String> {
        if self.access.scope().is_some() {
            // A grant for scope notes is not authority to read arbitrary
            // resources or older revisions. Retain the shared byte budget.
            let notes = self.scope_notes()?;
            return notes
                .notes
                .into_iter()
                .find(|n| n.resource == id && n.revision == revision)
                .context("文档不可见或版本已变化")?
                .text
                .context("文档超过范围笔记的读取上限");
        }
        self.sdk_session()?.owner_revision(id, revision)
    }

    pub fn manage(&mut self, actions: Vec<Action>) -> Result<()> {
        self.manage_at(self.view.cursor.clone(), actions)
    }

    /// Keep the original cursor while editing, even if the live board has
    /// advanced in the meantime. Never rebase a document onto another author.
    pub fn manage_at(&mut self, base: Cursor, actions: Vec<Action>) -> Result<()> {
        self.manage_edit(base, Management::Batch(actions))
    }

    pub fn rename_scope(&mut self, base: Cursor, id: Id, name: String) -> Result<()> {
        self.manage_edit(base, Management::RenameScope { id, name })
    }

    /// Only remove the description link itself. Neither endpoint is deleted.
    pub fn unlink(&mut self, base: Cursor, id: Id) -> Result<()> {
        self.manage_edit(base, Management::Unlink { id })
    }
}
