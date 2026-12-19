//! Compare only differences returned by the resident. Scope-local list
//! positions can move during refresh, so clicks bind to identities.
use super::*;
use chrome::{control, outline};
use mcbtodo_domain::planning::{DayPlan, PlanRow, PlanSummary};

const RAIL: f32 = 258.;
const DETAIL: f32 = 306.;
const SHOW_RAIL: f32 = 875.;
const SHOW_DETAIL: f32 = 1170.;

fn tint(status: PlanStatus) -> u32 {
    match status {
        PlanStatus::Draft => BLUE,
        PlanStatus::Applied => MINT,
        PlanStatus::Undone => MUTED,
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

pub(super) fn review_values(row: &PlanRow, reverse: bool) -> (String, String) {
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
        Edit::Due { date, .. } => {
            FormValue::Text(date.map_or_else(|| "-".into(), |day| day.to_string()))
        }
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

enum Intent {
    Toggle(usize),
    Edit(usize),
    Inspect(Id),
    Submit(&'static str),
}

pub(super) fn plan_action(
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
        let review_in_chat = app.page == Page::Chat
            && self.confirm
            && matches!(intent, Intent::Submit("/cancel" | "/confirm"));
        if !app.plan_ready() || (app.page != Page::Plan && !review_in_chat) {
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
            Intent::Submit(cmd) if cmd == "/cancel" || app.shown.can_decide() => {
                app.submit(cmd.into(), Source::Button, w, cx)
            }
            Intent::Inspect(id) => app.inspect_visible_work(id, w, cx),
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
        self.page == Page::Plan && self.plan_ready()
    }

    fn select_plan(&mut self, scope: Id, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        if self.plan_available()
            && self.shown.scope == scope
            && !self.shown.confirm
            && self.shown.plans.iter().any(|p| p.id == id)
        {
            self.open_plan(id, w, cx)
        }
    }

    pub(super) fn plan_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        if !self.plan_available() || self.shown.confirm {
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

    fn plan_rail(&self, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let scope = desk.scope;
        let mut rail = column()
            .flex_none()
            .w(px(RAIL))
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(
                row()
                    .flex_none()
                    .h(px(68.))
                    .px_4()
                    .child(icon(Icon::Plan, BLUE))
                    .child(title("共享计划"))
                    .child(caption(desk.plans.len().to_string())),
            )
            .child(caption(scope_caption(desk, scope)).truncate().px_4().pb_4());
        let mut entries = column()
            .id(format!("plans-{scope}"))
            .overflow_y_scroll()
            .flex_1()
            .gap_1()
            .px_2();
        for p in &desk.plans {
            let id = p.id;
            let current = desk.plan.as_ref().is_some_and(|p| p.id == id);
            let source = chat::plan_source(&p.source);
            let hint = p.first_selected.as_ref().filter(|h| !h.title.is_empty());
            let name = hint.map_or_else(|| source.clone(), |h| h.title.clone());
            let detail = match hint {
                Some(h) => match h.due {
                    Some(day) => format!("{day} 截止 · {source}"),
                    None => source,
                },
                None => format!("#{}", &id.to_string()[..8]),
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
                        .children(
                            (p.total > 1)
                                .then(|| caption(format!("{} / {} 项", p.selected, p.total))),
                        ),
                );
            if current {
                entry = entry.bg(rgb(SELECT))
            } else if self.plan_available() && !desk.confirm {
                entry = entry
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(HOVER)))
                    .on_click(cx.listener(move |app, _, w, cx| app.select_plan(scope, id, w, cx)));
            }
            entries = entries.child(entry);
        }
        rail = rail.child(entries);
        if self.plan_available() && !desk.confirm {
            if desk.plans.len() > 1 {
                rail = rail.child(caption("[  ]   切换计划").px_4());
            }
            if desk.can_draft() {
                rail = rail.child(
                    column().p_3().flex_none().child(
                        command("在会话起草", "/new", cx)
                            .bg(rgb(PANEL))
                            .border_1()
                            .border_color(rgb(BORDER))
                            .text_color(rgb(SKY))
                            .child(icon(Icon::Plus, SKY)),
                    ),
                );
            }
        }
        rail
    }

    fn plan_head(&self, plan: &DayPlan, rail: bool, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let summary = plan.summary();
        let mut line = row()
            .min_w_0()
            .child(title(chat::plan_source(&plan.source)).flex_1())
            .child(chip(
                match (plan.status, desk.pending_redo()) {
                    (PlanStatus::Draft, Some(true)) => "待重做",
                    (PlanStatus::Draft, Some(false)) => "待撤销",
                    _ => plan_status(plan.status, desk.confirm),
                },
                rgb(if desk.confirm {
                    AMBER
                } else {
                    tint(plan.status)
                }),
            ));
        if !rail && self.plan_available() && !desk.confirm {
            for (step, symbol) in [(-1, Icon::Left), (1, Icon::Right)] {
                if let Some(id) = adjacent(&desk.plans, Some(plan.id), step) {
                    let scope = desk.scope;
                    line = line.child(
                        control(format!("jump-{step}"))
                            .child(icon(symbol, BLUE))
                            .on_click(
                                cx.listener(move |app, _, w, cx| app.select_plan(scope, id, w, cx)),
                            ),
                    );
                }
            }
        }
        let mut meta =
            row().child(mono(format!("#{}", &plan.id.to_string()[..8])).text_color(rgb(MUTED)));
        if !rail {
            meta = meta.child(caption(desk.scope_label()).truncate().flex_1());
        }
        meta = meta.child(caption(format!(
            "选用 {} / {} 项",
            summary.selected, summary.total
        )));
        column().flex_none().gap_2().p_4().child(line).child(meta)
    }

    fn difference(
        &self,
        p: &DayPlan,
        i: usize,
        r: &PlanRow,
        wide: bool,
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
            MUTED
        } else if overlaps && (p.status == PlanStatus::Draft || reverse) {
            AMBER
        } else if reverse || p.status == PlanStatus::Undone {
            SKY
        } else {
            MINT
        };
        let mut head = row().flex_none().items_center();
        if editable {
            let observed = Observed::new(desk, p);
            let mut box_ = row()
                .size(px(18.))
                .justify_center()
                .rounded_sm()
                .border_1()
                .border_color(rgb(MUTED));
            if r.selected {
                box_ = box_
                    .bg(rgb(BLUE))
                    .border_color(rgb(BLUE))
                    .child(icon(Icon::Check, BG));
            }
            head = head.child(
                control(format!("choose-{i}"))
                    .px_1()
                    .child(box_)
                    .child(mono((i + 1).to_string()).text_color(rgb(MUTED)))
                    .on_click(cx.listener(move |app, _, w, cx| {
                        observed.apply(app, Intent::Toggle(i), w, cx)
                    })),
            );
        } else {
            head = head.child(mono(format!("{:02}", i + 1)).text_color(rgb(MUTED)));
        }
        head = head
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(if r.selected { TEXT } else { MUTED }))
                    .child(r.title.clone()),
            )
            .child(chip(
                operation(&r.edit, reverse),
                rgb(if r.selected { SKY } else { MUTED }),
            ));
        if editable && editable_field(&r.edit).is_some() {
            let observed = Observed::new(desk, p);
            let mut edit = control(format!("adjust-{i}")).child(icon(Icon::Edit, BLUE));
            if wide {
                edit = edit.child(caption("调整").text_color(rgb(SKY)));
            }
            head = head.child(edit.on_click(
                cx.listener(move |app, _, w, cx| observed.apply(app, Intent::Edit(i), w, cx)),
            ));
        }
        let field = |label: &str, v: String, color| {
            row()
                .items_start()
                .min_w_0()
                .child(caption(label).flex_none().w(px(40.)))
                .child(div().min_w_0().flex_1().text_color(rgb(color)).child(v))
        };
        let old = field(a, before, MUTED);
        let new = field(b, after, ink);
        let delta = if wide {
            row()
                .gap_3()
                .items_start()
                .child(old.flex_1())
                .child(icon(Icon::Right, MUTED))
                .child(new.flex_1())
        } else {
            column().gap_1().child(old).child(new)
        };
        column()
            .flex_none()
            .gap_2()
            .py_4()
            .px_4()
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(head)
            .child(delta)
    }

    fn impact(&self, p: &DayPlan, detail: bool, cx: &mut Context<Self>) -> Div {
        let mut panel = column().flex_none().p_4().gap_3();
        if detail {
            let (label, note) = match (p.status, self.shown.confirm) {
                (PlanStatus::Draft, false) if !self.shown.can_decide() => {
                    ("选用范围", "当前用户没有调整、提交这份草案的权限。")
                }
                (PlanStatus::Draft, false) => (
                    "选用范围",
                    "勾选与调整保存到共享草案。确认前，工作区中的安排保持原样。",
                ),
                (PlanStatus::Draft, true) => (
                    review_labels(&self.shown).0,
                    match self.shown.pending_redo() {
                        Some(true) => "根据当前安排重新核对。确认后会提交这份新计划。",
                        Some(false) => "核对恢复后的内容。确认后会提交这份新计划。",
                        None => "仅列出将要提交的改动。确认后会整批生效。",
                    },
                ),
                (PlanStatus::Applied, false) => {
                    ("提交记录", "保留提交时的选择。撤回前会重新核对工作与时段。")
                }
                (PlanStatus::Applied, true) => {
                    ("撤回预览", "确认后将整批恢复原值，并保留这次操作的记录。")
                }
                (PlanStatus::Undone, _) => ("撤回记录", "已撤回这批改动。此处显示当时提交的内容。"),
            };
            let mut actions = std::collections::BTreeMap::new();
            for change in p.rows.iter().filter(|r| r.selected) {
                *actions
                    .entry(operation(
                        &change.edit,
                        self.shown.confirm && p.status == PlanStatus::Applied,
                    ))
                    .or_insert(0) += 1;
            }
            let mut summary = row().flex_wrap();
            for (label, count) in &actions {
                summary = summary.child(chip(format!("{label} {count} 项"), rgb(BLUE)));
            }
            panel = panel
                .child(
                    row()
                        .child(icon(Icon::Plan, BLUE))
                        .child(title(label).text_size(px(16.))),
                )
                .children((!actions.is_empty()).then_some(summary))
                .child(caption(note));
        }
        if !p.issues.is_empty() {
            panel = panel.child(
                row()
                    .child(icon(Icon::Lock, RED))
                    .child(title("需要处理").text_color(rgb(RED)).text_size(px(15.))),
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
                .bg(rgb(0x332e2b))
                .border_1()
                .border_color(rgb(0x69503b))
                .child(
                    row().child(icon(Icon::Clock, AMBER)).child(
                        title(format!("{label}  ·  {} 处", p.conflicts.len()))
                            .text_color(rgb(AMBER))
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
                .text_color(rgb(AMBER)),
            );
            panel = panel.child(conflict);
        }
        let edges = mcbtodo_client::creation_graph(p);
        if !edges.is_empty() {
            panel = panel.child(
                row()
                    .child(icon(Icon::Graph, SKY))
                    .child(title("本批前置").text_size(px(15.))),
            );
            for link in edges {
                panel = panel.child(div().flex_none().child(link));
            }
        }
        if detail {
            let mut seen = std::collections::BTreeSet::new();
            let desk = &self.shown;
            let mut links = column().gap_1().flex_none();
            for change in p.rows.iter().filter(|r| r.selected) {
                let id = change.id;
                let Some(current) = desk.view.rows.iter().find(|r| r.item.id == id) else {
                    continue;
                };
                if !seen.insert(id) {
                    continue;
                }
                let (status, color) = inspect::status(current);
                let mut link = row()
                    .id(format!("related-{id}"))
                    .h(px(38.))
                    .flex_none()
                    .rounded_md()
                    .child(agenda::state(current))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .child(current.item.title.clone()),
                    )
                    .child(caption(status).text_color(rgb(color)));
                if self.plan_available() && !desk.confirm {
                    let observed = Observed::new(desk, p);
                    link = link
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(HOVER)))
                        .child(icon(Icon::Right, MUTED))
                        .on_click(cx.listener(move |app, _, w, cx| {
                            observed.apply(app, Intent::Inspect(id), w, cx)
                        }));
                }
                links = links.child(link);
            }
            if !seen.is_empty() {
                panel = panel
                    .child(
                        caption("关联工作  ·  当前状态")
                            .border_t_1()
                            .border_color(rgb(BORDER))
                            .pt_4(),
                    )
                    .child(links);
            }
        }
        panel
    }

    fn decision_bar(&self, p: &DayPlan, width: f32, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let undo = p.status == PlanStatus::Applied;
        let side = width >= SHOW_DETAIL;
        let mut bar = if side { column().gap_2().py_3() } else { row() }
            .flex_none()
            .min_h(px(62.))
            .px_3()
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(rgb(BORDER));
        if !self.plan_available() {
            return bar.child(caption(if self.offline.is_some() {
                "连接已断开"
            } else if self.sending {
                "正在同步…"
            } else {
                "正在调整草案"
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
            if p.conflicts.is_empty() && width > 480. {
                label.push_str("   Ctrl+Enter");
            }
            let confirm = primary(plan_action(desk, p, &label, "/confirm", cx));
            let back = plan_action(desk, p, back, "/cancel", cx);
            bar = if side {
                bar.child(confirm).child(back)
            } else {
                bar.child(back).child(div().flex_1()).child(confirm)
            };
        } else {
            if width < SHOW_RAIL && desk.can_draft() {
                bar = bar.child(command("在会话起草", "/new", cx));
            }
            if !side {
                bar = bar.child(div().flex_1());
            }
            if p.status != PlanStatus::Undone && !desk.can_decide() {
                bar = bar.child(caption("需有决策权限的用户确认"));
            } else if p.status != PlanStatus::Undone && p.issues.is_empty() {
                let label = if undo {
                    "预览撤回  Enter"
                } else {
                    "核对差异  Enter"
                };
                bar = bar.child(primary(plan_action(desk, p, label, "/review", cx)));
            } else {
                bar = bar.child(
                    outline("back-board")
                        .child("返回工作台")
                        .on_click(cx.listener(|app, _, w, cx| app.navigate(Page::Board, w, cx))),
                );
            }
        }
        bar
    }

    pub(super) fn plan(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let rail = width >= SHOW_RAIL;
        let detail = width >= SHOW_DETAIL;
        let content_width = width - if rail { RAIL } else { 0. };
        let table_width = content_width - if detail { DETAIL } else { 0. };
        let mut body = row()
            .flex_1()
            .gap_0()
            .items_stretch()
            .min_h_0()
            .overflow_hidden();
        if rail {
            body = body.child(self.plan_rail(cx));
        }
        let desk = &self.shown;
        let Some(p) = &desk.plan else {
            let mut empty = column()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_3()
                .px_4()
                .child(icon(Icon::Plan, BLUE))
                .child(title(if desk.plans.is_empty() {
                    "还没有共享计划"
                } else {
                    "选择一份共享计划"
                }))
                .child(caption(if desk.can_draft() {
                    "在日程中多选工作，或在会话中起草改动。"
                } else {
                    "当前范围中的共享计划会在这里显示。"
                }));
            if self.plan_available() {
                if let Some(latest) = desk.plans.first() {
                    let scope = desk.scope;
                    let id = latest.id;
                    empty = empty.child(primary(control("latest").child("打开最新计划").on_click(
                        cx.listener(move |app, _, w, cx| app.select_plan(scope, id, w, cx)),
                    )));
                } else {
                    empty =
                        empty.child(primary(control("visit-day").child("打开日程").on_click(
                            cx.listener(|app, _, w, cx| app.set_mode(Mode::Day, w, cx)),
                        )));
                }
                if !rail && desk.can_draft() {
                    empty = empty.child(command("在会话起草", "/new", cx));
                }
            }
            return body.child(empty);
        };
        let mut rows = column()
            .id(format!("differences-{}-{}", p.id, desk.confirm))
            .flex_1()
            .overflow_y_scroll();
        if !detail
            && (!p.issues.is_empty()
                || !p.conflicts.is_empty()
                || !mcbtodo_client::creation_graph(p).is_empty())
        {
            rows = rows.child(self.impact(p, false, cx));
        }
        for (index, r) in p.rows.iter().enumerate() {
            if !desk.confirm || r.selected {
                rows = rows.child(self.difference(p, index, r, table_width >= 684., cx));
            }
        }
        let mut mid = column()
            .flex_1()
            .child(self.plan_head(p, rail, cx))
            .child(
                row()
                    .flex_none()
                    .h(px(36.))
                    .bg(rgb(PANEL))
                    .px_4()
                    .border_t_1()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(icon(Icon::List, MUTED))
                    .child(caption(match (p.status, desk.confirm) {
                        (_, true) => review_labels(desk).0,
                        (PlanStatus::Draft, false) if !desk.can_decide() => "当前草案",
                        (PlanStatus::Draft, false) => "勾选要提交的改动",
                        _ => "历史改动",
                    }))
                    .child(div().flex_1())
                    .children(
                        (table_width >= 606.
                            && p.status == PlanStatus::Draft
                            && desk.can_decide()
                            && !desk.confirm
                            && self.plan_available())
                        .then(|| {
                            caption(match p.rows.len().min(9) {
                                1 => "按 1 切换选用   ·".to_owned(),
                                n => format!("1–{n} 切换选用   ·"),
                            })
                        }),
                    )
                    .child(caption(format!("当前用户  {}", desk.user_name())).truncate()),
            )
            .child(rows);
        if !detail {
            mid = mid.child(self.decision_bar(p, width, cx));
        }
        body = body.child(mid);
        if detail {
            body = body.child(
                column()
                    .w(px(DETAIL))
                    .flex_none()
                    .bg(rgb(PANEL))
                    .border_l_1()
                    .border_color(rgb(BORDER))
                    .child(
                        column()
                            .flex_1()
                            .id(format!("impact-{}-{}", p.id, desk.confirm))
                            .overflow_y_scroll()
                            .child(self.impact(p, true, cx)),
                    )
                    .child(self.decision_bar(p, width, cx)),
            );
        }
        body
    }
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
