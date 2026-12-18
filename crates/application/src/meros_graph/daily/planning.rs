//! One owner observation for all three panes. Drafts and publications use
//! the same mailbox as interactive edits and recheck the selected documents.
use super::*;
use mcbtodo_domain::planning::{PlanRequest, PlanResponse, Workbench};
use mcbtodo_vault::WriteError;

impl MerosWorkUnitGraph {
    pub fn submit_planning(
        &self,
        root: impl AsRef<Path>,
        timezone: Tz,
        active: Option<(DateSpan, Id)>,
        action: PlanRequest,
        mode: CaptureMode,
    ) -> Result<super::super::CommandTicket<PlanResponse>, MerosGraphError> {
        self.submit_on_owner(
            root,
            timezone,
            active,
            matches!(action, PlanRequest::List),
            move |session, root, index| match action {
                PlanRequest::List => Ok((PlanResponse::Plans(session.day_plans(root)?), None)),
                PlanRequest::Workbench { date } => {
                    let obs = session
                        .observe_local(root, timezone, mode)
                        .map_err(|e| WriteError::InvalidVault(e.into()))?;
                    let board = index
                        .workbench(&obs, date)
                        .map_err(|e| WriteError::InvalidDocument(e.into()))?;
                    Ok((PlanResponse::Workbench(Box::new(board)), Some(Ok(obs))))
                }
                request => {
                    let (plan, observation) = session.day_plan(
                        root,
                        timezone,
                        request,
                        |vault, target| Index::select(vault, target, None).map_err(Into::into),
                        |title| crate::validate_markdown(title, ""),
                    )?;
                    Ok((PlanResponse::Plan(Box::new(plan)), Some(observation)))
                }
            },
        )
    }
}
impl Index {
    fn workbench(
        &mut self,
        obs: &VaultObservation,
        date: NaiveDate,
    ) -> Result<Workbench, DailyError> {
        self.observe(obs);
        if self.source.is_none() {
            self.source = Some(obs.changes.revision);
            self.version = Id::new_v4();
        }
        let vault = &obs.vault;
        let mut revisions = BTreeMap::new();
        let review = self.review_for(vault, date)?;
        let mut pending: Vec<_> = review
            .order
            .iter()
            .map(|&(_, id)| {
                let row = review.item(vault, id);
                revisions.insert(id, row.revision.clone());
                row
            })
            .collect();
        // Keep review priority, break ties by title before the generated ID.
        pending.sort_unstable_by(|a, b| {
            let key = |id| review.rows[&id].key;
            key(a.item.id)
                .cmp(&key(b.item.id))
                .then_with(|| a.item.title.cmp(&b.item.title))
                .then_with(|| a.item.id.cmp(&b.item.id))
        });
        let mut remember = |id: Id| {
            if vault.is_work_unit(id) {
                revisions
                    .entry(id)
                    .or_insert_with(|| vault.revision(id).unwrap().digest());
            }
        };
        let mut ready: Vec<_> = self
            .ready
            .get_or_insert_with(|| vault.task_graph().actionable_units().collect())
            .iter()
            .map(|&id| {
                remember(id);
                summary(vault, id)
            })
            .collect();
        ready.sort_unstable_by(|a, b| {
            let key = |item: &mcbtodo_domain::WorkSummary| {
                let due = item.deadline.and_then(|d| d.local_date(vault.timezone()));
                (due.is_none(), due)
            };
            key(a)
                .cmp(&key(b))
                .then_with(|| a.title.cmp(&b.title))
                .then_with(|| a.id.cmp(&b.id))
        });
        let agenda = self.agenda_for(vault, date)?;
        let timeline = agenda
            .order
            .iter()
            .map(|&i| {
                let event = &agenda.projection.items[i];
                remember(event.id);
                event.clone()
            })
            .collect();
        Ok(Workbench {
            date,
            pending,
            ready,
            timeline,
            revisions,
        })
    }
}
