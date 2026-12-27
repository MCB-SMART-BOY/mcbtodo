//! A citation belongs to the local source. Its target is a qualified
//! identity, without a local row, content copy or permission to fetch it.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    Resource,
    WorkItem,
    Scope,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub vault: Id,
    pub epoch: Id,
    pub kind: TargetKind,
    /// None follows the object within this epoch. A pin is a lowercase
    /// SHA-256 commitment to the source version and its representation.
    #[serde(deserialize_with = "explicit_option")]
    pub pin: Option<String>,
}

impl Relation {
    /// Validate the endpoint namespace without looking up any remote object.
    pub fn validate_binding(&self, root: Id) -> Result<(), Invalid> {
        match (self.kind, &self.binding) {
            (RelationKind::Requires | RelationKind::Describes, None) => Ok(()),
            (RelationKind::Cites, Some(binding)) => check(
                !self.target.is_nil()
                    && !binding.vault.is_nil()
                    && binding.vault != root
                    && !binding.epoch.is_nil()
                    && binding.pin.as_ref().is_none_or(|pin| {
                        pin.len() == 64
                            && pin.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                    }),
                "invalid external citation binding",
            ),
            _ => Err(Invalid::Rule("relation kind and binding mismatch")),
        }
    }
}

impl Facts {
    /// Replay must also reject a retargeted or falsely removed edge that no
    /// longer exists at the end of the history. Only ownership can move.
    pub fn replay_relation(&mut self, change: &Change, root: Id) -> Result<(), Invalid> {
        match change {
            Change::Relation(row) => {
                row.validate_binding(root)?;
                let valid = match self.relations.get(&row.id) {
                    Some(old) => {
                        old.kind == row.kind
                            && old.source == row.source
                            && old.target == row.target
                            && old.binding == row.binding
                            && old.home != row.home
                            && old.rev.checked_add(1) == Some(row.rev)
                    }
                    None => self.available(row.id) && row.rev == 1,
                };
                check(valid, "invalid relation identity or revision")?;
            }
            Change::RemovedRelation(row) => {
                check(
                    self.relations.get(&row.id) == Some(row),
                    "relation removal differs from history",
                )?;
            }
            _ => return Err(Invalid::Rule("expected a relation change")),
        }
        self.apply(change);
        Ok(())
    }

    pub(super) fn cite(&mut self, id: Id, source: Id, target: Id, binding: &Binding) {
        self.relations.insert(
            id,
            Relation {
                id,
                // All homes are resolved against the final candidate.
                home: source,
                rev: 1,
                kind: RelationKind::Cites,
                source,
                target,
                binding: Some(binding.clone()),
            },
        );
    }
}

impl State {
    /// Check the final home, including mixed batches that move an item and
    /// attach a citation. Moving an existing edge follows its local source.
    pub(super) fn check_citations(
        &self,
        changes: &[Change],
        actor: Option<&Attribution>,
    ) -> Valid<()> {
        let mut edits = changes
            .iter()
            .filter_map(|change| match change {
                Change::Relation(r) if r.kind == RelationKind::Cites => Some((r, r.rev == 1)),
                Change::RemovedRelation(r) if r.kind == RelationKind::Cites => Some((r, true)),
                // Direct collection in its own home changes who can see the
                // citation. A new citation in this batch is covered above.
                Change::Membership { member, .. } => self
                    .facts
                    .relations
                    .get(&member.item)
                    .filter(|r| r.kind == RelationKind::Cites)
                    .map(|r| (r, r.home == member.scope)),
                _ => None,
            })
            .peekable();
        if edits.peek().is_none() {
            return Ok(());
        }
        if let Some(actor) = actor {
            check(
                self.facts.manager_actor(actor),
                "citation requires management",
            )?;
            check(
                edits.all(|(row, explicit)| !explicit || row.home == actor.scope),
                "select the citation source home",
            )
        } else {
            check(
                self.facts.users.is_empty()
                    || self
                        .local_user()
                        .is_some_and(|user| self.is_manager(user.id)),
                "citation requires local management",
            )
        }
    }
}
