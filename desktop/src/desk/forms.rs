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
        kind: FormKind,
        value: &FormValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sending
            || self.form.is_some()
            || (self.page == Page::Review && kind.plan_row().is_none())
        {
            return;
        }
        self.error = None;
        self.notice = None;
        self.nav.finding = false;
        self.panels.fold_form = false;
        self.form = Some(Form {
            page: self.page,
            slots: if kind == FormKind::Slots {
                self.nav.marked.clone()
            } else {
                vec![]
            },
            caption: caption.into(),
            kind,
            context: DraftContext::new(&self.shown),
            day: value.anchor(&self.shown),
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
                match kind {
                    FormKind::Add | FormKind::Rename | FormKind::SetTitle(_) => {
                        "例如，准备周会提纲"
                    }
                    FormKind::Due | FormKind::SetDue(_) => "年-月-日",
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
            FormKind::Add,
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
                    FormKind::Schedule,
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
            FormKind::Schedule,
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
        match form.submission(&field, &self.end.read(cx).value(), self.shown.zone) {
            Ok(source) => self.submit(source, window, cx),
            Err(msg) => {
                self.error = Some(msg);
                cx.notify();
            }
        }
    }
}

impl FormKind {
    pub(super) fn plan_row(self) -> Option<usize> {
        match self {
            Self::SetTitle(row) | Self::SetDue(row) | Self::SetSchedule(row) => Some(row),
            _ => None,
        }
    }

    pub(super) fn schedule(self) -> bool {
        matches!(self, Self::Schedule | Self::Slots | Self::SetSchedule(_))
    }

    pub(super) fn due(self) -> bool {
        matches!(self, Self::Due | Self::SetDue(_))
    }
}

impl Form {
    pub(super) fn submission(
        &self,
        field: &str,
        end: &str,
        zone: chrono_tz::Tz,
    ) -> Result<Source, String> {
        let field = field.trim();
        let action = match self.kind {
            FormKind::Slots => {
                let first = schedule_value(field, end.trim(), self.day, zone)?;
                return Ok(Source::Slots(self.slots.clone(), first));
            }
            FormKind::Schedule | FormKind::SetSchedule(_) => {
                let block = schedule_value(field, end.trim(), self.day, zone)?;
                let start = block.start.with_timezone(&zone).to_rfc3339();
                let end = block.end.with_timezone(&zone).to_rfc3339();
                match self.kind.plan_row() {
                    Some(row) => DeskAction::SetSchedule { row, start, end },
                    None => DeskAction::Schedule { start, end },
                }
            }
            FormKind::Due | FormKind::SetDue(_) => {
                let date = if field.is_empty() {
                    return Err("请点选日期，或输入年-月-日。".into());
                } else if self.kind.plan_row().is_some() && field == "-" {
                    None
                } else {
                    Some(
                        field
                            .parse()
                            .map_err(|_| "请点选日期，或按年-月-日填写，例如 2026-12-21。")?,
                    )
                };
                match self.kind.plan_row() {
                    Some(row) => DeskAction::SetDue { row, date },
                    None => DeskAction::Due(date),
                }
            }
            _ if field.is_empty() => return Err("先写下工作名称。".into()),
            FormKind::Add => DeskAction::Add(field.to_owned()),
            FormKind::Rename => DeskAction::Rename(field.to_owned()),
            FormKind::SetTitle(row) => DeskAction::Set {
                row,
                value: field.to_owned(),
            },
        };
        Ok(Source::Form(action))
    }
}
