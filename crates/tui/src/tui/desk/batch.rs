//! Multi-selection is window-local. Only submitting the form creates a shared
//! draft. The resident still reviews and applies the selected changes.
use super::*;
use crate::tui::daily::escaped;
use anyhow::ensure;
use chrono::{NaiveDate, TimeDelta};
use crossterm::event::KeyCode::*;
use mcbtodo_client::desk::shift_block;
use mcbtodo_domain::planning::MAX_PLAN_ROWS;
use mcbtodo_domain::workspace::{Cursor, TimeBlock};
use ratatui::{Frame, layout::Rect};

#[derive(Default)]
pub(super) struct Batch {
    pub(super) ids: Vec<Id>,
    at: Option<Cursor>,
    count: usize,
    form: Option<Form>,
    viewport: ReviewViewport,
}
struct Form {
    from: Option<NaiveDate>,
    input: String,
    date: NaiveDate,
    selected: usize,
    durations_reviewed: bool,
}
#[derive(Debug, PartialEq, Eq)]
enum Kind {
    Shift(i64),
    Slots(TimeBlock),
}
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Request {
    ids: Vec<Id>,
    at: Cursor,
    scope: Id,
    date: NaiveDate,
    kind: Kind,
}
impl Request {
    fn changed_durations(&self, desk: &Desk) -> usize {
        let Kind::Slots(first) = self.kind else {
            return 0;
        };
        let duration = first.end - first.start;
        self.ids
            .iter()
            .filter(|id| {
                desk.view
                    .rows
                    .iter()
                    .find(|r| r.item.id == **id)
                    .and_then(|r| r.item.block)
                    .is_some_and(|b| b.end - b.start != duration)
            })
            .count()
    }
    pub(super) fn run(&self, desk: &mut Desk) -> Result<()> {
        ensure!(
            self.at == desk.view.cursor && desk.scope == self.scope && desk.view.date == self.date,
            "工作区或日期已变化，请重新选择"
        );
        ensure!(desk.can_draft(), "当前范围没有起草权限");
        match self.kind {
            Kind::Shift(days) => desk.propose_shift(&self.ids, days),
            Kind::Slots(first) => desk.propose_slot_block(&self.ids, first),
        }
    }
}

/// Stable Kahn ordering over the explicitly selected, authorized work IDs.
/// A prerequisite outside the selection is never added implicitly.
fn dependency_order(desk: &Desk, ids: &[Id]) -> Option<Vec<Id>> {
    let positions: HashMap<_, _> = ids.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    let mut successors = vec![Vec::new(); ids.len()];
    let mut unmet = vec![0usize; ids.len()];
    for row in &desk.view.rows {
        let Some(&target) = positions.get(&row.item.id) else {
            continue;
        };
        for &source in row.requires.iter().filter_map(|id| positions.get(id)) {
            unmet[target] += 1;
            successors[source].push(target);
        }
    }
    let mut ready = (0..ids.len())
        .filter(|&i| unmet[i] == 0)
        .collect::<std::collections::BTreeSet<_>>();
    let mut order = Vec::with_capacity(ids.len());
    while let Some(i) = ready.pop_first() {
        order.push(ids[i]);
        for &j in &successors[i] {
            unmet[j] -= 1;
            if unmet[j] == 0 {
                ready.insert(j);
            }
        }
    }
    (order.len() == ids.len() && order != ids).then_some(order)
}
impl Batch {
    pub(super) fn editing(&self) -> bool {
        self.form.is_some()
    }
    pub(super) fn current(&self, desk: &Desk) -> bool {
        self.at.as_ref().is_none_or(|at| at == &desk.view.cursor)
    }
    fn toggle(&mut self, desk: &Desk, id: Id) {
        if let Some(i) = self.ids.iter().position(|&other| id == other) {
            self.ids.remove(i);
        } else {
            self.at = Some(desk.view.cursor.clone());
            self.ids.push(id);
        }
        if self.ids.is_empty() {
            self.at = None;
            self.count = 0;
        }
    }
    fn request(&self, desk: &Desk) -> Result<Request> {
        let form = self.form.as_ref().context("未打开批量排期")?;
        ensure!(
            self.current(desk) && form.date == desk.view.date,
            "工作区或日期已变化，请按 Esc 后重新选取"
        );
        let kind = if let Some(base) = form.from {
            let target: NaiveDate = form.input.parse().context("输入目标日期 YYYY-MM-DD")?;
            let delta = (target - base).num_days();
            ensure!(delta != 0, "请选择不同日期");
            Kind::Shift(delta)
        } else {
            let mut parts = form.input.split_whitespace();
            let a = parts.next().context("填写首项的起止时间")?;
            let b = parts.next().context("填写结束时间")?;
            ensure!(parts.next().is_none(), "只需输入起止时间");
            let start = if a.contains('T') {
                a.to_owned()
            } else {
                format!("{}T{a}", form.date)
            };
            let block = mcbtodo_domain::edit::parse_block(&start, b, desk.zone)
                .map_err(anyhow::Error::msg)?;
            Kind::Slots(TimeBlock {
                start: block.start_utc(),
                end: block.end_utc(),
            })
        };
        Ok(Request {
            ids: self.ids.clone(),
            at: desk.view.cursor.clone(),
            date: form.date,
            scope: desk.scope,
            kind,
        })
    }
    fn preview(&self, desk: &Desk) -> Result<String> {
        let request = self.request(desk)?;
        let form = self.form.as_ref().context("请先打开排期")?;
        let mut lines = vec!["按选择顺序创建共享草案。提交计划前，日程保持原样。".into()];
        ensure!(
            self.ids.len() <= MAX_PLAN_ROWS,
            "一次最多安排 {MAX_PLAN_ROWS} 个时段"
        );
        let mut appointments = 0;
        let changed = request.changed_durations(desk);
        if changed > 0 {
            let prompt = if form.durations_reviewed {
                "已核对时长，再按 Enter 创建共享草案"
            } else {
                "请按 Enter 核对时长"
            };
            lines.push(format!("有 {changed} 项将改变原时长 · {prompt}"));
        }
        if form.from.is_none() && dependency_order(desk, &self.ids).is_some() {
            lines.push("建议先排前置工作 · F2 使用前置优先顺序".into());
        }
        let format_block = |block: TimeBlock| {
            format!(
                "{} – {}（{} 分钟）",
                block.start.with_timezone(&desk.zone).format("%F %R %:z"),
                block.end.with_timezone(&desk.zone).format("%F %R %:z"),
                (block.end - block.start).num_minutes()
            )
        };
        for (i, id) in self.ids.iter().enumerate() {
            let row = desk
                .view
                .rows
                .iter()
                .find(|r| r.item.id == *id)
                .context("工作已移出")?;
            if let Kind::Shift(days) = request.kind {
                ensure!(row.item.block.is_some(), "请为未排期的工作选用连续排期");
                appointments += 1 + row.item.extra_blocks.len();
                ensure!(
                    appointments <= MAX_PLAN_ROWS,
                    "一次最多安排 {MAX_PLAN_ROWS} 个时段，请减少所选工作"
                );
                let mut shifted = Vec::<TimeBlock>::new();
                for (n, old) in row.item.blocks().enumerate() {
                    let next = shift_block(old, days, desk.zone)
                        .context("日期或时刻不确定，请单独安排")?;
                    ensure!(
                        shifted
                            .iter()
                            .all(|b| b.end <= next.start || next.end <= b.start),
                        "改期后同一工作的时段重叠，请逐段编辑"
                    );
                    shifted.push(next);
                    lines.push(format!(
                        "  {}. {} {} · 第{}/{}段\n   原  {}\n   新  {}",
                        i + 1,
                        items::code(*id),
                        escaped(&row.item.title),
                        n + 1,
                        1 + row.item.extra_blocks.len(),
                        format_block(old),
                        format_block(next)
                    ));
                }
                continue;
            }
            let Kind::Slots(first) = request.kind else {
                unreachable!()
            };
            ensure!(
                row.item.extra_blocks.is_empty(),
                "多段排期请用整体改期，或退出多选后逐段编辑"
            );
            let block = {
                let step = first.end - first.start;
                let shift = step.checked_mul(i.try_into()?).context("时间超出范围")?;
                TimeBlock {
                    start: first
                        .start
                        .checked_add_signed(shift)
                        .context("时间超出范围")?,
                    end: first
                        .end
                        .checked_add_signed(shift)
                        .context("时间超出范围")?,
                }
            };
            lines.push(format!(
                "{} {}. {} {}\n   原  {}\n   新  {}",
                if form.from.is_none() && form.selected == i {
                    "›"
                } else {
                    " "
                },
                i + 1,
                items::code(*id),
                escaped(&row.item.title),
                row.item.block.map_or_else(|| "未安排".into(), format_block),
                format_block(block)
            ));
        }
        Ok(lines.join("\n"))
    }
}

pub(super) fn draw(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    let Some(form) = &ui.batch.form else {
        return;
    };
    let title = if form.from.is_some() {
        "整体改期"
    } else {
        "连续排期"
    };
    let text = ui.batch.preview(&ui.desk).unwrap_or_else(|e| e.to_string());
    let action = if form.from.is_some() {
        "←→ 改期"
    } else if form.durations_reviewed {
        "已核对时长 · Enter 创建共享草案"
    } else {
        "Tab 选行 · Shift+↑↓ 调序 · F2 前置优先"
    };
    let [head, input, body] = ratatui::layout::Layout::vertical([
        ratatui::layout::Constraint::Length(1),
        ratatui::layout::Constraint::Length(1),
        ratatui::layout::Constraint::Min(1),
    ])
    .areas(area);
    frame.render_widget(
        ratatui::text::Span::styled(
            format!(
                " {title}  ·  已选 {} 项  ·  {}  ·  {action}",
                ui.batch.ids.len(),
                ui.desk.zone
            ),
            theme.title(),
        ),
        head,
    );
    frame.render_widget(
        ratatui::text::Span::styled(
            format!(
                " › {}▏  {}",
                form.input,
                if form.from.is_none() {
                    ui.batch
                        .ids
                        .get(form.selected)
                        .and_then(|id| ui.desk.view.rows.iter().find(|r| r.item.id == *id))
                        .map_or_else(String::new, |r| {
                            format!("第 {} 项  {}", form.selected + 1, escaped(&r.item.title))
                        })
                } else {
                    String::new()
                }
            ),
            theme.accent(),
        ),
        input,
    );
    ui.batch
        .viewport
        .draw(frame, body, " 共享草案预览 ", &text, theme);
}
pub(super) fn input(ui: &mut Ui, event: Event) -> Action {
    let Some(form) = &mut ui.batch.form else {
        return Action::Draw;
    };
    ui.error = None;
    if !matches!(&event,Event::Key(k) if matches!(k.code, Enter|PageUp|PageDown|Home|End) || k.kind==KeyEventKind::Release)
    {
        form.durations_reviewed = false;
    }
    let field = &mut form.input;
    match event {
        Event::Paste(s) if s.len() <= 70 && s.chars().all(|c| c.is_ascii_graphic() || c == ' ') => {
            *field = s
        }
        Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
            Esc => ui.batch.form = None,
            Enter if key.kind == KeyEventKind::Press => {
                match ui
                    .batch
                    .preview(&ui.desk)
                    .and_then(|_| ui.batch.request(&ui.desk))
                {
                    Ok(r) => {
                        if r.changed_durations(&ui.desk) > 0
                            && let Some(form) = ui.batch.form.as_mut()
                            && !form.durations_reviewed
                        {
                            form.durations_reviewed = true;
                            ui.batch.viewport = Default::default();
                            return Action::Draw;
                        }
                        return Action::Send(Submission::Batch(Box::new(r)));
                    }
                    Err(e) => ui.error = Some(e.to_string()),
                }
            }
            Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => field.clear(),
            Char(c)
                if field.len() < 70
                    && !c.is_control()
                    && !key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                field.push(c)
            }
            Backspace => {
                field.pop();
            }
            Tab | BackTab if form.from.is_none() && !ui.batch.ids.is_empty() => {
                let len = ui.batch.ids.len();
                form.selected = (form.selected + if key.code == Tab { 1 } else { len - 1 }) % len;
            }
            Up | Down if form.from.is_none() && key.modifiers.contains(KeyModifiers::SHIFT) => {
                let row = form.selected;
                let next = if key.code == Up {
                    row.saturating_sub(1)
                } else {
                    (row + 1).min(ui.batch.ids.len().saturating_sub(1))
                };
                if row != next && ui.batch.current(&ui.desk) {
                    ui.batch.ids.swap(row, next);
                    ui.batch.form.as_mut().unwrap().selected = next;
                }
            }
            F(2) if form.from.is_none() && key.kind == KeyEventKind::Press => {
                if !ui.batch.current(&ui.desk) {
                    ui.error = Some("工作区已变化，请重新选择".into());
                } else if let Some(order) = dependency_order(&ui.desk, &ui.batch.ids) {
                    ui.batch.ids = order;
                    ui.batch.form.as_mut().unwrap().selected = 0;
                    ui.batch.viewport = Default::default();
                }
            }
            Left | Right if let Some(base) = form.from => {
                let day = field.parse::<NaiveDate>().unwrap_or(base);
                if let Some(target) =
                    day.checked_add_signed(TimeDelta::days(if key.code == Right { 1 } else { -1 }))
                {
                    *field = target.to_string();
                }
            }
            other => ui.batch.viewport.scroll(other),
        },
        _ => {}
    }
    Action::Draw
}
pub(super) fn open(ui: &mut Ui, shift: bool, days: i64) -> Action {
    let result = || -> Result<Form> {
        ensure!(ui.desk.can_draft(), "当前范围没有起草权限");
        ensure!(ui.batch.current(&ui.desk), "工作区已变化，请取消并重新选择");
        let from = if shift {
            ensure!(
                ui.batch.ids.len() >= 2
                    || ui.batch.ids.first().is_some_and(|id| ui
                        .desk
                        .view
                        .rows
                        .iter()
                        .any(|row| row.item.id == *id && !row.item.extra_blocks.is_empty())),
                "整体改期至少选择两项工作或一项多段排期工作"
            );
            ensure!(
                ui.batch.ids.iter().all(|id| ui
                    .desk
                    .view
                    .rows
                    .iter()
                    .any(|r| r.item.id == *id && r.item.block.is_some())),
                "整体改期需要全部工作已有时间。未排期请使用连续排期"
            );
            let id = ui.batch.ids.first().context("请先选择工作")?;
            let row = ui
                .desk
                .view
                .rows
                .iter()
                .find(|r| r.item.id == *id)
                .context("工作已移出")?;
            Some(
                row.item
                    .block
                    .context("未排期工作请选连续排期")?
                    .start
                    .with_timezone(&ui.desk.zone)
                    .date_naive(),
            )
        } else {
            None
        };
        let input = if let Some(date) = from {
            date.checked_add_signed(TimeDelta::try_days(days).context("日期超出范围")?)
                .context("日期超出范围")?
                .to_string()
        } else {
            String::new()
        };
        Ok(Form {
            from,
            input,
            date: ui.desk.view.date,
            selected: 0,
            durations_reviewed: false,
        })
    };
    match result() {
        Ok(f) => {
            ui.batch.form = Some(f);
            ui.batch.viewport = Default::default();
        }
        Err(e) => ui.error = Some(e.to_string()),
    }
    Action::Draw
}
pub(super) fn extend(ui: &mut Ui, end: usize) -> Action {
    if !ui.batch.current(&ui.desk) {
        ui.batch = Default::default();
        ui.error = Some("工作区已变化，请重新选择".into());
        return Action::Draw;
    }
    let start = ui.item_index;
    for n in 0..=start.abs_diff(end) {
        let i = if start <= end { start + n } else { start - n };
        let row = &ui.desk.view.rows[ui.items[i]];
        if row.item.status.is_active() && !ui.batch.ids.contains(&row.item.id) {
            ui.batch.toggle(&ui.desk, row.item.id);
        }
    }
    ui.item_index = end;
    ui.desk.focus = ui.focus();
    Action::Draw
}
pub(super) fn key(ui: &mut Ui, key: KeyEvent) -> Option<Action> {
    if key
        .modifiers
        .intersects(KeyModifiers::ALT | KeyModifiers::CONTROL)
    {
        return None;
    }
    let code = key.code;
    let active = !ui.batch.ids.is_empty();
    if active && code == Esc {
        ui.batch = Default::default();
        return Some(Action::Draw);
    }
    if active && !ui.batch.current(&ui.desk) {
        ui.error = Some("工作区已更新，多选已清除，请重新选择".into());
        ui.batch = Default::default();
        return Some(Action::Draw);
    }
    match code {
        Char('v' | 'V') | Char(' ') if active || code != Char(' ') => {
            if key.kind == KeyEventKind::Press
                && let Some(row) = ui.row()
                && row.item.status.is_active()
            {
                let id = row.item.id;
                ui.batch.toggle(&ui.desk, id);
            }
        }
        Char('%') => {
            ui.batch.ids = ui
                .items
                .iter()
                .map(|&i| &ui.desk.view.rows[i].item)
                .filter(|item| item.status.is_active())
                .map(|item| item.id)
                .collect();
            ui.batch.at = (!ui.batch.ids.is_empty()).then(|| ui.desk.view.cursor.clone());
        }
        Char(n @ '0'..='9') if active && (n != '0' || ui.batch.count > 0) => {
            ui.batch.count =
                (ui.batch.count * 10 + (n as usize - '0' as usize)).min(ui.items.len());
        }
        Char('j' | 'k') | Down | Up
            if active && (ui.batch.count > 0 || key.modifiers.contains(KeyModifiers::SHIFT)) =>
        {
            for _ in 0..std::mem::take(&mut ui.batch.count).max(1) {
                super::super::workbench::move_cursor(&mut ui.item_index, ui.items.len(), code);
                if let Some(item) = ui.row().map(|r| &r.item)
                    && item.status.is_active()
                    && !ui.batch.ids.contains(&item.id)
                {
                    ui.batch.ids.push(item.id);
                }
            }
            ui.desk.focus = ui.focus();
        }
        Char('m') if active => return Some(open(ui, true, 1)),
        Enter if active => return Some(open(ui, false, 0)),
        Char('t' | 'e' | 'x' | 'n' | 'd' | 'a' | '+' | 'A' | 'R') if active => {
            ui.error = Some("按 Esc 退出多选后再操作单项".into())
        }
        _ => return None,
    }
    Some(Action::Draw)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::desk::tests::{board, key, screen};
    use std::sync::Arc;
    #[test]
    fn continuous_slots_can_reorder_but_require_a_fresh_duration_check() {
        let mut ui = board();
        key(&mut ui, F(8));
        key(&mut ui, Char('%'));
        let original = ui.batch.ids.clone();
        let rows = &mut Arc::make_mut(&mut ui.desk.view).rows;
        let row = rows
            .iter_mut()
            .find(|row| row.item.id == original[0])
            .unwrap();
        row.requires = vec![original[1]];
        row.item.block = Some(TimeBlock {
            start: "2026-12-19T23:00:00Z".parse().unwrap(),
            end: "2026-12-20T00:00:00Z".parse().unwrap(),
        });
        key(&mut ui, Enter);
        ui.handle(Event::Paste("09:00 09:30".into()));
        let view = screen(&ui, 120, 24);
        assert!(
            view.contains("前置优先") && view.contains("改变原时长"),
            "{view}"
        );
        key(&mut ui, F(2));
        assert_eq!(ui.batch.ids, [original[1], original[0]]);
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        key(&mut ui, Tab);
        ui.handle(Event::Key(KeyEvent::new(Up, KeyModifiers::SHIFT)));
        assert_eq!(ui.batch.ids, original);
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        assert!(screen(&ui, 120, 24).contains("已核对时长"));
        assert!(
            matches!(key(&mut ui, Enter), Action::Send(Submission::Batch(r)) if r.ids == original)
        );
    }
    #[test]
    fn selection_order_is_the_draft_order_and_stale_selection_cannot_submit() {
        let mut ui = board();
        key(&mut ui, F(8));
        key(&mut ui, End);
        key(&mut ui, Char('V'));
        key(&mut ui, Char('1'));
        key(&mut ui, Char('k'));
        let order = ui
            .desk
            .view
            .rows
            .iter()
            .rev()
            .map(|r| r.item.id)
            .collect::<Vec<_>>();
        assert_eq!(ui.batch.ids, order);
        key(&mut ui, F(6));
        key(&mut ui, F(8));
        key(&mut ui, Enter);
        ui.handle(Event::Paste("09:30 10:00".into()));
        let preview = screen(&ui, 120, 24);
        assert!(
            preview.contains("10:30") && preview.contains("连续排期"),
            "{preview}"
        );
        assert!(matches!(key(&mut ui,Enter),Action::Send(Submission::Batch(r)) if r.ids==order));
        Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        assert!(ui.error.as_ref().unwrap().contains("已变化"));
        key(&mut ui, Esc);
        key(&mut ui, Esc);
        assert!(ui.batch.ids.is_empty());
    }
    #[test]
    fn segment_preview_counts_every_interval_and_rejects_flattening() {
        let mut ui = board();
        let block = |n| {
            let start = "2026-12-19T02:00:00Z"
                .parse::<chrono::DateTime<chrono::Utc>>()
                .unwrap()
                + TimeDelta::days(n);
            TimeBlock {
                start,
                end: start + TimeDelta::minutes(30),
            }
        };
        let row = &mut Arc::make_mut(&mut ui.desk.view).rows[0];
        row.item.block = Some(block(0));
        row.item.extra_blocks = vec![block(2)];
        key(&mut ui, F(8));
        key(&mut ui, Char('v'));
        key(&mut ui, Char('m'));
        let preview = ui.batch.preview(&ui.desk).unwrap();
        for text in ["第1/2段", "第2/2段", "2026-12-20 10:00", "2026-12-22 10:00"] {
            assert!(preview.contains(text), "{preview}");
        }
        key(&mut ui, Esc);
        key(&mut ui, Enter);
        ui.handle(Event::Paste("09:00 09:30".into()));
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        assert!(ui.error.as_ref().unwrap().contains("多段排期"));
        key(&mut ui, Esc);
        let row = &mut Arc::make_mut(&mut ui.desk.view).rows[0];
        row.item.extra_blocks = (1..=MAX_PLAN_ROWS).map(|n| block(n as i64)).collect();
        key(&mut ui, Char('m'));
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        assert!(
            ui.error
                .as_ref()
                .unwrap()
                .contains(&format!("{MAX_PLAN_ROWS} 个时段"))
        );
    }

    #[test]
    fn shift_uses_first_local_day_and_cancel_preserves_selection() {
        let mut ui = board();
        let view = Arc::make_mut(&mut ui.desk.view);
        for row in &mut view.rows {
            row.item.block = Some(TimeBlock {
                start: "2026-12-19T23:00:00Z".parse().unwrap(),
                end: "2026-12-20T00:00:00Z".parse().unwrap(),
            });
        }
        key(&mut ui, F(8));
        key(&mut ui, Char('%'));
        key(&mut ui, Char('m'));
        key(&mut ui, Right);
        assert_eq!(ui.batch.form.as_ref().unwrap().input, "2026-12-22");
        assert_eq!(ui.batch.request(&ui.desk).unwrap().kind, Kind::Shift(2));
        key(&mut ui, Esc);
        assert_eq!(ui.batch.ids.len(), 2);
        key(&mut ui, Char(':'));
        ui.handle(Event::Paste("plan -1d".into()));
        key(&mut ui, Enter);
        assert_eq!(ui.batch.request(&ui.desk).unwrap().kind, Kind::Shift(-1));
    }
}
