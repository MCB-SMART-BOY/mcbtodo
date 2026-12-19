//! Derive the split from the space left for work. User preferences survive
//! temporary narrowing and review never competes with the inspector.
use super::*;

pub(super) const SPLIT: f32 = 780.;
pub(super) const REVIEW_SPLIT: f32 = 900.;
pub(super) const RAIL: f32 = 282.;

pub(super) struct Panes {
    pub rail: bool,
    pub inspector: bool,
    pub center: f32,
    pub right: f32,
}

impl Workbench {
    pub(super) fn panes(&self, width: f32) -> Panes {
        let target = self.nav.mode != Mode::Day
            || self.shown.focus.is_some()
            || self.nav.calendar_details != navigation::CalendarDetails::Work;
        let details = if width < SPLIT {
            self.nav.compact_details
        } else {
            !self.nav.hide_details
        };
        let inspector = !self.first_work() && (self.form.is_some() || (target && details));
        Panes::fit(
            width,
            self.nav.mode == Mode::Day,
            self.page == Page::Review,
            inspector,
            self.nav.detail_width,
        )
    }
}

impl Panes {
    fn fit(width: f32, day: bool, review: bool, inspector: bool, preferred: Option<f32>) -> Self {
        let rail = day && width >= if review { 1340. } else { 1120. };
        let available = width - if rail { RAIL } else { 0. };
        let right = if review {
            if width < REVIEW_SPLIT {
                width
            } else {
                (width * 0.34).clamp(410., 510.)
            }
        } else if !inspector {
            0.
        } else if width < SPLIT {
            width
        } else {
            preferred
                .unwrap_or_else(|| (width * 0.225).clamp(282., 350.))
                .clamp(282., (available - 470.).clamp(282., 540.))
        };
        Self {
            rail,
            inspector: inspector && !review,
            center: available - right,
            right,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narrow_views_do_not_squeeze_the_editor_or_drop_the_only_pane() {
        for width in [
            390., 779., 780., 899., 900., 1119., 1120., 1339., 1340., 1920.,
        ] {
            for (review, cutoff) in [(true, REVIEW_SPLIT), (false, SPLIT)] {
                let p = Panes::fit(width, true, review, true, Some(999.));
                assert_eq!(p.inspector, !review);
                assert_eq!(p.rail, width >= if review { 1340. } else { 1120. });
                assert!(p.right >= 282.);
                assert_eq!(p.center == 0., width < cutoff);
                assert!(p.center == 0. || p.center >= 470.);
            }
            let p = Panes::fit(width, false, false, false, None);
            assert_eq!(p.center, width);
        }
    }
}
