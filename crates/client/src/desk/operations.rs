//! Typed workbench input. Text commands and UI controls share execution, but
//! the labels rendered in a conversation are never parsed to route a control.
use super::*;

/// An explicit model destination, scoped to the currently selected chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentSelection {
    Select(String),
    Existing {
        agent: String,
        label: String,
    },
    Model {
        agent: String,
        endpoint: String,
        model: String,
    },
    Service {
        agent: String,
        service: Id,
        endpoint: String,
        model: String,
    },
    Once {
        agent: String,
        url: String,
        model: String,
    },
}

/// Actions apply to the displayed Desk snapshot, including its current
/// selection and scope. Plan row offsets are zero-based. NewPlan routes focused
/// edits into the shared draft until the user cancels or decides the plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeskAction {
    Day(Option<NaiveDate>),
    Scope(Id),
    Focus(Id),
    Plan(Id),
    PlanAt(usize),
    Add(String),
    Done,
    Rename(String),
    Due(Option<NaiveDate>),
    Schedule {
        start: String,
        end: String,
    },
    Unschedule,
    Toggle(usize),
    Set {
        row: usize,
        value: String,
    },
    SetSchedule {
        row: usize,
        start: String,
        end: String,
    },
    SetDue {
        row: usize,
        date: Option<NaiveDate>,
    },
    Review,
    Confirm,
    Cancel,
    NewPlan,
    Undo,
    Redo,
    Today,
    Next,
    Why,
    Notes,
    Whoami,
    Help,
    Scopes,
    NewChat(String),
    ChatTitle(String),
    Switch(Id),
    Sessions,
    Agent(AgentSelection),
    Ask {
        prompt: String,
        focus: bool,
    },
}

impl DeskAction {
    /// Interpret the time interval supplied in a single text field.
    pub fn schedule(value: &str) -> Result<Self> {
        let (start, end) = times(value)?;
        Ok(Self::Schedule { start, end })
    }

    /// Decode a form value according to the selected draft row's edit type.
    pub fn plan_row(plan: &DayPlan, row: usize, value: &str) -> Result<Self> {
        ensure!(plan.status == PlanStatus::Draft, "仅草稿可调整");
        let entry = plan.rows.get(row).context("行号超出计划范围")?;
        Ok(match &entry.edit {
            Edit::Schedule { .. } => {
                let (start, end) = times(value)?;
                Self::SetSchedule { row, start, end }
            }
            Edit::Due { .. } => Self::SetDue {
                row,
                date: if value == "-" {
                    None
                } else {
                    Some(value.parse()?)
                },
            },
            Edit::Create { .. } | Edit::Rename { .. } => Self::Set {
                row,
                value: value.to_owned(),
            },
            _ => bail!("仅可调整标题、日期或时段"),
        })
    }

    pub(super) fn checked_label(&self) -> Result<String> {
        // Never let a bare prompt acquire --focus in the recorded label.
        if let Self::Ask {
            prompt,
            focus: false,
        } = self
        {
            ensure!(
                prompt.split_whitespace().next() != Some("--focus"),
                "开头的 --focus 会附带工作，请明确选择是否分享当前工作或换一种问法。"
            );
        }
        // The rendered label is for the conversation only. Text input has
        // its own line budget. Controls must not pay for a command prefix.
        match self {
            Self::Add(title) | Self::Rename(title) | Self::Set { value: title, .. } => {
                crate::daily::validate_title(title)?;
            }
            Self::Ask { prompt, .. } => ensure!(
                !prompt.trim().is_empty() && prompt.len() <= 4096 && !prompt.contains('\0'),
                "请输入 1 至 4096 字节的内容"
            ),
            _ => {}
        }
        Ok(self.label())
    }

    /// Presentation only. No input routing or target binding depends on this text.
    pub fn label(&self) -> String {
        match self {
            Self::Day(Some(date)) => format!("/day {date}"),
            Self::Day(None) => "/day today".into(),
            Self::Scope(id) => format!("/scope {id}"),
            Self::Focus(id) => format!("/focus {id}"),
            Self::PlanAt(index) => format!("/plan {}", index.saturating_add(1)),
            Self::Plan(id) => format!("/plan {id}"),
            Self::Add(title) => format!("/add {title}"),
            Self::Done => "/done".into(),
            Self::Rename(title) => format!("/quick edit {title}"),
            Self::Due(Some(date)) => format!("/quick due {date}"),
            Self::Due(None) => "/quick clear".into(),
            Self::Schedule { start, end } => format!("/quick time {start} {end}"),
            Self::Unschedule => "/quick unschedule".into(),
            Self::Toggle(row) => format!("/toggle {}", row.saturating_add(1)),
            Self::Set { row, value } => format!("/set {} {value}", row.saturating_add(1)),
            Self::SetSchedule { row, start, end } => {
                format!("/set {} {start} {end}", row.saturating_add(1))
            }
            Self::SetDue { row, date } => format!(
                "/set {} {}",
                row.saturating_add(1),
                date.map_or_else(|| "-".to_string(), |date| date.to_string())
            ),
            Self::Review => "/review".into(),
            Self::Confirm => "/confirm".into(),
            Self::Cancel => "/cancel".into(),
            Self::NewPlan => "/new".into(),
            Self::Undo => "/undo".into(),
            Self::Redo => "/redo".into(),
            Self::Today => "/today".into(),
            Self::Next => "/next".into(),
            Self::Why => "/why".into(),
            Self::Notes => "/notes".into(),
            Self::Whoami => "/whoami".into(),
            Self::Help => "/help".into(),
            Self::Scopes => "/scopes".into(),
            Self::NewChat(title) if title.is_empty() => "/chat-new".into(),
            Self::NewChat(title) => format!("/chat-new {title}"),
            Self::ChatTitle(title) => format!("/chat-title {title}"),
            Self::Switch(id) => format!("/switch {id}"),
            Self::Sessions => "/sessions".into(),
            Self::Agent(choice) => match choice {
                AgentSelection::Select(agent) => format!("/agent {agent}"),
                AgentSelection::Existing { agent, label } => {
                    format!("/agent {agent} --existing {label}")
                }
                AgentSelection::Model {
                    agent,
                    endpoint,
                    model,
                } => format!("/agent {agent} --model {endpoint} {model}"),
                AgentSelection::Service {
                    agent,
                    service,
                    endpoint,
                    model,
                } => format!("/agent {agent} --service {service} {endpoint} {model}"),
                AgentSelection::Once { agent, url, model } => {
                    format!("/agent {agent} --once {url} {model}")
                }
            },
            Self::Ask {
                prompt,
                focus: true,
            } => format!("/ask --focus {prompt}"),
            Self::Ask {
                prompt,
                focus: false,
            } => format!("/ask {prompt}"),
        }
    }
}

/// Compare the intent covered by DayPlan::approval together with its proof.
/// Advisory overlaps and presentation fields do not invalidate a decision.
/// Check the scope, day, current blockers and authorization separately.
pub fn same_plan_intent(a: &DayPlan, b: &DayPlan) -> bool {
    a.id == b.id
        && a.status == b.status
        && a.proof == b.proof
        && a.source == b.source
        && a.basis == b.basis
        && a.issues == b.issues
        && a.rows.len() == b.rows.len()
        && a.rows
            .iter()
            .zip(&b.rows)
            .all(|(l, r)| l.id == r.id && l.selected == r.selected && l.edit == r.edit)
}

#[derive(Debug)]
pub(super) struct Reviewed {
    plan: DayPlan,
    scope: Id,
    date: NaiveDate,
    zone: Tz,
}

type Review = Option<Arc<Reviewed>>;

impl Desk {
    /// Only the exact intent reviewed in this scope and day may be confirmed.
    /// Authorization is checked again by dispatch and by the service.
    pub fn can_confirm(&self) -> bool {
        self.confirm
            && self
                .reviewed
                .as_ref()
                .is_some_and(|review| self.reviewed_plan(review).is_ok())
            && self.write_status() == WriteStatus::Ready
    }

    fn reviewed_plan(&self, review: &Reviewed) -> Result<&DayPlan> {
        let current = self.current()?;
        ensure!(
            !self.plan_needs_recheck(current.id),
            UnconfirmedPlan {
                id: Some(current.id)
            }
        );
        ensure!(
            current.issues.is_empty(),
            crate::ClientError::Reason(FailureReason::PlanBlocked)
        );
        ensure!(
            self.scope == review.scope
                && self.view.date == review.date
                && self.zone == review.zone
                && same_plan_intent(&review.plan, current)
                && crate::plans::valid_locations(current),
            crate::ClientError::Reason(FailureReason::StalePlanProof)
        );
        Ok(current)
    }
}

impl Desk {
    /// Run one UI action against this snapshot. The result is available in
    /// memory. Use execute_recorded for a message in the conversation archive.
    pub fn execute(&mut self, action: DeskAction) -> Result<()> {
        if matches!(action, DeskAction::Ask { .. }) {
            self.reset_turn_progress();
        }
        let label = action.checked_label()?;
        self.execute_control(action, &label)
    }

    pub(super) fn execute_control(&mut self, action: DeskAction, label: &str) -> Result<()> {
        match action {
            DeskAction::Scope(id) => return self.enter_scope(id),
            DeskAction::Switch(_)
            | DeskAction::NewChat(_)
            | DeskAction::ChatTitle(_)
            | DeskAction::Sessions => return self.manage_chat(action),
            _ => {}
        }
        let shown = label
            .strip_prefix("/quick ")
            .map(|s| format!("/{s}"))
            .unwrap_or_else(|| label.to_owned());
        let reviewed = self.begin_action(shown);
        self.dispatch_action(action, !self.drafting, reviewed)
    }

    pub(super) fn begin_action(&mut self, shown: String) -> Review {
        self.message(true, shown);
        let active = std::mem::take(&mut self.confirm);
        self.reviewed.take().filter(|_| active)
    }

    pub(super) fn dispatch_action(
        &mut self,
        action: DeskAction,
        quick: bool,
        reviewed: Review,
    ) -> Result<()> {
        use DeskAction as Op;
        // Local views cannot prove that a delegated session still has access.
        let can_decide = if self.user.as_ref().is_some_and(|u| !u.owner)
            && matches!(action, Op::Scopes | Op::Focus(_) | Op::Review | Op::Confirm)
        {
            self.identity()?.rights.contains(&Right::Decide)
        } else {
            true
        };
        match action {
            Op::Notes => {
                let notes = self.scope_notes()?;
                self.material = Some(Box::new(notes.basis()));
                let mut message = format!(
                    "{} · 范围说明 {} 份 · 后续草案将核对本次资料",
                    notes.name,
                    notes.notes.len()
                );
                for note in notes.notes {
                    message.push_str(&format!("\n\n修订 {}\n", note.revision));
                    if let Some(text) = note.text {
                        message.extend(text.chars().filter(|c| !c.is_control() || *c == '\n'));
                    } else {
                        message
                            .push_str(&format!("已省略正文（{} 字节，超出本次预算）", note.bytes));
                    }
                }
                if notes.omitted > 0 {
                    message.push_str(&format!("\n另有 {} 份未列出", notes.omitted));
                }
                self.say(message);
            }
            Op::Whoami => {
                let identity = self.identity()?;
                self.rights.clone_from(&identity.rights);
                let session = identity
                    .session
                    .map_or_else(|| "本机".into(), |id| id.to_string());
                let rights = identity
                    .rights
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                self.say(format!(
                    "{} ({}) · 会话 {} · 范围 {} ({}) · 权限 {} · 输入 {}",
                    identity.user.name,
                    identity.user.id,
                    session,
                    self.scope_label(),
                    self.scope,
                    rights,
                    self.agent_name()
                ));
            }

            Op::Agent(selection) => self.change_agent(selection)?,
            Op::Ask { prompt, focus } => {
                self.ask_question(prompt.trim(), focus, false, false, &[])?
            }
            Op::Focus(id) => {
                ensure!(
                    self.view.rows.iter().any(|r| r.item.id == id),
                    "当前工作台未找到这项工作"
                );
                self.focus = Some(id);
                let row = self.chosen()?;
                self.say(format!("当前工作 {} · {}", row.item.title, row.item.id));
            }
            Op::Scopes => self.say(
                self.scopes
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        format!(
                            "{} · {}{}  {}",
                            i + 1,
                            self.scope_path(s.id),
                            self.project_dates(s.id),
                            s.id
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            Op::Help => self.say(HELP),

            Op::Day(date) => {
                self.set_day(date)?;
                self.say(format!("工作台日期 {} · {}", self.view.date, self.zone));
            }
            Op::Today => self.day_summary(Query::Today)?,
            Op::Next => self.day_summary(Query::Next)?,
            Op::Why => self.explain_current()?,
            Op::Add(title) => self.write(Action::Add {
                id: Id::new_v4(),
                home: self.scope,
                title,
                requires: vec![],
            })?,
            Op::Done => self.complete(self.chosen()?.item.id, &self.view.cursor.clone())?,
            Op::Undo => return self.replay(Direction::Undo),
            Op::Redo => return self.replay(Direction::Redo),
            Op::Cancel => {
                self.history.cancel();
                self.drafting = false;
                self.say("已取消确认，未提交。")
            }
            Op::NewPlan => {
                self.drafting = true;
                self.plan = None;
                self.say("下一条编辑将新建草稿，已有计划保留在 /plan。")
            }

            Op::Plan(id) => {
                self.select_plan(id)?;
                self.say("已打开指定计划。");
            }
            Op::PlanAt(index) => {
                let id = self.plans.get(index).context("没有这份计划")?.id;
                self.select_plan(id)?;
                let list = self
                    .plans
                    .iter()
                    .enumerate()
                    .skip(index)
                    .take(5)
                    .map(|(i, p)| format!("{} · {} ({}/{})", i + 1, p.source, p.selected, p.total))
                    .collect::<Vec<_>>();
                self.say(format!(
                    "查看第 {} 份，共 {} 份。{}",
                    index + 1,
                    self.plans.len(),
                    list.join("  ")
                ));
            }
            Op::Review => {
                let p = self.current()?;
                ensure!(
                    !self.plan_needs_recheck(p.id),
                    UnconfirmedPlan { id: Some(p.id) }
                );
                ensure!(p.status != PlanStatus::Undone, "这份计划已撤回");
                if let Some(issue) = p.issues.first() {
                    return Err(anyhow::Error::new(crate::ClientError::Reason(
                        FailureReason::PlanBlocked,
                    ))
                    .context(*issue));
                }
                ensure!(
                    !p.id.is_nil() && !p.proof.is_empty() && crate::plans::valid_locations(p),
                    crate::ClientError::InvalidResponse
                );
                if !can_decide {
                    self.say(format!("只读预览 · 已选 {} 项，{} 条同时段提示。当前缺少 decide 权限，请由有权的 User 复核。",p.summary().selected,p.conflicts.len()));
                    return Ok(());
                }
                let verb = if p.status == PlanStatus::Draft {
                    "提交"
                } else {
                    "撤回"
                };
                let mut text = format!(
                    "将{verb} {} 项，{} 条同时段提示。请核对差异后 /confirm 或 /cancel。",
                    p.summary().selected,
                    p.conflicts.len()
                );
                if let Some(basis) = &p.basis {
                    text.push_str(&format!(
                        "\n范围资料 · {} 份正文，{} 份省略",
                        basis.notes.iter().filter(|n| n.included).count(),
                        basis.omitted_count()
                    ));
                }
                self.reviewed = Some(Arc::new(Reviewed {
                    plan: p.clone(),
                    scope: self.scope,
                    date: self.view.date,
                    zone: self.zone,
                }));
                self.confirm = true;
                self.say(text);
            }
            Op::Confirm => {
                ensure!(can_decide, "当前缺少 decide 权限，请由有权的 User 复核。");
                let review = reviewed.context("请先 /review 核对新差异")?;
                let p = self.reviewed_plan(&review)?;
                let (id, proof, status) = (p.id, p.proof.clone(), p.status);
                self.change(if status == PlanStatus::Draft {
                    PlanRequest::Apply { id, proof }
                } else {
                    PlanRequest::Undo { id, proof }
                })?;
            }

            Op::Toggle(row) => self.revise_row(row, |entry| {
                entry.selected = !entry.selected;
                Ok(())
            })?,
            Op::Set { row, value } => self.revise_row(row, |entry| {
                let (Edit::Create { title, .. } | Edit::Rename { title, .. }) = &mut entry.edit
                else {
                    bail!("仅可调整标题");
                };
                *title = value;
                Ok(())
            })?,
            Op::SetDue { row, date } => self.revise_row(row, |entry| {
                let Edit::Due { date: target, .. } = &mut entry.edit else {
                    bail!("仅可调整日期");
                };
                *target = date;
                Ok(())
            })?,
            Op::SetSchedule {
                row,
                mut start,
                end,
            } => {
                self.qualify_start(&mut start);
                self.revise_row(row, |entry| {
                    let Edit::Schedule {
                        start: from,
                        end: to,
                        ..
                    } = &mut entry.edit
                    else {
                        bail!("仅可调整时段");
                    };
                    *from = start;
                    *to = end;
                    Ok(())
                })?;
            }
            Op::Rename(title) => self.edit_work(FocusEdit::Edit { title }, quick)?,
            Op::Due(date) => self.edit_work(
                date.map_or(FocusEdit::Clear {}, |date| FocusEdit::Due { date }),
                quick,
            )?,
            Op::Unschedule => self.edit_work(FocusEdit::Unschedule { remove: None }, quick)?,
            Op::Schedule { mut start, end } => {
                self.qualify_start(&mut start);
                self.edit_work(
                    FocusEdit::Schedule {
                        start,
                        end,
                        replace: None,
                    },
                    quick,
                )?;
            }
            Op::Scope(_) | Op::Switch(_) | Op::NewChat(_) | Op::ChatTitle(_) | Op::Sessions => {
                unreachable!("navigation is handled before resetting the transcript")
            }
        }
        Ok(())
    }

    fn qualify_start(&self, start: &mut String) {
        if !start.contains('T') {
            *start = format!("{}T{start}", self.view.date);
        }
    }

    fn explain_current(&mut self) -> Result<()> {
        let id = self.chosen()?.item.id;
        let v = self.query(
            Query::Why {
                targets: vec![id.to_string()],
            },
            None,
        )?;
        let row = v.rows.first().context("工作已变化")?;
        if row.ready {
            self.say(format!("{} 已可执行。", row.item.title))
        } else if row.blocked_by.is_empty() {
            self.say(match row.outside_blockers {
                Some(n) => format!("等待范围外的 {n} 项前置工作。"),
                None => "当前状态不可执行，请查看工作详情。".into(),
            })
        } else {
            let (items, _) =
                self.resolve_items(row.blocked_by.iter().take(8).map(Id::to_string).collect())?;
            let outside = row
                .outside_blockers
                .map(|n| format!("，另有 {n} 项在范围外"))
                .unwrap_or_default();
            self.say(format!(
                "范围内等待 {} 项{outside} · {}",
                row.blocked_by.len(),
                items
                    .iter()
                    .map(|w| w.title.as_str())
                    .collect::<Vec<_>>()
                    .join("、")
            ));
        }
        Ok(())
    }

    fn revise_row(
        &mut self,
        index: usize,
        edit: impl FnOnce(&mut PlanChoice) -> Result<()>,
    ) -> Result<()> {
        let p = self.current()?;
        ensure!(p.status == PlanStatus::Draft, "仅草稿可调整");
        let mut rows = p.choices();
        edit(rows.get_mut(index).context("行号超出计划范围")?)?;
        self.sync_segment_selection(p, &mut rows, index);
        self.change(PlanRequest::Revise {
            id: p.id,
            proof: p.proof.clone(),
            rows,
        })
    }

    /// Draft a change to exactly one observed interval. This method cannot
    /// fall back to a direct write if the draft or selection has changed.
    pub fn draft_segment(
        &mut self,
        id: Id,
        seen: &mcbtodo_domain::workspace::Cursor,
        from: Option<TimeBlock>,
        to: Option<TimeBlock>,
    ) -> Result<()> {
        self.check_selected(id, seen)?;
        ensure!(
            self.drafting && !self.confirm && self.can_draft(),
            "请先进入草拟模式并核对起草权限。"
        );
        ensure!(
            from.is_some() || self.chosen()?.item.block.is_none(),
            "工作已有排期，请明确选择要调整的原时段。"
        );
        let edit = if let Some(next) = to {
            ensure!(next.start < next.end, "结束应晚于开始");
            FocusEdit::Schedule {
                start: next.start.with_timezone(&self.zone).to_rfc3339(),
                end: next.end.with_timezone(&self.zone).to_rfc3339(),
                replace: from,
            }
        } else {
            ensure!(from.is_some(), "请选择要移除的原时段。");
            FocusEdit::Unschedule { remove: from }
        };
        self.edit_work(edit, false)
    }

    fn edit_work(&mut self, edit: FocusEdit, quick: bool) -> Result<()> {
        let edit = edit.bind(self)?;
        if quick || (!self.drafting && self.can_write_work()) {
            let id = self.chosen()?.item.id;
            let action = match edit {
                Edit::Rename { title, .. } => Action::Edit { id, title },
                Edit::Due { date, .. } => Action::Due { id, due: date },
                Edit::Unschedule { .. } => Action::Schedule { id, block: None },
                Edit::Schedule { start, end, .. } => {
                    let span = mcbtodo_domain::edit::parse_block(&start, &end, self.zone)
                        .map_err(anyhow::Error::msg)?;
                    Action::Schedule {
                        id,
                        block: Some(mcbtodo_domain::workspace::TimeBlock {
                            start: span.start_utc(),
                            end: span.end_utc(),
                        }),
                    }
                }
                _ => unreachable!("only focused edits can be submitted directly"),
            };
            self.write(action)?
        } else if let Some(p) = self
            .plan
            .as_ref()
            .filter(|p| self.drafting && p.status == PlanStatus::Draft)
        {
            let mut rows = p.choices();
            rows.push(PlanChoice {
                selected: true,
                edit,
            });
            self.change(PlanRequest::Revise {
                id: p.id,
                proof: p.proof.clone(),
                rows,
            })?
        } else {
            self.change(PlanRequest::Draft {
                source: "工作台".into(),
                edits: vec![edit],
            })?
        }
        Ok(())
    }
}

#[cfg(test)]
mod input_tests {
    use super::*;

    #[test]
    fn title_limit_is_independent_of_translated_or_shell_labels() {
        for bytes in [4095, 4096, 4097] {
            for value in ["x".repeat(bytes), format!("中{}", "a".repeat(bytes - 3))] {
                for op in [
                    DeskAction::Add(value.clone()),
                    DeskAction::Rename(value.clone()),
                    DeskAction::Set {
                        row: 1234,
                        value: value.clone(),
                    },
                ] {
                    assert_eq!(op.checked_label().is_ok(), bytes <= 4096);
                }
            }
        }
        assert!(
            DeskAction::Ask {
                prompt: "--focus secret".into(),
                focus: false
            }
            .checked_label()
            .is_err()
        );
    }
}
