//! Creates live only in draft rows until approval. Withdrawal is derived
//! from the applied record, never accepted as an arbitrary delete command.
use super::*;
use crate::planning::PlanIssueReason;
use crate::{
    Edit,
    planning::PlanStatus::{Applied, Draft, Undone},
};
use std::collections::btree_map::Entry;

impl Proposal {
    fn creations(&self) -> impl Iterator<Item = Id> + '_ {
        self.plan
            .rows
            .iter()
            .filter_map(|r| (r.selected && matches!(r.edit, Edit::Create { .. })).then_some(r.id))
    }

    fn check_creations(&self, actions: &[Action]) -> Valid<()> {
        let mut keys = BTreeMap::new();
        let mut rows = BTreeMap::new();
        for row in &self.plan.rows {
            if row.selected
                && let Edit::Create {
                    key,
                    title,
                    requires,
                } = &row.edit
            {
                check(
                    keys.insert(key.as_str(), row.id).is_none()
                        && rows.insert(row.id, (title, requires)).is_none(),
                    "duplicate creation in plan",
                )?;
            }
        }
        for a in actions {
            if let Action::Add {
                id,
                home,
                title,
                requires,
            } = a
            {
                let (expected, deps) = rows
                    .remove(id)
                    .ok_or(Invalid::Rule("unselected creation"))?;
                check(
                    *home == self.scope && title == expected && requires.len() == deps.len(),
                    "creation differs from selected row",
                )?;
                for (dep, target) in deps.iter().zip(requires) {
                    let resolved = match dep.strip_prefix('@') {
                        Some(key) => keys.get(key).copied(),
                        None => dep.parse().ok(),
                    };
                    check(
                        resolved == Some(*target),
                        "unresolved or changed prerequisite",
                    )?;
                }
            }
        }
        check(rows.is_empty(), "missing selected creation")
    }

    fn references(&self, ids: &BTreeSet<Id>) -> bool {
        let refers = |key: &str| key.parse::<Id>().is_ok_and(|id| ids.contains(&id));
        self.plan.rows.iter().any(|r| {
            r.selected
                && (ids.contains(&r.id)
                    || match &r.edit {
                        Edit::Create { requires, .. } => requires.iter().any(|key| refers(key)),
                        Edit::Dependency { prerequisite, .. } => refers(prerequisite),
                        _ => false,
                    })
        })
    }
}

impl Facts {
    /// Check against the pre-commit facts before replay can obscure a
    /// missing creation, a stale edge identity or an external reference.
    pub fn check_withdrawals(&self, changes: &[Change], receipt: &Receipt) -> Valid<()> {
        if let Some(access::Effect::Withdrawn {
            item,
            home,
            dependencies,
        }) = &receipt.effect
        {
            return check(
                changes == self.withdraw_creation(*item, *home, dependencies)?,
                "invalid direct withdrawal",
            );
        }
        let Some(Change::Proposal(record)) = changes.last() else {
            return check(
                !changes.iter().any(|c| matches!(c, Change::RemovedItem(_))),
                "unexpected removal",
            );
        };
        let expected = if record.plan.status == Undone {
            let prior = self
                .proposals
                .get(&record.plan.id)
                .filter(|p| p.plan.status == Applied)
                .ok_or(Invalid::Rule("missing approval"))?;
            check(
                receipt.effect
                    == Some(access::Effect::Plan {
                        id: record.plan.id,
                        status: Undone,
                    }),
                "unrelated withdrawal",
            )?;
            self.withdrawals(prior)?
        } else {
            vec![]
        };
        check(
            changes
                .strip_prefix(expected.as_slice())
                .is_some_and(|rest| !rest.iter().any(|c| matches!(c, Change::RemovedItem(_)))),
            "withdrawal differs from approved creations",
        )
    }

    // Only remove items and outgoing dependencies actually created together.
    // Facts are checked before any inverse changes can mask new references.
    fn withdrawals(&self, applied: &Proposal) -> Valid<Vec<Change>> {
        let ids: BTreeSet<_> = applied.creations().collect();
        check(
            ids.iter().all(|id| applied.revisions.get(id) == Some(&1)),
            PlanIssueReason::CreatedChanged,
        )?;
        self.withdraw(
            ids,
            applied.scope,
            Some(applied.plan.id),
            applied.edges.iter().copied().collect(),
        )
    }

    pub(super) fn withdraw_creation(
        &self,
        item: Id,
        home: Id,
        dependencies: &[(Id, Id)],
    ) -> Valid<Vec<Change>> {
        let edges = dependencies
            .iter()
            .map(|&(target, relation)| (item, target, Some(relation)))
            .collect();
        let changes = self.withdraw(BTreeSet::from([item]), home, None, edges)?;
        check(
            changes.len() == dependencies.len() + 1,
            "created dependencies changed since commit",
        )?;
        Ok(changes)
    }

    fn withdraw(
        &self,
        ids: BTreeSet<Id>,
        scope: Id,
        origin: Option<Id>,
        edges: BTreeSet<(Id, Id, Option<Id>)>,
    ) -> Valid<Vec<Change>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        check(
            !self.events.iter().any(|e| ids.contains(&e.item)),
            PlanIssueReason::CreatedHistory,
        )?;
        // Draft-only permission cannot lock another user's work. An
        // obsolete draft is revalidated on the next review.
        check(
            !self.proposals.values().any(|p| {
                Some(p.plan.id) != origin && p.plan.status == Applied && p.references(&ids)
            }),
            PlanIssueReason::CreatedReferenced,
        )?;
        let mut changes = vec![];
        let mut removing = ids.clone();
        for rel in self.relations.values() {
            if ids.contains(&rel.source) || (rel.binding.is_none() && ids.contains(&rel.target)) {
                check(
                    rel.kind == RelationKind::Requires
                        && ids.contains(&rel.source)
                        && edges.contains(&(rel.source, rel.target, Some(rel.id))),
                    PlanIssueReason::CreatedRelations,
                )?;
                removing.insert(rel.id);
                changes.push(Change::RemovedRelation(rel.clone()));
            }
        }
        check(
            !self.members.iter().any(|m| removing.contains(&m.item)),
            PlanIssueReason::CreatedCollected,
        )?;
        for id in ids {
            let work = self
                .items
                .get(&id)
                .ok_or(Invalid::Rule("missing created work"))?;
            check(
                work.home == scope && work.rev == 1,
                PlanIssueReason::CreatedChanged,
            )?;
            changes.push(Change::RemovedItem(work.clone()));
        }
        Ok(changes)
    }
}

impl State {
    /// Check the exact stored inverse, including withdrawals implied by create
    /// rows. A preview neither allocates durable identities nor publishes edits.
    pub fn preview_undo(&self, head: &Cursor, record: &Proposal) -> Valid<()> {
        check(
            record.plan.status == Applied && self.proposal(record.plan.id) == Some(record),
            "not the current applied plan",
        )?;
        self.plan_inverse(&mut Plan::new(head, record.plan.id), record)
    }

    fn plan_inverse(&self, plan: &mut Plan, applied: &Proposal) -> Valid<()> {
        check(
            applied
                .revisions
                .iter()
                .all(|(id, rev)| self.item(*id).is_some_and(|w| w.rev == *rev)),
            PlanIssueReason::RevisionChanged,
        )?;
        for &(id, p, edge) in &applied.edges {
            // Older approvals can lack one or both revisions. Never infer the
            // approved revision from today's work when issuing a new inverse.
            check(
                applied.revisions.contains_key(&id) && applied.revisions.contains_key(&p),
                "missing dependency revisions at approval. Review a new plan",
            )?;
            check(
                self.requirement(id, p) == edge,
                PlanIssueReason::RevisionChanged,
            )?;
        }
        let removals = self.facts.withdrawals(applied)?;
        check(
            !applied.undo.is_empty() || !removals.is_empty(),
            "empty plan inverse",
        )?;
        self.edit(plan, &applied.undo, &BTreeMap::new(), removals)
    }

    /// Generate the same bounded projection used by scope_notes, without
    /// rereading note bodies or relying on the caller's revision claims.
    pub fn note_basis(&self, scope: Id) -> Option<crate::planning::PlanBasis> {
        use super::service::{NOTE_BYTES, NOTE_LIMIT};
        use crate::planning::{NoteRevision, PlanBasis};
        let scope_revision = self.scope(scope)?.rev;
        let mut remaining = NOTE_BYTES;
        let mut all = self.scope_notes(scope);
        let notes = all
            .by_ref()
            .take(NOTE_LIMIT)
            .map(|(link, doc)| {
                let included = doc.len <= remaining;
                if included {
                    remaining -= doc.len;
                }
                NoteRevision {
                    link,
                    resource: doc.id,
                    revision: doc.revision,
                    included,
                }
            })
            .collect();
        Some(PlanBasis {
            scope,
            scope_revision,
            notes,
            omitted: all.count(),
        })
    }

    pub(super) fn plan_decision(
        &self,
        plan: &mut Plan,
        actions: &[Action],
        record: &Proposal,
    ) -> Valid<()> {
        let prior = self.proposal(record.plan.id);
        check(
            self.scope(record.scope).is_some() && prior.is_none_or(|p| p.scope == record.scope),
            "invalid plan scope",
        )?;
        check(
            !record.plan.id.is_nil() && record.seq == plan.receipt.cursor.seq + 1,
            "invalid plan identity or sequence",
        )?;
        check(
            prior.is_none_or(|p| p.plan.basis == record.plan.basis),
            "plan material binding changed",
        )?;
        if record.plan.status != Undone
            && let Some(basis) = &record.plan.basis
        {
            check(
                self.note_basis(record.scope).as_ref() == Some(basis),
                "stale plan material",
            )?;
        }
        let mut record = Box::new(record.clone());
        if let Some(prev) = prior
            && record.plan.status != Draft
        {
            check(
                prev.plan.rows.len() == record.plan.rows.len()
                    && prev
                        .plan
                        .rows
                        .iter()
                        .zip(&record.plan.rows)
                        .all(|(a, b)| (a.id, a.selected, &a.edit) == (b.id, b.selected, &b.edit)),
                "selected plan changed",
            )?;
        }
        match record.plan.status {
            Draft => check(
                actions.is_empty() && prior.is_none_or(|p| p.plan.status == Draft),
                "invalid draft transition",
            )?,
            Applied => {
                let draft = prior
                    .filter(|p| p.plan.status == Draft)
                    .ok_or(Invalid::Rule("missing draft"))?;
                check(
                    !actions.is_empty()
                        && actions
                            .iter()
                            .all(|a| matches!(a, Action::Add { .. }) || self.plan_edit(a))
                        && record.undo.iter().all(|a| self.plan_edit(a)),
                    "invalid plan batch",
                )?;
                draft.check_creations(actions)?;
                self.edit(plan, actions, &BTreeMap::new(), vec![])?;
                // A preview had temporary IDs. Bind the actual after-images.
                record.revisions.clear();
                record.edges.clear();
                for change in &plan.changes {
                    match change {
                        Change::Item(w) => {
                            record.revisions.insert(w.id, w.rev);
                        }
                        Change::Relation(r) => record.edges.push((r.source, r.target, Some(r.id))),
                        Change::RemovedRelation(r) => record.edges.push((r.source, r.target, None)),
                        _ => return Err(Invalid::Rule("unexpected plan action")),
                    }
                }
                // Relations may precede their items in the batch. Prefer the
                // final revision of every created or edited endpoint.
                for id in record.edges.iter().flat_map(|&(a, b, _)| [a, b]) {
                    if let Entry::Vacant(entry) = record.revisions.entry(id) {
                        let item = self
                            .item(id)
                            .ok_or(Invalid::Rule("missing dependency endpoint"))?;
                        entry.insert(item.rev);
                    }
                }
            }
            Undone => {
                let applied = prior
                    .filter(|p| p.plan.status == Applied)
                    .ok_or(Invalid::Rule("missing approval"))?;
                check(actions == applied.undo, "changed plan inverse")?;
                self.plan_inverse(plan, applied)?;
            }
        }
        plan.receipt.effect = Some(access::Effect::Plan {
            id: record.plan.id,
            status: record.plan.status,
        });
        let change = Change::Proposal(record);
        if let Some(GraphChange::Rebuild(candidate)) = &mut plan.graph {
            candidate.facts.apply(&change);
        }
        plan.changes.push(change);
        Ok(())
    }

    fn plan_edit(&self, action: &Action) -> bool {
        match action {
            Action::Edit { id, .. }
            | Action::Due { id, .. }
            | Action::Schedule { id, .. }
            | Action::Segments { id, .. }
            | Action::Inbox { id, .. } => self.item(*id).is_some(),
            Action::Require {
                id, prerequisite, ..
            } => self.item(*id).is_some() && self.item(*prerequisite).is_some(),
            _ => false,
        }
    }
}
