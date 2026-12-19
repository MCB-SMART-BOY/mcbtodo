//! Window-local selection and input. Drafts, revisions, differences, conflicts
//! and undo live in the service and survive closing the window.
use super::*;
use gpui_kit::{Entity, component::input::InputState};
use mcbtodo_client::model::{Edit, planning::*};

#[derive(Default)]
pub(super) struct Board {
    pub data: Option<Workbench>,
    pub loading: Option<gpui_kit::Task<()>>,
    pub error: Option<String>,
    pub scroll: [UniformListScrollHandle; 3],
    pub plans: Vec<PlanSummary>,
    pub plans_error: Option<String>,
    listing: Option<gpui_kit::Task<()>>,
    pub panel: Option<Panel>,
}

impl Board {
    pub fn len(&self, lane: usize) -> usize {
        self.data.as_ref().map_or(0, |b| match lane {
            0 => b.pending.len(),
            1 => b.ready.len(),
            _ => b.timeline.len(),
        })
    }
    pub fn slot(&self, lane: usize, i: usize) -> Option<Slot> {
        let b = self.data.as_ref()?;
        Some(match lane {
            0 => Slot::work(b.pending.get(i)?.item.id),
            1 => Slot::work(b.ready.get(i)?.id),
            _ => b.timeline.get(i)?.into(),
        })
    }
    pub fn index(&self, lane: usize, slot: Slot) -> Option<usize> {
        (0..self.len(lane)).position(|i| self.slot(lane, i) == Some(slot))
    }
    fn restored(&self, lane: usize, slot: Option<Slot>) -> Location {
        if let Some(key) = slot
            && self.index(lane, key).is_some()
        {
            return Location::Board(lane, slot);
        }
        // Moving or removing a block can take work out of a column.
        // Follow that work to its surviving row before selecting a neighbor.
        if let Some(key) = slot {
            for next in 0..3 {
                if let Some(current) = (0..self.len(next))
                    .filter_map(|i| self.slot(next, i))
                    .find(|current| current.work_id() == key.work_id())
                {
                    return Location::Board(next, Some(current));
                }
            }
        }
        let lane = (lane..lane + 3)
            .map(|i| i % 3)
            .find(|&i| self.len(i) > 0)
            .unwrap_or(0);
        Location::Board(lane, self.slot(lane, 0))
    }
}

#[derive(Default)]
pub(super) struct Panel {
    pub plan: Option<DayPlan>,
    pub selected: usize,
    pub form: Option<Change>,
    pub confirming: bool,
    pub error: Option<String>,
    pub busy: bool,
    pub stale: bool,
    pub scroll: UniformListScrollHandle,
    pub page: gpui_kit::ScrollHandle,
}

impl Panel {
    pub fn can_submit(&self) -> bool {
        !self.stale
            && self.plan.as_ref().is_some_and(|p| {
                p.status != PlanStatus::Undone
                    && p.issues.is_empty()
                    && p.rows.iter().any(|r| r.selected)
            })
    }
    fn draft(&self) -> Option<&DayPlan> {
        self.plan
            .as_ref()
            .filter(|p| !self.stale && p.status == PlanStatus::Draft)
    }
    pub fn reveal(&self) {
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
    }
}

pub(super) struct Change {
    pub title: String,
    pub heading: &'static str,
    pub fields: Vec<(&'static str, Entity<InputState>)>,
    original: Option<Edit>,
    index: Option<usize>,
}

fn explicit_start(text: String, original: &str, day: NaiveDate, zone: Tz) -> String {
    if chrono::NaiveTime::parse_from_str(&text, "%H:%M").is_err() {
        return text;
    }
    let date =
        mcbtodo_client::model::edit::parse_start(original, zone).map_or(day, |t| t.date_naive());
    format!("{date} {text}")
}

impl Change {
    fn action(&self, day: NaiveDate, zone: Tz, cx: &App) -> anyhow::Result<Edit> {
        let value = |i: usize| self.fields[i].1.read(cx).value().trim().to_string();
        let mut edit = self.original.clone().unwrap_or_else(|| Edit::Schedule {
            target: value(0),
            revision: None,
            start: String::new(),
            end: String::new(),
            replace: None,
            preview: false,
        });
        match &mut edit {
            Edit::Schedule {
                target, start, end, ..
            } => {
                anyhow::ensure!(!target.is_empty(), "请填写工作项标题或 UUID");
                let i = usize::from(self.original.is_none());
                *start = explicit_start(value(i), start, day, zone);
                *end = value(i + 1);
                mcbtodo_client::model::edit::parse_block(start, end, zone)
                    .map_err(anyhow::Error::msg)?;
            }
            Edit::Due { date, .. } => {
                let text = value(0);
                *date = if text.is_empty() {
                    None
                } else {
                    Some(
                        mcbtodo_client::model::time::parse_date(&text)
                            .map_err(|e| anyhow::anyhow!("{e}"))?,
                    )
                };
            }
            Edit::Rename { title, .. } => {
                *title = value(0);
                anyhow::ensure!(!title.is_empty(), "请输入标题");
            }
            _ => anyhow::bail!("该动作支持选取或跳过"),
        }
        Ok(edit)
    }
}

impl WorkspaceApp {
    pub(super) fn board_summary(&self) -> Option<&mcbtodo_client::model::WorkSummary> {
        let Location::Board(lane, _) = self.location else {
            return None;
        };
        let board = self.board.data.as_ref()?;
        match lane {
            0 => Some(&board.pending.get(self.index()?)?.item),
            1 => board.ready.get(self.index()?),
            _ => None,
        }
    }
    pub(super) fn selected_summary(&self) -> Option<&mcbtodo_client::model::WorkSummary> {
        self.board_summary()
            .or_else(|| self.details.as_ref().map(|d| &d.item))
    }
    pub(super) fn read_board(&mut self, cx: &mut Context<Self>) {
        self.views_task = None;
        self.pending = true;
        self.load_error = None;
        let paths = self.paths.clone();
        let day = self.day;
        self.board.loading = Some(cx.spawn(async move |this, cx| {
            let (watch, result) = cx
                .background_spawn(async move {
                    let watch = daemon_client::vault_watch_status(&paths).ok();
                    (watch, daemon_client::workbench(&paths, day))
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.board.loading = None;
                app.pending = false;
                let Location::Board(lane, slot) = app.location else {
                    return;
                };
                if app.day != day {
                    return;
                }
                match result {
                    Ok(data) => {
                        app.watch = watch;
                        app.board.error = None;
                        app.board.data = Some(data);
                        app.locate(app.board.restored(lane, slot), cx);
                    }
                    Err(err) => {
                        app.board.error = Some(err.to_string());
                        app.board.data = None;
                        app.locate(Location::Board(0, None), cx);
                    }
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn select_board(&mut self, lane: usize, i: usize, cx: &mut Context<Self>) {
        if let Some(slot) = self.board.slot(lane, i) {
            self.locate(Location::Board(lane, Some(slot)), cx)
        }
    }

    pub(super) fn read_plans(&mut self, cx: &mut Context<Self>) {
        if self.board.listing.is_some() {
            return;
        }
        let paths = self.paths.clone();
        self.board.listing = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { daemon_client::plans(&paths) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.board.listing = None;
                match result {
                    Ok(plans) => {
                        if app.board.plans == plans && app.board.plans_error.is_none() {
                            return;
                        }
                        app.board.plans = plans;
                        app.board.plans_error = None;
                    }
                    Err(e) => {
                        app.board.plans_error = Some(e.to_string());
                    }
                }
                cx.notify();
            });
        }));
    }

    // Do not follow a background refresh into a different plan. Only an
    // explicit reload replaces an open preview and its proof.
    pub(super) fn open_plan(&mut self, cx: &mut Context<Self>) {
        if self.editor.is_some() || self.board.panel.is_some() {
            return;
        }
        self.board.panel = Some(Panel::default());
        self.load_plan(None, cx);
    }

    pub(super) fn browse_plan(&mut self, direction: isize, cx: &mut Context<Self>) {
        let Some(panel) = &self.board.panel else {
            return;
        };
        if panel.busy || panel.form.is_some() || panel.confirming {
            return;
        }
        let index = panel
            .plan
            .as_ref()
            .and_then(|p| self.board.plans.iter().position(|s| s.id == p.id))
            .unwrap_or(0);
        let Some(next) = self.board.plans.get(index.saturating_add_signed(direction)) else {
            return;
        };
        self.load_plan(Some(next.id), cx);
    }

    pub(super) fn load_plan(&mut self, id: Option<Id>, cx: &mut Context<Self>) {
        let Some(panel) = self.board.panel.as_mut() else {
            return;
        };
        if panel.busy {
            return;
        }
        panel.busy = true;
        panel.error = None;
        panel.confirming = false;
        self.board.listing = None;
        let paths = self.paths.clone();
        cx.spawn(async move |this, cx| {
            let (list, reply) = cx
                .background_spawn(async move {
                    let list = daemon_client::plans(&paths);
                    let chosen = id.or_else(|| list.as_ref().ok()?.first().map(|s| s.id));
                    let reply =
                        chosen.map(|id| daemon_client::plan(&paths, PlanRequest::Show { id }));
                    (list, reply)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let Some(panel) = app.board.panel.as_mut() else {
                    return;
                };
                panel.busy = false;
                panel.page.set_offset(Default::default());
                panel.selected = 0;
                panel.plan = None;
                panel.stale = false;
                match list {
                    Ok(plans) => {
                        app.board.plans = plans;
                        app.board.plans_error = None;
                    }
                    Err(err) => panel.error = Some(err.to_string()),
                }
                if let Some(reply) = reply {
                    match reply {
                        Ok(plan) => panel.plan = Some(plan),
                        Err(err) => panel.error = Some(err.to_string()),
                    }
                }
                panel.reveal();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn close_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.board.panel.as_mut() else {
            return;
        };
        if panel.busy {
            return;
        }
        panel.page.set_offset(Default::default());
        if panel.form.take().is_none() || panel.plan.is_none() {
            if panel.confirming {
                panel.confirming = false;
            } else {
                self.board.panel = None;
            }
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn page_plan(&self, down: bool, cx: &mut Context<Self>) {
        if let Some(panel) = &self.board.panel {
            let page = &panel.page;
            let mut offset = page.offset();
            let step = page.bounds().size.height * 0.8;
            offset.y = (offset.y + if down { -step } else { step })
                .clamp(-page.max_offset().y, gpui_kit::px(0.));
            page.set_offset(offset);
            cx.notify();
        }
    }

    pub(super) fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(panel) = self.board.panel.as_mut()
            && !panel.busy
            && let Some(plan) = &panel.plan
        {
            panel.selected = panel
                .selected
                .saturating_add_signed(delta)
                .min(plan.rows.len().saturating_sub(1));
            panel.reveal();
            cx.notify();
        }
    }

    pub(super) fn toggle_change(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.board.panel.as_ref() else {
            return;
        };
        let Some(plan) = panel.draft() else { return };
        let mut rows = plan.choices();
        let Some(row) = rows.get_mut(panel.selected) else {
            return;
        };
        row.selected = !row.selected;
        self.send_plan(
            PlanRequest::Revise {
                id: plan.id,
                proof: plan.proof.clone(),
                rows,
            },
            cx,
        );
    }

    pub(super) fn new_plan(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_some() || self.board.panel.is_some() {
            return;
        }
        self.board.panel = Some(Panel::default());
        self.edit_change(false, w, cx);
    }

    pub(super) fn edit_change(&mut self, adjust: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.board.panel.as_ref() else {
            return;
        };
        if panel.busy || panel.confirming || panel.form.is_some() {
            return;
        }
        let mut fields = vec![];
        let mut field = |label, initial: String| {
            let input = cx.new(|cx| InputState::new(w, cx).default_value(initial));
            fields.push((label, input));
        };
        let (title, index, original) = if adjust {
            let Some(row) = panel.draft().and_then(|p| p.rows.get(panel.selected)) else {
                return;
            };
            (
                row.title.clone(),
                Some(panel.selected),
                Some(row.edit.clone()),
            )
        } else if panel.plan.is_none()
            && let Some(d) = self.target()
        {
            (
                d.title,
                None,
                Some(Edit::Schedule {
                    target: d.id.to_string(),
                    revision: Some(d.revision),
                    start: format!("{} 09:00", self.day),
                    end: "10:00".into(),
                    replace: None,
                    preview: false,
                }),
            )
        } else {
            if panel.plan.is_some() && panel.draft().is_none() {
                return;
            }
            field("工作项标题或 UUID", String::new());
            (String::new(), None, None)
        };
        let heading = match &original {
            Some(Edit::Due { date, .. }) => {
                field(
                    "截止日期 · 留空清除",
                    date.map_or(String::new(), |d| d.to_string()),
                );
                "调整截止日期"
            }
            Some(Edit::Rename { title, .. }) => {
                field("新标题", title.clone());
                "调整标题"
            }
            Some(Edit::Schedule {
                start,
                end,
                replace,
                ..
            }) => {
                let (start, end) =
                    mcbtodo_client::model::edit::parse_block(start, end, self.workspace_zone)
                        .map(|span| edit::span_inputs(span, self.workspace_zone))
                        .unwrap_or_else(|_| (start.clone(), end.clone()));
                field("开始", start);
                field("结束", end);
                if replace.is_some() {
                    "调整移动时段"
                } else if adjust {
                    "调整计划时段"
                } else {
                    "起草排期"
                }
            }
            None => {
                field("开始", format!("{} 09:00", self.day));
                field("结束", "10:00".into());
                "追加时段"
            }
            _ => {
                self.board.panel.as_mut().unwrap().error =
                    Some("此项可勾选或跳过，没有可调整的时间或标题。".into());
                cx.notify();
                return;
            }
        };
        fields[0].1.update(cx, |s, cx| {
            s.focus(w, cx);
            s.select_all(w, cx);
        });
        let panel = self.board.panel.as_mut().unwrap();
        panel.page.set_offset(Default::default());
        panel.form = Some(Change {
            heading,
            title,
            fields,
            index,
            original,
        });
        panel.error = None;
        cx.notify();
    }

    pub(super) fn shift_change(&mut self, minutes: i64, w: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.board.panel else {
            return;
        };
        let Some(form) = &panel.form else { return };
        if panel.busy || form.fields.len() < 2 {
            return;
        }
        let from = form.fields.len() - 2;
        let field = |i: usize| form.fields[i].1.read(cx).value().trim().to_owned();
        let base = match &form.original {
            Some(Edit::Schedule { start, .. }) => start.as_str(),
            _ => "",
        };
        let start = explicit_start(field(from), base, self.day, self.workspace_zone);
        match edit::shifted(&start, &field(from + 1), self.workspace_zone, minutes) {
            Ok((start, end)) => {
                for ((_, input), value) in form.fields[from..].iter().zip([start, end]) {
                    input.update(cx, |s, cx| s.set_value(value, w, cx));
                }
                panel.error = None;
            }
            Err(e) => panel.error = Some(e),
        }
        cx.notify();
    }

    pub(super) fn confirm_plan(&mut self, undo: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.board.panel.as_mut() else {
            return;
        };
        if panel.busy || panel.confirming || panel.stale {
            return;
        }
        if let Some(form) = &panel.form {
            let action = match form.action(self.day, self.workspace_zone, cx) {
                Ok(v) => v,
                Err(err) => {
                    panel.error = Some(err.to_string());
                    cx.notify();
                    return;
                }
            };
            let request = if let Some(plan) = panel.draft() {
                let mut rows = plan.choices();
                if let Some(i) = form.index {
                    rows[i].edit = action;
                } else {
                    rows.push(PlanChoice {
                        selected: true,
                        edit: action,
                    });
                }
                PlanRequest::Revise {
                    id: plan.id,
                    proof: plan.proof.clone(),
                    rows,
                }
            } else {
                PlanRequest::Draft {
                    source: "GUI".into(),
                    edits: vec![action],
                }
            };
            w.focus(&self.focus_handle, cx);
            self.send_plan(request, cx);
        } else if panel.can_submit()
            && panel
                .plan
                .as_ref()
                .is_some_and(|p| undo == (p.status == PlanStatus::Applied))
        {
            panel.page.set_offset(Default::default());
            panel.confirming = true;
            panel.error = None;
            cx.notify();
        }
    }

    pub(super) fn commit_plan(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &self.board.panel else {
            return;
        };
        if !panel.confirming || !panel.can_submit() {
            return;
        }
        let Some(plan) = &panel.plan else { return };
        let id = plan.id;
        let proof = plan.proof.clone();
        self.send_plan(
            if plan.status == PlanStatus::Applied {
                PlanRequest::Undo { id, proof }
            } else {
                PlanRequest::Apply { id, proof }
            },
            cx,
        )
    }

    fn send_plan(&mut self, request: PlanRequest, cx: &mut Context<Self>) {
        let Some(panel) = self.board.panel.as_mut() else {
            return;
        };
        if panel.busy {
            return;
        }
        panel.busy = true;
        panel.error = None;
        panel.confirming = false;
        let publish = matches!(
            request,
            PlanRequest::Apply { .. } | PlanRequest::Undo { .. }
        );
        let append = panel.form.as_ref().is_some_and(|f| f.index.is_none());
        let paths = self.paths.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { daemon_client::plan(&paths, request) })
                .await;
            let _ = this.update(cx, |app, cx| {
                let Some(panel) = app.board.panel.as_mut() else {
                    return;
                };
                panel.busy = false;
                panel.page.set_offset(Default::default());
                match result {
                    Ok(plan) => {
                        panel.form = None;
                        if append {
                            panel.selected = plan.rows.len().saturating_sub(1);
                        }
                        panel.reveal();
                        let summary = plan.summary();
                        if publish {
                            app.notice = Some(edit::Notice {
                                text: format!(
                                    "已{} {} 项变更    ·    计划 {}",
                                    if plan.status == PlanStatus::Undone {
                                        "撤回"
                                    } else {
                                        "提交"
                                    },
                                    summary.selected,
                                    plan.id
                                ),
                                warning: false,
                                unlocked: vec![],
                            });
                            app.board.panel = None;
                        } else {
                            panel.plan = Some(plan);
                        }
                        app.board.listing = None;
                        app.board.plans.retain(|s| s.id != summary.id);
                        app.board.plans.insert(0, summary);
                    }
                    Err(e) => {
                        let remote = e.downcast_ref::<daemon_client::RemoteError>();
                        let unknown =
                            remote.is_none_or(daemon_client::RemoteError::outcome_unknown);
                        let changed = remote.is_some_and(|e| {
                            e.code == mcbtodo_client::model::ErrorCode::StaleRevision
                        });
                        panel.stale = publish || unknown || changed;
                        if panel.stale {
                            panel.form = None;
                        }
                        let reason = if unknown {
                            "操作结果未知。请关闭面板，按 P 重新读取计划并核对工作，避免重复提交。"
                                .into()
                        } else if changed && panel.plan.is_none() {
                            "工作项已改变。请关闭面板，按 R 刷新工作台后重新起草。".into()
                        } else if changed {
                            "计划或工作项已改变。本次操作未生效，请按 R 刷新后重新核对。".into()
                        } else if publish {
                            format!("请按 R 刷新并重新核对。{e}")
                        } else {
                            format!("草稿未更新。{e}")
                        };
                        panel.error = Some(reason);
                    }
                }
                if publish {
                    app.reload(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_client::model::{WorkSummary, WorkUnitStatus};

    #[test]
    fn short_input_tracks_the_proposal_day_after_timezone_conversion() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let zone = chrono_tz::Asia::Shanghai;
        assert_eq!(
            explicit_start("08:00".into(), "2026-12-18T19:00:00Z", day, zone),
            "2026-12-19 08:00"
        );
        assert_eq!(
            explicit_start("09:00".into(), "", day, zone),
            "2026-12-18 09:00"
        );
        assert_eq!(
            explicit_start("2026-12-20 09:00".into(), "", day, zone),
            "2026-12-20 09:00"
        );
    }

    #[test]
    fn board_restores_identity_and_skips_empty_columns() {
        let item = |n| WorkSummary {
            id: Id::from_u128(n),
            title: "同名".into(),
            project: String::new(),
            task: String::new(),
            deadline: None,
            blocked: false,
            status: WorkUnitStatus::Todo,
        };
        let board = Board {
            data: Some(Workbench {
                date: NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
                pending: vec![],
                ready: vec![item(2), item(1)],
                timeline: vec![],
                revisions: Default::default(),
            }),
            ..Board::default()
        };
        let key = Slot::work(item(1).id);
        assert_eq!(board.index(1, key), Some(1));
        assert_eq!(board.restored(1, Some(key)), Location::Board(1, Some(key)));
        assert_eq!(board.restored(0, Some(key)), Location::Board(1, Some(key)));
        assert_eq!(
            board.restored(0, None),
            Location::Board(1, Some(Slot::work(item(2).id)))
        );
    }

    #[test]
    fn nonblocking_conflicts_and_stale_plans_have_distinct_outcomes() {
        let item = PlanRow {
            id: Id::from_u128(4),
            title: "测试".into(),
            before: "无".into(),
            after: "明天".into(),
            selected: true,
            edit: Edit::Due {
                target: "测试".into(),
                revision: None,
                date: None,
            },
        };
        let mut plan = DayPlan {
            id: Id::from_u128(1),
            source: "MCP".into(),
            status: PlanStatus::Draft,
            proof: "proof".into(),
            rows: vec![item],
            issues: vec![],
            conflicts: vec!["overlap".into()],
        };
        let can = |plan: &DayPlan, stale| {
            Panel {
                plan: Some(plan.clone()),
                stale,
                ..Panel::default()
            }
            .can_submit()
        };
        assert!(can(&plan, false));
        assert!(!can(&plan, true));
        plan.issues.push("changed".into());
        assert!(!can(&plan, false));
        plan.issues.clear();
        plan.rows[0].selected = false;
        assert!(!can(&plan, false));
        plan.rows[0].selected = true;
        plan.status = PlanStatus::Applied;
        assert!(can(&plan, false));
        plan.status = PlanStatus::Undone;
        assert!(!can(&plan, false));
    }
}
