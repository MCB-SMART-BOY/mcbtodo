use chrono::{DateTime, Datelike, Days, LocalResult, NaiveDate, TimeZone, Timelike};
use chrono_tz::Tz;
use mcbtodo_domain::{
    CalendarKind, Occurrence,
    time::{DateSpan, Span},
};
use mcbtodo_local::markdown_local::CalendarItem;

use super::{
    FocusIdentity, View, calendar_focus,
    keymap::{KeyScope, Keymap},
    registry::{CommandId, Mode},
    review::{ReviewViewport, append_review_line},
    timeline,
};

pub(super) fn window(view: View, day: NaiveDate, selection: (NaiveDate, NaiveDate)) -> DateSpan {
    let (start, through) = match view {
        View::Month => {
            let first = day.with_day(1).expect("valid day of month");
            let last = first
                .iter_days()
                .take_while(|date| date.month() == first.month())
                .last()
                .expect("month begins at the first day");
            (first, last)
        }
        View::Week => (monday_of(day), monday_of(day) + Days::new(6)),
        View::Day => (day, day),
        View::Agenda => selection,
        View::Timeline => {
            let start = timeline::window_start(day);
            (start, start + Days::new(timeline::WINDOW_DAYS - 1))
        }
        _ => unreachable!("only calendar views use a date window"),
    };
    DateSpan::new(
        start.max(NaiveDate::from_ymd_opt(1, 1, 1).unwrap()),
        through.min(NaiveDate::from_ymd_opt(9999, 12, 31).unwrap()),
    )
    .expect("calendar windows contain a day in the display years")
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Lane {
    AllDay,
    Timed,
    Deadline,
    Ongoing,
}

pub(super) fn lane(entry: &CalendarItem) -> Lane {
    match (entry.kind, entry.occurrence) {
        (CalendarKind::ActivePeriod, _) => Lane::Ongoing,
        (_, Occurrence::Deadline(_)) => Lane::Deadline,
        (_, Occurrence::Span(Span::DateSpan(_))) => Lane::AllDay,
        (_, Occurrence::Span(Span::DateTimeSpan(_))) => Lane::Timed,
    }
}

fn start(entry: &CalendarItem, zone: Tz) -> Option<DateTime<Tz>> {
    match entry.occurrence {
        Occurrence::Span(Span::DateTimeSpan(span)) => Some(span.start().with_timezone(&zone)),
        Occurrence::Deadline(deadline) => deadline.datetime(zone),
        _ => None,
    }
}

pub(super) fn sort_day(entries: &mut [CalendarItem], zone: Tz) {
    entries.sort_by_key(|entry| (lane(entry), start(entry, zone)));
}

pub(super) fn day_label(entry: &CalendarItem, date: NaiveDate, zone: Tz) -> String {
    let availability = if entry.busy { "busy" } else { "free" };
    match entry.occurrence {
        Occurrence::Span(Span::DateTimeSpan(span)) => {
            let start = span.start().with_timezone(&zone);
            let end = span.end().with_timezone(&zone);
            let show_offset = start.offset() != end.offset();
            format!(
                "{}–{}  {} · {} · {}",
                clock(start, date, show_offset),
                clock(end, date, show_offset),
                entry.title,
                entry.kind.label(),
                availability,
            )
        }
        Occurrence::Span(Span::DateSpan(span)) if span.start() != span.through() => format!(
            "{} · {} · {} → {}",
            entry.title,
            availability,
            span.start(),
            span.through()
        ),
        Occurrence::Span(Span::DateSpan(_)) => format!("{} · {}", entry.title, availability),
        Occurrence::Deadline(deadline) => match deadline.datetime(zone) {
            Some(time) => format!("{}  {}", clock(time, date, false), entry.title),
            None => entry.title.to_owned(),
        },
    }
}

fn clock(time: DateTime<Tz>, date: NaiveDate, show_offset: bool) -> String {
    let mut value = if time.date_naive() == date {
        String::new()
    } else {
        time.format("%Y-%m-%d ").to_string()
    };
    let format = if time.nanosecond() != 0 {
        "%H:%M:%S%.f"
    } else if time.second() != 0 {
        "%H:%M:%S"
    } else {
        "%H:%M"
    };
    value.push_str(&time.format(format).to_string());
    if show_offset
        || matches!(
            time.timezone().from_local_datetime(&time.naive_local()),
            LocalResult::Ambiguous(_, _)
        )
    {
        value.push_str(&time.format(" %:z").to_string());
    }
    value
}

pub(super) struct WeekDay<'a> {
    pub(super) date: NaiveDate,
    entries: &'a [CalendarItem],
    indices: &'a [usize],
}

impl<'a> WeekDay<'a> {
    pub(super) fn in_lane(&self, kind: Lane) -> impl Iterator<Item = &'a CalendarItem> {
        self.indices
            .iter()
            .map(|&index| &self.entries[index])
            .filter(move |entry| lane(entry) == kind)
    }

    pub(super) fn at_hour(&self, hour: u32, zone: Tz) -> impl Iterator<Item = &'a CalendarItem> {
        let date = self.date;
        self.in_lane(Lane::Timed)
            .filter(move |entry| grid_hour(entry, date, zone) == hour)
    }
}

pub(super) struct Week {
    pub(super) monday: NaiveDate,
    pub(super) days: [NaiveDate; 7],
    pub(super) hours: Vec<u32>,
    timezone: Tz,
    entries: Vec<CalendarItem>,
    columns: [Vec<usize>; 7],
}

pub(super) fn monday_of(date: NaiveDate) -> NaiveDate {
    date - Days::new(u64::from(date.weekday().num_days_from_monday()))
}

impl Week {
    pub(super) fn with_slots(mut self, connected: bool) -> Self {
        if connected {
            self.hours = (0..24).collect();
        }
        self
    }
    pub(super) fn from_entries(date: NaiveDate, zone: Tz, mut entries: Vec<CalendarItem>) -> Self {
        let monday = monday_of(date);
        let days = std::array::from_fn(|offset| monday + Days::new(offset as u64));
        entries.sort_by_key(|entry| (lane(entry), start(entry, zone)));
        let mut columns = std::array::from_fn(|_| Vec::new());
        let mut occupied = [false; 24];
        for (index, entry) in entries.iter().enumerate() {
            for (&date, column) in days.iter().zip(&mut columns) {
                if entry.on_day(date, zone) {
                    column.push(index);
                    if lane(entry) == Lane::Timed {
                        occupied[grid_hour(entry, date, zone) as usize] = true;
                    }
                }
            }
        }
        let hours = (0..24).filter(|&hour| occupied[hour as usize]).collect();
        Self {
            monday,
            days,
            hours,
            timezone: zone,
            entries,
            columns,
        }
    }

    pub(super) fn timezone(&self) -> Tz {
        self.timezone
    }

    pub(super) fn column(&self, day_index: usize) -> WeekDay<'_> {
        WeekDay {
            date: self.days[day_index],
            entries: &self.entries,
            indices: &self.columns[day_index],
        }
    }

    pub(super) fn focused_timed(
        &self,
        date: NaiveDate,
        hour_index: usize,
        zone: Tz,
    ) -> Option<&CalendarItem> {
        let index = self.days.iter().position(|&day| day == date)?;
        let hour = *self
            .hours
            .get(hour_index.min(self.hours.len().saturating_sub(1)))?;
        self.column(index).at_hour(hour, zone).next()
    }
}

fn grid_hour(entry: &CalendarItem, date: NaiveDate, zone: Tz) -> u32 {
    let start = start(entry, zone).expect("timed lane entries have instants");
    if start.date_naive() < date {
        0
    } else {
        start.hour()
    }
}

pub(super) fn grid_time(entry: &CalendarItem, date: NaiveDate, zone: Tz) -> String {
    let start = start(entry, zone).expect("timed lane entries have instants");
    if start.date_naive() < date {
        "← cont.".into()
    } else {
        start.format("%H:%M").to_string()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum AgendaSection {
    Timed,
    AllDay,
    UntimedTasks,
    Ongoing,
}

impl AgendaSection {
    pub(super) fn heading(self) -> &'static str {
        match self {
            Self::Timed => "Timed",
            Self::AllDay => "All-day",
            Self::UntimedTasks => "Tasks & Due",
            Self::Ongoing => "Ongoing",
        }
    }
}

pub(super) fn agenda_section(entry: &CalendarItem) -> AgendaSection {
    match (entry.kind, entry.occurrence) {
        (CalendarKind::ActivePeriod, _) => AgendaSection::Ongoing,
        (CalendarKind::Deadline | CalendarKind::TaskOccurrence, _) => AgendaSection::UntimedTasks,
        (_, Occurrence::Span(Span::DateTimeSpan(_))) => AgendaSection::Timed,
        (_, Occurrence::Span(Span::DateSpan(_))) => AgendaSection::AllDay,
        (_, Occurrence::Deadline(_)) => AgendaSection::UntimedTasks,
    }
}

/// Group agenda entries by schedule category while preserving relative order
/// inside non-timed sections (so single-section daemon responses keep their order).
pub(super) fn sort_agenda(entries: &mut [CalendarItem], zone: Tz) {
    entries.sort_by_key(|entry| {
        let section = agenda_section(entry);
        let timed_start = (section == AgendaSection::Timed)
            .then(|| start(entry, zone))
            .flatten();
        (section, timed_start)
    });
}

pub(super) fn agenda_pane_label(entry: &CalendarItem, date: NaiveDate, zone: Tz) -> String {
    let availability = if entry.busy { "busy" } else { "free" };
    let title = sanitize_inline(&entry.title);
    match entry.occurrence {
        Occurrence::Span(Span::DateTimeSpan(span)) => {
            let start = span.start().with_timezone(&zone);
            let end = span.end().with_timezone(&zone);
            let show_offset = start.offset() != end.offset();
            format!(
                "{}–{}  {title} · {} · {availability}",
                clock(start, date, show_offset),
                clock(end, date, show_offset),
                entry.kind.label(),
            )
        }
        Occurrence::Span(Span::DateSpan(span)) => {
            let prefix = match entry.kind {
                CalendarKind::TaskOccurrence => "[task] ",
                CalendarKind::ActivePeriod => "[active] ",
                _ if entry.busy => "* ",
                _ => "· ",
            };
            if span.start() != span.through() {
                format!(
                    "{prefix}{title} · {availability} · {} → {}",
                    span.start(),
                    span.through()
                )
            } else if entry.kind == CalendarKind::TaskOccurrence {
                format!("{prefix}{title} · untimed")
            } else {
                format!("{prefix}{title} · {availability}")
            }
        }
        Occurrence::Deadline(deadline) => match deadline.datetime(zone) {
            Some(time) => format!("[due] {}  {title}", clock(time, date, false)),
            None => format!("[due] {title}"),
        },
    }
}

fn sanitize_inline(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    append_review_line(&mut clean, text);
    clean
}

pub(super) struct DetailState {
    pub(super) focus: FocusIdentity,
    pub(super) day: NaiveDate,
    pub(super) origin_view: View,
    pub(super) origin_row: usize,
    pub(super) viewport: ReviewViewport,
}

impl DetailState {
    pub(super) fn new(
        focus: FocusIdentity,
        day: NaiveDate,
        origin_view: View,
        origin_row: usize,
    ) -> Self {
        Self {
            focus,
            day,
            origin_view,
            origin_row,
            viewport: ReviewViewport::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DateBarModel {
    pub(super) selected_label: String,
    pub(super) is_today: bool,
    pub(super) today_label: String,
    pub(super) today_hint: String,
    pub(super) range_label: Option<String>,
    pub(super) menu_hint: Option<String>,
    pub(super) active_view: View,
    pub(super) day_key: String,
    pub(super) week_key: String,
    pub(super) month_key: String,
}

impl DateBarModel {
    pub(super) fn project(
        day: NaiveDate,
        today: NaiveDate,
        selection: (NaiveDate, NaiveDate),
        active_view: View,
        mode: Mode,
        keymap: &Keymap,
    ) -> Self {
        let (start, end) = selection;
        let range_label = (start != end).then(|| {
            format!(
                "{} → {} ({}d)",
                start.format("%m-%d"),
                end.format("%m-%d"),
                (end - start).num_days() + 1
            )
        });
        let direct = |id| keymap.command_label(mode, KeyScope::View(active_view), id);
        let view_menu = direct(CommandId::MainMenu).zip(keymap.command_label(
            mode,
            KeyScope::Space,
            CommandId::MenuViews,
        ));
        let view_key = |id, command| {
            direct(id)
                .or_else(|| {
                    view_menu.as_ref()?;
                    keymap.command_label(mode, KeyScope::Views, id)
                })
                .unwrap_or_else(|| format!(":{command}"))
        };
        let day_key = view_key(CommandId::ViewDay, "day");
        let week_key = view_key(CommandId::ViewWeek, "week");
        let month_key = view_key(CommandId::ViewMonth, "month");
        Self {
            selected_label: day.format("%Y-%m-%d %a").to_string(),
            is_today: day == today,
            today_label: today.to_string(),
            today_hint: direct(CommandId::Today)
                .map_or_else(|| ":today".into(), |key| format!("{key} Today")),
            range_label,
            menu_hint: view_menu.map(|(space, views)| format!("{space} {views}")),
            active_view,
            day_key,
            week_key,
            month_key,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MonthScopeModel {
    pub(super) month_label: String,
    pub(super) today_label: String,
    pub(super) selected_label: String,
    pub(super) busy_count: usize,
    pub(super) due_count: usize,
    pub(super) untimed_count: usize,
    pub(super) ongoing_count: usize,
    pub(super) scheduled_days: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum DayAgendaRow {
    Section(&'static str),
    Entry {
        label: String,
        entry_index: usize,
        busy: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DayAgendaModel {
    pub(super) title: String,
    pub(super) rows: Vec<DayAgendaRow>,
    pub(super) focused_display_row: Option<usize>,
    pub(super) entry_count: usize,
}

impl DayAgendaModel {
    pub(super) fn from_entries(
        day: NaiveDate,
        selection: (NaiveDate, NaiveDate),
        timezone: Tz,
        entries: &[CalendarItem],
        focused_entry: Option<usize>,
    ) -> Self {
        let (start, end) = selection;
        let title = if start != end {
            format!(
                " Agenda · {} → {} ",
                start.format("%m-%d"),
                end.format("%m-%d")
            )
        } else {
            format!(" Agenda · {} ", day.format("%Y-%m-%d %a"))
        };
        let mut rows = Vec::new();
        let mut previous_section = None;
        let mut focused_display_row = None;
        for (entry_index, entry) in entries.iter().enumerate() {
            let section = agenda_section(entry);
            if previous_section != Some(section) {
                rows.push(DayAgendaRow::Section(section.heading()));
                previous_section = Some(section);
            }
            if focused_entry == Some(entry_index) {
                focused_display_row = Some(rows.len());
            }
            rows.push(DayAgendaRow::Entry {
                label: agenda_pane_label(entry, day, timezone),
                entry_index,
                busy: entry.busy,
            });
        }
        Self {
            title,
            rows,
            focused_display_row,
            entry_count: entries.len(),
        }
    }
}

pub(super) struct DetailModel<'a> {
    pub(super) title: String,
    pub(super) text: String,
    pub(super) viewport: &'a ReviewViewport,
}

impl<'a> DetailModel<'a> {
    pub(super) fn project(
        detail: &'a DetailState,
        today: NaiveDate,
        timezone: Tz,
        entries: &[CalendarItem],
    ) -> Self {
        let matched = entries
            .iter()
            .find(|entry| calendar_focus(entry) == detail.focus);
        let today_suffix = if detail.day == today { " · Today" } else { "" };
        let title = format!(" Detail · {} ", detail.day);
        let text = match matched {
            Some(entry) => {
                let mut lines = Vec::new();
                lines.push(sanitize_inline(&entry.title));
                lines.push(format_detail_when(entry, detail.day, timezone));
                lines.push(format!(
                    "Date: {}{today_suffix}",
                    detail.day.format("%Y-%m-%d (%a)")
                ));
                let kind_note = match entry.kind {
                    CalendarKind::ActivePeriod => "active · free (non-blocking)".to_owned(),
                    CalendarKind::TaskOccurrence => "task · untimed".to_owned(),
                    CalendarKind::Deadline => "due · deadline".to_owned(),
                    other => format!(
                        "{} · {}",
                        other.label(),
                        if entry.busy { "busy" } else { "free" }
                    ),
                };
                lines.push(format!("Kind: {kind_note}"));
                lines.push(format!("ID: {}", entry.id));
                lines.push(format!("TZ: {timezone}"));
                lines.push(format!("Back: Esc -> {}", detail.origin_view.label()));
                lines.join("\n")
            }
            None => {
                let lines = [
                    "Entry no longer in this date window".to_owned(),
                    format!("Date: {}{today_suffix}", detail.day.format("%Y-%m-%d (%a)")),
                    format!("ID: {}", detail.focus.document_id()),
                    format!("Back: Esc -> {}", detail.origin_view.label()),
                ];
                lines.join("\n")
            }
        };
        Self {
            title,
            text,
            viewport: &detail.viewport,
        }
    }
}

fn format_detail_when(entry: &CalendarItem, date: NaiveDate, zone: Tz) -> String {
    let availability = if entry.busy { "busy" } else { "free" };
    match entry.occurrence {
        Occurrence::Span(Span::DateTimeSpan(span)) => {
            let start = span.start().with_timezone(&zone);
            let end = span.end().with_timezone(&zone);
            format!(
                "{}–{} · {availability}",
                clock(start, date, true),
                clock(end, date, true)
            )
        }
        Occurrence::Span(Span::DateSpan(span)) if span.start() != span.through() => {
            format!("{} → {} · {availability}", span.start(), span.through())
        }
        Occurrence::Span(Span::DateSpan(span)) => {
            format!("{} (all-day) · {availability}", span.start())
        }
        Occurrence::Deadline(deadline) => match deadline.datetime(zone) {
            Some(at) => format!("Deadline {}", clock(at, date, true)),
            None => format!(
                "Deadline {}",
                deadline
                    .local_date(zone)
                    .map_or_else(|| date.to_string(), |day| day.to_string())
            ),
        },
    }
}
