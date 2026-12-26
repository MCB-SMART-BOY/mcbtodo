//! Review shared writes and all provider destinations in a separate stage.
//! No key repeat, pasted text or stale observation can submit a confirmation.
use super::*;
use submit::work;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Decision {
    Start,
    Success,
    Failure,
    Stop,
    Deliver,
    Approve,
    Return,
    #[cfg(target_os = "linux")]
    Device(BackgroundState),
}

impl Decision {
    fn name(self) -> &'static str {
        match self {
            Self::Start => "人工开始（只记开始时间）",
            Self::Success => "登记结果并送审",
            Self::Failure => "登记失败",
            Self::Stop => "登记中止",
            Self::Deliver => "共享已核对的 Agent 成果",
            Self::Approve => "复核通过",
            Self::Return => "退回修改",
            #[cfg(target_os = "linux")]
            Self::Device(s) => match s {
                BackgroundState::Running => "请求停止后台进程",
                BackgroundState::ResultSaved => "从本机暂存补记结果",
                _ => "登记后台中断",
            },
        }
    }
    pub(super) fn next(self, reverse: bool, desk: &Desk, item: Id) -> Self {
        match self {
            Self::Success | Self::Failure | Self::Stop => {
                if !manual_success(desk, item) {
                    return if self == Self::Failure {
                        Self::Stop
                    } else {
                        Self::Failure
                    };
                }
                let list = [Self::Success, Self::Failure, Self::Stop];
                let i = list.iter().position(|v| *v == self).unwrap();
                list[(i + if reverse { 2 } else { 1 }) % 3]
            }
            Self::Deliver | Self::Approve | Self::Return => {
                let Ok(row) = work(desk, item) else {
                    return self;
                };
                let execution = &row.item.execution;
                let can_share = execution
                    .runs
                    .last()
                    .is_some_and(|r| r.can_deliver(desk.user_id()));
                if !queue::mine(desk, row) {
                    return self;
                }
                let options = [Self::Approve, Self::Return, Self::Deliver];
                let n = 2 + usize::from(can_share);
                let i = options.iter().position(|v| *v == self).unwrap();
                options[(i + if reverse { n - 1 } else { 1 }) % n]
            }
            _ => self,
        }
    }
    pub(super) fn operation(self, desk: &Desk, item: Id, text: &str) -> Result<Operation> {
        let execution = &work(desk, item)?.item.execution;
        let text = text.trim();
        let last = || execution.runs.last().map(|r| r.id).context("缺少执行记录");
        let update = match self {
            Self::Start => RunUpdate::Start {
                item,
                run: Id::new_v4(),
                at: Utc::now(),
                executor: execution
                    .assignment
                    .executor
                    .clone()
                    .context("未指派执行者")?,
            },
            Self::Deliver => {
                let run = execution.runs.last().context("缺少执行记录")?;
                ensure!(
                    run.can_deliver(desk.user_id()),
                    "仅发起人可在复核前共享成果"
                );
                ensure!(
                    !text.is_empty() && text.len() <= 8192,
                    "请填写核对后的成果，最多 8192 字节"
                );
                RunUpdate::Deliver {
                    item,
                    run: run.id,
                    result: text.into(),
                }
            }
            Self::Approve | Self::Return => {
                ensure!(queue::mine(desk, work(desk, item)?), "请由当前复核账号处理");
                ensure!(
                    text.len() <= 4096 && (self == Self::Approve || !text.is_empty()),
                    "退回须填写原因，复核意见最多 4096 字节"
                );
                RunUpdate::Review {
                    item,
                    run: last()?,
                    approve: self == Self::Approve,
                    feedback: text.into(),
                }
            }
            Self::Success | Self::Failure | Self::Stop => {
                ensure!(
                    self != Self::Success || manual_success(desk, item),
                    "仅启动账号可为人工执行登记成功"
                );
                ensure!(
                    !text.is_empty() && text.len() <= 8192,
                    "请填写执行结果或原因，最多 8192 字节"
                );
                if self == Self::Stop {
                    RunUpdate::Stop {
                        item,
                        run: last()?,
                        at: Utc::now(),
                        reason: text.into(),
                    }
                } else {
                    RunUpdate::Finish {
                        item,
                        run: last()?,
                        at: Utc::now(),
                        success: self == Self::Success,
                        result: text.into(),
                    }
                }
            }
            #[cfg(target_os = "linux")]
            Self::Device(state) => return Ok(Operation::Resolve(item, last()?, state)),
        };
        Ok(Operation::Update(update))
    }
}

fn manual_success(desk: &Desk, item: Id) -> bool {
    work(desk, item).is_ok_and(|row| {
        row.item.execution.runs.last().is_some_and(|run| {
            run.status == RunStatus::Running
                && run.started_by == desk.user_id()
                && !matches!(run.executor, Performer::Agent(_))
        })
    })
}

enum Delivery {
    Timed {
        item: Id,
        chat: Id,
    },
    #[cfg(target_os = "linux")]
    Background(Vec<BackgroundJob>),
}

pub(super) struct Launch {
    delivery: Delivery,
    skills: Vec<VaultSkill>,
    selected: Vec<bool>,
    index: usize,
}
impl Launch {
    #[cfg(target_os = "linux")]
    pub fn new(jobs: Vec<BackgroundJob>, skills: Vec<VaultSkill>) -> Self {
        Self::prepare(Delivery::Background(jobs), skills)
    }
    pub fn timed(item: Id, chat: Id, skills: Vec<VaultSkill>) -> Self {
        Self::prepare(Delivery::Timed { item, chat }, skills)
    }
    fn prepare(delivery: Delivery, skills: Vec<VaultSkill>) -> Self {
        Self {
            delivery,
            selected: vec![false; skills.len()],
            skills,
            index: 0,
        }
    }
    fn count(&self) -> usize {
        match &self.delivery {
            Delivery::Timed { .. } => 1,
            #[cfg(target_os = "linux")]
            Delivery::Background(jobs) => jobs.len(),
        }
    }
    fn operation(&self, desk: &Desk, text: &str) -> Result<Operation> {
        let skills = self
            .skills
            .iter()
            .zip(&self.selected)
            .filter(|(_, enabled)| **enabled)
            .map(|(skill, _)| skill.clone())
            .collect::<Vec<_>>();
        match &self.delivery {
            Delivery::Timed { item, chat } => {
                ensure!(desk.conversation_id() == *chat, "会话已变化，请重新核对");
                let text = text.trim();
                ensure!(
                    !text.is_empty() && text.len() <= 4000,
                    "请填写前台问题，最多 4000 字节"
                );
                Ok(Operation::Foreground(*item, *chat, text.into(), skills))
            }
            #[cfg(target_os = "linux")]
            Delivery::Background(jobs) => {
                ensure!(text.trim().len() <= 4096, "交付要求最多 4096 字节");
                let mut jobs = jobs.clone();
                for job in &mut jobs {
                    job.set_instruction(text);
                    job.set_skills(&skills);
                }
                Ok(Operation::Start(jobs))
            }
        }
    }
    fn lines(&self, ui: &Ui, confirm: bool, out: &mut Vec<String>) {
        let desk = &ui.desk;
        match &self.delivery {
            Delivery::Timed { item, chat } => {
                if !confirm && !self.skills.is_empty() {
                    out.push("Tab 换工作/技能 · F3 切换本次附加".into());
                }
                if confirm || self.index == 0 {
                    target(out, desk, *item);
                    if let Ok(row) = work(desk, *item) {
                        let e = &row.item.execution;
                        out.push(format!(
                            "执行者  {}  ·  复核  {}",
                            super::super::executor(ui, row),
                            performer(ui, e.assignment.reviewer.as_ref(), e.assigned_by)
                        ));
                    }
                    out.push(format!(
                        "计时提问附带所选工作，发送至当前会话 {}  {}  {}。",
                        escaped(desk.agent_name()),
                        escaped(desk.active_model().map_or("默认模型", |p| p.0)),
                        escaped(desk.active_endpoint().unwrap_or_default())
                    ));
                    out.push(format!("会话  {chat}"));
                    out.push("回复保存在会话，仅将收件状态写入共享执行记录。".into());
                    let n = self.selected.iter().filter(|&&enabled| enabled).count();
                    out.push(format!("本次附加技能  {n} 项"));
                }
            }
            #[cfg(target_os = "linux")]
            Delivery::Background(jobs) => {
                out.push(format!(
                    "分别发送至 {} 个后台进程，仅返回文字，不连接会话或工具。",
                    jobs.len()
                ));
                if !confirm {
                    out.push("Tab 换工作/技能 · F3 切换附上退回原文与意见或技能".into());
                }
                for (i, job) in jobs.iter().enumerate() {
                    if !confirm && i != self.index {
                        continue;
                    }
                    target(out, desk, job.item());
                    out.push(format!(
                        "Agent  {}  ·  {}",
                        escaped(job.agent()),
                        escaped(job.destination())
                    ));
                    if let Some((result, feedback)) = job.returned_result(desk) {
                        out.push(
                            if job.revising() {
                                "已附上本次退回原文与意见"
                            } else {
                                "未附上退回记录"
                            }
                            .into(),
                        );
                        if job.revising() || !confirm {
                            out.extend([
                                "原结果".into(),
                                result.into(),
                                "退回意见".into(),
                                feedback.into(),
                            ]);
                        }
                    }
                }
            }
        }
        for (i, skill) in self.skills.iter().enumerate() {
            if (confirm && self.selected[i]) || (!confirm && i + self.count() == self.index) {
                out.push(format!(
                    "技能  {}  ·  {}",
                    escaped(&skill.name),
                    if !self.selected[i] {
                        "未附加"
                    } else if matches!(self.delivery, Delivery::Timed { .. }) {
                        "仅附给本次问题"
                    } else {
                        "已附给每项工作"
                    }
                ));
                out.push(skill.content.clone());
            }
        }
    }
    fn toggle(&mut self, _desk: &Desk) -> Result<()> {
        #[cfg(target_os = "linux")]
        if let Delivery::Background(jobs) = &mut self.delivery
            && let Some(job) = jobs.get_mut(self.index)
        {
            ensure!(
                job.returned_result(_desk).is_some(),
                "此工作没有可附加的退回记录"
            );
            return job.set_revising(_desk, !job.revising());
        }
        let i = self
            .index
            .checked_sub(self.count())
            .context("请按 Tab 选择技能")?;
        ensure!(
            self.selected[i] || self.selected.iter().filter(|&&v| v).count() < 32,
            "一次最多选 32 个技能"
        );
        self.selected[i] = !self.selected[i];
        Ok(())
    }
}

fn target(out: &mut Vec<String>, desk: &Desk, id: Id) {
    if let Ok(row) = work(desk, id) {
        out.push(format!(
            "{}  {}",
            super::super::code(id),
            escaped(&row.item.title)
        ));
        out.push(format!("工作  {id}"));
        for slot in row.item.blocks() {
            out.push(format!(
                "排期  {} – {}",
                slot.start.with_timezone(&desk.zone).format("%F %R %:z"),
                slot.end.with_timezone(&desk.zone).format("%F %R %:z")
            ));
        }
        if let Some(due) = row.item.due {
            out.push(format!("截止  {due}"));
        }
    }
}

pub(super) enum Edit {
    Roles(Box<roles::Roles>),
    Record(Id, Decision),
    Local(Vec<Id>),
    Launch(Launch),
}

pub(super) struct Form {
    pub seen: Seen,
    pub(super) from_chat: bool,
    recipient: Option<Recipient>,
    edit: Edit,
    text: String,
    pub confirm: bool,
    discard: bool,
    offset: usize,
    window: Cell<(usize, usize, usize)>,
    reviewed: Cell<usize>,
    width: Cell<usize>,
}

impl Form {
    pub(super) fn from_chat(
        ui: &mut Ui,
        item: Id,
        text: String,
        skills: Vec<VaultSkill>,
    ) -> Action {
        let mut launch = Launch::timed(item, ui.desk.conversation_id(), skills);
        launch.selected.fill(true);
        Self::show(ui, Edit::Launch(launch));
        if let Some(form) = &mut ui.tasks.form {
            form.from_chat = true;
            form.text = text;
            form.confirm = true;
        }
        Action::Draw
    }
    pub fn show(ui: &mut Ui, edit: Edit) -> Action {
        ui.feedback = None;
        ui.tasks.form = Some(Self {
            seen: Seen::at(&ui.desk),
            from_chat:false,
            recipient:matches!(&edit,Edit::Launch(launch) if matches!(&launch.delivery,Delivery::Timed{..}))
                .then(||Recipient::of(&ui.desk)),
            edit,
            text: String::new(),
            confirm: false,
            discard: false,
            offset: 0,
            window: Cell::default(),
            reviewed: Cell::default(),
            width: Cell::default(),
        });
        Action::Draw
    }
    fn reset(&mut self) {
        self.offset = 0;
        self.reviewed.set(0);
        self.window.set((0, 0, 0));
    }
    fn caption(&self) -> &'static str {
        match &self.edit {
            Edit::Roles(_) => "指派与分工",
            Edit::Record(_, decision) => decision.name(),
            Edit::Local(_) => "运行本地分析",
            Edit::Launch(launch) if matches!(launch.delivery, Delivery::Timed { .. }) => {
                "前台计时提问"
            }
            Edit::Launch(_) => "启动后台 Agent",
        }
    }
    pub fn hint(&self) -> &'static str {
        if self.discard {
            "Esc 确认丢弃 · 其他键继续编辑"
        } else if self.confirm {
            "y 确认 · Esc 返回编辑 · PgUp/PgDn 翻页"
        } else if matches!(self.edit, Edit::Roles(_)) {
            "Tab 换角色 · ←→ 选人 · 空格应用 · Enter 核对 · Esc 取消"
        } else {
            "Enter 核对 · Tab 切换 · PgUp/PgDn 翻页 · Esc 取消 · Ctrl+U 清空"
        }
    }
    fn field(&self) -> Option<&'static str> {
        match &self.edit {
            Edit::Roles(_) => Some("姓名标签"),
            Edit::Record(_, Decision::Start) | Edit::Local(_) => None,
            #[cfg(target_os = "linux")]
            Edit::Record(_, Decision::Device(_)) => None,
            Edit::Launch(launch) if matches!(launch.delivery, Delivery::Timed { .. }) => {
                Some("前台问题")
            }
            Edit::Record(_, Decision::Deliver) => Some("共享成果"),
            Edit::Record(_, Decision::Approve) => Some("复核意见（可选）"),
            Edit::Record(_, Decision::Return) => Some("退回原因"),
            Edit::Record(_, _) => Some("结果或原因"),
            Edit::Launch(_) => Some("交付要求（可选）"),
        }
    }
    fn operation(&self, desk: &Desk) -> Result<Operation> {
        ensure!(
            self.recipient
                .as_ref()
                .is_none_or(|r| *r == Recipient::of(desk)),
            "会话接收方已变化，请重新核对"
        );
        ensure!(
            !self.from_chat || !self.text.trim_start().starts_with('/'),
            "计时提问只接受普通问题"
        );
        ensure!(
            self.seen == Seen::at(desk)
                && desk.can_write_work()
                && desk.write_status() == WriteStatus::Ready,
            "工作已变化，请关闭并重新核对"
        );
        match &self.edit {
            Edit::Roles(roles) => {
                ensure!(self.text.is_empty(), "按空格应用姓名，或 Ctrl+U 清空");
                roles.save(desk)
            }
            Edit::Record(item, decision) => decision.operation(desk, *item, &self.text),
            Edit::Local(ids) => Ok(Operation::Local(ids.clone())),
            Edit::Launch(launch) => launch.operation(desk, &self.text),
        }
    }
    fn lines(&self, ui: &Ui) -> Vec<String> {
        let desk = &ui.desk;
        let mut out = vec![];
        if self.seen != Seen::at(desk)
            || self
                .recipient
                .as_ref()
                .is_some_and(|r| *r != Recipient::of(desk))
        {
            out.push("记录已变化，提交已停用，请保留输入并按 Esc 返回。".into());
        } else {
            match &self.edit {
                Edit::Roles(roles) => {
                    out.extend(roles.lines(self.confirm));
                    target(&mut out, desk, roles.item);
                }
                Edit::Record(id, decision) => {
                    if !self.confirm && decision.next(false, desk, *id) != *decision {
                        out.push(format!(
                            "Tab 切换至「{}」",
                            decision.next(false, desk, *id).name()
                        ));
                    }
                    if *decision == Decision::Deliver {
                        out.push(
                            "只有下方手动填写的成果会公开给可查看此工作的成员。请勿粘贴私密对话。"
                                .into(),
                        );
                    }
                    target(&mut out, desk, *id);
                    if let Ok(row) = work(desk, *id) {
                        let e = &row.item.execution;
                        let actor = match (decision, e.runs.last()) {
                            (Decision::Start, _) | (_, None) => super::super::executor(ui, row),
                            (_, Some(run)) => {
                                performer(ui, Some(&run.executor), Some(run.assigned_by))
                            }
                        };
                        out.push(format!(
                            "执行者  {}  ·  复核  {}",
                            actor,
                            performer(ui, e.assignment.reviewer.as_ref(), e.assigned_by)
                        ));
                        match decision {
                            Decision::Start => {
                                out.push("仅登记执行开始，不会向外部程序发送内容。".into())
                            }
                            _ => {
                                if let Some(last) = e.runs.last() {
                                    out.push(format!("执行  {}", last.id));
                                    if matches!(decision, Decision::Failure | Decision::Stop) {
                                        if last.started_by != desk.user_id() {
                                            out.push(format!(
                                                "启动账号 {} 已无执行权，由库主代记。",
                                                last.started_by
                                            ));
                                        }
                                        if matches!(last.executor, Performer::Agent(_)) {
                                            out.push(
                                                "请先核实外部状态，登记失败或中止不会停止程序。"
                                                    .into(),
                                            );
                                        }
                                    }
                                    if !last.result.is_empty() {
                                        out.extend(["执行结果".into(), last.result.clone()]);
                                    }
                                }
                                out.push("登记结果不改变工作完成状态。".into());
                            }
                        }
                    }
                }
                Edit::Local(ids) => {
                    out.push("按当前归属分析排期或依赖。排期分析需要已有时段，缺少时段会记录失败。不会调用外部程序。".into());
                    for &id in ids {
                        target(&mut out, desk, id);
                    }
                }
                Edit::Launch(launch) => launch.lines(ui, self.confirm, &mut out),
            }
        }
        if let Some(label) = self.field() {
            out.push(format!("{label}  {}", self.text));
        }
        out
    }
    pub fn draw(&self, frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
        let [header, body, bar] = Layout::vertical([
            Length(u16::from(area.height >= 2)),
            Min(1),
            Length(u16::from(area.height >= 4)),
        ])
        .areas(area);
        let phase = if self.discard {
            "放弃编辑？"
        } else if self.confirm {
            "确认"
        } else {
            "编辑"
        };
        frame.render_widget(
            Line::styled(format!(" {phase}  ·  {}", self.caption()), theme.title()),
            header,
        );
        let width = usize::from(body.width.max(1));
        let mut rows = vec![];
        for field in self.lines(ui) {
            for line in field.split('\n') {
                rows.extend(wrapped_lines(&escaped(line), width));
            }
        }
        let total = rows.len();
        let height = body.height as usize;
        let resized = self.width.replace(width) != width;
        if resized {
            self.reviewed.set(0);
        }
        let start = if resized && self.confirm {
            0
        } else {
            self.offset.min(total.saturating_sub(height))
        };
        self.window.set((start, height, total));
        if start <= self.reviewed.get() && !header.is_empty() && !body.is_empty() {
            self.reviewed.set(self.reviewed.get().max(start + height));
        }
        let lines = rows
            .into_iter()
            .skip(start)
            .take(height)
            .map(Line::raw)
            .collect::<Vec<_>>();
        frame.render_widget(Paragraph::new(lines), body);
        let text = if start + height < total {
            format!(" PgDn 继续核对  {}/{}", start + height, total)
        } else if self.confirm {
            format!(" y 确认{} · Esc 返回", self.caption())
        } else {
            format!(" {}–{} / {total}", start + 1, total)
        };
        frame.render_widget(Span::styled(text, theme.accent()), bar);
    }
    fn event(&mut self, desk: &Desk, event: Event) -> Result<Option<Action>> {
        use KeyCode::*;
        let key = match event {
            Event::Paste(text) if !self.confirm && !self.discard && self.field().is_some() => {
                self.append(&text)?;
                return Ok(Some(Action::Draw));
            }
            Event::Key(key) if key.kind != KeyEventKind::Release => key,
            _ => return Ok(Some(Action::Draw)),
        };
        let press = key.kind == KeyEventKind::Press;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let plain = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        if self.discard {
            if press && key.code == Esc {
                return Ok(None);
            }
            self.discard = false;
            return Ok(Some(Action::Draw));
        }
        let (start, height, total) = self.window.get();
        let complete = total > 0 && height > 0 && self.reviewed.get() >= total;
        match key.code {
            PageUp => self.offset = start.saturating_sub(height.saturating_sub(1).max(1)),
            PageDown => self.offset = start.saturating_add(height.saturating_sub(1).max(1)),
            Esc if press => {
                if self.confirm {
                    self.confirm = false;
                    self.reset();
                } else if !self.text.is_empty()
                    || matches!(&self.edit,Edit::Roles(roles) if roles.dirty)
                {
                    self.discard = true;
                } else {
                    return Ok(None);
                }
            }
            Char('y') if plain && press && self.confirm => {
                ensure!(complete, "请先按 PgDn 核对完整内容");
                return Ok(Some(Request::send(desk, self.operation(desk)?)));
            }
            _ if self.confirm => {}
            Enter if plain && press => {
                self.operation(desk)?;
                self.confirm = true;
                self.reset();
            }
            Char('u') if ctrl => {
                self.text.clear();
                self.reset();
            }
            _ if !plain => {}
            key if matches!(&mut self.edit, Edit::Roles(_)) => {
                let Edit::Roles(roles) = &mut self.edit else {
                    unreachable!()
                };
                if roles.choose(key, &mut self.text)? {
                    self.reset();
                } else if key == Backspace {
                    self.text.pop();
                    self.offset = usize::MAX;
                } else if let Char(ch) = key {
                    self.append(ch.encode_utf8(&mut [0; 4]))?;
                }
            }
            Tab | BackTab | Left | Right => {
                let reverse = matches!(key.code, BackTab | Left);
                match &mut self.edit {
                    Edit::Record(id, choice) => {
                        let next = choice.next(reverse, desk, *id);
                        if next != *choice
                            && matches!(
                                (*choice, next),
                                (Decision::Deliver, _) | (_, Decision::Deliver)
                            )
                        {
                            ensure!(
                                self.text.is_empty(),
                                "切换共享与复核前，请按 Ctrl+U 清空输入"
                            );
                        }
                        *choice = next;
                    }
                    Edit::Launch(launch) => {
                        let count = launch.count() + launch.skills.len();
                        launch.index = (launch.index + if reverse { count - 1 } else { 1 }) % count;
                    }
                    _ => {}
                }
                self.reset();
            }
            F(3) if press => {
                if let Edit::Launch(launch) = &mut self.edit {
                    ensure!(complete, "请先按 PgDn 阅读完整附件");
                    launch.toggle(desk)?;
                    self.reset();
                }
            }
            Backspace => {
                self.text.pop();
                self.offset = usize::MAX;
            }
            Char(ch) if self.field().is_some() => self.append(ch.encode_utf8(&mut [0; 4]))?,
            _ => {}
        }
        Ok(Some(Action::Draw))
    }
    fn append(&mut self, text: &str) -> Result<()> {
        ensure!(
            self.text.len() + text.len() <= 8192
                && !text.chars().any(|c| c.is_control() && c != '\n'),
            "请移除控制字符，输入最多 8192 字节"
        );
        self.text.push_str(text);
        self.offset = usize::MAX;
        Ok(())
    }
}

pub(super) fn input(ui: &mut Ui, event: Event) -> Action {
    let Some(mut form) = ui.tasks.form.take() else {
        return Action::Draw;
    };
    ui.error = None;
    let result = form.event(&ui.desk, event);
    match result {
        Ok(None) => Action::Draw,
        Ok(Some(action)) => {
            ui.tasks.form = Some(form);
            action
        }
        Err(e) => {
            ui.tasks.form = Some(form);
            fail(ui, e)
        }
    }
}
