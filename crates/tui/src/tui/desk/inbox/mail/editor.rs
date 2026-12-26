use super::*;
use crossterm::event::KeyCode::*;

fn letter_text([address, subject, body]: &[String; 3]) -> String {
    format!("收件人  {address}\n主题  {subject}\n\n{body}")
}

impl Panel {
    fn choices(&self, ui: &Ui) -> Vec<(Id, String)> {
        if self.mode == Mode::Move {
            return ui
                .desk
                .scopes
                .iter()
                .filter(|s| self.entry.as_ref().is_none_or(|e| e.home != s.id))
                .map(|s| (s.id, s.name.clone()))
                .collect();
        }
        let mut query = self
            .entry
            .as_ref()
            .map(|e| e.title.clone())
            .unwrap_or_default();
        for evidence in &self.sources {
            query.push_str(&evidence.text);
        }
        let query = query.to_lowercase();
        let mut rows = ui
            .desk
            .view
            .rows
            .iter()
            .filter(|r| !r.item.inbox && r.item.status.is_active())
            .map(|r| {
                let title = &r.item.title;
                let folded = title.to_lowercase();
                let common = folded
                    .chars()
                    .filter(|ch| ch.is_alphanumeric() && query.contains(*ch))
                    .count();
                let priority = if query.contains(&folded) {
                    usize::MAX
                } else {
                    common
                };
                (priority, r.item.id, title)
            })
            .collect::<Vec<_>>();
        rows.sort_by_key(|(score, _, title)| (std::cmp::Reverse(*score), *title));
        rows.into_iter()
            .map(|(score, id, title)| {
                (
                    id,
                    if score >= 2 {
                        format!("可能相关 · {title}")
                    } else {
                        title.clone()
                    },
                )
            })
            .collect()
    }
    fn reset(&mut self, mode: Mode) {
        self.mode = mode;
        self.fields = Default::default();
        self.index = 0;
        self.scroll = 0;
        self.view.set((0, 0, 0));
        self.reviewed.set(0);
        self.confirm = false;
        self.error = None;
    }
    fn edit(&mut self, mode: Mode) -> Result<()> {
        self.reset(mode);
        let row = self.message()?;
        self.fields = match mode {
            Mode::Reply if self.reply_raw.is_some() => [
                self.reply.address.clone(),
                self.reply.subject.clone(),
                self.reply.body.clone(),
            ],
            Mode::Reply => [
                self.sources
                    .first()
                    .map(|s| s.author.clone())
                    .unwrap_or_default(),
                format!("回复 · {}", row.title),
                String::new(),
            ],
            _ => [row.title.clone(), String::new(), String::new()],
        };
        self.index = usize::from(mode == Mode::Attach);
        Ok(())
    }
    fn caption(&self) -> &'static str {
        match self.mode {
            Mode::Detail if self.filed => "原始依据与回复",
            Mode::Detail => "收件详情",
            Mode::Import => "导入原文",
            Mode::Attach => "补充依据",
            Mode::Recover => "核对原文补录目标",
            Mode::Reply => "回复草稿 · 仅保存本机",
            Mode::Move => "移动到其他范围",
            Mode::Related => "核对关联工作",
            Mode::Copy => "复制草稿",
        }
    }
    fn lines(&self, ui: &Ui) -> Vec<String> {
        let mut rows = vec![];
        if let Some(entry) = &self.entry {
            rows.push(entry.title.clone());
            let home = ui
                .desk
                .scopes
                .iter()
                .find(|s| s.id == entry.home)
                .map_or_else(|| entry.home.to_string(), |s| s.name.clone());
            rows.push(format!("归属  {home}  ·  编号  {}", entry.id));
        }
        match self.mode {
            Mode::Import | Mode::Attach | Mode::Reply => {
                let labels = if self.mode == Mode::Reply {
                    ["收件人", "主题", "正文"]
                } else {
                    rows.push(format!(
                        "来源  {}  ·  {}{}",
                        self.origin.label(),
                        if self.reported {
                            "转述，未核实"
                        } else {
                            "原文"
                        },
                        if self.sample { " · 本地示例" } else { "" }
                    ));
                    rows.push(if self.mode == Mode::Import {
                        "主题会写入共享工作区。作者与原文只存本机。".into()
                    } else {
                        "依据仅保存在本机。".into()
                    });
                    ["主题", "发件人 / 作者", "原文"]
                };
                for (i, label) in labels.iter().enumerate() {
                    if i == 0 && self.mode == Mode::Attach {
                        continue;
                    }
                    let marker = if !self.confirm && i == self.index {
                        "›"
                    } else {
                        " "
                    };
                    rows.push(format!("{marker} {label}  {}", self.fields[i]));
                }
                if self.sample {
                    rows.extend(self.evidence().iter().skip(1).map(|e| {
                        format!(
                            "{} · {}  {}",
                            e.author,
                            if e.reported {
                                "转述，未核实"
                            } else {
                                "原文"
                            },
                            e.text
                        )
                    }));
                }
            }
            Mode::Detail | Mode::Recover => {
                let sources = if self.mode == Mode::Recover {
                    let Some(record) = ui.inbox.unattached.as_ref().filter(|r| r.current(&ui.desk))
                    else {
                        return vec!["原文已变化，请按 Esc 返回".into()];
                    };
                    rows.push(format!(
                        "待补录主题  {} · 核对以上目标编号。仅在本机补录，不会重复提交。",
                        record.title
                    ));
                    &record.sources
                } else {
                    if !self.filed && ui.inbox.unattached.is_some() {
                        rows.push("P 核对待补录原文".into());
                    }
                    &self.sources
                };
                if self.reply_raw.is_some() && self.mode == Mode::Detail {
                    rows.push("已保存本机回复草稿 · R 继续编辑".into());
                }
                if sources.is_empty() {
                    rows.push("没有附加原文 · + 补充依据".into());
                }
                for (n, s) in sources.iter().enumerate() {
                    rows.push(format!(
                        "{}. {} · {} · {}{}",
                        n + 1,
                        s.origin.label(),
                        s.author,
                        if s.reported {
                            "转述，未核实"
                        } else {
                            "原文"
                        },
                        if s.example { " · 本地示例" } else { "" }
                    ));
                    rows.push(s.text.clone());
                }
                if !self.filed && self.mode == Mode::Detail {
                    rows.push(
                        "w 核对相关工作 · f 转工作 · t 转并排期 · m 移动范围 · D 会话讨论".into(),
                    );
                }
            }
            Mode::Copy => {
                rows.push(letter_text(&self.fields));
            }
            Mode::Move | Mode::Related => {
                if self.mode == Mode::Related && self.sources.iter().any(|s| s.reported) {
                    rows.push("含转述，改变日程前请核实。".into());
                }
                let list = self.choices(ui);
                if list.is_empty() {
                    rows.push("没有可选项".into());
                }
                for (i, (id, name)) in list.iter().enumerate() {
                    if self.confirm && i != self.index {
                        continue;
                    }
                    let marker = if i == self.index { "›" } else { " " };
                    rows.push(format!("{marker} {name}   {id}"));
                }
            }
        }
        rows
    }
    fn hint(&self) -> &'static str {
        if self.confirm {
            return " y 确认 · Esc 返回修改 · PgDn 翻页";
        }
        match self.mode {
            Mode::Detail => " R 起草回复 · + 补充依据 · PgDn 翻页 · Esc 返回",
            Mode::Import | Mode::Attach => " Tab 换栏 · F2 来源 · F3 转述 · Enter 核对 · Esc 返回",
            Mode::Reply => " Ctrl+S 保存草稿 · Tab 换栏 · Ctrl+Y 复制 · Esc 取消",
            Mode::Related => " ↑↓ 选工作 · Enter 查看 · e 改名 · d 截止 · t 安排 · Esc 返回",
            Mode::Move => " ↑↓ 选范围 · Enter 核对 · Esc 取消",
            Mode::Copy => " 选择终端文字复制 · Esc 返回编辑",
            Mode::Recover => " y 确认本机补录 · Esc 取消 · PgDn 翻页",
        }
    }
    pub(in crate::tui::desk::inbox) fn draw(
        &self,
        frame: &mut Frame<'_>,
        area: Rect,
        ui: &Ui,
        theme: Theme,
    ) {
        let [header, body, notice, footer] = Layout::vertical([
            Length(u16::from(area.height >= 2)),
            Min(1),
            Length(u16::from(area.height >= 5)),
            Length(u16::from(area.height >= 3)),
        ])
        .areas(area);
        let mut lines = vec![];
        let stale = self.seen != ui.desk.view.cursor || ui.offline.is_some();
        if stale {
            lines.push("收件状态已变化，请按 Esc 返回并重读。".into());
        } else {
            for field in self.lines(ui) {
                for line in field.lines() {
                    lines.extend(wrapped_lines(
                        &escaped(line),
                        usize::from(body.width.max(1)),
                    ));
                }
            }
        }
        let total = lines.len();
        let h = usize::from(body.height);
        let mut start = self.scroll.min(total.saturating_sub(h));
        if !self.confirm
            && self.scroll == 0
            && let Some(n) = lines.iter().position(|s| s.starts_with('›'))
        {
            start = (n + 1).saturating_sub(h);
        }
        let end = (start + h).min(total);
        self.view.set((start, h.saturating_sub(1).max(1), total));
        if start <= self.reviewed.get() && !body.is_empty() && !stale {
            self.reviewed.set(end.max(self.reviewed.get()));
        }
        frame.render_widget(
            Span::styled(
                format!(
                    " {}{} · {end}/{total}",
                    if self.confirm { "确认 · " } else { "" },
                    self.caption()
                ),
                theme.title(),
            ),
            header,
        );
        frame.render_widget(
            Paragraph::new(lines[start..end].join("\n")).style(theme.secondary()),
            body,
        );
        if let Some(msg) = self
            .error
            .as_ref()
            .or(ui.error.as_ref())
            .or(ui.feedback.as_ref())
        {
            frame.render_widget(Span::styled(escaped(msg), theme.warning()), notice);
        }
        frame.render_widget(Span::styled(self.hint(), theme.accent()), footer);
    }
    fn job(&self, ui: &Ui) -> Result<Intent> {
        let intent = match self.mode {
            Mode::Import | Mode::Attach => {
                let evidence = self.evidence();
                ensure!(!evidence[0].text.is_empty(), "请填写原文");
                if self.mode == Mode::Import {
                    ensure!(!self.fields[0].trim().is_empty(), "请填写主题");
                    store::encode(&evidence)?;
                    Intent::Import(self.fields[0].trim().into(), evidence)
                } else {
                    let mut records = self.sources.clone();
                    ensure!(!records.contains(&evidence[0]), "这份依据已保存");
                    records.extend(evidence);
                    store::encode(&records)?;
                    Intent::Append(self.message()?.id, self.source_raw.clone(), records, false)
                }
            }
            Mode::Recover => {
                let entry = self.message()?;
                let record = ui
                    .inbox
                    .unattached
                    .as_ref()
                    .filter(|r| r.current(&ui.desk))
                    .context("请返回收件列表重新核对")?;
                ensure!(
                    ui.inbox.current(&ui.desk)
                        && !ui.inbox.frozen()
                        && ui.desk.write_status() == WriteStatus::Ready
                        && !self.filed
                        && ui.inbox.selected().is_some_and(|r| r.id == entry.id),
                    "请先核对回执并重新选择收件"
                );
                let mut records = self.sources.clone();
                for source in &record.sources {
                    if !records.contains(source) {
                        records.push(source.clone());
                    }
                }
                store::encode(&records)?;
                Intent::Append(entry.id, self.source_raw.clone(), records, true)
            }
            Mode::Reply => {
                let [address, subject, body] = self.fields.clone();
                let letter = Letter {
                    address,
                    subject,
                    body,
                };
                store::encode(&letter)?;
                Intent::Reply(self.message()?.id, self.reply_raw.clone(), letter)
            }
            Mode::Move => Intent::Move(
                self.message()?.id,
                self.choices(ui)
                    .get(self.index)
                    .context("请选择目标范围")?
                    .0,
            ),
            _ => bail!("请重新打开收件"),
        };
        Ok(intent)
    }
    fn insert(&mut self, text: &str) -> Result<()> {
        ensure!(
            self.fields[self.index].len() + text.len() <= 4096
                && !text
                    .chars()
                    .any(|c| c.is_control() && !(c == '\n' && self.index == 2)),
            "请检查换行、控制符和 4 KB 记录上限"
        );
        self.fields[self.index].push_str(text);
        self.scroll = usize::MAX;
        Ok(())
    }
    fn event(&mut self, ui: &mut Ui, event: Event) -> Result<(Action, bool)> {
        let stay = (Action::Draw, true);
        let edit = matches!(self.mode, Mode::Reply | Mode::Import | Mode::Attach);
        let stale = self.seen != ui.desk.view.cursor || ui.offline.is_some();
        if let Event::Paste(text) = event {
            if edit && !self.confirm && !stale {
                self.insert(&text)?;
            }
            return Ok(stay);
        }
        let Event::Key(key) = event else {
            return Ok(stay);
        };
        if key.kind == KeyEventKind::Release {
            return Ok(stay);
        }
        let press = key.kind == KeyEventKind::Press;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let plain = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let (offset, step, total) = self.view.get();
        match key.code {
            Esc if press => {
                if stale || (!self.confirm && matches!(self.mode, Mode::Import | Mode::Detail)) {
                    return Ok((Action::Draw, false));
                }
                if self.mode == Mode::Recover {
                    self.reset(Mode::Detail);
                } else if self.confirm {
                    self.confirm = false;
                    self.scroll = 0;
                } else if self.mode == Mode::Copy {
                    self.mode = Mode::Reply;
                } else {
                    self.reset(Mode::Detail);
                }
            }
            _ if stale => {}
            PageUp => self.scroll = offset.saturating_sub(step),
            PageDown => self.scroll = offset.saturating_add(step),
            Char('y') if press && plain && self.confirm => {
                ensure!(
                    total > 0 && self.reviewed.get() >= total,
                    "请先按 PgDn 读完核对页"
                );
                return Ok((send(&ui.desk, self.job(ui)?), true));
            }
            _ if self.confirm => {}
            Char('s') if press && ctrl && self.mode == Mode::Reply => {
                return Ok((send(&ui.desk, self.job(ui)?), true));
            }
            Char('y') if press && ctrl && self.mode == Mode::Reply => {
                self.mode = Mode::Copy;
                self.scroll = 0;
                crate::tui::desk::render::copy_text(&letter_text(&self.fields))?;
                ui.feedback = Some("已请求终端复制。如剪贴板未更新，请框选正文。".into());
            }
            Char('u') if ctrl && edit => {
                self.fields[self.index].clear();
                self.scroll = 0;
            }
            Enter if ctrl && edit && self.index == 2 => self.insert("\n")?,
            _ if !plain => {}
            Enter if press && matches!(self.mode, Mode::Import | Mode::Attach | Mode::Move) => {
                self.job(ui)?;
                self.confirm = true;
                self.scroll = 0;
                self.reviewed.set(0);
                self.view.set((0, 0, 0));
            }
            F(2) if press && matches!(self.mode, Mode::Import | Mode::Attach) => {
                self.origin = self.origin.next().unwrap_or_default()
            }
            F(3) if press && matches!(self.mode, Mode::Import | Mode::Attach) => {
                self.reported = !self.reported
            }
            Tab | BackTab if edit => {
                let low = usize::from(self.mode == Mode::Attach);
                let count = 3 - low;
                self.index = low
                    + (self.index - low + if key.code == BackTab { count - 1 } else { 1 }) % count;
                self.scroll = 0;
            }
            Enter if self.mode == Mode::Reply && self.index == 2 => self.insert("\n")?,
            Backspace if edit => {
                self.fields[self.index].pop();
                self.scroll = usize::MAX;
            }
            Char(ch) if edit => self.insert(ch.encode_utf8(&mut [0; 4]))?,
            Char('R' | 'r') if self.mode == Mode::Detail => self.edit(Mode::Reply)?,
            Char('+') if self.mode == Mode::Detail => self.edit(Mode::Attach)?,
            Char('P')
                if self.mode == Mode::Detail
                    && press
                    && !self.filed
                    && ui.inbox.unattached.is_some() =>
            {
                self.reset(Mode::Recover);
                self.confirm = true;
            }
            Char('w') if self.mode == Mode::Detail && !self.filed => self.reset(Mode::Related),
            Char('D') if self.mode == Mode::Detail && !self.filed && press => {
                return Ok((
                    crate::tui::desk::attachments::discuss(ui, self.message()?.id),
                    false,
                ));
            }
            Char('m') if self.mode == Mode::Detail && !self.filed => {
                ensure!(
                    ui.desk.is_owner()
                        && ui.desk.session_id().is_none()
                        && ui.desk.can_write_work(),
                    "只有具备编辑权限的本机库主可移动收件"
                );
                self.reset(Mode::Move);
            }
            Char('f' | 't') if self.mode == Mode::Detail && !self.filed && press => {
                ensure!(
                    ui.inbox.selected().map(|e| e.id) == Some(self.message()?.id),
                    "所选收件已变化"
                );
                return Ok((ui.inbox_key(key), false));
            }
            Up | Down | Home | End | Char('j' | 'k')
                if matches!(self.mode, Mode::Related | Mode::Move) =>
            {
                let len = self.choices(ui).len();
                crate::tui::workbench::move_cursor(&mut self.index, len, key.code);
                self.scroll = 0;
            }
            Enter | Char('e' | 'd' | 't') if self.mode == Mode::Related && press => {
                let id = self.choices(ui).get(self.index).context("没有可选工作")?.0;
                ui.open(Page::Items);
                ui.reveal_item(Some(id));
                ui.rebuild(Some(id));
                ensure!(ui.focus() == Some(id), "工作已变化，请重新核对");
                ui.inspect = true;
                return Ok((
                    match key.code {
                        Char('e') => ui.edit(Field::Rename),
                        Char('d') => ui.edit(Field::Due),
                        Char('t') => ui.edit(Field::Time),
                        _ => Action::Draw,
                    },
                    false,
                ));
            }
            _ => {}
        }
        Ok(stay)
    }
}

pub(in crate::tui::desk) fn input(ui: &mut Ui, event: Event) -> Action {
    let Some(mut panel) = ui.inbox.panel.take() else {
        return Action::Draw;
    };
    panel.error = None;
    ui.error = None;
    ui.feedback = None;
    match panel.event(ui, event) {
        Ok((action, stay)) => {
            if stay {
                ui.inbox.panel = Some(panel);
            }
            action
        }
        Err(e) => {
            panel.error = Some(e.to_string());
            ui.inbox.panel = Some(panel);
            Action::Draw
        }
    }
}
