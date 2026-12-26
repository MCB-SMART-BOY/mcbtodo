//! Filters operate on the latest run for the current tab. An older matching
//! attempt is addressed directly with Ctrl+K and its item/run pair.
use super::*;

#[derive(Default)]
pub(super) struct Filter {
    pub group: usize,
    pub query: String,
    pub names: Option<(Seen, std::collections::HashMap<Id, String>)>,
}

pub(super) const TABS: [&str; 7] = [
    "全部",
    "执行中",
    "待复核",
    "本人复核",
    "退回与异常",
    "已通过",
    "本机待核对",
];

pub(super) struct Device {
    pub label: &'static str,
    pub pending: bool,
}
pub(super) type Devices = std::collections::HashMap<(Id, Id), Device>;

#[cfg(target_os = "linux")]
pub(super) fn devices(desk: &Desk, rows: &[Row]) -> Devices {
    if !desk.can_write_work() {
        return Devices::new();
    }
    rows.iter()
        .filter_map(|row| {
            let run = row.item.execution.runs.last()?;
            if row.item.home != desk.scope
                || row.item.inbox
                || run.status != RunStatus::Running
                || run.started_by != desk.user_id()
                || !matches!(run.executor, Performer::Agent(_))
                || builtin(&run.executor)
            {
                return None;
            }
            let (label, pending) = match desk.background_state(row.item.id, run.id) {
                Ok(Some(BackgroundState::ResultSaved)) => ("结果暂存", true),
                Ok(Some(BackgroundState::Interrupted)) => ("进程中断", true),
                Ok(Some(BackgroundState::Running)) => ("本机运行", false),
                Ok(Some(BackgroundState::Stopping)) => ("正在停止", false),
                Ok(Some(BackgroundState::Finishing)) => ("正在收尾", false),
                Ok(None) => ("本机未跟踪", false),
                Err(_) => ("读取失败", true),
            };
            Some(((row.item.id, run.id), Device { label, pending }))
        })
        .collect()
}

pub(super) fn mine(desk: &Desk, row: &Row) -> bool {
    let e = &row.item.execution;
    desk.can_write_work()
        && desk.scope == row.item.home
        && responsible(e.assignment.reviewer.as_ref(), e.assigned_by) == Some(desk.user_id())
}

impl Filter {
    pub fn label(&self, desk: &Desk, id: Id) -> Option<&str> {
        let (seen, names) = self.names.as_ref()?;
        (*seen == Seen::at(desk))
            .then(|| names.get(&id).map(String::as_str))
            .flatten()
    }
    pub fn includes(&self, desk: &Desk, row: &Row, run: &Run) -> bool {
        let group = match self.group {
            1 => run.status == RunStatus::Running,
            2 => run.status == RunStatus::PendingReview,
            3 => run.status == RunStatus::PendingReview && mine(desk, row),
            4 => matches!(
                run.status,
                RunStatus::Failed | RunStatus::Stopped | RunStatus::Returned
            ),
            5 => run.status == RunStatus::Approved,
            _ => true,
        };
        if !group || self.query.is_empty() {
            return group;
        }
        let q = self.query.trim().to_lowercase();
        let parse = |s: &str| s.trim().trim_start_matches('#').parse::<Id>().ok();
        if let Some(work) = q.strip_prefix("工作") {
            if let Some((a, b)) = work.split_once("执行")
                && let (Some(item), Some(attempt)) = (parse(a), parse(b))
            {
                return (row.item.id, run.id) == (item, attempt);
            }
            if let Some(item) = parse(work) {
                return row.item.id == item;
            }
        }
        if let Some(attempt) = q.strip_prefix("执行").and_then(parse) {
            return run.id == attempt;
        }
        let matches = |text: &str| text.to_lowercase().contains(&q);
        let number = |id: Id| {
            let query = q.strip_prefix('#').unwrap_or(&q);
            !query.is_empty() && id.to_string().contains(query)
        };
        if matches(&row.item.title)
            || number(row.item.id)
            || number(row.item.home)
            || number(run.id)
            || desk
                .scopes
                .iter()
                .any(|scope| scope.id == row.item.home && matches(&scope.name))
        {
            return true;
        }
        let id = match &run.executor {
            Performer::Agent(name) => return matches(name) || matches("Agent"),
            Performer::Person(name) => return matches(name),
            Performer::Member(id) => *id,
            Performer::Me => run.assigned_by,
        };
        number(id)
            || self.label(desk, id).is_some_and(matches)
            || (id == desk.user_id() && (matches("我") || matches(desk.user_name())))
    }
}

fn apply(ui: &mut Ui) -> Action {
    ui.inspect = false;
    ui.run_index = 0;
    ui.run_scroll = 0;
    if let Some(board) = &mut ui.tasks.background {
        board.refresh_filter(&ui.desk);
    } else {
        ui.item_index = 0;
        ui.rebuild(None);
    }
    Action::Draw
}

fn filter_mut(state: &mut State) -> &mut Filter {
    match &mut state.background {
        Some(board) => &mut board.filter,
        None => &mut state.scope,
    }
}

pub(super) fn begin(ui: &mut Ui, key: KeyCode) -> Action {
    let tabs = if agents(ui) {
        TABS.len()
    } else {
        TABS.len() - 1
    };
    let filter = filter_mut(&mut ui.tasks);
    if key == KeyCode::Char('f') {
        filter.group = (filter.group + 1) % tabs;
        apply(ui)
    } else {
        ui.tasks.query = Some(filter.query.clone());
        Action::Draw
    }
}

pub(super) fn input(ui: &mut Ui, event: Event) -> Action {
    use KeyCode::*;
    let Some(mut query) = ui.tasks.query.take() else {
        return Action::Draw;
    };
    match event {
        Event::Key(k) if k.kind != KeyEventKind::Release => match k.code {
            Esc => return Action::Draw,
            Enter if k.kind == KeyEventKind::Press => {
                filter_mut(&mut ui.tasks).query = query.trim().to_owned();
                apply(ui);
                return load_names(ui);
            }
            Backspace => {
                query.pop();
            }
            Char('u') if k.modifiers.contains(KeyModifiers::CONTROL) => query.clear(),
            Char(ch)
                if !k
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && query.len() + ch.len_utf8() <= 256
                    && !ch.is_control()
                    && escaped(&ch.to_string()) == ch.to_string() =>
            {
                query.push(ch)
            }
            _ => {}
        },
        Event::Paste(text) if text.len() + query.len() <= 256 => {
            let text = text.replace(['\n', '\r'], " ");
            if !text.contains(char::is_control) && escaped(&text) == text {
                query.push_str(&text)
            }
        }
        _ => {}
    }
    ui.tasks.query = Some(query);
    Action::Draw
}

pub(super) fn load_names(ui: &Ui) -> Action {
    if !agents(ui)
        && ui.offline.is_none()
        && ui
            .tasks
            .scope
            .names
            .as_ref()
            .is_none_or(|(seen, _)| *seen != Seen::at(&ui.desk))
        && ui
            .desk
            .view
            .rows
            .iter()
            .filter(|r| !r.item.inbox)
            .flat_map(|r| &r.item.execution.runs)
            .any(|r| match r.executor {
                Performer::Member(id) => id != ui.desk.user_id(),
                Performer::Me => r.assigned_by != ui.desk.user_id(),
                _ => false,
            })
    {
        Request::send(&ui.desk, Operation::Members)
    } else {
        Action::Draw
    }
}

pub(super) fn header(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) -> Rect {
    let filter = ui
        .tasks
        .background
        .as_ref()
        .map_or(&ui.tasks.scope, |board| &board.filter);
    if let Some(query) = &ui.tasks.query {
        let [bar, body] = Layout::vertical([Length(1), Min(0)]).areas(area);
        let prompt = Line::styled(format!(" 筛选  {query}"), theme.accent());
        let length = prompt.width() as u16;
        let start = length.saturating_sub(bar.width.saturating_sub(1));
        frame.render_widget(Paragraph::new(prompt).scroll((0, start)), bar);
        if !bar.is_empty() {
            frame.set_cursor_position((bar.x + length - start, bar.y));
        }
        return body;
    }
    if ui.inspect || area.height < 3 || (agents(ui) && filter.query.is_empty()) {
        return area;
    }
    let [bar, body] = Layout::vertical([Length(1), Min(1)]).areas(area);
    let mut line = Line::from(Span::styled(
        format!(" {} ", TABS[filter.group]),
        theme.accent(),
    ));
    if !filter.query.is_empty() {
        line.push_span(Span::styled(format!(" / {} ", filter.query), theme.title()));
    }
    if !agents(ui) {
        if ui.offline.is_some() {
            line.push_span(" 待复核 — · 本人复核 —");
        } else {
            let mut pending = 0;
            let mut assigned = 0;
            for row in &ui.desk.view.rows {
                if !row.item.inbox
                    && row
                        .item
                        .execution
                        .runs
                        .last()
                        .is_some_and(|r| r.status == RunStatus::PendingReview)
                {
                    pending += 1;
                    assigned += usize::from(mine(&ui.desk, row));
                }
            }
            let ready = if ui.busy || ui.desk.write_status() != WriteStatus::Ready {
                0
            } else {
                assigned
            };
            line.push_span(format!(
                " 待复核 {pending} · 本人复核 {assigned} · 当前可提交 {ready}"
            ));
        }
    }
    frame.render_widget(line, bar);
    body
}
