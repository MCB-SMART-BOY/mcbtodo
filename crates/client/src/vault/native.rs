//! Map the existing authenticated workspace protocol without relaxing its
//! handshake, inventing a second commit path or copying a scope's notes.
use super::*;
use crate::{Right, Session};
use anyhow::{Context, ensure};

impl Vault for Session {
    fn identity(&self) -> Result<VaultIdentity> {
        let me = Session::identity(self)?;
        Ok(VaultIdentity {
            vault: me.cursor().root().0,
            epoch: me.cursor().epoch().0,
        })
    }
    fn resolve(&self, address: &Address) -> Result<Resolution> {
        self.resolve_native(address)
    }
    fn operations(&self) -> Result<Operations<'_>> {
        let identity = self.identity()?;
        // The native handshake already requires Daily and Receipt. A scoped
        // ticket can only browse the same bounded notes it can reopen.
        let browse = identity.has(if identity.session().is_some() {
            Right::Notes
        } else {
            Right::Read
        });
        Ok(Operations {
            workspace_cursor: Some(identity.cursor().clone()),
            catalog: Ability::granted(browse, self),
            text: Ability::granted(browse, ()),
            daily: Ability::granted(identity.has(Right::Write), self),
            reconcile: Ability::granted(identity.has(Right::Read), self),
        })
    }
}

impl Session {
    /// Match the desk's ticket boundary, including management tickets.
    /// Never fall back from an omitted or changed note to an owner read.
    pub(crate) fn resource_text(&self, id: Id, revision: Id) -> Result<String> {
        if self.context.session.is_some() {
            return self
                .notes()?
                .notes
                .into_iter()
                .find(|n| n.resource == id && n.revision == revision)
                .context("文档不可见或版本已变化")?
                .text
                .context("文档超过范围笔记的读取上限");
        }
        self.owner_revision(id, revision)
    }

    pub(super) fn resource(
        &self,
        origin: &Cursor,
        home: crate::ScopeId,
        id: Id,
        revision: Id,
        label: String,
        media: String,
    ) -> Resource {
        let selection = Selection::Revision {
            origin: origin.clone(),
            home,
            id,
            revision,
        };
        let session = self.clone();
        Resource::new(selection, label, media, move || {
            session.resource_text(id, revision)
        })
    }
}

impl Catalog for Session {
    fn resources(&self, page: Page) -> Result<ResourcePage> {
        let (cursor, resources, count, omitted) = if self.context.session.is_some() {
            let view = self.notes()?;
            let cursor = self.cursor(view.cursor, None)?;
            let count = view.notes.len();
            let resources = view
                .notes
                .into_iter()
                .skip(page.offset)
                .take(page.limit)
                .map(|n| {
                    self.resource(
                        &cursor,
                        self.scope(),
                        n.resource,
                        n.revision,
                        n.resource.to_string(),
                        "text/markdown".into(),
                    )
                })
                .collect();
            (cursor, resources, count, view.omitted)
        } else {
            // The day parameter affects the inventory's "today" item set
            // only. This catalog consumes just the resource projection.
            let view = self.inventory(TimeZone::UTC, crate::Utc::now().date_naive())?;
            let cursor = self.cursor(view.cursor, None)?;
            let count = view.resources.len();
            let resources = view
                .resources
                .into_iter()
                .skip(page.offset)
                .take(page.limit)
                .map(|r| {
                    let label = view
                        .labels
                        .get(&r.id)
                        .cloned()
                        .unwrap_or_else(|| r.id.to_string());
                    self.resource(
                        &cursor,
                        crate::ScopeId(r.home),
                        r.id,
                        r.revision,
                        label,
                        r.media,
                    )
                })
                .collect();
            (cursor, resources, count, 0)
        };
        ensure!(page.offset <= count, ClientError::Conflict);
        let next = page.next(
            count.saturating_sub(page.offset).min(page.limit),
            page.offset + page.limit < count,
        )?;
        Ok(ResourcePage {
            position: Position::Workspace(cursor),
            resources,
            next,
            omitted,
        })
    }
}

impl DailyWriter for Session {
    fn prepare_daily(
        &self,
        base: &Cursor,
        zone: TimeZone,
        actions: Vec<DailyAction>,
    ) -> Result<PreparedDaily, ClientError> {
        Session::prepare_daily(self, base, zone, actions)
    }
    fn preview(&self, work: &PreparedDaily) -> Result<DailyReview, ClientError> {
        Session::preview(self, work)
    }
    fn submit(&self, work: &PreparedDaily) -> SubmitOutcome {
        Session::submit(self, work)
    }
    fn confirm(&self, review: &DailyReview) -> SubmitOutcome {
        Session::confirm(self, review)
    }
}

impl Reconcile for Session {
    fn reconcile(&self, pending: &Pending) -> Result<Receipt, ClientError> {
        Session::reconcile(self, pending)
    }
}
