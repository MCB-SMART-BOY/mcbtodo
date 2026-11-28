use super::super::{
    keymap::Keymap,
    proposal_review::{DetailKind, Review, label},
    registry::{CommandContext, ProposalHints},
    review::PannableReview,
};

pub(in crate::tui) struct ProposalScreenModel<'a> {
    pub(in crate::tui) panel: ProposalPanel<'a>,
    hints: ProposalHints,
}

pub(in crate::tui) enum ProposalPanel<'a> {
    Detail {
        title: &'static str,
        text: &'a str,
        viewport: &'a PannableReview,
    },
    List {
        labels: Vec<String>,
        selected: usize,
    },
    Empty(&'static str),
}

impl<'a> ProposalScreenModel<'a> {
    pub(in crate::tui) fn project(
        review: &'a Review,
        context: &CommandContext,
        keys: &Keymap,
    ) -> Self {
        let panel = if let Some(detail) = &review.detail {
            let title = match detail.kind {
                DetailKind::Proposal => " AI proposal ",
                DetailKind::GraphDiff => " Graph Diff ",
                DetailKind::WorkflowSnapshot => " Workflow snapshot ",
            };
            ProposalPanel::Detail {
                title,
                text: detail.text.trim_end_matches('\n'),
                viewport: &review.viewport,
            }
        } else if review.list_unavailable() || review.rows.is_empty() {
            let message = if review.list_unavailable() {
                "Proposal list unavailable"
            } else {
                "No proposals for this Vault and timezone"
            };
            ProposalPanel::Empty(message)
        } else {
            ProposalPanel::List {
                labels: review.rows.iter().map(label).collect(),
                selected: review.row,
            }
        };
        Self {
            panel,
            hints: ProposalHints::project(context, keys),
        }
    }

    pub(in crate::tui) fn hint(&self, width: u16) -> &str {
        self.hints.visible(width)
    }
}
