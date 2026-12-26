//! Device-side program and model settings. Browsing, saving, selecting a
//! recipient and sending a question are distinct actions.
use super::*;
use crate::tui::daily::escaped;
use anyhow::ensure;
use crossterm::event::KeyCode::*;
use mcbtodo_client::desk::ModelService;
use ratatui::Frame;

mod catalogue;
mod editor;
mod finder;
pub(super) use finder::finder;
#[cfg(test)]
mod tests;
mod view;

pub(super) use catalogue::Request;
use catalogue::{Catalogue, Provider, Target, direct, native};
use editor::{Editor, Fields};
pub(super) use view::draw;

const AGENTS: [&str; 2] = ["opencode", "codex"];
#[derive(Default)]
pub(super) struct Connections(Option<Panel>);
impl Connections {
    pub(super) fn open(&self) -> bool {
        self.0.is_some()
    }

    pub(super) fn unsaved(&self) -> bool {
        self.0
            .as_ref()
            .and_then(|p| p.editor.as_ref())
            .is_some_and(Editor::unsaved)
    }
}

struct Panel {
    target: Target,
    data: Catalogue,
    tab: usize,
    row: usize,
    filter: String,
    searching: bool,
    finder: bool,
    editor: Option<Editor>,
    review: Option<Review>,
    notice: String,
}

struct Review {
    op: Op,
    text: String,
    scroll: ReviewViewport,
}

#[derive(Debug, PartialEq, Eq)]
enum Op {
    Discover,
    Save(Option<ModelService>, Fields),
    Delete(ModelService),
    Preferred {
        label: String,
        clear: bool,
    },
    Probe {
        url: Option<String>,
        existing: Option<String>,
    },
    Select(Option<AgentProgram>, AgentSelection),
    Terminal(AgentProgram),
    Discard,
}

#[derive(Clone, Copy)]
enum Row<'a> {
    Local,
    Program(&'a AgentProgram),
    Service(&'a ModelService),
    Existing(&'a str),
    Stale(&'a str),
    Configured(&'a str, &'a str),
}

impl Row<'_> {
    fn title(self) -> String {
        match self {
            Self::Local => "本机记录 · local · 关闭对话接收方".into(),
            Self::Program(p) => format!(
                "{}  {} · {} · {}",
                if p.protocol == "tui" {
                    "独立终端"
                } else {
                    "会话程序"
                },
                p.name,
                p.protocol,
                p.program.display()
            ),
            Self::Service(s) => format!("本机服务  {} · {} · {}", s.name, s.model, s.endpoint),
            Self::Existing(label) => format!("已有配置  {label}"),
            Self::Stale(label) => format!("默认连接已失效  {label}"),
            Self::Configured(url, model) => format!("本机配置  {model} · {url}"),
        }
    }
}

impl Panel {
    fn new(desk: &Desk) -> Self {
        Self {
            target: Target::current(desk),
            data: Catalogue::default(),
            tab: 0,
            row: 0,
            filter: String::new(),
            searching: false,
            finder: false,
            editor: None,
            review: None,
            notice: String::new(),
        }
    }

    fn agent(&self) -> &'static str {
        AGENTS.get(self.tab.wrapping_sub(1)).copied().unwrap_or("")
    }

    fn provider(&self) -> Option<&Provider> {
        self.data.providers.get(self.tab.wrapping_sub(1))
    }

    fn rows(&self) -> Vec<Row<'_>> {
        let mut rows = vec![];
        if let Some(p) = self.provider() {
            rows.extend(p.stored.services.iter().map(Row::Service));
            if let Some((url, model)) = &p.profile {
                rows.push(Row::Configured(url, model));
            }
            if self.target.personal {
                if let Some(label) = &p.stored.preferred
                    && !p.existing.contains(label)
                {
                    rows.push(Row::Stale(label));
                }
                rows.extend(p.existing.iter().map(|m| Row::Existing(m)));
            }
        } else {
            rows.push(Row::Local);
            rows.extend(self.data.programs.iter().map(Row::Program));
        }
        if !self.filter.is_empty() {
            let query = self.filter.to_lowercase();
            rows.retain(|r| r.title().to_lowercase().contains(&query));
        }
        rows
    }

    fn change_tab(&mut self, tab: usize, desk: &Desk) {
        self.tab = tab;
        self.filter.clear();
        self.notice.clear();
        self.row = self
            .rows()
            .iter()
            .position(|r| self.active(desk, *r))
            .or_else(|| self.rows().iter().position(|r| self.default(*r)))
            .unwrap_or_default();
    }

    fn active(&self, desk: &Desk, row: Row<'_>) -> bool {
        let agent = desk.agent_name();
        match row {
            Row::Local => agent == "local",
            Row::Program(prog) => prog.name == agent,
            Row::Existing(label) => {
                agent == self.agent() && desk.active_model() == Some((label, true))
            }
            Row::Service(s) => {
                agent == self.agent()
                    && desk.active_service_id() == Some(s.id)
                    && desk.active_model() == Some((&s.model, false))
            }
            Row::Configured(url, model) => {
                agent == self.agent()
                    && desk.active_endpoint() == Some(url)
                    && desk.active_model() == Some((model, false))
            }
            Row::Stale(_) => false,
        }
    }

    fn default(&self, row: Row<'_>) -> bool {
        match row {
            Row::Service(s) => s.default,
            Row::Existing(label) | Row::Stale(label) => self
                .provider()
                .is_some_and(|p| p.stored.preferred.as_deref() == Some(label)),
            _ => false,
        }
    }

    fn send(&mut self, op: Op) -> Action {
        let guarded = matches!(
            op,
            Op::Save(..)
                | Op::Delete(_)
                | Op::Preferred { .. }
                | Op::Select(_, AgentSelection::Service { .. })
        );
        let before = self
            .provider()
            .filter(|_| guarded)
            .map(|p| p.stored.clone());
        self.notice.clear();
        Action::Send(Submission::Connections(Box::new(Request {
            target: self.target,
            agent: self.agent(),
            before,
            op,
            data: None,
            models: vec![],
            saved: None,
        })))
    }

    fn selected(&self, choice: AgentSelection) -> Result<Op> {
        let agent = self.agent();
        let data = self.provider().context("请先选择程序")?;
        if let Some(error) = data.storage_error.as_ref().or(data.program_error.as_ref()) {
            bail!("{error}");
        }
        let program = self
            .data
            .programs
            .iter()
            .find(|p| native(p, agent))
            .context("找不到匹配的原生程序，请检查安装和协议后重新检测")?;
        Ok(Op::Select(Some(program.clone()), choice))
    }

    fn review(&mut self, op: Op) -> Action {
        let text = self.description(&op);
        self.notice.clear();
        self.review = Some(Review {
            op,
            text,
            scroll: ReviewViewport::default(),
        });
        Action::Draw
    }

    fn browse(&mut self, code: KeyCode, desk: &Desk) -> Result<Action> {
        let rows = self.rows();
        let agent = self.agent();
        let Some(row) = rows.get(self.row).copied() else {
            bail!("没有符合条件的连接，可按 n 新增本机服务");
        };
        let preferred = self.default(row);
        let op = match (code, row) {
            (Enter, Row::Local) => Op::Select(None, AgentSelection::Select("local".into())),
            (Enter, Row::Program(program)) => {
                if let Some(index) = AGENTS.iter().position(|agent| native(program, agent)) {
                    self.change_tab(index + 1, desk);
                    return Ok(Action::Draw);
                }
                if program.protocol == "tui" {
                    ensure!(self.target.personal, "仅本机库主可打开独立终端");
                    Op::Terminal(program.clone())
                } else {
                    ensure!(direct(program), "不支持该会话协议，请核对程序配置");
                    Op::Select(
                        Some(program.clone()),
                        AgentSelection::Select(program.name.clone()),
                    )
                }
            }
            (Enter, Row::Existing(label)) => self.selected(AgentSelection::Existing {
                agent: agent.into(),
                label: label.into(),
            })?,
            (Enter, Row::Service(s)) => self.selected(Fields::from(s).choice(agent, Some(s))?)?,
            (Enter, Row::Configured(url, model)) => self.selected(AgentSelection::Once {
                agent: agent.into(),
                url: url.into(),
                model: model.into(),
            })?,
            (Char('d'), Row::Existing(label) | Row::Stale(label)) => Op::Preferred {
                label: label.into(),
                clear: preferred,
            },
            (Char('d'), Row::Service(s)) => {
                let mut fields = Fields::from(s);
                fields.default = !preferred;
                Op::Save(Some(s.clone()), fields)
            }
            (Char('x') | Delete, Row::Service(s)) => Op::Delete(s.clone()),
            (Char('t'), Row::Existing(label)) => {
                let url = label
                    .split_once(" · http://")
                    .map(|(_, address)| format!("http://{address}"));
                Op::Probe {
                    url,
                    existing: Some(label.into()),
                }
            }
            (Char('t' | 'e'), Row::Service(_) | Row::Configured(..)) => {
                let editor = match row {
                    Row::Service(s) => Editor::new(Some(s.clone()), Fields::from(s)),
                    Row::Configured(url, model) => Editor::new(
                        None,
                        Fields {
                            url: url.into(),
                            model: model.into(),
                            ..Fields::default()
                        },
                    ),
                    _ => unreachable!(),
                };
                let action = editor.fields.probe();
                self.editor = Some(editor);
                if code == Char('t') {
                    action?
                } else {
                    return Ok(Action::Draw);
                }
            }
            (_, Row::Stale(_)) => bail!("此默认连接已失效，请按 d 清除默认项"),
            _ => bail!("此行不支持该操作"),
        };
        Ok(self.review(op))
    }

    fn process(&mut self, event: Event, desk: &Desk) -> Result<Action> {
        if let Some(review) = &mut self.review {
            let Event::Key(key) = event else {
                return Ok(Action::Draw);
            };
            if key.code == Esc || key.code == Char('n') {
                self.review = None;
            } else if key.code == Char('y') && key.modifiers.is_empty() {
                ensure!(review.scroll.at_end(), "请先滚动至末尾核对全部内容");
                let op = self.review.take().unwrap().op;
                match op {
                    Op::Discard => self.editor = None,
                    Op::Terminal(program) => {
                        ensure!(
                            self.target.personal && program.protocol == "tui",
                            "此账号不可打开独立终端"
                        );
                        #[cfg(target_os = "linux")]
                        return Ok(Action::Terminal(program));
                        #[cfg(not(target_os = "linux"))]
                        bail!("原生独立终端需要 Linux");
                    }
                    op => return Ok(self.send(op)),
                }
            } else {
                review.scroll.scroll(key.code);
            }
        } else if self.editor.is_some() {
            return self.edit(event);
        } else if self.searching {
            match event {
                Event::Key(k) if k.code == Enter => self.searching = false,
                Event::Key(k) if k.code == Esc => {
                    self.filter.clear();
                    self.searching = false;
                }
                _ => editor::append(&mut self.filter, &event)?,
            }
            self.row = 0;
        } else if let Event::Key(key) = event {
            if key
                .modifiers
                .intersects(KeyModifiers::ALT | KeyModifiers::CONTROL)
            {
                return Ok(Action::Draw);
            }
            match key.code {
                Char('1'..='3') => {
                    let Char(c) = key.code else { unreachable!() };
                    self.change_tab((c as u8 - b'1') as usize, desk);
                }
                Tab | Right => self.change_tab((self.tab + 1) % 3, desk),
                BackTab | Left => self.change_tab((self.tab + 2) % 3, desk),
                Char('/') => self.searching = true,
                Esc => {
                    self.filter.clear();
                    self.row = 0;
                }
                Up | Char('k') => self.row = self.row.saturating_sub(1),
                Home => self.row = 0,
                PageUp => self.row = self.row.saturating_sub(8),
                Down | Char('j') | End | PageDown => {
                    let step = match key.code {
                        End => usize::MAX,
                        PageDown => 8,
                        _ => 1,
                    };
                    self.row = self
                        .row
                        .saturating_add(step)
                        .min(self.rows().len().saturating_sub(1));
                }
                Char('r') => return Ok(self.send(Op::Discover)),
                Char('n') if self.tab > 0 => {
                    ensure!(
                        self.provider().unwrap().storage_error.is_none(),
                        "请先修复本机服务存储"
                    );
                    self.editor = Some(Editor::blank());
                }
                Enter | Delete | Char('d' | 'e' | 'x' | 't') => return self.browse(key.code, desk),
                _ => {}
            }
        }
        Ok(Action::Draw)
    }
}

pub(super) fn open(ui: &mut Ui) -> Action {
    if ui.offline.is_some() {
        ui.error = Some("请先按 F5 重新连接工作区".into());
        return Action::Draw;
    }
    let mut panel = Panel::new(&ui.desk);
    let load = panel.send(Op::Discover);
    ui.connections.0 = Some(panel);
    load
}

pub(super) fn input(ui: &mut Ui, event: Event) -> Action {
    let Some(p) = &mut ui.connections.0 else {
        return Action::Draw;
    };
    if matches!(event, Event::Key(key) if key.kind != KeyEventKind::Press) {
        return Action::Draw;
    }
    if p.target != Target::current(&ui.desk) {
        ui.connections.0 = None;
        ui.error = Some("账号、工作范围或会话已变，请重新打开模型与连接".into());
        return Action::Draw;
    }
    if matches!(event, Event::Key(key) if key.code == F(5)) {
        p.review = None;
        return Action::Send(Submission::Reconnect);
    }
    if p.finder {
        return finder::input(ui, event);
    }
    if ui.accounts.show
        && p.review.is_none()
        && p.editor.is_none()
        && !p.searching
        && matches!(event,Event::Key(key) if key.code==Char('f') && key.modifiers==KeyModifiers::CONTROL)
    {
        p.finder = true;
        p.filter.clear();
        p.row = 0;
        return Action::Draw;
    }
    if ui.offline.is_some()
        && p.review
            .as_ref()
            .is_some_and(|r| !matches!(r.op, Op::Discard))
        && matches!(event,Event::Key(key) if key.code==Char('y'))
    {
        ui.error = Some("请先按 F5 重新连接工作区".into());
        return Action::Draw;
    }
    if matches!(event, Event::Key(key) if key.code == Esc)
        && p.editor.is_none()
        && p.review.is_none()
        && !p.searching
        && p.filter.is_empty()
    {
        ui.connections.0 = None;
        ui.error = None;
        return Action::Draw;
    }
    if matches!(event, Event::Key(_) | Event::Paste(_)) {
        ui.error = None;
        p.notice.clear();
    }
    match p.process(event, &ui.desk) {
        Ok(a) => a,
        Err(e) => {
            ui.error = Some(e.to_string());
            Action::Draw
        }
    }
}

pub(super) fn receive(ui: &mut Ui, request: Request) {
    let Some(panel) = &mut ui.connections.0 else {
        return;
    };
    if request.target != Target::current(&ui.desk) || request.target != panel.target {
        ui.connections.0 = None;
        ui.error = Some("会话已切换，请重新核对连接".into());
        return;
    }
    if ui.error.is_some() {
        return;
    }
    if let Some(data) = request.data {
        panel.data = data;
    }
    panel.notice = match request.op {
        Op::Discover => {
            if !panel.finder {
                panel.change_tab(panel.tab, &ui.desk);
            }
            "已检测本机程序与设置，未启动程序或查询远程服务"
        }
        Op::Save(..) => {
            panel.editor = None;
            panel.filter.clear();
            panel.row = panel
                .rows()
                .iter()
                .position(|r| matches!(r, Row::Service(s) if Some(s.id) == request.saved))
                .unwrap_or_default();
            "已保存到本机，当前会话不会自动切换"
        }
        Op::Delete(_) => "已删除本机服务，相关会话需重新选用连接",
        Op::Preferred { .. } => "已更新本机默认连接，当前会话不会自动切换",
        Op::Select(..) => {
            ui.connections.0 = None;
            ui.accounts.show = false;
            ui.open_chat();
            ui.feedback = Some(format!(
                "已选择 {}，尚未发送问题",
                escaped(ui.desk.agent_name())
            ));
            return;
        }
        Op::Probe {
            url,
            existing: None,
        } => {
            if let Some(editor) = &mut panel.editor
                && url.as_deref() == Some(editor.fields.endpoint())
            {
                editor.detected(request.models);
            }
            "已读取本机模型列表，选择模型后可保存或仅本次使用"
        }
        Op::Probe { url: Some(_), .. } => "已核对配置并读到本机模型列表，未发送问题",
        Op::Probe { .. } => "原程序中仍有此配置，未验证远程服务或计费状态",
        Op::Terminal(_) | Op::Discard => return,
    }
    .into();
    panel.row = panel.row.min(panel.rows().len().saturating_sub(1));
}
