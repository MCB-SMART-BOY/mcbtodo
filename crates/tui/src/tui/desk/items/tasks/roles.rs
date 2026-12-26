//! Account identity is selected from the scoped directory. Text input only
//! creates a display label, even if the text looks like an account ID.
use super::*;

pub(super) struct Roles {
    pub item: Id,
    field: usize,
    cursor: usize,
    members: Vec<ScopeMember>,
    programs: Vec<String>,
    assignment: Assignment,
    pub dirty: bool,
}

impl Roles {
    pub fn new(
        desk: &Desk,
        row: &Row,
        members: Vec<ScopeMember>,
        mut programs: Vec<String>,
    ) -> Self {
        programs.retain(|p| p != "local");
        programs.extend([SCHEDULE.into(), DEPENDENCIES.into()]);
        let execution = &row.item.execution;
        let mut assignment = execution.assignment.clone();
        // "Me" must still refer to the previous issuer after an owner edits.
        if let Some(issuer) = execution.assigned_by.filter(|&id| id != desk.user_id()) {
            for role in assignment
                .executor
                .iter_mut()
                .chain(&mut assignment.reviewer)
                .chain(&mut assignment.observers)
            {
                if *role == Performer::Me {
                    *role = Performer::Member(issuer);
                }
            }
        }
        if assignment.executor.is_none() {
            assignment.executor = Some(Performer::Me);
        }
        Self {
            item: row.item.id,
            field: 0,
            cursor: 0,
            members,
            programs,
            assignment,
            dirty: false,
        }
    }
    fn options(&self) -> Vec<Performer> {
        let mut choices = vec![Performer::Me];
        choices.extend(
            self.members
                .iter()
                .filter(|m| match self.field {
                    0 => m.can_execute,
                    1 => m.can_review,
                    _ => true,
                })
                .map(|m| Performer::Member(m.id)),
        );
        if self.field == 0 {
            choices.extend(self.programs.iter().cloned().map(Performer::Agent));
        }
        if self.field == 2 {
            for observer in &self.assignment.observers {
                if !choices.contains(observer) {
                    choices.push(observer.clone());
                }
            }
        }
        choices
    }
    fn name(&self, role: Option<&Performer>) -> String {
        match role {
            None => "无".into(),
            Some(Performer::Me) => "我".into(),
            Some(Performer::Member(id)) => {
                let name = self
                    .members
                    .iter()
                    .find(|m| m.id == *id)
                    .map_or_else(|| "原账号".into(), |m| escaped(&m.name));
                format!("{name}  {id}")
            }
            Some(Performer::Agent(name)) => format!("Agent  {}", escaped(name)),
            Some(Performer::Person(name)) => format!("姓名标签  {}", escaped(name)),
        }
    }
    pub fn lines(&self, confirm: bool) -> Vec<String> {
        let a = &self.assignment;
        let mut lines = vec!["分工只记录责任，不授予权限，也不会调用 Agent。".into()];
        let observers = a
            .observers
            .iter()
            .map(|p| self.name(Some(p)))
            .collect::<Vec<_>>()
            .join("、");
        for (field, (label, text)) in [
            ("执行者", self.name(a.executor.as_ref())),
            ("复核人", self.name(a.reviewer.as_ref())),
            (
                "旁观者",
                if observers.is_empty() {
                    "无".into()
                } else {
                    observers
                },
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let active = field == self.field && !confirm;
            lines.push(format!(
                "{} {label}  {text}",
                if active { "›" } else { " " }
            ));
            if active {
                let choices = self.options();
                lines.push(format!(
                    "  候选 {}/{}  {}",
                    self.cursor + 1,
                    choices.len(),
                    self.name(choices.get(self.cursor))
                ));
            }
        }
        if !confirm {
            lines.push("Tab 换角色 · ←→ 选账号或 Agent · 空格应用/切换".into());
            lines.push("可输入姓名后按空格登记标签 · Delete 清空当前角色".into());
        }
        if a.reviewer.is_none() || matches!(a.reviewer, Some(Performer::Person(_))) {
            lines.push("无复核账号时由指派人登记复核。".into());
        }
        lines
    }
    pub fn choose(&mut self, key: KeyCode, text: &mut String) -> Result<bool> {
        use KeyCode::*;
        let choices = self.options();
        match key {
            Tab | BackTab => {
                ensure!(text.is_empty(), "请先按空格登记姓名，或 Ctrl+U 清空");
                self.field = (self.field + if key == Tab { 1 } else { 2 }) % 3;
                self.cursor = 0;
            }
            Left | Right | Up | Down => {
                let len = choices.len();
                self.cursor =
                    (self.cursor + if matches!(key, Left | Up) { len - 1 } else { 1 }) % len;
            }
            Delete => {
                match self.field {
                    0 => self.assignment = Assignment::default(),
                    1 => self.assignment.reviewer = None,
                    _ => self.assignment.observers.clear(),
                }
                self.cursor = 0;
                self.dirty = true;
                text.clear();
            }
            Char(' ') => {
                let actor = if text.trim().is_empty() {
                    choices[self.cursor].clone()
                } else {
                    ensure!(
                        text.trim().len() <= 256 && !text.contains(char::is_control),
                        "标签不得包含控制字符，最多 256 字节"
                    );
                    Performer::Person(text.trim().into())
                };
                match self.field {
                    0 => self.assignment.executor = Some(actor),
                    1 => self.assignment.reviewer = Some(actor),
                    _ => {
                        let list = &mut self.assignment.observers;
                        if let Some(i) = list.iter().position(|p| *p == actor) {
                            list.remove(i);
                        } else {
                            ensure!(list.len() < 16, "最多 16 位旁观者");
                            list.push(actor);
                        }
                        self.cursor = 0;
                    }
                }
                self.dirty = true;
                text.clear();
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
    pub fn save(&self, desk: &Desk) -> Result<Operation> {
        let a = &self.assignment;
        ensure!(
            a.executor.is_some() || *a == Assignment::default(),
            "请指派执行者，或清除全部分工"
        );
        let mut observers = std::collections::HashSet::new();
        for (field, actor) in a
            .executor
            .iter()
            .map(|v| (0, v))
            .chain(a.reviewer.iter().map(|v| (1, v)))
            .chain(a.observers.iter().map(|v| (2, v)))
        {
            if let Performer::Member(id) = actor {
                ensure!(
                    self.members.iter().any(|m| m.id == *id
                        && match field {
                            0 => m.can_execute,
                            1 => m.can_review,
                            _ => true,
                        }),
                    "账号不可用或分工权限不足，请重新选择"
                );
            }
            if field == 2 {
                let unique = if actor == &Performer::Me {
                    Performer::Member(desk.user_id())
                } else {
                    actor.clone()
                };
                ensure!(observers.insert(unique), "旁观者重复");
            }
        }
        Ok(Operation::Assign(self.item, a.clone()))
    }
}
