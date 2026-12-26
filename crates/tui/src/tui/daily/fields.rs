//! Additional fields for the Markdown workbench. The command-line form
//! remains single-line. Both forms produce the same revision-bound edits.
use super::*;
use crate::tui::markdown;
use chrono::TimeDelta;
use crossterm::event::KeyCode::*;

#[derive(Default)]
pub(super) struct Fields {
    pub(super) desktop: bool,
    pub(super) choices: Vec<DateTimeSpan>,
    pub(super) chosen: usize,
    pub(super) after: String,
    pub(super) to: String,
    pub(super) end: String,
    pub(super) field: usize,
    pub(super) replace: [bool; 3],
}
impl Draft {
    fn count(&self) -> usize {
        match self.kind {
            Kind::Add => 3,
            Kind::After | Kind::Move | Kind::Schedule => 2,
            _ => 1,
        }
    }
    pub(super) fn schedule(&self) -> bool {
        matches!(self.kind, Kind::Schedule | Kind::Move)
    }
    pub(super) fn initialize(&mut self, paths: &WorkspacePaths) -> Result<()> {
        if self.kind == Kind::Move && self.fields.choices.is_empty() {
            self.fill_time();
        }
        if self.kind == Kind::Undepend
            && let Some(target) = &self.target
        {
            let details = daemon_client::dependency_details(paths, target.id)?;
            ensure!(details.revision == target.revision, "工作已更新，请刷新");
            if let [other] = details.prerequisites.as_slice() {
                self.value = other.id.to_string();
                self.fields.replace[0] = true;
            }
        }
        Ok(())
    }
    pub(super) fn fill_time(&mut self) {
        let Some(span) = self.target.as_ref().and_then(|t| t.replace) else {
            return;
        };
        let old = span.start().with_timezone(&self.timezone);
        let Some(start) = self
            .day
            .and_time(old.time())
            .and_local_timezone(self.timezone)
            .single()
        else {
            return;
        };
        let Some(end) = start.checked_add_signed(span.end() - span.start()) else {
            return;
        };
        self.value = start.to_rfc3339();
        self.fields.end = end.to_rfc3339();
        self.fields.replace = [true; 3];
    }
    fn shift(&mut self, minutes: i64) {
        if !self.schedule() {
            return;
        }
        let Ok(span) = self.block() else {
            return;
        };
        let delta = TimeDelta::minutes(minutes);
        let Some(start) = span.start().checked_add_signed(delta) else {
            return;
        };
        let Some(end) = span.end().checked_add_signed(delta) else {
            return;
        };
        self.value = start.with_timezone(&self.timezone).to_rfc3339();
        self.fields.end = end.with_timezone(&self.timezone).to_rfc3339();
        self.fields.replace = [true; 3];
    }
    pub(super) fn active(&self) -> &str {
        match (self.fields.field, self.kind) {
            (0, _) => &self.value,
            (1, Kind::Add) => &self.fields.after,
            (_, Kind::Add | Kind::After) => &self.fields.to,
            _ => &self.fields.end,
        }
    }
    pub(super) fn active_mut(&mut self) -> &mut String {
        match (self.fields.field, self.kind) {
            (0, _) => &mut self.value,
            (1, Kind::Add) => &mut self.fields.after,
            (_, Kind::Add | Kind::After) => &mut self.fields.to,
            _ => &mut self.fields.end,
        }
    }
    pub(super) fn insert(&mut self, text: &str) {
        if text.chars().any(char::is_control) || text.len() > 8192 {
            return;
        }
        if std::mem::take(&mut self.fields.replace[self.fields.field]) {
            self.active_mut().clear();
        }
        if self.active().len() + text.len() <= 8192 {
            self.active_mut().push_str(text);
        }
    }
    pub(super) fn field_key(&mut self, code: KeyCode) -> bool {
        if !self.fields.desktop {
            return false;
        }
        match code {
            Tab | BackTab => {
                let n = self.count();
                self.fields.field = (self.fields.field + if code == Tab { 1 } else { n - 1 }) % n;
            }
            Backspace => {
                self.fields.replace[self.fields.field] = false;
                self.active_mut().pop();
            }
            Left | Right if self.schedule() => self.shift(if code == Right { 15 } else { -15 }),
            PageDown | PageUp if self.schedule() => {
                self.shift(if code == PageDown { 60 } else { -60 })
            }
            Char(c) if !c.is_control() => self.insert(&c.to_string()),
            _ => return false,
        }
        true
    }
    pub(super) fn describe(&self, text: &mut String) {
        let fields: &[(&str, &str)] = match self.kind {
            Kind::Add => &[
                ("标题", &self.value),
                ("前置工作（逗号分隔）", &self.fields.after),
                ("归入任务（可选）", &self.fields.to),
            ],
            Kind::After => &[("标题", &self.value), ("归入任务（可选）", &self.fields.to)],
            Kind::Schedule | Kind::Move => &[("开始", &self.value), ("结束", &self.fields.end)],
            _ => return,
        };
        text.push('\n');
        for (index, (name, value)) in fields.iter().enumerate() {
            let marker = if index == self.fields.field {
                "›"
            } else {
                " "
            };
            text.push_str(&format!("{marker} {name}  {}\n", escaped(value)));
        }
    }
}
impl Panel {
    pub(in crate::tui) fn block_picker(&self) -> Option<markdown::Panel<'_>> {
        let fields = &self.draft.fields;
        if fields.choices.is_empty() {
            return None;
        }
        let row = fields.chosen;
        let t = self.draft.target.as_ref()?;
        let lines = fields
            .choices
            .iter()
            .map(|span| span_label(*span, self.draft.timezone))
            .collect();
        Some(markdown::Panel {
            heading: format!(
                "选择时段 · 第 {} / {} 段 · {}",
                row + 1,
                fields.choices.len(),
                escaped(&t.title)
            ),
            notice: String::new(),
            tip: "↑↓ 选择 · Enter 继续 · Esc 取消",
            body: markdown::Body::List {
                query: None,
                lines,
                selected: row,
            },
        })
    }
    pub(in crate::tui) fn input_open(&self) -> bool {
        matches!(self.stage, Stage::Input) && self.draft.fields.choices.is_empty()
    }
    pub(in crate::tui) fn paste_value(&mut self, value: &str) {
        if self.input_open() {
            self.draft.insert(value);
        }
    }
}
