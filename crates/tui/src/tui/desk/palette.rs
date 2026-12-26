//! Commands reuse board actions. Recheck the original selection before dispatch.
mod schedule;
use super::*;
use crate::tui::daily::escaped;
use ratatui::{
    Frame,
    layout::{
        Constraint::{Length, Min},
        Layout, Rect,
    },
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};

#[derive(Clone, Copy)]
enum Command {
    Go(Page),
    Key(KeyCode),
    Find,
    Global,
    Today,
    Tomorrow,
    Day,
    Details,
    Multi,
    Append,
    Models,
    Agents,
    Travel(bool),
    Replay(bool),
    NewWindow,
    Quit,
}
struct Choice(&'static str, &'static str, &'static str, Command);

impl Choice {
    fn exact(&self, query: &str) -> bool {
        self.0 == query
            || self
                .1
                .split_whitespace()
                .any(|word| word.eq_ignore_ascii_case(query))
    }
}

use Command::*;
use KeyCode::*;
const CHOICES: &[Choice] = &[
    Choice("搜索工作", "find", "/", Find),
    Choice("全局查找", "global search", "Ctrl+K", Global),
    Choice("收件箱", "inbox", "B", Go(Page::Inbox)),
    Choice("日程 · 周历", "week", "F6", Go(Page::Week)),
    Choice("日程 · 月历", "month", "F7", Go(Page::Month)),
    Choice("工作项", "items outline 大纲 列表", "F8", Go(Page::Items)),
    Choice("今日工作台", "board workbench", "0", Go(Page::Today)),
    Choice("回到今天", "today day", "Ctrl+G", Today),
    Choice("手账", "journal", "J", Go(Page::Journal)),
    Choice("关系图", "graph canvas", "F9", Go(Page::Graph)),
    Choice("目录与集合", "library files", "L", Go(Page::Library)),
    Choice("计划审阅", "plans", "p", Key(Char('p'))),
    Choice("会话", "chat", "c", Key(Char('c'))),
    Choice("切换模型", "model models", "会话 F6", Models),
    Choice(
        "连接 Agent 与本机模型",
        "agent agents connections cli codex opencode 终端",
        "会话 F8",
        Agents,
    ),
    Choice("任务中心", "center", "T", Go(Page::Center)),
    Choice("操作历史", "history", "H", Go(Page::History)),
    Choice("活动与回执", "activity receipts", "Y", Key(Char('Y'))),
    Choice("切换工作范围", "scope", "s", Key(Char('s'))),
    Choice("明天", "tomorrow", "", Tomorrow),
    Choice("转到日期", "date", "date +2d", Day),
    Choice("新建工作", "add new", "a", Key(Char('a'))),
    Choice("改名", "rename edit 编辑", "e", Key(Char('e'))),
    Choice(
        "安排时间或整体改期",
        "schedule plan time move 排期 改期",
        "t",
        Key(Char('t')),
    ),
    Choice("追加时段", "append 追加", ":append", Append),
    Choice("标为完成", "done 完成", "x", Key(Char('x'))),
    Choice("截止日期", "due", "d", Key(Char('d'))),
    Choice("取消排期", "unschedule", "n", Key(Char('n'))),
    Choice("查看工作详情", "detail details why", "", Details),
    Choice("切换多选", "select multi 选区", "v", Multi),
    Choice("后退", "back 返回", "Alt+←", Travel(false)),
    Choice("前进", "forward", "Alt+→", Travel(true)),
    Choice("撤销", "undo 撤回", "Ctrl+Z", Replay(false)),
    Choice("重做", "redo", "Ctrl+Y", Replay(true)),
    Choice("在新窗口打开当前工作区", "window", "Ctrl+N", NewWindow),
    Choice("切换深浅色", "theme light dark", "C", Key(Char('C'))),
    Choice("账号与成员权限", "accounts members grants", "F2", Key(F(2))),
    Choice(
        "设置和个人资料",
        "settings profile preferences",
        "F3",
        Key(F(3)),
    ),
    #[cfg(target_os = "linux")]
    Choice("另开已有工作区", "workspace vault", "O", Key(Char('O'))),
    Choice("快捷键", "help", "F1", Key(F(1))),
    Choice("退出", "quit", "q", Quit),
];

pub(super) struct Picker {
    find: bool,
    text: String,
    selected: usize,
    target: (u64, Option<Id>),
}

pub(super) fn matches(row: &Row, query: &str) -> bool {
    calendar::visible(row)
        && (query.is_empty()
            || row.item.title.to_lowercase().contains(query)
            || if let Some(code) = query.strip_prefix('#') {
                let id = row.item.id.to_string();
                !code.is_empty() && (id.starts_with(code) || id.ends_with(code))
            } else {
                row.item.id.to_string().contains(query)
            })
}

impl Picker {
    fn choices(&self) -> impl Iterator<Item = &'static Choice> {
        let input = self.text.trim().to_lowercase();
        let query = input
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_owned();
        let whole = CHOICES.iter().any(|c| c.exact(&query));
        CHOICES.iter().filter(move |c| {
            if whole {
                c.exact(&query)
            } else {
                c.0.contains(&query) || c.1.contains(&query)
            }
        })
    }

    fn matches(&self, ui: &Ui) -> Vec<usize> {
        let query = self.text.trim().to_lowercase();
        ui.desk
            .view
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| matches(row, &query).then_some(index))
            .collect()
    }

    pub(super) fn focus(&self, ui: &Ui) -> Option<Id> {
        if !self.find {
            return None;
        }
        self.matches(ui)
            .get(self.selected)
            .map(|&i| ui.desk.view.rows[i].item.id)
    }
    pub(super) fn retain(&mut self, ui: &Ui, id: Option<Id>) {
        if self.find {
            self.selected = self
                .matches(ui)
                .iter()
                .position(|&i| Some(ui.desk.view.rows[i].item.id) == id)
                .unwrap_or_default();
        }
    }

    fn append(&mut self, s: &str) {
        if self.text.len() + s.len() <= 512 && escaped(s) == s {
            self.text.push_str(s);
            self.selected = 0;
        }
    }
}

impl Ui {
    fn picker_date(&mut self, command: Command, arg: &str) -> Action {
        let today = chrono::Utc::now()
            .with_timezone(&self.desk.zone)
            .date_naive();
        let date = match command {
            Today => {
                return self.request_day(
                    None,
                    if self.page.calendar() {
                        self.page
                    } else {
                        Page::Today
                    },
                );
            }
            Tomorrow => today.succ_opt(),
            _ => schedule::resolve_day(arg, self.desk.view.date, today),
        };
        if let Some(day) = date {
            let page = if self.page.calendar() {
                self.page
            } else {
                Page::Today
            };
            self.request_day(Some(day), page)
        } else {
            self.error = Some("输入 date YYYY-MM-DD、date +2d 或 date -1d".into());
            Action::Draw
        }
    }
    pub(super) fn open_picker(&mut self, find: bool) -> Action {
        self.palette = Some(Picker {
            find,
            text: String::new(),
            selected: 0,
            target: (self.version, self.focus()),
        });
        Action::Draw
    }

    fn check_palette_work(&self, command: Command, arg: &str) -> Result<(), &'static str> {
        if !self.page.work() || self.page == Page::Center || self.lane == PLAN {
            return Err("请先在日程或工作项中选择工作");
        }
        let row = self.row().ok_or("请先选择工作")?;
        let selected = !self.batch.ids.is_empty();
        let shifting = selected && matches!(command, Key(Char('t'))) && !arg.is_empty();
        if selected && !matches!(command, Multi) && !shifting {
            return Err("请先退出多选，或输入 schedule 和目标日期整体改期");
        }
        if matches!(command, Append) {
            if self.desk.drafting() {
                return Err("请先退出草拟模式，追加时段将直接写入日程");
            }
            if row.item.inbox || self.offline.is_some() {
                return Err("请先连接工作区并选择已整理的工作");
            }
        }
        if matches!(command, Details) {
            return Ok(());
        }
        if !(self.desk.can_write_work()
            || (matches!(command, Key(Char('t' | 'n')))
                && super::calendar::segments::can_schedule(&self.desk))
            || ((shifting || matches!(command, Multi)) && self.desk.can_draft()))
        {
            return Err("当前范围缺少 write 权限");
        }
        if !shifting && !row.item.status.is_active() {
            return Err("这项工作已结束");
        }
        if self.page == Page::Graph && !self.inspect {
            return Err("请先按 F4 核对中心工作");
        }
        if self.page.calendar()
            && matches!(command, Key(Char('x' | 'n')))
            && !self.inspect
            && (!self.wide.get() || self.hide_details)
        {
            return Err("请先展开日程详情，核对要修改的工作");
        }
        Ok(())
    }

    fn palette_command(&mut self, picker: &Picker, choice: &Choice) -> Action {
        let query = picker.text.trim();
        let arg = query
            .split_once(char::is_whitespace)
            .map_or("", |(_, s)| s.trim());
        let command = choice.3;
        if !arg.is_empty() && !matches!(command, Day | Append | Key(Char('a' | 'e' | 't'))) {
            self.error = Some("这条命令不接受参数".into());
            return Action::Draw;
        }
        if matches!(command, Replay(_) | Key(Char('x' | 'n')))
            && !query.is_empty()
            && !choice.exact(query)
        {
            self.error = Some("请完整输入命令，或从空白面板选择操作".into());
            return Action::Draw;
        }
        let work = matches!(
            command,
            Details | Multi | Append | Key(Char('x' | 'n' | 'e' | 't' | 'd'))
        );
        if (work || matches!(command, Replay(_))) && picker.target != (self.version, self.focus()) {
            self.error = Some("工作区或选中项已变化，请重新核对后打开命令面板".into());
            return Action::Draw;
        }
        if work && let Err(message) = self.check_palette_work(command, arg) {
            self.error = Some(message.into());
            return Action::Draw;
        }
        match command {
            Global => search::open(self),
            Today | Day | Tomorrow => self.picker_date(command, arg),
            Go(page) => self.open(page),
            Find => self.open_picker(true),
            Quit => Action::Quit,
            Models => {
                self.open_chat();
                chats::open(self, F(6))
            }
            Agents => connections::open(self),
            NewWindow => Action::Window(windows::Change::New),
            Travel(forward) => self.route(KeyEvent::new(
                if forward { Right } else { Left },
                KeyModifiers::ALT,
            )),
            Replay(redo) => self.replay(redo, KeyEventKind::Press),
            Multi if self.page == Page::Items && !self.inspect => {
                self.route(KeyEvent::new(Char('v'), KeyModifiers::NONE))
            }
            Multi => {
                self.error = Some("请先按 F8 进入工作项列表".into());
                Action::Draw
            }
            Details => {
                self.hide_details = false;
                self.inspect = !self.wide.get() || self.page == Page::Graph;
                Action::Draw
            }
            Append => {
                let action = self.edit(Field::Append);
                if !arg.is_empty()
                    && let Some(input) = self.composer.as_mut()
                {
                    self.error = input.insert(arg);
                }
                action
            }
            Key(Char('t')) if !arg.is_empty() => schedule::preview(self, arg),
            Key(Char('p')) => self.navigate(KeyEvent::new(Char('p'), KeyModifiers::CONTROL)),
            Key(code) => {
                if code == Char('a')
                    && (!self.page.work() || self.lane == PLAN || self.page == Page::Center)
                {
                    self.open(Page::Today);
                }
                let action = self.route(KeyEvent::new(code, KeyModifiers::NONE));
                if !arg.is_empty()
                    && matches!(code, Char('a' | 'e'))
                    && let Some(input) = self.composer.as_mut()
                    && matches!(input.field, Some(Field::Add | Field::Rename))
                {
                    self.error = input.insert(arg);
                }
                action
            }
        }
    }

    pub(super) fn pick(&mut self, event: Event) -> Action {
        let Some(mut picker) = self.palette.take() else {
            return Action::Draw;
        };
        match event {
            Event::Paste(s) => picker.append(&s),
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
                match key.code {
                    Esc => return Action::Draw,
                    Char('u') if ctrl => {
                        picker.text.clear();
                        picker.selected = 0;
                    }
                    Char(' ') if picker.text.is_empty() && !picker.find => {
                        return self.open_picker(true);
                    }
                    Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                        picker.append(c.encode_utf8(&mut [0; 4]))
                    }
                    Backspace => {
                        picker.text.pop();
                        picker.selected = 0;
                    }
                    Enter if key.kind == KeyEventKind::Press => {
                        if picker.find {
                            let hits = picker.matches(self);
                            if let Some(&index) = hits.get(picker.selected) {
                                let focus = self.desk.view.rows[index].item.id;
                                self.open(Page::Items);
                                self.item_filter = Filter::All;
                                self.query = picker.text.trim().into();
                                self.rebuild(Some(focus));
                                return Action::Draw;
                            }
                        } else if let Some(choice) = picker.choices().nth(picker.selected) {
                            return self.palette_command(&picker, choice);
                        }
                    }
                    _ => {
                        let len = if picker.find {
                            picker.matches(self).len()
                        } else {
                            picker.choices().count()
                        };
                        super::super::workbench::move_cursor(&mut picker.selected, len, key.code);
                    }
                }
            }
            _ => {}
        }
        self.palette = Some(picker);
        Action::Draw
    }
}

pub(super) fn draw(frame: &mut Frame<'_>, ui: &Ui, picker: &Picker, theme: Theme) {
    let area = frame.area();
    let popup = area.centered(Length(area.width.min(66)), Length(area.height.min(17)));
    frame.render_widget(Clear, popup);
    let title = if picker.find {
        " 搜索工作 · 标题或编号 "
    } else {
        " 命令面板 "
    };
    let body = if popup.height >= 7 {
        let block = theme.focused_panel(title).style(
            ratatui::style::Style::new()
                .bg(theme.background)
                .fg(theme.text_primary),
        );
        let inner = block.inner(popup);
        frame.render_widget(block, popup);
        inner
    } else {
        popup
    };
    let [input, list, keys] =
        Layout::vertical([Length(1), Min(1), Length(u16::from(body.height >= 4))]).areas(body);
    let prefix = if picker.find { "/ " } else { ": " };
    let line = Line::styled(format!("{prefix}{}", picker.text), theme.accent());
    let width = line.width() as u16;
    let offset = width.saturating_sub(input.width.saturating_sub(1));
    frame.render_widget(Paragraph::new(line).scroll((0, offset)), input);
    if !input.is_empty() {
        frame.set_cursor_position((input.x + (width - offset), input.y));
    }
    let selected = picker.selected;
    let start = selected.saturating_sub(usize::from(list.height) / 2);
    let render = |row: Rect, i: usize, label: String| {
        let (mark, style) = if selected == i {
            ("›", theme.selected())
        } else {
            (" ", theme.secondary())
        };
        (row, Line::styled(format!("{mark} {label}"), style))
    };
    let mut rows = list.rows();
    let mut any = false;
    if picker.find {
        for (rect, (i, index)) in rows
            .by_ref()
            .zip(picker.matches(ui).into_iter().enumerate().skip(start))
        {
            let item = &ui.desk.view.rows[index].item;
            let (row, line) = render(
                rect,
                i,
                format!("{}  {}", items::code(item.id), escaped(&item.title)),
            );
            frame.render_widget(line, row);
            any = true;
        }
    } else {
        for (rect, (i, c)) in rows.zip(picker.choices().enumerate().skip(start)) {
            let (row, line) = render(rect, i, format!("{:<5}  {}", c.2, c.0));
            frame.render_widget(line, row);
            any = true;
        }
    }
    if !any {
        frame.render_widget(Span::styled(" 没有匹配结果", theme.muted()), list);
    }
    frame.render_widget(
        Span::styled(" ↑↓ 选择   Enter 执行   Esc 取消", theme.muted()),
        keys,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::desk::tests::{board, key};
    use mcbtodo_domain::WorkItemStatus;
    use std::sync::Arc;

    fn command(ui: &mut Ui, input: &str) -> Action {
        key(ui, Char(':'));
        assert!(ui.palette.is_some());
        ui.handle(Event::Paste(input.into()));
        key(ui, Enter)
    }
    #[test]
    fn submitting_requires_a_full_verb_and_the_original_selection() {
        let mut ui = board();
        key(&mut ui, F(8));
        for q in ["don", "done other", "und", "redo now", "unsche"] {
            assert_eq!(command(&mut ui, q), Action::Draw);
            assert!(ui.error.take().is_some(), "{q}");
        }
        key(&mut ui, Char(':'));
        ui.handle(Event::Paste("done".into()));
        ui.version += 1;
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        assert!(ui.error.take().unwrap().contains("变化"));
        assert_eq!(command(&mut ui, "done"), Action::control(DeskAction::Done));
    }
    #[test]
    fn graph_details_stay_on_center_and_completed_items_are_read_only() {
        let mut ui = board();
        key(&mut ui, F(9));
        let id = ui.focus().unwrap();
        let row = Arc::make_mut(&mut ui.desk.view)
            .rows
            .iter_mut()
            .find(|r| r.item.id == id)
            .unwrap();
        row.item.status = WorkItemStatus::Completed;
        assert_eq!(command(&mut ui, "detail"), Action::Draw);
        assert!(ui.inspect);
        assert_eq!(ui.focus(), Some(id));
        for q in [
            "done",
            "due",
            "rename 测试",
            "unschedule",
            "schedule tomorrow",
            "append",
        ] {
            assert_eq!(command(&mut ui, q), Action::Draw);
            assert!(ui.error.take().unwrap().contains("结束"));
            assert!(ui.composer.is_none());
        }
    }
    #[test]
    fn append_is_explicit_and_bound_to_the_observed_work_and_cursor() {
        use mcbtodo_domain::workspace::TimeBlock;
        let mut ui = board();
        let item = &mut Arc::make_mut(&mut ui.desk.view).rows[0].item;
        item.block = Some(TimeBlock {
            start: "2026-12-19T01:00:00Z".parse().unwrap(),
            end: "2026-12-19T02:00:00Z".parse().unwrap(),
        });
        key(&mut ui, F(8));
        assert_eq!(command(&mut ui, "append 09:15 10:30"), Action::Draw);
        assert_eq!(ui.composer.as_ref().unwrap().field, Some(Field::Append));
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        assert!(ui.error.take().unwrap().contains("重叠"));
        key(&mut ui, Esc);
        command(&mut ui, "append 10:00 11:00");
        let Action::Send(Submission::Segment(edit)) = key(&mut ui, Enter) else {
            panic!("expected a reviewed segment");
        };
        let mut changed = ui.desk.clone();
        Arc::make_mut(&mut changed.view).cursor.seq += 1;
        assert!(
            edit.run(&mut changed)
                .unwrap_err()
                .to_string()
                .contains("变化")
        );
        assert!(changed.view.rows[0].item.extra_blocks.is_empty());
        key(&mut ui, Esc);
        key(&mut ui, Char('v'));
        command(&mut ui, "append");
        assert!(ui.error.take().unwrap().contains("多选"));
        assert!(ui.composer.is_none());
    }

    #[test]
    fn commands_route_to_the_intended_control() {
        let mut ui = board();
        key(&mut ui, F(8));
        command(&mut ui, "select");
        assert_eq!(ui.batch.ids.len(), 1);
        command(&mut ui, "multi");
        assert!(ui.batch.ids.is_empty());
        command(&mut ui, "due");
        assert!(matches!(
            ui.composer.as_ref().unwrap().field,
            Some(Field::Due)
        ));
        key(&mut ui, Esc);
        assert_eq!(
            command(&mut ui, "window"),
            Action::Window(windows::Change::New)
        );
        assert_eq!(
            command(&mut ui, "today"),
            Action::control(DeskAction::Day(None))
        );
    }
    #[test]
    fn calendar_immediate_commands_require_visible_details() {
        let mut ui = board();
        key(&mut ui, F(6));
        ui.wide.set(true);
        ui.hide_details = true;
        assert_eq!(command(&mut ui, "done"), Action::Draw);
        assert!(ui.error.take().unwrap().contains("详情"));
        command(&mut ui, "details");
        assert!(!ui.hide_details);
        assert_eq!(command(&mut ui, "done"), Action::control(DeskAction::Done));
    }
}
