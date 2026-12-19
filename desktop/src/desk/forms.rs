//! Window-local editors. Validate inputs against the observation that opened the form.
use super::*;
impl Workbench {
    pub(super) fn cancel_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sending {
            self.form = None;
            self.error = None;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub(super) fn edit(
        &mut self,
        caption: &str,
        command: &str,
        value: &FormValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sending
            || self.form.is_some()
            || (self.page == Page::Review && !command.starts_with("/set"))
        {
            return;
        }
        self.error = None;
        self.notice = None;
        self.nav.finding = false;
        self.panels.fold_form = false;
        self.form = Some(Form {
            page: self.page,
            slots: if command == "/slots" {
                self.nav.marked.clone()
            } else {
                vec![]
            },
            caption: caption.into(),
            command: command.into(),
            context: DraftContext::new(&self.shown),
            day: value.anchor(&self.shown),
            schedule: matches!(value, FormValue::Time(..)),
            due: matches!(value, FormValue::Due(_)),
        });
        let (value, end) = match value {
            FormValue::Text(value) => (value.clone(), String::new()),
            FormValue::Due(day) => (
                day.map_or_else(|| "-".into(), |d| d.to_string()),
                String::new(),
            ),
            FormValue::Time(start, end) => (start.clone(), end.clone()),
        };
        self.end.update(cx, |s, cx| s.set_value(end, window, cx));
        self.field.update(cx, |s, cx| {
            s.set_placeholder(
                match command {
                    "/add" | "/quick edit" => "例如，准备周会提纲",
                    "/quick due" => "年-月-日",
                    _ => "09:00",
                },
                window,
                cx,
            );
            s.set_value(value, window, cx);
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        cx.notify();
    }

    pub(super) fn selected(&self) -> Option<&Row> {
        self.shown
            .view
            .rows
            .iter()
            .find(|r| Some(r.item.id) == self.shown.focus)
    }

    pub(super) fn new_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(
            "新工作",
            "/add",
            &FormValue::Text(String::new()),
            window,
            cx,
        );
    }

    pub(super) fn start_schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.selected() else { return };
        if !row.item.status.is_active() {
            return;
        }
        // Paging the journal does not change the board's selected date.
        // Keep an existing block intact until the user chooses another day.
        let journal_day = if self.page == Page::Scopes {
            self.room.journal_day(self.shown.view.date)
        } else {
            None
        };
        let mut block = row.item.block;
        if row.unscheduled
            && journal_day.is_none()
            && let Some(b) = block
        {
            let local = b.start.with_timezone(&self.shown.zone);
            let start = self.shown.view.date.and_time(local.time());
            let Some(moved) = ui::place_block(start, block, self.shown.zone) else {
                self.edit(
                    "指定新时段",
                    "/quick time",
                    &FormValue::Time(start.format("%F %T").to_string(), String::new()),
                    window,
                    cx,
                );
                self.error = Some("这个本地时间不存在或有两个偏移，请明确指定时间和偏移。".into());
                cx.notify();
                return;
            };
            block = Some(moved);
        }
        let value = if let Some(day) = journal_day
            && block.is_none()
            && day != self.shown.view.date
        {
            FormValue::Time(format!("{day} 09:00"), "10:00".into())
        } else {
            FormValue::schedule(&self.shown, block)
        };
        self.edit(
            if row.item.block.is_some() {
                "移动时段"
            } else {
                "安排时间"
            },
            "/quick time",
            &value,
            window,
            cx,
        );
    }

    pub(super) fn save_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_ref() else {
            return;
        };
        if form.context != DraftContext::new(&self.shown) {
            self.error = Some("目标已变化，请取消并重新选择工作或计划。".into());
            cx.notify();
            return;
        }
        let field = self.field.read(cx).value();
        let value = if form.schedule {
            match schedule_value(
                field.trim(),
                self.end.read(cx).value().trim(),
                form.day,
                self.shown.zone,
            ) {
                Ok(value) => value,
                Err(msg) => {
                    self.error = Some(msg);
                    cx.notify();
                    return;
                }
            }
        } else if field.trim().is_empty() {
            self.error = Some(
                if form.due {
                    "请点选日期，或输入年-月-日。"
                } else {
                    "先写下工作名称。"
                }
                .into(),
            );
            cx.notify();
            return;
        } else {
            if form.due
                && !(form.page == Page::Review && field.trim() == "-")
                && field.trim().parse::<chrono::NaiveDate>().is_err()
            {
                self.error = Some("请点选日期，或按年-月-日填写，例如 2026-12-21。".into());
                cx.notify();
                return;
            }
            field.trim().to_owned()
        };
        if form.command == "/slots" {
            self.submit(value, Source::Slots(form.slots.clone()), window, cx);
            return;
        }
        let text = format!("{} {value}", form.command);
        self.submit(text, Source::Form, window, cx);
    }
}
