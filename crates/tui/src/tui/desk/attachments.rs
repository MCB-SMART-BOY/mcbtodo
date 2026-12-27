//! One-turn references. The worker rechecks the actor, source revisions and
//! recipient before an ordinary message goes into a local or external chat.
use super::*;
use crate::tui::daily::escaped;
use anyhow::ensure;
use crossterm::event::KeyCode::*;
use mcbtodo_client::desk::VaultSkill;
use ratatui::{
    Frame,
    layout::{
        Constraint::{Length, Min},
        Layout,
    },
    text::Span,
    widgets::Paragraph,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Recipient {
    root: Id,
    epoch: Id,
    user: Id,
    session: Option<Id>,
    scope: Id,
    chat: Id,
    agent: String,
    model: Option<(String, bool)>,
    endpoint: Option<String>,
    service: Option<Id>,
}
impl Recipient {
    pub(super) fn of(d: &Desk) -> Self {
        Self {
            root: d.view.cursor.root,
            epoch: d.view.cursor.epoch,
            user: d.user_id(),
            session: d.session_id(),
            scope: d.scope,
            chat: d.conversation_id(),
            agent: d.agent_name().into(),
            model: d.active_model().map(|(s, b)| (s.to_owned(), b)),
            endpoint: d.active_endpoint().map(str::to_owned),
            service: d.active_service_id(),
        }
    }
}

// Only the original editor owns reusable text. A transcript can include a
// resolved work item, skill or excerpt and is never an input source.
pub(super) struct Recovery {
    to: Recipient,
    text: String,
}
impl Recovery {
    pub(super) fn from_input(desk: &Desk, text: &str) -> Option<Self> {
        let text = if Desk::shares_focus(text) {
            let args = text.trim_start().strip_prefix("/ask")?.trim_start();
            let prompt = args.strip_prefix("--focus")?.trim_start();
            let command = format!("/ask {prompt}");
            if Desk::shares_focus(&command) {
                return None;
            }
            command
        } else {
            text.to_owned()
        };
        Some(Self {
            to: Recipient::of(desk),
            text,
        })
    }
}

pub(super) fn recover(ui: &mut Ui) -> Action {
    if let Some(saved) = &ui.recovery
        && saved.to == Recipient::of(&ui.desk)
    {
        if !ui.attachments.selection.empty() {
            ui.error = Some("请先用 Ctrl+X 移除当前附件，再取回问题".into());
            return Action::Draw;
        }
        let to = Box::new(saved.to.clone());
        ui.compose(saved.text.clone());
        if let Some(input) = &mut ui.composer {
            input.recalled_for = Some(to);
        }
        ui.error = Some("已取回原文，未重发。请核对上次结果，重新选择工作和材料".into());
        return Action::Draw;
    }
    if ui.recovery.is_some() || ui.desk.interrupted_prompt().is_some() {
        return chats::interrupted(ui);
    }
    ui.error = Some("没有可取回的问题，请按 F4 核对历史".into());
    Action::Draw
}

pub(super) fn interrupted_text(ui: &Ui) -> &str {
    if let Some(saved) = &ui.recovery {
        return &saved.text;
    }
    ui.desk.interrupted_prompt().unwrap_or("请按 F4 核对历史")
}

// Reconfirming attachments cannot transfer the original question.
fn recall_blocker(ui: &Ui) -> Option<&'static str> {
    let to = ui.composer.as_ref()?.recalled_for.as_deref()?;
    (*to != Recipient::of(&ui.desk))
        .then_some("接收方已变化，未发送。请切回原会话、程序和模型，或按 Ctrl+U 清空原稿")
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    Work(u64),
    Note(Id),
    Mail(u64),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Reference {
    id: Id,
    title: String,
    source: Source,
    body: String,
}
impl Reference {
    fn label(&self) -> &'static str {
        match self.source {
            Source::Work(_) => "工作",
            Source::Note(_) => "资料",
            Source::Mail(_) => "收件",
        }
    }
    fn preview(&self) -> String {
        format!("【{} · {}】\n{}", self.label(), self.title, self.body)
    }
    fn load(&mut self, d: &Desk) -> Result<()> {
        if let Source::Note(rev) = self.source {
            self.body = excerpt(&d.read_resource(self.id, rev)?);
        }
        Ok(())
    }
}
fn excerpt(s: &str) -> String {
    let s = s.trim();
    if s.len() <= 1024 {
        s.to_owned()
    } else {
        format!("{}…（节选）", &s[..s.floor_char_boundary(1024)])
    }
}
fn catalog(d: &Desk) -> Result<Vec<Reference>> {
    let env = d.environment()?;
    ensure!(
        env.cursor == d.view.cursor && env.date == d.view.date,
        "工作区已更新，请重选材料"
    );
    let mut result: Vec<_> = d
        .view
        .rows
        .iter()
        .filter(|r| !r.item.inbox)
        .map(|r| {
            use mcbtodo_domain::WorkItemStatus::*;
            let state = match r.item.status {
                Todo if r.ready => "可开始",
                Todo => "等待前置",
                InProgress => "进行中",
                Completed => "已完成",
                WaitingReview => "待复核",
                Archived => "已归档",
                Cancelled => "已取消",
            };
            let due = r
                .item
                .due
                .map_or_else(|| "无截止日".to_string(), |x| format!("{x} 截止"));
            Reference {
                id: r.item.id,
                title: r.item.title.clone(),
                source: Source::Work(r.item.rev),
                body: format!("{state} · {due}"),
            }
        })
        .collect();
    result.extend(env.resources.iter().map(|r| {
        Reference {
            id: r.id,
            title: env
                .labels
                .get(&r.id)
                .cloned()
                .unwrap_or_else(|| format!("资料 {}", items::code(r.id))),
            source: Source::Note(r.revision),
            body: String::new(),
        }
    }));
    let revisions: HashMap<_, _> = env.items.iter().map(|item| (item.id, item.rev)).collect();
    result.extend(
        inbox::materials(d)?
            .into_iter()
            .filter_map(|(id, title, body)| {
                Some(Reference {
                    id,
                    title,
                    source: Source::Mail(*revisions.get(&id)?),
                    body: excerpt(&body),
                })
            }),
    );
    Ok(result)
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(super) struct Selection {
    docs: Vec<Reference>,
    skills: Vec<VaultSkill>,
    focus: Option<(Id, u64)>,
    recipient: Option<Recipient>,
}
impl Selection {
    fn empty(&self) -> bool {
        self.docs.is_empty() && self.skills.is_empty() && self.focus.is_none()
    }
    fn compose(&self, text: &str) -> Result<String> {
        ensure!(
            !text.trim().is_empty() && !text.trim_start().starts_with('/'),
            "普通消息才能附材料或技能，执行命令前请移除附件"
        );
        let mut msg = text.trim().to_owned();
        for doc in &self.docs {
            msg.push_str("\n\n");
            msg.push_str(&doc.preview());
        }
        ensure!(
            msg.len() <= 4096,
            "正文与材料总长超过 4096 字节，请减少材料"
        );
        Ok(msg)
    }
    fn send(&self, d: &mut Desk, text: &str, stop: &AtomicBool) -> Result<()> {
        let prompt = self.compose(text)?;
        ensure!(
            self.recipient.as_ref() == Some(&Recipient::of(d)),
            "接收方已改变，请重新确认附件"
        );
        let local = d.agent_name() == "local";
        if !local {
            ensure!(!d.refresh_agent_access(), "权限发生变化，请重新核对");
            if let Some(reason) = d.agent_access().blocked(!self.empty()) {
                bail!("{reason}");
            }
            d.validate_active_service()?;
        }
        if !self.docs.is_empty() {
            let current = catalog(d)?;
            for doc in &self.docs {
                let mut copy = current
                    .iter()
                    .find(|x| x.id == doc.id && x.source == doc.source)
                    .context("材料已移除或修订，请重选")?
                    .clone();
                copy.load(d)?;
                ensure!(&copy == doc, "材料内容已变化，请重选");
            }
        }
        if let Some((id, rev)) = self.focus {
            ensure!(
                d.focus == Some(id)
                    && d.view
                        .rows
                        .iter()
                        .any(|r| r.item.id == id && r.item.rev == rev),
                "当前工作已变化，请重新附上"
            );
        }
        ensure!(!stop.load(Ordering::Acquire), "本轮已取消，未发送");
        if local {
            ensure!(
                self.skills.is_empty() && self.focus.is_none(),
                "请先选择 Agent"
            );
            d.send(&prompt)
        } else {
            d.ask_with_skills(&prompt, self.focus.is_some(), &self.skills)
        }
    }
}

const VAULT: &[(&str, &str)] = &[
    ("查看当前目录和信任状态", "/agent-root"),
    ("核对原生 CLI 授权", "/agent-cli"),
    ("信任此 Vault · 只读副本可能发送给模型", "/agent-root trust"),
    ("关闭目录信任", "/agent-root off"),
    ("CLI 仅查询", "/agent-cli read"),
    ("CLI 查询并逐次申请写入", "/agent-cli write"),
    ("关闭原生 CLI", "/agent-cli off"),
];

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Request {
    Materials(Option<Id>, Vec<Reference>),
    Load(Reference),
    Skills(Vec<VaultSkill>),
    Vault(usize, bool, String),
    Send(Box<Selection>, String),
}
impl Request {
    pub(super) fn sending(&self) -> bool {
        matches!(self, Self::Send(..))
    }
    pub(super) fn run(&mut self, d: &mut Desk, stop: &AtomicBool) -> Result<()> {
        match self {
            Self::Materials(target, refs) => {
                *refs = catalog(d)?;
                if let Some(id) = target {
                    refs.iter_mut()
                        .find(|r| r.id == *id)
                        .context("材料已变化")?
                        .load(d)?;
                }
            }
            Self::Load(doc) => doc.load(d)?,
            Self::Skills(skills) => *skills = d.vault_skills()?,
            Self::Vault(index, apply, response) => {
                ensure!(
                    d.is_owner() && d.session_id().is_none() && d.scope == d.view.cursor.root,
                    "仅本机库主可在根范围核对"
                );
                let command = if !*apply && *index >= 2 {
                    if *index < 4 {
                        "/agent-root"
                    } else {
                        "/agent-cli"
                    }
                } else {
                    VAULT[*index].1
                };
                d.with_feedback(|desk| desk.send_ephemeral(command))?;
                *response = d.take_feedback().context("未收到权限状态")?;
            }
            Self::Send(selection, text) => selection.send(d, text, stop)?,
        }
        Ok(())
    }
    fn action(self) -> Action {
        Action::Send(Submission::Attach(Box::new(self)))
    }
}
enum Mode {
    Docs(Vec<Reference>),
    Skills(Vec<VaultSkill>),
    Vault,
}
struct Panel {
    mode: Mode,
    index: usize,
    query: String,
    chosen: Selection,
    view: ReviewViewport,
    preview: String,
    confirm: Option<usize>,
    only_chosen: bool,
}
impl Panel {
    fn new(mode: Mode, chosen: Selection) -> Self {
        Self {
            mode,
            index: 0,
            query: String::new(),
            chosen,
            view: Default::default(),
            preview: String::new(),
            confirm: None,
            only_chosen: false,
        }
    }
    fn entries(&self) -> Vec<(usize, bool, String)> {
        let list: Vec<_> = match &self.mode {
            Mode::Docs(all) => all
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    (
                        i,
                        self.chosen.docs.iter().any(|e| e.id == r.id),
                        format!("{} · {}", r.label(), escaped(&r.title)),
                    )
                })
                .collect(),
            Mode::Skills(all) => all
                .iter()
                .enumerate()
                .map(|(i, s)| (i, self.chosen.skills.contains(s), escaped(&s.name)))
                .collect(),
            Mode::Vault => VAULT
                .iter()
                .enumerate()
                .map(|(i, (label, _))| (i, false, label.to_string()))
                .collect(),
        };
        let q = self.query.to_lowercase();
        list.into_iter()
            .filter(|(_, checked, s)| {
                (!self.only_chosen || *checked) && s.to_lowercase().contains(&q)
            })
            .collect()
    }
    fn select(&mut self) {
        self.view = Default::default();
        self.confirm = None;
        let rows = self.entries();
        self.index = self.index.min(rows.len().saturating_sub(1));
        self.preview = if let Some(&(idx, _, _)) = rows.get(self.index) {
            match &self.mode{
                Mode::Docs(refs)=>{
                    let r=&refs[idx];
                    if let Some(doc)=self.chosen.docs.iter().find(|d|d.id==r.id){
                        doc.preview()
                    }else if matches!(r.source,Source::Note(_)) && r.body.is_empty(){
                        "按空格读取并附上当前修订的节选。".into()
                    }else{r.preview()}
                }
                Mode::Skills(skills)=>skills[idx].content.clone(),
                Mode::Vault=>"按 Enter 查看当前授权。启用前需核对 Vault 路径及模型可见内容。\n运行工具和提交写入分别审批。".into(),
            }
        } else {
            "没有匹配的条目".into()
        };
    }
    fn toggle(&mut self) -> Result<Action> {
        let index = self.entries().get(self.index).context("没有可选项目")?.0;
        match &self.mode {
            Mode::Docs(list) => {
                let doc = &list[index];
                if self.chosen.docs.iter().any(|r| r.id == doc.id) {
                    self.chosen.docs.retain(|r| r.id != doc.id);
                } else if matches!(doc.source, Source::Note(_)) {
                    return Ok(Request::Load(doc.clone()).action());
                } else {
                    self.chosen.docs.push(doc.clone());
                }
            }
            Mode::Skills(list) => {
                let skill = &list[index];
                if self.chosen.skills.contains(skill) {
                    self.chosen.skills.retain(|s| s != skill);
                } else {
                    ensure!(self.view.at_end(), "请按 PgDn 读完技能全文再选用");
                    ensure!(self.chosen.skills.len() < 32, "每轮最多附加 32 项技能");
                    self.chosen.skills.push(skill.clone());
                }
            }
            Mode::Vault => {
                let apply = self.confirm == Some(index);
                ensure!(!apply || self.view.at_end(), "请核对完整授权说明");
                self.confirm = None;
                return Ok(Request::Vault(index, apply, String::new()).action());
            }
        }
        self.select();
        Ok(Action::Draw)
    }
}

#[derive(Default)]
pub(super) struct Attachments {
    panel: Option<Panel>,
    selection: Selection,
}
impl Attachments {
    pub(super) fn open(&self) -> bool {
        self.panel.is_some()
    }
    pub(super) fn summary(&self) -> String {
        if self.selection.empty() {
            return String::new();
        }
        format!(
            "材料 {} · 技能 {}{} · F1 核对 · Ctrl+X 移除全部",
            self.selection.docs.len(),
            self.selection.skills.len(),
            if self.selection.focus.is_some() {
                " · 已附当前工作"
            } else {
                ""
            }
        )
    }
}
/// Describe the current turn from the displayed projection only. Opening this
/// view must never contact a program, discover files or authorize a request.
pub(super) fn preview(ui: &Ui) -> String {
    let desk = &ui.desk;
    let selected = &ui.attachments.selection;
    let text = ui.composer.as_ref().map_or("", |c| c.text.trim());
    let line = text.split_whitespace().next().unwrap_or("");
    let command = line.starts_with('/');
    let local = desk.agent_name() == "local";
    let mut lines = vec![
        format!(
            "账号 {} · 范围 {} · 当前程序 {}",
            desk.user_name(),
            desk.scope_label(),
            desk.agent_name()
        ),
        format!(
            "{} · {}　材料 {}　技能 {}",
            desk.view.date,
            desk.zone,
            selected.docs.len(),
            selected.skills.len()
        ),
    ];
    if let Some((model, _)) = desk.active_model() {
        lines.push(format!("所选模型 · {model}"));
    }
    if command && !selected.empty() {
        lines.push("命令无法附带材料或技能。按 Ctrl+X 移除全部。".into());
    }
    if let Some(reason) = recall_blocker(ui) {
        lines.push(reason.into());
    } else if !selected.empty() && selected.recipient.as_ref() != Some(&Recipient::of(desk)) {
        lines.push("接收方已变化，按 F9 核对后再确认。".into());
    }
    if command && line != "/ask" {
        lines.push("工作台命令 · 可能更改工作区或连接，请先核对参数。".into());
    } else if local {
        lines.push("本机记录 · 普通文字只保存在本机。向外部程序提问前先按 F2 选择 Agent。".into());
    } else {
        let access = desk.agent_access();
        if let Some(message) = access.blocked(!selected.empty() || Desk::shares_focus(text)) {
            lines.push(message.into());
        }
        let flag = |ok| if ok { "允许" } else { "关闭" };
        lines.push(format!(
            "当前范围 · 提问 {} · 工作和技能 {} · 起草 {} · 工具 {}",
            flag(access.send),
            flag(access.focus),
            flag(access.draft),
            flag(access.tools)
        ));
        lines.push("普通提问不计时。程序可能联网、计费或复用历史。F11 查看工作区和原生 CLI 授权。计划草案与工具写入另有回执。".into());
    }
    if selected.focus.is_some() || Desk::shares_focus(text) {
        let row = ui.row().filter(|r| {
            selected
                .focus
                .is_none_or(|target| target == (r.item.id, r.item.rev))
        });
        if let Some(row) = row {
            let time = if row.item.block.is_none() {
                "未排期".into()
            } else {
                row.item
                    .blocks()
                    .map(|b| {
                        format!(
                            "{} 至 {}",
                            b.start.with_timezone(&desk.zone),
                            b.end.with_timezone(&desk.zone)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            lines.push(format!(
                "\n附上工作 · {}\n{} · 截止 {} · {}",
                row.item.title,
                time,
                row.item
                    .due
                    .map_or_else(|| "未设置".to_owned(), |d| d.to_string()),
                if row.ready { "已就绪" } else { "未就绪" }
            ));
        } else {
            lines.push("当前工作已变化或未选择，请重新核对。".into());
        }
    }
    lines.push(format!("\n当前输入\n{text}"));
    lines.extend(selected.docs.iter().map(Reference::preview));
    lines.extend(
        selected
            .skills
            .iter()
            .map(|s| format!("\n本轮技能 · {}\n{}", s.name, s.content)),
    );
    lines.push("\nF2 程序 · F3 对话 · F4 原文与复制 · F6 模型 · F7 偏好 · F8 连接\nF9 材料 · F10 技能 · F11 授权 · F12 当前工作 · Ctrl+X 清空附件\nCtrl+T 计时提问 · Ctrl+G 后台执行（不带会话输入） · Ctrl+P 计划 · Ctrl+S 范围\nCtrl+N 新会话 · Ctrl+R 核对提问 · Ctrl+L 最新消息 · Ctrl+B 今日".into());
    lines
        .join("\n")
        .lines()
        .map(escaped)
        .collect::<Vec<_>>()
        .join("\n")
}
pub(super) fn discuss(ui: &mut Ui, id: Id) -> Action {
    ui.open_chat();
    Request::Materials(Some(id), vec![]).action()
}
pub(super) fn open(ui: &mut Ui, key: KeyCode) -> Action {
    let mut selected = ui.attachments.selection.clone();
    match key {
        F(9) => Request::Materials(None, vec![]).action(),
        F(10) => Request::Skills(vec![]).action(),
        F(11) => {
            let mut panel = Panel::new(Mode::Vault, selected);
            panel.select();
            ui.attachments.panel = Some(panel);
            Action::Draw
        }
        F(12) => {
            if selected.focus.take().is_none() {
                if ui.desk.agent_name() == "local" || !ui.desk.agent_access().focus {
                    ui.error = Some("请先选择已允许附加工作的 Agent".into());
                    return Action::Draw;
                }
                let Some(r) = ui.row() else {
                    ui.error = Some("请先选择工作".into());
                    return Action::Draw;
                };
                selected.focus = Some((r.item.id, r.item.rev));
                selected
                    .recipient
                    .get_or_insert_with(|| Recipient::of(&ui.desk));
            }
            ui.attachments.selection = selected;
            Action::Draw
        }
        _ => Action::Draw,
    }
}
pub(super) fn receive(ui: &mut Ui, req: Request) {
    if ui.error.is_some() {
        return;
    }
    let selected = ui.attachments.selection.clone();
    let mut panel = match req {
        Request::Send(..) => {
            ui.attachments = Default::default();
            return;
        }
        Request::Materials(id, mut docs) => {
            if let Some(target) = id {
                if !docs.iter().any(|r| r.id == target) {
                    ui.error = Some("资料或收件已变化，请重读".into());
                    return;
                }
                let index = docs.iter().position(|r| r.id == target).unwrap();
                docs.swap(0, index);
            }
            let mut p = Panel::new(Mode::Docs(docs), selected);
            if let Some(target) = id
                && !p.chosen.docs.iter().any(|r| r.id == target)
                && let Mode::Docs(list) = &p.mode
            {
                p.chosen.docs.push(list[0].clone());
            }
            p
        }
        Request::Skills(skills) => Panel::new(Mode::Skills(skills), selected),
        Request::Load(doc) => {
            if let Some(p) = &mut ui.attachments.panel {
                p.chosen.docs.retain(|r| r.id != doc.id);
                p.chosen.docs.push(doc);
                p.select();
            }
            return;
        }
        Request::Vault(index, apply, response) => {
            if let Some(p) = &mut ui.attachments.panel {
                p.view = Default::default();
                p.preview = response;
                if !apply && index >= 2 {
                    p.confirm = Some(index);
                    p.preview.push_str(&format!(
                        "\n\n确认执行「{}」请按 y，Esc 取消",
                        VAULT[index].0
                    ));
                }
            }
            return;
        }
    };
    panel.select();
    ui.attachments.panel = Some(panel);
}
pub(super) fn input(ui: &mut Ui, event: Event) -> Action {
    let Some(mut panel) = ui.attachments.panel.take() else {
        return Action::Draw;
    };
    ui.error = None;
    let vault = matches!(panel.mode, Mode::Vault);
    match event {
        Event::Key(k) if k.kind == KeyEventKind::Press => match k.code {
            Esc => return Action::Draw,
            PageDown | PageUp | Home | End => panel.view.scroll(k.code),
            Char('y') if panel.confirm.is_some() => {
                let result = panel.toggle();
                ui.attachments.panel = Some(panel);
                return result.unwrap_or_else(|e| {
                    ui.error = Some(e.to_string());
                    Action::Draw
                });
            }
            _ if panel.confirm.is_some() => {}
            Enter if !vault => {
                panel.chosen.recipient = Some(Recipient::of(&ui.desk));
                ui.attachments.selection = panel.chosen;
                return Action::Draw;
            }
            Char(' ') | Enter => {
                let result = panel.toggle();
                ui.attachments.panel = Some(panel);
                return result.unwrap_or_else(|e| {
                    ui.error = Some(e.to_string());
                    Action::Draw
                });
            }
            Up | Down => {
                let n = panel.entries().len();
                super::super::workbench::move_cursor(&mut panel.index, n, k.code);
                panel.select();
            }
            Tab if !vault => {
                panel.only_chosen = !panel.only_chosen;
                panel.index = 0;
                panel.select();
            }
            Backspace if !vault => {
                panel.query.pop();
                panel.index = 0;
                panel.select();
            }
            Char('u') if !vault && k.modifiers.contains(KeyModifiers::CONTROL) => {
                panel.query.clear();
                panel.select();
            }
            Char(c) if !vault && !c.is_control() && panel.query.len() < 256 => {
                panel.query.push(c);
                panel.index = 0;
                panel.select();
            }
            _ => {}
        },
        Event::Paste(s)
            if !vault && panel.query.len() + s.len() < 256 && !s.chars().any(char::is_control) =>
        {
            panel.query.push_str(&s);
            panel.index = 0;
            panel.select();
        }
        _ => {}
    }
    ui.attachments.panel = Some(panel);
    Action::Draw
}
pub(super) enum Delivery {
    Message,
    Timed,
    Background,
}

// Check before building a request, even for commands and empty selections.
// Multiple shortcuts can enter here without generating a physical Enter.
pub(super) fn submit(ui: &mut Ui, kind: Delivery) -> Option<Action> {
    let draft = ui.composer.as_ref()?;
    if let Some(reason) = recall_blocker(ui) {
        ui.error = Some(reason.into());
        return Some(Action::Draw);
    }
    match kind {
        Delivery::Timed => return Some(timed(ui)),
        Delivery::Background => {
            ui.leave_chat(false);
            return Some(items::tasks::chat_background(ui));
        }
        Delivery::Message => {}
    }
    let line = draft.text.trim();
    if matches!(line, "/attach" | "@") {
        ui.compose("");
        return Some(open(ui, F(9)));
    }
    if line.starts_with('/') && ui.attachments.selection.empty() {
        if line.split_whitespace().next() == Some("/agent-tui")
            && (!ui.desk.is_owner() || ui.desk.session_id().is_some())
        {
            ui.error = Some("请使用本机库主账号打开独立终端".into());
            return Some(Action::Draw);
        }
        return None;
    }
    if line.is_empty() || ui.attachments.selection.empty() && ui.desk.agent_name() == "local" {
        return None;
    }
    if ui.desk.agent_name() != "local"
        && ui.attachments.selection.focus.is_none()
        && line.split_whitespace().next() == Some("--focus")
    {
        ui.error = Some("按 F12 明确附上工作，或移除开头的 --focus".into());
        return Some(Action::Draw);
    }
    let mut selected = ui.attachments.selection.clone();
    if selected.empty() {
        selected.recipient = Some(Recipient::of(&ui.desk));
    }
    if selected.recipient.as_ref() != Some(&Recipient::of(&ui.desk)) {
        ui.error = Some("接收方已变化，按 F9 核对后再确认".into());
        return Some(Action::Draw);
    }
    if let Err(e) = selected.compose(line) {
        ui.error = Some(e.to_string());
        return Some(Action::Draw);
    }
    Some(Request::Send(Box::new(selected), draft.text.clone()).action())
}

pub(super) fn draw(frame: &mut Frame<'_>, ui: &Ui, theme: Theme) {
    let Some(panel) = &ui.attachments.panel else {
        return;
    };
    let [head, list, body, hint] = Layout::vertical([
        Length(1),
        Length((frame.area().height / 3).clamp(1, 10)),
        Min(1),
        Length(1),
    ])
    .areas(frame.area());
    let vault = matches!(panel.mode, Mode::Vault);
    let title = match panel.mode {
        Mode::Docs(_) => "材料",
        Mode::Skills(_) => "本轮技能",
        Mode::Vault => "Vault 权限",
    };
    let agent = ui.desk.agent_name();
    let filter = if panel.only_chosen {
        "已选"
    } else {
        "全部"
    };
    frame.render_widget(
        Span::styled(
            format!(
                " {title} · {agent}  {} 项材料  {} 项技能    {filter}  {}▏",
                panel.chosen.docs.len(),
                panel.chosen.skills.len(),
                escaped(&panel.query)
            ),
            theme.title(),
        ),
        head,
    );
    let rows = panel.entries();
    let start = (panel.index + 1).saturating_sub(list.height as usize);
    for (rect, (i, (_, checked, name))) in list.rows().zip(rows.into_iter().enumerate().skip(start))
    {
        frame.render_widget(
            Span::styled(
                format!(
                    " {} {} {name}",
                    if i == panel.index { "›" } else { " " },
                    if checked { "✓" } else { " " }
                ),
                if i == panel.index {
                    theme.selected()
                } else {
                    theme.secondary()
                },
            ),
            rect,
        );
    }
    let text = panel
        .preview
        .lines()
        .map(escaped)
        .collect::<Vec<_>>()
        .join("\n");
    panel.view.draw(frame, body, " 内容核对 ", &text, theme);
    let msg = if ui.busy {
        "正在核对…"
    } else if let Some(e) = &ui.error {
        e
    } else if panel.confirm.is_some() {
        "y 确认 · Esc 取消 · PgDn 继续"
    } else if vault {
        "↑↓ 选择 · Enter 核对权限 · PgDn 继续 · Esc 返回"
    } else {
        "空格 选用或移除 · Tab 已选 · PgDn 阅读 · Enter 本次附上 · Esc 取消"
    };
    frame.render_widget(
        Paragraph::new(msg).style(if ui.error.is_some() {
            theme.warning()
        } else {
            theme.muted()
        }),
        hint,
    );
}

fn timed(ui: &mut Ui) -> Action {
    let selection = &ui.attachments.selection;
    if !selection.docs.is_empty() {
        ui.error = Some("计时提问仅允许当前工作和技能，请先移除普通材料".into());
        return Action::Draw;
    }
    let Some((id, rev)) = selection.focus else {
        ui.error = Some("请先按 F12 附上当前工作".into());
        return Action::Draw;
    };
    if selection.recipient.as_ref() != Some(&Recipient::of(&ui.desk))
        || !ui
            .row()
            .is_some_and(|r| r.item.id == id && r.item.rev == rev)
    {
        ui.error = Some("当前工作或接收方已变化，请重新附上".into());
        return Action::Draw;
    }
    let text = ui
        .composer
        .as_ref()
        .map(|c| c.text.clone())
        .unwrap_or_default();
    if text.trim().is_empty() || text.trim_start().starts_with('/') || text.len() > 4000 {
        ui.error = Some("请输入不超过 4000 字节的普通提问".into());
        return Action::Draw;
    }
    let skills = selection.skills.clone();
    ui.leave_chat(false);
    let action = items::tasks::chat_timed(ui, text, skills);
    if ui.error.is_none() {
        ui.attachments = Default::default();
    } else {
        ui.open_chat();
    }
    action
}

#[cfg(all(test, target_os = "linux"))]
mod delivery;
#[cfg(all(test, target_os = "linux"))]
pub(super) use delivery::exercise_delivery;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::desk::tests::{board, key, screen};
    fn work() -> Reference {
        Reference {
            id: Id::new_v4(),
            title: "校对片尾字幕".into(),
            source: Source::Work(1),
            body: "可开始 · 无截止日".into(),
        }
    }
    #[test]
    fn utf8_excerpts_and_command_boundaries_match_the_desktop() {
        let text = "周".repeat(400);
        let sample = excerpt(&text);
        assert!(sample.ends_with("…（节选）"));
        assert_eq!(sample.strip_suffix("…（节选）").unwrap().len(), 1023);
        let chosen = Selection {
            docs: vec![work()],
            ..Default::default()
        };
        assert!(chosen.compose(" /add 核对").is_err());
        assert!(chosen.compose(&"a".repeat(4096)).is_err());
        assert_eq!(
            chosen.compose("讨论").unwrap(),
            "讨论\n\n【工作 · 校对片尾字幕】\n可开始 · 无截止日"
        );
    }
    #[test]
    fn selection_is_explicit_and_cannot_follow_a_recipient_or_command() {
        let mut ui = board();
        ui.open_chat();
        ui.compose("草稿");
        receive(&mut ui, Request::Materials(None, vec![work()]));
        key(&mut ui, Char(' '));
        assert!(screen(&ui, 100, 24).contains("1 项材料"));
        key(&mut ui, Esc);
        assert!(ui.attachments.selection.empty());
        receive(&mut ui, Request::Materials(None, vec![work()]));
        key(&mut ui, Char(' '));
        key(&mut ui, Enter);
        assert!(matches!(
            key(&mut ui, Enter),
            Action::Send(Submission::Attach(_))
        ));
        ui.attachments.selection.recipient.as_mut().unwrap().chat = Id::new_v4();
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        assert!(ui.error.as_ref().unwrap().contains("接收方"));
        ui.attachments.selection.recipient = Some(Recipient::of(&ui.desk));
        ui.compose("/done");
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        ui.handle(Event::Key(KeyEvent::new(Char('x'), KeyModifiers::CONTROL)));
        assert!(ui.attachments.selection.empty());
        assert_eq!(key(&mut ui, Enter), Action::text("/done"));
    }
    #[test]
    fn cancelled_send_preserves_both_inputs_without_carrying_over_materials() {
        let mut ui = board();
        ui.open_chat();
        ui.compose("上次输入");
        ui.attachments.selection.docs.push(work());
        ui.attachments.selection.recipient = Some(Recipient::of(&ui.desk));
        let Action::Send(body) = key(&mut ui, Enter) else {
            panic!()
        };
        ui.start_turn(&body);
        ui.busy = true;
        ui.handle(Event::Paste("下一条".into()));
        ui.receive(Update {
            version: 1,
            desk: ui.desk.clone(),
            feedback: None,
            reply: Some(body),
            error: Some(anyhow::anyhow!("取消")),
        });
        assert_eq!(ui.composer.as_ref().unwrap().text, "下一条");
        assert!(ui.attachments.selection.empty());
        ui.compose("");
        ui.handle(Event::Key(KeyEvent::new(Char('r'), KeyModifiers::CONTROL)));
        assert_eq!(ui.composer.as_ref().unwrap().text, "上次输入");
        assert!(ui.attachments.selection.empty());
    }
    #[test]
    fn next_draft_is_never_sent_automatically_or_lost_on_success() {
        let mut ui = board();
        ui.open_chat();
        ui.compose("/ask hello");
        let request = Submission::Text("/ask hello".into());
        ui.start_turn(&request);
        ui.busy = true;
        ui.handle(Event::Paste("稍后再问".into()));
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        assert_eq!(ui.composer.as_ref().unwrap().text, "稍后再问");
        ui.receive(Update {
            feedback: None,
            version: 1,
            desk: ui.desk.clone(),
            reply: Some(request),
            error: None,
        });
        assert_eq!(ui.composer.unwrap().text, "稍后再问");
    }
    #[test]
    fn a_missing_plan_receipt_never_restores_a_delivered_question() {
        let mut ui = board();
        ui.open_chat();
        ui.compose("/ask 一次");
        let req = Submission::Text("/ask 一次".into());
        ui.start_turn(&req);
        ui.receive(Update {
            feedback: None,
            version: 1,
            desk: ui.desk.clone(),
            reply: Some(req),
            error: Some(mcbtodo_client::desk::UnconfirmedPlan { id: None }.into()),
        });
        assert!(ui.plan_warning.is_some() && ui.composer.as_ref().unwrap().text.is_empty());
        assert!(items::activity::alert(&ui));
        ui.receive(Update {
            feedback: None,
            version: 2,
            desk: ui.desk.clone(),
            reply: Some(Submission::Text("/plan".into())),
            error: None,
        });
        assert!(ui.plan_warning.is_none());
    }
    #[test]
    fn long_requests_require_paging_and_a_new_request_resets_consent() {
        let mut ui = board();
        ui.busy = true;
        let req = |id| AgentApproval {
            id,
            name: "查询".into(),
            detail: "材料\n".repeat(57),
        };
        ui.show_approval(Some(req(8)));
        assert!(screen(&ui, 90, 16).contains("PgDn"));
        assert_eq!(key(&mut ui, Char('y')), Action::Draw);
        for _ in 0..8 {
            key(&mut ui, PageDown);
            let _ = screen(&ui, 90, 16);
        }
        assert_eq!(
            key(&mut ui, Char('y')),
            Action::Answer { id: 8, allow: true }
        );
        ui.show_approval(Some(req(9)));
        assert!(screen(&ui, 90, 16).contains("PgDn"));
        assert_eq!(key(&mut ui, Char('y')), Action::Draw);
    }
}
