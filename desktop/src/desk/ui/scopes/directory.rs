use super::*;

enum Mutation {
    Apply(Vec<Action>),
    Rename(Id, String),
    Unlink(Id),
    Extract(Id, Id, String),
}
fn revision_label(media: &str) -> &str {
    if media == "text/markdown" {
        "Markdown 文档"
    } else {
        "文本资源"
    }
}
fn short(id: Id) -> String {
    id.to_string()[..8].into()
}
pub(super) fn label(env: &Environment, id: Id) -> String {
    if let Some(s) = env.scopes.iter().find(|s| s.id == id) {
        return s.name.clone();
    }
    if let Some(i) = env.items.iter().find(|i| i.id == id) {
        return i.title.clone();
    }
    if let Some(r) = env.resources.iter().find(|r| r.id == id) {
        if let Some(title) = env.labels.get(&id) {
            return title.clone();
        }
        return format!("{}  ·  {}", revision_label(&r.media), short(id));
    }
    format!("对象  {}", short(id))
}
impl Workbench {
    pub(super) fn room_add(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.room.is_journal() {
            self.navigate(Page::Board, w, cx);
        }
        self.new_work(w, cx);
    }
    pub(super) fn edit_object(&mut self, op: Operation, w: &mut Window, cx: &mut Context<Self>) {
        let Some(env) = &self.room.inventory else {
            return;
        };
        if !env.editable
            || self.form.is_some()
            || self.sending
            || self.offline.is_some()
            || self.room.editing()
        {
            return;
        }
        let (value, rows) = match op {
            Operation::Rename => (label(env, self.shown.scope), 1),
            Operation::Child => (String::new(), 1),
            Operation::Write(period, page) => {
                let Some(text) = self.sheet_text(period, page) else {
                    return;
                };
                (text.to_owned(), 3)
            }
            Operation::Extract(id, revision) => {
                let Some(text) = self.source_text(id, revision) else {
                    return;
                };
                (journal::work_title(text), 1)
            }
            Operation::Revise(id) => {
                let Some((open, rev, text)) = &self.room.opened else {
                    return;
                };
                if *open != id
                    || !env
                        .resources
                        .iter()
                        .any(|r| r.id == id && r.revision == *rev && r.home == self.shown.scope)
                {
                    return;
                }
                (text.clone(), 14)
            }
            _ => (String::new(), 14),
        };
        let field = cx.new(|cx| TextareaState::new(w, cx).rows(rows));
        field.update(cx, |s, cx| {
            s.set_value(value.clone(), w, cx);
            s.focus(w, cx);
            if !value.is_empty() {
                if matches!(op, Operation::Extract(..) | Operation::Rename) {
                    s.select_all(w, cx);
                } else {
                    s.set_cursor_position(end_of_input(&value), w, cx);
                }
            }
        });
        // A second Escape confirms only the draft the user just reviewed.
        cx.subscribe(&field, |app, field, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(edit) = &mut app.room.editor
                && edit.field == field
                && edit.discard
            {
                edit.discard = false;
                app.error = None;
                cx.notify();
            }
        })
        .detach();
        self.room.editor = Some(Editor {
            base: env.cursor.clone(),
            scope: self.shown.scope,
            op,
            field,
            initial: value,
            discard: false,
        });
        self.error = None;
        cx.notify();
    }
    pub(in crate::desk::ui) fn save_room(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &mut self.room.editor else {
            return;
        };
        if std::mem::take(&mut form.discard) {
            self.error = None;
            cx.notify();
        }
        let Some(env) = &self.room.inventory else {
            return;
        };
        let text = form.field.read(cx).value().to_string();
        if matches!(form.op, Operation::Write(..) | Operation::Revise(_))
            && !form.dirty(cx)
            && !text.is_empty()
        {
            self.dismiss_room(w, cx);
            return;
        }
        let home = form.scope;
        let base = form.base.clone();
        if text.trim().is_empty()
            && !(matches!(form.op, Operation::Write(..)) && !form.initial.is_empty())
        {
            self.error = Some("请填写内容。".into());
            cx.notify();
            return;
        }
        if self.shown.scope != home {
            self.error = Some("范围已切换，请保留草稿并核对原范围。".into());
            cx.notify();
            return;
        }
        let change = match form.op {
            Operation::Write(period, page) => match period.put(env, home, page, text) {
                Ok(action) => Mutation::Apply(vec![action]),
                Err(error) => {
                    self.error = Some(error.to_string());
                    cx.notify();
                    return;
                }
            },
            Operation::Extract(id, revision) => {
                if text.trim().contains(['\r', '\n']) {
                    self.error = Some("请用一行写下要做的事。原文会保留。".into());
                    cx.notify();
                    return;
                }
                Mutation::Extract(id, revision, text)
            }
            Operation::Child | Operation::Rename => {
                let name = text.trim().to_string();
                if name.contains(['\r', '\n']) {
                    self.error = Some("范围名称只能有一行。".into());
                    cx.notify();
                    return;
                }
                if matches!(form.op, Operation::Child) {
                    Mutation::Apply(vec![Action::Scope {
                        id: new_id(),
                        home,
                        name,
                        project: None,
                    }])
                } else {
                    Mutation::Rename(home, name)
                }
            }
            Operation::Markdown | Operation::Text => {
                let id = new_id();
                let md = matches!(form.op, Operation::Markdown);
                let mut actions = vec![Action::Put {
                    id,
                    home,
                    media: if md { "text/markdown" } else { "text/plain" }.into(),
                    text,
                }];
                if md {
                    actions.push(Action::Link {
                        id: new_id(),
                        item: home,
                        resource: id,
                    });
                }
                Mutation::Apply(actions)
            }
            Operation::Revise(id) => {
                let Some(r) = env.resources.iter().find(|r| r.id == id && r.home == home) else {
                    self.error = Some("文档已移出当前范围。请保留草稿，核对文档归属。".into());
                    cx.notify();
                    return;
                };
                Mutation::Apply(vec![Action::Put {
                    id,
                    home,
                    media: r.media.clone(),
                    text,
                }])
            }
        };
        self.mutate_room(base, change, w, cx);
    }
    fn mutate_room(
        &mut self,
        base: Cursor,
        change: Mutation,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sending || self.offline.is_some() {
            return;
        }
        if self.shown.view.cursor != base || self.shown.confirm {
            self.error =
                Some("工作区已变化或有待确认的计划。请保留草稿，重新核对后再保存。".into());
            cx.notify();
            return;
        }
        self.error = None;
        self.notice = None;
        self.sending = true;
        let mut desk = self.shown.clone();
        let extracted = matches!(change, Mutation::Extract(..));
        cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    match change {
                        Mutation::Apply(actions) => desk.manage_at(base, actions),
                        Mutation::Rename(id, name) => desk.rename_scope(base, id, name),
                        Mutation::Unlink(id) => desk.unlink(base, id),
                        Mutation::Extract(id, revision, title) => {
                            desk.work_from_note(base, id, revision, title).map(|_| ())
                        }
                    }
                })
                .await;
            let _ = this.update_in(cx, |a, w, cx| {
                a.sending = false;
                match result {
                    Ok(()) => {
                        if extracted {
                            a.notice = Some("已创建工作并关联原文，可以打开工作安排时间。".into());
                        }
                        a.room.editor = None;
                        a.room.picker = None;
                        if a.page == Page::Scopes {
                            w.focus(&a.focus, cx);
                        }
                        a.request(None, w, cx);
                    }
                    Err(e) => a.error = Some(format!("{e:#}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(in crate::desk::ui) fn read_object(
        &mut self,
        id: Id,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sending || self.room.editing() || self.form.is_some() {
            return;
        }
        let Some(env) = self.room.visible_env(&self.shown) else {
            return;
        };
        if env.scopes.iter().any(|s| s.id == id) {
            self.choose_scope(id, Page::Scopes, w, cx);
            return;
        }
        if !env.resources.iter().any(|r| r.id == id) {
            self.open_item(id, false, w, cx);
            return;
        }
        self.remember();
        self.room.select(Tab::Directory);
        self.room.document = Some(id);
        self.error = None;
        if self.page != Page::Scopes {
            self.navigate(Page::Scopes, w, cx);
        }
        cx.notify();
    }

    pub(super) fn load_document(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.room.document else {
            return;
        };
        let Some(env) = self.room.visible_env(&self.shown) else {
            return;
        };
        let Some(r) = env.resources.iter().find(|r| r.id == id) else {
            self.room.home();
            self.error = Some("原文档已不在当前范围，请重新选择。".into());
            return;
        };
        let rev = r.revision;
        if self
            .room
            .opened
            .as_ref()
            .is_some_and(|(item, version, _)| (*item, *version) == (id, rev))
            || self.room.loading == Some((id, rev))
        {
            return;
        }
        self.room.opened = None;
        self.room.loading = Some((id, rev));
        let desk = self.shown.clone();
        let ticket = self.room.load;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { desk.read_resource(id, rev) })
                .await;
            let _ = this.update(cx, |a, cx| {
                if a.room.load != ticket || a.room.loading != Some((id, rev)) {
                    return;
                }
                a.room.loading = None;
                match result {
                    Ok(text) => a.room.opened = Some((id, rev, text)),
                    Err(e) => {
                        a.room.home();
                        a.error = Some(format!("{e:#}"));
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }
    pub(super) fn edit_actions(&self, edit: &Editor, cx: &mut Context<Self>) -> Div {
        row()
            .flex_wrap()
            .flex_none()
            .child(
                control("cancel-room")
                    .child(if edit.discard {
                        "放弃修改"
                    } else {
                        "取消"
                    })
                    .tooltip(|w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("取消编辑    Esc").build(w, cx)
                    })
                    .on_click(cx.listener(|a, _, w, cx| {
                        a.dismiss_room(w, cx);
                    })),
            )
            .child(
                primary(
                    control("save-room").child(if matches!(edit.op, Operation::Extract(..)) {
                        "创建并关联原文"
                    } else {
                        "保存"
                    }),
                )
                .tooltip(|w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("保存    Ctrl ↵").build(w, cx)
                })
                .on_click(cx.listener(|a, _, w, cx| a.save_room(w, cx))),
            )
    }
    pub(super) fn editor(
        &self,
        edit: &Editor,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let heading = match edit.op {
            Operation::Markdown => "新建范围说明",
            Operation::Write(_, page) => page.label(),
            Operation::Extract(..) => "从原文创建工作",
            Operation::Text => "新建文本资源",
            Operation::Child => "新建子范围",
            Operation::Rename => "重命名范围",
            Operation::Revise(_) => "编辑文档",
        };
        let short = matches!(
            edit.op,
            Operation::Child | Operation::Rename | Operation::Extract(..)
        );
        let subtitle = match edit.op {
            Operation::Write(period, page) => format!("{} · {}", period.title(), page.label()),
            Operation::Revise(id) => self
                .room
                .inventory
                .as_ref()
                .map_or_else(|| heading.to_owned(), |env| label(env, id)),
            _ => heading.to_owned(),
        };
        let stale = edit.base != self.shown.view.cursor;
        let mut pane = column()
            .flex_1()
            .px(px(page_inset(width)))
            .pt(px(if height < 480. { 16. } else { 36. }))
            .gap_3()
            .child(title(subtitle).text_size(px(23.)).flex_none())
            .child(
                Textarea::new(&edit.field)
                    .disabled(self.sending)
                    .aria_label(heading)
                    .h(px(if short {
                        56.
                    } else {
                        (height - 310.).clamp(92., 450.)
                    })),
            )
            .child(self.edit_actions(edit, cx));
        if matches!(edit.op, Operation::Markdown) {
            pane = pane.child(caption("保存后，获准读取范围说明的会话也能看到这篇文档。"));
        }
        if matches!(edit.op, Operation::Extract(..)) {
            pane = pane.child(caption(
                "可直接修改标题。工作会保留对整篇原文的引用，不会改动原文或自动排期。",
            ));
        }
        if stale {
            pane = pane.child(
                caption("工作区已更新。请复制草稿，重新打开核对后再提交。")
                    .text_color(rgb(colors().amber)),
            );
        }
        column().flex_1().child(
            column()
                .flex_1()
                .id("edit-object-scroll")
                .overflow_y_scroll()
                .child(pane.pb(px(52.)).flex_none()),
        )
    }
    fn action(
        &self,
        id: impl Into<ElementId>,
        name: &'static str,
        action: Action,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let base = self.shown.view.cursor.clone();
        control(id)
            .child(name)
            .on_click(cx.listener(move |a, _, w, cx| {
                a.mutate_room(base.clone(), Mutation::Apply(vec![action.clone()]), w, cx)
            }))
    }
    fn object_row(
        &self,
        env: &Environment,
        home: Id,
        id: Id,
        kind: &str,
        local: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let collected = env.members.iter().any(|m| m.item == id && m.scope == home);
        let item = env.items.iter().find(|i| i.id == id);
        let scope = env.scopes.iter().any(|s| s.id == id);
        let mut line = row()
            .flex_none()
            .flex_wrap()
            .min_h(px(49.))
            .border_b_1()
            .border_color(rgb(colors().rule))
            .child(
                row()
                    .id(format!("obj-{id}"))
                    .flex_1()
                    .min_w(px(118.))
                    .h(px(42.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(colors().hover)))
                    .child(icon(
                        if scope {
                            Icon::Folder
                        } else if item.is_some() {
                            Icon::List
                        } else {
                            Icon::Book
                        },
                        if local { colors().muted } else { colors().blue },
                    ))
                    .child(div().flex_1().truncate().child(label(env, id)))
                    .on_click(cx.listener(move |a, _, w, cx| a.read_object(id, w, cx))),
            );
        if !local {
            line = line.child(caption(kind))
        }

        if let Some(item) = item {
            line = line.child(caption(if item.inbox {
                "收件箱".into()
            } else if item.status.is_active() {
                item.block
                    .map_or_else(|| "未排期".into(), |b| agenda::time_label(&self.shown, b))
            } else {
                "已完成".into()
            }));
        }
        if env.editable {
            if collected {
                line = line.child(self.action(
                    format!("remove-{id}"),
                    "移出集合",
                    Action::Remove {
                        scope: home,
                        item: id,
                    },
                    cx,
                ))
            } else if local {
                line = line.child(self.action(
                    format!("collect-{id}"),
                    "收录",
                    Action::Collect {
                        scope: home,
                        item: id,
                    },
                    cx,
                ))
            }
            if local {
                line = line.child(control(format!("move-{id}")).child("移动…").on_click(
                    cx.listener(move |a, _, _, cx| {
                        a.room.picker = Some(Some(id));
                        cx.notify()
                    }),
                ))
            }
        }
        line
    }
    fn picker(
        &self,
        env: &Environment,
        scope: Id,
        target: Option<Id>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut list = column()
            .flex_1()
            .id("picker")
            .overflow_y_scroll()
            .gap_1()
            .child(
                row()
                    .flex_none()
                    .child(
                        title(if let Some(id) = target {
                            format!("将「{}」移入…", label(env, id))
                        } else {
                            "收录已有对象".into()
                        })
                        .flex_1(),
                    )
                    .child(control("close-picker").child("取消").on_click(cx.listener(
                        |a, _, _, cx| {
                            a.room.picker = None;
                            cx.notify()
                        },
                    ))),
            );
        for (id, home, kind) in env
            .scopes
            .iter()
            .map(|s| (s.id, s.home, "范围"))
            .chain(env.items.iter().map(|i| (i.id, Some(i.home), "工作")))
            .chain(
                env.resources
                    .iter()
                    .map(|r| (r.id, Some(r.home), revision_label(&r.media))),
            )
        {
            let (name, op) = if let Some(item) = target {
                if kind != "范围" || id == item || id == scope {
                    continue;
                }
                ("移入", Action::Move { id: item, home: id })
            } else {
                if env.members.iter().any(|m| m.item == id && m.scope == scope) {
                    continue;
                }
                ("收录", Action::Collect { scope, item: id })
            };
            let path = home.map_or_else(|| "根".into(), |h| agenda::scope_name(&self.shown, h));
            list = list.child(
                row()
                    .h(px(42.))
                    .flex_none()
                    .border_b_1()
                    .border_color(rgb(colors().rule))
                    .child(caption(format!("{kind} · {path}")).truncate().w(px(137.)))
                    .child(div().flex_1().truncate().child(label(env, id)))
                    .child(
                        self.action(format!("pick-{id}"), name, op, cx)
                            .text_color(rgb(colors().blue)),
                    ),
            );
        }
        list
    }
    pub(super) fn contents(
        &self,
        scope: &Scope,
        env: &Environment,
        width: f32,
        stacked: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let home = scope.id;
        let mut pane = column()
            .flex_1()
            .gap_2()
            .px(px(page_inset(width)))
            .pt(px(if stacked { 20. } else { 36. }))
            .pb(px(45.));
        if let Some(target) = self.room.picker {
            return pane.child(self.picker(env, home, target, cx));
        }
        if self.room.loading.is_some() {
            return pane.child(caption("正在打开文档…"));
        }
        if let Some((id, rev, text)) = &self.room.opened
            && let Some(r) = env
                .resources
                .iter()
                .find(|r| r.id == *id && r.revision == *rev)
        {
            let id = *id;
            let mut actions = row()
                .flex_wrap()
                .flex_none()
                .child(
                    control("go-back")
                        .child(icon(Icon::Left, colors().muted))
                        .child("目录")
                        .on_click(cx.listener(|a, _, w, cx| {
                            a.dismiss_room(w, cx);
                        })),
                )
                .child(caption(revision_label(&r.media)))
                .child(div().flex_1());
            if env.editable {
                if r.home == home {
                    actions = actions.child(outline("revise").child("编辑").on_click(
                        cx.listener(move |a, _, w, cx| a.edit_object(Operation::Revise(id), w, cx)),
                    ));
                } else {
                    let origin = r.home;
                    actions =
                        actions
                            .child(caption(format!(
                                "只读引用 · {}",
                                scope_caption(&self.shown, origin)
                            )))
                            .child(outline("open-home").child("到原范围编辑").on_click(
                                cx.listener(move |a, _, w, cx| {
                                    a.choose_scope(origin, Page::Scopes, w, cx)
                                }),
                            ));
                }
                if r.media == "text/markdown" && r.home == home {
                    let revision = r.revision;
                    actions = actions.child(control("extract").child("转为工作…").on_click(
                        cx.listener(move |a, _, w, cx| {
                            a.edit_object(Operation::Extract(id, revision), w, cx)
                        }),
                    ));
                }
                if let Some(link) = env.relations.iter().find(|l| {
                    l.kind == RelationKind::Describes && l.source == home && l.target == id
                }) {
                    let link = link.id;
                    let base = env.cursor.clone();
                    actions = actions.child(control("unlink").child("解除说明关联").on_click(
                        cx.listener(move |a, _, w, cx| {
                            a.mutate_room(base.clone(), Mutation::Unlink(link), w, cx)
                        }),
                    ));
                } else {
                    actions = actions.child(self.action(
                        "describe",
                        "关联为说明",
                        Action::Link {
                            id: new_id(),
                            item: home,
                            resource: id,
                        },
                        cx,
                    ));
                }
            }
            let mut body = column()
                .id(format!("reading-{id}"))
                .overflow_y_scroll()
                .flex_1()
                .gap_2()
                .py_3();
            body = body.child(markdown(text, r.media == "text/markdown"));
            body = body.child(self.related_work(env, id, cx));
            return pane.child(actions).child(body);
        }
        let mut head = row()
            .flex_wrap()
            .flex_none()
            .child(title("文档与资源").text_size(px(25.)).flex_1())
            .child(
                control("open-chat")
                    .child(icon(Icon::Chat, colors().muted))
                    .child("进入会话  ↵")
                    .on_click(
                        cx.listener(move |a, _, w, cx| a.choose_scope(home, Page::Chat, w, cx)),
                    ),
            );
        if env.editable {
            head = head.child(
                control("rename")
                    .child("重命名范围")
                    .on_click(cx.listener(|a, _, w, cx| a.edit_object(Operation::Rename, w, cx))),
            );
        }
        pane = pane.child(head);
        let mut tools = row().flex_wrap().flex_none();
        if self.shown.can_write_work() {
            tools = tools.child(
                outline("add-work")
                    .child(icon(Icon::Plus, colors().blue))
                    .child("工作")
                    .on_click(cx.listener(|a, _, w, cx| a.room_add(w, cx))),
            )
        }
        if env.editable {
            for (name, op) in [
                ("子范围", Operation::Child),
                ("范围说明", Operation::Markdown),
                ("文本资源", Operation::Text),
            ] {
                tools = tools.child(
                    control(name)
                        .child(icon(Icon::Plus, colors().blue))
                        .child(name)
                        .on_click(cx.listener(move |a, _, w, cx| a.edit_object(op, w, cx))),
                );
            }
            tools = tools.child(
                control("collect")
                    .child(icon(Icon::Graph, colors().muted))
                    .child("跨范围收录…")
                    .on_click(cx.listener(|a, _, _, cx| {
                        a.room.picker = Some(None);
                        cx.notify()
                    })),
            );
        }
        pane = pane.child(tools);
        let mut list = column()
            .id(format!("dir-{home}"))
            .flex_1()
            .overflow_y_scroll();
        let mut groups: [Vec<(Id, &str)>; 5] = Default::default();
        for s in &env.scopes {
            if s.home == Some(home) {
                groups[0].push((s.id, "范围"))
            }
        }
        for r in &env.resources {
            if r.home == home {
                groups[if r.media == "text/markdown" { 1 } else { 2 }].push((r.id, &r.media))
            }
        }
        for i in &env.items {
            if i.home == home {
                groups[4].push((i.id, "工作"))
            }
        }
        let local = groups
            .iter()
            .flatten()
            .map(|p| p.0)
            .collect::<BTreeSet<_>>();
        for m in env
            .members
            .iter()
            .filter(|m| m.scope == home && !local.contains(&m.item))
        {
            groups[3].push((m.item, "收录"))
        }
        for l in env
            .relations
            .iter()
            .filter(|r| r.source == home && r.kind == RelationKind::Describes)
        {
            if !local.contains(&l.target) && !groups[3].iter().any(|p| p.0 == l.target) {
                groups[3].push((l.target, "说明"))
            }
        }
        if groups.iter().all(Vec::is_empty) {
            list = list.child(caption("这里还没有内容。可以新建工作、子范围或文档。").py_4());
        }
        for (idx, (name, items)) in ["子范围", "Markdown 文档", "资源", "跨范围引用", "工作项"]
            .into_iter()
            .zip(groups)
            .enumerate()
        {
            if items.is_empty() {
                continue;
            }
            list = list.child(
                row()
                    .h(px(44.))
                    .flex_none()
                    .child(caption(name).font_weight(FontWeight::SEMIBOLD))
                    .child(caption(items.len().to_string())),
            );
            for (id, kind) in items {
                list = list.child(self.object_row(env, home, id, kind, idx != 3, cx));
            }
        }
        pane.child(list)
    }
}

pub(super) fn markdown(text: &str, formatted: bool) -> Div {
    let mut body = column()
        .flex_none()
        .text_size(px(16.))
        .line_height(px(27.))
        .text_color(rgb(colors().subtle));
    for l in text.lines() {
        let line = if formatted
            && let Some((prefix, heading)) = l.split_once(' ')
            && matches!(prefix, "#" | "##" | "###")
        {
            div()
                .pt_2()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(22. - 2. * prefix.len() as f32))
                .text_color(rgb(colors().text))
                .child(heading.to_owned())
        } else if l.trim().is_empty() {
            div().h(px(10.))
        } else {
            div().child(l.to_owned())
        };
        body = body.child(line.flex_none());
    }
    body
}
