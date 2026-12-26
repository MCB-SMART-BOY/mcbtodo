//! Value types consumed by interactive front ends. The client owns the
//! transport, service startup and persistence. Export only presentation inputs.
pub use mcbtodo_domain::{
    CalendarItem, CalendarKind, DoneReceipt, Edit, Id, InboxSummary, Occurrence, Restore,
    ReviewItem, UndoChange, Unlocked, WorkItemStatus, WorkSummary, WorkUnitGraphNode,
    WorkUnitStatus,
};
pub use mcbtodo_platform::{TuiTheme, WorkspacePaths};
pub use mcbtodo_protocol::{ErrorCode, TimerState, TimerStatus};
pub mod edit {
    pub use mcbtodo_domain::edit::{parse_block, parse_start};
}
pub mod time {
    pub use mcbtodo_domain::time::{
        DateSpan, DateTimeSpan, Deadline, Span, date_window, parse_date,
    };
}
pub mod planning {
    pub use mcbtodo_domain::planning::{
        DayPlan, PlanChoice, PlanRequest, PlanResponse, PlanRow, PlanStatus, PlanSummary, Workbench,
    };
}
pub mod workspace {
    pub use mcbtodo_domain::workspace::service::{
        Activity, RecentEdit, RecentKind, Row, View, Week, WeekRow,
    };
    pub use mcbtodo_domain::workspace::{
        Action, Binding, Cursor, Member, Relation, RelationKind, Scope, TargetKind, TimeBlock,
        WorkItem,
    };
}
