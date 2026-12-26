use super::*;
use anyhow::ensure;
use chrono::{DateTime, FixedOffset, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use daemon_client::{WriteFailure, markdown::ReminderNotificationPage};
#[derive(Default)]
pub(super) struct Inbox {
    pub(super) show: bool,
    previous: Vec<Option<Id>>,
    before: Option<Id>,
    page: Option<ReminderNotificationPage>,
    read: Option<Read>,
    mode: Mode,
    error: String,
    view: ReviewViewport,
}
struct Read {
    direction: i8,
    before: Option<Id>,
    result: Receiver<Result<ReminderNotificationPage>>,
}
#[derive(Default)]
enum Mode {
    #[default]
    List,
    Edit(Fields),
    Review(Fields, DateTime<FixedOffset>),
    Receipt(Fields, Id, Result<bool, WriteFailure>),
}
struct Fields {
    title: String,
    at: String,
    date: bool,
    replace: bool,
}
impl Fields {
    fn receipt(&self, id: Id) -> String {
        format!("{}  {}  {id}", self.at.trim(), self.title.trim())
    }

    fn new(zone: Tz) -> Self {
        Self {
            title: String::new(),
            at: (Utc::now() + chrono::TimeDelta::minutes(15))
                .with_timezone(&zone)
                .format("%F %R")
                .to_string(),
            date: false,
            replace: true,
        }
    }
    fn preview(&self, zone: Tz) -> Result<DateTime<FixedOffset>> {
        ensure!(
            !self.title.trim().is_empty() && !self.title.chars().any(char::is_control),
            "提醒内容须为非空单行"
        );
        let input = self.at.trim();
        let value = if let Ok(at) = DateTime::parse_from_rfc3339(input) {
            at
        } else {
            let wall = NaiveDateTime::parse_from_str(input, "%F %R")
                .context("请填写 YYYY-MM-DD HH:MM 或带时差的 RFC 3339 时间")?;
            zone.from_local_datetime(&wall)
                .single()
                .context("当地时间不存在或重复，请使用带时差的 RFC 3339")?
                .fixed_offset()
        };
        ensure!(value > Utc::now(), "请选择将来的时间");
        Ok(value)
    }
    fn field(&mut self) -> &mut String {
        if self.date {
            &mut self.at
        } else {
            &mut self.title
        }
    }
    fn insert(&mut self, text: &str) -> Result<()> {
        ensure!(!text.chars().any(char::is_control), "请输入单行文字");
        let replace = self.date && self.replace;
        let old = if replace { 0 } else { self.field().len() };
        ensure!(
            text.len() + old <= if self.date { 64 } else { 4096 },
            "输入过长"
        );
        if replace {
            self.at.clear();
            self.replace = false;
        }
        self.field().push_str(text);
        Ok(())
    }
}
impl Inbox {
    pub(super) fn read(&mut self, paths: &WorkspacePaths, direction: i8) {
        if self.read.is_some() || !matches!(self.mode, Mode::List) {
            return;
        }
        let before = match direction {
            -1 => match self.previous.last() {
                Some(cursor) => *cursor,
                None => return,
            },
            1 => match self.page.as_ref().and_then(|p| p.next_before) {
                Some(id) => Some(id),
                None => return,
            },
            _ => None,
        };
        let paths = paths.clone();
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("markdown-reminders".into())
            .spawn(move || {
                let _ = tx.send(daemon_client::markdown::reminder_notifications(
                    &paths, before,
                ));
            }) {
            Ok(_) => {
                self.error.clear();
                self.read = Some(Read {
                    direction,
                    before,
                    result: rx,
                });
            }
            Err(e) => self.error = e.to_string(),
        }
    }
    pub(super) fn poll(&mut self) -> bool {
        let Some(read) = &self.read else {
            return false;
        };
        match read.result.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => self.error = "提醒读取已中断，按 R 重试".into(),
            Ok(Err(e)) => {
                self.error = format!("提醒读取失败，按 R 重试 · {}", escaped(&e.to_string()))
            }
            Ok(Ok(page)) => {
                match read.direction {
                    -1 => {
                        self.previous.pop();
                    }
                    1 => self.previous.push(self.before),
                    _ => self.previous.clear(),
                }
                self.before = read.before;
                self.page = Some(page);
                self.view = Default::default();
            }
        }
        self.read = None;
        true
    }
    pub(super) fn paste(&mut self, text: &str) {
        if let Mode::Edit(fields) = &mut self.mode {
            self.error = fields
                .insert(text)
                .err()
                .map(|e| e.to_string())
                .unwrap_or_default();
        }
    }
    pub(super) fn key(&mut self, key: KeyEvent, zone: Tz) -> Action {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let pressed = key.kind == KeyEventKind::Press;
        if ctrl && key.code == Char('r') {
            return Action::Continue;
        }
        let mut next = None;
        match &mut self.mode {
            Mode::List => match key.code {
                Esc => {
                    self.show = false;
                    self.read = None;
                }
                Left | Right | Char('r' | 'R') | F(5) if pressed => {
                    return Action::Markdown(Step::Reminders(match key.code {
                        Left => -1,
                        Right => 1,
                        _ => 0,
                    }));
                }
                Char('a' | 'A') if pressed && !ctrl => {
                    self.read = None;
                    next = Some(Mode::Edit(Fields::new(zone)));
                }
                c => self.view.scroll(c),
            },
            Mode::Edit(fields) => {
                self.error.clear();
                match key.code {
                    Esc => next = Some(Mode::List),
                    Tab | BackTab | Up | Down => fields.date = !fields.date,
                    Backspace => {
                        if fields.date {
                            fields.replace = false;
                        }
                        fields.field().pop();
                    }
                    Char('u') if ctrl => fields.field().clear(),
                    Char(c) if !ctrl && !c.is_control() => {
                        if let Err(e) = fields.insert(&c.to_string()) {
                            self.error = e.to_string();
                        }
                    }
                    Enter if pressed && !ctrl => match fields.preview(zone) {
                        Ok(at) => {
                            let Mode::Edit(fields) = std::mem::take(&mut self.mode) else {
                                unreachable!()
                            };
                            next = Some(Mode::Review(fields, at));
                        }
                        Err(e) => self.error = e.to_string(),
                    },
                    _ => {}
                }
            }
            Mode::Review(_, at) => {
                if key.code == Esc {
                    let Mode::Review(fields, _) = std::mem::take(&mut self.mode) else {
                        unreachable!()
                    };
                    next = Some(Mode::Edit(fields));
                } else if ctrl && matches!(key.code, Enter | Char('s')) && pressed {
                    if *at <= Utc::now() {
                        self.error = "时间已过，按 Esc 返回修改".into();
                    } else if !self.view.at_end() {
                        self.error = "请先翻到末尾核对".into();
                    } else {
                        return Action::Markdown(Step::Submit);
                    }
                } else {
                    self.view.scroll(key.code);
                }
            }
            Mode::Receipt(fields, id, result) => {
                let copy_id = key.code == Char('y') && key.modifiers == KeyModifiers::CONTROL;
                let copy_receipt =
                    key.code == Char('K') && !ctrl && !key.modifiers.contains(KeyModifiers::ALT);
                if pressed && (copy_id || copy_receipt) {
                    let text = if copy_id {
                        id.to_string()
                    } else {
                        fields.receipt(*id)
                    };
                    self.error = match clipboard::copy_text(&text) {
                        Ok(()) => "已请求复制，请核对剪贴板".into(),
                        Err(e) => e.to_string(),
                    };
                } else if key.code == Esc || key.code == Enter && pressed && !ctrl {
                    next = Some(Mode::List);
                } else if key.code == Char('e')
                    && matches!(
                        result,
                        Err(WriteFailure::Rejected(_) | WriteFailure::StaleRevision)
                    )
                {
                    let Mode::Receipt(fields, ..) = std::mem::take(&mut self.mode) else {
                        unreachable!()
                    };
                    next = Some(Mode::Edit(fields));
                } else {
                    self.view.scroll(key.code);
                }
            }
        }
        if let Some(mode) = next {
            self.mode = mode;
            self.error.clear();
            self.view = Default::default();
        }
        Action::Continue
    }
    pub(super) fn submit(&mut self, paths: &WorkspacePaths) {
        if !matches!(self.mode, Mode::Review(..)) || !self.view.at_end() {
            return;
        }
        let Mode::Review(fields, at) = std::mem::take(&mut self.mode) else {
            unreachable!()
        };
        if at <= Utc::now() {
            self.mode = Mode::Edit(fields);
            self.error = "预览时刻已过，请重新填写".into();
            return;
        }
        let id = Id::new_v4();
        let receipt =
            daemon_client::create_reminder(paths, id, None, fields.title.trim().into(), at);
        self.mode = Mode::Receipt(fields, id, receipt);
        self.error.clear();
        self.view = Default::default();
    }
    pub(super) fn project(&self, zone: Tz) -> Panel<'_> {
        let (heading, tip, body) = match &self.mode {
            Mode::List => {
                let mut rows = Vec::new();
                if let Some(page) = &self.page {
                    for item in &page.notifications {
                        rows.push(format!(
                            "{}  {}\n  到期 {} · 编号 {}",
                            item.created_at.with_timezone(&zone).format("%F %R"),
                            escaped(&item.title),
                            item.scheduled_at.with_timezone(&zone).to_rfc3339(),
                            item.reminder_id
                        ));
                    }
                }
                if rows.is_empty() {
                    rows.push(
                        if self.read.is_some() {
                            "正在读取提醒…"
                        } else {
                            "暂无已投递提醒，按 A 新建"
                        }
                        .into(),
                    );
                }
                let past = if self.page.as_ref().is_some_and(|p| p.next_before.is_some()) {
                    " · 有更早记录"
                } else {
                    ""
                };
                (
                    format!(
                        "提醒收件 · 第 {} 页{past} · {zone}",
                        self.previous.len() + 1
                    ),
                    "A 新建 · ←→ 较新/较早 · R 刷新 · ↑↓ 滚动 · Esc 返回",
                    Body::Text(&self.view, rows.join("\n")),
                )
            }
            Mode::Edit(f) => (
                format!("一次性提醒 · {zone}"),
                "Tab 切换 · Enter 预览 · Esc 取消 · YYYY-MM-DD HH:MM",
                Body::Form {
                    fields: [("内容", &f.title), ("时间", &f.at)],
                    active: usize::from(f.date),
                },
            ),
            Mode::Review(f, at) => (
                "复核一次性提醒".into(),
                "Ctrl+Enter / Ctrl+S 确认 · Esc 修改 · ↑↓ 滚动",
                Body::Text(
                    &self.view,
                    format!(
                        "{}\n{zone}  {}\n独立提醒，投递需要本地服务运行。",
                        escaped(f.title.trim()),
                        at.with_timezone(&zone).to_rfc3339()
                    ),
                ),
            ),
            Mode::Receipt(f, id, result) => {
                let message = match result {
                    Ok(true) => "已新建一次性提醒".into(),
                    Ok(false) => "已保存，目录同步未确认，请用编号核对，避免重复创建".into(),
                    Err(WriteFailure::Unknown) => "结果未知，请用编号核对，避免重复创建".into(),
                    Err(e) => format!("未保存，按 e 修改 · {}", escaped(&e.to_string())),
                };
                (
                    "提醒回执".into(),
                    "Ctrl+Y 复制编号 · K 复制详情 · Esc / Enter 返回 · ↑↓ 滚动",
                    Body::Text(
                        &self.view,
                        format!("{message}\n{id}\n{}\n{}", escaped(&f.title), escaped(&f.at)),
                    ),
                )
            }
        };
        Panel {
            heading,
            tip,
            body,
            notice: self.error.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copy_receipt_keeps_the_exact_reminder_and_never_retries() {
        let id = Id::new_v4();
        let zone = chrono_tz::Asia::Shanghai;
        let mut fields = Fields::new(zone);
        fields.at = "2099-12-31T23:59:00+08:00".into();
        fields.title = "  核对提醒  ".into();
        assert_eq!(
            fields.receipt(id),
            format!("2099-12-31T23:59:00+08:00  核对提醒  {id}")
        );
        let mut inbox = Inbox {
            mode: Mode::Receipt(fields, id, Err(WriteFailure::Unknown)),
            ..Default::default()
        };
        for mut key in [
            KeyEvent::new(Char('y'), KeyModifiers::CONTROL),
            Char('K').into(),
        ] {
            key.kind = KeyEventKind::Repeat;
            inbox.error.clear();
            assert_eq!(inbox.key(key, zone), Action::Continue);
            assert!(inbox.error.is_empty());
            key.kind = KeyEventKind::Press;
            assert_eq!(inbox.key(key, zone), Action::Continue);
            assert!(inbox.error.contains("复制"));
            assert!(
                matches!(inbox.mode, Mode::Receipt(_,seen,Err(WriteFailure::Unknown)) if seen==id)
            );
        }
    }
    #[test]
    fn requires_future_instants_and_repeated_hours_require_explicit_offsets() {
        let zone = chrono_tz::America::New_York;
        let mut fields = Fields::new(zone);
        fields.title = "跟进".into();
        for value in [
            "2000-01-01 14:00",
            "2099-03-08 02:30",
            "2099-11-01 01:15",
            "2099-11-01 25:00",
        ] {
            fields.at = value.into();
            assert!(fields.preview(zone).is_err(), "{value}");
        }
        fields.at = "2099-11-01T01:15:00-05:00".into();
        assert_eq!(
            fields.preview(zone).unwrap().offset().local_minus_utc(),
            -18000
        );
        assert!(fields.insert("a\nb").is_err());
    }
    fn reply(
        inbox: &mut Inbox,
        direction: i8,
        before: Option<Id>,
        page: Result<ReminderNotificationPage>,
    ) {
        let (tx, rx) = mpsc::channel();
        inbox.read = Some(Read {
            direction,
            before,
            result: rx,
        });
        tx.send(page).unwrap();
        assert!(inbox.poll());
    }
    #[test]
    fn paging_retains_the_last_delivered_page_and_cursor_on_failures() {
        let mut inbox = Inbox::default();
        let id = Id::new_v4();
        let page = ReminderNotificationPage {
            notifications: vec![mcbtodo_protocol::notifications::ReminderNotification {
                id: Id::new_v4(),
                title: "事项".into(),
                reminder_id: id,
                target_id: None,
                scheduled_at: Utc::now(),
                created_at: Utc::now(),
            }],
            next_before: Some(id),
        };
        reply(&mut inbox, 0, None, Ok(page.clone()));
        reply(&mut inbox, 1, Some(id), Err(anyhow::anyhow!("offline")));
        assert!(inbox.error.contains("offline") && inbox.previous.is_empty());
        assert_eq!(inbox.page.as_ref(), Some(&page));
        reply(
            &mut inbox,
            1,
            Some(id),
            Ok(ReminderNotificationPage {
                notifications: vec![],
                next_before: None,
            }),
        );
        assert_eq!(inbox.previous, [None]);
        assert_eq!(inbox.before, Some(id));
        reply(&mut inbox, -1, None, Ok(page.clone()));
        assert!(inbox.previous.is_empty() && inbox.before.is_none());
        assert_eq!(inbox.page.as_ref(), Some(&page));
    }
}
