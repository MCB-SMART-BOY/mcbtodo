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
        /// None requires this address to be unused, even after a refresh.
        expected_revision: Option<Id>,
        home: Id,
        id: Id,
        media: String,
        text: String,
    },
    Link {
        item: Id,
        resource: Id,
    },
    Cite {
        item: Id,
        address: crate::vault::Address,
        replace: Option<Id>,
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
                expected_revision,
                id,
                home,
                media,
                text,
            } => {
                ensure!(
                    home == self.scope
                        && base.root == self.view.cursor.root
                        && base.epoch == self.view.cursor.epoch,
                    "范围或工作区已变化，请保留草稿并重新核对"
                );
                self.check_write_ready()?;
                // The board can be behind a concurrent writer. Recheck the
                // revision (or absence) before assembling one fresh CAS.
                self.refresh()?;
                let env = self.environment()?;
                ensure!(
                    env.editable
                        && env.scopes.iter().any(|s| s.id == home)
                        && (base == env.cursor || base.seq < env.cursor.seq),
                    "无法核对文档或编辑权限，请保留草稿"
                );
                let current = env.resources.iter().find(|r| r.id == id);
                ensure!(
                    match current {
                        Some(r) =>
                            r.home == home
                                && r.media == media
                                && Some(r.revision) == expected_revision,
                        None => expected_revision.is_none(),
                    },
                    "文档已变化，请保留草稿并重新核对"
                );
                return self.manage_at(
                    env.cursor,
                    vec![Action::Put {
                        id,
                        home,
                        media,
                        text,
                    }],
                );
            }
            Link { item, resource } => Action::Link {
                id: new_id(),
                item,
                resource,
            },
            Cite {
                item,
                address,
                replace,
            } => {
                let crate::vault::Address { target, binding } = address;
                let id = new_id();
                if let Some(previous) = replace {
                    let current = self.environment()?;
                    ensure!(
                        current.cursor == base
                            && current.relations.iter().any(|r| r.id == previous
                                && r.source == item
                                && r.binding.is_some()),
                        "待替换的引用或所在对象已经变化"
                    );
                    return self.manage_edit(
                        base,
                        Management::ReplaceCitation {
                            id: previous,
                            replacement: id,
                            target,
                            binding,
                        },
                    );
                }
                Action::Cite {
                    id,
                    item,
                    target,
                    binding,
                }
            }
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
        self.sdk_session()?.resource_text(id, revision)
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

/// A single authorized source. The visitor can retain an excerpt rather than
/// keeping all of the workspace's text in a window or a local search index.
pub enum Material<'a> {
    Document {
        id: Id,
        title: Option<&'a str>,
        text: Option<&'a str>,
    },
    Plan(&'a DayPlan),
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Coverage {
    pub documents: usize,
    pub bodies: usize,
    pub omitted: usize,
    pub plans: usize,
    pub skipped_plans: usize,
    pub notes_denied: bool,
}

/// Membership in the current directory only narrows an authorized inventory.
pub fn visible_documents(env: &Environment, scope: Id) -> Vec<Id> {
    use mcbtodo_domain::workspace::RelationKind;
    let linked = env
        .members
        .iter()
        .filter(|m| m.scope == scope)
        .map(|m| m.item)
        .chain(
            env.relations
                .iter()
                .filter(|r| r.source == scope && r.kind == RelationKind::Describes)
                .map(|r| r.target),
        )
        .collect::<std::collections::BTreeSet<_>>();
    env.resources
        .iter()
        .filter(|r| r.home == scope || linked.contains(&r.id))
        .map(|r| r.id)
        .collect()
}

impl Desk {
    /// Read current revisions one at a time. Discard all temporary results on
    /// error, including a changed cursor, principal, or cancelled request.
    /// Unlike an explicit /notes read this projection is never model input.
    pub fn scan_materials(
        &self,
        cancelled: impl Fn() -> bool,
        mut visit: impl FnMut(Material<'_>),
    ) -> Result<(Environment, Coverage)> {
        let env = self.environment()?;
        let fresh = || -> Result<_> {
            let info = self.identity()?;
            ensure!(
                info.cursor == env.cursor
                    && info.scope == self.scope
                    && info.user.owner == env.editable,
                "工作区或权限已变化，请重新查找"
            );
            Ok(info)
        };
        let identity = fresh()?;
        let mut covered = Coverage::default();
        let notes = if env.editable {
            None
        } else if identity.rights.contains(&Right::Notes) {
            let notes = self.scope_notes()?;
            ensure!(notes.cursor == env.cursor, "范围资料已更新，请重新查找");
            covered.omitted = notes.omitted;
            Some(notes)
        } else {
            covered.notes_denied = true;
            None
        };
        let ids = visible_documents(&env, self.scope)
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>();
        for doc in &env.resources {
            if !ids.contains(&doc.id) {
                continue;
            }
            ensure!(!cancelled(), "查找已取消");
            let text =
                if env.editable && matches!(doc.media.as_str(), "text/markdown" | "text/plain") {
                    self.read_resource(doc.id, doc.revision).ok()
                } else {
                    notes
                        .as_ref()
                        .and_then(|page| {
                            page.notes
                                .iter()
                                .find(|n| n.resource == doc.id && n.revision == doc.revision)
                        })
                        .and_then(|n| n.text.clone())
                };
            covered.documents += 1;
            covered.bodies += usize::from(text.is_some());
            visit(Material::Document {
                id: doc.id,
                title: env.labels.get(&doc.id).map(String::as_str),
                text: text.as_deref(),
            });
        }
        for summary in &self.plans {
            ensure!(!cancelled(), "查找已取消");
            match self.ask(PlanRequest::Show { id: summary.id }) {
                Ok(plan) => {
                    covered.plans += 1;
                    visit(Material::Plan(&plan));
                }
                Err(_) => covered.skipped_plans += 1,
            }
        }
        ensure!(
            !cancelled() && fresh()?.rights == identity.rights,
            "工作区或权限已变化，请重新查找"
        );
        Ok((env, covered))
    }
}
