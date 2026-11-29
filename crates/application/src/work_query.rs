//! Bounded, read-only WorkItem queries over the Phase 1 UUID index.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BinaryHeap},
    io,
    str::FromStr,
};

use anyhow::{Result, bail, ensure};
use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, Offset, Utc};
use chrono_tz::Tz;
use mcbtodo_domain::{
    Id, Priority, WorkItemReadiness, WorkItemSource, WorkItemStatus, time::Deadline,
};
use mcbtodo_vault::{Vault, WorkItemQueryRow};
use serde::{Deserialize, Deserializer, Serialize};

use crate::VaultQueries;

pub const MAX_QUERY_BYTES: usize = 8 * 1024;
pub const MAX_RESULT_BYTES: usize = 32 * 1024;
const DEFAULT_LIMIT: u16 = 50;
const MAX_LIMIT: u16 = 200;
const MAX_SEARCH_BYTES: usize = 128;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
struct SearchText {
    text: String,
    folded: String,
}

impl TryFrom<String> for SearchText {
    type Error = anyhow::Error;

    fn try_from(value: String) -> Result<Self> {
        let text = value.trim();
        ensure!(
            !text.is_empty() && value.len() <= MAX_SEARCH_BYTES,
            "search requires 1..=128 UTF-8 bytes of text"
        );
        ensure!(
            !value.chars().any(char::is_control),
            "search text cannot contain control characters"
        );
        Ok(Self {
            text: text.to_owned(),
            folded: fold_search(text),
        })
    }
}

impl From<SearchText> for String {
    fn from(value: SearchText) -> Self {
        value.text
    }
}

fn fold_search(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).collect()
}

#[derive(Clone, Copy, Debug)]
pub enum Preset {
    Today,
    Overdue,
    Next,
    Waiting,
    Completed,
}

impl Preset {
    pub const NAMES: [&str; 5] = ["today", "overdue", "next", "waiting", "completed"];
}

impl FromStr for Preset {
    type Err = &'static str;

    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        match value {
            "today" => Ok(Self::Today),
            "overdue" => Ok(Self::Overdue),
            "next" => Ok(Self::Next),
            "waiting" => Ok(Self::Waiting),
            "completed" => Ok(Self::Completed),
            _ => Err("expected today, overdue, next, waiting or completed"),
        }
    }
}

/// The wire sends either the preset ID or the original JSON so each adapter
/// can apply exactly the same validation before reading a snapshot.
pub fn parse(preset: Option<&str>, query_json: Option<&str>) -> Result<ValidatedQuery> {
    match (preset, query_json) {
        (Some(preset), None) => Ok(ValidatedQuery::preset(
            preset.parse().map_err(anyhow::Error::msg)?,
        )),
        (None, Some(json)) => ValidatedQuery::from_json(json),
        _ => bail!("provide exactly one of preset or query_json"),
    }
}

#[derive(Clone, Copy)]
pub struct QueryContext {
    timezone: Tz,
    as_of: DateTime<Utc>,
    today: NaiveDate,
}

impl QueryContext {
    pub fn new(timezone: Tz, as_of: DateTime<Utc>) -> Result<Self> {
        let today = local_date(as_of, timezone)
            .ok_or_else(|| anyhow::anyhow!("as_of has an unsupported local date"))?;
        ensure!(
            (1..=9999).contains(&today.year()),
            "as_of has an unsupported local date"
        );
        Ok(Self {
            timezone,
            as_of,
            today,
        })
    }
}

#[derive(Clone, Debug)]
pub struct ValidatedQuery(QuerySpec);

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct QuerySpec {
    version: u8,
    #[serde(default = "all")]
    filter: Expr,
    #[serde(default)]
    sort: Vec<SortRule>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    group_by: Option<GroupBy>,
    #[serde(default = "default_limit")]
    limit: u16,
}

fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(de: D) -> Result<Option<T>, D::Error> {
    T::deserialize(de).map(Some)
}

fn all() -> Expr {
    Expr::All {}
}

fn default_limit() -> u16 {
    DEFAULT_LIMIT
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Expr {
    All {},
    And {
        args: Vec<Expr>,
    },
    Or {
        args: Vec<Expr>,
    },
    Not {
        arg: Box<Expr>,
    },
    Status {
        value: WorkItemStatus,
    },
    State {
        value: State,
    },
    Readiness {
        value: Readiness,
    },
    Project {
        test: IdTest,
    },
    Parent {
        test: IdTest,
    },
    Tag {
        value: String,
    },
    Text {
        value: SearchText,
    },
    Priority {
        cmp: PriorityComparison,
        value: Priority,
    },
    EstimateMinutes {
        cmp: Comparison,
        value: u32,
    },
    EstimateUnset {},
    Due {
        test: DueTest,
    },
    Scheduled {
        test: ScheduledTest,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Open,
    UserWaiting,
    Done,
    Archived,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Readiness {
    Ready,
    Blocked,
    NotApplicable,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum IdTest {
    Is { value: Id },
    Unset {},
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Comparison {
    Le,
    Lt,
    Ge,
    Eq,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum PriorityComparison {
    Ge,
    Eq,
}

// The two date fields share date operators, while their instant operators
// remain distinct. Deserialization rejects operators from the other field.
macro_rules! date_test {
    ($name:ident, $relative:ident) => {
        #[derive(Clone, Copy, Debug, Deserialize, Serialize)]
        #[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
        enum $name {
            On { value: DateRef },
            Before { value: DateRef },
            Through { value: DateRef },
            BetweenInclusive { from: DateRef, through: DateRef },
            Set {},
            Unset {},
            $relative {},
        }

        impl $name {
            fn validate_fixed_range(self) -> Result<()> {
                if let Self::BetweenInclusive {
                    from: DateRef::Date(from),
                    through: DateRef::Date(through),
                } = self
                    && !(0..366).contains(&(through - from).num_days())
                {
                    return Err(InvalidDateRange.into());
                }
                Ok(())
            }

            fn range(self, today: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
                match self {
                    Self::BetweenInclusive { from, through } => {
                        Some((from.on(today), through.on(today)))
                    }
                    _ => None,
                }
            }

            fn matches(
                self,
                local: Option<NaiveDate>,
                today: NaiveDate,
                relative: impl FnOnce() -> bool,
            ) -> bool {
                match self {
                    Self::On { value } => local == Some(value.on(today)),
                    Self::Before { value } => local.is_some_and(|day| day < value.on(today)),
                    Self::Through { value } => local.is_some_and(|day| day <= value.on(today)),
                    Self::BetweenInclusive { from, through } => {
                        local.is_some_and(|day| (from.on(today)..=through.on(today)).contains(&day))
                    }
                    Self::Set {} => local.is_some(),
                    Self::Unset {} => local.is_none(),
                    Self::$relative {} => relative(),
                }
            }
        }
    };
}

date_test!(DueTest, BeforeNow);
date_test!(ScheduledTest, AfterNow);

#[derive(Clone, Copy, Debug)]
enum DateRef {
    Today,
    Date(NaiveDate),
}

impl DateRef {
    fn on(self, today: NaiveDate) -> NaiveDate {
        match self {
            Self::Today => today,
            Self::Date(date) => date,
        }
    }
}

impl<'de> Deserialize<'de> for DateRef {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        let value = String::deserialize(de)?;
        if value == "today" {
            return Ok(Self::Today);
        }
        value
            .parse::<NaiveDate>()
            .ok()
            .filter(|date| (1..=9999).contains(&date.year()) && date.to_string() == value)
            .map(Self::Date)
            .ok_or_else(|| serde::de::Error::custom("expected today or YYYY-MM-DD"))
    }
}

impl Serialize for DateRef {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Today => serializer.serialize_str("today"),
            Self::Date(date) => serializer.collect_str(date),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SortRule {
    by: SortField,
    direction: Direction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum SortField {
    Due,
    Scheduled,
    Priority,
    Estimate,
    Title,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Direction {
    Asc,
    Desc,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum GroupBy {
    Project,
    Status,
    Priority,
}

impl ValidatedQuery {
    pub fn search(text: &str) -> Result<Self> {
        Ok(Self(QuerySpec {
            version: 1,
            filter: Expr::Text {
                value: text.to_owned().try_into()?,
            },
            sort: vec![SortRule {
                by: SortField::Title,
                direction: Direction::Asc,
            }],
            group_by: None,
            limit: DEFAULT_LIMIT,
        }))
    }

    /// Export the versioned specification without resolving dates against a clock.
    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string(&self.0)?)
    }

    /// Narrows a validated V1 query for flat, bounded Workflow `work.query@1` execution.
    pub fn into_workflow_query(
        mut self,
        project_id: Option<Id>,
        limit_override: Option<u16>,
        max_limit: u16,
    ) -> Result<Self> {
        ensure!(
            self.0.group_by.is_none(),
            "work.query@1 returns a flat ordered list and does not accept group_by"
        );
        let effective_limit = limit_override.unwrap_or(self.0.limit);
        ensure!(
            (1..=max_limit).contains(&effective_limit),
            "work.query@1 limit must be 1..={max_limit}"
        );
        self.0.limit = effective_limit;
        if let Some(project_id) = project_id {
            let project_expr = Expr::Project {
                test: IdTest::Is { value: project_id },
            };
            self.0.filter = match self.0.filter {
                Expr::All {} => project_expr,
                existing => Expr::And {
                    args: vec![existing, project_expr],
                },
            };
            self.0.filter.validate(1, &mut 0)?;
        }
        Ok(self)
    }

    pub fn from_json(json: &str) -> Result<Self> {
        ensure!(
            json.len() <= MAX_QUERY_BYTES,
            "query_json exceeds 8192 bytes"
        );
        let spec: QuerySpec = serde_json::from_str(json)?;
        ensure!(
            spec.version == 1,
            "unsupported query version {}",
            spec.version
        );
        ensure!(
            (1..=MAX_LIMIT).contains(&spec.limit),
            "limit must be 1..=200"
        );
        ensure!(spec.sort.len() <= 3, "sort supports at most three fields");
        for (index, rule) in spec.sort.iter().enumerate() {
            ensure!(
                !spec.sort[..index]
                    .iter()
                    .any(|previous| previous.by == rule.by),
                "duplicate sort field {:?}",
                rule.by
            );
        }
        spec.filter.validate(1, &mut 0)?;
        Ok(Self(spec))
    }

    pub fn preset(preset: Preset) -> Self {
        use Direction::{Asc, Desc};
        let due = SortRule {
            by: SortField::Due,
            direction: Asc,
        };
        let priority = SortRule {
            by: SortField::Priority,
            direction: Desc,
        };
        let state = |value| Expr::State { value };
        let open = || state(State::Open);
        let waiting = || state(State::UserWaiting);
        let and = |args| Expr::And { args };
        let or = |args| Expr::Or { args };
        let not = |arg| Expr::Not { arg: Box::new(arg) };
        let (filter, sort) = match preset {
            Preset::Today => (
                and(vec![
                    open(),
                    or(vec![
                        Expr::Due {
                            test: DueTest::On {
                                value: DateRef::Today,
                            },
                        },
                        Expr::Scheduled {
                            test: ScheduledTest::On {
                                value: DateRef::Today,
                            },
                        },
                    ]),
                ]),
                vec![due, priority],
            ),
            Preset::Overdue => (
                and(vec![
                    open(),
                    Expr::Due {
                        test: DueTest::BeforeNow {},
                    },
                ]),
                vec![due, priority],
            ),
            Preset::Next => (
                and(vec![
                    open(),
                    not(waiting()),
                    Expr::Readiness {
                        value: Readiness::Ready,
                    },
                    not(Expr::Scheduled {
                        test: ScheduledTest::AfterNow {},
                    }),
                ]),
                vec![priority, due],
            ),
            Preset::Waiting => (
                and(vec![
                    open(),
                    or(vec![
                        waiting(),
                        Expr::Readiness {
                            value: Readiness::Blocked,
                        },
                    ]),
                ]),
                vec![due, priority],
            ),
            Preset::Completed => (
                and(vec![state(State::Done), not(state(State::Archived))]),
                vec![SortRule {
                    by: SortField::Title,
                    direction: Asc,
                }],
            ),
        };
        Self(QuerySpec {
            version: 1,
            filter,
            sort,
            group_by: None,
            limit: DEFAULT_LIMIT,
        })
    }
}

impl Expr {
    fn validate(&self, depth: usize, count: &mut usize) -> Result<()> {
        *count += 1;
        ensure!(
            depth <= 8 && *count <= 64,
            "filter exceeds depth 8 or 64 nodes"
        );
        match self {
            Self::And { args } | Self::Or { args } => {
                ensure!(
                    (1..=16).contains(&args.len()),
                    "and/or requires 1..=16 args"
                );
                for arg in args {
                    arg.validate(depth + 1, count)?;
                }
            }
            Self::Not { arg } => arg.validate(depth + 1, count)?,
            Self::Tag { value } => ensure!(
                (1..=128).contains(&value.len()),
                "tag must be 1..=128 UTF-8 bytes"
            ),
            Self::Due { test } => test.validate_fixed_range()?,
            Self::Scheduled { test } => test.validate_fixed_range()?,
            _ => {}
        }
        Ok(())
    }

    fn validate_dates(&self, cx: QueryContext) -> Result<()> {
        let range = match self {
            Self::And { args } | Self::Or { args } => {
                for arg in args {
                    arg.validate_dates(cx)?;
                }
                None
            }
            Self::Not { arg } => return arg.validate_dates(cx),
            Self::Due { test } => test.range(cx.today),
            Self::Scheduled { test } => test.range(cx.today),
            _ => None,
        };
        if let Some((from, through)) = range
            && !(0..366).contains(&(through - from).num_days())
        {
            return Err(InvalidDateRange.into());
        }
        Ok(())
    }

    fn matches(&self, row: &WorkItemQueryRow<'_>, cx: QueryContext) -> bool {
        let matches_id = |test, id: Option<Id>| match test {
            IdTest::Is { value } => id == Some(value),
            IdTest::Unset {} => id.is_none(),
        };
        match self {
            Self::All {} => true,
            Self::And { args } => args.iter().all(|arg| arg.matches(row, cx)),
            Self::Or { args } => args.iter().any(|arg| arg.matches(row, cx)),
            Self::Not { arg } => !arg.matches(row, cx),
            Self::Status { value } => row.status == *value,
            Self::State { value } => match value {
                State::Open => row.status.is_active(),
                State::UserWaiting => row.status == WorkItemStatus::WaitingReview,
                State::Done => row.status == WorkItemStatus::Completed,
                State::Archived => row.status == WorkItemStatus::Archived,
            },
            Self::Readiness { value } => matches!(
                (value, &row.readiness),
                (Readiness::Ready, WorkItemReadiness::Ready)
                    | (Readiness::Blocked, WorkItemReadiness::Blocked { .. })
                    | (Readiness::NotApplicable, WorkItemReadiness::NotApplicable)
            ),
            Self::Project { test } => matches_id(*test, row.project_id),
            Self::Parent { test } => matches_id(*test, row.parent_id),
            Self::Tag { value } => row.tags.contains(value),
            Self::Text { value } => std::iter::once(row.title)
                .chain(row.tags.iter().map(String::as_str))
                .any(|field| fold_search(field).contains(&value.folded)),
            Self::Priority { cmp, value } => match cmp {
                PriorityComparison::Eq => row.priority == *value,
                PriorityComparison::Ge => priority_rank(row.priority) >= priority_rank(*value),
            },
            Self::EstimateMinutes { cmp, value } => {
                row.estimated_minutes.is_some_and(|estimate| match cmp {
                    Comparison::Le => estimate <= *value,
                    Comparison::Lt => estimate < *value,
                    Comparison::Ge => estimate >= *value,
                    Comparison::Eq => estimate == *value,
                })
            }
            Self::EstimateUnset {} => row.estimated_minutes.is_none(),
            Self::Due { test } => test.matches(
                row.deadline
                    .and_then(|deadline| deadline.local_date(cx.timezone)),
                cx.today,
                || {
                    row.deadline.is_some_and(|value| match value {
                        Deadline::Date { value } => value < cx.today,
                        Deadline::DateTime(moment) => moment.instant() < cx.as_of,
                    })
                },
            ),
            Self::Scheduled { test } => test.matches(
                row.planned_start
                    .and_then(|value| local_date(value, cx.timezone)),
                cx.today,
                || row.planned_start.is_some_and(|instant| instant > cx.as_of),
            ),
        }
    }
}

fn local_date(value: DateTime<impl chrono::TimeZone>, timezone: Tz) -> Option<NaiveDate> {
    let local = value.with_timezone(&timezone);
    local
        .naive_utc()
        .checked_add_offset(local.offset().fix())
        .map(|value| value.date())
}

fn priority_rank(value: Priority) -> u8 {
    match value {
        Priority::Low => 0,
        Priority::Normal => 1,
        Priority::High => 2,
        Priority::Urgent => 3,
    }
}

fn status_rank(value: WorkItemStatus) -> u8 {
    match value {
        WorkItemStatus::Todo => 0,
        WorkItemStatus::InProgress => 1,
        WorkItemStatus::WaitingReview => 2,
        WorkItemStatus::Completed => 3,
        WorkItemStatus::Cancelled => 4,
        WorkItemStatus::Archived => 5,
    }
}

fn compare<T: Ord>(a: Option<T>, b: Option<T>, direction: Direction) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => match direction {
            Direction::Asc => a.cmp(&b),
            Direction::Desc => b.cmp(&a),
        },
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (None, None) => Ordering::Equal,
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum DateOrder {
    Instant(DateTime<Utc>),
    Day,
}

struct Ranked<'a> {
    row: WorkItemQueryRow<'a>,
    sort: &'a [SortRule],
    timezone: Tz,
}

impl Ord for Ranked<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        let (a, b) = (&self.row, &other.row);
        let instant_key = |value: DateTime<FixedOffset>| {
            local_date(value, self.timezone).map(|day| (day, DateOrder::Instant(value.to_utc())))
        };
        let due = |value| match value {
            Deadline::Date { value } => Some((value, DateOrder::Day)),
            Deadline::DateTime(moment) => instant_key(moment.fixed_offset()),
        };
        for rule in self.sort {
            let direction = rule.direction;
            let order = match rule.by {
                SortField::Due => compare(
                    a.deadline.and_then(due),
                    b.deadline.and_then(due),
                    direction,
                ),
                SortField::Scheduled => compare(
                    a.planned_start.and_then(instant_key),
                    b.planned_start.and_then(instant_key),
                    direction,
                ),
                SortField::Priority => compare(
                    Some(priority_rank(a.priority)),
                    Some(priority_rank(b.priority)),
                    direction,
                ),
                SortField::Estimate => compare(a.estimated_minutes, b.estimated_minutes, direction),
                SortField::Title => compare(Some(a.title), Some(b.title), direction),
            };
            if order != Ordering::Equal {
                return order;
            }
        }
        a.id.cmp(&b.id)
    }
}

impl PartialOrd for Ranked<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for Ranked<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Ranked<'_> {}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum GroupKey {
    Project { value: Option<Id> },
    Status { value: WorkItemStatus },
    Priority { value: Priority },
}

#[derive(Debug, Deserialize, Serialize)]
pub struct QueryResult<Row = QueryRow> {
    pub timezone: Tz,
    pub as_of: DateTime<Utc>,
    pub has_more: bool,
    pub groups: Vec<QueryGroup<Row>>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct QueryGroup<Row> {
    pub key: Option<GroupKey>,
    pub rows: Vec<Row>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct QueryRow<Text = String, Tags = Vec<String>> {
    pub id: Id,
    pub title: Text,
    pub revision: String,
    pub source: WorkItemSource,
    pub project_id: Option<Id>,
    pub parent_id: Option<Id>,
    pub status: WorkItemStatus,
    pub readiness: WorkItemReadiness,
    pub priority: Priority,
    pub tags: Tags,
    pub estimated_minutes: Option<u32>,
    pub planned_start: Option<DateTime<FixedOffset>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planned_end: Option<DateTime<FixedOffset>>,
    pub deadline: Option<Deadline>,
}

#[derive(Debug, thiserror::Error)]
#[error("date range must be ordered and at most 366 days inclusive")]
pub struct InvalidDateRange;

#[derive(Debug, thiserror::Error)]
#[error("result_too_large: WorkItem query exceeds 32 KiB; narrow the filter or lower the limit")]
pub struct ResultTooLarge;

/// Serialized compactly for a common JSON size contract. Only the bounded
/// payload is ever materialized as owned rows by consumers.
pub struct QueryPage(Vec<u8>);

impl QueryPage {
    pub fn json(&self) -> &[u8] {
        &self.0
    }

    pub fn into_result(self) -> Result<QueryResult> {
        Ok(serde_json::from_slice(&self.0)?)
    }
}

struct CappedPage(Vec<u8>);

impl io::Write for CappedPage {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > MAX_RESULT_BYTES - self.0.len() {
            return Err(io::Error::other(ResultTooLarge));
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

type BorrowedRow<'a> = QueryRow<&'a str, &'a [String]>;
type GroupOrder = (u8, Option<Id>);

/// Evaluate against one already installed, validated snapshot (no filesystem access).
pub fn query_work_items(
    vault: &Vault,
    query: &ValidatedQuery,
    context: QueryContext,
) -> Result<QueryPage> {
    query.0.filter.validate_dates(context)?;
    Ok(execute(vault, query, context)?)
}

fn execute(
    vault: &Vault,
    query: &ValidatedQuery,
    context: QueryContext,
) -> Result<QueryPage, ResultTooLarge> {
    let spec = &query.0;
    let limit = usize::from(spec.limit);
    let mut heap = BinaryHeap::with_capacity(limit);
    let mut has_more = false;
    for row in vault.work_item_query_rows() {
        if !spec.filter.matches(&row, context) {
            continue;
        }
        let ranked = Ranked {
            row,
            sort: &spec.sort,
            timezone: context.timezone,
        };
        if heap.len() < limit {
            heap.push(ranked);
        } else {
            has_more = true;
            let mut worst = heap.peek_mut().expect("positive limit");
            if ranked < *worst {
                *worst = ranked;
            }
        }
    }

    let mut groups = BTreeMap::<GroupOrder, QueryGroup<BorrowedRow<'_>>>::new();
    for Ranked { row, .. } in heap.into_sorted_vec() {
        let (order, key) = match spec.group_by {
            None => ((0, None), None),
            Some(GroupBy::Project) => (
                (u8::from(row.project_id.is_none()), row.project_id),
                Some(GroupKey::Project {
                    value: row.project_id,
                }),
            ),
            Some(GroupBy::Status) => (
                (status_rank(row.status), None),
                Some(GroupKey::Status { value: row.status }),
            ),
            Some(GroupBy::Priority) => (
                (priority_rank(row.priority), None),
                Some(GroupKey::Priority {
                    value: row.priority,
                }),
            ),
        };
        let revision = row.revision.digest();
        groups
            .entry(order)
            .or_insert_with(|| QueryGroup {
                key,
                rows: Vec::new(),
            })
            .rows
            .push(QueryRow {
                id: row.id,
                title: row.title,
                revision,
                source: row.source,
                project_id: row.project_id,
                parent_id: row.parent_id,
                status: row.status,
                readiness: row.readiness,
                priority: row.priority,
                tags: row.tags,
                estimated_minutes: row.estimated_minutes,
                planned_start: row.planned_start,
                planned_end: row.planned_end,
                deadline: row.deadline,
            });
    }
    let mut page = CappedPage(Vec::new());
    serde_json::to_writer(
        &mut page,
        &QueryResult {
            timezone: context.timezone,
            as_of: context.as_of,
            has_more,
            groups: groups.into_values().collect(),
        },
    )
    .map_err(|_| ResultTooLarge)?;
    Ok(QueryPage(page.0))
}

impl VaultQueries {
    pub fn query_work_items(
        &self,
        query: &ValidatedQuery,
        context: QueryContext,
    ) -> Result<QueryPage> {
        query.0.filter.validate_dates(context)?;
        ensure!(
            self.timezone() == context.timezone,
            "query timezone does not match the Vault reader"
        );
        Ok(execute(&self.snapshot()?, query, context)?)
    }
}
