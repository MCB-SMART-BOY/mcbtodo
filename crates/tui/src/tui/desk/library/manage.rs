//! Typed inventory edits. Pickers and previews retain the immutable snapshot
//! that supplied each identity; a poll cannot retarget a row or a draft.
use super::*;
use crate::tui::workbench::move_cursor;
use directory::{home, kind, label};
use mcbtodo_client::desk::environment::new_id;
use mcbtodo_domain::workspace::RelationKind;
use std::{cell::Cell, collections::HashSet};

#[derive(Default, Debug, Clone, Copy)]
pub(super) enum Purpose {
    #[default]
    Edit,
    Entry(Entry),
    Markdown(Id),
    Text,
    Description,
    Child,
    Extract {
        id: Id,
        revision: Id,
    },
}

impl Purpose {
    pub(super) fn title(self) -> Option<&'static str> {
        Some(match self {
            Self::Edit => return None,
            Self::Entry(_) => " 新建日记录 · Markdown",
            Self::Markdown(_) => " 新建 Markdown 文档 · 不自动关联为范围说明",
            Self::Text => " 新建文本资源",
            Self::Description => " 新建范围说明 · 保存前需核对可见范围",
            Self::Child => " 新建子范围 · 输入范围名称",
            Self::Extract { .. } => " 从原文提取工作 · 输入工作标题，原文会保留",
        })
    }
    pub(super) fn single_line(self) -> bool {
        matches!(self, Self::Child | Self::Extract { .. })
    }
    pub(super) fn change(self, s: &Snapshot, text: String) -> Result<(Target, ResourceEdit)> {
        ensure!(s.inventory.editable, "当前目录只读");
        if self.single_line() {
            ensure!(!text.contains(['\r', '\n']), "请输入单行文字");
        }
        if !matches!(self, Self::Edit) {
            ensure!(!text.trim().is_empty(), "请先输入内容");
        }
        let home = s.scope;
        let (target, edit) = match self {
            Self::Edit => (s.target, s.revision(text)?),
            Self::Entry(entry) => (
                Target::Journal(entry.period, Sheet::Note),
                entry.put(&s.inventory, home, text)?,
            ),
            Self::Markdown(id) => {
                ensure!(
                    !s.inventory.resources.iter().any(|r| r.id == id),
                    "文档编号已占用"
                );
                (
                    Target::Object(id),
                    ResourceEdit::Revise {
                        expected_revision: None,
                        home,
                        id,
                        media: "text/markdown".into(),
                        text,
                    },
                )
            }
            Self::Text | Self::Description => (
                Target::Directory,
                ResourceEdit::Create {
                    home,
                    markdown: matches!(self, Self::Description),
                    text,
                },
            ),
            Self::Child => (
                Target::Directory,
                ResourceEdit::Child {
                    home,
                    name: text.trim().into(),
                },
            ),
            Self::Extract { id, revision } => (
                s.target,
                ResourceEdit::Extract {
                    id,
                    revision,
                    title: text.trim().into(),
                },
            ),
        };
        Ok((target, edit))
    }
}

#[derive(Debug, Clone, Copy)]
enum Choose {
    Collect,
    Move(Id),
    Link(Id),
}

impl Choose {
    fn title(self) -> &'static str {
        match self {
            Self::Collect => "选一项收录到当前范围",
            Self::Move(_) => "选择新归属",
            Self::Link(_) => "选择要关联或解除关联的工作",
        }
    }

    fn choices(self, s: &Snapshot) -> Result<Vec<Id>> {
        let env = &s.inventory;
        let ids: Vec<_> = match self {
            Self::Collect => {
                let existing: HashSet<Id> = env
                    .members
                    .iter()
                    .filter(|m| m.scope == s.scope)
                    .map(|m| m.item)
                    .collect();
                env.items
                    .iter()
                    .map(|w| w.id)
                    .chain(env.resources.iter().map(|r| r.id))
                    .chain(env.scopes.iter().map(|scope| scope.id))
                    .filter(|id| *id != s.scope && !existing.contains(id))
                    .collect()
            }
            Self::Move(id) => {
                let current = home(env, id).context("请选择有归属的工作、文档或子范围")?;
                // Home must remain a tree even when the membership graph has cycles.
                let mut excluded = HashSet::from([id]);
                let mut children = std::collections::HashMap::<_, Vec<_>>::new();
                for scope in &env.scopes {
                    if let Some(parent) = scope.home {
                        children.entry(parent).or_default().push(scope.id);
                    }
                }
                let mut queue = vec![id];
                while let Some(parent) = queue.pop() {
                    for child in children.remove(&parent).unwrap_or_default() {
                        if excluded.insert(child) {
                            queue.push(child);
                        }
                    }
                }
                env.scopes
                    .iter()
                    .map(|scope| scope.id)
                    .filter(|next| *next != current && !excluded.contains(next))
                    .collect()
            }
            Self::Link(_) => env
                .items
                .iter()
                .filter(|w| w.home == s.scope && !w.inbox)
                .map(|w| w.id)
                .collect(),
        };
        ensure!(!ids.is_empty(), "当前没有可选对象");
        Ok(ids)
    }
    fn change(self, s: &Snapshot, id: Id) -> ResourceEdit {
        match self {
            Self::Collect => ResourceEdit::Collect {
                scope: s.scope,
                item: id,
            },
            Self::Move(item) => ResourceEdit::Move { id: item, home: id },
            Self::Link(doc) => toggle_link(&s.inventory, id, doc),
        }
    }
}

fn toggle_link(env: &Environment, item: Id, resource: Id) -> ResourceEdit {
    env.relations
        .iter()
        .find(|r| r.kind == RelationKind::Describes && r.source == item && r.target == resource)
        .map_or(ResourceEdit::Link { item, resource }, |r| {
            ResourceEdit::Unlink { id: r.id }
        })
}

pub(super) enum Dialog {
    Browse(links::Browser),
    Excerpt(editor::Excerpt),
    Map(links::Map),
    Pick(Picker),
    Review(Review),
}

pub(super) struct Picker {
    choice: Choose,
    query: String,
    candidates: Vec<(Id, String)>,
    rows: Vec<Id>,
    index: usize,
}

pub(super) struct Review {
    edit: ResourceEdit,
    message: String,
    viewport: ReviewViewport,
    // Only a rendered preview can be accepted. A resize can change its last row.
    rendered: Cell<bool>,
}

fn describe(env: &Environment, id: Id) -> String {
    format!("{}  {}  ·  {id}", kind(env, id), label(env, id))
}

fn summary(s: &Snapshot, edit: &ResourceEdit) -> Result<String> {
    let env = &s.inventory;
    let named = |id| describe(env, id);
    let scope = named(s.scope);
    let text = match edit {
        ResourceEdit::Collect { item, .. } => {
            let owner = home(env, *item).map_or_else(|| "根范围".into(), named);
            format!(
                "确认收录\n\n对象  {}\n原归属  {owner}\n收录到  {scope}\n\n保留原归属和原内容。收录不会增加访问权限。",
                named(*item)
            )
        }
        ResourceEdit::Remove { item, .. } => {
            ensure!(
                env.members
                    .iter()
                    .any(|m| m.scope == s.scope && m.item == *item),
                "请选择当前范围直接收录的对象"
            );
            format!(
                "确认移出集合\n\n对象  {}\n从  {scope}  移出\n\n只解除这条收录，原对象、归属、其他引用和工作历史均保留。",
                named(*item)
            )
        }
        ResourceEdit::Move { id, home: to } => {
            let source = home(env, *id).context("对象归属已变化")?;
            let mut lines = vec![
                "确认移动".into(),
                String::new(),
                format!("对象  {}", named(*id)),
                format!("原归属  {}", named(source)),
                format!("新归属  {}", named(*to)),
                String::new(),
                "将改变归属和后续编辑位置，请核对新范围的读者。".into(),
            ];
            if env.scopes.iter().any(|v| v.id == *id) {
                lines.push("子范围随本范围移动，内部对象仍保留各自归属。".into());
            }
            if env.items.iter().any(|w| w.id == *id) {
                let relations = env.relations.iter().filter(|r| r.source == *id).count();
                lines.push(format!(
                    "这项工作发出的 {relations} 条关系随工作移动，目标对象不移动。"
                ));
            }
            if env.resources.iter().any(|r| r.id == *id) {
                lines.push(
                    "范围说明的可见性取决于新归属，移动手账文档会改变原周期的可读性。".into(),
                );
            }
            lines.push("保留收录和已有关系。".into());
            lines.extend(directory::related(env, *id));
            lines.join("\n")
        }
        ResourceEdit::Link { item, resource } => {
            let warning = if *item == s.scope {
                "获准读取范围说明的成员也可能读到这篇文档。"
            } else {
                "关联整篇原文，工作读者不会自动获得原文权限。"
            };
            format!(
                "确认关联说明\n\n原文  {}\n关联到  {}\n\n{warning}",
                named(*resource),
                named(*item)
            )
        }
        ResourceEdit::Unlink { id } => {
            let link = env
                .relations
                .iter()
                .find(|r| r.id == *id && r.kind == RelationKind::Describes)
                .context("说明关联已变化")?;
            format!(
                "确认解除说明关联\n\n原文  {}\n解除对象  {}\n\n保留文档原文和其他关联。",
                named(link.target),
                named(link.source)
            )
        }
        ResourceEdit::Create {
            markdown: true,
            text,
            ..
        } => format!(
            "确认新建范围说明\n\n归属  {scope}\n获准读取范围说明的成员也可能读到这篇文档。\n\n{}",
            visible(text)
        ),
        ResourceEdit::Extract {
            id,
            revision,
            title,
        } => {
            let linked = directory::related(env, *id).join("\n");
            format!(
                "确认创建工作并关联原文\n\n标题  {}\n归属  {scope}\n原文  {}\n版本  {revision}\n{linked}\n\n标题可能被其他人看到。关联指向整篇文档，保留原文和读取权限。每次确认都会新增工作，暂不支持整笔撤销。",
                escaped(title),
                named(*id)
            )
        }
        _ => anyhow::bail!("此项不需要预览"),
    };
    Ok(text)
}

fn begin(ui: &mut Ui, purpose: Purpose, text: String) -> Action {
    ui.inspect = false;
    if let Some(s) = &ui.library.snapshot
        && let Target::Object(id) = s.target
    {
        ui.library.tabs.pin(id);
    }
    ui.library.purpose = purpose;
    ui.library.editor = Some(editor::Editor::new(text));
    Action::Draw
}

fn picker(ui: &mut Ui, choice: Choose) -> Result<Action> {
    let s = ui.library.current(&ui.desk).context("请按 r 重新读取")?;
    let rows = choice.choices(s)?;
    let env = &s.inventory;
    let names: std::collections::HashMap<_, _> = env
        .items
        .iter()
        .map(|i| (i.id, i.title.as_str()))
        .chain(env.scopes.iter().map(|v| (v.id, v.name.as_str())))
        .chain(env.labels.iter().map(|(&id, label)| (id, label.as_str())))
        .collect();
    let candidates = rows
        .iter()
        .map(|&id| {
            (
                id,
                format!("{id} {}", names.get(&id).copied().unwrap_or_default()).to_lowercase(),
            )
        })
        .collect();
    ui.library.dialog = Some(Dialog::Pick(Picker {
        choice,
        candidates,
        query: String::new(),
        rows,
        index: 0,
    }));
    Ok(Action::Draw)
}

pub(super) fn preview(ui: &mut Ui, edit: ResourceEdit) -> Result<Action> {
    let s = ui
        .library
        .current(&ui.desk)
        .context("工作区已变化，请重新核对")?;
    ensure!(s.inventory.editable, "当前目录只读");
    let message = summary(s, &edit)?;
    ui.library.dialog = Some(Dialog::Review(Review {
        edit,
        message,
        viewport: Default::default(),
        rendered: Cell::new(false),
    }));
    Ok(Action::Draw)
}

pub(super) fn key(ui: &mut Ui, key: KeyCode) -> Option<Result<Action>> {
    let KeyCode::Char(ch) = key else {
        return None;
    };
    if ch == 'u'
        && let Some(s) = ui.library.current(&ui.desk)
        && let Target::Journal(period, _) = s.target
    {
        ui.library.dialog = Some(Dialog::Browse(journal::overview(s, period, &ui.desk)));
        return Some(Ok(Action::Draw));
    }
    if matches!(ch, '#' | 'w' | 'y')
        && let Some(s) = ui.library.current(&ui.desk)
        && s.id().is_some()
    {
        let dialog = if ch == 'y' {
            let view = ui
                .library
                .tabs
                .viewport(s.target)
                .unwrap_or(&ui.library.viewport);
            editor::Excerpt::new(s, view.first_visible_line()).map(Dialog::Excerpt)
        } else {
            links::Browser::contents(s, ch == '#').map(Dialog::Browse)
        };
        return Some(dialog.map(|dialog| {
            ui.library.dialog = Some(dialog);
            Action::Draw
        }));
    }
    if matches!(ch, 'g' | 'K')
        && let Some(s) = ui.library.current(&ui.desk)
        && s.id().is_some()
    {
        let dialog = if ch == 'K' {
            links::Browser::checklist(s).map(Dialog::Browse)
        } else {
            links::Map::new(s, &ui.library.references, None, None).map(Dialog::Map)
        };
        return Some(dialog.map(|dialog| {
            ui.library.dialog = Some(dialog);
            Action::Draw
        }));
    }
    if !matches!(ch, 'e' | 'i' | 'x' | 'v' | 'V')
        && !(ui.page == Page::Library && matches!(ch, 'n' | 'a' | 'm' | 't' | '+' | '-' | 'M'))
    {
        return None;
    }
    Some(command(ui, ch))
}

fn command(ui: &mut Ui, ch: char) -> Result<Action> {
    let s = ui
        .library
        .current(&ui.desk)
        .context("请按 r 读取当前目录")?;
    let env = &s.inventory;
    ensure!(env.editable, "当前目录只读");
    let selected = || {
        s.id()
            .or(ui.library.directory.selected)
            .context("请先选择对象")
    };
    if let Target::Journal(period, sheet) = s.target
        && (ch == 'i'
            || ch == 'e'
                && sheet == Sheet::Note
                && period.scale == Scale::Day
                && !env.resources.iter().any(|r| {
                    Some(r.id) == s.id() && r.home == s.scope && r.media == "text/markdown"
                }))
    {
        ensure!(period.scale == Scale::Day, "请先切换到日手账");
        let entry = Entry::new(s.scope, period, env).context("不能创建日记录")?;
        return Ok(begin(ui, Purpose::Entry(entry), String::new()));
    }
    match ch {
        'e' | 'i' => {
            ensure!(s.editable(), "请先打开当前范围内可编辑的文档");
            Ok(begin(ui, Purpose::Edit, s.body.clone()))
        }
        'n' => Ok(begin(ui, Purpose::Child, String::new())),
        'a' => Ok(begin(ui, Purpose::Markdown(new_id()), String::new())),
        'm' => Ok(begin(ui, Purpose::Description, String::new())),
        't' => Ok(begin(ui, Purpose::Text, String::new())),
        '+' => picker(ui, Choose::Collect),
        '-' => preview(
            ui,
            ResourceEdit::Remove {
                scope: s.scope,
                item: selected()?,
            },
        ),
        'M' => picker(ui, Choose::Move(selected()?)),
        'x' | 'v' | 'V' => {
            let id = selected()?;
            let doc = env
                .resources
                .iter()
                .find(|r| r.id == id && r.home == s.scope && r.media == "text/markdown")
                .context("请选择当前归属范围中已保存的 Markdown 文档")?;
            match ch {
                'x' => Ok(begin(
                    ui,
                    Purpose::Extract {
                        id,
                        revision: doc.revision,
                    },
                    String::new(),
                )),
                'v' => preview(ui, toggle_link(env, s.scope, id)),
                _ => picker(ui, Choose::Link(id)),
            }
        }
        _ => unreachable!(),
    }
}

pub(super) fn input(ui: &mut Ui, event: Event) -> Action {
    let result = dialog_input(ui, event);
    result.unwrap_or_else(|e| {
        ui.error = Some(e.to_string());
        Action::Draw
    })
}

fn dialog_input(ui: &mut Ui, event: Event) -> Result<Action> {
    use KeyCode::*;
    if matches!(event, Event::Key(KeyEvent { code: Esc, .. })) {
        ui.library.dialog = None;
        if !ui.library.editing() && ui.library.current(&ui.desk).is_none() {
            ui.library.snapshot = None;
        }
        return Ok(Action::Draw);
    }
    let s = ui
        .library
        .snapshot
        .as_ref()
        .filter(|s| s.current(&ui.desk))
        .context("工作区已变化，请按 Esc 退出并重新核对")?;
    match ui.library.dialog.as_mut().unwrap() {
        Dialog::Map(map) => {
            let Event::Key(key) = event else {
                return Ok(Action::Draw);
            };
            if key.kind == KeyEventKind::Press {
                if key.modifiers.contains(KeyModifiers::ALT) && matches!(key.code, Left | Right)
                    || key.modifiers.contains(KeyModifiers::CONTROL)
                        && matches!(key.code, Char('o' | 'i'))
                    || matches!(key.code, Char('{' | '}'))
                {
                    return Ok(history(ui, matches!(key.code, Right | Char('i' | '}')))
                        .unwrap_or(Action::Draw));
                }
                let id = map.place.selected;
                if matches!(key.code, Enter | Char('g')) {
                    let place = map.place;
                    ui.library.dialog = None;
                    ui.library.directory.selected = Some(id);
                    return Ok(submit(
                        ui,
                        Target::Object(id),
                        None,
                        None,
                        After::Follow(place),
                    ));
                }
                if key.code == Char('r') {
                    ui.library.dialog =
                        Some(Dialog::Browse(ui.library.references.references(s, id)?));
                    return Ok(Action::Draw);
                }
            }
            map.key(key, s, &ui.library.references);
        }
        Dialog::Excerpt(picker) => {
            if matches!(
                event,
                Event::Key(KeyEvent {
                    code: Char('y'),
                    modifiers: KeyModifiers::CONTROL,
                    kind: KeyEventKind::Press,
                    ..
                })
            ) {
                crate::tui::clipboard::copy_text(picker.selected())?;
                ui.feedback = Some("已请求终端复制，请核对剪贴板".into());
                return Ok(Action::Draw);
            }
            if let Some((purpose, text)) = picker.key(event)? {
                ui.library.dialog = None;
                return Ok(begin(ui, purpose, text));
            }
        }
        Dialog::Browse(browser) => {
            let Some(choice) = browser.key(event) else {
                return Ok(Action::Draw);
            };
            match choice {
                links::Choice::Section(line) => {
                    ui.library
                        .tabs
                        .viewport(s.target)
                        .unwrap_or(&ui.library.viewport)
                        .jump_to_line(line);
                    ui.inspect = false;
                    ui.library.dialog = None;
                    return Ok(Action::Draw);
                }
                links::Choice::Period(period, sheet, id) => {
                    ui.library.dialog = None;
                    return Ok(request(ui, Target::Journal(period, sheet), Some(id), None));
                }
                links::Choice::Work(id) if ui.desk.view.rows.iter().any(|r| r.item.id == id) => {
                    ui.library.dialog = None;
                    ui.open(Page::Items);
                    ui.reveal_item(Some(id));
                    ui.rebuild(Some(id));
                    ui.inspect = true;
                    return Ok(Action::Draw);
                }
                links::Choice::Open(id) | links::Choice::Work(id) => {
                    ui.library.dialog = None;
                    if ui.page != Page::Library {
                        ui.open(Page::Library);
                    }
                    return Ok(locate(ui, id));
                }
                links::Choice::Create(name) => {
                    ui.library.dialog = None;
                    return Ok(begin(
                        ui,
                        Purpose::Markdown(new_id()),
                        format!("# {name}\n\n"),
                    ));
                }
                links::Choice::Toggle(offset) => {
                    let mut next = s.body.clone();
                    let replacement = if next.as_bytes().get(offset) == Some(&b' ') {
                        "x"
                    } else {
                        " "
                    };
                    next.replace_range(offset..offset + 1, replacement);
                    ui.library.dialog = None;
                    return Ok(begin(ui, Purpose::Edit, next));
                }
                links::Choice::Missing => anyhow::bail!("未匹配当前范围内的文档"),
            }
        }
        Dialog::Pick(picker) => {
            let code = match event {
                Event::Paste(text) => {
                    picker.query.push_str(&escaped(&text));
                    Char('\0')
                }
                Event::Key(key)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    key.code
                }
                _ => return Ok(Action::Draw),
            };
            match code {
                Enter => {
                    let id = *picker.rows.get(picker.index).context("请先选择目标")?;
                    let change = picker.choice.change(s, id);
                    return preview(ui, change);
                }
                Backspace => {
                    picker.query.pop();
                }
                Char('\0') => {}
                Char(c) => picker.query.push(c),
                _ => {
                    move_cursor(&mut picker.index, picker.rows.len(), code);
                    return Ok(Action::Draw);
                }
            }
            let filter = picker.query.to_lowercase();
            picker.rows = picker
                .candidates
                .iter()
                .filter_map(|(id, label)| label.contains(&filter).then_some(*id))
                .collect();
            picker.index = 0;
        }
        Dialog::Review(review) => {
            let Event::Key(key) = event else {
                return Ok(Action::Draw);
            };
            match key.code {
                Char('y') if key.kind == KeyEventKind::Press && key.modifiers.is_empty() => {
                    ensure!(review.rendered.get(), "请先滚动至末尾核对本次变更");
                    ensure!(
                        ui.offline.is_none()
                            && matches!(ui.desk.write_status(), WriteStatus::Ready),
                        "请先重连并核对上次操作"
                    );
                    let target = match review.edit {
                        ResourceEdit::Move { .. }
                        | ResourceEdit::Create { .. }
                        | ResourceEdit::Remove { .. }
                        | ResourceEdit::Collect { .. } => Target::Directory,
                        _ => s.target,
                    };
                    let edit = review.edit.clone();
                    review.rendered.set(false);
                    return Ok(send(ui, target, Some(edit)));
                }
                code => {
                    review.rendered.set(false);
                    review.viewport.scroll(code);
                }
            }
        }
    }
    Ok(Action::Draw)
}

impl Dialog {
    pub(super) fn hint(&self) -> &'static str {
        match self {
            Self::Map(_) => {
                "↑↓ 选择 · i 图/列表 · c 设中心 · PgUp/PgDn 换组 · r 链接 · Enter/g 打开 · Esc 返回"
            }
            Self::Excerpt(_) => {
                "方向键定位 · 空格 标记起点 · Ctrl+Y 复制选段或当前行 · 可编辑 Markdown 按 Enter 提取 · Esc 取消"
            }
            Self::Browse(_) => "↑↓ 选择 · Enter 打开或编辑 · Esc 返回",
            Self::Pick(_) => "↑↓ 选择 · Enter 预览 · 输入筛选 · Esc 取消",
            Self::Review(review) if review.rendered.get() => "y 确认 · Esc 取消",
            Self::Review(_) => "↓ / PgDn 查看余下变更 · Esc 取消",
        }
    }

    pub(super) fn draw(
        &self,
        frame: &mut Frame<'_>,
        area: Rect,
        s: &Snapshot,
        index: &links::Index,
        theme: Theme,
    ) {
        match self {
            Self::Map(map) => map.draw(frame, area, s, index, theme),
            Self::Excerpt(picker) => picker.draw(frame, area, theme),
            Self::Browse(browser) => browser.draw(frame, area, theme),
            Self::Pick(picker) => {
                let [header, body] = Layout::vertical([Length(1), Min(1)]).areas(area);
                let title = format!(
                    " {}  ·  {} 项  /{}",
                    picker.choice.title(),
                    picker.rows.len(),
                    picker.query
                );
                frame.render_widget(Span::styled(title, theme.accent()), header);
                let start = (picker.index + 1).saturating_sub(body.height as usize);
                for (rect, (i, id)) in body.rows().zip(picker.rows.iter().enumerate().skip(start)) {
                    let env = &s.inventory;
                    let parent = home(env, *id)
                        .map_or_else(String::new, |home| format!("  ·  {}", label(env, home)));
                    let marker = if matches!(picker.choice,Choose::Link(doc) if matches!(toggle_link(env,*id,doc),ResourceEdit::Unlink{..}))
                    {
                        "已关联  "
                    } else {
                        ""
                    };
                    let name = format!(
                        " {}  {}  {marker}{}{parent}",
                        code(*id),
                        kind(env, *id),
                        label(env, *id)
                    );
                    frame.render_widget(
                        Paragraph::new(name).style(if i == picker.index {
                            theme.selected()
                        } else {
                            theme.secondary()
                        }),
                        rect,
                    );
                }
            }
            Self::Review(review) => {
                review
                    .viewport
                    .draw(frame, area, "", &review.message, theme);
                review.rendered.set(review.viewport.at_end());
            }
        }
    }
}
