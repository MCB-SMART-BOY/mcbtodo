//! The same inspected directory, copy plan and acceptance checks as Desktop.
//! A second window never writes device selection or prepares a directory.
use super::{daily::escaped, review::ReviewViewport, session, theme::Theme};
use anyhow::{Context, Result, ensure};
use chrono::NaiveDate;
use chrono_tz::Tz;
use crossterm::event::{self, Event, KeyCode::*, KeyEventKind, KeyModifiers};
use mcbtodo_client::{
    desk::{
        Desk,
        workspace::{Kind, Migration, Prepared, SetupIssue, Target},
    },
    host::{WorkspacePaths, workspace_id},
};
use mcbtodo_domain::Id;
use ratatui::{
    DefaultTerminal, Frame,
    layout::{
        Constraint::{Length, Min},
        Layout,
    },
    widgets::{Block, Paragraph},
};
use std::path::Path;

pub fn choose_workspace(
    paths: &WorkspacePaths,
    path: Option<&Path>,
    zone: Tz,
    date: Option<NaiveDate>,
) -> Result<Option<Desk>> {
    session::require_terminal()?;
    let (mut screen, mut terminal) = session::Screen::enter()?;
    screen.set_command_paste(true)?;
    Chooser::new(paths, zone, date, false).run(&mut terminal, path)
}

pub(super) fn separate(
    terminal: &mut DefaultTerminal,
    paths: &WorkspacePaths,
    zone: Tz,
    date: Option<NaiveDate>,
) -> Result<Option<Desk>> {
    Chooser::new(paths, zone, date, true).run(terminal, None)
}

struct Chooser<'a> {
    paths: &'a WorkspacePaths,
    separate: bool,
    date: Option<NaiveDate>,
    fields: [String; 3],
    field: usize,
    checked: Option<Inspected>,
    notice: String,
    review: ReviewViewport,
}

struct Inspected {
    target: Target,
    root: Option<Id>,
    plan: Option<Migration>,
    prepared: Option<Prepared>,
}

fn setup_notice(err: &anyhow::Error) -> String {
    if err.downcast_ref::<mcbtodo_client::ClientError>()
        == Some(&mcbtodo_client::ClientError::UpgradeRequired)
    {
        return super::desk::notice::message(err);
    }
    match SetupIssue::classify(err) {
        Some(SetupIssue::MissingCore) => "未找到 mcbtodo 核心程序，请检查安装位置",
        Some(SetupIssue::CorePermission) => "无法启动 mcbtodo 核心程序，请核对执行权限",
        Some(SetupIssue::OwnerBusy) => "工作区正在使用，请先关闭其他写入者和原服务",
        Some(SetupIssue::RootChanged) => "工作区或世代已经改变，请重新选择目录",
        Some(SetupIssue::DestinationExists) => "目标已存在，保留原文件，请重新核对位置",
        Some(SetupIssue::PreparationUnconfirmed) => {
            "准备结果未知，请先核对目标目录，勿重复创建或迁移"
        }
        Some(SetupIssue::SourceUnavailable) => "原库或配套 WAL 不可用，请检查完整备份",
        Some(SetupIssue::UnitRead) => "无法读取服务配置，请核对文件和读取权限",
        Some(SetupIssue::UnitMismatch) => "服务配置不匹配，请保留原件并用 mcbtodo doctor 核对",
        Some(SetupIssue::Incompatible) => "工作区协议不兼容，请核对客户端和服务版本",
        Some(SetupIssue::MissingCredential) => "未找到本机服务凭据，请核对服务状态",
        _ => return super::desk::notice::message(err),
    }
    .into()
}

impl Inspected {
    fn discover(paths: &WorkspacePaths, path: Option<&Path>, separate: bool) -> Result<Self> {
        let target = Target::discover(paths, path)?;
        ensure!(
            !separate || target.kind == Kind::Current,
            "另开窗口仅接受已有的当前版本 SQLite 工作区，不会更改默认目录"
        );
        let root = match target.kind {
            Kind::Current => Some(workspace_id(&target.root)?),
            Kind::Other | Kind::Unavailable => {
                anyhow::bail!("无法识别此目录。请保留原文件，检查目录或换一个位置")
            }
            _ => None,
        };
        let plan = matches!(target.kind, Kind::Backup | Kind::Upgrade)
            .then(|| Migration::plan(&target, paths))
            .transpose()?;
        Ok(Self {
            target,
            root,
            plan,
            prepared: None,
        })
    }

    fn action(&self, separate: bool) -> &'static str {
        if self.prepared.is_some() {
            return "切换并打开";
        }
        match self.target.kind {
            Kind::Current if separate => "仅在新窗口打开",
            Kind::Current => "打开并记住此工作区",
            Kind::Empty => "创建「我的工作」并打开",
            Kind::Backup => "验证并恢复到新目录",
            Kind::Upgrade => "冷备份并转换到新目录",
            _ => "重新检查目录",
        }
    }

    fn details(&self, separate: bool) -> String {
        use std::fmt::Write;
        let mut text = format!(
            "{}\n{}",
            self.action(separate),
            escaped(&self.target.root.to_string_lossy())
        );
        if let Some(path) = &self.target.preserved {
            let _ = write!(text, "\n保留原目录  {}", escaped(&path.to_string_lossy()));
        }
        if let Some(root) = self.root {
            let _ = write!(text, "\n根标识  {root}");
        }
        if let Some(prepared) = &self.prepared {
            let r = prepared.review();
            let _ = write!(
                text,
                "\n\n历史序号   {} → {}    修订 {}    用户 {}\n原世代  {}\n新世代  {}\n本机管理员  {}   {}\n关闭会话 {}    失效授权 {}    有效根管理授权 {}\n\n请核对新库并重新授权。保持原库离线，两边的写入不能自动合并。Esc 保留副本和原默认设置。",
                r.source.seq,
                r.head.seq,
                r.revisions,
                r.users,
                r.source.epoch,
                r.head.epoch,
                escaped(&r.manager.name),
                r.manager.id,
                r.closed_sessions,
                r.inactive_grants,
                r.management_grants
            );
        } else if let Some(plan) = &self.plan {
            let _ = write!(
                text,
                "\n新位置  {}",
                escaped(&plan.destination().to_string_lossy())
            );
            if let Some(path) = plan.backup() {
                let _ = write!(
                    text,
                    "\n未加密的冷备份  {}",
                    escaped(&path.to_string_lossy())
                );
            }
            text.push_str("\n\n请先停止原服务和其他写入。转换会关闭旧会话并撤销普通授权。此步只生成新副本，再次核对后才切换。");
        } else if separate {
            text.push_str("\n\n沿用当前服务，不更改默认工作区。若该服务正在使用其他工作区，请选择别的目录或取消。");
        } else {
            text.push_str(
                "\n\n连接成功后，命令行、终端和桌面端将共用此默认目录。显示时区仅限本次打开。",
            );
        }
        text
    }
}

impl<'a> Chooser<'a> {
    fn new(paths: &'a WorkspacePaths, zone: Tz, date: Option<NaiveDate>, separate: bool) -> Self {
        Self {
            paths,
            separate,
            date,
            fields: [String::new(), zone.to_string(), String::new()],
            field: 0,
            checked: None,
            notice: String::new(),
            review: Default::default(),
        }
    }
    fn inspect(&mut self, path: Option<&Path>) -> Result<()> {
        self.checked = None;
        self.fields[2].clear();
        self.review = Default::default();
        let check = Inspected::discover(self.paths, path, self.separate)?;
        self.fields[0] = check
            .target
            .root
            .to_str()
            .context("请输入 UTF-8 工作区路径")?
            .to_owned();
        self.checked = Some(check);
        self.notice.clear();
        Ok(())
    }
    fn failed(&mut self, error: &anyhow::Error) {
        if SetupIssue::classify(error) == Some(SetupIssue::PreparationUnconfirmed) {
            // Another Enter may inspect the actual destination, never repeat
            // the previously authorized creation or migration.
            if let Some(check) = self.checked.take()
                && let Some(plan) = check.plan
            {
                self.fields[0] = plan.destination().to_string_lossy().into_owned();
            }
            self.field = 0;
            self.fields[2].clear();
            self.review = Default::default();
        }
        self.notice = setup_notice(error);
    }
    fn proceed(&mut self) -> Result<Option<Desk>> {
        let zone = self.fields[1]
            .trim()
            .parse::<Tz>()
            .context("显示时区无效，可填写 Asia/Shanghai 或 UTC")?;
        let Some(check) = self.checked.as_mut() else {
            let path = self.fields[0].clone();
            ensure!(!path.trim().is_empty(), "请先输入工作区绝对路径");
            let path = Path::new(&path);
            ensure!(path.is_absolute(), "工作区路径需要以 / 开头");
            self.inspect(Some(path))?;
            return Ok(None);
        };
        ensure!(self.review.at_end(), "请先按 PgDn 看完核对内容");
        if let Some(prepared) = &check.prepared {
            return prepared
                .connect_terminal(self.paths, zone, self.date)
                .map(Some);
        }
        if let Some(plan) = &check.plan {
            let manager = self.fields[2].trim();
            let id = (!manager.is_empty())
                .then(|| manager.parse::<Id>())
                .transpose()
                .context("请填写管理员 UUID 或留空")?;
            let prepared = plan.prepare(self.paths, id)?;
            check.target = prepared.target();
            check.root = Some(prepared.review().head.root);
            self.fields[0] = check.target.root.to_string_lossy().into_owned();
            check.prepared = Some(prepared);
            self.field = 0;
            self.review = Default::default();
            self.notice = "已生成新副本，请核对后再切换".into();
            return Ok(None);
        }
        if self.separate {
            let root = check.root.context("需要已有工作区")?;
            ensure!(
                check.target.kind == Kind::Current && workspace_id(&check.target.root)? == root,
                SetupIssue::RootChanged
            );
            let target =
                mcbtodo_client::workspace::Target::resolve(self.paths, Some(&check.target.root))?;
            let desk = Desk::terminal(self.paths, target, zone, self.date, None)?;
            ensure!(
                desk.view.cursor.root == root && desk.is_owner() && desk.session_id().is_none(),
                SetupIssue::RootChanged
            );
            return Ok(Some(desk));
        }
        let (target, result) = check
            .target
            .clone()
            .connect_terminal(self.paths, zone, self.date, check.root);
        // A failed handshake after creation must retry this directory, never create again.
        if check.target.kind == Kind::Empty && target.kind == Kind::Current {
            check.root = Some(workspace_id(&target.root)?);
            self.review = Default::default();
        }
        check.target = target;
        result.map(Some)
    }
    fn edit(&mut self, value: &str, clear: bool, back: bool) {
        if value.chars().any(char::is_control) || value.len() > 4096 {
            self.notice = "请使用不含控制符的单行文本".into();
            return;
        }
        if self.field == 0 {
            self.checked = None;
            self.fields[2].clear();
            self.review = Default::default();
        }
        let field = &mut self.fields[self.field];
        if clear {
            field.clear();
        }
        if back {
            field.pop();
        }
        if field.len() + value.len() <= 4096 {
            field.push_str(value);
        }
        self.notice.clear();
    }
    fn run(mut self, terminal: &mut DefaultTerminal, path: Option<&Path>) -> Result<Option<Desk>> {
        ensure!(std::env::var_os("MCB_SESSION").is_none(), "需要本机库主");
        if !self.separate
            && let Err(e) = self.inspect(path)
        {
            self.fields[0] = path
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            self.notice = setup_notice(&e);
        }
        let theme = Theme::workstation(session::no_color_requested());
        loop {
            terminal.draw(|frame| self.draw(frame, theme))?;
            let key = match event::read()? {
                Event::Paste(s) => {
                    self.edit(&s, false, false);
                    continue;
                }
                Event::Key(k) if k.kind == KeyEventKind::Press => k,
                _ => continue,
            };
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            match key.code {
                Esc => return Ok(None),
                Char('c' | 'w' | 'q') if ctrl => return Ok(None),
                Tab | BackTab => {
                    let n = if self
                        .checked
                        .as_ref()
                        .is_some_and(|c| c.plan.is_some() && c.prepared.is_none())
                    {
                        3
                    } else {
                        2
                    };
                    self.field = (self.field + if key.code == Tab { 1 } else { n - 1 }) % n;
                }
                Char('o') if ctrl => {
                    self.field = 0;
                    self.edit("", true, false);
                }
                Char('u') if ctrl => self.edit("", true, false),
                Backspace => self.edit("", false, true),
                Char(c) if !ctrl => self.edit(&c.to_string(), false, false),
                PageUp | PageDown | Up | Down | Home | End => self.review.scroll(key.code),
                Enter => {
                    if self.checked.is_some() && self.review.at_end() {
                        self.notice = "正在核对，请稍候…".into();
                        terminal.draw(|frame| self.draw(frame, theme))?;
                    }
                    match self.proceed() {
                        Ok(Some(desk)) => return Ok(Some(desk)),
                        Ok(None) => {}
                        Err(err) => self.failed(&err),
                    }
                }
                _ => {}
            }
        }
    }
    fn draw(&self, frame: &mut Frame<'_>, theme: Theme) {
        let rect = frame.area();
        frame.render_widget(
            Block::default().style(
                ratatui::style::Style::new()
                    .bg(theme.background)
                    .fg(theme.text_primary),
            ),
            rect,
        );
        let [head, input, body, notice, hints] = Layout::vertical([
            Length(1),
            Length(1),
            Min(1),
            Length(if self.notice.is_empty() { 0 } else { 2 }),
            Length(1),
        ])
        .areas(rect);
        let title = if self.separate {
            "另开工作区 · 保留原窗口和默认目录"
        } else {
            "选择工作区 · 创建、升级或恢复"
        };
        frame.render_widget(
            Paragraph::new(format!(
                " ◩  mcbtodo     {title}    时区 {}",
                escaped(&self.fields[1])
            ))
            .style(theme.title()),
            head,
        );
        let name = ["目录", "本次显示时区", "根管理员 UUID（可留空）"][self.field];
        let text = format!(" {name}   {}▏", escaped(&self.fields[self.field]));
        let width = ratatui::text::Line::raw(&text).width() as u16;
        frame.render_widget(
            Paragraph::new(text)
                .style(theme.selected())
                .scroll((0, width.saturating_sub(input.width))),
            input,
        );
        let content = self
            .checked
            .as_ref()
            .map(|c| c.details(self.separate))
            .unwrap_or_else(|| "输入工作区绝对路径，按 Enter 检查。此步不会更改目录。".into());
        self.review.draw(frame, body, " 核对 ", &content, theme);
        frame.render_widget(
            Paragraph::new(escaped(&self.notice))
                .style(theme.warning())
                .wrap(ratatui::widgets::Wrap { trim: false }),
            notice,
        );
        let enter = if self.checked.is_some() {
            "确认"
        } else {
            "检查"
        };
        frame.render_widget(
            Paragraph::new(format!(
                " Enter {enter}   Ctrl+O 换目录   Tab 换字段   Ctrl+U 清空   PgDn 继续   Esc 取消"
            ))
            .style(theme.muted()),
            hints,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};
    #[test]
    fn service_read_errors_and_mismatches_keep_separate_guidance() {
        use mcbtodo_platform::service::UnitError;
        let read = UnitError::Read(std::io::Error::other("PRIVATE_PATH"));
        let notice = |error| setup_notice(&anyhow::Error::new(error).context("PRIVATE_CONTEXT"));
        let (read, mismatch) = (notice(read), notice(UnitError::Mismatch));
        assert!(read.contains("读取权限") && !read.contains("doctor"));
        assert!(mismatch.contains("doctor") && !mismatch.contains("读取权限"));
        assert!(!read.contains("PRIVATE") && !mismatch.contains("PRIVATE"));
        for (issue, expected) in [
            (SetupIssue::MissingCore, "安装位置"),
            (SetupIssue::CorePermission, "执行权限"),
            (SetupIssue::PreparationUnconfirmed, "结果未知"),
            (SetupIssue::Incompatible, "版本"),
        ] {
            let label = setup_notice(&anyhow::Error::new(issue).context("PRIVATE_PATH"));
            assert!(label.contains(expected) && !label.contains("PRIVATE"));
        }
    }
    #[test]
    fn unconfirmed_preparation_requires_fresh_inspection_before_any_write() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().into());
        let root = home.path().join("target");
        let mut ui = Chooser::new(&paths, Tz::UTC, None, false);
        ui.inspect(Some(&root))?;
        ui.fields[2] = Id::new_v4().to_string();
        ui.failed(&anyhow::Error::new(SetupIssue::PreparationUnconfirmed).context("PRIVATE"));
        assert!(ui.checked.is_none() && ui.fields[2].is_empty());
        assert!(ui.notice.contains("结果未知") && !ui.notice.contains("PRIVATE"));
        assert!(ui.proceed()?.is_none());
        assert_eq!(ui.checked.unwrap().target.root, root);
        assert!(!root.exists());
        let upgrade =
            anyhow::Error::new(mcbtodo_client::ClientError::UpgradeRequired).context("PRIVATE");
        let message = setup_notice(&upgrade);
        assert!(message.contains("需要升级") && !message.contains("PRIVATE"));
        Ok(())
    }
    #[test]
    fn editing_path_and_invalid_zone_cannot_authorize_creation() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let mut ui = Chooser::new(&paths, Tz::UTC, None, false);
        let root = home.path().join("空目录");
        ui.inspect(Some(&root))?;
        assert!(ui.proceed().is_err());
        for (width, height) in [(24, 5), (28, 6), (112, 23)] {
            let mut t = Terminal::new(TestBackend::new(width, height))?;
            t.draw(|f| ui.draw(f, Theme::default()))?;
        }
        ui.fields[1] = "unknown".into();
        assert!(ui.proceed().is_err());
        ui.edit("2", false, false);
        assert!(ui.checked.is_none());
        assert!(!root.exists());
        assert_eq!(std::fs::read_dir(home.path())?.count(), 0);
        Ok(())
    }
    #[test]
    fn new_window_refuses_empty_or_other_folder_without_writing() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let target = home.path().join("empty");
        assert!(Inspected::discover(&paths, Some(&target), true).is_err());
        assert!(!target.exists());
        std::fs::create_dir(&target)?;
        std::fs::write(target.join("note.md"), "text")?;
        assert!(Inspected::discover(&paths, Some(&target), false).is_err());
        assert!(!paths.state_dir().exists());
        Ok(())
    }
}
