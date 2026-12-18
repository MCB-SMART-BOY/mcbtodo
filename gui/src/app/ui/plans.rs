use super::super::planning::Panel;
use super::*;
use gpui_kit::component::input::Input;
use mcbtodo_domain::{
    Edit,
    planning::{PlanRow, PlanStatus},
};

fn action_label(edit: &Edit) -> &'static str {
    match edit {
        Edit::Schedule {
            replace: Some(_), ..
        } => "移动",
        Edit::Schedule { .. } => "新增时段",
        Edit::Unschedule { .. } => "取消时段",
        Edit::Rename { .. } => "改标题",
        Edit::Due { .. } => "改截止",
        Edit::Dependency { add: true, .. } => "添加前置",
        Edit::Dependency { add: false, .. } => "解除前置",
        _ => "变更",
    }
}

fn changes(r: &PlanRow, undo: bool) -> (&str, &str) {
    if undo && r.selected {
        (&r.after, &r.before)
    } else {
        (&r.before, &r.after)
    }
}

impl WorkspaceApp {
    fn plan_entry(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some((panel, plan, r)) = self.board.panel.as_ref().and_then(|panel| {
            let plan = panel.plan.as_ref()?;
            Some((panel, plan, plan.rows.get(i)?))
        }) else {
            return div().into_any_element();
        };
        let p = self.palette;
        let (before, after) = changes(r, plan.status == PlanStatus::Applied);
        let check = if r.selected {
            p.success.gpui()
        } else {
            p.muted.gpui()
        };
        let mut mark = row()
            .id(ElementId::named_usize("accept", i))
            .justify_center()
            .h(px(56.))
            .w(px(62.))
            .flex_none()
            .rounded_md()
            .child(chip(if r.selected { "✓ 选用" } else { "跳过" }, check));
        if plan.status == PlanStatus::Draft && !panel.stale {
            mark = mark
                .cursor_pointer()
                .hover(|s| s.bg(rgb(HOVER)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(panel) = app.board.panel.as_mut()
                        && !panel.busy
                    {
                        panel.selected = i;
                        app.toggle_change(cx);
                    }
                }));
        }
        let current = i == panel.selected;
        let diff = column()
            .flex_1()
            .gap_1()
            .child(
                row()
                    .child(
                        title(format!("{}. {}", i + 1, r.title))
                            .flex_1()
                            .text_size(px(15.)),
                    )
                    .child(self.muted(action_label(&r.edit))),
            )
            .child(self.muted(format!("{before}   →   {after}")));
        div()
            .h(px(78.))
            .child(
                row()
                    .id(ElementId::named_usize("diff", i))
                    .cursor_pointer()
                    .h(px(70.))
                    .px_2()
                    .gap_3()
                    .rounded_lg()
                    .bg(if current {
                        p.accent.gpui_alpha(0.1)
                    } else {
                        rgb(CARD)
                    })
                    .border_1()
                    .border_color(if current { p.accent.gpui() } else { rgb(CARD) })
                    .hover(|s| s.bg(rgb(HOVER)))
                    .child(mark)
                    .child(diff)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if let Some(panel) = app.board.panel.as_mut()
                            && !panel.busy
                        {
                            panel.selected = i;
                            cx.notify();
                        }
                    })),
            )
            .into_any_element()
    }

    fn change_detail(&self, change: &PlanRow, undo: bool) -> Div {
        let (from, to) = changes(change, undo);
        column()
            .gap_1()
            .flex_none()
            .p_3()
            .rounded_md()
            .bg(rgb(BG))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                "{}  ·  {}",
                action_label(&change.edit),
                change.title
            )))
            .child(
                mono(change.id.to_string())
                    .text_color(self.palette.muted.gpui())
                    .text_size(px(11.)),
            )
            .child(
                div()
                    .text_color(self.palette.muted.gpui())
                    .child(format!("原值    {from}")),
            )
            .child(
                div()
                    .text_color(self.palette.success.gpui())
                    .child(format!("改为    {to}")),
            )
    }

    pub(super) fn render_plan(&self, panel: &Panel, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let small = self.viewport.width < px(670.);
        let frame = column()
            .w(px(790.))
            .max_w_full()
            .max_h_full()
            .gap_3()
            .p_5()
            .rounded_xl()
            .shadow_lg()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER));
        let mut body = column()
            .id("plan-content")
            .overflow_y_scroll()
            .track_scroll(&panel.page)
            .gap_3();
        let mut footer = row()
            .flex_none()
            .pt_3()
            .border_t_1()
            .border_color(rgb(BORDER));
        let primary = |b: gpui_kit::Stateful<Div>| {
            b.bg(p.accent.gpui())
                .text_color(rgb(BG))
                .font_weight(FontWeight::SEMIBOLD)
        };
        if !panel.busy {
            footer = footer.child(
                button(
                    "plan-exit",
                    if panel.confirming {
                        "返回  Esc"
                    } else {
                        "关闭  Esc"
                    },
                    PlanClose,
                )
                .bg(rgb(CARD)),
            );
        }
        if let Some(form) = &panel.form {
            body = body.child(title(form.heading).flex_none());
            if !form.title.is_empty() {
                body = body.child(div().child(form.title.clone()));
            }
            if form.fields.len() >= 2 {
                body = body.child(
                    self.muted(format!(
                        "工作区 {}   ·   时间可填 HH:MM 或 YYYY-MM-DD HH:MM",
                        self.workspace_zone
                    ))
                    .flex_none(),
                );
            }
            for (i, (label, input)) in form.fields.iter().enumerate() {
                body = body.child(
                    column()
                        .gap_1()
                        .flex_none()
                        .child(self.muted(*label))
                        .child(
                            Input::new(input)
                                .tab_index(i as isize)
                                .disabled(panel.busy)
                                .w_full()
                                .h(px(38.))
                                .bg(rgb(BG))
                                .text_size(px(15.)),
                        ),
                );
            }
            if !panel.busy {
                if form.fields.len() >= 2 {
                    body = body.child(self.shift_controls(cx).flex_none());
                }
                footer = footer.child(div().flex_1()).child(primary(button(
                    "update-preview",
                    "保存草稿  Enter",
                    PlanConfirm,
                )));
            }
        } else if let Some(plan) = &panel.plan {
            let draft = plan.status == PlanStatus::Draft;
            let undo = plan.status == PlanStatus::Applied;
            let count = plan.rows.iter().filter(|r| r.selected).count();
            let name = match (plan.status, panel.confirming) {
                (PlanStatus::Draft, false) => "审阅计划",
                (PlanStatus::Draft, true) => "确认提交",
                (PlanStatus::Applied, false) => "已提交 · 撤回预览",
                (PlanStatus::Applied, true) => "确认整批撤回",
                (PlanStatus::Undone, _) => "已撤回 · 原计划",
            };
            let mut header = row()
                .flex_none()
                .child(title(name))
                .child(chip(
                    format!("{count}/{} 项", plan.rows.len()),
                    p.accent.gpui(),
                ))
                .child(div().flex_1());
            if !panel.confirming && !panel.busy {
                if self.board.plans.len() > 1 {
                    let index = self
                        .board
                        .plans
                        .iter()
                        .position(|s| s.id == plan.id)
                        .unwrap_or(0);
                    header = header
                        .child(button("newer", "‹", PlanPrev).text_size(px(20.)))
                        .child(self.muted(format!("{}/{}", index + 1, self.board.plans.len())))
                        .child(button("older", "›", PlanNext).text_size(px(20.)));
                }
                header = header.child(button("plan-reload", "刷新 R", PlanReload).bg(rgb(CARD)));
            }
            body = body.child(header).child(
                self.muted(format!(
                    "{}   ·   {}   ·   {}",
                    plan.source, plan.id, self.workspace_zone
                ))
                .flex_none(),
            );
            if !panel.confirming && !plan.rows.is_empty() {
                let cap = (self.viewport.height.to_f64() as f32 - 422.).clamp(78., 440.);
                body = body.child(
                    uniform_list(
                        "plan-diffs",
                        plan.rows.len(),
                        cx.processor(|app, range: std::ops::Range<usize>, _, cx| {
                            range.map(|i| app.plan_entry(i, cx)).collect()
                        }),
                    )
                    .h(px((plan.rows.len() as f32 * 78.).min(cap)))
                    .flex_none()
                    .track_scroll(&panel.scroll),
                );
            }
            if panel.confirming {
                body = body.child(
                    div()
                        .flex_none()
                        .text_color(p.warning.gpui())
                        .child(if undo {
                            "仅恢复上次实际提交的工作，跳过的行保持不动。"
                        } else {
                            "请核对所有变更，按 PgDn 查看下方内容。确认后将一起写入工作区。"
                        }),
                );
                for r in plan.rows.iter().filter(|r| r.selected) {
                    body = body.child(self.change_detail(r, undo));
                }
            } else if let Some(r) = plan.rows.get(panel.selected) {
                if undo && !r.selected {
                    body = body.child(self.muted("此项未提交，整批撤回也不会改变它。"));
                } else {
                    body = body.child(self.change_detail(r, undo));
                }
            }
            for text in &plan.conflicts {
                body = body.child(
                    div()
                        .flex_none()
                        .text_color(p.warning.gpui())
                        .child(format!("时间冲突   {text}")),
                );
            }
            for text in &plan.issues {
                body = body.child(
                    div()
                        .flex_none()
                        .text_color(p.error.gpui())
                        .child(format!("无法继续   {text}")),
                );
            }
            if !panel.busy {
                if panel.confirming {
                    footer = footer.child(div().flex_1()).child(primary(button(
                        "commit",
                        if undo {
                            "确认撤回   Ctrl-Enter"
                        } else {
                            "确认提交   Ctrl-Enter"
                        },
                        PlanCommit,
                    )));
                } else {
                    if draft && !panel.stale {
                        if !small {
                            footer = footer.child(
                                button("toggle-choice", "选用 / 跳过  空格", PlanToggle)
                                    .bg(rgb(CARD)),
                            );
                        }
                        footer = footer
                            .child(button("append-row", "追加 A", PlanAppend).bg(rgb(CARD)))
                            .child(button("adjust-row", "调整 E", PlanAdjust).bg(rgb(CARD)));
                    }
                    footer = footer.child(div().flex_1());
                    if panel.can_submit() {
                        footer = if draft {
                            footer.child(primary(button(
                                "to-confirm",
                                "核对提交  Enter",
                                PlanConfirm,
                            )))
                        } else {
                            footer.child(
                                button("to-undo", "核对撤回  U", PlanUndo)
                                    .bg(p.warning.gpui_alpha(0.14))
                                    .text_color(p.warning.gpui()),
                            )
                        };
                    }
                }
            }
        } else if !panel.busy {
            body = body
                .child(title("还没有计划"))
                .child(self.muted("关闭后按 Z 起草，或让 Agent 准备草稿。"));
            footer = footer
                .child(div().flex_1())
                .child(button("plan-reload", "刷新 R", PlanReload).bg(rgb(CARD)));
        }
        if panel.busy {
            footer = footer.child(self.muted("正在处理…"));
        }
        if let Some(error) = &panel.error {
            body = body.child(
                div()
                    .flex_none()
                    .text_color(p.error.gpui())
                    .child(error.clone()),
            );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .p_3()
            .bg(gpui_kit::rgba(0x080919ce))
            .child(frame.child(body).child(footer))
    }
}
