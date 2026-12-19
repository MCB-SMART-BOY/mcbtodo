//! Compare only differences returned by the resident. Scope-local list
//! positions can move during refresh, so clicks bind to identities.
use super::*;
use chrome::control;
use mcbtodo_client::model::planning::{DayPlan, PlanRow, PlanSummary};

fn tint(status: PlanStatus) -> u32 {
    match status {
        PlanStatus::Draft => colors().blue,
        PlanStatus::Applied => colors().mint,
        PlanStatus::Undone => colors().muted,
    }
}

// Replaying an individual time change may create a new draft when another
// reservation overlaps it. Only a previously applied plan reverses its diff.
fn review(status: PlanStatus, replay: Option<bool>) -> (&'static str, &'static str) {
    match (status, replay) {
        (PlanStatus::Applied, _) => ("撤回预览", "确认撤回"),
        (_, Some(true)) => ("重做预览", "确认重做"),
        (_, Some(false)) => ("撤销预览", "确认撤销"),
        _ => ("提交预览", "确认提交"),
    }
}

pub(super) fn review_labels(desk: &Desk) -> (&'static str, String) {
    let (heading, label) = review(
        desk.plan.as_ref().map_or(PlanStatus::Draft, |p| p.status),
        desk.pending_redo(),
    );
    let mut label = label.to_string();
    if desk.plan.as_ref().is_some_and(|p| !p.conflicts.is_empty()) {
        label.push_str("并保留重叠");
    }
    (heading, label)
}

fn issue_label(msg: &str) -> String {
    if let Some(subject) = msg.strip_suffix(" changed since approval") {
        let (work, field) = subject
            .strip_prefix("dependency of ")
            .map_or((subject, "内容"), |id| (id, "依赖"));
        if let Ok(id) = work.parse::<Id>() {
            return format!("#{} 的{field}已变更。", &id.to_string()[..8]);
        }
    }
    let (line, why) = msg.split_once(" · ").unwrap_or(("", msg));
    let explanation = match why {
        "select at least one change" => "请至少选一项改动。",
        "time block changed. Specify the original interval to move it" => {
            "原时段已发生变化。请跳过此行，按最新日程重新安排。"
        }
        "multiple selections for the same field" => "同一项工作有重复改动，请只选一种。",
        "no change" => "与原值相同，请调整或跳过。",
        "more than 64 conflicts. Narrow the selection" => "重叠超过 64 处，请减少选中项。",
        "created work has event history" => "新建工作已有后续事件。",
        "created work changed since approval" => "新建工作已被修改。",
        "created work is referenced by another plan" => "另一份已提交的计划引用了这批工作。",
        "created work has other relations" => "新建工作还有本批次以外的关系。",
        "created work or dependency is collected" => "新建工作或依赖已经加入集合。",
        _ => return msg.to_owned(),
    };
    if line.is_empty() {
        explanation.to_owned()
    } else {
        format!("第 {line} 项 · {explanation}")
    }
}

fn value(label: &str, edit: &Edit) -> String {
    if let Edit::Dependency { .. } = edit
        && let Some(dep) = label.strip_prefix("requires ")
    {
        return format!("等待「{dep}」");
    }
    if label == "—" {
        match edit {
            Edit::Schedule { .. } | Edit::Unschedule { .. } => return "未安排".into(),
            Edit::Due { .. } => return "无截止日".into(),
            Edit::Dependency { .. } => return "无此依赖".into(),
            Edit::Create { .. } => return "尚未创建".into(),
            _ => {}
        }
    }
    label.to_owned()
}

fn operation(edit: &Edit, reverse: bool) -> &'static str {
    if reverse {
        match edit {
            Edit::Create { .. } => return "移除工作",
            Edit::Schedule { replace: None, .. } => return "取消时段",
            Edit::Unschedule { .. } => return "恢复时段",
            Edit::Dependency { add: true, .. } => return "解除前置",
            Edit::Dependency { add: false, .. } => return "添加前置",
            _ => {}
        }
    }
    action_label(edit)
}

fn review_values(row: &PlanRow, reverse: bool) -> (String, String) {
    let (before, after) = changes(row, reverse);
    let to = if reverse && row.selected && matches!(row.edit, Edit::Create { .. }) {
        "移除本批新建的工作".into()
    } else {
        value(after, &row.edit)
    };
    (value(before, &row.edit), to)
}

fn editable_field(edit: &Edit) -> Option<&'static str> {
    match edit {
        Edit::Schedule { .. } => Some("时段"),
        Edit::Due { .. } => Some("截止日期"),
        Edit::Create { .. } | Edit::Rename { .. } => Some("标题"),
        _ => None,
    }
}

fn adjustment(desk: &Desk, edit: &Edit) -> Option<FormValue> {
    Some(match edit {
        Edit::Schedule { start, end, .. } => {
            let Ok(span) = parse_block(start, end, desk.zone) else {
                return Some(FormValue::Time(start.clone(), end.clone()));
            };
            FormValue::schedule(
                desk,
                Some(TimeBlock {
                    start: span.start_utc(),
                    end: span.end_utc(),
                }),
            )
        }
        Edit::Due { date, .. } => FormValue::Due(*date),
        Edit::Create { title, .. } | Edit::Rename { title, .. } => FormValue::Text(title.clone()),
        _ => return None,
    })
}

fn adjacent(plans: &[PlanSummary], id: Option<Id>, offset: isize) -> Option<Id> {
    let Some(id) = id else {
        return plans.first().map(|p| p.id);
    };
    let index = plans.iter().position(|p| p.id == id)?;
    plans.get(index.checked_add_signed(offset)?).map(|p| p.id)
}

fn origin(source: &str) -> String {
    match source {
        "CLI" | "cli" => "命令行".into(),
        "shell" => "会话".into(),
        _ => chat::plan_source(source),
    }
}

fn proposal_label(plan: &DayPlan) -> String {
    let source = origin(&plan.source);
    let mut lines = plan
        .rows
        .iter()
        .filter(|r| r.selected && !r.title.is_empty());
    let Some(first) = lines.next() else {
        return source;
    };
    let more = if lines.any(|r| r.id != first.id) {
        "等"
    } else {
        ""
    };
    format!("{source} · {}{more}", first.title)
}

enum Intent {
    Toggle(usize),
    Edit(usize),
    Inspect(Id),
    Submit(&'static str),
}

fn plan_action(
    desk: &Desk,
    p: &DayPlan,
    label: &str,
    cmd: &'static str,
    cx: &mut Context<Workbench>,
) -> Stateful<Div> {
    let observed = Observed::new(desk, p);
    button(cmd, label)
        .on_click(cx.listener(move |app, _, w, cx| observed.apply(app, Intent::Submit(cmd), w, cx)))
}

/// An old mouse event must not decide a newer revision or a new selection.
struct Observed {
    scope: Id,
    id: Id,
    proof: String,
    confirm: bool,
    replay: Option<bool>,
}
impl Observed {
    fn new(desk: &Desk, plan: &DayPlan) -> Self {
        Self {
            scope: desk.scope,
            id: plan.id,
            proof: plan.proof.clone(),
            confirm: desk.confirm,
            replay: desk.pending_redo(),
        }
    }
    fn apply(
        &self,
        app: &mut Workbench,
        intent: Intent,
        w: &mut Window,
        cx: &mut Context<Workbench>,
    ) {
        if !app.plan_ready() || app.review_picker || app.page != Page::Review {
            return;
        }
        let Some(plan) = app.shown.plan.as_ref() else {
            return;
        };
        if app.shown.scope != self.scope
            || plan.id != self.id
            || plan.proof != self.proof
            || app.shown.confirm != self.confirm
            || app.shown.pending_redo() != self.replay
        {
            app.error = Some("计划已变化，请重新核对。".into());
            cx.notify();
            return;
        }
        match intent {
            Intent::Submit("/redo")
                if plan.status != PlanStatus::Undone
                    || self.confirm
                    || !app.shown.can_redo()
                    || !next_redo(&app.shown.history(), plan.id) => {}
            Intent::Submit(cmd) if cmd == "/cancel" || app.shown.can_decide() => {
                app.submit(cmd.into(), Source::Button, w, cx)
            }
            Intent::Inspect(id) => {
                app.reveal_plan_item(id, w, cx);
                // A full-width sheet would hide the work just revealed.
                if w.viewport_size().width < px(900.) {
                    app.close_review(w, cx);
                }
            }
            _ if self.confirm || plan.status != PlanStatus::Draft || !app.shown.can_decide() => {}
            Intent::Toggle(i) if i < plan.rows.len() => {
                app.submit(format!("/toggle {}", i + 1), Source::Button, w, cx)
            }
            Intent::Edit(i) => {
                let Some(row) = plan.rows.get(i) else {
                    return;
                };
                let Some(v) = adjustment(&app.shown, &row.edit) else {
                    return;
                };
                let name = editable_field(&row.edit).unwrap_or("改动");
                app.reveal_plan_item(row.id, w, cx);
                app.edit(
                    &format!("调整第 {} 项的{name}", i + 1),
                    &format!("/set {}", i + 1),
                    &v,
                    w,
                    cx,
                )
            }
            _ => {}
        }
    }
}

impl Workbench {
    fn plan_ready(&self) -> bool {
        self.form.is_none() && !self.sending && self.offline.is_none()
    }

    fn plan_available(&self) -> bool {
        self.page == Page::Review && self.plan_ready()
    }

    fn select_plan(&mut self, scope: Id, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        if self.plan_available()
            && self.shown.scope == scope
            && !self.shown.confirm
            && self.shown.plans.iter().any(|p| p.id == id)
        {
            self.review_picker = false;
            if self.shown.plan.as_ref().is_some_and(|p| p.id == id) {
                cx.notify();
            } else {
                self.open_plan(id, w, cx)
            }
        }
    }

    pub(super) fn plan_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        if !self.plan_available() || self.review_picker || self.shown.confirm {
            return;
        }
        let desk = &self.shown;
        if matches!(key, "[" | "]") {
            if let Some(id) = adjacent(
                &desk.plans,
                desk.plan.as_ref().map(|p| p.id),
                if key == "[" { -1 } else { 1 },
            ) {
                self.select_plan(desk.scope, id, w, cx);
            }
        } else if let Ok(n @ 1..=9) = key.parse::<usize>()
            && let Some(plan) = &desk.plan
        {
            Observed::new(desk, plan).apply(self, Intent::Toggle(n - 1), w, cx)
        }
    }

    // A plan row is a reference to a visible work item, not a second selection.
    // Keep the calendar and ordered multi-selection if the target is visible.
    // Otherwise expose the item without changing the date or closing review.
    fn reveal_plan_item(&mut self, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.shown.view.rows.iter().position(|r| r.item.id == id) else {
            return;
        };
        self.remember();
        self.select(id, cx);
        if matches!(self.nav.mode, Mode::Day | Mode::Items) {
            let indices = self.nav.indices(&self.shown);
            if let Some(pos) = indices.iter().position(|&i| i == index) {
                self.nav.scroll_to(&self.shown, &indices, pos);
            } else {
                self.set_mode(Mode::Items, w, cx);
            }
        } else if matches!(self.nav.mode, Mode::Week | Mode::Month) {
            self.set_mode(Mode::Items, w, cx);
        }
    }

    fn review_heading(&self, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let mut head = row()
            .h(px(54.))
            .px_3()
            .flex_none()
            .border_b_1()
            .border_color(rgb(colors().border))
            .child(icon(Icon::Plan, colors().blue))
            .child(
                title(if self.review_picker {
                    "共享计划"
                } else if self.form.is_some() {
                    "调整草案"
                } else if desk.confirm {
                    review_labels(desk).0
                } else {
                    "审阅计划"
                })
                .text_size(px(15.))
                .min_w_0()
                .flex_1(),
            );
        if !desk.confirm
            && desk.plan.is_some()
            && (desk.plans.len() > 1 || self.review_picker)
            && self.form.is_none()
        {
            let switching = self.review_picker;
            let label = if switching {
                "返回审阅".into()
            } else {
                format!("切换计划 · {}", desk.plans.len())
            };
            head = head.child(
                control("choose-plan")
                    .text_size(px(13.))
                    .text_color(rgb(colors().sky))
                    .child(label)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if !app.sending && !app.shown.confirm && app.form.is_none() {
                            app.review_picker = !switching;
                            cx.notify();
                        }
                    })),
            );
        }
        head.child(
            control("close-review")
                .child(icon(Icon::Close, colors().muted))
                .tooltip(|w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("关闭审阅，保留已保存的草案")
                        .build(w, cx)
                })
                .on_click(cx.listener(|app, _, w, cx| app.close_review(w, cx))),
        )
    }

    fn review_directory(&self, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let scope = desk.scope;
        let mut body = column()
            .flex_1()
            .id(format!("plans-{scope}"))
            .overflow_y_scroll()
            .gap_1()
            .p_3();
        if desk.plans.is_empty() {
            body = body
                .justify_center()
                .items_center()
                .gap_3()
                .child(icon(Icon::Plan, colors().blue))
                .child(title("还没有共享计划"))
                .child(caption(if desk.can_draft() {
                    "在日程中多选工作，或在会话中起草改动。"
                } else {
                    "当前范围中的共享计划会在这里显示。"
                }));
        }
        for (i, p) in desk.plans.iter().enumerate() {
            let id = p.id;
            let current = desk.plan.as_ref().is_some_and(|p| p.id == id);
            let source = origin(&p.source);
            let hint = p.first_selected.as_ref().filter(|h| !h.title.is_empty());
            let name = hint.map_or_else(|| source.clone(), |h| h.title.clone());
            let detail = match hint {
                Some(h) => match h.due {
                    Some(day) => format!("{day} 截止 · {source}"),
                    None => source,
                },
                None => format!("第 {} 份", i + 1),
            };
            let mut entry = column()
                .id(format!("plan-{id}"))
                .flex_none()
                .rounded_md()
                .p_3()
                .gap_2()
                .child(
                    row()
                        .child(title(name).min_w_0().flex_1().text_size(px(15.)))
                        .child(chip(plan_status(p.status, false), rgb(tint(p.status)))),
                )
                .child(
                    row()
                        .child(caption(detail).min_w_0().flex_1().truncate())
                        .child(caption(format!("选用 {} / {} 项", p.selected, p.total))),
                );
            if current {
                entry = entry.bg(rgb(colors().select));
            }
            if self.plan_available() && !desk.confirm {
                entry = entry
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(colors().hover)))
                    .on_click(cx.listener(move |app, _, w, cx| app.select_plan(scope, id, w, cx)));
            }
            body = body.child(entry);
        }
        let mut panel = column().flex_1().child(body);
        if self.plan_available() && !desk.confirm && desk.can_draft() {
            panel =
                panel.child(column().p_3().flex_none().child(
                    command("在会话中起草", "/new", cx).child(icon(Icon::Plus, colors().sky)),
                ));
        }
        panel
    }

    fn plan_head(&self, p: &DayPlan, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let summary = p.summary();
        let mut line = row()
            .min_w_0()
            .child(
                title(proposal_label(p))
                    .min_w_0()
                    .flex_1()
                    .text_size(px(16.)),
            )
            .child(chip(
                match (p.status, desk.pending_redo()) {
                    (PlanStatus::Draft, Some(true)) => "待重做",
                    (PlanStatus::Draft, Some(false)) => "待撤销",
                    _ => plan_status(p.status, desk.confirm),
                },
                rgb(if desk.confirm {
                    colors().amber
                } else {
                    tint(p.status)
                }),
            ));
        if self.plan_available() && !desk.confirm && desk.plans.len() > 1 {
            for (step, symbol, tip) in [
                (-1, Icon::Left, "上一份计划  ["),
                (1, Icon::Right, "下一份计划  ]"),
            ] {
                let mut jump = control(format!("jump-{step}")).px_1();
                if let Some(id) = adjacent(&desk.plans, Some(p.id), step) {
                    let scope = desk.scope;
                    jump = jump
                        .child(icon(symbol, colors().sky))
                        .tooltip(move |w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip).build(w, cx)
                        })
                        .on_click(
                            cx.listener(move |app, _, w, cx| app.select_plan(scope, id, w, cx)),
                        );
                } else {
                    jump = jump.child(icon(symbol, colors().border)).cursor_default();
                }
                line = line.child(jump);
            }
        }
        let label = match (p.status, desk.confirm) {
            (PlanStatus::Draft, false) if !desk.can_decide() => "草案只读",
            (PlanStatus::Draft, false) => "勾选与调整会同步到共享草案",
            (PlanStatus::Draft, true) => "确认后整批生效",
            (PlanStatus::Applied, false) => "已提交的改动",
            (PlanStatus::Applied, true) => "确认后整批恢复原值",
            (PlanStatus::Undone, _) => "已撤回的改动",
        };
        column()
            .flex_none()
            .gap_1()
            .px_4()
            .py_3()
            .child(line)
            .child(
                row()
                    .child(caption(label).min_w_0().flex_1().truncate())
                    .child(caption(format!(
                        "选用 {} / {} 项",
                        summary.selected, summary.total
                    ))),
            )
    }

    fn difference(
        &self,
        p: &DayPlan,
        i: usize,
        r: &PlanRow,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let desk = &self.shown;
        let editable = p.status == PlanStatus::Draft
            && desk.can_decide()
            && !desk.confirm
            && self.plan_available();
        let reverse = desk.confirm && p.status == PlanStatus::Applied;
        let (before, after) = review_values(r, reverse);
        let (a, b) = match (reverse, desk.pending_redo()) {
            (true, _) => ("当前", "撤回后"),
            (_, Some(true)) => ("当前", "重做后"),
            (_, Some(false)) => ("当前", "撤销后"),
            _ if r.selected && p.status == PlanStatus::Undone => ("原值", "曾改为"),
            _ => ("原值", if r.selected { "改为" } else { "已跳过" }),
        };
        let overlaps = r.selected
            && matches!(r.edit, Edit::Schedule { .. } | Edit::Unschedule { .. })
            && p.conflicts.iter().any(|msg| {
                msg.split_once(" · ")
                    .is_some_and(|(key, _)| key.parse::<Id>().ok() == Some(r.id))
            });
        let ink = if !r.selected {
            colors().muted
        } else if overlaps && (p.status == PlanStatus::Draft || reverse) {
            colors().amber
        } else if reverse || p.status == PlanStatus::Undone {
            colors().sky
        } else {
            colors().mint
        };
        let mut head = row().flex_none().gap_1p5();
        if editable {
            let observed = Observed::new(desk, p);
            let mut box_ = row()
                .size(px(18.))
                .justify_center()
                .rounded_sm()
                .border_1()
                .border_color(rgb(colors().muted));
            if r.selected {
                box_ = box_
                    .bg(rgb(colors().blue))
                    .border_color(rgb(colors().blue))
                    .child(icon(Icon::Check, colors().bg));
            }
            head = head.child(
                control(format!("choose-{i}"))
                    .px_1()
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(format!(
                            "切换第 {} 项的选用状态",
                            i + 1
                        ))
                        .build(w, cx)
                    })
                    .child(box_)
                    .child(mono((i + 1).to_string()).text_color(rgb(colors().muted)))
                    .on_click(cx.listener(move |app, _, w, cx| {
                        observed.apply(app, Intent::Toggle(i), w, cx)
                    })),
            );
        } else {
            head = head.child(mono(format!("{:02}", i + 1)).text_color(rgb(colors().muted)));
        }
        let work = desk.view.rows.iter().find(|w| w.item.id == r.id);
        let mut name = row()
            .id(format!("reveal-plan-item-{i}"))
            .min_w_0()
            .flex_1()
            .rounded_md()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(if r.selected {
                colors().text
            } else {
                colors().muted
            }))
            .child(div().flex_1().min_w_0().child(r.title.clone()));
        if let Some(work) = work
            && self.plan_available()
        {
            let observed = Observed::new(desk, p);
            let id = r.id;
            let (state, _) = inspect::status(work);
            name = name
                .cursor_pointer()
                .hover(|s| s.text_color(rgb(colors().sky)))
                .tooltip(move |w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(format!("{state} · 在工作台定位"))
                        .build(w, cx)
                })
                .on_click(cx.listener(move |app, _, w, cx| {
                    observed.apply(app, Intent::Inspect(id), w, cx)
                }));
        }
        head = head.child(name).child(chip(
            operation(&r.edit, reverse),
            rgb(if r.selected {
                colors().sky
            } else {
                colors().muted
            }),
        ));
        if editable && editable_field(&r.edit).is_some() {
            let observed = Observed::new(desk, p);
            let mut edit = control(format!("adjust-{i}"))
                .px_1()
                .child(icon(Icon::Edit, colors().blue))
                .tooltip(|w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("调整这项改动").build(w, cx)
                });
            if width >= 400. {
                edit = edit.child(caption("调整").text_color(rgb(colors().sky)));
            }
            head = head.child(edit.on_click(
                cx.listener(move |app, _, w, cx| observed.apply(app, Intent::Edit(i), w, cx)),
            ));
        }
        let field = |label: &str, v: String, color| {
            row()
                .items_start()
                .min_w_0()
                .child(caption(label).flex_none().w(px(44.)))
                .child(div().min_w_0().flex_1().text_color(rgb(color)).child(v))
        };
        let old = field(a, before, colors().muted);
        let new = field(b, after, ink);
        let delta = if width >= 684. {
            row()
                .gap_3()
                .items_start()
                .child(old.flex_1())
                .child(icon(Icon::Right, colors().muted))
                .child(new.flex_1())
        } else {
            column().gap_1().child(old).child(new)
        };
        let focused = Some(r.id) == desk.focus;
        column()
            .flex_none()
            .gap_1()
            .py_3()
            .px_3()
            .border_b_1()
            .border_color(rgb(colors().border))
            .bg(rgb(if focused {
                colors().select
            } else {
                colors().panel
            }))
            .child(head)
            .child(delta)
    }

    fn impact(&self, p: &DayPlan) -> Option<Div> {
        let edges = mcbtodo_client::creation_graph(p);
        if p.issues.is_empty() && p.conflicts.is_empty() && edges.is_empty() {
            return None;
        }
        let mut panel = column().flex_none().px_3().py_2().gap_2();
        if !p.issues.is_empty() {
            panel = panel.child(
                row().child(icon(Icon::Lock, colors().red)).child(
                    title("需要处理")
                        .text_color(rgb(colors().red))
                        .text_size(px(15.)),
                ),
            );
            if p.status == PlanStatus::Applied {
                panel = panel.child(caption("这批工作在提交后发生过变化，无法直接撤回。"));
            }
            for msg in &p.issues {
                panel = panel.child(div().flex_none().child(issue_label(msg)));
            }
        }
        if !p.conflicts.is_empty() {
            let label = if p.status == PlanStatus::Applied {
                "撤回后重叠"
            } else {
                "时间重叠"
            };
            let mut conflict = column()
                .flex_none()
                .rounded_md()
                .p_3()
                .gap_2()
                .bg(rgb(colors().amber_fill))
                .border_1()
                .border_color(rgb(colors().amber))
                .child(
                    row().child(icon(Icon::Clock, colors().amber)).child(
                        title(format!("{label}  ·  {} 处", p.conflicts.len()))
                            .text_color(rgb(colors().amber))
                            .text_size(px(15.)),
                    ),
                );
            for msg in &p.conflicts {
                conflict =
                    conflict.child(div().flex_none().child(conflict_label(msg, &self.shown)));
            }
            conflict = conflict.child(
                caption(if p.status == PlanStatus::Applied {
                    "确认撤回将恢复原时段并保留重叠。"
                } else if self.shown.confirm {
                    "确认后将保留这些重叠。"
                } else {
                    "可调整时段或跳过对应项。确认提交将保留重叠。"
                })
                .text_color(rgb(colors().amber)),
            );
            panel = panel.child(conflict);
        }

        if !edges.is_empty() {
            panel = panel.child(
                row()
                    .child(icon(Icon::Graph, colors().sky))
                    .child(title("本批前置").text_size(px(15.))),
            );
            for link in edges {
                panel = panel.child(div().flex_none().child(link));
            }
        }

        Some(panel)
    }
    fn decision_bar(&self, p: &DayPlan, width: f32, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let undo = p.status == PlanStatus::Applied;
        let mut bar = row()
            .flex_none()
            .flex_wrap()
            .min_h(px(57.))
            .py_2()
            .px_3()
            .border_t_1()
            .border_color(rgb(colors().border));
        if !self.plan_available() {
            return bar.child(caption(if self.offline.is_some() {
                "连接已断开"
            } else {
                "正在同步…"
            }));
        }
        if desk.confirm {
            let back = match (undo, desk.pending_redo()) {
                (true, _) => "取消撤回",
                (_, Some(true)) => "取消重做",
                (_, Some(false)) => "取消撤销",
                _ => "返回调整",
            };
            let mut label = review_labels(desk).1;
            if p.conflicts.is_empty() && width >= 396. {
                label.push_str("   Ctrl+Enter");
            }
            bar = bar
                .child(plan_action(desk, p, back, "/cancel", cx))
                .child(div().flex_1());
            if desk.can_decide() && p.issues.is_empty() {
                return bar.child(primary(plan_action(desk, p, &label, "/confirm", cx)));
            }
            return bar.child(caption("计划或权限变化，请重新核对。"));
        }
        if desk.can_draft() {
            bar = bar.child(command("在会话中起草", "/new", cx));
        }
        bar = bar.child(div().flex_1());
        if p.status == PlanStatus::Undone {
            if desk.can_redo() && next_redo(&desk.history(), p.id) {
                return bar.child(primary(plan_action(desk, p, "预览重做", "/redo", cx)));
            }
            return bar.child(caption("已保留撤回记录"));
        }
        if !desk.can_decide() {
            return bar.child(caption("需有决策权限的用户确认"));
        }
        if !p.issues.is_empty() {
            return bar.child(
                caption(if undo {
                    "暂时无法撤回"
                } else {
                    "请处理上方问题"
                })
                .text_color(rgb(colors().amber)),
            );
        }
        let mut label = if undo { "预览撤回" } else { "核对差异" }.to_owned();
        if width >= 384. {
            label.push_str("   Enter");
        }
        bar.child(primary(plan_action(desk, p, &label, "/review", cx)))
    }

    pub(in crate::desk) fn review_panel(
        &self,
        width: f32,
        height: f32,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut panel = column()
            .flex_none()
            .w(px(width))
            .overflow_hidden()
            .border_l_1()
            .border_color(rgb(colors().border))
            .bg(rgb(colors().panel))
            .child(self.review_heading(cx));
        let desk = &self.shown;
        if let Some(form) = &self.form
            && form.page == Page::Review
            && let Some(index) = form.command.strip_prefix("/set ")
        {
            let mut editor = column()
                .id("edit-plan")
                .overflow_y_scroll()
                .flex_1()
                .gap_2()
                .p_3();
            // A refresh may have reordered or replaced the rows. Don't pair
            // an unsaved editor with a different work item's current title.
            if form.context != DraftContext::new(desk) {
                let field = self.field.read(cx).value();
                let content = if form.schedule {
                    format!("{field} – {}", self.end.read(cx).value())
                } else {
                    field.to_string()
                };
                let back = button("return-review", "返回审阅")
                    .on_click(cx.listener(|app, _, w, cx| app.cancel_form(w, cx)));
                let preview = div().flex_none().child(content.clone());
                let copy = button("copy-edit", "复制并返回").on_click(cx.listener(
                    move |app, _, w, cx| {
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(content.clone()));
                        app.cancel_form(w, cx);
                    },
                ));
                return panel.child(
                    editor
                        .child(
                            title("工作区已变化")
                                .text_size(px(16.))
                                .text_color(rgb(colors().amber)),
                        )
                        .child(caption(
                            "本次输入未保存。请返回审阅，核对最新内容后再调整。",
                        ))
                        .child(caption(form.caption.clone()).mt_2())
                        .child(preview)
                        .child(row().mt_2().child(copy).child(primary(back))),
                );
            }
            if let Some(r) = index
                .parse::<usize>()
                .ok()
                .and_then(|n| desk.plan.as_ref()?.rows.get(n.checked_sub(1)?))
            {
                editor = editor.child(title(r.title.clone()).text_size(px(16.)).flex_none());
            }
            return panel
                .child(editor.child(self.edit_form(form, width - 24., cx)))
                .children(self.feedback());
        }
        let Some(p) = desk.plan.as_ref().filter(|_| !self.review_picker) else {
            return panel
                .child(self.review_directory(cx))
                .children(self.feedback());
        };
        let mut rows = column()
            .id(format!("differences-{}-{}", p.id, desk.confirm))
            .flex_1()
            .overflow_y_scroll();
        let heading = self.plan_head(p, cx);
        if height >= 470. {
            panel = panel.child(heading);
        } else {
            rows = rows.child(heading);
        }
        rows = rows.children(self.impact(p));
        for (index, r) in p.rows.iter().enumerate() {
            if !desk.confirm || r.selected {
                rows = rows.child(self.difference(p, index, r, width, cx));
            }
        }
        panel
            .child(rows)
            .children(self.feedback())
            .child(self.decision_bar(p, width, cx))
    }
}

// Desk lists the redo stack first. Only its top can be replayed.
fn next_redo(history: &[mcbtodo_client::desk::HistoryEntry], id: Id) -> bool {
    history
        .iter()
        .take_while(|entry| entry.undone)
        .last()
        .is_some_and(|entry| entry.plan == Some(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn withdrawing_a_creation_previews_removal() {
        let row = PlanRow {
            id: Id::from_u128(1),
            edit: Edit::Create {
                key: "check".into(),
                title: "复核".into(),
                requires: vec![],
            },
            selected: true,
            title: "@check · 复核".into(),
            before: "—".into(),
            after: "新建 · 就绪".into(),
        };
        assert_eq!(review_values(&row, false).0, "尚未创建");
        assert_eq!(review_values(&row, true).1, "移除本批新建的工作");
        assert_eq!(operation(&row.edit, true), "移除工作");
    }

    #[test]
    fn heading_matches_only_adopted_work_even_with_multiple_changes_to_it() {
        let row = |n, title: &str, selected| PlanRow {
            id: Id::from_u128(n),
            title: title.into(),
            before: String::new(),
            after: String::new(),
            edit: Edit::Rename {
                title: title.into(),
                target: String::new(),
                revision: None,
            },
            selected,
        };
        let mut plan = DayPlan {
            id: Id::from_u128(1),
            source: "CLI".into(),
            status: PlanStatus::Draft,
            proof: String::new(),
            rows: vec![
                row(2, "跳过", false),
                row(3, "工作", true),
                row(3, "工作", true),
            ],
            conflicts: vec![],
            issues: vec![],
        };
        assert_eq!(proposal_label(&plan), "命令行 · 工作");
        plan.rows[0].selected = true;
        assert_eq!(proposal_label(&plan), "命令行 · 跳过等");
        plan.rows.iter_mut().for_each(|r| r.selected = false);
        assert_eq!(proposal_label(&plan), "命令行");
    }

    #[test]
    fn replay_direction_is_independent_of_plan_origin() {
        assert_eq!(review(PlanStatus::Draft, Some(true)).1, "确认重做");
        assert_eq!(review(PlanStatus::Draft, Some(false)).1, "确认撤销");
        assert_eq!(review(PlanStatus::Draft, None).1, "确认提交");
        assert_eq!(review(PlanStatus::Applied, Some(false)).1, "确认撤回");
    }
    #[test]
    fn plan_paging_survives_reorder_and_missing_entries() {
        let entry = |n| PlanSummary {
            id: Id::from_u128(n),
            source: "排期".into(),
            status: PlanStatus::Draft,
            selected: 1,
            total: 2,
            first_selected: None,
        };
        let mut plans = vec![entry(2), entry(1)];
        let anchor = Some(plans[0].id);
        assert_eq!(adjacent(&plans, anchor, -1), None);
        plans.insert(0, entry(3));
        assert_eq!(adjacent(&plans, anchor, -1), Some(plans[0].id));
        assert_eq!(adjacent(&plans, anchor, 1), Some(plans[2].id));
        plans.remove(1);
        assert_eq!(adjacent(&plans, anchor, 1), None);
    }

    #[test]
    fn redo_offer_belongs_to_the_next_plan_in_history() {
        use mcbtodo_client::desk::HistoryEntry;
        let a = Id::from_u128(4);
        let b = Id::from_u128(5);
        let step = |seq, plan, undone| HistoryEntry {
            label: "排期".into(),
            seq,
            plan,
            item: None,
            undone,
        };
        let stack = [
            step(3, Some(a), true),
            step(2, Some(b), true),
            step(1, Some(a), false),
        ];
        assert!(next_redo(&stack, b));
        assert!(!next_redo(&stack, a));
        assert!(!next_redo(
            &[step(1, Some(a), true), step(2, None, true)],
            a
        ));
        assert!(!next_redo(&[], b));
    }

    #[test]
    fn preserve_literal_titles_and_unrecognized_diagnostics() {
        let title = Edit::Rename {
            target: "".into(),
            title: "—".into(),
            revision: None,
        };
        assert_eq!(value("—", &title), "—");
        assert_eq!(
            issue_label("3 · no change"),
            "第 3 项 · 与原值相同，请调整或跳过。"
        );
        assert_eq!(issue_label("1 · custom rule"), "1 · custom rule");
    }
}
